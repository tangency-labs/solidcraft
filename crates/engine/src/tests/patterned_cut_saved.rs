use super::*;

/// The Plate's volume, faces and edges.
fn plate(s: &mut Session) -> (f64, u64, u64) {
    let m = run(s, "inspect.measure", json!({}));
    let b = &m["bodies"][0];
    assert_eq!(b["name"], "Plate", "{m}");
    (b["volume_mm3"].as_f64().unwrap(), b["faces"].as_u64().unwrap(), b["edges"].as_u64().unwrap())
}

/// `patterned-holes-lug-notch-0.69.0.sc`, saved by SolidCraft 0.69.0 (`solidcraft-cli run --save`):
/// a 60 x 60 x 5 plate (`Base`), a hole of radius 2 through it at (10, 10) (`Hole`) patterned 3 x 3
/// at 20 (`Holes`), a 20 x 30 x 10 lug joined at x 50 to 70, y 15 to 45 (`Lug`, half over the
/// plate, refilling half of the hole at (50, 30)), and a 30 x 10 x 3 notch cut from z 3 across the
/// plate's edge at y 25 to 35 (`Notch`, through the hole at (10, 30)). Its volume is
/// 18000 - 9·20π + 4500 + 10π - (400 - 8π) = 22100 - 162π, with 25 faces and 72 edges.
///
/// The plane and cone gap certification (the `*-analytic-plane-cone-enclosures.txt` pending files)
/// rebuilds the cylinder cuts and planar trims once on open, and leaves every decision as it was. So
/// the rebuild is the same body: the same volume, faces and edges, and nothing to say or save.
#[test]
fn a_patterned_cylinder_cut_and_planar_trims_0_69_0_saved_rebuild_the_same() {
    use std::f64::consts::PI;
    let exact = 22100.0 - 162.0 * PI;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/patterned-holes-lug-notch-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert_eq!(s.model.recomputed, 0, "shown as saved at once");
    let saved = plate(&mut s);
    assert!(rel(saved.0, exact) < 1e-9 && (saved.1, saved.2) == (25, 72), "as 0.69.0 saved it: {saved:?}");
    let said = s.settle_recheck(true);
    assert!(said.is_empty() && !s.is_dirty(), "the same body: {said:?}");
    let rebuilt = plate(&mut s);
    assert!(rel(rebuilt.0, exact) < 1e-9 && (rebuilt.1, rebuilt.2) == (25, 72), "rebuilt: {rebuilt:?}");
}
