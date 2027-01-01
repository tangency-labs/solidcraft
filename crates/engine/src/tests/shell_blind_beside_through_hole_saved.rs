use super::*;

/// The design of `shell-blind-beside-through-hole-0.69.0.sc`, the script of #32440: a plate
/// `60 x 32 x 20` centred on the origin in x and y (Part), less a blind hole of radius 8 at
/// `(-12, -3)` with its floor at z = 5 and a through hole of radius 10 at `(5, 0)` that breaks
/// into it, shelled 4 inward with the top face open.
fn plate_with_two_holes_shelled(s: &mut Session) {
    run(s, "solid.box", json!({"corner": [-30, -16, 0], "length": 60, "width": 32, "height": 20, "operation": "new", "body_name": "Part"}));
    run(s, "solid.cylinder", json!({"base": [-12, -3, 5], "radius": 8, "height": 16, "axis": "Z", "operation": "cut", "targets": ["Part"]}));
    run(s, "solid.cylinder", json!({"base": [5, 0, -1], "radius": 10, "height": 22, "axis": "Z", "operation": "cut", "targets": ["Part"]}));
    run(s, "solid.shell", json!({"thickness": 4, "faces": [[-29, -15, 20]]}));
}

/// The one body's volume.
fn part(s: &mut Session) -> f64 {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{m}");
    m["bodies"][0]["volume_mm3"].as_f64().unwrap()
}

/// #32440: SolidCraft 0.69.0 saved `shell-blind-beside-through-hole-0.69.0.sc` from the design
/// above. Its shell cut only one of the cavity's three pockets, 3450.34 of 5898.82, and said
/// nothing: its CLI measured 29138.3930 before the shell and 25688.0538 after it when saving the
/// fixture. This build rebuilds the through hole's inset where its loop crosses itself (the
/// offset family's pending result version, `offset-loop-crossing-itself-with-a-seam.txt`), so
/// the saved Shell is rebuilt on open and cuts the whole cavity.
///
/// The plate less its holes is `60 * 32 * 20 - 15 * 64 pi - 20 * 100 pi + 15 L(8, 10)`, where
/// `L(a, b)` is the lens two discs of radii a and b, `sqrt(17^2 + 3^2)` apart, have in common:
/// the blind hole is 15 deep. The blind floor at 5 is nearer the cavity's floor at 4 than the
/// wall, so the cavity is the one two through holes give: the plate inset by 4, `52 x 24`, less
/// the holes grown by 4, 16 high. The grown discs, radii 12 and 14, are clipped by the sides
/// y = -12 (both) and y = 12 (the large one), and their lens lies between the sides.
///
/// Opened, the design is shown as saved; the rebuild says it came out differently and keeps it,
/// and Undo shows it rebuilt as built fresh here.
#[test]
fn a_shell_beside_a_through_hole_saved_by_0_69_0_says_it_came_out_differently() {
    let segment = |r: f64, d: f64| if d >= r { 0.0 } else { r * r * (d / r).det_acos() - d * (r * r - d * d).sqrt() };
    let apart = 298f64.sqrt();
    let plate = 60.0 * 32.0 * 20.0 - 15.0 * 64.0 * PI - 20.0 * 100.0 * PI + 15.0 * disc_overlap(8.0, 10.0, apart);
    let covered = PI * (144.0 + 196.0) - disc_overlap(12.0, 14.0, apart) - segment(12.0, 9.0) - 2.0 * segment(14.0, 12.0);
    let cavity = (52.0 * 24.0 - covered) * 16.0;
    assert!((plate - 29138.3930).abs() < 1e-4 && (cavity - 5898.82).abs() < 0.006, "{plate} {cavity}");
    let rebuilt = plate - cavity;

    let mut fresh = Session::default();
    plate_with_two_holes_shelled(&mut fresh);
    let got = part(&mut fresh);
    assert!(rel(got, rebuilt) < 1e-9, "built here: {got} against {rebuilt}");

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-blind-beside-through-hole-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let saved = part(&mut opened);
    assert!((saved - 25688.0538).abs() < 1e-4, "shown as 0.69.0 saved it at first: {saved}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    let kept = part(&mut opened);
    assert!((kept - saved).abs() < 1e-9, "kept as saved: {kept}");
    run(&mut opened, "edit.undo", json!({}));
    let got = part(&mut opened);
    assert!(rel(got, rebuilt) < 1e-9, "rebuilt as built here: {got} against {rebuilt}");
}
