use super::*;

/// #43216: `variable-rim-round-start-0.76.0.sc` was saved by the 0.76.0 release CLI from the top rim
/// of a cylinder made with the Cylinder command (radius 20, 24 high), rounded 4 at the start, 2
/// halfway round and 4 back at it, its start at (20, 0, 24). 0.76.0 began the radius at the wall's
/// seam, `SEAM_ANGLE` (35.1 degrees) round, whatever the start. The law is the same each way from
/// where it begins and takes most off there, so the part's centre lies on the line through that
/// place and the axis, across the axis from it.
///
/// Opened, the part is shown as saved, its centre across the axis from the seam. The rebuild says
/// the part came out differently and keeps it as saved. Undo shows the round begun at the start
/// point: the centre across the axis from (20, 0), on the X axis.
#[test]
fn a_variable_rim_round_0_76_0_began_at_the_seam_is_kept_and_undo_begins_it_at_the_start() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/variable-rim-round-start-0.76.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    // the part's centre: how far it lies along the direction at the angle `a`, and aside from it
    let centre = |s: &mut Session, a: f64| {
        let m = run(s, "inspect.measure", json!({}));
        let c = &m["bodies"][0]["center_of_mass"];
        let (x, y) = (c[0].as_f64().unwrap(), c[1].as_f64().unwrap());
        (x * a.det_cos() + y * a.det_sin(), y * a.det_cos() - x * a.det_sin())
    };
    let seam = solidcraft_kernel::SEAM_ANGLE;
    let (along, aside) = centre(&mut s, seam);
    assert!(along < -0.03 && aside.abs() < 1e-9, "shown as saved: {along}, {aside}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Part came out differently") && said.contains("Undo"), "{said}");
    let (along, aside) = centre(&mut s, seam);
    assert!(along < -0.03 && aside.abs() < 1e-9, "kept as saved: {along}, {aside}");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let (along, aside) = centre(&mut s, 0.0);
    assert!(along < -0.03 && aside.abs() < 1e-9, "begun at the start: {along}, {aside}");
}
