use super::*;
use std::f64::consts::PI;

/// A cone leaning across the sketch, its section picked as the region to extrude by 2, saved by
/// 0.73.0. When the section came from a formula, its curves had other points, got new names, and
/// opening the design lost the plate. The cone is `6 u` in radius at the base and closes `80 u`
/// along its axis, from `20 u` below the sketch, so its section is an ellipse of area
/// `pi h^2 t^2 / (cos^2 - sin^2 t^2)^(3/2)`, `h` the tip's height and `t = 6 / 80`.
#[test]
fn a_region_of_a_leaning_cones_section_saved_by_0_73_0_keeps_its_plate() {
    let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures");
    for (u, tilt) in [(0.5, 10.0), (1.0, 5.0), (5.0, 1.0), (20.0, 3.0)] {
        let (sin, cos) = (f64::to_radians(tilt).det_sin(), f64::to_radians(tilt).det_cos());
        let (h, t) = (80.0 * u * cos - 20.0 * u, 6.0 / 80.0);
        let want = 2.0 * PI * h * h * t * t / (cos * cos - sin * sin * t * t).det_powf(1.5);
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({ "path": fixtures.join(format!("section-cone-x{u}-{tilt}deg-0.73.0.sc")) }));
        for when in ["opened", "computed again"] {
            if when == "computed again" {
                run(&mut s, "timeline.compute_all", json!({}));
            }
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "x{u}, {tilt} degrees, {when}: {:?}", s.model.results);
            let bodies = run(&mut s, "inspect.measure", json!({}));
            let plate = bodies["bodies"].as_array().unwrap().iter().find(|b| b["name"] == "Plate");
            let got = plate.and_then(|b| b["volume_mm3"].as_f64()).unwrap_or_else(|| panic!("x{u}, {tilt} degrees, {when}: no plate: {bodies}"));
            assert!((got - want).abs() < 1e-5 * want, "x{u}, {tilt} degrees, {when}: {got}, not {want}");
        }
    }
}
