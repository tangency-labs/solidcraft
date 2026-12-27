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

/// The hole of [`hole_rim_chamfered`]: its axis at `(HOLE_X, HOLE_Y)`, of radius `HOLE_R`.
const HOLE_X: f64 = 5.719_804_520_126_89;
const HOLE_Y: f64 = 11.088;
const HOLE_R: f64 = 4.032;

/// A 45 x 30 x 15 block with its top edge at `x = 0` chamfered 8.288, turned `turn` degrees about
/// the upright line the hole is then drilled along, the hole, and a chamfer of `distance` on the
/// hole's rim on the slanted face, picked `turn` degrees on from where it was.
fn hole_rim_chamfered(turn: f64, distance: f64) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 45, "width": 30, "height": 15, "operation": "new", "body_name": "A"}));
    run(&mut s, "solid.chamfer", json!({"edges": [[0, 15, 15]], "distance": 8.288}));
    if turn != 0.0 {
        run(&mut s, "solid.move", json!({"bodies": ["A"], "axis": [0, 0, 1], "origin": [HOLE_X, HOLE_Y, 0], "angle": format!("{turn} deg")}));
    }
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [HOLE_X, HOLE_Y, -1], "axis": [0, 0, 1], "radius": HOLE_R, "height": 40, "operation": "cut", "targets": ["A"]}),
    );
    let at = (90.0 + turn).to_radians();
    let pick = [HOLE_X + HOLE_R * cad_geom::det::cos(at), HOLE_Y + HOLE_R * cad_geom::det::sin(at), 6.712 + HOLE_X];
    run(&mut s, "solid.chamfer", json!({"edges": [pick], "distance": distance}));
    s
}

/// The volume of [`hole_rim_chamfered`] before the rim's chamfer. The block is 45 x 30 x 15 less
/// the corner 30 x 8.288^2 / 2. The slanted face is `z = z0 + u` with `u = x - HOLE_X` and
/// `z0 = 6.712 + HOLE_X`, the top `u = h = 15 - z0`. The hole takes `min(z0 + u, 15)` over its
/// disc: `pi r^2 z0`, `u` summing to nothing over the disc, less `u - h` over the part past
/// `u = h`, which is `2 s^3 / 3 - h (r^2 acos(h / r) - h s)` with `s = sqrt(r^2 - h^2)`.
fn hole_drilled() -> f64 {
    let (r, z0) = (HOLE_R, 6.712 + HOLE_X);
    let h = 15.0 - z0;
    let s = (r * r - h * h).sqrt();
    let past = 2.0 * s * s * s / 3.0 - h * (r * r * cad_geom::det::acos(h / r) - h * s);
    45.0 * 30.0 * 15.0 - 30.0 * 8.288 * 8.288 / 2.0 - (std::f64::consts::PI * r * r * z0 - past)
}

/// What chamfers of 1.444, 1.0, and 0.6 take off that rim. At the angle `f` round the hole the
/// wall and the slanted face have their outward normals `b` apart, `cos b = cos f / sqrt(2)`, so a
/// chamfer of distance `d` touches both where a ball of radius `d / tan(b / 2)` inside the material
/// does, its centre in the upright half-plane at `f`. The straight lines between the two touching
/// points make the chamfer's face. These are the volumes between it and the two faces, below the
/// top at `z = 15`, integrated round the hole from that alone, not read from a build. The rim runs
/// on past the slanted face's edge until the chamfer is above the top.
const TAKEN_1_444: f64 = 25.834;
const TAKEN_1_0: f64 = 11.773;
const TAKEN_0_6: f64 = 4.038;

/// #38020: `turn` moves the hole's seam round the rim. At turns of 0, 20, and 80 it lies on the
/// top face's rim under the chamfer's end, and at 180, 240, 280, and 320 it splits the slanted rim
/// into two long pieces: the chamfer took from 8.153 to 19.234 there, where it takes 25.834. At 40
/// and 340 it was right. The chamfer is one face, beside the eight of the drilled block, or two
/// where the seam cuts the slanted rim.
///
/// The rim's end is 50.43 degrees round from +X, and the seam 35.13 less the turn. On the wall the
/// chamfer runs on past the rim's end, back to 4.88 degrees for 1.444 and to 25.02 for 1.0, where
/// its lower line is level with the top. So it runs over the seam at turns up to 30 and from 45 on
/// (from the rim's other end) for 1.444, and at 10 for 1.0, though the seam is up to 45 degrees
/// from the rim's end.
#[test]
fn a_chamfer_on_a_holes_rim_has_its_size_where_its_end_runs_over_the_seam() {
    for turn in [0.0, 20.0, 25.0, 30.0, 40.0, 45.0, 50.0, 80.0, 180.0, 240.0, 280.0, 320.0, 340.0] {
        let mut s = hole_rim_chamfered(turn, 1.444);
        let m = run(&mut s, "inspect.measure", json!({}));
        let faces = m["total"]["faces"].as_u64().unwrap();
        let cut = (180.0..=320.0).contains(&turn);
        assert!(faces == 9 || (cut && faces == 10), "turned {turn}: {m}");
        let got = hole_drilled() - volume(&mut s);
        assert!((got - TAKEN_1_444).abs() < 2e-3, "turned {turn}: took {got}");
    }
    let got = hole_drilled() - volume(&mut hole_rim_chamfered(10.0, 1.0));
    assert!((got - TAKEN_1_0).abs() < 2e-3, "1.0, turned 10: took {got}");
    let got = hole_drilled() - volume(&mut hole_rim_chamfered(0.0, 0.6));
    assert!((got - TAKEN_0_6).abs() < 2e-3, "0.6, short of the seam: took {got}");
}

/// #38020: `chamfer-hole-rim-past-a-seam-0.69.0.sc`, saved by SolidCraft 0.69.0, is
/// [`hole_rim_chamfered`] with no turn and a distance of 1.444, the chamfer 0.69.0 made too
/// narrow. The design opens as saved, the note says A came out differently, and Undo shows the
/// chamfer of its set size.
#[test]
fn a_chamfer_0_69_0_made_too_narrow_past_a_seam_gets_its_size() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-hole-rim-past-a-seam-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = 18580.323660336857;
    assert!((volume(&mut s) - saved).abs() < 1e-6, "shown as saved: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("A came out differently"), "{said}");
    assert!((volume(&mut s) - saved).abs() < 1e-6, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let got = hole_drilled() - volume(&mut s);
    assert!((got - TAKEN_1_444).abs() < 2e-3, "rebuilt: took {got}");
}

/// #39562: `chamfer-in-under-a-post-0.72.0.sc`, saved by SolidCraft 0.72.0: a cylinder of radius
/// 10.082 and height 6.468, a round post of radius 2.763 joined on its top near the rim, and the rim
/// chamfered 1.512, in under the post. 0.72.0 cut away what the post stands on, all of the ring.
///
/// The design opens as saved, the note says the part came out differently, and Undo shows the
/// chamfer that stops at the post's side, which also follows a new distance. Both volumes are the
/// two cylinders less the ring's section integrated outside the post's circle.
#[test]
fn a_chamfer_0_72_0_cut_in_under_a_post_stops_at_the_post_when_built_again() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-in-under-a-post-0.72.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let holds = |s: &mut Session, when: &str, volume: f64, faces: u64| {
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{when}: {:?}", s.model.results);
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert!(bodies.len() == 1 && bodies[0]["faces"] == faces, "{when}: {m}");
        let got = bodies[0]["volume_mm3"].as_f64().unwrap();
        assert!((got - volume).abs() < 1e-5, "{when}: {got} against {volume}");
    };
    holds(&mut s, "shown as saved", 2_096.842_710_9, 7);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    run(&mut s, "edit.undo", json!({}));
    holds(&mut s, "built again", 2099.1917257, 6);
    run(&mut s, "timeline.edit", json!({"feature": "Chamfer1", "set": {"distance": 1.0}}));
    holds(&mut s, "a chamfer of 1", 2135.6734542, 6);
}

/// #4055: `chamfer-in-under-a-pin-0.73.0.sc`, saved by SolidCraft 0.73.0: a bar 100 x 20 x 15 joined
/// on a pin of radius 8 and height 30, and the bar's bottom edge 10 from the pin's axis chamfered 3,
/// in over the pin. 0.73.0 took the chamfer's whole triangle, 450, and left a strip of the pin's top.
///
/// The design opens as saved, the note says the part came out differently, and Undo shows the
/// chamfer that leaves what lies on the pin: 2.1045088 more, the triangle's height integrated over
/// the pin's circle past the leg's end.
#[test]
fn a_chamfer_0_73_0_cut_in_over_a_pin_stops_at_the_pin_when_built_again() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-in-under-a-pin-0.73.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let holds = |s: &mut Session, when: &str, volume: f64, faces: u64| {
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{when}: {:?}", s.model.results);
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert!(bodies.len() == 1 && bodies[0]["faces"] == faces, "{when}: {m}");
        let got = bodies[0]["volume_mm3"].as_f64().unwrap();
        assert!((got - volume).abs() < 1e-5, "{when}: {got} against {volume}");
    };
    holds(&mut s, "shown as saved", 35_581.857_894_9, 10);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    holds(&mut s, "kept as saved", 35_581.857_894_9, 10);
    run(&mut s, "edit.undo", json!({}));
    holds(&mut s, "built again", 35_583.962_403_7, 9);
}
