use super::*;

/// The design of `chamfer-two-distance-inclined-hole-0.67.0.sc`: a 40 x 40 x 10 plate cut by a
/// hole of radius 5 leaning 30 degrees, its closed rim on the top chamfered 1 on the top (the
/// face facing up) and 0.8 on the hole's wall. The rim's wedge runs from 60 to 120 degrees.
fn inclined_hole_chamfered(s: &mut Session) {
    let (sn, cs) = (0.5_f64, 3f64.sqrt() / 2.0);
    run(s, "solid.box", json!({"corner": [-20, -20, -10], "length": 40, "width": 40, "height": 10}));
    run(s, "solid.cylinder", json!({"base": [-15.0 * sn, 0, -15.0 * cs], "axis": [sn, 0, cs], "radius": 5, "height": 30, "operation": "cut"}));
    run(s, "solid.chamfer", json!({"edges": [[0, 5.0, 0]], "distance": 1, "distance2": 0.8}));
}

/// T-7073: SolidCraft 0.67.0 saved `chamfer-two-distance-inclined-hole-0.67.0.sc` from the design
/// above, when a chamfer by two distances on a closed rim kept one pair of offsets taken at one
/// wedge (the plate's volume then was 15087.72649724808 mm3). This build holds both setbacks at
/// every station (the blend family's pending result version,
/// `blend-two-distance-chamfer-stationwise.txt`), so the saved chamfer is
/// not this build's result: opened, it is shown as saved, the rebuild says the plate came out
/// differently and keeps it, and Undo shows it rebuilt, as the design built fresh here.
#[test]
fn a_two_distance_rim_chamfer_saved_by_0_67_0_says_it_came_out_differently() {
    let saved_volume = 15087.72649724808;
    let mut fresh = Session::default();
    inclined_hole_chamfered(&mut fresh);
    let now = volume(&mut fresh);
    assert!((now - saved_volume).abs() > 1e-4, "held at every station, the chamfer differs: {now} vs {saved_volume}");

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-two-distance-inclined-hole-0.67.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    assert!((volume(&mut opened) - saved_volume).abs() < 1e-6, "shown as 0.67.0 saved it at first");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((volume(&mut opened) - saved_volume).abs() < 1e-6, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    assert!((volume(&mut opened) - now).abs() < 1e-6, "rebuilt as built here: {} vs {now}", volume(&mut opened));
}

/// The design of `variable-round-on-an-arc-0.67.1.sc`: a cylinder of radius 5 and height 6 cut
/// by a box to the part with x >= 2.5, whose top rim is then an arc of 120 degrees (a rational
/// curve, whose parameter does not run with its angle), rounded with a variable radius from 0.5
/// at (2.5, -4.33, 6) to 0.8 at the other end.
fn arc_rim_variable_round(s: &mut Session) {
    let y = (25.0_f64 - 2.5 * 2.5).sqrt();
    run(s, "solid.cylinder", json!({"radius": 5, "height": 6, "operation": "new"}));
    run(s, "solid.box", json!({"corner": [-6, -6, -1], "length": 8.5, "width": 12, "height": 8, "operation": "cut"}));
    run(s, "solid.fillet", json!({"edges": [[5, 0, 6]], "type": "variable", "start": [2.5, -y, 6], "radius": 0.5, "radius2": 0.8}));
}

/// T-5031: SolidCraft 0.67.1 saved `variable-round-on-an-arc-0.67.1.sc` from the design above,
/// when a variable round's linear law ran linearly in the edge curve's parameter (the part's
/// volume then was 91.38762101234768 mm3: away from the arc's ends and the curve's knots, the
/// radius a share of the way along the parameter is not the radius that share of the way along
/// the arc). This build runs the law along the edge's arc length
/// (the blend family's pending result version, `blend-variable-round-arc-length.txt`), so the
/// saved round is not this build's result: opened, it is shown as saved, the rebuild says the
/// part came out differently and keeps it, and Undo shows it rebuilt, as the design built fresh
/// here.
#[test]
fn a_variable_round_on_an_arc_saved_by_0_67_1_says_it_came_out_differently() {
    let saved_volume = 91.38762101234768;
    let mut fresh = Session::default();
    arc_rim_variable_round(&mut fresh);
    let now = volume(&mut fresh);
    assert!((now - saved_volume).abs() > 1e-6, "run along the arc, the round differs: {now} vs {saved_volume}");

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/variable-round-on-an-arc-0.67.1.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    assert!((volume(&mut opened) - saved_volume).abs() < 1e-9, "shown as 0.67.1 saved it at first");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((volume(&mut opened) - saved_volume).abs() < 1e-9, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    assert!((volume(&mut opened) - now).abs() < 1e-9, "rebuilt as built here: {} vs {now}", volume(&mut opened));
}

/// The design of `chamfered-hole-cones-0.67.1.sc`: a 40 x 40 x 10 plate with an upright hole of
/// radius 5, its top rim chamfered 1 (a cone), then the edge between that cone and the hole's
/// wall chamfered 0.3 (a second cone).
fn upright_hole_chamfered_twice(s: &mut Session) {
    let c = std::f64::consts::FRAC_1_SQRT_2 * 5.0;
    run(s, "solid.box", json!({"corner": [-20, -20, -10], "length": 40, "width": 40, "height": 10}));
    run(s, "solid.cylinder", json!({"base": [0, 0, -15], "axis": [0, 0, 1], "radius": 5, "height": 30, "operation": "cut"}));
    run(s, "solid.chamfer", json!({"edges": [[c, c, 0]], "distance": 1}));
    run(s, "solid.chamfer", json!({"edges": [[c, c, -1]], "distance": 0.3}));
}

/// SolidCraft 0.67.1 saved `chamfered-hole-cones-0.67.1.sc` from the design above, when reading a
/// body back walked its chamfers' cones by a few units in the last place on every read (the
/// reader kept the cone it found in a face's NURBS form with a NURB made again from its numbers,
/// so each write wrote another form). This build keeps such a cone on its written form, so its
/// record reads back the same; the cones' surfaces are the ones the reader found before, and the
/// chamfers the same to rounding. Opened, the design is shown as saved, its recheck keeps it
/// without saying it came out differently, and built fresh it has the same volume.
#[test]
fn chamfered_hole_cones_saved_by_0_67_1_open_and_recheck_as_saved() {
    let saved_volume = 15196.832889955378;
    let mut fresh = Session::default();
    upright_hole_chamfered_twice(&mut fresh);
    let now = volume(&mut fresh);
    assert!((now - saved_volume).abs() < 1e-6 * saved_volume, "built here: {now} vs {saved_volume}");

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfered-hole-cones-0.67.1.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    assert!((volume(&mut opened) - saved_volume).abs() < 1e-6, "shown as 0.67.1 saved it");
    let said = opened.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    assert!((volume(&mut opened) - saved_volume).abs() < 1e-6 * saved_volume, "kept: {}", volume(&mut opened));
}

/// A radius-100, height-20 cylinder, a separate 20 x 20 x 0.01 plate, and a 2 x 1
/// rectangle extruded radially from radius 90. The unnamed To point is at radius 100.4,
/// angle 0.4, z=10; the plate's top is 0.4000001 below it. In 0.67.1 the display
/// cylinder is farther away than the plate, so the parallel plate supplies no ray hit
/// and the extrusion ends at the point's radial level: volume 2 * (100.4 - 90).
/// The exact wall is only 0.4 away and wins here. Integrating its radial coordinate
/// across the rectangle gives sqrt(10000-1) + 10000*asin(1/100) - 180.
#[test]
fn an_unnamed_cylinder_limit_saved_by_0_67_1_says_it_came_out_differently() {
    let cylinder = std::f64::consts::PI * 100.0 * 100.0 * 20.0;
    let plate = 20.0 * 20.0 * 0.01;
    let saved = cylinder + plate + 2.0 * (100.4 - 90.0);
    let rebuilt = cylinder + plate + 9999.0_f64.sqrt() + 10000.0 * cad_geom::det::asin(0.01) - 180.0;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/extrude-unnamed-cylinder-limit-0.67.1.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    assert!((volume(&mut opened) - saved).abs() < 1e-6, "shown as 0.67.1 saved it");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((volume(&mut opened) - saved).abs() < 1e-6, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    assert!((volume(&mut opened) - rebuilt).abs() < 1e-6, "exact cylinder limit: {} vs {rebuilt}", volume(&mut opened));
}
