use solidcraft_math::det::DetMath;

use super::*;

/// solidcraft#39078: `ellipse-plate-chamfer-0.71.0.sc`, saved by SolidCraft 0.71.0, is a flat sheet
/// cut by an ellipse, half axes 17 and 11.201, thickened by 2.152, its rim chamfered 0.4 all round.
/// Between 0.71.0 and its next version the chamfer was refused. At `s` in from the rim the section
/// of a plate of perimeter `P` is `A - P s + pi s^2`, so the chamfer takes `P c^2 / 2 - pi c^3 / 3`.
/// The design opens and rebuilds as saved, and the chamfer follows a thicker plate.
#[test]
fn a_chamfer_round_an_ellipse_cut_plate_rebuilds_as_0_71_0_saved_it() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/ellipse-plate-chamfer-0.71.0.sc");
    let (a, b, c) = (17.0_f64, 11.201_f64, 0.4_f64);
    let steps = 20_000;
    let turn = 2.0 * PI / f64::from(steps);
    let around = |t: f64| (a * a * t.det_sin() * t.det_sin() + b * b * t.det_cos() * t.det_cos()).sqrt() * turn;
    let perimeter: f64 = (0..steps).map(|i| around(turn * (f64::from(i) + 0.5))).sum();
    let plate = |thick: f64| PI * a * b * thick - (perimeter * c * c / 2.0 - PI * c * c * c / 3.0);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(rel(volume(&mut s), plate(2.152)) < 1e-7, "shown as saved");
    let said = s.settle_recheck(true);
    assert!(said.is_empty() && !s.is_dirty(), "the same body: {said:?}");
    assert!(rel(volume(&mut s), plate(2.152)) < 1e-7, "rebuilt");
    run(&mut s, "parameters.change", json!({"name": "T", "expression": "3 mm"}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let thicker = volume(&mut s);
    assert!(rel(thicker, plate(3.0)) < 1e-7, "{thicker} against {}", plate(3.0));
}
