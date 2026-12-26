use super::*;
use solidcraft_values::Vec3;

/// The sketch `OnCap` of `fixture` and its plane's distance from the origin along its normal.
fn on_cap_plane(s: &Session) -> (Vec3, f64) {
    let st = s.model.state();
    let sketch = st.sketches.iter().find(|k| k.name == "OnCap").expect("the sketch OnCap");
    let n = sketch.plane.normal();
    (n, sketch.plane.origin.dot(n))
}

/// Opens `fixture`, saved by the 0.69.0 release CLI: a cylinder of radius `r` and height `h` on
/// `axis` from the origin, `OnCap` attached to its top cap by a pick inside it (a flat face
/// whose boundary is a circle, which the display mesh only follows in chords), a circle of radius
/// `c` drawn on it and extruded `e` onto the cylinder. 0.69.0 found the cap and its plane from
/// the mesh, this build from the exact face, and the sketch pending result version
/// (`sketch-face-plane-exact.txt`) has the sketch resolve again on open. The cap is the same face
/// on the same plane either way, so the design reopens with no note, the sketch on the exact cap
/// plane (distance `h` along the axis), and the volume `pi r^2 h + pi c^2 e`.
fn sketch_on_a_cap_reopens_on_it(fixture: &str, axis: [f64; 3], r: f64, h: f64, c: f64, e: f64) {
    let pi = std::f64::consts::PI;
    let want = pi * r * r * h + pi * c * c * e;
    let len = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]).sqrt();
    let axis = Vec3::new(axis[0] / len, axis[1] / len, axis[2] / len);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(fixture);
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({ "path": path }));
    assert!((volume(&mut opened) - want).abs() < 1e-6 * want, "shown as 0.69.0 saved it: {} vs {want}", volume(&mut opened));
    let said = opened.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{fixture}: {said}");
    let (n, d) = on_cap_plane(&opened);
    assert!(n.dot(axis) > 1.0 - 1e-12, "{fixture}: on the cap, facing out: {n:?}");
    assert!((d - h).abs() < 1e-9, "{fixture}: on the cap's exact plane: {d} vs {h}");
    assert!((volume(&mut opened) - want).abs() < 1e-6 * want, "{fixture}: {} vs {want}", volume(&mut opened));
    assert!(opened.model.result(opened.doc.features[1].id).and_then(|r| r.error.clone()).is_none(), "{fixture}: the sketch builds");
}

/// `sketch-on-cylinder-cap-0.69.0.sc`: radius 10, height 10 on Z, picked at (3, 4, 10), a
/// circle of radius 3 at (2, 2) extruded 5.
#[test]
fn a_sketch_on_a_cylinder_cap_saved_by_0_69_0_reopens_on_the_exact_cap() {
    sketch_on_a_cap_reopens_on_it("sketch-on-cylinder-cap-0.69.0.sc", [0.0, 0.0, 1.0], 10.0, 10.0, 3.0, 5.0);
}

/// `sketch-on-tilted-cylinder-cap-0.69.0.sc`: radius 6.3, height 13.7 on (1, 2, 3), picked 2
/// from the cap's centre, a circle of radius 1.5 at (0.5, 0.5) extruded 3. 0.69.0 kept its plane
/// at 13.700000000000005 along the axis.
#[test]
fn a_sketch_on_a_tilted_cylinder_cap_saved_by_0_69_0_reopens_on_the_exact_cap() {
    sketch_on_a_cap_reopens_on_it("sketch-on-tilted-cylinder-cap-0.69.0.sc", [1.0, 2.0, 3.0], 6.3, 13.7, 1.5, 3.0);
}
