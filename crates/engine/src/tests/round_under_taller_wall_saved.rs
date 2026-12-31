use super::*;

/// Each body's name, volume and number of faces, in any order (a body kept as saved goes last).
#[track_caller]
fn holds(s: &mut Session, when: &str, want: &[(&str, f64, u64)]) {
    let m = run(s, "inspect.measure", json!({}));
    let got: Vec<(&str, f64, u64)> = m["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| (b["name"].as_str().unwrap(), b["volume_mm3"].as_f64().unwrap(), b["faces"].as_u64().unwrap()))
        .collect();
    let same = got.len() == want.len() && want.iter().all(|w| got.iter().any(|g| g.0 == w.0 && g.2 == w.2 && rel(g.1, w.1) < 1e-8));
    assert!(same, "{when}: {got:?} against {want:?}");
}

/// `round-under-taller-wall-0.69.0.sc`, saved by SolidCraft 0.69.0, is a cylinder of radius 42 and height 5
/// about Z with an arm 2 high out to x = 60. The arm's sides y = 39 and y = -39 run into the cylinder along
/// arcs of radius 10 about (sqrt(303), 49) and its mirror image. The arc and side at y = 39 have a round
/// of 1 along their top edge, and a pin of radius 0.15 (Pin) comes down from z = 6 to that round, where it follows
/// the arc. 0.69.0 made the arc's round in two faces with a seam between them.
///
/// Rebuilt, it is the same solid, in one face there or in two, so nothing is said about it.
/// Each side of the arm adds `39 (60 - t)`, the corner under the arc and less the cylinder's part past
/// `x = t`, where the arc touches the cylinder; the round takes 9.515955459281 (derived at the kernel's test
/// `a_round_whose_contact_line_stays_under_the_taller_wall_past_the_last_edge_ends_on_it`). The pin still ends
/// on the round: over its circle `5 - sqrt(1 - (11 - q)^2)`, `q` the distance from the arc's axis, comes to
/// 0.303494926868.
#[test]
fn a_round_0_69_0_made_in_two_faces_rebuilds_the_same_and_a_pin_still_ends_on_it() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/round-under-taller-wall-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let a = 303.0_f64.sqrt();
    let t = a * 42.0 / 52.0;
    let w = a - t;
    let corner = 10.0 * w - 0.5 * (w * (100.0 - w * w).sqrt() + 100.0 * (w / 10.0).det_asin());
    let past = 42.0 * 42.0 * (t / 42.0).det_acos() - t * (42.0 * 42.0 - t * t).sqrt();
    let part = 5.0 * PI * 42.0 * 42.0 + 2.0 * (2.0 * (39.0 * (60.0 - t) + corner) - past) - 9.515955459281;
    let holds = |s: &mut Session, when: &str| {
        for (name, want) in [("B", part), ("Pin", 0.303494926868)] {
            let got = sound_volume(s, name);
            assert!(rel(got, want) < 1e-8, "{when}: {name} {got} against {want}");
        }
        assert_eq!(s.model.state().bodies.len(), 2, "{when}");
    };
    holds(&mut s, "shown as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    holds(&mut s, "kept as saved");
    run(&mut s, "timeline.compute_all", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt");
}

/// #33644: `corner-round-past-a-foot-round-refused-0.69.0.sc`, saved by SolidCraft 0.69.0
/// (`solidcraft-cli run --allow-errors --save`), is an arm 5 high with a boss of radius 18 and height
/// 20 about (-54, -90). The arm is 72 x 25 (y -65 to -40), and below it 36 x 25 (x -72 to -36) down
/// to y = -90 and half the boss's circle. The boss's foot on the arm's top is rounded 5 (`Foot`), and
/// the arm's inner corner (-36, -65) by the parameter `Corner` (`Inner corner`). That was 10, which
/// built, and then 25 - sqrt(205) + 0.01, where the round's edge on the arm's side ends 0.01 past the
/// point where the foot round starts. 0.69.0 refused it and saved the arm without it.
///
/// The arm is `5 (1800 + 900 + 162 pi)` and the boss above it `15 * 324 pi`. The foot round is cut off
/// by the arm's sides, 18 to either side of the boss's axis: at `q` from the axis, 18 to 23, it is
/// `5 - sqrt(25 - (23 - q)^2)` high and `2 asin(18 / q)` of a turn round, together 257.830087629585.
/// The inner corner's round adds `(1 - pi / 4) r^2` along the arm's height; the foot round lies above it.
///
/// The design opens as saved, then shows the round, the note naming the step that builds now, and Undo
/// shows it as saved.
#[test]
fn a_corner_round_ending_past_a_foot_round_refused_by_0_69_0_builds_when_opened() {
    let saved = 5.0 * (2700.0 + 162.0 * PI) + 15.0 * 324.0 * PI + 257.830087629585;
    let radius = 25.0 - 205.0_f64.sqrt() + 0.01;
    let rebuilt = saved + 5.0 * (1.0 - PI / 4.0) * radius * radius;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/corner-round-past-a-foot-round-refused-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(rel(volume(&mut s), saved) < 1e-9, "shown as saved: {} against {saved}", volume(&mut s));
    assert!(s.model.results.iter().any(|r| r.name == "Inner corner" && r.error.is_some()), "0.69.0 refused the round");
    let said = s.settle_recheck(true).join(" ");
    let refused: Vec<_> = s.model.results.iter().filter_map(|r| r.error.as_ref().map(|e| format!("{}: {e}", r.name))).collect();
    assert!(refused.is_empty(), "this build refuses it too: {refused:?}");
    crate::tests::rebuilt_then_undone(&mut s, &said, "Arm");
    assert!(rel(volume(&mut s), saved) < 1e-9, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.redo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert!(rel(volume(&mut s), rebuilt) < 1e-9, "rebuilt: {} against {rebuilt}", volume(&mut s));
}

/// The arm of #33644 as three joined bodies: 36 x 45 and 76 x 20, both 5 high, and a boss of radius 18
/// and height 25 about the origin, its foot on the arm rounded 5. The inner corner (18, 25) is
/// chamfered by 10.6972, which ends 0.015 past the point where the foot round starts, and the wall at
/// y = 45, 76 x 5, is then moved out by 1. Every release up to 0.70.0 builds both.
///
/// The arm is `5 (1620 + 800 + 162 pi)`, the boss above it `20 * 324 pi`, the foot round
/// 257.830087629585 (as in the design above), the chamfer `5 * 10.6972^2 / 2` and the moved wall 380.
fn chamfered_past_a_foot_round_and_offset() -> f64 {
    5.0 * (2420.0 + 162.0 * PI) + 20.0 * 324.0 * PI + 257.830087629585 + 2.5 * 10.6972 * 10.6972 + 380.0
}

#[test]
fn a_wall_moves_after_a_corner_chamfer_just_past_a_foot_round() {
    let mut s = Session::default();
    for (command, params) in [
        ("solid.box", json!({"corner": [-18, 0, 0], "length": 36, "width": 45, "height": 5, "operation": "new", "body_name": "A"})),
        ("solid.box", json!({"corner": [-18, 25, 0], "length": 76, "width": 20, "height": 5, "operation": "new", "body_name": "B"})),
        ("solid.cylinder", json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": 18, "height": 25, "operation": "new", "body_name": "D"})),
        ("solid.combine", json!({"target": "A", "tools": ["B", "D"], "operation": "join"})),
        ("solid.fillet", json!({"edges": [[0, 18, 5]], "radius": 5})),
        ("solid.chamfer", json!({"edges": [[18, 25, 2.5]], "distance": 10.6972})),
        ("solid.offset_face", json!({"faces": [[0, 45, 2.5]], "distance": 1})),
    ] {
        run(&mut s, command, params);
    }
    let want = chamfered_past_a_foot_round_and_offset();
    assert!(rel(volume(&mut s), want) < 1e-9, "{} against {want}", volume(&mut s));
}

/// An arm of the same kind, turned in space, its chamfer 0.032 past the foot round's start: the wall
/// still moves out by 2 after it, as in every release up to 0.70.0.
///
/// The arm is 15.636 high: 19.878 x 58.387, 44.439 x 29.997 beside it, and half a disc of radius
/// 9.939. The boss is 19.7905 above it. The foot round of 6.527, between the arm's two walls, is
/// the integral of `(6.527 - sqrt(6.527^2 - (p - 16.466)^2)) p (pi - 2 acos(9.939 / p))` over p from
/// 9.939 to 16.466: 228.643940964. The chamfer adds `15.293959971115262^2 / 2` and the moved wall
/// 64.317 x 2, both 15.636 high.
#[test]
fn a_wall_moves_after_a_corner_chamfer_a_little_further_past_a_foot_round() {
    let mut s = Session::default();
    for (command, params) in [
        (
            "solid.box",
            json!({"corner": [-59.339, 31.128, -146.778], "length": 19.878, "width": 58.387, "height": 15.636, "operation": "new", "body_name": "A"}),
        ),
        (
            "solid.box",
            json!({"corner": [-103.778, 59.518, -146.778], "length": 64.317, "width": 29.997, "height": 15.636, "operation": "new", "body_name": "B"}),
        ),
        ("sketch.create", json!({"plane": "XY", "offset": -146.778, "name": "T"})),
        ("sketch.circle.center", json!({"center": [-49.4, 31.128], "radius": 9.939})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "T", "distance": 35.4265, "operation": "new", "body_name": "D"})),
        ("solid.combine", json!({"target": "A", "tools": ["B", "D"], "operation": "join"})),
        ("solid.move", json!({"bodies": ["A"], "origin": [-49.4, 31.128, -146.778], "axis": [0.69, 0.39, -0.82], "angle": "30.71 deg"})),
        ("solid.fillet", json!({"edges": [[-43.685201671125874, 34.46573472881463, -129.47283244980383]], "radius": 6.527})),
        ("solid.chamfer", json!({"edges": [[-46.31845653851519, 56.67825742349546, -129.35429831269786]], "distance": 15.293959971115262})),
        ("solid.offset_face", json!({"faces": [[-28.094410876025712, 80.60768240555551, -122.75954191011108]], "distance": 2})),
    ] {
        run(&mut s, command, params);
    }
    let r = 9.939;
    let d = 15.293959971115262;
    let arm = 19.878 * 58.387 + 44.439 * 29.997 + PI * r * r / 2.0;
    let want = 15.636 * (arm + d * d / 2.0 + 2.0 * 64.317) + 19.7905 * PI * r * r + 228.643940964;
    assert!(rel(volume(&mut s), want) < 1e-8, "{} against {want}", volume(&mut s));
}

/// The same steps saved by the SolidCraft 0.70.0 release
/// (`corner-chamfer-past-a-foot-round-then-offset-0.70.0.sc`) open and rebuild with the wall moved.
#[test]
fn a_corner_chamfer_past_a_foot_round_and_an_offset_saved_by_0_70_0_rebuild() {
    let want = chamfered_past_a_foot_round_and_offset();
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/corner-chamfer-past-a-foot-round-then-offset-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(rel(volume(&mut s), want) < 1e-9, "shown as saved: {} against {want}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    let refused: Vec<_> = s.model.results.iter().filter_map(|r| r.error.as_ref().map(|e| format!("{}: {e}", r.name))).collect();
    assert!(refused.is_empty(), "refused on rebuild: {refused:?}");
    assert!(!said.contains("came out differently"), "{said}");
    assert!(rel(volume(&mut s), want) < 1e-9, "rebuilt: {} against {want}", volume(&mut s));
}

/// A plate 82 x 60 x 10 with a wall 6 high on it. The wall's foot leaves the plate's edge y = 0 at x = 0 on an
/// arc of radius 50, for 0.1 radians, and goes on straight to the plate's end x = 22. The edge from there on has a
/// round of 4: at the end x = 22 its contact line is still under the wall, under the straight part and not the arc.
///
/// The volume without the round, and what the round takes off. At the depth `d = 4 (1 - cos t)` in from the edge the
/// round is `4 (1 - sin t)` high and runs from the wall, `sqrt(100 d - d^2)` from the touch point along the arc and
/// then straight, to the plate's end, as long as the wall is not past it.
fn plate_under_a_wall_that_goes_on_straight() -> (f64, f64) {
    let (big, turn, len, r) = (50.0_f64, 0.1_f64, 22.0_f64, 4.0_f64);
    let (end, up) = (big * turn.det_sin(), big * (1.0 - turn.det_cos()));
    let far = up + (len - end) * turn.det_tan();
    let under_the_arc = big * end - 0.5 * (end * (big * big - end * end).sqrt() + big * big * turn);
    let sharp = 49200.0 + 6.0 * (82.0 * 60.0 - under_the_arc - 0.5 * (len - end) * (up + far));
    let step = 0.5 * PI / 4000.0;
    let taken = (0..4000)
        .map(|i| {
            let (sin, cos) = ((f64::from(i) + 0.5) * step).det_sin_cos();
            let d = r * (1.0 - cos);
            let wall = if d < up { (2.0 * big * d - d * d).sqrt() } else { end + (d - up) / turn.det_tan() };
            r * (1.0 - sin) * (len - wall).max(0.0) * r * sin * step
        })
        .sum::<f64>();
    assert!((taken - 38.5928).abs() < 1e-3, "{taken}");
    (sharp, sharp - taken)
}

/// The round of [`plate_under_a_wall_that_goes_on_straight`].
#[test]
fn a_round_under_a_wall_that_goes_on_straight_builds() {
    let (sharp, rounded) = plate_under_a_wall_that_goes_on_straight();
    let end = [4.991670832341408, 0.249791736098712];
    let mut s = Session::default();
    for (command, params) in [
        ("solid.box", json!({"corner": [-60, 0, 0], "length": 82, "width": 60, "height": 10, "operation": "new", "body_name": "Plate"})),
        ("sketch.create", json!({"plane": "XY", "name": "Wall"})),
        ("sketch.line", json!({"points": [[-60, 0], [0, 0]]})),
        ("sketch.arc.three_point", json!({"start": [0, 0], "through": [2.498958463533951, 0.06248698025159], "end": end})),
        ("sketch.line", json!({"points": [end, [22, 1.9563168658571382], [22, 60], [-60, 60], [-60, 0]]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "Wall", "distance": 16, "operation": "join"})),
    ] {
        run(&mut s, command, params);
    }
    assert!((volume(&mut s) - sharp).abs() < 1e-3, "{} against {sharp}", volume(&mut s));
    run(&mut s, "solid.fillet", json!({"edges": [[13.2, 0, 10]], "radius": 4, "tangent_chain": false}));
    assert!((volume(&mut s) - rounded).abs() < 1e-3, "{} against {rounded}", volume(&mut s));
}

/// `round-under-a-wall-carried-on-0.69.0.sc`, the same part saved by the SolidCraft 0.69.0 release CLI, opens
/// and rebuilds with its round.
#[test]
fn a_round_under_a_wall_that_goes_on_straight_saved_by_0_69_0_rebuilds() {
    let (_, rounded) = plate_under_a_wall_that_goes_on_straight();
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/round-under-a-wall-carried-on-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    holds(&mut s, "shown as saved", &[("Plate", 78566.34924801285, 10)]);
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    run(&mut s, "timeline.compute_all", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert!((volume(&mut s) - rounded).abs() < 1e-3, "rebuilt: {} against {rounded}", volume(&mut s));
}
