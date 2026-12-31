use super::*;

/// The one body's name, volume and number of faces.
#[track_caller]
fn holds(s: &mut Session, when: &str, volume: f64) {
    let m = run(s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    assert!(bodies.len() == 1 && bodies[0]["name"] == "Body1" && bodies[0]["faces"] == 5, "{when}: {m}");
    let got = bodies[0]["volume_mm3"].as_f64().unwrap();
    assert!((got - volume).abs() < 1e-3, "{when}: {got} against {volume}");
}

/// A cylinder of radius 100 and height 100 turned `turn` degrees about its own axis, the side past
/// the plane `y + 0.8 z = 70` cut away, and a chamfer of 3.5 on the slanted edge at `x = 95.4`.
fn chamfered(turn: f64) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": 100, "height": 100, "operation": "new"}));
    run(&mut s, "solid.move", json!({"bodies": ["Body1"], "axis": [0, 0, 1], "origin": [0, 0, 0], "angle": format!("{turn} deg")}));
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "F"}));
    run(&mut s, "sketch.line", json!({"points": [[74, -5], [300, -5], [300, 105], [-14, 105], [74, -5]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "F", "distance": 600, "direction": "symmetric", "operation": "cut"}));
    run(&mut s, "solid.chamfer", json!({"edges": [[95.39392, 30, 50]], "distance": 3.5}));
    s
}

/// #36895: `chamfer-on-a-slanted-flat-beside-a-seam-0.69.0.sc`, saved by SolidCraft 0.69.0, is
/// [`chamfered`] with a turn of 217 degrees, which puts the cylinder's seam across the edges beside
/// the chamfered one. The turn leaves the part as it is, but there 0.69.0's chamfer took 919.690 of
/// it, where it took 773.958 at a turn of 35, whose seam is in the part cut away.
///
/// The design opens as saved, the note says Body1 came out differently, and Undo shows the chamfer
/// the part has at a turn of 35: 2143595.471, which 0.69.0 made too.
#[test]
fn a_chamfer_0_69_0_made_too_wide_beside_a_seam_gets_its_size() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-on-a-slanted-flat-beside-a-seam-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    holds(&mut s, "shown as saved", 2143449.740029117);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Body1 came out differently"), "{said}");
    holds(&mut s, "kept as saved", 2143449.740029117);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", 2143595.471);
    holds(&mut chamfered(35.0), "turned 35", 2143595.471);
}

/// The volume of the one body.
#[track_caller]
fn one_body(s: &mut Session) -> f64 {
    let m = run(s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    assert!(bodies.len() == 1 && bodies[0]["closed"] == true, "{m}");
    bodies[0]["volume_mm3"].as_f64().unwrap()
}

/// The inner top arc of the low quarter and the riser's inner upright edge, chamfered 1.
fn chamfer_at_the_step(s: &mut Session) {
    let r = 10.0 * std::f64::consts::SQRT_2;
    run(s, "solid.chamfer", json!({"edges": [[r, r, 5], [0, 20, 7.5]], "distance": 1}));
}

/// #35976: `chamfer-at-a-step-on-a-cylinder-0.69.0.sc`, saved by SolidCraft 0.69.0, is half a ring
/// of radii 20 and 30, its first quarter 5 high and a second quarter 10 high joined to it, so the
/// wall of radius 20 is two faces that meet on a seam under the step. 0.69.0 refused the chamfer of
/// the two edges that meet at the foot of the step.
///
/// The design opens as saved, the rebuild shows Body1 with the chamfer and says so, and Undo shows it
/// as it was saved.
/// The same solid made by cuts, with one face for that wall, takes it too.
///
/// Before the chamfer the half ring is (pi / 4) 500 (5 + 10) = 1875 pi. The arc's chamfer takes a
/// right triangle of legs 1, its centre at radius 20 + 1/3, over a quarter turn: 61 pi / 12. The
/// upright edge's takes about the same triangle over the riser's 5, at least 2.4, and the two run on
/// into the unit cube at the foot, at most 1 more.
#[test]
fn a_chamfer_0_69_0_refused_at_the_foot_of_a_step_on_a_cylinder_builds() {
    let pi = std::f64::consts::PI;
    let sharp = 1875.0 * pi;
    let arc = 61.0 * pi / 12.0;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-at-a-step-on-a-cylinder-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!((one_body(&mut s) - sharp).abs() < 1e-3, "shown as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains(" failed when this design was saved") && said.contains("Body1 is shown as rebuilt"), "{said}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let got = one_body(&mut s);
    assert!(got > sharp - arc - 3.5 && got < sharp - arc - 2.4, "rebuilt: {got}");
    run(&mut s, "edit.undo", json!({}));
    assert!((one_body(&mut s) - sharp).abs() < 1e-3, "as it was saved");

    let mut cut = Session::default();
    run(&mut cut, "solid.cylinder", json!({"radius": 30, "height": 10, "operation": "new"}));
    run(&mut cut, "solid.cylinder", json!({"radius": 20, "height": 10, "operation": "cut"}));
    run(&mut cut, "solid.box", json!({"corner": [-40, -40, -1], "length": 80, "width": 40, "height": 12, "operation": "cut"}));
    run(&mut cut, "solid.box", json!({"corner": [0, -1, 5], "length": 40, "width": 41, "height": 10, "operation": "cut"}));
    chamfer_at_the_step(&mut cut);
    let one_face = one_body(&mut cut);
    assert!((got - one_face).abs() < 1e-3, "one wall or two: {got} against {one_face}");
}
