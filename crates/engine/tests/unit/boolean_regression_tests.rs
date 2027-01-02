//! Booleans that failed, panicked or hung, replayed from the scripts in
//! `examples/regressions/` (each script's description says what went wrong).

use cad_geom::det::DetMath;
use cad_values::Vec3;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;
use std::path::Path;

use crate::Session;

/// Runs in PR CI as well as the heavier fixed-seed suite. Two pattern copies are
/// disconnected, and one cylinder overlaps the block by half its volume.
#[test]
fn partial_face_contact_pattern_has_analytic_material() {
    // Repeated construction exposes re-imprinting a cylinder through both of its
    // side faces, which can create a redundant arc along the first imprint.
    for _ in 0..8 {
        check_partial_face_contact_pattern();
    }
}

fn check_partial_face_contact_pattern() {
    let s = replay(include_str!("../../../../examples/regressions/partial_face_contact_pattern.json"));
    let (mut volume, mut area, mut shells) = (0.0, 0.0, 0);
    for b in &s.model.state().bodies {
        assert!(b.body.validity().is_empty(), "{:?}", b.body.validity());
        let m = b.body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-5)).unwrap().measure();
        volume += m.volume;
        area += m.area;
        shells += b.body.shell_count();
    }
    let expected_volume = 25.0 * 47.5 * 37.5 + 3.5 * std::f64::consts::PI * 25.0 * 2.5;
    let expected_area = 2.0 * (25.0 * 47.5 + 25.0 * 37.5 + 47.5 * 37.5) + 237.5 * std::f64::consts::PI - 25.0;
    assert!((volume - expected_volume).abs() < 0.02, "{volume} expected {expected_volume}");
    assert!((area - expected_area).abs() < 0.02, "{area} expected {expected_area}");
    assert_eq!(shells, 3);
    println!("#674 volume {volume:.6} / {expected_volume:.6} mm³; area {area:.6} / {expected_area:.6} mm²; {shells} shells");
}

/// A cylinder intersected with a disc carrying a tooth whose corners stand 0.27 mm out of it
/// (radius 16.92 for 16.65): the general boolean can't intersect them, and the sampled answer
/// (the disc is inside the cylinder) used to be kept with a warning, corners and all. The
/// intersection must trim them or fail and leave the body as it was (#3244).
#[test]
fn intersection_never_keeps_material_outside_the_trimming_cylinder() {
    let mut s = crate::session();
    let (a, b) = ([-0.1706475844770042, 7.63270030627277], [0.1706475844770042, 7.63270030627277]);
    for (command, params) in [
        ("solid.cylinder", json!({"radius": 16.65, "height": 5, "body_name": "Base"})),
        ("sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [-1, 0, 0], "y_dir": [0, 0, 1]}})),
        ("sketch.line", json!({"points": [a, [-3, 4.99], [3, 4.99], b]})),
        ("sketch.arc.three_point", json!({"start": b, "through": [0, 7.7], "end": a})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"distance": 1.6875953835063608, "start_offset": 14.962404616493638, "operation": "join", "targets": ["Base"]})),
    ] {
        s.execute(command, &params).unwrap();
    }
    let before = volume(&s, "Base");
    let r = s.execute("solid.cylinder", &json!({"radius": 16.65, "height": 14.59, "operation": "intersect", "targets": ["Base"]}));
    let state = s.model.state();
    let reach = state
        .body("Base")
        .unwrap()
        .body
        .mesh(&solidcraft_kernel::MeshTolerance::chord(1e-3))
        .unwrap()
        .positions
        .iter()
        .map(|p| p.x.det_hypot(p.y))
        .fold(0.0, f64::max);
    match r {
        Ok(_) => assert!(reach < 16.65 + 1e-2, "kept material out to radius {reach}"),
        Err(e) => assert!((volume(&s, "Base") - before).abs() < 1e-9 && reach > 16.9, "{e}"),
    }
}

fn replay(script: &str) -> Session {
    let mut s = crate::session();
    let script: Value = serde_json::from_str(script).unwrap();
    s.run_script(&script).unwrap();
    s
}

fn volume(s: &Session, body: &str) -> f64 {
    s.model.state().body(body).map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).unwrap_or(0.0)
}

/// #29879: a right triangle 15 wide and 20 high, its upright side `gap` from an axis, revolved
/// a full turn, which leaves a hole of radius `gap` down the middle. By Pappus its volume is the
/// triangle's area, 150, times the path of its centroid, `gap + 5` from the axis:
/// 2 pi (gap + 5) 150. Sketched and turned at (100000, -200000, 50000), the 0.001 row was refused
/// when the revolve's result was read back ("flat arrays: face 1: a NURBS form that is not its
/// analytic surface"); the same row at the origin, and the 0.01 row at that place, built. The
/// rows replay the issue's script with only the gap and the place changed.
#[test]
fn a_thin_hole_revolved_far_from_the_origin_measures() {
    let measured = |at: [f64; 3], gap: f64, far: f64| {
        let script = json!({"commands": [
            {"command": "sketch.create", "params": {"plane": {"origin": at, "x_dir": [1.0, 0.0, 0.0], "y_dir": [0.0, -0.0, -1.0]}, "name": "sk0"}},
            {"command": "sketch.line", "params": {"points": [[gap, -0.0], [far, -0.0], [gap, -20.0]], "closed": true}},
            {"command": "sketch.finish", "params": {}},
            {"command": "solid.revolve", "params": {"sketch": "sk0", "axis": {"origin": at, "dir": [0.0, 0.0, 1.0]}, "angle": "360.0 deg", "operation": "new", "name": "A", "body_name": "A"}}
        ]});
        let s = replay(&script.to_string());
        let state = s.model.state();
        let body = &state.body("A").unwrap().body;
        match solidcraft_kernel::measure(body) {
            Ok(m) => m.volume,
            Err(e) => panic!("gap {gap} at {at:?}: {e:?}"),
        }
    };
    let away = [100000.0, -200000.0, 50000.0];
    for (at, gap, far) in [([0.0; 3], 0.001, 15.001), (away, 0.001, 15.001), (away, 0.01, 15.01)] {
        let want = 2.0 * std::f64::consts::PI * (gap + 5.0) * 150.0;
        let got = measured(at, gap, far);
        assert!((got - want).abs() <= 1e-10 * want, "gap {gap} at {at:?}: volume {got}, want {want}");
    }
}

/// #29904: a hole whose rim ends a hair inside a round's edge. A round plate (radius 40 m, 8 m
/// thick) with a tapered boss (radius 20 m to 14.6 m, 24 m high), its foot rounded to 4 m and its
/// top rim to 3 m, which leaves a flat of radius 12200, drilled down the axis with a hole `ring`
/// smaller in radius than that flat. At (100000, -200000, 50000) the 0.00002 and 0.00003 rings
/// were refused ("Bad Gap", 2e-11 over the tolerance): the hole's cylinder was worked back out of
/// its NURBS form with its axis tilted by rounding, and the rim's vertex then sat 1.9e-10 farther
/// from it than written. The same part at the origin built. The rows replay the issue's script
/// with only the ring and the place changed. #32351's second script (the rounds, then the hole,
/// at scale 1000 at the same place) is the first row. The last two drill the hole up from the
/// plate's base instead, so its cylinder is written with the axis reversed: far out it was
/// refused the same way; at the origin it built.
///
/// The volume by hand, a solid of revolution: pi times the integral of r² dz round the profile.
/// The boss's side leans in by 5400 over 24000, beta = atan(9/40) from the axis (sin 9/41, cos
/// 40/41), so a round of radius r meets both its faces 0.8 r from their corner. The foot round's
/// centre is at radius 23200, 12000 above the plate's base, its arc from -90° to beta - 180°; the
/// top round's is at radius 12200, 29000 up, its arc from beta to 90°. The plate's wall adds
/// 40000² 8000, and the hole takes (12200 - ring)² 32000. A ring 0.00001 wider adds 24529 mm³, 500
/// times what the check allows.
#[test]
fn a_hole_a_hair_inside_a_rounds_edge_far_from_the_origin_builds() {
    let far = [100000.0, -200000.0, 50000.0];
    for (at, ring, up, by_hand) in [
        (far, 0.00002, false, 48156636807227.806),
        (far, 0.00003, false, 48156636831757.36),
        (far, 0.0001, false, 48156637003464.25),
        ([0.0; 3], 0.00002, false, 48156636807227.806),
        (far, 0.00002, true, 48156636807227.806),
        ([0.0; 3], 0.00002, true, 48156636807227.806),
    ] {
        let [x, y, z] = at;
        let (from, down) = if up { (z, 1.0) } else { (z + 32000.0, -1.0) };
        let script = json!({"commands": [
            {"command": "solid.cylinder", "params": {"radius": 40000.0, "height": 8000.0, "base": at, "axis": [0, 0, 1], "operation": "new", "name": "A", "body_name": "A"}},
            {"command": "solid.cone", "params": {"radius": 20000.0, "top_radius": 14600.0, "height": 24000.0, "base": [x, y, z + 8000.0], "axis": [0, 0, 1], "operation": "join", "name": "B", "targets": ["A"]}},
            {"command": "solid.fillet", "params": {"edges": [[x + 12000.0, y + 16000.0, z + 8000.0]], "radius": 4000.0, "body": "A"}},
            {"command": "solid.fillet", "params": {"edges": [[x + 8760.0, y + 11680.0, z + 32000.0]], "radius": 3000.0, "body": "A"}},
            {"command": "solid.hole", "params": {"position": [x, y, from], "direction": [0.0, 0.0, down], "diameter": 24400.0 - 2.0 * ring, "targets": ["A"], "type": "simple"}}
        ]});
        let mut s = crate::session();
        if let Err(e) = s.run_script(&script) {
            panic!("ring {ring} at {at:?}, drilled up {up}: {e}");
        }
        assert_eq!(s.model.state().bodies.len(), 1, "ring {ring} at {at:?}, drilled up {up}");
        let got = volume(&s, "A");
        assert!((got - by_hand).abs() <= 1e-12 * by_hand, "ring {ring} at {at:?}, drilled up {up}: volume {got}, by hand {by_hand}");
    }
}

/// Beside #29904: ordinary round features in a 60 by 60 by 10 plate build at the origin and about
/// 100 m out, as they did before a cylinder read back could keep its written axis. The holes of
/// diameter 3 at the first two far places are ones whose written cylinder the kernel's own check of
/// a surface refuses there, so the cylinder worked out of the NURBS form has to stay. The volume by
/// hand: 36000, less pi d²/4 10 for a hole, less pi 10 (4² + 4 6 + 6²) / 3 for the tapered hole,
/// plus pi 7² 12 for the boss.
#[test]
fn ordinary_round_features_far_from_the_origin_still_build() {
    use std::f64::consts::PI;
    for [x, y, z] in [[0.0; 3], [100400.0, -200000.0, 50000.0], [100000.0, -200000.0, 50000.0], [-73210.5, 41234.7, 88000.3]] {
        let hole = |diameter: f64| json!({"command": "solid.hole", "params": {"position": [x + 10.0, y + 10.0, z + 10.0], "direction": [0, 0, -1], "diameter": diameter, "targets": ["A"], "type": "simple"}});
        let taper = json!({"command": "solid.cone", "params": {"radius": 4.0, "top_radius": 6.0, "height": 10.0, "base": [x + 15.0, y + 45.0, z], "axis": [0, 0, 1], "operation": "cut", "targets": ["A"]}});
        let boss = json!({"command": "solid.cylinder", "params": {"radius": 7.0, "height": 12.0, "base": [x + 45.0, y + 45.0, z + 10.0], "axis": [0, 0, 1], "operation": "join", "targets": ["A"]}});
        for (what, feature, by_hand) in [
            ("hole of 3", hole(3.0), 36000.0 - PI * 22.5),
            ("hole of 10", hole(10.0), 36000.0 - PI * 250.0),
            ("tapered hole", taper, 36000.0 - PI * 760.0 / 3.0),
            ("boss", boss, 36000.0 + PI * 588.0),
        ] {
            let script = json!({"commands": [
                {"command": "solid.box", "params": {"length": 60, "width": 60, "height": 10, "corner": [x, y, z], "operation": "new", "name": "A", "body_name": "A"}},
                feature
            ]});
            let mut s = crate::session();
            if let Err(e) = s.run_script(&script) {
                panic!("{what} at {:?}: {e}", [x, y, z]);
            }
            let got = volume(&s, "A");
            assert!((got - by_hand).abs() <= 1e-9 * by_hand, "{what} at {:?}: volume {got}, by hand {by_hand}", [x, y, z]);
        }
    }
}

/// #38997: parts at (100000, -200000, 50000) whose cylinder faces the reader finds in their NURBS
/// forms a few 1e-11 off the cylinders written (radius or position, by the coordinates' rounding)
/// build as they did before #29904, which reads such a face on the cylinder written. The rounds'
/// vertices lie on the found cylinders and miss the written ones by 2e-11 over their tolerance, so
/// those faces are read on the found ones ("Bad Gap" before). The check refused the cut, the
/// intersection and the hole of the others on the written cylinders ("Face missing PoleVertex", a
/// zero-length edge), and they build tried again with their operands read on the found ones. The
/// first row is also made at the origin, where it always built.
///
/// The volumes by hand (two rows give a range: the corpus's bounds for a body whose exact volume
/// needs an elliptic integral or a thin wedge of the round):
/// - four upright edges of a 60 x 40 x 25 block rounded to r = 20 - 2e-5: 60000 - (4 - pi) r^2 25,
///   and the same block 1000 times larger;
/// - Viviani's window, a ball of radius 10 and a cylinder of radius 5 whose axis is 5.00001 out;
/// - a round of 0.08 on a 0.6 x 0.4 x 0.25 block, then a hole of radius 0.05 whose rim runs 0.0001
///   onto it;
/// - a plate with a tapered boss, its foot and top rims rounded, then a bore 0.00002 inside the top
///   round.
#[test]
fn far_parts_refused_on_the_written_cylinders_build() {
    use std::f64::consts::PI;
    let [x, y, z] = [100000.0, -200000.0, 50000.0];
    let block = |at: [f64; 3], s: f64| json!({"command": "solid.box", "params": {"length": 60.0 * s, "width": 40.0 * s, "height": 25.0 * s, "corner": at, "operation": "new", "name": "A", "body_name": "A"}});
    let uprights = |[x, y, z]: [f64; 3], s: f64, radius: f64| json!({"command": "solid.fillet", "params": {"edges": [[x + 60.0 * s, y + 40.0 * s, z + 12.5 * s], [x, y + 40.0 * s, z + 12.5 * s], [x, y, z + 12.5 * s], [x + 60.0 * s, y, z + 12.5 * s]], "radius": radius, "body": "A"}});
    let rounded = |at: [f64; 3], s: f64| {
        (vec![block(at, s), uprights(at, s, 19.99998 * s)], 60000.0 * s * s * s - (4.0 - PI) * (19.99998 * s) * (19.99998 * s) * 25.0 * s)
    };
    let (small, small_v) = rounded([x, y, z], 1.0);
    let (origin, origin_v) = rounded([0.0; 3], 1.0);
    let (large, large_v) = rounded([x, y, z], 1000.0);
    let viviani = vec![
        json!({"command": "solid.sphere", "params": {"center": [x, y, z], "radius": 10.0, "operation": "new", "name": "A", "body_name": "A"}}),
        json!({"command": "solid.cylinder", "params": {"radius": 5.0, "height": 30.0, "base": [x + 5.00001, y, z - 15.0], "axis": [0, 0, 1], "operation": "intersect", "name": "B", "targets": ["A"]}}),
    ];
    let round_then_hole = vec![
        json!({"command": "solid.box", "params": {"length": 0.6, "width": 0.4, "height": 0.25, "corner": [x, y, z], "operation": "new", "name": "A", "body_name": "A"}}),
        json!({"command": "solid.fillet", "params": {"edges": [[x + 0.6, y, z + 0.125]], "radius": 0.08, "body": "A"}}),
        json!({"command": "solid.cylinder", "params": {"radius": 0.05, "height": 0.4, "base": [x + 0.4701, y, z + 0.125], "axis": [0, 1, 0], "operation": "cut", "name": "H", "targets": ["A"]}}),
    ];
    let boss = vec![
        json!({"command": "solid.cylinder", "params": {"radius": 0.4, "height": 0.08, "base": [x, y, z], "axis": [0, 0, 1], "operation": "new", "name": "A", "body_name": "A"}}),
        json!({"command": "solid.cone", "params": {"radius": 0.2, "top_radius": 0.146, "height": 0.24, "base": [x, y, z + 0.08], "axis": [0, 0, 1], "operation": "join", "name": "B", "targets": ["A"]}}),
        json!({"command": "solid.fillet", "params": {"edges": [[x + 0.12, y + 0.16, z + 0.08]], "radius": 0.04, "body": "A"}}),
        json!({"command": "solid.fillet", "params": {"edges": [[x + 0.0876, y + 0.1168, z + 0.32]], "radius": 0.03, "body": "A"}}),
        json!({"command": "solid.hole", "params": {"position": [x, y, z + 0.32], "direction": [0.0, 0.0, -1.0], "diameter": 0.24396, "targets": ["A"], "type": "simple"}}),
    ];
    for (what, commands, low, high) in [
        ("rounds of 19.99998", small, small_v, small_v),
        ("rounds of 19.99998 at the origin", origin, origin_v, origin_v),
        ("rounds of 19999.99998", large, large_v, large_v),
        ("Viviani's window", viviani, 1205.504877342545, 1205.5048801738303),
        ("hole onto a round", round_then_hole, 0.056515044407846125, 0.05651504440787247),
        ("bore inside a boss's top round", boss, 0.04816154226713268, 0.04816154226713268),
    ] {
        let script = json!({ "commands": commands });
        let mut s = crate::session();
        if let Err(e) = s.run_script(&script) {
            panic!("{what}: {e}");
        }
        let state = s.model.state();
        assert_eq!(state.bodies.len(), 1, "{what}");
        let body = &state.body("A").unwrap().body;
        assert!(body.validity().is_empty(), "{what}: {:?}", body.validity());
        let got = solidcraft_kernel::measure(body).unwrap().volume;
        assert!(got >= low - 1e-9 * low && got <= high + 1e-9 * high, "{what}: volume {got}, by hand {low} to {high}");
    }
}

/// #32254: half a disc of radius r = 15, its straight side `gap` from an axis, turned a full turn
/// about it. The half disc's area is pi r^2 / 2 and its centroid lies gap + 4 r / (3 pi) from the
/// axis, so by Pappus its volume is 4 pi r^3 / 3 + pi^2 r^2 gap, wherever it is made. At
/// (100000, -200000, 50000) the 0.00002 row was refused by the check (SmFace tests 29, 31 and
/// 36 on the wall round the axis); the others built. At (25000, 0, 0) the 0.00002 row is the
/// other way round: its wall fails "Face crosses Seam" as the cylinder written, and passes as
/// the cylinder the reader finds in its NURBS form.
#[test]
fn a_half_disc_revolved_close_to_a_far_axis_is_a_checked_solid() {
    let r = 15.0;
    for at in [[0.0; 3], [1000.0; 3], [25000.0, 0.0, 0.0], [100000.0, -200000.0, 50000.0]] {
        for gap in [0.00002, 0.00003, 0.0001] {
            let script = json!({"commands": [
                {"command": "sketch.create", "params": {"plane": {"origin": at, "x_dir": [1.0, 0.0, 0.0], "y_dir": [0.0, -0.0, -1.0]}, "name": "sk0"}},
                {"command": "sketch.arc.center_point", "params": {"center": [gap, -r], "start": [gap, -2.0 * r], "end": [gap, 0.0]}},
                {"command": "sketch.line", "params": {"points": [[gap, 0.0], [gap, -2.0 * r]]}},
                {"command": "sketch.finish", "params": {}},
                {"command": "solid.revolve", "params": {"sketch": "sk0", "axis": {"origin": at, "dir": [0.0, 0.0, 1.0]}, "angle": "360.0 deg", "operation": "new", "name": "A", "body_name": "A"}}
            ]});
            let s = replay(&script.to_string());
            let state = s.model.state();
            let body = &state.body("A").unwrap().body;
            assert!(body.validity().is_empty(), "gap {gap} at {at:?}: {:?}", body.validity());
            let pi = std::f64::consts::PI;
            let want = 4.0 * pi * r * r * r / 3.0 + pi * pi * r * r * gap;
            let got = solidcraft_kernel::measure(body).unwrap().volume;
            assert!((got - want).abs() <= 1e-10 * want, "gap {gap} at {at:?}: volume {got}, want {want}");
        }
    }
}

/// #32254: a hole of radius r = 0.0001 through a 6 x 6 x 6.8 box at (4997, 29997, 0), far from
/// the origin. Its volume is 6 x 6 x 6.8 - pi r^2 x 6.8 = 244.8 - pi x 1e-8 x 6.8. The check
/// refused it ("Edge/Surface gap" of 0.000015) while the reader ran its seam tests on the body it
/// returned instead of on a copy.
#[test]
fn a_very_thin_hole_far_from_the_origin_is_a_checked_solid() {
    let script = json!({"commands": [
        {"command": "solid.box", "params": {"corner": [4997.0, 29997.0, 0.0], "length": 6.0, "width": 6.0, "height": 6.8, "operation": "new", "body_name": "A"}},
        {"command": "solid.cylinder", "params": {"base": [5000.0, 30000.0, -1.0], "radius": 0.0001, "height": 8.8, "operation": "cut", "targets": ["A"]}}
    ]});
    let s = replay(&script.to_string());
    let state = s.model.state();
    let body = &state.body("A").unwrap().body;
    assert!(body.validity().is_empty(), "{:?}", body.validity());
    let want = 244.8 - std::f64::consts::PI * 1e-8 * 6.8;
    let got = solidcraft_kernel::measure(body).unwrap().volume;
    // the hole takes 2.1e-7 away, about ninety times this bound
    assert!((got - want).abs() <= 1e-11 * want, "volume {got}, want {want}");
}

/// `half-disc-revolve-far-refused-0.69.0.sc` was saved by the SolidCraft 0.69.0 release CLI: the
/// half disc above, r = 15 and 0.00002 from its axis at (100000, -200000, 50000), with the
/// revolve refused, so the file holds the step and no body. It builds when opened, with the
/// volume 4 pi r^3 / 3 + pi^2 r^2 gap.
#[test]
fn a_half_disc_revolve_refused_by_0_69_0_builds_when_opened() {
    let (r, gap, pi) = (15.0, 0.00002, std::f64::consts::PI);
    let want = 4.0 * pi * r * r * r / 3.0 + pi * pi * r * r * gap;
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/half-disc-revolve-far-refused-0.69.0.sc");
    let mut opened = crate::session();
    opened.execute("doc.open", &json!({"path": path})).unwrap();
    opened.settle_recheck(true);
    let got = volume(&opened, "A");
    assert!((got - want).abs() <= 1e-9 * want, "volume {got}, want {want}");
    let state = opened.model.state();
    let body = &state.body("A").unwrap().body;
    assert!(body.validity().is_empty(), "{:?}", body.validity());
}

/// `thin-wall-revolve-far-0.69.0.sc` was saved by the SolidCraft 0.69.0 release CLI: a
/// rectangle from r = 0.0005 to R = 5.0005 and h = 6.8 high, turned a full turn about an axis at
/// x = 100000. Its volume is pi (R^2 - r^2) h = pi (R - r) (R + r) h = pi 5 x 5.001 x 6.8.
/// The wall round the axis passes the check as its NURBS form, not as the cylinder written, so
/// reading it as that cylinder refused the design when it was rebuilt (#32254).
#[test]
fn a_thin_wall_far_from_the_origin_saved_by_0_69_0_rebuilds() {
    let want = std::f64::consts::PI * 5.0 * 5.001 * 6.8;
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/thin-wall-revolve-far-0.69.0.sc");
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    opened.execute("doc.open", &json!({"path": path})).unwrap();
    let checked = |s: &Session, what: &str| {
        let got = volume(s, "A");
        assert!((got - want).abs() <= 1e-9 * want, "{what}: volume {got}, want {want}");
        let state = s.model.state();
        let body = &state.body("A").unwrap().body;
        assert!(body.validity().is_empty(), "{what}: {:?}", body.validity());
    };
    checked(&opened, "shown as 0.69.0 saved it");
    let said = opened.settle_recheck(true);
    assert!(said.is_empty() && !opened.is_dirty(), "the same wall: {said:?}");
    checked(&opened, "rebuilt");
}

/// #29709: a post lofted from a 4 mm square at z 60 to a circle of radius 2 at z 76 stands on
/// a body's top beside a 4.8 mm square pad; the closed shell of wall 2.4 was refused ("the wall
/// is thicker than the face curves"), though the post, narrower than two walls, stays solid on
/// its own. Shelled with the post, each body is the one got by shelling it first and joining
/// the post after, the issue's expected result: on the issue's cylinder (radius 20, height 60;
/// 22020.3248 mm³ in the issue), on a triangular prism (an equilateral triangle in a circle of
/// radius 21, height 60), and on the cylinder with no pad (21909.7328 mm³ in the issue, which
/// built before too).
#[test]
fn a_thin_post_beside_a_pad_stays_solid_in_a_closed_shell() {
    let base = |kind: &str| match kind {
        "cylinder" => vec![
            json!({"command": "solid.cylinder", "params": {"radius": 20, "height": 60, "base": [0, 0, 0], "operation": "new", "body_name": "Part"}}),
        ],
        _ => vec![
            json!({"command": "sketch.create", "params": {"name": "Base", "plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}}),
            json!({"command": "sketch.polygon.inscribed", "params": {"center": [0, 0], "radius": 21, "sides": 3}}),
            json!({"command": "sketch.finish", "params": {}}),
            json!({"command": "solid.extrude", "params": {"sketch": "Base", "distance": 60, "operation": "new", "body_name": "Part"}}),
        ],
    };
    let pad = |corner: [f64; 3]| json!({"command": "solid.box", "params": {"length": 4.8, "width": 4.8, "height": 4.8, "corner": corner, "operation": "join", "targets": ["Part"]}});
    let post = [
        json!({"command": "sketch.create", "params": {"name": "Sketch1", "plane": {"origin": [0, 0, 60], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}}),
        json!({"command": "sketch.rectangle.two_point", "params": {"p0": [-2, -2], "p1": [2, 2]}}),
        json!({"command": "sketch.finish", "params": {}}),
        json!({"command": "sketch.create", "params": {"name": "Sketch2", "plane": {"origin": [0, 0, 76], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}}),
        json!({"command": "sketch.circle.center", "params": {"center": [0, 0], "radius": 2}}),
        json!({"command": "sketch.finish", "params": {}}),
        json!({"command": "solid.loft", "params": {"sections": [{"sketch": "Sketch1"}, {"sketch": "Sketch2"}], "operation": "join", "targets": ["Part"]}}),
    ];
    let shell = json!({"command": "solid.shell", "params": {"faces": [], "thickness": 2.4, "body": "Part"}});
    let shelled = |kind: &str, corner: Option<[f64; 3]>, post_first: bool| {
        let mut commands = base(kind);
        commands.extend(corner.map(pad));
        if post_first {
            commands.extend(post.iter().cloned());
            commands.push(shell.clone());
        } else {
            commands.push(shell.clone());
            commands.extend(post.iter().cloned());
        }
        let s = replay(&json!({ "commands": commands }).to_string());
        volume(&s, "Part")
    };
    for (kind, corner, issue) in
        [("cylinder", Some([8.0, -2.4, 60.0]), Some(22020.3248)), ("triangle", Some([2.0, -8.0, 60.0]), None), ("cylinder", None, Some(21909.7328))]
    {
        let got = shelled(kind, corner, true);
        let want = shelled(kind, corner, false);
        assert!((got - want).abs() <= 1e-9 * want, "{kind} pad {corner:?}: volume {got}, shell first {want}");
        if let Some(issue) = issue {
            assert!((got - issue).abs() < 1e-4, "{kind} pad {corner:?}: volume {got}, issue {issue}");
        }
    }
}

/// #20585: a 65 × 50 × 28 plate whose edge y = -50 runs through the middle of a boss (a ring of
/// radii 10 and 32.5 about (0, -50), extruded 24 mm each way from z = 14 and joined), so the plate
/// fills half of the boss's bore. A circle of radius 10 sketched at z = 14 on the bore, cut 14 mm
/// each way, failed. It takes the half disc of the plate in the bore, 28 deep, and leaves the
/// bore's wall where it was.
#[test]
fn a_two_sided_cut_on_a_bore_half_filled_by_a_plate_clears_the_bore() {
    let mut s = crate::session();
    let mut run = |id: &str, p: Value| {
        if let Err(e) = s.execute(id, &p) {
            panic!("{id} {p}: {e}");
        }
    };
    run("solid.box", json!({"corner": [-32.5, -50, 0], "length": 65, "width": 50, "height": 28, "body_name": "Part"}));
    run("sketch.create", json!({"plane": "XY", "offset": 14, "name": "Boss"}));
    run("sketch.circle.center", json!({"center": [0, -50], "radius": 32.5}));
    run("sketch.circle.center", json!({"center": [0, -50], "radius": 10}));
    run("sketch.finish", json!({}));
    run(
        "solid.extrude",
        json!({"sketch": "Boss", "profiles": [{"point": [20, -50]}], "distance": "24 mm", "distance2": "24 mm", "operation": "join", "targets": ["Part"]}),
    );
    // The plate, and the boss less the half of its ring the plate already holds.
    let ring = std::f64::consts::PI * (32.5 * 32.5 - 10.0 * 10.0);
    let joined = 65.0 * 50.0 * 28.0 + ring * 48.0 - ring / 2.0 * 28.0;
    assert!((volume(&s, "Part") - joined).abs() < 1e-6 * joined, "{} vs {joined}", volume(&s, "Part"));
    let mut run = |id: &str, p: Value| {
        if let Err(e) = s.execute(id, &p) {
            panic!("{id} {p}: {e}");
        }
    };
    run("sketch.create", json!({"plane": "XY", "offset": 14, "name": "Bore"}));
    run("sketch.circle.center", json!({"center": [0, -50], "radius": 10}));
    run("sketch.finish", json!({}));
    run("solid.extrude", json!({"sketch": "Bore", "profiles": [0], "operation": "cut", "distance": "14 mm", "distance2": "14 mm"}));
    let st = s.model.state();
    assert_eq!(st.bodies.len(), 1);
    assert!(st.bodies[0].body.validity().is_empty(), "{:?}", st.bodies[0].body.validity());
    let want = joined - std::f64::consts::PI * 100.0 / 2.0 * 28.0;
    assert!((volume(&s, "Part") - want).abs() < 1e-6 * want, "{} vs {want}", volume(&s, "Part"));
}

/// #35905, #35904: a tube of radius 1 swept 20 along x from a circle on a plane turned `deg` about
/// z from square to the path, and a sphere of radius 1 joined at the path's far end, (20, 0, 0).
/// At 0.5°, 0.75°, 1.5° and 2° the join reported success and left the ball alone, 4 pi / 3: the
/// kernel missed where the tube's side crosses the ball beside the far cap's circle, which lies on
/// the ball, and dropped every face of the tube. Each row builds the closed form or is refused
/// with the tube as it was; never a body smaller than the tube. The tube is an oblique cylinder,
/// 20 pi cos a; the union adds the ball less its overlap with the tube,
/// `cos a Int_0^2pi (1 - |sin a sin th|^3) / (3 (1 - sin^2 a sin^2 th)) dth` (the part of the
/// ball on the tube's side of the cap's plane that lies within the tube; half the ball at 0),
/// by Simpson's rule over a quarter turn, which is smooth there (solidcore-ops'
/// `tilted_tube_and_ball` derives it).
#[test]
fn a_ball_joined_on_the_end_of_a_tilted_tube_builds_or_leaves_the_tube() {
    let pi = std::f64::consts::PI;
    for deg in [0.0, 0.1, 0.5, 0.75, 1.0, 1.5, 2.0, 5.0_f64] {
        let (s_a, c_a) = deg.to_radians().det_sin_cos();
        let f = |th: f64| {
            let q = s_a * th.det_sin();
            (1.0 - q.det_powi(3)) / (3.0 * (1.0 - q * q))
        };
        let n: u32 = 2000;
        let h = pi / 2.0 / f64::from(n);
        let mut sum = f(0.0) + f(pi / 2.0);
        for i in 1..n {
            sum += f(f64::from(i) * h) * if i % 2 == 1 { 4.0 } else { 2.0 };
        }
        let tube = 20.0 * pi * c_a;
        let joined = tube + 4.0 * pi / 3.0 - c_a * 4.0 * sum * h / 3.0;
        let y_dir = [-s_a, c_a, 0.0];
        let mut s = crate::session();
        let steps = [
            ("sketch.create", json!({"plane": "XY", "name": "Path"})),
            ("sketch.line", json!({"points": [[0, 0], [20, 0]]})),
            ("sketch.finish", json!({})),
            ("sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [0, 0, 1], "y_dir": y_dir}, "name": "Section"})),
            ("sketch.circle.center", json!({"center": [0, 0], "radius": 1})),
            ("sketch.finish", json!({})),
            (
                "solid.sweep",
                json!({"sketch": "Section", "path_sketch": "Path", "path": ["l1"], "operation": "new", "name": "Tube", "body_name": "Tube"}),
            ),
        ];
        for (id, p) in steps {
            if let Err(e) = s.execute(id, &p) {
                panic!("{deg}°: {id} {p}: {e}");
            }
        }
        let before = volume(&s, "Tube");
        assert!((before - tube).abs() < 1e-9 * tube, "{deg}°: tube {before} vs {tube}");
        let ball = s.execute("solid.sphere", &json!({"radius": 1, "center": [20, 0, 0], "operation": "join", "targets": ["Tube"], "name": "Ball"}));
        let after = volume(&s, "Tube");
        match ball {
            Ok(_) if (after - joined).abs() <= 1e-6 * joined => {
                let st = s.model.state();
                assert_eq!(st.bodies.len(), 1, "{deg}°");
                assert!(st.bodies[0].body.validity().is_empty(), "{deg}°: {:?}", st.bodies[0].body.validity());
            }
            // refused with an error, and the tube alone is left as it was
            Err(e) if (after - tube).abs() < 1e-9 * tube => {
                assert_eq!(s.model.state().bodies.len(), 1, "{deg}°: {e:?}");
                println!("{deg}°: refused: {e:?}");
            }
            _ => panic!("{deg}°: the join made {after}, neither {joined} nor the tube's {tube}: {ball:?}"),
        }
    }
}

/// #25935: a circle lofted to a 100 x 25 rectangle 100 mm above it, shelled 2 mm with both ends
/// open, and a 70 x 25 x 29.5 block joined across its top: the block's top lies in the rim's
/// plane and its sides through the rectangle's long top edges. A ruling of the loft's corner wall
/// lies in a side's plane and meets the top edge where the plane is tangent to the wall; the
/// intersection's marcher stopped 2e-5 short of that point and the join was refused with the
/// loop left open. The curve now ends on the point: one valid body, which holds the shell and
/// part of the block (less than all of it: the block overlaps the wall).
#[test]
fn a_block_joined_across_a_shelled_circle_to_rectangle_loft_builds() {
    let mut s = crate::session();
    let steps = json!([
        {"command": "sketch.create", "params": {"plane": "XY"}},
        {"command": "sketch.circle.center", "params": {"center": [0, 0], "radius": 50}},
        {"command": "sketch.finish", "params": {}},
        {"command": "sketch.create", "params": {"plane": {"origin": [0, 0, 100], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}},
        {"command": "sketch.line", "params": {"points": [[-50, -12.5], [50, -12.5], [50, 12.5], [-50, 12.5], [-50, -12.5]]}},
        {"command": "sketch.finish", "params": {}},
        {"command": "solid.loft", "params": {"sections": [{"sketch": "Sketch1"}, {"sketch": "Sketch2"}], "operation": "new"}},
        {"command": "solid.shell", "params": {"faces": [[-24.454, 4.6108, 100], [-27.0554, -15.1362, 0]], "thickness": 2}}
    ]);
    s.run_script(&steps).unwrap();
    let state = s.model.state();
    let [only] = state.bodies.as_slice() else { panic!("one body") };
    let (name, shell) = (only.name.clone(), solidcraft_kernel::measure(&only.body).unwrap().volume);
    let block = json!([
        {"command": "sketch.create", "params": {"plane": {"origin": [0, 0, 0], "x_dir": [0, -1, 0], "y_dir": [0, 0, 1]}}},
        {"command": "sketch.line", "params": {"points": [[-12.5, 100], [12.5, 100], [12.5, 70.5], [-12.5, 70.5], [-12.5, 100]]}},
        {"command": "sketch.finish", "params": {}},
        {"command": "solid.extrude", "params": {"distance": 70, "operation": "join"}}
    ]);
    s.run_script(&block).unwrap();
    let state = s.model.state();
    let [joined] = state.bodies.as_slice() else { panic!("one body") };
    assert!(joined.body.validity().is_empty(), "{:?}", joined.body.validity());
    let v = volume(&s, &name);
    assert!(v > shell && v < shell + 70.0 * 25.0 * 29.5, "{v} against the shell's {shell}");
}

/// #38841: a ball round a ring that touches it from inside all round, but for the ball's centre,
/// 0.01 to 0.1 mm off the ring's axis. On the far side a sliver of the ring, 1 to 6 mm high and as
/// thin as the offset, stands out of the ball. Its crossing was missed: a cut and an intersect gave
/// the volumes for centres on the axis, and a join was refused. The sliver's volume is the
/// integral, over the angle about the ring's axis and the height, of (rt^2 - rb^2) / 2, where the
/// ring's tube at rt lies beyond the ball at rb (Gauss, 160,000 points): 5.382293 and 2798.581389
/// mm³. In the third the centre lies a hair along the axis too, so that the crossing is not even about
/// the ring's seam: 1.128142 mm³.
#[test]
fn a_ring_a_hair_off_the_axis_of_the_ball_round_it_keeps_its_sliver() {
    use std::f64::consts::PI;
    for (major, minor, off, up, sliver) in
        [(150.0, 50.0, 0.01, 0.0, 5.382293), (1690.161, 184.863, 0.1, 0.0, 2798.581389), (273.0, 39.0, 0.003, 0.000453, 1.128142)]
    {
        let radius: f64 = major + minor;
        let ball = 4.0 / 3.0 * PI * radius * radius * radius;
        let ring = 2.0 * PI * PI * major * minor * minor;
        for (operation, expected) in [("cut", ball - ring + sliver), ("intersect", ring - sliver), ("join", ball + sliver)] {
            let mut s = crate::session();
            s.execute("solid.torus", &json!({"major": major, "minor": minor, "center": [0, 0, 0], "operation": "new", "body_name": "Ring"})).unwrap();
            s.execute("solid.sphere", &json!({"radius": radius, "center": [off, 0, up], "operation": "new", "body_name": "Ball"})).unwrap();
            s.execute("solid.combine", &json!({"target": "Ball", "tools": ["Ring"], "operation": operation}))
                .unwrap_or_else(|e| panic!("{operation} {major} {off}: {e}"));
            let made = volume(&s, "Ball");
            assert!((made - expected).abs() < 1e-2 * sliver, "{operation} {major} {off}: {made} for {expected}");
        }
    }
}

/// Two equal cones 0.000021 mm apart, two kernel tolerances, join as one: the arcs their walls
/// cross in, kept as crossings, left no order of the faces round an edge of the rims (#38841). The
/// volume is the one cone's, pi h (R^2 + R r + r^2) / 3; the other adds under 0.05 mm³.
#[test]
fn two_cones_two_tolerances_apart_join_as_one() {
    let axis = [0.4165568119860687, -0.08569124423875997, 0.9050621155748462];
    let mut s = crate::session();
    for (name, base) in [("A", [0.0; 3]), ("B", [1.871982616429468e-05, -3.225751611955073e-06, -8.921254837892818e-06])] {
        let cone = json!({"base": base, "axis": axis, "radius": 26.3, "top_radius": 13.15, "height": 49.7, "operation": "new", "body_name": name});
        s.execute("solid.cone", &cone).unwrap();
    }
    s.execute("solid.combine", &json!({"target": "B", "tools": ["A"], "operation": "join"})).unwrap();
    let one = std::f64::consts::PI * 49.7 * (26.3 * 26.3 + 26.3 * 13.15 + 13.15 * 13.15) / 3.0;
    let made = volume(&s, "B");
    assert!((made - one).abs() < 0.05, "{made} for {one}");
}

/// Two boxes that share a side, one turned by 0.2 degrees about the middle line of that side, join
/// in both orders and turned either way (#43110). They overlap on one half of the side, in a
/// kite of area 2^2 tan(0.1 degrees), 60 mm long: 24000 - 240 tan(0.1 degrees) mm³ in all.
#[test]
fn a_box_turned_a_hair_about_the_side_it_shares_joins() {
    let want = 24_000.0 - 240.0 * 0.1f64.to_radians().det_tan();
    let mut wrong = Vec::new();
    for angle in ["0.2 deg", "-0.2 deg"] {
        for (target, tool) in [("A", "B"), ("B", "A")] {
            let mut s = crate::session();
            for (name, x) in [("A", -50), ("B", 0)] {
                let size = json!({"corner": [x, 0, -2], "length": 50, "width": 60, "height": 4, "operation": "new", "body_name": name});
                s.execute("solid.box", &size).unwrap();
            }
            s.execute("solid.move", &json!({"bodies": ["B"], "origin": [0, 0, 0], "axis": [0, 1, 0], "angle": angle})).unwrap();
            if let Err(e) = s.execute("solid.combine", &json!({"target": target, "tools": [tool], "operation": "join"})) {
                wrong.push(format!("{angle}, {target} + {tool}: {e}"));
                continue;
            }
            let state = s.model.state();
            let body = &state.body(target).unwrap().body;
            let (made, bodies, found) = (volume(&s, target), state.bodies.len(), body.validity());
            // the strip where the two cross can follow either box's face, 3e-6 mm³ at most
            if (made - want).abs() > 1e-5 || bodies != 1 || body.shell_count() != 1 || !found.is_empty() {
                wrong.push(format!("{angle}, {target} + {tool}: {bodies} bodies, {made} for {want}, {found:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A ring in a tube that touches it all round but for 0.000913 mm between their axes (#38841). Both
/// seams run along the side where the ring stands out, so they cut the crossing round that sliver
/// into four arcs, and those are traced from where the seams cross. The arcs found over the seam were
/// then kept beside them, and all three were refused. The sliver, 1.330740 mm³, is the integral of
/// (rt^2 - rb^2) / 2 over the angle and the height, as for the ring and the ball.
///
/// Second, a ball of radius 199.98 round a ring of 150 and 50, 0.01 mm off its axis: the ring stands
/// out all the way round, 57.309192 mm³, and the surfaces cross in two closed curves beside the seam.
#[test]
fn a_ring_standing_out_beside_its_seam_builds() {
    use std::f64::consts::PI;
    let ring = |major: f64, minor: f64| 2.0 * PI * PI * major * minor * minor;
    let tube =
        json!({"base": [-0.000913, 0, -664.29], "axis": [0, 0, 1], "radius": 897.791, "height": 1328.58, "operation": "new", "body_name": "Round"});
    let ball = json!({"center": [0.01, 0, 0], "radius": 199.98, "operation": "new", "body_name": "Round"});
    let round_tube = PI * 897.791 * 897.791 * 1328.58;
    let round_ball = 4.0 / 3.0 * PI * 199.98 * 199.98 * 199.98;
    for (command, params, major, minor, round, sliver) in
        [("solid.cylinder", tube, 632.077, 265.714, round_tube, 1.330740), ("solid.sphere", ball, 150.0, 50.0, round_ball, 57.309192)]
    {
        let ring = ring(major, minor);
        for (operation, expected) in [("cut", round - ring + sliver), ("intersect", ring - sliver), ("join", round + sliver)] {
            let mut s = crate::session();
            s.execute("solid.torus", &json!({"major": major, "minor": minor, "center": [0, 0, 0], "operation": "new", "body_name": "Ring"})).unwrap();
            s.execute(command, &params).unwrap();
            s.execute("solid.combine", &json!({"target": "Round", "tools": ["Ring"], "operation": operation}))
                .unwrap_or_else(|e| panic!("{operation} {command}: {e}"));
            let made = volume(&s, "Round");
            assert!((made - expected).abs() < 5e-2 * sliver, "{operation} {command}: {made} for {expected}");
        }
    }
}

/// #24633: a ring segment's section (lines, two arcs of radius about 124.6 about centres 95 mm
/// below and a 0.1 mm round), on the plane y = 0 about 204 … 251 mm from Z, revolved 9° about Z,
/// and its start face then revolved 9° the other way and joined. The join was refused by the
/// kernel's check of the torus faces ("SmSurfOfRevolution ... Bad Analytic and NURB GenCurve
/// midPoint values"). It joins into one valid body; a revolve's volume grows with its angle, so
/// the 18° body holds twice the 9° one, as one revolve of 18° does.
#[test]
fn a_revolved_ring_segment_joins_its_face_revolved_the_other_way() {
    // The section in the sketch's (u, v): world (−u, 0, v).
    let p = |i: usize| -> [f64; 2] {
        [
            [-204.16, 29.307688],
            [-204.16, 42.94],
            [-206.86884443409, 31.14],
            [-247.351865, 42.94],
            [-207.36884443409, 31.14],
            [-209.15211, 29.361620607654],
            [-214.9517521832, 29.259984648092],
            [-214.95582423513, 29.259830247345],
            [-207.69417031662312, -95.20848012399767],
            [-233.28052162329, 26.81787166585501],
            [-207.70593962189807, -95.15234998771936],
            [-238.60403148333, 25.57917917550499],
            [-238.67427930699, 24.73280777394],
            [-240.39281883845, 24.127311980473],
            [-240.29659394877, 24.985055469321],
            [-243.522482253, 24.579217908462],
            [-242.59997964169, -1.5],
            [-242.59997964169, -0.1],
            [-250.59997964169, -1.5],
            [-245.59997964169, -0.1],
            [-243.50999999999854, 24.47999999999963],
            [-243.6096739885, 24.488068210201],
            [-250.59997964169, -0.1],
            [-247.351865, 2.048115],
        ][i - 1]
    };
    let section = || {
        let mut steps = vec![
            json!({"command": "sketch.create", "params": {"plane": {"origin": [0, 0, 0], "x_dir": [-1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Section"}}),
            json!({"command": "sketch.line", "params": {"points": [p(8), p(7), p(6), p(5), p(3), p(1), p(2), p(4), p(24), p(23), p(19), p(17), p(18), p(20), p(22)]}}),
            json!({"command": "sketch.line", "params": {"points": [p(16), p(15), p(14), p(13), p(12)]}}),
        ];
        for (start, centre, end) in [(8, 9, 10), (10, 11, 12), (16, 21, 22)] {
            steps.push(json!({"command": "sketch.arc.center_point", "params": {"center": p(centre), "start": p(start), "end": p(end)}}));
        }
        steps.push(json!({"command": "sketch.finish", "params": {}}));
        let mut s = Session::default();
        s.run_script(&Value::Array(steps)).unwrap();
        s
    };
    let mut s = section();
    s.run_script(&json!([{"command": "solid.revolve", "params": {"sketch": "Section", "axis": "Z", "angle": "9 deg", "body_name": "Body1"}}]))
        .unwrap();
    let nine = volume(&s, "Body1");
    s.run_script(&json!([{"command": "solid.revolve", "params": {"angle": "9 deg", "axis": "Z", "face": [234.7708341243822, 0, 33.90317822940949], "face_body": "Body1", "operation": "join"}}])).unwrap();
    let state = s.model.state();
    let [only] = state.bodies.as_slice() else { panic!("one body") };
    assert!(only.body.validity().is_empty(), "{:?}", only.body.validity());
    let joined = volume(&s, "Body1");
    assert!((joined - 2.0 * nine).abs() < 1e-6 * joined, "{joined} vs 2 × {nine}");
    let mut once = section();
    once.run_script(&json!([{"command": "solid.revolve", "params": {"sketch": "Section", "axis": "Z", "angle": "18 deg", "body_name": "Body1"}}]))
        .unwrap();
    assert!((volume(&once, "Body1") - joined).abs() < 1e-6 * joined, "{} vs {joined}", volume(&once, "Body1"));
}

/// #16237: an 80 x 75 x 48 block with a slot cut right through it from its front face in one cut
/// of five regions (two Ø32 circles at x 21 and 59, z 28, and the 38 x 32 rectangle between
/// their centres, which they touch top and bottom), then a 65 x 36 rectangle cut 80 mm in from
/// the side face x = 80 across the slot. The second cut failed, "no radial edge use classifies
/// the face's edge use". It builds one valid body. The slot's section is π · 16² + 38 · 32, so the
/// first cut takes that × 75; the second takes the 80 x 65 x 36 box less the slot inside it
/// (its section × 65).
#[test]
fn a_cut_from_a_side_face_across_a_slot_cut_in_five_regions_builds() {
    let mut s = crate::session();
    let steps = json!([
        {"command": "solid.box", "params": {"corner": [0, -75, 0], "length": 80, "width": 75, "height": 48, "body_name": "Body1"}},
        {"command": "sketch.create", "params": {"plane": {"origin": [0, -75, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Slot"}},
        {"command": "sketch.circle.center", "params": {"center": [21, 28], "radius": 16}},
        {"command": "sketch.circle.center", "params": {"center": [59, 28], "radius": 16}},
        {"command": "sketch.rectangle.two_point", "params": {"p0": [21, 12], "p1": [59, 44]}},
        {"command": "sketch.finish", "params": {}},
        {"command": "solid.extrude", "params": {"sketch": "Slot", "profiles": [0, 1, 2, 3, 4], "distance": "75 mm", "direction": "negative", "operation": "cut"}},
        {"command": "sketch.create", "params": {"plane": {"origin": [80, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "Side"}},
        {"command": "sketch.rectangle.two_point", "params": {"p0": [-65, 12], "p1": [0, 48]}},
        {"command": "sketch.finish", "params": {}},
        {"command": "solid.extrude", "params": {"sketch": "Side", "distance": "80 mm", "direction": "negative", "operation": "cut"}}
    ]);
    s.run_script(&steps).unwrap();
    let state = s.model.state();
    let [only] = state.bodies.as_slice() else { panic!("one body") };
    assert!(only.body.validity().is_empty(), "{:?}", only.body.validity());
    let slot = std::f64::consts::PI * 256.0 + 38.0 * 32.0;
    let want = 80.0 * 75.0 * 48.0 - slot * 75.0 - (80.0 * 65.0 * 36.0 - slot * 65.0);
    let got = volume(&s, "Body1");
    assert!((got - want).abs() < 1e-6 * want, "{got} vs {want}");
}

/// #14182: a region bounded in part by two arcs that cross almost tangentially, 0.44 micron apart,
/// was found with the lens between the two crossings in it, so its loop used one arc twice and
/// SMLib's check refused the extrude (Bad Gap). The lens is no part of the region: the extrude builds.
#[test]
fn a_region_by_two_arcs_crossing_almost_tangentially_extrudes() {
    let mut s = crate::session();
    s.set_validation(solidcraft_kernel::Validation::EachStep);
    s.run_script(&serde_json::from_str(include_str!("../../../../examples/regressions/near_tangent_arcs_lens_profile.json")).unwrap()).unwrap();
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    let v = volume(&s, "Body3");
    assert!((v - 1_733_713.898_7).abs() < 1e-3, "{v}");
}

/// #31100: a 100 x 80 rectangle with a circle of radius 10 and a regular polygon on the same
/// centre whose corners lie a few nanometres off the circle. The circle's inside is split into
/// the polygon and the circle segments beyond its sides, each a hole of the rectangle's region, so
/// the holes share edges, and the extrude failed ("SMLib failed (status 1005)", or 1001, or an
/// index out of range). The pieces inside the circle are one hole: the plate builds with one round
/// hole, as it does with the corners exactly on the circle, 5 mm thick: 100 x 80 x 5 - pi 10^2 x 5.
/// With the corners 100 nm out (radius 10.0001) they are past the join tolerance and the hole is
/// the circle and the polygon together: 16 arcs between 16 corner caps of two short sides each,
/// of area R r sin(phi) - r^2 phi, phi = pi/16 - acos(R cos(pi/16) / r) (as in the sketch test).
#[test]
fn a_hole_drawn_as_a_circle_with_a_polygon_a_hair_off_it_extrudes_as_one_hole() {
    let r = 10.0;
    let pi = std::f64::consts::PI;
    for (sides, radius) in
        [(16u32, 10.0), (16, 10.000003), (16, 9.999997), (16, 10.000001), (16, 10.00001), (4, 10.000003), (8, 9.999997), (16, 10.0001)]
    {
        let case = format!("{sides} sides, radius {radius}");
        let mut s = crate::session();
        s.set_validation(solidcraft_kernel::Validation::EachStep);
        let script = json!({"commands": [
            {"command": "sketch.create", "params": {"plane": "XY"}},
            {"command": "sketch.rectangle.center", "params": {"center": [0, 0], "corner": [50, 40]}},
            {"command": "sketch.circle.center", "params": {"center": [0, 0], "radius": 10}},
            {"command": "sketch.polygon.inscribed", "params": {"center": [0, 0], "radius": radius, "sides": sides}},
            {"command": "sketch.finish", "params": {}},
            {"command": "solid.extrude", "params": {"sketch": 1, "distance": "5", "profiles": [0], "direction": "positive", "operation": "new", "exact_regions": true}},
        ]});
        let ran = s.run_script(&script);
        assert!(ran.is_ok(), "{case}: {ran:?}");
        let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(errors.is_empty(), "{case}: {errors:?}");
        let body = s.model.state().body("Body1").unwrap().body.clone();
        assert!(body.validity().is_empty(), "{case}: {:?}", body.validity());
        let counts = (body.face_count(), body.edge_count(), body.vertex_count());
        let (hole, want_counts) = if radius > 10.00005 {
            let n = f64::from(sides);
            let phi = pi / n - (radius * (pi / n).det_cos() / r).det_acos();
            // The box's 6 faces and 48 hole walls; 12 + 2 x 48 rim edges + 48 wall edges; 8 + 2 x 48 corners.
            (pi * r * r + n * (radius * r * phi.det_sin() - r * r * phi), (54, 156, 104))
        } else {
            // A plate with one round hole: the box's 6 faces and the hole's wall; its 12 edges, the
            // hole's two rims and the wall's seam; its 8 corners and a vertex on each rim.
            (pi * r * r, (7, 15, 10))
        };
        let v = volume(&s, "Body1");
        let want = 100.0 * 80.0 * 5.0 - hole * 5.0;
        assert!((v - want).abs() < 1e-6, "{case}: {v} against {want}");
        assert_eq!(counts, want_counts, "{case}: faces, edges, vertices");
    }
}

/// #11924: two halves of a circle, split by an arc drawn almost on it, cut together 1.5 mm deep.
/// The slivers a micron wide between the circle and the arc were not picked.
///
/// As reported (the arc's centre 1.4 micron off), the extrude builds and cuts what was picked: the
/// circle's half, the arc's half, and two strips of the circle over the short sides. It was refused
/// while the sketch still split the outline at caps under a millionth of a millimetre wide (#45522).
///
/// With the arc 1.6 micron off, those caps are wide enough to stay, and the picked halves alone are
/// refused. The extrude then takes the slivers along: it cuts the whole circle and what the arc's
/// half has beyond it.
#[test]
fn a_cut_of_regions_split_by_hairline_slivers_takes_the_slivers_along() {
    let mut script: Value =
        serde_json::from_str(include_str!("../../../../examples/regressions/hairline_slivers_between_picked_regions.json")).unwrap();
    let pi = std::f64::consts::PI;
    // The circle's radius, the height of the arc's ends over its centre, and that centre.
    let (r, h, at) = (0.75_f64, 8.447257438463492 - 7.698628719231746, [37.45, 7.698628719231746]);
    // Half a disc of radius `r`, and the part of it beyond a line `c` from the centre.
    let half = |r: f64| pi * r * r / 2.0;
    let beyond = |r: f64, c: f64| r * r * (c / r).det_acos() - c * (r * r - c * c).sqrt();
    // The arc's radius with its centre `d` beside the circle's, and its half: up to the line
    // through its ends, which passes `d` from its centre.
    let arc = |d: f64| (d * d + h * h).sqrt();
    let arc_half = |d: f64| 2.0 * half(arc(d)) - beyond(arc(d), d);
    let removed = |script: &Value| {
        let s = replay_value(script);
        let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(errors.is_empty(), "{errors:?}");
        let body = s.model.state().body("Body1").unwrap().body.clone();
        assert!(body.validity().is_empty(), "{:?}", body.validity());
        14.0 * 8.0 * 12.0 - volume(&s, "Body1")
    };

    let got = removed(&script);
    let want = 1.5 * (half(r) + arc_half(37.45 - 37.44862872851365) + beyond(r, h));
    assert!((got - want).abs() < 1e-6, "as reported: {got} against {want}");

    // The arc and the circle meet `x` from the circle's centre, `y` over and under it.
    let d = 0.0016;
    let x = (h * h - r * r) / (2.0 * d);
    let y = (r * r - x * x).sqrt();
    let points = script["commands"][1]["params"]["feature"]["sketch"]["points"].as_array_mut().unwrap();
    let mut put = |id: &str, axis: usize, to: f64| points.iter_mut().find(|p| p["id"] == id).unwrap()["pos"][axis] = json!(to);
    // The arcs' centres only move sideways: level with the circles' to the last digit, the cut is
    // refused.
    put("a1.center", 0, at[0] - 5.0 + d);
    put("a2.center", 0, at[0] - d);
    for (id, to) in [("p6", at[0] - 5.0 - x), ("p7", at[0] + x)] {
        put(id, 0, to);
        put(id, 1, at[1] - y);
    }
    let got = removed(&script);
    let lens = beyond(arc(d), -x - d) - beyond(r, -x);
    let want = 1.5 * (2.0 * half(r) + lens);
    assert!((got - want).abs() < 1e-6, "with the slivers: {got} against {want}");
}

/// #40959: a pocket cut with an outline of splines drawn twice, up to 0.008 mm apart. The
/// sketch finds the area with hairline slivers around it, and the kernel refused the cut with all
/// of them ("the result of two solids keeps faces that bound no material"). It is made without the
/// slivers and says so, and so is a boss of the same outline.
#[test]
fn a_pocket_of_an_outline_drawn_twice_is_cut_without_the_hairline_slivers() {
    let first = [
        [[82.141, 1.852], [81.338, 6.917], [62.487, 19.376], [55.079, 19.641]],
        [[55.079, 19.641], [47.672, 19.906], [32.094, 10.338], [33.161, 3.607]],
        [[33.161, 3.607], [34.228, -3.124], [54.494, -17.897], [61.068, -18.132]],
        [[61.068, -18.132], [67.643, -18.367], [82.944, -3.212], [82.141, 1.852]],
    ];
    let second = [
        [[82.14, 1.861], [81.34, 6.919], [62.484, 19.373], [55.085, 19.643]],
        [[55.085, 19.643], [52.419, 19.738], [48.71, 18.572], [45.103, 16.717]],
        [[45.103, 16.717], [38.635, 13.404], [32.478, 7.917], [33.158, 3.606]],
        [[33.158, 3.606], [33.574, 1.001], [36.852, -2.808], [41.109, -6.508]],
        [[41.109, -6.508], [47.85, -12.376], [57.031, -17.991], [61.063, -18.138]],
        [[61.063, -18.138], [67.649, -18.37], [82.937, -3.207], [82.14, 1.861]],
    ];
    // The area inside the first drawing, by Green's theorem over each cubic, and the length of
    // its control polygon, which is longer than the outline.
    const WEIGHTS: [[f64; 4]; 4] = [[0.0, 6.0, 3.0, 1.0], [-6.0, 0.0, 3.0, 3.0], [-3.0, -3.0, 0.0, 6.0], [-1.0, -3.0, -6.0, 0.0]];
    let pairs = || (0..4_usize).flat_map(|i| (0..4_usize).map(move |j| (i, j)));
    let area: f64 = first.iter().map(|c| pairs().map(|(i, j)| WEIGHTS[i][j] * c[i][0] * c[j][1]).sum::<f64>() / 20.0).sum();
    let around: f64 = first.iter().flat_map(|c| c.windows(2)).map(|w| (w[1][0] - w[0][0]).det_hypot(w[1][1] - w[0][1])).sum();
    let plate = 100.0 * 100.0 * 10.0;
    for (operation, distance, expected) in [("cut", -4.0, plate - 4.0 * area), ("join", 4.0, plate + 4.0 * area)] {
        let mut s = crate::session();
        let mut run = |id: &str, p: serde_json::Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{operation}: {id}: {e}"));
        run("solid.box", json!({"corner": [10, -50, 0], "length": 100, "width": 100, "height": 10, "operation": "new", "body_name": "Plate"}));
        run("sketch.create", json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "A"}));
        for points in first.iter().chain(&second) {
            run("sketch.spline.control_point", json!({"points": points}));
        }
        run("sketch.finish", json!({}));
        let made = run("solid.extrude", json!({"sketch": "A", "distance": distance, "operation": operation, "profiles": "all"}));
        assert!(made["warning"].as_str().is_some_and(|w| w.contains("thinner than 0.005 mm")), "{operation}: {made}");
        let v = volume(&s, "Plate");
        assert!((v - expected).abs() < 4.0 * 0.008 * around, "{operation}: {v} against {expected}");
        let body = s.model.state().body("Plate").unwrap().body.clone();
        assert!(body.validity().is_empty(), "{operation}: {:?}", body.validity());
    }
}

/// #18039: a 360° revolve cut whose sketch is in the same plane as the body it cuts (a body
/// revolved a whole turn in that plane) was refused: SMLib's boolean split the two seam edges
/// the solids of revolution share and left an edge near the seam, which its check refuses ("Face
/// Near missing Seam"). The tool's seam is turned away from the sketch plane, so the two never
/// share one, and the cut builds. The design is `revolve-360-cut.sc` (the owner's, with the cut
/// at 360°).
#[test]
fn a_whole_turn_revolve_cut_from_a_whole_turn_revolve_body_builds() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/revolve-360-cut.sc");
    let mut s = crate::session();
    let opened = s.execute("doc.open", &json!({"path": path.to_string_lossy()})).unwrap();
    assert_eq!(opened["errors"], 0, "{opened}");
    // The body's volume with the cut: what the 360° cut leaves of the part.
    let volume = volume(&s, "Body1");
    assert!((volume - 8854.30886576782).abs() < 1e-6, "{volume}");
    let body = s.model.state().body("Body1").unwrap().body.clone();
    assert!(body.validity().is_empty(), "{:?}", body.validity());
}

/// #4704: a 360° revolve joined to a body revolved a whole turn in the same plane about another
/// axis (two sectors of one disc, each turned about a different diameter) failed SMLib's check
/// ("an edge tolerance over 1 mm"): the tool's seam was turned away from the plane as for #18039,
/// but the body's seam is on surfaces about another axis, so the turn put the tool's seam across
/// the body's sphere instead of away from a seam. The tool is turned only when the body's seam is
/// on a surface about the tool's own axis, and the join builds. Both solids are bounded by the
/// disc's sphere and by cones through its centre, so the union is r³/3 times the solid angle the
/// two cover: 6178.83 mm³. The design is the owner's (`revolve-360-join-other-axis.sc`, format 36).
/// Its body is the sector it was saved with again (#19163), the one opposite the sector 0.62.0 and
/// later took: polar angles 48.67° to 137.53° from the saved end of `l3`, and the tool's 131.33° to
/// 180° from that of `l2`. With the other sector it was 6298.80 mm³.
#[test]
fn a_whole_turn_revolve_joined_to_a_whole_turn_revolve_body_about_another_axis_builds() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/revolve-360-join-other-axis.sc");
    let mut s = crate::session();
    let opened = s.execute("doc.open", &json!({"path": path.to_string_lossy()})).unwrap();
    assert_eq!(opened["errors"], 0, "{opened}");
    // The body the design was saved with, by its centre: with both sectors the opposite ones the union
    // would be as large.
    let centre = solidcraft_kernel::measure(&s.model.state().body("Body1").unwrap().body).unwrap().centroid;
    assert!((centre.x - 0.27).abs() < 0.01 && (centre.y + 0.242).abs() < 0.01, "{centre:?}");
    let joined = s.execute("solid.revolve", &json!({"angle": "360 deg", "axis": "l2", "operation": "join", "profiles": [2], "sketch": 1}));
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(joined.is_ok() && errors.is_empty(), "{joined:?} {errors:?}");
    let volume = volume(&s, "Body1");
    assert!((volume - 6178.83).abs() < 0.01, "{volume}");
    let body = s.model.state().body("Body1").unwrap().body.clone();
    assert!(body.validity().is_empty(), "{:?}", body.validity());
}

/// #4704 (review): the body the whole turn joins is placed by an offset, turned in the sketch
/// plane about the disc's centre so that the axis it was revolved about (`l3`) is shown on the
/// tool's (`l2`). The body's record keeps its own frame: the tool's axis and plane are compared
/// with its seams there, as the join meets it, and the join builds. In the body's frame the two
/// solids cover the polar angles 48.67° to 180° from the saved end of `l3`, so 131.33° from the
/// other: (2π r³/3)(1 - cos 131.33°) = 6791.86 mm³. With the opposite sector, which 0.62.0 and later
/// took for the saved one (#19163), it was 137.53°, and 7108.13 mm³.
#[test]
fn a_whole_turn_revolve_joined_to_a_body_placed_onto_its_axis_by_an_offset_builds() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/revolve-360-join-other-axis.sc");
    let mut s = crate::session();
    let opened = s.execute("doc.open", &json!({"path": path.to_string_lossy()})).unwrap();
    assert_eq!(opened["errors"], 0, "{opened}");
    // The angle from `l3` to `l2` in the sketch (XY), from their saved ends.
    let turn = 12.499_387_360_011_395_f64.det_atan2(0.123_756_310_495_097_79) - 8.346_928_195_786_212_f64.det_atan2(-9.304_772_414_970_133);
    s.doc_mut().body_offsets.insert("Body1".into(), solidcraft_doc::rigid(Vec3::ZERO, Vec3::ZERO, Vec3::Z, turn));
    s.refresh();
    let joined = s.execute("solid.revolve", &json!({"angle": "360 deg", "axis": "l2", "operation": "join", "profiles": [2], "sketch": 1}));
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(joined.is_ok() && errors.is_empty(), "{joined:?} {errors:?}");
    let volume = volume(&s, "Body1");
    assert!((volume - 6791.86).abs() < 0.01, "{volume}");
    let body = s.model.state().body("Body1").unwrap().body.clone();
    assert!(body.validity().is_empty(), "{:?}", body.validity());
}

/// #4704 (review): the same placed body, the tool revolved about `l3`, the axis the body was
/// revolved about in its own frame, though it is shown on `l2`. The tool's axis is the body's in
/// the numbers of the sketch but not in the body's frame, where the join meets it: there the two
/// solids lie as in the unplaced test above, about two axes 48.67° apart, and the tool's seam
/// stays where it is. Compared as drawn, the body would hold a seam in the plane on a surface
/// about the tool's axis, the tool's seam would be turned across the body's sphere, and SMLib's
/// check would refuse the join ("an edge tolerance over 1 mm"). The union covers the same solid
/// angle as there: 6178.83 mm³.
#[test]
fn a_whole_turn_revolve_joined_to_a_body_placed_off_its_axis_by_an_offset_builds() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/revolve-360-join-other-axis.sc");
    let mut s = crate::session();
    let opened = s.execute("doc.open", &json!({"path": path.to_string_lossy()})).unwrap();
    assert_eq!(opened["errors"], 0, "{opened}");
    // The angle from `l3` to `l2` in the sketch (XY), from their saved ends.
    let turn = 12.499_387_360_011_395_f64.det_atan2(0.123_756_310_495_097_79) - 8.346_928_195_786_212_f64.det_atan2(-9.304_772_414_970_133);
    s.doc_mut().body_offsets.insert("Body1".into(), solidcraft_doc::rigid(Vec3::ZERO, Vec3::ZERO, Vec3::Z, turn));
    s.refresh();
    let joined = s.execute("solid.revolve", &json!({"angle": "360 deg", "axis": "l3", "operation": "join", "profiles": [2], "sketch": 1}));
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(joined.is_ok() && errors.is_empty(), "{joined:?} {errors:?}");
    let volume = volume(&s, "Body1");
    assert!((volume - 6178.83).abs() < 0.01, "{volume}");
    let body = s.model.state().body("Body1").unwrap().body.clone();
    assert!(body.validity().is_empty(), "{:?}", body.validity());
}

/// #14419: solids touching along a line and joined as one body (`touching: one_body`) keep a
/// copy each of that line and its end points in the record. A later boolean whose tool met the
/// line sent both copies to SMLib: a tool on one of them could not be related to both ("relate:
/// another entity is already related to the other one"), and a cut through the line left a face
/// with two coincident vertices. The operand now shares them, as SMLib's union made it.
#[test]
fn booleans_on_solids_joined_where_they_touch_along_a_line() {
    use std::f64::consts::PI;
    let total = |s: &Session| s.model.state().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).sum::<f64>();
    let counts = |s: &Session, body: &str| {
        let m = solidcraft_kernel::measure(&s.model.state().body(body).unwrap().body).unwrap();
        (m.merged.faces, m.merged.edges, m.merged.vertices)
    };

    // The reported case: the joined pair intersected with a cylinder exactly on the first.
    let s = replay(include_str!("../../../../examples/regressions/tangent_cylinders_one_body_intersect.json"));
    let got = volume(&s, "A");
    println!("#14419 tangent cylinders ∩ coincident cylinder: {got:.6} mm³, expected {:.6}", 2.0 * PI);
    assert!((got - 2.0 * PI).abs() < 1e-6, "{got}");
    assert_eq!(counts(&s, "A"), (3, 3, 2));

    // The pair with a gap of `gap` between them, joined as one body, then `tool` combined with it.
    let pair = |gap: f64, tool: (&str, Value), operation: &str| {
        let mut s = crate::session();
        s.execute("solid.cylinder", &json!({"radius": 1, "height": 2, "base": [0, 0, 0], "axis": "Z", "body_name": "A"})).unwrap();
        s.execute("solid.cylinder", &json!({"radius": 1, "height": 2, "base": [2.0 + gap, 0, 0], "axis": "Z", "body_name": "A2"})).unwrap();
        s.execute("solid.combine", &json!({"target": "A", "tools": ["A2"], "operation": "join", "touching": "one_body"})).unwrap();
        assert_eq!(s.model.state().body("A").map(|b| b.body.shell_count()), Some(2));
        s.execute(tool.0, &tool.1).unwrap();
        s.execute("solid.combine", &json!({"target": "A", "tools": ["T"], "operation": operation}))
            .unwrap_or_else(|e| panic!("gap {gap}, {} {operation}: {e}", tool.0));
        s
    };
    let cylinder = |height: f64| ("solid.cylinder", json!({"radius": 1, "height": height, "base": [0, 0, 0], "axis": "Z", "body_name": "T"}));

    // A shorter coincident cylinder: itself.
    let s = pair(0.0, cylinder(1.0), "intersect");
    assert!((volume(&s, "A") - PI).abs() < 1e-6, "{}", volume(&s, "A"));
    assert_eq!(counts(&s, "A"), (3, 3, 2));
    // A join of the coincident cylinder adds nothing.
    let s = pair(0.0, cylinder(2.0), "join");
    assert!((total(&s) - 4.0 * PI).abs() < 1e-6, "{}", total(&s));
    // A box cutting the top 1 mm off both cylinders, through the line.
    let s = pair(0.0, ("solid.box", json!({"length": 6, "width": 4, "height": 2, "corner": [-2, -2, 1], "body_name": "T"})), "cut");
    assert!((total(&s) - 2.0 * PI).abs() < 1e-6, "{}", total(&s));
    // Apart by 0.1 mm, as before.
    let s = pair(0.1, cylinder(2.0), "intersect");
    assert!((volume(&s, "A") - 2.0 * PI).abs() < 1e-6, "{}", volume(&s, "A"));

    // Two boxes touching along an edge, intersected with a box exactly on the first.
    let mut s = crate::session();
    let unit = |corner: [f64; 3], name: &str| json!({"length": 1, "width": 1, "height": 2, "corner": corner, "body_name": name});
    s.execute("solid.box", &unit([0.0, 0.0, 0.0], "A")).unwrap();
    s.execute("solid.box", &unit([1.0, 1.0, 0.0], "A2")).unwrap();
    s.execute("solid.combine", &json!({"target": "A", "tools": ["A2"], "operation": "join", "touching": "one_body"})).unwrap();
    s.execute("solid.box", &unit([0.0, 0.0, 0.0], "T")).unwrap();
    s.execute("solid.combine", &json!({"target": "A", "tools": ["T"], "operation": "intersect"})).unwrap();
    assert!((volume(&s, "A") - 2.0).abs() < 1e-9, "{}", volume(&s, "A"));
}

/// #5562: a quarter disc in a box's side face, at its corner, revolved 360° about the box's
/// edge through the corner and cut: a hemisphere centred on the corner, its pole on that edge.
/// Dividing one of the cut's intersection edges met a point that projects onto neither surface,
/// and the fallback unwrapped that same failed projection: a kernel panic, recorded as a crash.
/// Nothing panics now; the box loses the eighth of the ball inside it, or the cut is refused
/// and the box is left whole. The side face is picked by its point (the report's face index
/// was truck's order): `p3` is its corner (15, -5, 0) and `l4` the box's upright edge there.
#[test]
fn revolve_cut_round_a_box_corner_does_not_panic() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let mut s = crate::session();
    for (command, params) in [
        ("sketch.create", json!({"plane": "XY"})),
        ("sketch.rectangle.two_point", json!({"p0": [-5.4, 7.0], "p1": [15.0, -5.0]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"direction": "positive", "distance": "10 mm", "operation": "new", "profiles": [0], "sketch": 1})),
        ("sketch.create", json!({"plane": {"face": [12.721266146083186, -5.0, 7.034827173055135]}})),
        ("sketch.circle.center", json!({"center": "p3", "radius": 4.664761515876241})),
        ("sketch.options", json!({"slice": true})),
        ("sketch.finish", json!({})),
    ] {
        s.execute(command, &params).unwrap();
    }
    let before = volume(&s, "Body1");
    let me = std::thread::current().id();
    let count = Arc::new(AtomicUsize::new(0));
    let c2 = count.clone();
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |_| {
        if std::thread::current().id() == me {
            c2.fetch_add(1, Ordering::SeqCst);
        }
    }));
    let result = s.execute("solid.revolve", &json!({"angle": "360 deg", "axis": "l4", "operation": "cut", "profiles": [2], "sketch": 3}));
    std::panic::set_hook(prev);
    assert_eq!(count.load(Ordering::SeqCst), 0, "kernel panics during the cut");
    let removed = before - volume(&s, "Body1");
    let eighth = std::f64::consts::PI * 4.664761515876241_f64.det_powi(3) / 6.0;
    match result {
        Ok(_) => assert!((removed - eighth).abs() < 0.02 * eighth, "removed {removed}, an eighth of the ball is {eighth}"),
        Err(e) => assert!(removed.abs() < 1e-9, "{e}, yet the box lost {removed}"),
    }
}

/// #5543: a grid of 121 holes cut through a plate, four of its circles drawn a second time on
/// top of themselves. Each of those was two profiles of one region and so two coincident tools:
/// the cut retried with the tool nudged and took fifty times as long. The profiles drawn twice
/// are cut once: no retry, and the plate is the one the 121 circles drawn once make.
#[test]
fn circles_drawn_twice_are_cut_once() {
    let cut = |repeats: usize| {
        let mut s = crate::session();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        s.execute("sketch.rectangle.two_point", &json!({"p0": [-35, -35], "p1": [35, 35]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("solid.extrude", &json!({"distance": 2, "operation": "new"})).unwrap();
        s.execute("sketch.create", &json!({"plane": "XY", "offset": 2})).unwrap();
        let mut centres = Vec::new();
        for i in -7i32..8 {
            for j in -8i32..9 {
                let (x, y) = (f64::from(j) * 3.45 + if i % 2 != 0 { 1.725 } else { 0.0 }, f64::from(i) * 3.0);
                if x.det_hypot(y) <= 20.7 {
                    centres.push([x, y]);
                }
            }
        }
        assert_eq!(centres.len(), 121);
        for c in centres.iter().chain(centres.iter().take(repeats)) {
            s.execute("sketch.circle.center", &json!({"center": c, "radius": 1.15})).unwrap();
        }
        s.execute("sketch.finish", &json!({})).unwrap();
        let r = s.execute("solid.extrude", &json!({"operation": "cut", "direction": "negative", "distance": 2, "targets": ["Body1"]})).unwrap();
        assert!(r["warning"].is_null(), "{}", r["warning"]);
        let state = s.model.state();
        let body = &state.body("Body1").unwrap().body;
        (body.volume_at(1e-4).unwrap(), body.face_count())
    };
    let (once, faces_once) = cut(0);
    let (twice, faces_twice) = cut(4);
    let analytic = 70.0 * 70.0 * 2.0 - 121.0 * std::f64::consts::PI * 1.15 * 1.15 * 2.0;
    assert!((once - analytic).abs() < 0.2, "{once} vs {analytic}");
    assert!((twice - once).abs() < 1e-9 * once, "{twice} vs {once}");
    assert_eq!(faces_twice, faces_once);
}

#[cfg(feature = "solidcore")]
/// #1985: the STEP export of a small enclosure never finished. The export reads its own file
/// back, and meshing the screw hole's seam cylinder never ended: the boundary walk took
/// projected angles millions of turns apart. The file is written, reads back cleanly, and holds
/// the same solid.
#[test]
fn step_export_of_an_enclosure_with_a_screw_hole_finishes_and_reads_back() {
    let s = replay(include_str!("../../../../examples/regressions/step_export_screw_hole_enclosure.json"));
    let state = s.model.state();
    let body = &state.body("Unterteil").unwrap().body;
    // 27 faces, as the file holds them: each whole turn (the hole, two standoffs) is one face.
    assert_eq!(body.face_count(), 27);
    let (text, file_faces) = read_back(&s, body);
    assert_eq!(text.matches("CYLINDRICAL_SURFACE(").count(), 7, "the seven round faces stay cylinders");
    assert_eq!(file_faces, 27);
}

#[cfg(feature = "solidcore")]
/// #1985, the reporter's second reproduction: the same walk on a standoff of a flanged
/// enclosure without a screw hole.
#[test]
fn step_export_of_a_flanged_enclosure_finishes_and_reads_back() {
    let s = replay(include_str!("../../../../examples/regressions/step_export_flanged_enclosure.json"));
    let state = s.model.state();
    let (_, file_faces) = read_back(&s, &state.body("Unterteil").unwrap().body);
    assert_eq!(file_faces, 29);
}

/// #15418 (solidcore, PR #16594): the flanged enclosure's flange walls lie on planes 1.2e-10 to
/// 9.8e-10 off the walls they continue (the booleans' rounding). The cleanup merges each pair,
/// two planes covering each other within upstream's plane tolerance with no tolerance raised:
/// 29 faces, and the body is valid.
#[test]
fn a_flanged_enclosure_s_near_coplanar_walls_merge_and_the_body_is_valid() {
    let s = replay(include_str!("../../../../examples/regressions/step_export_flanged_enclosure.json"));
    let state = s.model.state();
    let body = &state.body("Unterteil").unwrap().body;
    assert_eq!(body.face_count(), 29);
    let v = solidcraft_kernel::validity(body);
    assert!(v.ok(), "{v:?}");
}

/// #13701: the flanged enclosure's rim, floor, one side wall and the gusset's side, drafted 2
/// degrees along -x about the gusset's face x = 69 or the pocket's end wall x = 77. Both were refused
/// once ("Bad Edge fails pE->ValidateGeometry"). Over x each drafted face moves by (xn - x) t,
/// with xn the neutral plane and t = tan 2 degrees.
///
/// - The outline, 80 x 79 with corners of radius 3, has the area A and its middle at x = 40. The rim
///   tilts over it: A (32.5 - (xn - 40) t). The flange adds 20 x 79 x 2.5.
/// - The pocket stays 30 deep, as rim and floor tilt alike. About x = 69 its wall y = 76 moves with
///   the gusset's side y = 68, so the gusset stays 8 x 8. About x = 77 its wall y = 3 moves and the
///   gusset narrows.
/// - The two pins, radius 2.5, stand at x = 31.11 and 59.05 and reach down to the tilted floor.
///
/// About x = 77 the floor, 2.5 thick, is at the underside where (77 - x) t = 2.5, at x = 5.409, and
/// the pocket ends at x = 3. There it opens in a slot, which adds three edges and two vertices. 0.66.0
/// still left the underside closed. It subtracted the pocket's wedge below the underside too,
/// 7.658 mm3 that lie outside the body, and gave 38062.692 mm3.
#[test]
fn drafts_of_a_flanged_enclosure_have_their_closed_forms_and_open_the_floor() {
    let t = 2.0_f64.to_radians().det_tan();
    let outline = 80.0 * 79.0 - 9.0 * (4.0 - std::f64::consts::PI);
    for (wall, neutral, counts, by_hand) in [
        ([10.333333333333336, 76.0, 12.5], [69.0, 73.33333333333333, 7.5], [29, 72, 48], 40468.873946),
        ([60.55555555555555, 3.0, 7.5], [77.0, 53.55555555555555, 7.500000000000001], [29, 75, 50], 38070.350252),
    ] {
        let mut s = replay(include_str!("../../../../examples/regressions/step_export_flanged_enclosure.json"));
        let faces =
            json!([[75.33333333333333, 73.33333333333333, 32.5], wall, [22.242280892049127, 18.989983911611844, 2.5], [71.66666666666666, 68, 7.5]]);
        let plane = json!({"normal": [-1, 0, 0], "origin": neutral});
        s.execute("solid.draft", &json!({"angle": "2 deg", "faces": faces, "neutral": plane})).unwrap();
        let xn = neutral[0];
        // the integral of (xn - x) t over x from a to b
        let moved = |a: f64, b: f64| ((xn - a) * (xn - a) - (xn - b) * (xn - b)) * t / 2.0;
        let mut want = outline * (32.5 - (xn - 40.0) * t) + 20.0 * 79.0 * 2.5;
        want -= 30.0 * (73.0 * 74.0 + moved(3.0, 77.0));
        want += 30.0 * if xn == 69.0 { 64.0 } else { 64.0 - moved(69.0, 77.0) };
        want += std::f64::consts::PI * 6.25 * (6.0 + (2.0 * xn - 31.11 - 59.05) * t);
        // the slot, as long as the floor would lie below the underside: 73 + u t wide and u t - 2.5
        // deep at u = xn - x
        let (from, to) = (2.5 / t, xn - 3.0);
        if to > from {
            let below = |u: f64| 73.0 * (u * u * t / 2.0 - 2.5 * u) + u * u * u * t * t / 3.0 - 2.5 * u * u * t / 2.0;
            want += below(to) - below(from);
        }
        assert!((want - by_hand).abs() < 1e-6, "closed form {want}, not {by_hand}");
        let state = s.model.state();
        let body = &state.body("Unterteil").unwrap().body;
        let m = solidcraft_kernel::measure(body).unwrap();
        assert!((m.volume - want).abs() < 1e-9 * want, "about x = {xn}: {}, not {want}", m.volume);
        assert_eq!([m.merged.faces, m.merged.edges, m.merged.vertices], counts, "about x = {xn}");
        assert_eq!(m.shells, 1, "about x = {xn}");
        let v = solidcraft_kernel::validity(body);
        assert!(v.ok(), "about x = {xn}: {v:?}");
    }
}

#[cfg(feature = "solidcore")]
/// The body's STEP text, which reads back without warnings as one closed solid of the same
/// volume and area, and the number of faces the file holds.
fn read_back(s: &Session, body: &solidcraft_kernel::Body) -> (String, usize) {
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let text = solidcraft_kernel::step_export(&[body], "SolidCraft").unwrap();
    let imp = solidcraft_kernel::step_import(&text).unwrap();
    assert!(imp.warnings.is_empty(), "{:?}", imp.warnings);
    assert_eq!(imp.bodies.len(), 1);
    let back = &imp.bodies[0];
    assert!(back.closed);
    let (a, b) = (solidcraft_kernel::measure(body).unwrap(), solidcraft_kernel::measure(&back.body).unwrap());
    assert!((a.volume - b.volume).abs() < 1e-3 * a.volume, "volume {} read back as {}", a.volume, b.volume);
    assert!((a.area - b.area).abs() < 1e-3 * a.area, "area {} read back as {}", a.area, b.area);
    println!("#1985 volume {:.3} / {:.3} mm³; area {:.3} / {:.3} mm²", a.volume, b.volume, a.area, b.area);
    (text, back.file_faces)
}

/// The timeline insertion from #1765 on a small part with analytic material. The kernel test
/// separately forces the empty numerical attempts, without needing the reporter's design.
#[test]
fn shallow_cuts_rebuild_after_inserting_an_earlier_pocket() {
    let s = replay(include_str!("../../../../examples/regressions/shallow_cuts_after_earlier_pocket.json"));
    let rounded_plate = 40.0 * 30.0 * 10.0 - (4.0 - std::f64::consts::PI) * 40.0;
    // Half of each circle overlaps the existing 0.75 mm pocket.
    let expected = rounded_plate - 30.0 * 10.0 * 0.75 - 2.0 * std::f64::consts::PI * 25.0 * (1.5 - 0.75 / 2.0);
    let reopened = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    for session in [s, reopened] {
        assert!(session.model.results.iter().all(|r| r.error.is_none()));
        assert_eq!(session.model.state().bodies.len(), 1);
        let body = &session.model.state().bodies[0].body;
        assert!(body.validity().is_empty(), "{:?}", body.validity());
        let actual = volume(&session, "Plate");
        assert!((actual - expected).abs() < 0.02, "{actual} vs {expected}");
        let mesh = body.mesh(&solidcraft_kernel::MeshTolerance::chord(0.001)).unwrap();
        assert!(!mesh.contains(cad_values::Vec3::new(12.0, 14.0, 9.0)));
        assert!(mesh.contains(cad_values::Vec3::new(12.0, 14.0, 8.0)));
        assert!(!mesh.contains(cad_values::Vec3::new(20.0, 20.0, 9.5)));
        assert!(mesh.contains(cad_values::Vec3::new(20.0, 20.0, 9.0)));
    }
}

/// #2059: tabs exactly as wide as their supporting ribs share the ribs' side
/// planes. The base's remote conical chamfer must not prevent their join.
#[test]
fn eighteen_tabs_join_the_ribs_of_a_chamfered_base() {
    let s = replay(include_str!("../../../../examples/regressions/tabs_on_chamfered_ribbed_base.json"));
    let check = |s: &Session| {
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
        assert_eq!(s.model.state().bodies.len(), 1);
        let state = s.model.state();
        let body = &state.body("Base").unwrap().body;
        assert_eq!(body.shell_count(), 1);
        assert!(body.validity().is_empty(), "{:?}", body.validity());
        let mesh = body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-4)).unwrap();
        // R40 x 4 disc less its 1 x 1 chamfer, six 32 x 2 ribs
        // standing 4 above it, and eighteen 1 x 2 tabs another 8 higher.
        let expected = std::f64::consts::PI * (6400.0 - 40.0 + 1.0 / 3.0) + 1536.0 + 288.0;
        let got = mesh.measure().volume;
        assert!((got - expected).abs() < 0.1, "{got} vs {expected}");
        println!("#2059 volume {got:.6} / {expected:.6} mm³; one valid shell, eighteen tabs");
        for k in 0..6 {
            let angle = k as f64 * std::f64::consts::TAU / 6.0;
            let p =
                |x: f64, y: f64, z| cad_values::Vec3::new(x * angle.det_cos() - y * angle.det_sin(), x * angle.det_sin() + y * angle.det_cos(), z);
            for x in [15.5, 25.5, 35.5] {
                assert!(mesh.contains(p(x, 0.0, 12.0)), "tab {k} at {x}");
                assert!(!mesh.contains(p(x, 1.2, 12.0)), "tab {k} grew sideways at {x}");
            }
            assert!(mesh.contains(p(20.0, 0.0, 6.0)), "rib {k}");
            assert!(mesh.contains(p(39.5, 0.0, 2.0)), "rim {k}");
            assert!(!mesh.contains(p(39.75, 0.0, 3.75)), "chamfer {k}");
        }
        assert!((mesh.bounds().max.z - 16.0).abs() < 1e-8);
    };
    check(&s);
    let reopened = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    check(&reopened);
}

#[test]
fn buried_join_end_ignores_bodies_in_other_components() {
    for own_body in [false, true] {
        let mut s = crate::session();
        let run = |s: &mut Session, command: &str, params: Value| s.execute(command, &params).unwrap();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 8, "body_name": "Other"}));
        run(&mut s, "component.create", json!({"name": "Child"}));
        if own_body {
            run(&mut s, "solid.box", json!({"corner": [50, 0, 0], "length": 10, "width": 10, "height": 8, "body_name": "Child"}));
        }
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [2, 2], "p1": [4, 4]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 16, "operation": "join", "body_name": "Tab"}));
        let got = volume(&s, if own_body { "Child" } else { "Tab" });
        let expected = 64.0 + if own_body { 800.0 } else { 0.0 };
        assert!((got - expected).abs() < 1e-6, "{got}");
        assert!((volume(&s, "Other") - 800.0).abs() < 1e-6);
    }
}

/// Slab less a 557.68 × 100 × 120 pocket and the loft below its floor (556.68 × 99 down 4 mm to
/// 80 × 80; prismatoid: h/6 · (A_top + A_bottom + 4 A_mid)).
fn slab_pocket_loft() -> (f64, f64) {
    let slab = 900.0 * 480.0 * 160.0;
    let loft = 4.0 / 6.0 * (556.68 * 99.0 + 80.0 * 80.0 + 4.0 * (556.68 + 80.0) / 2.0 * (99.0 + 80.0) / 2.0);
    (slab - 557.68 * 100.0 * 120.0, loft)
}

#[test]
fn loft_cut_beside_a_round_hole() {
    let s = replay(include_str!("../../../../examples/regressions/loft_cut_beside_round_hole.json"));
    let (pocketed, loft) = slab_pocket_loft();
    let hole = std::f64::consts::PI * 17.5 * 17.5 * 25.0;
    let want = pocketed - loft - hole;
    let got = volume(&s, "Body1");
    assert!((got - want).abs() < 1e-6 * want, "{got} vs {want}");
}

#[test]
fn shallow_loft_cut_from_the_top_face() {
    let s = replay(include_str!("../../../../examples/regressions/shallow_loft_cut_from_top_face.json"));
    let (_, loft) = slab_pocket_loft();
    let want = 900.0 * 480.0 * 160.0 - loft;
    let got = volume(&s, "Body1");
    assert!((got - want).abs() < 1e-9 * want, "{got} vs {want}");
}

/// A carved top lofted through six closed spline sections from its slab's top face and joined
/// onto the slab. The loft lies on and above that face and shares only it with the slab, so the
/// joined top is exactly the slab plus the loft built as its own body.
#[test]
fn carved_top_lofted_onto_its_slab_joins() {
    let script = include_str!("../../../../examples/regressions/loft_join_carved_top_on_slab.json");
    let joined = replay(script);
    assert_eq!(joined.model.state().bodies.len(), 1);
    let mut apart: Value = serde_json::from_str(script).unwrap();
    let loft = apart["commands"].as_array_mut().unwrap().last_mut().unwrap();
    loft["params"]["operation"] = json!("new_body");
    loft["params"]["body_name"] = json!("Arch");
    loft["params"].as_object_mut().unwrap().remove("targets");
    let mut s = crate::session();
    s.run_script(&apart).unwrap();
    let (slab, arch) = (volume(&s, "Top"), volume(&s, "Arch"));
    assert!(slab > 0.0 && arch > 0.0, "{slab} {arch}");
    let got = volume(&joined, "Top");
    assert!((got - (slab + arch)).abs() < 1e-7 * got, "{got} vs {slab} + {arch}");
}

#[test]
fn oblique_cut_through_a_small_arc_matches_a_split() {
    let scripts = [
        include_str!("../../../../examples/regressions/oblique_cut_of_cylinder.json"),
        include_str!("../../../../examples/regressions/oblique_cut_of_cylinder_hang.json"),
    ];
    // The same bar split by the prism's tilted top: the piece above it is the cut's result.
    let mut split = crate::session();
    let script: Value = serde_json::from_str(scripts[0]).unwrap();
    let steps = script.get("commands").and_then(Value::as_array).unwrap();
    split.run_script(&Value::Array(steps[..5].to_vec())).unwrap();
    let whole = volume(&split, "Tool");
    split.execute("solid.split_body", &json!({"body": "Tool", "plane": {"origin": [0, -472, 853.91], "normal": [0, 15.44, 40]}})).unwrap();
    let above = volume(&split, "Tool");
    assert!(above < whole - 10.0, "{above} of {whole}");
    for script in scripts {
        let s = replay(script);
        let got = volume(&s, "Tool");
        assert!((got - above).abs() < 1e-6 * above, "{got} vs {above}");
    }
}

/// Joining struts that end on a bore wall reached a truck-topology panic (#268). The guard caught it,
/// but no kernel call should panic at all (wasm aborts on a panic).
#[test]
fn struts_ending_on_a_bore_wall_join_without_a_panic() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let me = std::thread::current().id();
    let count = Arc::new(AtomicUsize::new(0));
    let c2 = count.clone();
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |_| {
        if std::thread::current().id() == me {
            c2.fetch_add(1, Ordering::SeqCst);
        }
    }));
    let mut s = crate::session();
    let script: Value = serde_json::from_str(include_str!("../../../../examples/regressions/join_struts_on_bore_wall.json")).unwrap();
    let result = s.run_script(&script);
    std::panic::set_hook(prev);
    assert_eq!(count.load(Ordering::SeqCst), 0, "kernel panics during the join");
    result.unwrap();
    assert_eq!(s.model.state().bodies.len(), 1);
}

/// A blind Ø2 hole into the flat back of a long D-profile bar ends 2 mm short of the round front,
/// yet the cut was refused (#544). It removes π · 1² · 10 mm³ (within 5 %: the measure tessellates
/// the small bore) and adds the bore's wall and floor to the bar's six faces.
#[test]
fn blind_hole_into_a_long_d_profile_bar_stops_short_of_the_round_front() {
    let script: Value = serde_json::from_str(include_str!("../../../../examples/regressions/blind_hole_in_long_d_profile.json")).unwrap();
    let steps = script.get("commands").and_then(Value::as_array).unwrap();
    let mut s = crate::session();
    s.run_script(&Value::Array(steps[..5].to_vec())).unwrap();
    let bar = volume(&s, "Slat");
    s.run_script(&Value::Array(steps[5..].to_vec())).unwrap();
    let hole = std::f64::consts::PI * 10.0;
    let removed = bar - volume(&s, "Slat");
    assert!((removed - hole).abs() < 0.05 * hole, "removed {removed} vs {hole}");
    let faces = s.model.state().body("Slat").map(|b| solidcraft_kernel::measure(&b.body).unwrap().merged.faces);
    assert_eq!(faces, Some(8));
}

/// A ring pocket cut from below a recess leaves a 0.5 mm floor joining the outer wall to the inner
/// block: one connected part, yet the cut left two bodies and lost volume (#545).
#[test]
fn ring_cut_below_a_recess_keeps_the_part_in_one_body() {
    let s = replay(include_str!("../../../../examples/regressions/ring_cut_below_recess_thin_floor.json"));
    let bodies: Vec<(String, f64)> = s.model.state().bodies.iter().map(|b| (b.name.clone(), volume(&s, &b.name))).collect();
    let want = 100.0 * 100.0 * 30.0 - 88.0 * 88.0 * 12.0 - (95.0 * 95.0 - 68.0 * 68.0) * 17.5;
    assert_eq!(bodies.len(), 1, "{bodies:?}");
    let got = volume(&s, "Frame");
    assert!((got - want).abs() < 1e-9 * want, "{got} vs {want}");
}

/// Four ribs joined on a rounded lid, standing on the plate over the skirt and flush with the
/// window's sides: each adds exactly its own material and nothing changes away from it. The
/// joins displaced the tool and one left a slit through the far side of the skirt and plate
/// (#616), which no volume shows: the area does. The reply of each join carries its warning, as
/// the timeline does (an agent placing parts over MCP saw none).
#[test]
fn ribs_flush_with_a_window_change_nothing_away_from_them() {
    let script: Value = serde_json::from_str(include_str!("../../../../examples/regressions/lid_ribs_flush_with_window.json")).unwrap();
    let steps = script.get("commands").and_then(Value::as_array).unwrap();
    let (lid, ribs) = steps.split_at(steps.len() - 4);
    let mut s = crate::session();
    s.run_script(&Value::Array(lid.to_vec())).unwrap();
    let measure = |s: &Session| s.model.state().body("Lid").map(|b| solidcraft_kernel::measure(&b.body).unwrap()).unwrap();
    let (v0, a0) = (measure(&s).volume, measure(&s).area);
    // The plate with its rounded corners, the skirt, less the window, the slot and the notch
    // through the skirt: (76.8 × 89.3 - (4 - π) × 9) × 2.4 + (71.5 × 84 - 68.5 × 81) × 3
    // - 68 × 61 × 2.4 - 44 × 10 × 2.4 - 22 × 1.5 × 3.
    let lid = (76.8 * 89.3 - (4.0 - std::f64::consts::PI) * 9.0) * 2.4 + (71.5 * 84.0 - 68.5 * 81.0) * 3.0
        - 68.0 * 61.0 * 2.4
        - 44.0 * 10.0 * 2.4
        - 22.0 * 1.5 * 3.0;
    assert!((v0 - lid).abs() < 1e-3, "{v0} vs {lid}");
    for (i, rib) in ribs.iter().enumerate() {
        let reply = s.execute(rib["command"].as_str().unwrap(), &rib["params"]).unwrap();
        let id = reply["feature"].as_u64().unwrap();
        let result = s.model.result(id).unwrap();
        assert_eq!(reply["warning"], json!(result.warning), "the reply says what the timeline says");
        assert!(!result.warning.as_deref().unwrap_or_default().contains("tool displacement"), "{:?}", result.warning);
        let m = measure(&s);
        let n = (i + 1) as f64;
        // The measure's accuracy: SMLib's mass properties come within 2e-7 of a closed form.
        let (dv, da) = (2e-7 * m.volume, 2e-7 * m.area);
        // 1.6 x 6 x 11.7 less the 1.35 x 6 x 3 inside the skirt.
        assert!((m.volume - (v0 + n * 88.02)).abs() < dv, "rib {}: {}", i + 1, m.volume - v0);
        // Top 9.6, outer side 6 x 8.7 above the skirt, inner side 6 x 11.7 (flush with the
        // window's side), ends 2 x (1.6 x 11.7 - 1.35 x 3); the skirt top 8.1, its inner side
        // 18 and 1.5 of the plate go under the rib.
        let area = 9.6 + 52.2 + 70.2 + 29.34 - 8.1 - 18.0 - 1.5;
        assert!((m.area - (a0 + n * area)).abs() < da, "rib {}: area {} (no slit adds any)", i + 1, m.area - a0);
    }
    let bounds = s.model.state().body("Lid").unwrap().body.mesh(&solidcraft_kernel::MeshTolerance::chord(0.01)).unwrap().bounds();
    assert!((bounds.max.z - 14.1).abs() < 1e-9, "{}", bounds.max.z);
}

/// #679: one sketch of a 2 × 2 grid of 10 mm squares; three cells extruded up 10 mm (XO/XX) and
/// three down 10 mm, joined (XX/OX). The two L's meet back to back over two whole cells, along
/// an edge and at the centre: one solid of 6 cells × 10 mm × 100 mm².
#[test]
fn ls_extruded_up_and_down_from_one_grid_join() {
    let mut s = crate::session();
    let run = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Grid"}));
    for (p0, p1) in [([-10, -10], [0, 0]), ([0, -10], [10, 0]), ([-10, 0], [0, 10]), ([0, 0], [10, 10])] {
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": p0, "p1": p1}));
    }
    run(&mut s, "sketch.finish", json!({}));
    let cells = |pts: &[[f64; 2]]| Value::Array(pts.iter().map(|p| json!({"point": p})).collect());
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "Grid", "profiles": cells(&[[-5., 5.], [-5., -5.], [5., -5.]]), "distance": 10, "body_name": "Logo"}),
    );
    let reply = run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "Grid", "profiles": cells(&[[-5., 5.], [5., 5.], [5., -5.]]), "distance": "10 mm", "direction": "negative", "operation": "join"}),
    );
    assert!(reply["warning"].as_str().is_none_or(|w| !w.contains("tool displacement")), "{reply}");
    let st = s.model.state();
    assert_eq!(st.bodies.len(), 1);
    let body = &st.body("Logo").unwrap().body;
    assert_eq!(body.shell_count(), 1);
    assert!(body.validity().is_empty(), "{:?}", body.validity());
    let v = volume(&s, "Logo");
    assert!((v - 6000.0).abs() < 1e-6, "{v}");
}

/// This process's CPU time (all threads), peak resident memory and current resident set, where
/// the system says (Linux: /proc/self); `None` elsewhere, or when the resident set is missing.
/// All three are the whole process's: a test that bounds its own work by them runs alone in a
/// child process ([`in_own_process`]).
fn cpu_and_peak_memory() -> Option<(std::time::Duration, u64, u64)> {
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    // utime and stime, in clock ticks (100 a second on Linux), after the command's name.
    let fields: Vec<&str> = stat.rsplit_once(')')?.1.split_whitespace().collect();
    let ticks = fields.get(11)?.parse::<u64>().ok()?.checked_add(fields.get(12)?.parse::<u64>().ok()?)?;
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let peak = proc_status_bytes(&status, "VmHWM")?;
    let resident = proc_status_bytes(&status, "VmRSS")?;
    Some((std::time::Duration::from_millis(ticks.checked_mul(10)?), peak, resident))
}

/// One `Vm*:` field from `/proc/self/status`, in bytes (the kB figure times 1024).
fn proc_status_bytes(status: &str, field: &str) -> Option<u64> {
    let prefix = format!("{field}:");
    let kb: u64 = status.lines().find_map(|line| line.strip_prefix(&prefix))?.trim().trim_end_matches("kB").trim().parse().ok()?;
    kb.checked_mul(1024)
}

fn own_work_memory_error(hwm_before: u64, rss_before: u64, hwm_after: u64, rss_after: u64) -> Option<String> {
    let peak = hwm_after.saturating_sub(hwm_before);
    if peak >= (1 << 30) {
        return Some(format!("the press/pull grew the peak memory by {} MB", peak >> 20));
    }
    let resident = rss_after.saturating_sub(rss_before);
    if resident >= (1 << 30) {
        return Some(format!("the press/pull grew the resident memory by {} MB", resident >> 20));
    }
    None
}

// The press/pull bound, the extra past it, and the most of the peak-minus-resident gap to cover.
const MEMORY_BOUND: u64 = 1 << 30;
const NEIGHBOUR_MARGIN: u64 = 100 << 20;
const HWM_GAP_CAP: u64 = 1 << 30;

/// Bytes written in the parent while the child measures: the 1 GiB bound, plus this process's
/// peak-minus-resident gap (capped at 1 GiB, or 0 when `/proc` cannot be read), plus 100 MiB.
fn neighbour_len() -> usize {
    let gap = std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| {
            let hwm = proc_status_bytes(&status, "VmHWM")?;
            let rss = proc_status_bytes(&status, "VmRSS")?;
            Some(hwm.saturating_sub(rss).min(HWM_GAP_CAP))
        })
        .unwrap_or(0);
    (MEMORY_BOUND + gap.saturating_sub(FREED_NEIGHBOURS.load(std::sync::atomic::Ordering::Relaxed)) + NEIGHBOUR_MARGIN) as usize
}

/// Bytes of neighbour this process has already written and freed. Each leaves its size in the
/// peak-minus-resident gap, which the next neighbour must not cover again (it grew to 2.1 GiB).
static FREED_NEIGHBOURS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Held by [`in_own_process`] while its child measures, so two such tests of one test process
/// never hold neighbour buffers at once.
static OWN_PROCESS_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Set in the child process that [`in_own_process`] runs a test in.
const OWN_PROCESS: &str = "SOLIDCRAFT_TEST_OWN_PROCESS";
/// Set only by [`in_own_process`], on the children it spawns. A process that has it and cannot
/// prove it is the child fails instead of spawning again, so the chain stops at depth 1.
const OWN_PROCESS_DEPTH: &str = "SOLIDCRAFT_TEST_OWN_PROCESS_DEPTH";
/// The child's line on stdout when its measurement has started ([`OwnProcess::measuring`]).
const MEASURING: &str = "own process: measuring";

/// A test running alone in a child process of this test binary.
struct OwnProcess;

impl OwnProcess {
    /// Says the measurement has started and waits until the parent has run its neighbour, so the
    /// neighbour's memory goes up inside every measurement.
    fn measuring(&self) {
        println!("{MEASURING}");
        let mut line = String::new();
        let _ = std::io::stdin().read_line(&mut line);
    }
}

/// The spawned child: `SOLIDCRAFT_TEST_OWN_PROCESS` is 32 lowercase hex digits and
/// `solidcraft-own-process-{nonce}` in the temp dir holds `{parent pid}\n{test}`, with that pid
/// this process's parent. A leaked `1`, an empty value, the test name, uppercase hex, or a nonce
/// whose proof a dead parent left behind is not a child.
fn is_own_process_child(test: &str) -> bool {
    let Ok(nonce) = std::env::var(OWN_PROCESS) else {
        return false;
    };
    if nonce.len() != 32 || !nonce.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return false;
    }
    let Ok(body) = std::fs::read_to_string(own_process_proof_path(&nonce)) else {
        return false;
    };
    let Some((pid, name)) = body.split_once('\n') else {
        return false;
    };
    let Ok(pid) = pid.parse::<u32>() else {
        return false;
    };
    name == test && parent_pid().is_none_or(|parent| parent == pid)
}

/// This process's parent where the system says (Unix); `None` elsewhere.
fn parent_pid() -> Option<u32> {
    #[cfg(unix)]
    {
        Some(std::os::unix::process::parent_id())
    }
    #[cfg(not(unix))]
    {
        None
    }
}

fn own_process_proof_path(nonce: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("solidcraft-own-process-{nonce}"))
}

/// 32 lowercase hex digits. `/dev/urandom` when it can be read; otherwise the pid, the time and
/// a counter.
fn own_process_nonce() -> String {
    static FALLBACK: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let mut bytes = [0u8; 16];
    if let Ok(mut random) = std::fs::File::open("/dev/urandom")
        && std::io::Read::read_exact(&mut random, &mut bytes).is_ok()
    {
        return bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    }
    let pid = std::process::id();
    let time = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| u64::try_from(elapsed.as_nanos()).ok())
        .unwrap_or(0);
    // Low 32 bits: the formatted nonce is 8 + 16 + 8 hex digits.
    let n = FALLBACK.fetch_add(1, std::sync::atomic::Ordering::Relaxed) & 0xffff_ffff;
    format!("{pid:08x}{time:016x}{n:08x}")
}

/// The proof file. Dropped when the parent returns, so a panic still removes it.
struct OwnProcessProof {
    path: std::path::PathBuf,
}

impl OwnProcessProof {
    /// Writes `{this pid}\n{test}`. The caller spawns only after this returns.
    fn create(nonce: &str, test: &str) -> Self {
        let path = own_process_proof_path(nonce);
        let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(&path).unwrap();
        let proof = Self { path };
        std::io::Write::write_all(&mut file, format!("{}\n{test}", std::process::id()).as_bytes()).unwrap();
        proof
    }
}

impl Drop for OwnProcessProof {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// `std::process::Command` has no kill-on-drop. The flag is honoured by the spawned child, so a
/// panicking parent does not leave it blocked on stdin.
trait CommandKillOnDrop {
    fn kill_on_drop(&mut self, kill_on_drop: bool) -> OwnProcessSpawn<'_>;
}

struct OwnProcessSpawn<'a> {
    command: &'a mut std::process::Command,
    kill_on_drop: bool,
}

impl CommandKillOnDrop for std::process::Command {
    fn kill_on_drop(&mut self, kill_on_drop: bool) -> OwnProcessSpawn<'_> {
        OwnProcessSpawn { command: self, kill_on_drop }
    }
}

impl OwnProcessSpawn<'_> {
    fn spawn(&mut self) -> std::io::Result<OwnProcessChild> {
        Ok(OwnProcessChild { child: self.command.spawn()?, kill_on_drop: self.kill_on_drop })
    }
}

struct OwnProcessChild {
    child: std::process::Child,
    kill_on_drop: bool,
}

impl OwnProcessChild {
    fn take_stderr(&mut self) -> Option<std::process::ChildStderr> {
        self.child.stderr.take()
    }

    fn take_stdin(&mut self) -> Option<std::process::ChildStdin> {
        self.child.stdin.take()
    }

    fn take_stdout(&mut self) -> Option<std::process::ChildStdout> {
        self.child.stdout.take()
    }

    fn wait(&mut self) -> std::io::Result<std::process::ExitStatus> {
        let status = self.child.wait()?;
        // Reaped: dropping the handle must not signal the pid again.
        self.kill_on_drop = false;
        Ok(status)
    }
}

impl Drop for OwnProcessChild {
    fn drop(&mut self) {
        if self.kill_on_drop {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

/// The most of one pipe's output [`drain_child`] and [`drain_pipe`] keep: the first
/// [`HEAD_KEPT`] bytes and the last [`TAIL_KEPT`], so a child that never stops writing cannot fill
/// this process's memory and libtest's summary and a panic message, which come last, survive.
/// Only the tests that read what a child wrote back measure this, and those run the child through a
/// shell, so they are `#[cfg(unix)]`: on Windows nothing reads it and clippy denies the build.
#[cfg(unix)]
const OUTPUT_KEPT: usize = HEAD_KEPT + TAIL_KEPT;
const HEAD_KEPT: usize = 4 << 20;
const TAIL_KEPT: usize = 4 << 20;
/// The most one read takes, so a stream with no newline is cut into pieces and not held whole.
const READ_CHUNK: u64 = 1 << 20;
/// The head and the tail of a byte stream, with a count of the bytes between them that were dropped.
#[derive(Default)]
struct HeadAndTail {
    head: Vec<u8>,
    tail: std::collections::VecDeque<u8>,
    omitted: u64,
}

impl HeadAndTail {
    fn push(&mut self, mut data: &[u8]) {
        let room = HEAD_KEPT - self.head.len();
        let (first, rest) = data.split_at(room.min(data.len()));
        self.head.extend_from_slice(first);
        data = rest;
        if data.len() >= TAIL_KEPT {
            self.omitted += (self.tail.len() + data.len() - TAIL_KEPT) as u64;
            self.tail.clear();
            data = &data[data.len() - TAIL_KEPT..];
        } else {
            let over = (self.tail.len() + data.len()).saturating_sub(TAIL_KEPT);
            self.tail.drain(..over);
            self.omitted += over as u64;
        }
        self.tail.extend(data);
    }

    /// Decoded once, whole, so a character cut by a read is not two replacements. With nothing
    /// omitted the head and the tail are one buffer, so a character across the head's end is
    /// whole. With bytes omitted, the head ends and the tail starts at character boundaries (the
    /// half characters are counted as omitted), so the cut invents no replacement character.
    fn into_text(self) -> String {
        let mut tail: Vec<u8> = self.tail.into_iter().collect();
        if self.omitted == 0 {
            let mut all = self.head;
            all.append(&mut tail);
            return String::from_utf8_lossy(&all).into_owned();
        }
        let mut omitted = self.omitted;
        let mut head = self.head;
        // Cut on the raw bytes: the last character boundary is at most 3 bytes back, whatever
        // invalid bytes the head holds before it (`from_utf8` would stop at the first of them).
        let mut start = head.len();
        for back in 1..=3.min(head.len()) {
            let at = head.len() - back;
            let byte = head[at];
            if byte & 0xC0 == 0x80 {
                continue;
            }
            let wanted = match byte {
                0xC0..=0xDF => 2,
                0xE0..=0xEF => 3,
                0xF0..=0xF7 => 4,
                _ => 1,
            };
            if back < wanted {
                start = at;
            }
            break;
        }
        omitted += (head.len() - start) as u64;
        head.truncate(start);
        // A character is at most 4 bytes, so at most 3 continuation bytes start a cut tail.
        let lead = tail.iter().take(3).take_while(|b| **b & 0xC0 == 0x80).count();
        omitted += lead as u64;
        let mut text = String::from_utf8_lossy(&head).into_owned();
        text.push_str(&format!("\n[{omitted} bytes omitted]\n"));
        text.push_str(&String::from_utf8_lossy(&tail[lead..]));
        text
    }
}

/// Reads `child`'s stdout and stderr to their ends and waits for it, returning its status and
/// both outputs as text, each with its head and tail kept (see [`OUTPUT_KEPT`]). Both pipes are
/// drained as they fill (a child that writes more than a pipe holds, 64 KiB, blocks until they
/// are). Bytes are read, not text: output that is not UTF-8 is decoded lossily, and is not the end
/// of the output (`read_line` fails on it, the pipe is then left unread, and a child that writes
/// more waits for ever). `on_measuring` runs when a stdout line ends with [`MEASURING`], also when
/// that line is longer than a read.
///
/// There is no time limit here: a limit that kills the child (see [`wait_child_output`]) does not
/// stop a grandchild that inherited the pipes and keeps them open, and the pipes are read to their
/// ends, so such a grandchild holds this up until it exits or closes them.
fn drain_child(child: &mut OwnProcessChild, mut on_measuring: impl FnMut(&str)) -> (std::process::ExitStatus, String) {
    use std::io::{BufRead, Read};
    let errors = drain_pipe(child.take_stderr());
    let mut stdout = std::io::BufReader::new(child.take_stdout().unwrap());
    let mut kept = HeadAndTail::default();
    let mut bytes = Vec::new();
    // The last bytes of the line so far, its trailing white space left out, never more than the
    // marker's length: a line ends with the marker, and then only white space (any amount),
    // exactly when this ends with it. `gap` holds the white space since, also at most that
    // long (only the last bytes of a run can be in the window), and is put before the next
    // content, so the window is what a scan of the whole line would see.
    let mut line_end: Vec<u8> = Vec::new();
    let mut gap: Vec<u8> = Vec::new();
    let mut check = |line_end: &mut Vec<u8>, gap: &mut Vec<u8>| {
        // libtest's "test <name> ... " can open the line.
        if line_end.ends_with(MEASURING.as_bytes()) {
            on_measuring(&String::from_utf8_lossy(line_end));
        }
        line_end.clear();
        gap.clear();
    };
    let mut line_open = false;
    loop {
        bytes.clear();
        if (&mut stdout).take(READ_CHUNK).read_until(b'\n', &mut bytes).unwrap_or(0) == 0 {
            break;
        }
        kept.push(&bytes);
        let core = bytes.trim_ascii_end();
        if core.is_empty() {
            gap.extend_from_slice(&bytes);
        } else {
            line_end.append(&mut gap);
            line_end.extend_from_slice(core);
            gap.extend_from_slice(&bytes[core.len()..]);
        }
        for buffer in [&mut line_end, &mut gap] {
            if buffer.len() > MEASURING.len() {
                buffer.drain(..buffer.len() - MEASURING.len());
            }
        }
        line_open = !bytes.ends_with(b"\n");
        if !line_open {
            check(&mut line_end, &mut gap);
        }
    }
    if line_open {
        check(&mut line_end, &mut gap);
    }
    let status = child.wait().unwrap();
    let mut text = kept.into_text();
    text.push_str(&errors.join().unwrap());
    (status, text)
}

/// Whether an own-process child passed: it exited with success, it said it was measuring, and
/// libtest reported its one test passed (that summary is the last thing written, so the kept tail has it). `measured` is what the stream scan saw (`on_measuring`
/// ran), not a search of `text`, which has its middle dropped (see [`OUTPUT_KEPT`]); `--exact`
/// matches nothing (and passes) if the name is wrong, so the child must have run the test.
fn own_process_passed(success: bool, measured: bool, text: &str) -> bool {
    success && measured && text.contains("1 passed")
}

/// `Some` only in the child this process spawned to run `test` alone (a leaked env value is not
/// enough). Otherwise runs that child, fails unless it passed, and returns `None`. A test that
/// bounds its own work by the whole process's peak memory or CPU time measures only that work
/// there: under `cargo test` every other test in the binary runs in the same process, and one
/// raised the peak by over a gigabyte. Once the child says it is measuring, this process
/// writes a neighbour of the 1 GiB bound plus its peak-minus-resident gap (capped at 1 GiB) plus
/// 100 MiB, so the peak rises by more than the bound when that gap is within the cap. Resident-set
/// growth is bounded too, so a reading of this process still fails when the peak was already
/// higher than the cap.
fn in_own_process(test: &str) -> Option<OwnProcess> {
    if is_own_process_child(test) {
        return Some(OwnProcess);
    }
    // Only a spawned child has the depth marker: one that could not prove itself fails here
    // rather than spawning a child of its own (the chain ran past 8,000 processes).
    assert!(
        std::env::var_os(OWN_PROCESS_DEPTH).is_none(),
        "{test}: this process was started by in_own_process but cannot verify its proof file \
         {OWN_PROCESS}={:?} in {} (unreadable, missing, or not this parent's); refusing to start another own process",
        std::env::var(OWN_PROCESS).unwrap_or_default(),
        std::env::temp_dir().display()
    );
    // One neighbour at a time: parallel tests of this binary would otherwise each hold a buffer of
    // over a gibibyte in this process while their children measure.
    let _alone = OWN_PROCESS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let nonce = own_process_nonce();
    let _proof = OwnProcessProof::create(&nonce, test);
    // `--include-ignored` always: the parent was selected, ignored or not, and `--` keeps the name
    // from being read as a flag's value. Nothing in the parent's arguments is copied (`--skip
    // --ignored` has `--ignored` as a value).
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--include-ignored", "--exact", "--nocapture", "--test-threads=1", "--", test])
        .env(OWN_PROCESS, &nonce)
        .env(OWN_PROCESS_DEPTH, "1")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut stdin = child.take_stdin();
    let mut neighbour = None;
    let (status, text) = drain_child(&mut child, |_| {
        // Held until the child exits, so this process's neighbour stays inside the measurement.
        neighbour = Some(std::hint::black_box(vec![1u8; neighbour_len()]));
        if let Some(mut stdin) = stdin.take() {
            use std::io::Write;
            let _ = stdin.write_all(b"go\n");
        }
    });
    drop(stdin);
    // Whether the stream scan saw the measuring line (the neighbour is made then).
    let measured = neighbour.is_some();
    if let Some(neighbour) = neighbour.take() {
        FREED_NEIGHBOURS.fetch_add(neighbour.len() as u64, std::sync::atomic::Ordering::Relaxed);
    }
    // `--exact` matches nothing (and passes) if the name is wrong: the child must have run it.
    assert!(own_process_passed(status.success(), measured, &text), "{test} in its own process:\n{text}");
    None
}

/// A child that writes bytes that are not UTF-8 and then more than a pipe holds on stdout and on
/// stderr is read to its end: reading stopped at the first such byte, so the child blocked on a
/// full pipe for ever and `in_own_process` waited for it for ever.
#[cfg(unix)]
#[test]
fn own_process_helper_drains_non_utf8_and_large_output() {
    let mut child = std::process::Command::new("sh")
        .args(["-c", "printf '\\377\\n'; head -c 300000 /dev/zero | tr '\\0' x; echo; printf '\\377' >&2; head -c 300000 /dev/zero | tr '\\0' y >&2"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let pid = child.child.id();
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = sender.send(drain_child(&mut child, |_| {}));
    });
    let Ok((status, text)) = receiver.recv_timeout(std::time::Duration::from_secs(20)) else {
        // Hung: kill the child (by its pid only) so the test ends and leaves nothing behind.
        let _ = std::process::Command::new("kill").arg("-9").arg(pid.to_string()).status();
        panic!("the child's output was not read to its end within 20 s");
    };
    assert!(status.success(), "{status}");
    assert_eq!(text.matches('x').count(), 300_000, "stdout was cut short");
    assert_eq!(text.matches('y').count(), 300_000, "stderr was cut short");
}

/// Runs `script` under `sh` through [`drain_child`] on its own thread, so a read that never ends
/// fails the test after 30 s (the child is killed by its pid) and does not hang it. Returns the text
/// and how many times `on_measuring` ran.
#[cfg(unix)]
fn drain_script(script: &str) -> (String, usize) {
    let mut child = std::process::Command::new("sh")
        .args(["-c", script])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let pid = child.child.id();
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut calls = 0;
        let (status, text) = drain_child(&mut child, |_| calls += 1);
        let _ = sender.send((status, text, calls));
    });
    let Ok((status, text, calls)) = receiver.recv_timeout(std::time::Duration::from_secs(30)) else {
        let _ = std::process::Command::new("kill").arg("-9").arg(pid.to_string()).status();
        panic!("the child's output was not read to its end within 30 s");
    };
    assert!(status.success(), "{status}");
    (text, calls)
}

/// A child that writes more than [`OUTPUT_KEPT`] on stdout, ending with libtest's summary, and
/// more than that on stderr, ending with a panic message, is read with both ends kept and a
/// marker that counts exactly the bytes left out. Only the first bytes were kept, so a passing
/// child was reported as failed and a failing child's panic message was dropped.
#[cfg(unix)]
#[test]
fn own_process_helper_keeps_the_head_and_the_tail_of_large_output() {
    let summary = "test result: ok. 1 passed";
    let panic_text = "panicked at the end";
    let filler = OUTPUT_KEPT + 2 * READ_CHUNK as usize;
    let script = format!(
        "echo '{MEASURING}'; head -c {filler} /dev/zero | tr '\\0' a; echo; echo '{summary}'; head -c {filler} /dev/zero | tr '\\0' e >&2; echo >&2; echo '{panic_text}' >&2"
    );
    let (text, calls) = drain_script(&script);
    assert_eq!(calls, 1, "the measuring line was not seen");
    assert!(text.starts_with(MEASURING), "the head was not kept");
    assert!(text.contains(summary), "the stdout summary was dropped ({} bytes kept)", text.len());
    assert!(text.trim_end().ends_with(panic_text), "the stderr tail was dropped");
    let stdout_total = MEASURING.len() + 1 + filler + 1 + summary.len() + 1;
    let stderr_total = filler + 1 + panic_text.len() + 1;
    for total in [stdout_total, stderr_total] {
        let marker = format!("[{} bytes omitted]", total - OUTPUT_KEPT);
        assert!(text.contains(&marker), "no `{marker}` in the text");
    }
    assert!(text.len() < 2 * OUTPUT_KEPT + 200, "{} bytes kept", text.len());
}

/// The measuring line is seen when it straddles a read boundary, wherever it is cut: the line was
/// tested one read at a time, so `on_measuring` never ran and the child waited for ever.
#[cfg(unix)]
#[test]
fn own_process_helper_sees_a_measuring_line_split_at_every_read_boundary() {
    for before_boundary in 0..=MEASURING.len() {
        let padding = READ_CHUNK as usize - before_boundary;
        let script = format!("head -c {padding} /dev/zero | tr '\\0' a; echo '{MEASURING}'");
        let (text, calls) = drain_script(&script);
        assert_eq!(calls, 1, "{before_boundary} bytes of the marker before the boundary: the line was not seen");
        assert!(text.contains(MEASURING));
    }
}

/// A multi-byte character cut by a read boundary is one character, not two replacements.
#[cfg(unix)]
#[test]
fn own_process_helper_keeps_a_character_split_at_a_read_boundary() {
    let script = format!("head -c {} /dev/zero | tr '\\0' a; printf '\\303\\251\\n'", READ_CHUNK - 1);
    let (text, _) = drain_script(&script);
    assert!(text.contains('\u{e9}') && !text.contains('\u{fffd}'), "the character was cut");
}

/// A passing child is reported as passed whether its measuring line is in the kept text or not:
/// the verdict was read from the kept text, so a line in the dropped middle, or cut by the head's
/// end, failed a child that passed.
#[cfg(unix)]
#[test]
fn own_process_verdict_does_not_depend_on_the_kept_text() {
    let summary = "echo 'test result: ok. 1 passed'";
    let straddles = format!(
        "head -c {} /dev/zero | tr '\\0' a; echo '{MEASURING}'; head -c {} /dev/zero | tr '\\0' b; echo; {summary}",
        HEAD_KEPT - 5,
        OUTPUT_KEPT
    );
    let in_middle = format!(
        "head -c {} /dev/zero | tr '\\0' a; echo; echo '{MEASURING}'; head -c {} /dev/zero | tr '\\0' b; echo; {summary}",
        HEAD_KEPT + 10,
        TAIL_KEPT + 10
    );
    for (what, script) in [("straddling the head cut", straddles), ("in the omitted middle", in_middle)] {
        let (text, calls) = drain_script(&script);
        assert_eq!(calls, 1, "{what}: the measuring line was not seen");
        assert!(own_process_passed(true, calls > 0, &text), "{what}: a passing child was reported as failed");
        assert!(!own_process_passed(true, false, &text), "{what}: a child that never measured passed");
    }
}

/// Output between one and two buffers long, with nothing omitted, is decoded as one text: a
/// character across byte [`HEAD_KEPT`] was two replacements. When bytes are omitted, neither the
/// head nor the tail ends or starts in a half character, so the cut makes no replacement.
#[cfg(unix)]
#[test]
fn own_process_helper_keeps_a_character_at_the_head_cut() {
    let script = format!("head -c {} /dev/zero | tr '\\0' a; printf '\\303\\251\\n'", HEAD_KEPT - 1);
    let (text, _) = drain_script(&script);
    assert!(text.contains('\u{e9}') && !text.contains('\u{fffd}'), "the character was cut: {} replacements", text.matches('\u{fffd}').count());
    assert!(!text.contains("omitted"), "nothing was omitted");
    // Omitted: a character across the head cut and one across the tail's start.
    let script = format!(
        "head -c {} /dev/zero | tr '\\0' a; printf '\\303\\251'; head -c {} /dev/zero | tr '\\0' b; printf '\\303\\251'; head -c {} /dev/zero | tr '\\0' c; echo",
        HEAD_KEPT - 1,
        TAIL_KEPT,
        TAIL_KEPT - 1
    );
    let (text, _) = drain_script(&script);
    assert!(text.contains("bytes omitted"), "bytes were omitted");
    assert!(!text.contains('\u{fffd}'), "a cut made {} replacements", text.matches('\u{fffd}').count());
}

/// The measuring line is seen with any amount of white space after it, also across a read
/// boundary: only 64 bytes after the marker were carried, so 100 spaces hid it.
#[cfg(unix)]
#[test]
fn own_process_helper_sees_a_measuring_line_followed_by_long_white_space() {
    for (before, spaces) in [(READ_CHUNK as usize, 100), (2_000_000, 100), (10, 100), (READ_CHUNK as usize - 5, 3 * READ_CHUNK as usize)] {
        let script = format!("head -c {before} /dev/zero | tr '\\0' a; printf '\\n{MEASURING}'; head -c {spaces} /dev/zero | tr '\\0' ' '; echo");
        let (_, calls) = drain_script(&script);
        assert_eq!(calls, 1, "{before} bytes before and {spaces} spaces after: the line was not seen");
    }
    // White space inside the marker does not make one.
    let (_, calls) = drain_script(&format!("printf 'own process:  measuring\\n'; printf '{MEASURING}x\\n'"));
    assert_eq!(calls, 0);
}

/// White space that ends within 3 bytes of a read boundary is kept exactly: a run of it was
/// collapsed to one space, so `own process:<tab>measuring` was seen as the marker. What is seen is
/// what a scan of the whole line sees, at every offset from -3 to +3 around the boundary.
#[cfg(unix)]
#[test]
fn own_process_helper_keeps_white_space_exact_at_a_read_boundary() {
    for offset in -3i64..=3 {
        for (ws, ws_len) in [("\\t", 1usize), ("   ", 3), ("\\r", 1), (" \\t ", 3)] {
            // The white space ends `offset` bytes from the boundary.
            let marker_text = "own process:";
            for (between, label) in [(true, "white space inside the marker"), (false, "white space after the marker")] {
                let (head, tail) = if between { (marker_text, "measuring") } else { (MEASURING, "") };
                let padding = (READ_CHUNK as i64 + offset) as usize - head.len() - ws_len;
                let script = format!("head -c {padding} /dev/zero | tr '\\0' a; printf '{head}{ws}'; printf '{tail}\\n'");
                let (_, calls) = drain_script(&script);
                let expected = if between { 0 } else { 1 };
                assert_eq!(calls, expected, "{label} {ws:?} ending {offset} bytes from the read boundary");
            }
        }
    }
}

/// A character cut by the head's end is dropped whole, wherever it falls from -3 to +3 bytes around
/// the cut and whatever invalid bytes came first: the cut was found by the first decoding error, so an
/// early invalid byte left the half character as an extra replacement.
#[cfg(unix)]
#[test]
fn own_process_helper_cuts_the_head_on_a_character_after_an_invalid_byte() {
    for (character, bytes) in [("\\303\\251", 2usize), ("\\342\\202\\254", 3), ("\\360\\237\\230\\200", 4)] {
        for offset in -3i64..=3 {
            // The character starts `offset` bytes from the head's end, after one invalid byte.
            let padding = (HEAD_KEPT as i64 + offset) as usize - 1;
            let script = format!(
                "printf '\\377'; head -c {padding} /dev/zero | tr '\\0' a; printf '{character}'; head -c {} /dev/zero | tr '\\0' b; echo",
                TAIL_KEPT + 100
            );
            let (text, _) = drain_script(&script);
            assert!(text.contains("bytes omitted"), "{bytes}-byte character at {offset}: nothing omitted");
            assert_eq!(text.matches('\u{fffd}').count(), 1, "{bytes}-byte character at {offset}: the cut made extra replacements");
        }
    }
}

/// Press/pull on the sensor enclosure's lid top: joining the pulled face's prism imprints the
/// contact (#825), and boxing the lid's faces by dividing their curved edges down to the
/// contact tolerance ran away (over 24 GB and many minutes). It takes about 9 s of CPU here and
/// no memory beyond the design's. The budgets are work, not wall time, which a loaded runner
/// stretches (61-87 s for the same work on CI). The test runs in its own process, so the
/// budgets are its own work's, not other tests'.
#[test]
fn press_pull_on_the_enclosure_lid_is_prompt() {
    let Some(own) = in_own_process("unit::boolean_regression_tests::press_pull_on_the_enclosure_lid_is_prompt") else { return };
    let mut s = crate::session();
    let script: Value =
        serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/package-inputs/examples/acceptance/sensor_enclosure.json"))).unwrap();
    s.run_script(&script).unwrap();
    let total = |s: &Session| -> f64 { s.model.state().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).sum() };
    let before = total(&s);
    let start = cpu_and_peak_memory();
    own.measuring();
    s.execute("solid.press_pull", &json!({"face": [-12.0, 27.4, 23.0], "distance": 5.0})).unwrap();
    if let (Some((cpu0, hwm0, rss0)), Some((cpu1, hwm1, rss1))) = (start, cpu_and_peak_memory()) {
        let memory_error = own_work_memory_error(hwm0, rss0, hwm1, rss1);
        assert!(memory_error.is_none(), "{}", memory_error.as_deref().unwrap_or(""));
        assert!(cpu1 - cpu0 < std::time::Duration::from_secs(300), "the press/pull took {:?} of CPU", cpu1 - cpu0);
    }
    assert!(total(&s) > before, "{before} -> {}", total(&s));
}

/// A lip swept round a block's rim, flush with its sides and round its corners, joins it as one
/// solid of both volumes: the block (50 × 40 with R4.5 corners, 10 high) and the lip (1 × 1 along
/// 41 + 31 + 41 mm of straight rim and two quarter turns between radii 3.5 and 4.5).
#[test]
fn lip_swept_flush_round_a_corner_joins() {
    let s = replay(include_str!("../../../../examples/regressions/lip_swept_flush_round_corner.json"));
    let bodies = &s.model.state().bodies;
    assert_eq!(bodies.len(), 1);
    let b = &bodies[0];
    assert!(b.body.validity().is_empty(), "{:?}", b.body.validity());
    assert_eq!(b.body.shell_count(), 1);
    let block = (50.0 * 40.0 - (4.0 - std::f64::consts::PI) * 4.5 * 4.5) * 10.0;
    let lip = 41.0 + 31.0 + 41.0 + 2.0 * std::f64::consts::PI * (4.5 * 4.5 - 3.5 * 3.5) / 4.0;
    let volume = b.body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-5)).unwrap().measure().volume;
    assert!((volume - block - lip).abs() < 0.02, "{volume} expected {}", block + lip);
}

/// #1275: an Extrude Cut of a whole face of a rounded-rectangle block with a bottom chamfer. The
/// tool's corner cylinders lay on the block's; they are grown off them now, as straight edges
/// were, and the cut takes 5 mm off the top.
#[test]
fn cut_of_a_whole_face_beside_round_corners_after_a_chamfer() {
    let s = replay(include_str!("../../../../examples/regressions/cut_whole_face_after_bottom_chamfer.json"));
    let bodies = &s.model.state().bodies;
    assert_eq!(bodies.len(), 1);
    let b = &bodies[0];
    assert!(b.body.validity().is_empty(), "{:?}", b.body.validity());
    let pi = std::f64::consts::PI;
    let block = (40.0 * 40.0 - (4.0 - pi) * 8.0 * 8.0) * 15.0;
    // The chamfer's 2 × 2 triangle swept along the loop (Pappus: its centroid is 2/3 mm in).
    let chamfer = 2.0 * (4.0 * 24.0 + 2.0 * pi * (8.0 - 2.0 / 3.0));
    let mesh = b.body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-4)).unwrap();
    let volume = mesh.measure().volume;
    assert!((volume - (block - chamfer)).abs() < 0.05, "{volume} expected {}", block - chamfer);
    let top = mesh.bounds().max.z;
    assert!((top - 15.0).abs() < 1e-6, "top at {top}");
}

#[cfg(feature = "solidcore")]
/// The display tessellation of loft bodies joined into a bike frame plans at every display
/// quality and every refinement step. The edge nodes on an intersection of two lofts once
/// stepped back along the curve (the edge's fit rang where truck's parameter changes speed, and
/// took a leader point off the curve past a vertex), so a face's boundary crossed itself and
/// the body fell back to the reference mesher, which drew a sheet across the down tube.
#[test]
fn joined_loft_frames_plan_their_display_at_every_quality() {
    use solidcraft_doc::display_quality::{DisplayQuality, MAX_REFINE};
    for (script, name) in [
        (include_str!("../../../../examples/regressions/loft_join_bracket_hull_triangle.json"), "DT2"),
        (include_str!("../../../../examples/regressions/front_triangle_hull_triangle.json"), "FrontTriangle"),
    ] {
        let s = replay(script);
        let state = s.model.state();
        let body = &state.body(name).unwrap().body;
        for q in DisplayQuality::ALL {
            for k in 0..=MAX_REFINE {
                let plan =
                    body.mesh_plan(&solidcraft_kernel::MeshTolerance { chord: q.refined_chord(body.size(), k), angle: Some(q.refined_angle(k)) });
                assert!(plan.is_ok(), "{name} at {} + {k}: {:?}", q.id(), plan.err());
            }
        }
    }
}

/// A chamfered 240° ring cut by two prisms whose outlines have a corner exactly on its bore and
/// one in its end face, then notched into its top outer chamfer: each cut is exact (no retry
/// moved the tool), the two mirrored cuts take the same material, the notch takes what its
/// integral says, and the result meshes to its volume at a coarse tolerance too. The prism cuts
/// went to the last-resort nudge (seconds each, a face of no width left at each corner) and the
/// notch was refused for its volume: its hole in the chamfer meshed several mm² too large.
#[test]
fn oblique_cuts_through_a_chamfered_ring_are_exact() {
    let script: Value = serde_json::from_str(include_str!("../../../../examples/regressions/oblique_cuts_through_chamfered_ring.json")).unwrap();
    let steps = script.get("commands").and_then(Value::as_array).unwrap();
    let mut s = crate::session();
    // The ring after the move and after each cut, and what each cut took away (the ring before it
    // less the ring after it: a small body that measures to its own accuracy, where the difference
    // of the whole ring's volumes is lost in the integration's 1e-6 of 1149 mm³).
    let mut rings: Vec<solidcraft_kernel::Body> = Vec::new();
    for step in steps {
        let reply = s.execute(step["command"].as_str().unwrap(), &step["params"]).unwrap();
        if step["command"] == "solid.extrude" {
            assert!(reply["warning"].is_null(), "{reply}");
        }
        if matches!(step["command"].as_str(), Some("solid.move" | "solid.extrude")) {
            rings.push(s.model.state().body("R").unwrap().body.clone());
        }
    }
    let taken = |k: usize| -> f64 {
        let piece = solidcraft_kernel::boolean(&rings[k], &rings[k + 1], solidcraft_kernel::BoolOp::Cut).unwrap().unwrap();
        solidcraft_kernel::measure(&piece).unwrap().volume
    };
    let volumes: Vec<f64> = rings.iter().map(|b| b.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-5)).unwrap().measure().volume).collect();
    // Pappus: the profile's moment about the axis turned through 240°.
    let profile = [(16.6, 0.0), (17.5, 0.0), (18.5, 1.0), (18.5, 7.0), (17.5, 8.0), (16.6, 8.0), (16.4, 7.8), (16.4, 0.2)];
    let moment: f64 = (0..profile.len())
        .map(|i| {
            let ((x0, y0), (x1, y1)) = (profile[i], profile[(i + 1) % profile.len()]);
            (x0 * y1 - x1 * y0) * (x0 + x1) / 6.0
        })
        .sum();
    let ring = moment.abs() * 4.0 * std::f64::consts::PI / 3.0;
    let [whole, _, _, _] = volumes[..] else { panic!("{volumes:?}") };
    // Volumes from meshes at 1e-5 mm: within a few millionths of the ring's.
    assert!((whole - ring).abs() < 1e-5 * ring, "{whole} vs {ring}");
    // The ring and the two prisms are mirror images across XZ.
    let (cut1, cut2) = (taken(0), taken(1));
    assert!(cut1 > 5.0 && (cut1 - cut2).abs() < 1e-6 * cut1, "{cut1} vs {cut2}");
    let (notched, notch) = (taken(2), ring_notch());
    assert!((notched - notch).abs() < 1e-5 * notch, "{notched} vs {notch}");
    let state = s.model.state();
    let body = &state.body("R").unwrap().body;
    assert!(body.validity().is_empty(), "{:?}", body.validity());
    // Faces meshed coarsely keep to their surfaces: chords cut a little area off round faces,
    // and nothing adds any (triangles fanning across a chamfer from the notch's hole or from the
    // cuts' trims, folded over each other, added a few mm² each).
    let (coarse, fine) = (
        body.mesh(&solidcraft_kernel::MeshTolerance::chord(0.05)).unwrap().measure().area,
        body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-5)).unwrap().measure().area,
    );
    assert!(coarse < fine && coarse > fine - 2.0, "area meshed at 0.05: {coarse} vs {fine}");
    println!(
        "ring {whole:.6} / {ring:.6} mm³; cuts {cut1:.6}, {cut2:.6}; notch {notched:.6} / {notch:.6}; area meshed at 0.05 {coarse:.4} / {fine:.4}"
    );
}

/// The ring's notch alone: its hole in the top outer chamfer meshed several mm² too large, and
/// the cut was refused for an implausible volume after more than a minute; it takes what its
/// integral says.
#[test]
fn notch_into_a_ring_chamfer_is_cut_exactly() {
    let script: Value = serde_json::from_str(include_str!("../../../../examples/regressions/oblique_cuts_through_chamfered_ring.json")).unwrap();
    let steps = script.get("commands").and_then(Value::as_array).unwrap();
    let mut s = crate::session();
    s.run_script(&Value::Array(steps[..5].to_vec())).unwrap();
    let before = s.model.state().body("R").unwrap().body.clone();
    // The notch's sketch and its cut.
    for step in &steps[steps.len() - 4..] {
        let reply = s.execute(step["command"].as_str().unwrap(), &step["params"]).unwrap();
        assert!(reply["warning"].is_null(), "{reply}");
    }
    // What the cut took: the ring before it less the ring after it, measured as a body of its own
    // (the difference of the two rings' volumes is lost in the integration's 1e-6 of 1149 mm³).
    let piece = solidcraft_kernel::boolean(&before, &s.model.state().body("R").unwrap().body, solidcraft_kernel::BoolOp::Cut).unwrap().unwrap();
    let (got, want) = (solidcraft_kernel::measure(&piece).unwrap().volume, ring_notch());
    assert!((got - want).abs() < 1e-5 * want, "{got} vs {want}");
}

/// What the ring's notch takes: a band 0.9 wide about a radius, from 17.6 out along it, and from
/// z 7.1 up to the top outer chamfer (r = 25.5 - z). Across the band (s), along it from 17.6 to
/// where r = 18.4, the height 18.4 - r: along it in closed form, across by Simpson's rule.
fn ring_notch() -> f64 {
    let along = |s: f64| {
        let x1 = (18.4f64 * 18.4 - s * s).sqrt();
        let g = |x: f64| {
            let r = (x * x + s * s).sqrt();
            18.4 * x - 0.5 * (x * r + s * s * (x + r).det_ln())
        };
        g(x1) - g(17.6)
    };
    let n = 2000;
    let h = 0.9 / n as f64;
    let weight = |i: usize| {
        if i == 0 || i == n {
            1.0
        } else if i % 2 == 1 {
            4.0
        } else {
            2.0
        }
    };
    (0..=n).map(|i| weight(i) * along(-0.45 + i as f64 * h)).sum::<f64>() * h / 3.0
}

/// The wedge of #1617: a side profile in (y, z) extruded 138 mm along x, its back face leaning
/// by `lean` (the tangent of its angle), with the issue's rounds, each on the edges it picked. The last one runs along the
/// outline of both ends. The issue asked for R1 with `fit: reduce`, which reduces it to 0.854 mm;
/// that radius is asked for here directly, which builds the same body without the fit's search
/// (about a minute).
fn raked_wedge(lean: f64) -> Session {
    let mut s = crate::session();
    let top = 60.0 - 60.0 * lean;
    let profile = [[-60.0, 0.0], [60.0, 0.0], [top, 60.0], [38.0, 60.0], [-22.0, 22.0], [-60.0, 22.0]];
    let back = (60.0 + top) / 2.0;
    let ends: Vec<[f64; 3]> = [-69.0, 69.0].iter().flat_map(|&x| [[x, -41.0, 22.0], [x, 8.0, 41.0], [x, (38.0 + top) / 2.0, 60.0]]).collect();
    let steps = [
        ("sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "Profile"})),
        ("sketch.line", json!({"points": profile, "closed": true})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"distance": 138, "direction": "symmetric", "operation": "new", "body_name": "Wedge"})),
        ("solid.fillet", json!({"body": "Wedge", "radius": 1.2, "edges": [[0, -60, 22]]})),
        ("solid.fillet", json!({"body": "Wedge", "radius": 1.5, "edges": [[0, -22, 22]]})),
        ("solid.fillet", json!({"body": "Wedge", "radius": 1.5, "edges": [[0, 38, 60]]})),
        // The issue's R4 rounds these four end edges alone: carried on round the end outline
        // (tangent propagation, the feature's default since 84bd2daad, after this test), it would
        // run onto the R1.2 round's end arc, where its rail on the end face would be an arc of
        // radius 1.2 - 4 < 0.
        (
            "solid.fillet",
            json!({"body": "Wedge", "radius": 4, "tangent_chain": false, "edges": [[-69, -60, 12], [69, -60, 12], [-69, back, 30], [69, back, 30]]}),
        ),
        ("solid.fillet", json!({"body": "Wedge", "radius": 0.854, "edges": ends})),
    ];
    for (command, params) in steps {
        s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"));
    }
    s
}

/// A box intersect taking the end slice x >= 55 off the wedge of #1617 failed with "no result"
/// once its ends were rounded, when its back face leaned 10 degrees (a vertical one worked).
/// The leaning back shortens the top edge the end round runs along to 11.4 mm. Its strip there
/// borrowed sections from that short neighbour and folded back on itself past the joint, and
/// the boolean could not intersect the folded faces (fixed with #1667). The slice and the
/// rest, cut off by the same box, are sound and add up to the wedge, with the cut plane where
/// the issue had it and moved by 0.02 mm, as it also tried.
#[test]
fn box_intersect_splits_the_end_off_a_raked_wedge_after_its_end_rounds() {
    for lean in [10f64.to_radians().det_tan(), 0.0] {
        let mut s = raked_wedge(lean);
        let whole = volume(&s, "Wedge");
        for (i, x0) in [55.0, 55.02].into_iter().enumerate() {
            let mut piece = |op: &str| -> (f64, solidcraft_geom::Aabb3) {
                let copy = s.execute("solid.move", &json!({"bodies": ["Wedge"], "translate": [0, 0, 0], "copy": true})).unwrap();
                let copy = copy["created_bodies"][0].as_str().unwrap().to_string();
                let cap = format!("Cap{i}{op}");
                let length = 80.0 - x0;
                let cap_box = json!({"center": [x0 + length / 2.0, 0, 40], "length": length, "width": 160, "height": 120, "operation": "new", "body_name": cap});
                s.execute("solid.box", &cap_box).unwrap();
                let (target, tool) = if op == "intersect" { (cap, copy) } else { (copy, cap) };
                s.execute("solid.combine", &json!({"target": target, "tools": [tool], "operation": op}))
                    .unwrap_or_else(|e| panic!("lean {lean}, x >= {x0}, {op}: {e}"));
                let state = s.model.state();
                let body = &state.body(&target).unwrap().body;
                assert!(body.validity().is_empty(), "lean {lean}, x >= {x0}, {op}: {:?}", body.validity());
                (solidcraft_kernel::measure(body).unwrap().volume, body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-3)).unwrap().bounds())
            };
            let (slice, at) = piece("intersect");
            let (rest, _) = piece("cut");
            println!("#1617 lean {lean:.4}, x >= {x0}: slice {slice:.6} + rest {rest:.6} = {:.6}, wedge {whole:.6} mm³", slice + rest);
            assert!((slice + rest - whole).abs() < 1e-6 * whole, "{slice} + {rest} vs {whole}");
            assert!((at.min.x - x0).abs() < 1e-6 && (at.max.x - 69.0).abs() < 1e-3, "slice spans x {} to {}", at.min.x, at.max.x);
        }
    }
}

/// #1853: half a slot drawn on a plate's top face, cut along its centreline, revolved about a
/// construction line on that centreline as a cut. Half a turn into the plate and a full turn
/// both failed with "no result": the revolve came out wrong where its arcs end on the axis (a
/// fifth too much or too little), and the cut could not intersect it there. Both now take the
/// half of the capsule below the face.
#[test]
fn revolve_cut_of_a_half_slot_about_its_centreline_in_the_face() {
    let pi = std::f64::consts::PI;
    let inside = (pi * 9.0 * 14.0 + 4.0 / 3.0 * pi * 27.0) / 2.0;
    for angle in ["-180 deg", "360 deg"] {
        let mut s = crate::session();
        let steps = [
            ("solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 20, "height": 10, "body_name": "Plate"})),
            ("sketch.create", json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Half"})),
            ("sketch.line", json!({"points": [[10, 10], [30, 10]]})),
            ("sketch.line", json!({"points": [[27, 13], [13, 13]]})),
            ("sketch.arc.center_point", json!({"center": [13, 10], "start": [13, 13], "end": [10, 10]})),
            ("sketch.arc.center_point", json!({"center": [27, 10], "start": [30, 10], "end": [27, 13]})),
            ("sketch.line", json!({"points": [[5, 10], [35, 10]], "construction": true, "ids": ["axis"]})),
            ("sketch.finish", json!({})),
        ];
        for (command, params) in steps {
            s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"));
        }
        let whole = volume(&s, "Plate");
        s.execute("solid.revolve", &json!({"sketch": "Half", "axis": "axis", "angle": angle, "operation": "cut"}))
            .unwrap_or_else(|e| panic!("revolve {angle}: {e}"));
        let bad = s.model.state().body("Plate").map(|b| b.body.validity()).unwrap_or_default();
        assert!(bad.is_empty(), "{angle}: {bad:?}");
        let removed = whole - volume(&s, "Plate");
        println!("#1853 revolve {angle}: removed {removed:.6} mm³ of the {inside:.6} below the face");
        assert!((removed - inside).abs() < 1e-3 * inside, "{angle}: removed {removed} instead of {inside}");
    }
}

/// #2005: changing a circular sweep from a separate body to a half-turn cut must create the
/// internal channel, rather than failing the Boolean on coincident end caps.
#[test]
fn closed_sweep_redefines_to_a_half_turn_torus_cut() {
    let s = replay(include_str!("../../../../examples/regressions/closed_sweep_torus_cut.json"));
    assert_eq!(s.model.state().bodies.len(), 1);
    let body = &s.model.state().bodies[0].body;
    assert!(body.validity().is_empty(), "{:?}", body.validity());
    let mesh = body.mesh(&solidcraft_kernel::MeshTolerance::chord(0.02)).unwrap();
    let expected = (std::f64::consts::PI * 64.0 - 64.0) * std::f64::consts::TAU * 30.0;
    assert!((mesh.measure().volume - expected).abs() < expected * 0.015);
    for (point, material) in [(cad_values::Vec3::new(30.0, 0.0, 0.0), false), (cad_values::Vec3::new(30.0, 0.0, 7.0), true)] {
        assert_eq!(mesh.contains(point), material, "material at {point:?}");
    }
}

#[test]
fn many_extrusion_profiles_preserve_material_and_body_identity() {
    for operation in ["join", "cut", "new"] {
        let mut s = crate::session();
        s.execute("solid.box", &json!({"length": 40, "width": 30, "height": 20, "body_name": "Stock"})).unwrap();
        s.execute("sketch.create", &json!({"plane": {"origin": [0, 0, 20], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}})).unwrap();
        for i in 0..6 {
            for j in 0..4 {
                let (x, y) = (2 + i * 6, 2 + j * 7);
                s.execute("sketch.rectangle.two_point", &json!({"p0": [x, y], "p1": [x + 4, y + 4]})).unwrap();
            }
        }
        s.execute("sketch.finish", &json!({})).unwrap();
        let distance = if operation == "cut" { -5 } else { 5 };
        let before = s.revision;
        s.execute("solid.extrude", &json!({"distance": distance, "operation": operation})).unwrap();
        let state = s.model.state();
        assert_eq!(state.bodies.len(), if operation == "new" { 25 } else { 1 });
        let expected = 24_000.0
            + match operation {
                "join" => 1920.0,
                "cut" => -1920.0,
                _ => 0.0,
            };
        assert!((volume(&s, "Stock") - expected).abs() < 1e-6);
        let stock = state.body("Stock").unwrap();
        for (point, present) in [([3.0, 3.0, 22.0], operation == "join"), ([3.0, 3.0, 18.0], operation != "cut"), ([7.0, 3.0, 18.0], true)] {
            assert_eq!(stock.mesh().contains(cad_values::Vec3::from(point)), present, "{operation}: {point:?}");
        }
        assert!(stock.body.validity().is_empty());
        assert!(s.revision > before);
        s.execute("edit.undo", &json!({})).unwrap();
        assert!((volume(&s, "Stock") - 24_000.0).abs() < 1e-6);
        s.execute("edit.redo", &json!({})).unwrap();
        assert!((volume(&s, "Stock") - expected).abs() < 1e-6);
    }
}

#[test]
fn many_circular_extrusion_profiles_cut_a_curved_target() {
    let mut s = crate::session();
    s.execute("solid.cylinder", &json!({"radius": 20, "height": 20, "body_name": "Stock"})).unwrap();
    s.execute("sketch.create", &json!({"plane": {"origin": [0, 0, -1], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}})).unwrap();
    for x in [-9, -3, 3, 9] {
        for y in [-9, -3, 3, 9] {
            s.execute("sketch.circle.center", &json!({"center": [x, y], "radius": 1})).unwrap();
        }
    }
    s.execute("sketch.finish", &json!({})).unwrap();
    s.execute("solid.extrude", &json!({"distance": 22, "operation": "cut", "targets": ["Stock"]})).unwrap();
    // The rebuilt caps mesh more finely than the original cylinder. Compare with the
    // analytic material volume, rather than subtracting two differently faceted meshes.
    let expected = (400.0 - 16.0) * std::f64::consts::PI * 20.0;
    let actual = volume(&s, "Stock");
    assert!((actual - expected).abs() < expected * 1e-5, "{actual} vs {expected}");
    let state = s.model.state();
    assert_eq!(state.bodies.len(), 1);
    let stock = state.body("Stock").unwrap();
    assert!(stock.body.validity().is_empty());
    let mesh = stock.mesh();
    assert!(mesh.contains(cad_values::Vec3::new(0.0, 0.0, 10.0)));
    for x in [-9.0, -3.0, 3.0, 9.0] {
        for y in [-9.0, -3.0, 3.0, 9.0] {
            assert!(!mesh.contains(cad_values::Vec3::new(x, y, 10.0)), "hole at {x}, {y}");
        }
    }
}

#[test]
fn coplanar_body_faces_extrude_together_and_replay_their_links() {
    let mut s = crate::session();
    s.execute("solid.box", &json!({"length":64,"width":64,"height":20,"body_name":"Plate"})).unwrap();
    s.execute("sketch.create", &json!({"plane":{"origin":[0,0,20],"x_dir":[1,0,0],"y_dir":[0,1,0]}})).unwrap();
    let mut faces = Vec::new();
    for i in 0..8 {
        for j in 0..8 {
            let (x, y) = (2 + i * 7, 2 + j * 7);
            s.execute("sketch.rectangle.two_point", &json!({"p0":[x,y],"p1":[x+4,y+4]})).unwrap();
            faces.push(json!([x + 2, y + 2, 26]));
        }
    }
    s.execute("sketch.finish", &json!({})).unwrap();
    s.execute("solid.extrude", &json!({"distance":6,"operation":"join"})).unwrap();
    let (features, undo) = (s.doc.features.len(), s.undo.len());
    s.execute("solid.extrude", &json!({"faces":faces,"distance":-7,"operation":"cut"})).unwrap();
    assert_eq!(s.doc.features.len(), features + 2, "one linked sketch and one extrusion");
    assert_eq!(s.undo.len(), undo + 1);
    let actual = volume(&s, "Plate");
    let state = s.model.state();
    let sketch = state.sketch(4).unwrap();
    assert!((actual - 80_896.0).abs() < 1e-5, "volume {actual}; plane {:?}; profiles {}", sketch.plane, sketch.profiles.len());
    assert_eq!(s.model.state().bodies.len(), 1);
    let document = serde_json::from_value(serde_json::to_value(s.doc.as_ref()).unwrap()).unwrap();
    let mut reopened = crate::unit::session_with_doc(std::sync::Arc::new(document));
    reopened.refresh();
    assert!((volume(&reopened, "Plate") - 80_896.0).abs() < 1e-5);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc.features.len(), features);
    s.execute("edit.redo", &json!({})).unwrap();
    assert!((volume(&s, "Plate") - 80_896.0).abs() < 1e-5);
}

#[test]
fn unsupported_face_groups_are_atomic() {
    let mut s = crate::session();
    s.execute("solid.box", &json!({"length":10,"width":10,"height":10})).unwrap();
    let before = serde_json::to_value(s.doc.as_ref()).unwrap();
    let (revision, undo) = (s.revision, s.undo.len());
    for faces in
        [json!([]), json!([[5, 5, 10], [1000, 1000, 1000]]), json!([[5, 5, 10], [5, 0, 5], [1000, 1000, 1000]]), json!(vec![[5, 5, 10]; 1025])]
    {
        assert!(s.execute("solid.extrude", &json!({"faces":faces,"distance":5,"operation":"join"})).is_err());
        assert_eq!(serde_json::to_value(s.doc.as_ref()).unwrap(), before);
        assert_eq!((s.revision, s.undo.len()), (revision, undo));
    }
}

/// Faces in different planes extrude each from the body as picked (#11492): the top and a side of
/// a block, a later face is not the one the earlier extrusion grew.
#[test]
fn faces_in_different_planes_extrude_each_from_the_picked_body() {
    let mut s = crate::session();
    s.execute("solid.box", &json!({"length":40,"width":25,"height":3,"body_name":"Block"})).unwrap();
    let before = s.undo.len();
    s.execute("solid.extrude", &json!({"faces":[[20,12,3],[20,0,1.5]],"face_body":"Block","distance":10,"operation":"join"})).unwrap();
    let volume = solidcraft_kernel::measure(&s.model.state().body("Block").unwrap().body).unwrap().volume;
    // 3000 + 10000 (above the top) + 1200 (out of the y = 0 side, 3 mm high).
    assert!((volume - 14_200.0).abs() < 1e-5, "{volume}");
    assert_eq!(s.undo.len(), before + 1);
}

/// The two prisms share an edge, not the 10 x 20 x 10 corner (#3703).
#[test]
fn noncoplanar_face_extrude_keeps_the_preview_notch_on_reopen() {
    for reverse in [false, true] {
        let mut s = crate::session();
        s.execute("solid.box", &json!({"length":25,"width":20,"height":35,"body_name":"Body1"})).unwrap();
        let mut faces = vec![json!([8.547041440060411, 9.98612130452915, 35.0]), json!([25.0, 12.066325489179121, 19.212576173961054])];
        if reverse {
            faces.reverse();
        }
        let undo = s.undo.len();
        s.execute("solid.extrude", &json!({"faces":faces,"face_body":"Body1","distance":"10 mm","direction":"positive","operation":"join"})).unwrap();
        assert_eq!(s.undo.len(), undo + 1);
        let check = |session: &Session| {
            let state = session.model.state();
            assert_eq!(state.bodies.len(), 1);
            let body = state.body("Body1").unwrap();
            let actual = solidcraft_kernel::measure(&body.body).unwrap().volume;
            // 25*20*35 + 25*20*10 + 10*20*35 = 29,500 mm³ exactly.
            assert!((actual - 29_500.0).abs() < 1e-6, "{actual}");
            assert!(body.body.validity().is_empty());
            let mesh = body.mesh();
            assert!(!mesh.contains(cad_values::Vec3::new(30.0, 10.0, 40.0)));
            assert!(mesh.contains(cad_values::Vec3::new(20.0, 10.0, 40.0)));
            assert!(mesh.contains(cad_values::Vec3::new(30.0, 10.0, 30.0)));
        };
        check(&s);
        let document = serde_json::from_value(serde_json::to_value(s.doc.as_ref()).unwrap()).unwrap();
        let mut reopened = crate::unit::session_with_doc(std::sync::Arc::new(document));
        reopened.refresh();
        check(&reopened);
        s.execute("edit.undo", &json!({})).unwrap();
        s.execute("edit.redo", &json!({})).unwrap();
        check(&s);
    }
}

#[test]
fn noncoplanar_face_extrude_review_edit_and_scope() {
    use solidcraft_doc::{FeatureKind, Operation};
    let base = || {
        let mut s = crate::session();
        s.execute("solid.box", &json!({"length":25,"width":20,"height":35,"body_name":"A"})).unwrap();
        s
    };
    let params = json!({"faces":[[10,10,35],[25,10,15]],"face_body":"A","distance":10,"operation":"join"});
    let volume = |s: &Session, name: &str| solidcraft_kernel::measure(&s.model.state().body(name).unwrap().body).unwrap().volume;
    let mut s = base();
    s.execute("solid.extrude", &params).unwrap();
    let members: Vec<_> = s.doc.features.iter().filter_map(|f| matches!(f.kind, FeatureKind::Extrude { .. }).then_some(f.id)).collect();
    assert_eq!(members.len(), 2);
    s.execute("timeline.edit", &json!({"feature":members[0],"set":{"extent.distance":"15 mm"}})).unwrap();
    // The top adds 25*20*5 to the original 29,500 mm³.
    assert!((volume(&s, "A") - 32_000.).abs() < 1e-6);
    for id in members {
        assert!(matches!(s.doc.feature(id).unwrap().kind, FeatureKind::Extrude { operation: Operation::Join, .. }));
    }
    assert!(!s.doc.features.iter().any(|f| matches!(f.kind, FeatureKind::Combine { .. })));
    for scope in ["participants", "all_bodies_touched", "targets"] {
        let mut s = base();
        let distant = scope == "targets";
        s.execute("solid.box", &json!({"corner":if distant {[100,0,40]} else {[0,0,40]},"length":40,"width":20,"height":5,"body_name":"B"})).unwrap();
        let mut p = params.clone();
        p[scope] = match scope {
            "participants" => json!(["B"]),
            "targets" => json!(["A", "B"]),
            _ => json!(true),
        };
        s.execute("solid.extrude", &p).unwrap();
        if scope == "participants" {
            assert!((volume(&s, "A") - 17_500.).abs() < 1e-6, "source A must not participate");
            // B (z 40..45) meets only the top prism (z 35..45); the right prism (x 25..35, z 0..35)
            // touches the top one along an edge alone, so it stays a body of its own.
            // B + top - B/top overlap: 40*20*5 + 25*20*10 - 25*20*5 = 6,500 mm³, and the right
            // prism 10*20*35 = 7,000 mm³: 13,500 mm³ between them.
            let bodies: Vec<_> =
                s.model.state().bodies.iter().map(|b| (b.name.clone(), solidcraft_kernel::measure(&b.body).map(|m| m.volume).ok())).collect();
            assert!((volume(&s, "B") - 6_500.).abs() < 1e-6, "B {} bodies {bodies:?}", volume(&s, "B"));
            let others: Vec<f64> = bodies.iter().filter(|(n, _)| n != "A" && n != "B").filter_map(|(_, v)| *v).collect();
            assert_eq!(others.len(), 1, "{bodies:?}");
            assert!((others.iter().sum::<f64>() - 7_000.).abs() < 1e-6, "{bodies:?}");
        } else if distant {
            // B is 40*20*5, and neither extrusion can reach x=100.
            assert!((volume(&s, "B") - 4_000.).abs() < 1e-6);
            assert!((volume(&s, "A") - 29_500.).abs() < 1e-6);
        } else {
            assert!(s.model.state().body("B").is_none(), "All must absorb the reached B");
        }
    }
    let mut s = base();
    let mut p = params;
    p["to"] = json!([40, 10, 50]);
    p["to_body_apart"] = json!(true);
    s.execute("solid.extrude", &p).unwrap();
    // `to_body_apart` controls the destination body, not the source Join target A.
    // The free point gives 15 mm above z=35 and 15 mm beyond x=25.
    // Original + top + right = 25*20*35 + 25*20*15 + 15*20*35 = 35,500 mm³.
    assert!((volume(&s, "A") - 35_500.).abs() < 1e-6);
    assert_eq!(s.model.state().bodies.len(), 1);
    assert!(s.model.state().body("A").unwrap().body.validity().is_empty());
}

#[test]
fn imported_rotated_face_extrusions_preserve_other_operations_and_bodies() {
    use cad_values::Vec3;
    let mut source = crate::session();
    source.execute("solid.box", &json!({"corner":[-16,-16,-3],"length":32,"width":32,"height":1,"body_name":"Other"})).unwrap();
    source.execute("solid.cylinder", &json!({"radius":14,"height":8,"body_name":"Stock"})).unwrap();
    let mut outlines = Vec::new();
    let mut centers = Vec::new();
    for i in 0..12 {
        let angle = i as f64 * std::f64::consts::TAU / 12.;
        let (c, s) = (angle.det_cos(), angle.det_sin());
        let outline: Vec<_> =
            [(-2., -2.), (2., -2.), (2., 2.), (-2., 2.)].into_iter().map(|(x, y)| [10.7 * c + x * c - y * s, 10.7 * s + x * s + y * c]).collect();
        outlines.push(outline);
        centers.push([10.7 * c, 10.7 * s, 12.]);
    }
    let draw = |session: &mut Session, height: f64| {
        session.execute("sketch.create", &json!({"plane":{"origin":[0,0,height],"x_dir":[1,0,0],"y_dir":[0,1,0]}})).unwrap();
        for outline in &outlines {
            session.execute("sketch.line", &json!({"points":outline,"closed":true,"infer":false})).unwrap();
        }
        session.execute("sketch.finish", &json!({})).unwrap();
    };
    draw(&mut source, 8.);
    source.execute("solid.extrude", &json!({"distance":4,"operation":"join"})).unwrap();
    // An original public-safe STEP example, with rotated full-face seams and a
    // curved target. No vendor/user design is part of this regression.
    let path = std::env::temp_dir().join(format!("solidcraft-face-extrusion-{}.step", std::process::id()));
    source.execute("file.export", &json!({"path":path.to_string_lossy()})).unwrap();
    let mut imported = crate::session();
    imported.execute("doc.open", &json!({"path":path.to_string_lossy()})).unwrap();
    std::fs::remove_file(path).unwrap();
    let original = imported.model.state();
    let other = original.body("Other").unwrap().body.clone();
    for (operation, distance) in [("join", 2.), ("cut", -1.), ("new", 2.), ("intersect", -1.)] {
        let mut grouped = imported.scratch();
        grouped.execute("solid.extrude", &json!({"faces":centers,"distance":distance,"operation":operation})).unwrap();
        let mut reference = imported.scratch();
        draw(&mut reference, 12.);
        if matches!(operation, "join" | "cut") {
            // Individual tools retain the original Boolean and participant path.
            for index in 0..12 {
                reference
                    .execute("solid.extrude", &json!({"sketch":"Sketch1","profiles":[index],"distance":distance,"operation":operation}))
                    .unwrap();
            }
        } else {
            reference.execute("solid.extrude", &json!({"distance":distance,"operation":operation})).unwrap();
        }
        let actual = grouped.model.state();
        let expected = reference.model.state();
        assert_eq!(actual.bodies.len(), expected.bodies.len(), "{operation}");
        for body in &actual.bodies {
            let reference = expected.body(&body.name).unwrap();
            // Fixed fine chord tolerance: cap subdivision can change the default
            // adaptive mesh's cylinder faceting without changing its analytic surface.
            let (a, b) = (
                body.body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-5)).unwrap().measure().volume,
                reference.body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-5)).unwrap().measure().volume,
            );
            assert!((a - b).abs() < b.max(1.) * 1e-6, "{operation}: {} {a} vs {b}", body.name);
            assert!(body.body.validity().is_empty(), "{operation}: {}", body.name);
            let (a, b) = (body.mesh(), reference.mesh());
            for center in &centers {
                for z in [7., 11.5, 13.] {
                    let point = Vec3::new(center[0], center[1], z);
                    assert_eq!(a.contains(point), b.contains(point), "{operation}: {} {point:?}", body.name);
                }
            }
        }
        if operation != "intersect" {
            let unchanged = &actual.body("Other").unwrap().body;
            assert_eq!(unchanged.face_count(), other.face_count());
            assert_eq!(unchanged.color(), other.color());
            assert_eq!(
                unchanged.mesh(&solidcraft_kernel::MeshTolerance::chord(0.01)).unwrap().positions,
                other.mesh(&solidcraft_kernel::MeshTolerance::chord(0.01)).unwrap().positions,
                "unaffected imported body"
            );
        }
    }
}

#[test]
fn multi_target_join_keeps_nearby_bodies_and_original_absorption_order() {
    for (second_x, expected_count) in [(10.0015, 2), (9., 1)] {
        let mut session = crate::session();
        session.execute("solid.box", &json!({"length":10,"width":10,"height":10,"body_name":"Stock"})).unwrap();
        session.execute("solid.box", &json!({"corner":[second_x,8,10],"length":1,"width":1,"height":2,"body_name":"Other"})).unwrap();
        session.execute("sketch.create", &json!({"plane":{"origin":[0,0,10],"x_dir":[1,0,0],"y_dir":[0,1,0]}})).unwrap();
        for origin in [[0., 0.], [8., 8.]] {
            session.execute("sketch.rectangle.two_point", &json!({"p0":origin,"p1":[origin[0]+2.,origin[1]+2.]})).unwrap();
        }
        session.execute("sketch.finish", &json!({})).unwrap();
        let mut reference = session.scratch();
        for index in 0..2 {
            reference.execute("solid.extrude", &json!({"sketch":"Sketch1","profiles":[index],"distance":2,"operation":"join"})).unwrap();
        }
        session.execute("solid.extrude", &json!({"distance":2,"operation":"join"})).unwrap();
        assert_eq!(session.model.state().bodies.len(), expected_count);
        assert_eq!(
            session.model.state().bodies.iter().map(|body| body.name.clone()).collect::<Vec<_>>(),
            reference.model.state().bodies.iter().map(|body| body.name.clone()).collect::<Vec<_>>()
        );
        for body in &session.model.state().bodies {
            assert!((volume(&session, &body.name) - volume(&reference, &body.name)).abs() < 1e-6);
        }
    }
}

/// Two posts joined into one body while apart, trimmed by a cut that splits neither, then joined
/// to a case they stand on. The cut split the joined posts into "Posts" and "Posts (1)" without
/// saying so (`created_bodies` was empty), and the join then took only "Posts", leaving the other
/// post behind as a body of its own. A cut that does cut a body in two still makes two bodies,
/// and its reply names the new one.
#[test]
fn cut_keeps_posts_joined_while_apart_in_one_body() {
    let mut s = crate::session();
    let post = |name: &str, x: f64| json!({"length": 10, "width": 10, "height": 30, "center": [x, 0, 25], "operation": "new", "body_name": name});
    s.execute("solid.box", &json!({"length": 60, "width": 40, "height": 10, "center": [0, 0, 5], "operation": "new", "body_name": "Case"})).unwrap();
    s.execute("solid.box", &post("Posts", -20.0)).unwrap();
    s.execute("solid.box", &post("Post2", 20.0)).unwrap();
    s.execute("solid.combine", &json!({"target": "Posts", "tools": ["Post2"], "operation": "join"})).unwrap();
    s.execute("solid.box", &json!({"length": 80, "width": 20, "height": 10, "center": [0, 0, 40], "operation": "new", "body_name": "Trim"})).unwrap();
    let cut = s.execute("solid.combine", &json!({"target": "Posts", "tools": ["Trim"], "operation": "cut"})).unwrap();
    // Each post loses its top 5 mm: 10 x 10 x 25 left of each.
    let posts = 2.0 * 10.0 * 10.0 * 25.0;
    assert_eq!(cut["bodies"], json!(["Case", "Posts"]), "{cut}");
    assert_eq!(cut["created_bodies"], json!([]), "{cut}");
    assert_eq!(s.model.state().body("Posts").map(|b| b.body.shell_count()), Some(2));
    assert!((volume(&s, "Posts") - posts).abs() < 1e-6 * posts, "{}", volume(&s, "Posts"));
    let join = s.execute("solid.combine", &json!({"target": "Case", "tools": ["Posts"], "operation": "join"})).unwrap();
    assert_eq!(join["bodies"], json!(["Case"]), "{join}");
    assert_eq!(join["removed_bodies"], json!(["Posts"]), "{join}");
    let want = 60.0 * 40.0 * 10.0 + posts;
    let got = volume(&s, "Case");
    println!("posts joined while apart, cut, joined: Case {got:.6} mm³, expected {want:.6}");
    assert!((got - want).abs() < 1e-6 * want, "{got} vs {want}");

    // A cut through the middle of the case still leaves two bodies, and says it made the second.
    s.execute("solid.box", &json!({"length": 2, "width": 80, "height": 80, "center": [0, 0, 20], "operation": "new", "body_name": "Saw"})).unwrap();
    let saw = s.execute("solid.combine", &json!({"target": "Case", "tools": ["Saw"], "operation": "cut"})).unwrap();
    // `bodies` lists them in the kernel's order. The piece whose least face name sorts first keeps
    // the name (`lineage::order_lumps`): the +x half, whose `F1:+x` sorts before the -x half's
    // least, its piece of the case's `F1:+y`.
    let mut bodies: Vec<&str> = saw["bodies"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    bodies.sort_unstable();
    assert_eq!(bodies, ["Case", "Case (1)"], "{saw}");
    assert_eq!(saw["created_bodies"], json!(["Case (1)"]), "{saw}");
    let low_x = |name: &str| s.model.state().body(name).unwrap().mesh().bounds().min.x;
    assert!((low_x("Case") - 1.0).abs() < 1e-9 && (low_x("Case (1)") + 30.0).abs() < 1e-9);
    let half = (60.0 - 2.0) / 2.0 * 40.0 * 10.0 + posts / 2.0;
    for name in ["Case", "Case (1)"] {
        assert!((volume(&s, name) - half).abs() < 1e-6 * half, "{name}: {} vs {half}", volume(&s, name));
    }
}

/// A later feature whose targets name a body an earlier Combine has since joined into its target
/// (the Combine was edited to take it as a tool) works on that target and says so, as a Combine
/// tool does, instead of failing with ``unknown body `Boss` `` (#17807). A body a Combine cut
/// away is not part of anything, and still fails.
#[test]
fn a_target_an_earlier_combine_joined_in_is_the_body_it_is_part_of() {
    let boxes = |tools: Value, operation: &str| {
        let mut s = crate::session();
        let cube =
            |name: &str, corner: [f64; 3]| json!({"length": 10, "width": 10, "height": 10, "corner": corner, "operation": "new", "body_name": name});
        s.execute("solid.box", &cube("Base", [0.0, 0.0, 0.0])).unwrap();
        s.execute("solid.box", &cube("Boss", [10.0, 0.0, 0.0])).unwrap();
        s.execute("solid.box", &cube("Extra", [0.0, 10.0, 0.0])).unwrap();
        s.execute("solid.combine", &json!({"target": "Base", "tools": ["Extra"], "operation": operation, "name": "Combine1"})).unwrap();
        // 4 mm cube across the Base/Boss wall: 2 mm in each.
        s.execute("solid.box", &json!({"length": 4, "width": 4, "height": 4, "corner": [8, 3, 6], "operation": "cut", "targets": ["Base", "Boss"]}))
            .unwrap();
        let _ = s.execute("timeline.edit", &json!({"feature": "Combine1", "set": {"tools": tools}}));
        s
    };
    let s = boxes(json!(["Extra", "Boss"]), "join");
    let cut = s.model.results.last().unwrap();
    assert_eq!((cut.error.as_deref(), cut.warning.as_deref()), (None, Some("`Boss` is part of `Base` now")));
    assert_eq!(s.model.state().bodies.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["Base"]);
    let v = volume(&s, "Base");
    assert!((v - (3000.0 - 64.0)).abs() < 1e-6, "{v}");

    let s = boxes(json!(["Boss"]), "cut");
    let cut = s.model.results.last().unwrap();
    assert!(cut.error.as_deref().is_some_and(|e| e.contains("unknown body `Boss`")), "{:?}", cut.error);
}

/// Designs saved before that fix combined the pieces the cut split off: tools "Posts" and
/// "Posts (1)", or "Posts (1)" joined back into "Posts". The cut keeps them in "Posts" now, so
/// the combine takes "Posts" and says the piece is part of it, instead of failing on
/// "Posts (1)" and leaving both posts off the case. Any other missing body still fails.
#[test]
fn combine_of_a_piece_a_cut_used_to_split_off_takes_the_body_it_is_part_of() {
    let posts_cut = || {
        let mut s = crate::session();
        let post = |name: &str, x: f64| json!({"length": 10, "width": 10, "height": 30, "center": [x, 0, 25], "operation": "new", "body_name": name});
        s.execute("solid.box", &json!({"length": 60, "width": 40, "height": 10, "center": [0, 0, 5], "operation": "new", "body_name": "Case"}))
            .unwrap();
        s.execute("solid.box", &post("Posts", -20.0)).unwrap();
        s.execute("solid.box", &post("Post2", 20.0)).unwrap();
        s.execute("solid.combine", &json!({"target": "Posts", "tools": ["Post2"], "operation": "join"})).unwrap();
        s.execute("solid.box", &json!({"length": 80, "width": 20, "height": 10, "center": [0, 0, 40], "operation": "new", "body_name": "Trim"}))
            .unwrap();
        s.execute("solid.combine", &json!({"target": "Posts", "tools": ["Trim"], "operation": "cut"})).unwrap();
        s
    };
    let (case, posts) = (60.0 * 40.0 * 10.0, 2.0 * 10.0 * 10.0 * 25.0);
    let close = |got: f64, want: f64| assert!((got - want).abs() < 1e-6 * want, "{got} vs {want}");
    let piece = Some("`Posts (1)` is part of `Posts` now");

    let mut s = posts_cut();
    s.execute("solid.combine", &json!({"target": "Case", "tools": ["Posts", "Posts (1)"], "operation": "join"})).unwrap();
    let reopened = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    let join = reopened.model.results.last().unwrap();
    assert_eq!((join.error.as_deref(), join.warning.as_deref()), (None, piece));
    assert_eq!(reopened.model.state().bodies.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["Case"]);
    close(volume(&reopened, "Case"), case + posts);

    let mut s = posts_cut();
    s.execute("solid.combine", &json!({"target": "Posts", "tools": ["Posts (1)"], "operation": "join"})).unwrap();
    assert_eq!(s.model.results.last().unwrap().warning.as_deref(), piece);
    close(volume(&s, "Posts"), posts);

    // A slab through both posts, 10 mm of each, cut by both pieces.
    let mut s = posts_cut();
    s.execute("solid.box", &json!({"length": 80, "width": 20, "height": 10, "center": [0, 0, 25], "operation": "new", "body_name": "Slab"})).unwrap();
    s.execute("solid.combine", &json!({"target": "Slab", "tools": ["Posts", "Posts (1)"], "operation": "cut"})).unwrap();
    assert_eq!(s.model.results.last().unwrap().warning.as_deref(), piece);
    close(volume(&s, "Slab"), 80.0 * 20.0 * 10.0 - 2.0 * 10.0 * 10.0 * 10.0);

    for (target, tools, operation) in [
        ("Case", json!(["Posts (1)"]), "join"),
        ("Case", json!(["Posts", "Ghost (1)"]), "join"),
        ("Case", json!(["Posts", "Posts (0)"]), "join"),
        ("Posts", json!(["Posts (1)"]), "cut"),
    ] {
        let r = posts_cut().execute("solid.combine", &json!({"target": target, "tools": tools, "operation": operation}));
        assert!(r.is_err(), "{target} {operation} {tools}: {r:?}");
    }
}

/// A circular pattern of cylinder `T` (radius 0.5, beside cylinder `M`) of six makes copies `T (2)`
/// … `T (6)`. Combine joins copies that are there. A copy the pattern no longer makes (its count was
/// lowered) is skipped with a warning that says so, when the seed `T` is listed beside it, so the
/// design still rebuilds; listed without its seed it is an unknown body.
#[test]
fn combine_skips_a_missing_numbered_copy_with_a_truthful_warning() {
    let setup = || {
        let mut s = crate::session();
        s.execute("solid.cylinder", &json!({"radius": 0.5, "height": 1, "base": [0, 0, 0], "body_name": "M"})).unwrap();
        s.execute("solid.cylinder", &json!({"radius": 0.5, "height": 1, "base": [0.4, 0, 0], "operation": "new", "body_name": "T"})).unwrap();
        s.execute("solid.pattern.circular", &json!({"bodies": ["T"], "axis": "Z", "count": 6})).unwrap();
        s
    };
    let join = |s: &mut Session, tools: Value| s.execute("solid.combine", &json!({"target": "M", "tools": tools, "operation": "join"}));
    let last_warning = |s: &Session| s.model.results.last().and_then(|r| r.warning.clone()).unwrap_or_default();

    let mut s = setup();
    join(&mut s, json!(["T (2)", "T (6)"])).unwrap();
    assert!(!last_warning(&s).contains("not there any more"), "{}", last_warning(&s));

    // Seed listed, copies gone: builds, and the warning does not claim they are part of `T`.
    let mut s = setup();
    join(&mut s, json!(["T", "T (7)", "T (9)"])).unwrap();
    let w = last_warning(&s);
    assert!(w.contains("`T (7)` is not there any more; skipped"), "{w}");
    assert!(w.contains("`T (9)` is not there any more; skipped"), "{w}");
    assert!(!w.contains("is part of"), "{w}");

    // Copies that exist are joined while the missing ones are skipped.
    let mut s = setup();
    join(&mut s, json!(["T", "T (2)", "T (9)"])).unwrap();
    let w = last_warning(&s);
    assert!(w.contains("`T (9)` is not there any more; skipped"), "{w}");

    // No seed in the list: an unknown body, as before.
    for tools in [json!(["T (9)"]), json!(["T (2)", "T (7)"])] {
        let r = join(&mut setup(), tools);
        assert!(r.as_ref().is_err_and(|e| e.to_string().contains("unknown body")), "{r:?}");
    }
}

/// A triangular prism and a thin slab sharing their bottom plane, the prism's edge in that plane
/// lying in the slab's end face, the slab's corners rounded nearly to half its width (so its flat
/// end is narrower than the prism).
#[test]
fn prism_edge_in_a_round_cornered_slab_end_face_joins() {
    for r in [4.5, 4.9] {
        let mut s = crate::session();
        let mut run = |c: &str, p: Value| s.execute(c, &p).unwrap();
        run("sketch.create", json!({"plane": {"origin": [-45.6, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}}));
        run("sketch.line", json!({"points": [[-63, 0], [-3, 0], [-63, 60]], "closed": true}));
        run("sketch.finish", json!({}));
        run("solid.extrude", json!({"distance": 1.2, "operation": "new", "body_name": "Prism"}));
        run("sketch.create", json!({"plane": "XY"}));
        run("sketch.rectangle.rounded", json!({"p0": [-50, -67], "p1": [-40, -3], "radius": r}));
        run("sketch.finish", json!({}));
        run("solid.extrude", json!({"distance": 0.4, "operation": "new", "body_name": "Slab"}));
        let (prism, slab) = (volume(&s, "Prism"), volume(&s, "Slab"));
        s.execute("solid.combine", &json!({"target": "Prism", "tools": ["Slab"], "operation": "join"})).unwrap();
        let join = s.model.results.last().unwrap();
        assert_eq!(join.error.as_deref(), None, "r {r}");
        // The prism inside the slab: 1.2 wide, 0.4 high and 60 long, less the 0.4 x 0.4 triangle the
        // sloped face leaves empty at the slab's end.
        let shared = 1.2 * 0.4 * 60.0 - 1.2 * 0.4 * 0.4 / 2.0;
        let got = volume(&s, "Prism");
        assert!((got - (prism + slab - shared)).abs() < 1e-3 * got, "r {r}: {got} vs {}", prism + slab - shared);
    }
}

/// A cut from a face up to the plate's top face, its tool's end lying in that face: the boolean
/// of the bodies as they lie left the hole closed by a skin of no thickness (the plate's top face
/// whole over the hole, the tool's end face under it), which no volume shows and which was kept.
/// The hole is open, and the cut takes the whole tool: the circle of radius 3.04 the two
/// profiles make, from the barrel cut's floor at z 1.6 up to the plate's top at z 2.8. The design
/// was saved by an older build: Extrude13 starts from a piece of a face that is no longer that
/// piece, so it fails, asking for its face again; the rest builds.
#[test]
fn cut_up_to_the_plate_top_face_opens_the_hole() {
    let mut script: Value = serde_json::from_str(include_str!("../../../../examples/regressions/cut_up_to_face_leaves_skin.json")).unwrap();
    let s = replay_value(&script);
    let failed =
        |r: &solidcraft_doc::FeatureResult| r.error.as_deref().and_then(solidcraft_doc::reselect_parts).map(|(feature, _)| feature.to_string());
    assert!(s.model.results.iter().all(|r| r.error.is_none() || failed(r).as_deref() == Some("Extrude13")), "{:?}", s.model.results);
    assert!(s.model.results.iter().any(|r| failed(r).as_deref() == Some("Extrude13")));
    let state = s.model.state();
    let body = &state.body("Body7").unwrap().body;
    assert!(body.validity().is_empty(), "{:?}", body.validity());
    let skin: Vec<f64> = body
        .faces(1e-4)
        .unwrap()
        .into_iter()
        .filter(|f| f.plane_normal.is_some_and(|n| n.z < -0.999) && (f.centroid.z - 2.8).abs() < 1e-6)
        .map(|f| f.area)
        .collect();
    assert!(skin.is_empty(), "faces at z 2.8 facing down, areas {skin:?} mm²");
    // The same design without the cut.
    script["commands"].as_array_mut().unwrap().pop();
    let before = replay_value(&script);
    let fine =
        |s: &Session| s.model.state().body("Body7").unwrap().body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-5)).unwrap().measure().volume;
    let (removed, want) = (fine(&before) - fine(&s), std::f64::consts::PI * 3.04 * 3.04 * 1.2);
    assert!((removed - want).abs() < 0.01, "removed {removed} mm³, want {want}");
}

fn replay_value(script: &Value) -> Session {
    let mut s = crate::session();
    s.run_script(script).unwrap();
    s
}

/// A revolved cylinder (r 24) with a sealed spherical void (r 2) on its axis, cut over its bottom
/// edge. The cut came out empty: refused for a box tool, and taken silently, the body gone, for a
/// large rotated box whose bounding box covers the target. Both keep the body and its void, and an
/// intersection with the box keeps the segment.
#[test]
fn cut_beside_a_sealed_void_keeps_the_body() {
    use std::f64::consts::PI;
    let r: f64 = 24.0;
    // The circle's segment beyond a chord at `d` from the centre, and its integral over `d`.
    let segment = |d: f64| r * r * (d / r).det_acos() - d * (r * r - d * d).sqrt();
    let wedge = |d: f64| r * r * (d * (d / r).det_acos() - (r * r - d * d).sqrt()) + (r * r - d * d).det_powf(1.5) / 3.0;
    let sphere = 4.0 / 3.0 * PI * 8.0;
    let combine = |z: [f64; 2], tool: &[(&str, Value)], operation: &str| {
        let mut s = crate::session();
        s.execute("sketch.create", &json!({"plane": "YZ"})).unwrap();
        s.execute("sketch.rectangle.two_point", &json!({"p0": [0, z[0]], "p1": [r, z[1]]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("solid.revolve", &json!({"axis": "y", "operation": "new", "body_name": "B"})).unwrap();
        let mid = (z[0] + z[1]) / 2.0;
        s.execute("solid.sphere", &json!({"radius": 2, "center": [0, 0, mid], "operation": "new", "body_name": "V"})).unwrap();
        s.execute("solid.combine", &json!({"target": "B", "tools": ["V"], "operation": "cut"})).unwrap();
        for (command, params) in tool {
            s.execute(command, params).unwrap();
        }
        s.execute("solid.combine", &json!({"target": "B", "tools": ["K"], "operation": operation})).unwrap_or_else(|e| panic!("{e}"));
        let state = s.model.state();
        let body = &state.body("B").unwrap().body;
        assert_eq!(body.shell_count(), if operation == "cut" { 2 } else { 1 });
        assert!(body.validity().is_empty(), "{:?}", body.validity());
        // The revolved side's mesh stays 0.3 mm³ under its cylinder at any finer tolerance.
        body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-5)).unwrap().measure().volume
    };
    // A box over the bottom edge: the segment beyond x = 15, 5 high.
    let edge_box = [("solid.box", json!({"length": 15, "width": 60, "height": 10, "corner": [15, -30, -5], "operation": "new", "body_name": "K"}))];
    let got = combine([0.0, 60.0], &edge_box, "cut");
    let want = PI * r * r * 60.0 - sphere - 5.0 * segment(15.0);
    println!("box beside a void: {got:.6} mm³, expected {want:.6}");
    assert!((got - want).abs() < 1e-5 * want, "{got} vs {want}");
    let got = combine([0.0, 60.0], &edge_box, "intersect");
    let want = 5.0 * segment(15.0);
    println!("box beside a void, intersected: {got:.6} mm³, expected {want:.6}");
    assert!((got - want).abs() < 1e-5 * want, "{got} vs {want}");
    // A 600 mm box rotated 45° about Y, its face on x - z = 116: the wedge beyond chords from
    // x = 10 (z = -106) to x = 24 (z = -92).
    let shift = (300.0 + 116.0 / 2f64.sqrt()) / 2f64.sqrt();
    let got = combine(
        [-106.0, -43.5],
        &[
            ("solid.box", json!({"length": 600, "width": 600, "height": 600, "center": [0, 0, 0], "operation": "new", "body_name": "K"})),
            ("solid.move", json!({"bodies": ["K"], "axis": [0, 1, 0], "angle": -45})),
            ("solid.move", json!({"bodies": ["K"], "translate": [shift, 0, -shift]})),
        ],
        "cut",
    );
    let want = PI * r * r * 62.5 - sphere - (wedge(r) - wedge(10.0));
    println!("rotated box beside a void: {got:.6} mm³, expected {want:.6}");
    assert!((got - want).abs() < 1e-5 * want, "{got} vs {want}");
}

/// The reference mesh of loft bodies joined into a bike frame covers each face once: within 1%
/// of the area of a mesh at a tenth of the tolerance. The trimmed loft sides were meshed with a
/// flat sheet through the down tube (Delaunay in raw parameters on a strip stretched twentyfold:
/// two and a half times the area), and the seat tube's side with slivers across it (a boundary
/// polyline hooking back past its vertex dropped a trimming curve's constraints).
#[test]
fn joined_loft_frames_reference_mesh_covers_each_face_once() {
    for (script, name) in [
        (include_str!("../../../../examples/regressions/loft_join_bracket_hull_triangle.json"), "DT2"),
        (include_str!("../../../../examples/regressions/front_triangle_hull_triangle.json"), "FrontTriangle"),
    ] {
        let s = replay(script);
        let state = s.model.state();
        let body = &state.body(name).unwrap().body;
        let per_face = |m: &solidcraft_geom::Mesh| {
            let mut a = vec![0.0; body.face_count()];
            for (t, f) in m.triangles.iter().zip(&m.tri_face) {
                let [p0, p1, p2] = t.map(|i| m.positions[i as usize]);
                a[*f as usize] += (p1 - p0).cross(p2 - p0).len() / 2.0;
            }
            a
        };
        let size = body.size();
        let mesh = per_face(&body.mesh(&solidcraft_kernel::MeshTolerance { chord: size * 3e-4, angle: Some(12f64.to_radians()) }).unwrap());
        let fine = per_face(&body.mesh(&solidcraft_kernel::MeshTolerance { chord: size * 3e-5, angle: Some(3f64.to_radians()) }).unwrap());
        for (fi, (m, f)) in mesh.iter().zip(&fine).enumerate() {
            assert!((m - f).abs() <= 0.01 * f.max(1.0), "{name} face {fi}: mesh {m:.0} mm², finer mesh {f:.0} mm²");
        }
    }
}

/// A bicycle frame of four lofted tubes joined to a cylinder is hollowed, open at the end of its
/// head tube. The down tube's flat end stands out of the head tube, and the strip of its rounded
/// side left between the two was read as the last piece of a varying round, whose hollow is left
/// out: the shell was refused at every wall and opening. The volumes are SolidCraft 0.71.0's. A
/// thin wall's volume is the frame's area times the wall, less a part that grows with its square:
/// the volume per wall must fall by the same amount from 0.3 to 0.5 as from 0.5 to 0.7.
#[test]
fn a_frame_of_lofted_tubes_is_hollowed_open_at_its_head() {
    let mut per_wall = Vec::new();
    for (wall, want) in [(0.3, 103_992.251_1), (0.5, 172_713.483_8), (0.7, 240_949.443)] {
        let mut s = replay(include_str!("../../../../examples/regressions/front_triangle_hull_triangle.json"));
        s.execute("solid.shell", &json!({"faces": [[452.6996427211344, 15.383256196922314, 634.9373942556024]], "thickness": wall})).unwrap();
        let m = s.execute("inspect.measure", &json!({})).unwrap();
        let got = m["bodies"][0]["volume_mm3"].as_f64().unwrap();
        assert!((got - want).abs() < 1e-6 * want, "wall {wall}: {got} against {want}");
        per_wall.push(got / wall);
    }
    let [thin, middle, thick] = per_wall[..] else { panic!("three walls") };
    assert!(((thin - middle) - (middle - thick)).abs() < 0.01 * (thin - middle), "{per_wall:?}");
}

/// The block of #2040 with `extra` run after it.
fn rounded_block_and(extra: Value) -> Session {
    let mut script: Value = serde_json::from_str(include_str!("../../../../examples/regressions/extrude_face_rounded_by_fillets.json")).unwrap();
    script["commands"].as_array_mut().unwrap().push(extra);
    replay(&script.to_string())
}

/// #2040: the slanted face of a block whose ends fillets round, extruded as a join. Its outline's
/// quarter-ellipses come into the face's sketch as splines a hair off the body's edges, and the
/// join failed with "boolean Union: no result"; it now sweeps the body's own face. It adds the
/// face's area times its height: a 10 x 12 face less four corners of (1 - pi/4) r * r*sqrt(2).
#[test]
fn extrude_join_from_a_face_rounded_by_fillets() {
    let at = json!([16.191269086108846, -6.702792508916929, 4.676550460347439]);
    let before = volume(&replay(include_str!("../../../../examples/regressions/extrude_face_rounded_by_fillets.json")), "Body1");
    let r = 3.8_f64;
    let area = 10.0 * 12.0 - 4.0 * (1.0 - std::f64::consts::FRAC_PI_4) * r * r * 2f64.sqrt();
    let joined = rounded_block_and(json!({"command": "solid.extrude", "params": {"face": at, "distance": 5, "operation": "join"}}));
    let bodies = &joined.model.state().bodies;
    assert_eq!(bodies.len(), 1, "the join makes no second body");
    assert!(bodies[0].body.validity().is_empty(), "{:?}", bodies[0].body.validity());
    let v = volume(&joined, "Body1");
    assert!((v - (before + area * 5.0)).abs() < 0.05, "join {v} expected {}", before + area * 5.0);
}

/// #2040: a cut 3 mm into the slanted face of the block rounded along its top only (its bottom
/// edge left sharp). The walls from the bottom edge go into the body and the others only touch
/// it, along edges with curved faces beside them: the cut failed with "boolean Cut: no result".
/// In the face's plane the body's section at depth t is the block's section (10 wide, h high, its
/// top corners rounded) moved down the face by t: the cut takes
/// √2 ∫₀³ (10 (h − t/√2) − 2 (1 − π/4) r²) dt.
#[test]
fn extrude_cut_into_a_face_beside_rounds() {
    let at = json!([16.191269086108846, -6.702792508916929, 4.676550460347439]);
    let top_only = |extra: Option<Value>| {
        let mut script: Value = serde_json::from_str(include_str!("../../../../examples/regressions/extrude_face_rounded_by_fillets.json")).unwrap();
        let commands = script["commands"].as_array_mut().unwrap();
        let fillet = commands.last_mut().unwrap();
        fillet["params"]["edges"] = json!([[10, -10, 8.485281374238571], [10, 0, 8.485281374238571]]);
        commands.extend(extra);
        replay(&script.to_string())
    };
    let before = volume(&top_only(None), "Body1");
    let cut = top_only(Some(json!({"command": "solid.extrude", "params": {"face": at, "distance": 3, "direction": "negative", "operation": "cut"}})));
    let bodies = &cut.model.state().bodies;
    assert_eq!(bodies.len(), 1);
    assert!(bodies[0].body.validity().is_empty(), "{:?}", bodies[0].body.validity());
    let (h, r, d, w) = (8.485281374238571_f64, 3.8_f64, 3.0_f64, 10.0_f64);
    let corner = (1.0 - std::f64::consts::FRAC_PI_4) * r * r;
    let taken = 2f64.sqrt() * w * h * d - w * d * d / 2.0 - 2.0 * 2f64.sqrt() * corner * d;
    let v = before - volume(&cut, "Body1");
    assert!((v - taken).abs() < 0.05, "took {v}, expected {taken}");
}

/// #2040: a cut 2 mm into the top face of the block rounded at its ends, the strip 10 − 2r wide
/// between the rounds. Below the face the rounds stand out past its outline, so a slab over the
/// whole body would take them too: the cut takes only what lies over the face, at height z from
/// x = 0 to the slanted face at x = x0 + z.
#[test]
fn extrude_cut_into_a_rounded_block_top() {
    let (h, r, x0, d) = (8.485281374238571_f64, 3.8_f64, 11.514718625761429_f64, 2.0_f64);
    let before = volume(&replay(include_str!("../../../../examples/regressions/extrude_face_rounded_by_fillets.json")), "Body1");
    let cut = rounded_block_and(
        json!({"command": "solid.extrude", "params": {"face": [5, -5, h], "distance": d, "direction": "negative", "operation": "cut"}}),
    );
    let bodies = &cut.model.state().bodies;
    assert_eq!(bodies.len(), 1);
    assert!(bodies[0].body.validity().is_empty(), "{:?}", bodies[0].body.validity());
    let taken = (10.0 - 2.0 * r) * (x0 * d + (h * h - (h - d) * (h - d)) / 2.0);
    let v = before - volume(&cut, "Body1");
    assert!((v - taken).abs() < 0.05, "took {v}, expected {taken}");
}

#[test]
fn empty_intersection_is_refused_without_changing_the_design() -> crate::Result<()> {
    for command in ["solid.extrude", "solid.box", "solid.combine"] {
        for x in [5, 20] {
            let mut s = crate::session();
            s.execute("solid.box", &json!({"length":10,"width":10,"height":10,"body_name":"Base"}))?;
            s.execute("solid.box", &json!({"corner":[x,0,0],"length":10,"width":10,"height":10,"body_name":"Tool","operation":"new"}))?;
            s.execute("sketch.create", &json!({"plane":"XY"}))?;
            s.execute("sketch.rectangle.two_point", &json!({"p0":[x,0],"p1":[x+10,10]}))?;
            s.execute("sketch.finish", &json!({}))?;
            let before = s.doc.to_json();
            let params = match command {
                "solid.combine" => json!({"target":"Base","tools":["Tool"],"operation":"intersect"}),
                "solid.box" => json!({"corner":[x,0,0],"length":10,"width":10,"height":10,"operation":"intersect","targets":["Base"]}),
                _ => json!({"distance":10,"operation":"intersect","targets":["Base"]}),
            };
            let result = s.execute(command, &params);
            if x == 20 {
                let error = result.err().ok_or_else(|| crate::EngineError::Other(format!("{command} accepted an empty intersection")))?;
                // A Combine and a box have no profile: the hint names their tools.
                let hint = match command {
                    "solid.combine" => "check that the tool bodies overlap the body",
                    "solid.box" => "check that the box overlaps the body",
                    _ => "check that the profile overlaps the body",
                };
                assert!(error.to_string().contains(&format!("the intersection is empty: nothing of `Base` would remain; {hint}")), "{error}");
                assert_eq!(s.doc.to_json(), before);
                assert_eq!(s.model.state().bodies.len(), 2);
                assert!((volume(&s, "Base") - 1000.0).abs() < 1e-6);
                assert!((volume(&s, "Tool") - 1000.0).abs() < 1e-6);
            } else {
                result?;
                assert!((volume(&s, "Base") - 500.0).abs() < 1e-6);
            }
        }
    }
    Ok(())
}

/// #38620: an Intersect that names no body takes away the bodies its tool shares nothing with, one
/// that lies against the tool too, and says so. A 10 x 4 x 3 block with a V notch, 0.4 wide per
/// unit of height each way, whose tip runs along the middle of the bottom face up to y = 2, is
/// parted along the tip by the cut at y = 1 into two bodies of (5 + 3.8) / 2 x 3 = 13.2 mm³. Of
/// two cubes side by side, the one the tool lies flush against goes. An Intersect that names the
/// body it only touches stays refused.
#[test]
fn an_intersect_takes_away_a_body_its_tool_only_touches_and_says_so() -> crate::Result<()> {
    let volumes = |s: &Session| -> Vec<f64> { s.model.state().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).collect() };
    let said = |r: &Value| r.get("warning").and_then(Value::as_str).unwrap_or_default().to_string();
    let mut s = crate::session();
    s.execute("solid.box", &json!({"corner":[-5,0,0],"length":10,"width":4,"height":3,"body_name":"Block"}))?;
    s.execute("sketch.create", &json!({"plane":{"origin":[0,-1,0],"x_dir":[1,0,0],"y_dir":[0,0,1]},"name":"Notch"}))?;
    s.execute("sketch.line", &json!({"points":[[0,0],[2,5],[-2,5]],"closed":true}))?;
    s.execute("sketch.finish", &json!({}))?;
    s.execute("solid.extrude", &json!({"sketch":"Notch","distance":-3,"operation":"cut"}))?;
    s.execute("solid.box", &json!({"corner":[-6,1,-1],"length":12,"width":6,"height":6,"operation":"cut"}))?;
    let parted = volumes(&s);
    assert!(parted.len() == 2 && parted.iter().all(|v| (v - 13.2).abs() < 1e-6), "{parted:?}");
    let r = s.execute("solid.box", &json!({"corner":[0,-1,-1],"length":6,"width":6,"height":6,"operation":"intersect"}))?;
    let right = volumes(&s);
    assert!(right.len() == 1 && (right[0] - 13.2).abs() < 1e-6, "{right:?}");
    assert!(said(&r).contains("which it only touches"), "{r}");

    let mut s = crate::session();
    for (x, name) in [(0, "Left"), (10, "Right")] {
        s.execute("solid.box", &json!({"corner":[x,0,0],"length":10,"width":10,"height":10,"body_name":name,"operation":"new"}))?;
    }
    let tool = json!({"corner":[10,0,0],"length":5,"width":10,"height":10,"operation":"intersect"});
    let mut named = tool.clone();
    named["targets"] = json!(["Left"]);
    let refused = s.execute("solid.box", &named).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(refused.contains("the intersection is empty: nothing of `Left` would remain"), "{refused}");
    let r = s.execute("solid.box", &tool)?;
    assert!(said(&r).contains("the intersect removes all of `Left`, which it only touches"), "{r}");
    assert_eq!(s.model.state().bodies.len(), 1);
    assert!((volume(&s, "Right") - 500.0).abs() < 1e-6);
    Ok(())
}

/// #41980: an Intersect that names no body takes away a pin its ring clears by 0.001 mm, and does
/// not say that the two touch; a pin of the hole's own radius, which it does touch, is named. The
/// ring, 10 mm to the middle of its 2 mm tube, keeps what lies in the 5 x 10 x 10 mm block beside
/// the pin both times.
#[test]
fn an_intersect_does_not_say_that_a_ring_touches_a_pin_it_clears() -> crate::Result<()> {
    let mut kept = Vec::new();
    for (radius, touches) in [(7.999, false), (8.0, true)] {
        let mut s = crate::session();
        s.execute("solid.cylinder", &json!({"radius":radius,"height":10,"base":[0,0,-5],"body_name":"Pin"}))?;
        s.execute("solid.box", &json!({"length":5,"width":10,"height":10,"corner":[10,-5,-5],"operation":"new","body_name":"Block"}))?;
        let r = s.execute("solid.torus", &json!({"major":10,"minor":2,"operation":"intersect"}))?;
        let said = r.get("warning").and_then(Value::as_str).unwrap_or_default();
        assert_eq!(said.contains("only touches"), touches, "radius {radius}: {r}");
        assert_eq!(s.model.state().bodies.len(), 1, "radius {radius}");
        kept.push(volume(&s, "Block"));
    }
    // The part of the ring past x = 10 between y = -5 and 5, by numerical integration.
    assert!(kept.iter().all(|v| (v - 48.4296).abs() < 1e-3), "{kept:?}");
    Ok(())
}

/// #38620: Split Body with a closed tool parts a block along the tip of its notch as a cut does.
/// The block is the 10 x 4 x 3 one of the test above, its notch's tip along the middle of the
/// bottom face up to y = 2. The tool is a box round the open end, y < 1. The part inside it is
/// two bodies that share the tip and no material, each (5 + 3.8) / 2 x 3 x 1 = 13.2 mm³. The rest
/// is one body: 26.4 mm³ of notched block up to y = 2, joined to the 60 mm³ behind the notch.
#[test]
fn a_split_by_a_closed_tool_parts_a_notched_block_along_the_notchs_tip() -> crate::Result<()> {
    let mut s = crate::session();
    s.execute("solid.box", &json!({"corner":[-5,0,0],"length":10,"width":4,"height":3,"body_name":"Block"}))?;
    s.execute("sketch.create", &json!({"plane":{"origin":[0,-1,0],"x_dir":[1,0,0],"y_dir":[0,0,1]},"name":"Notch"}))?;
    s.execute("sketch.line", &json!({"points":[[0,0],[2,5],[-2,5]],"closed":true}))?;
    s.execute("sketch.finish", &json!({}))?;
    s.execute("solid.extrude", &json!({"sketch":"Notch","distance":-3,"operation":"cut"}))?;
    s.execute("solid.box", &json!({"corner":[-6,-1,-1],"length":12,"width":2,"height":6,"body_name":"Tool","operation":"new"}))?;
    s.execute("solid.split_body", &json!({"body":"Block","tool":{"body":"Tool","point":[0,1,1]},"tool_sheet":"body"}))?;
    let mut pieces: Vec<f64> =
        s.model.state().bodies.iter().filter(|b| b.name != "Tool").map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).collect();
    pieces.sort_by(f64::total_cmp);
    let expected = [13.2, 13.2, 86.4];
    assert!(pieces.len() == 3 && pieces.iter().zip(expected).all(|(v, e)| (v - e).abs() < 1e-6), "{pieces:?}");
    Ok(())
}

/// A Combine cut, and a box or cylinder cut, whose tool lies clear of the body removes nothing
/// and says so, naming the tool, as an extrude cut does (#9969). Moved to overlap half the body,
/// each removes material and warns of nothing. `Base` is a 10 mm cube at the origin.
#[test]
fn a_combine_or_primitive_cut_that_misses_the_body_says_it_removes_no_material() -> crate::Result<()> {
    for command in ["solid.combine", "solid.box", "solid.cylinder"] {
        for x in [5.0, 20.0] {
            let mut s = crate::session();
            s.execute("solid.box", &json!({"length":10,"width":10,"height":10,"body_name":"Base"}))?;
            let (params, removed, hint) = match command {
                "solid.combine" => {
                    s.execute("solid.box", &json!({"corner":[x,0,0],"length":10,"width":10,"height":10,"body_name":"Tool","operation":"new"}))?;
                    (json!({"target":"Base","tools":["Tool"],"operation":"cut"}), 500.0, "check that the tool bodies overlap `Base`")
                }
                "solid.box" => {
                    (json!({"corner":[x,0,0],"length":10,"width":10,"height":10,"operation":"cut"}), 500.0, "check that the box overlaps a body")
                }
                // A disc of radius 2 about (x + 5, 5): at x 5 half of it lies in the cube.
                _ => (
                    json!({"base":[x + 5.0,5,0],"radius":2,"height":10,"operation":"cut"}),
                    20.0 * std::f64::consts::PI,
                    "check that the cylinder overlaps a body",
                ),
            };
            let result = s.execute(command, &params)?;
            let said = result.get("warning").and_then(Value::as_str).unwrap_or_default().to_string();
            if x > 10.0 {
                assert!((volume(&s, "Base") - 1000.0).abs() < 1e-6, "{command}");
                assert!(said.contains(&format!("the cut removes no material; {hint}")), "{command}: {said:?}");
            } else {
                assert!((volume(&s, "Base") - (1000.0 - removed)).abs() < 1e-6, "{command}: {}", volume(&s, "Base"));
                assert!(!said.contains("removes no material"), "{command}: {said:?}");
            }
        }
    }
    Ok(())
}

/// A Combine cut or intersect with several tools, some of them clear of the target, builds from the
/// others and names the clear ones, which are consumed with the rest unless kept. With every tool
/// clear the cut says it removes no material, as with one tool, and with none clear nothing is said.
/// `Base` is a 10 mm cube at the origin; a tool at x 5 overlaps half of it, one at x 30 or 50 none.
#[test]
fn a_combine_with_a_tool_clear_of_the_target_names_that_tool() -> crate::Result<()> {
    for (operation, gives) in [("cut", "cuts nothing from"), ("intersect", "keeps nothing of")] {
        for keep_tools in [false, true] {
            for (at, clear) in [([5.0, 30.0], Some("`B`")), ([30.0, 5.0], Some("`A`")), ([5.0, 5.0], None)] {
                let mut s = crate::session();
                s.execute("solid.box", &json!({"length":10,"width":10,"height":10,"body_name":"Base"}))?;
                for (name, x) in ["A", "B"].into_iter().zip(at) {
                    s.execute("solid.box", &json!({"corner":[x,0,0],"length":10,"width":10,"height":10,"body_name":name,"operation":"new"}))?;
                }
                let result = s.execute("solid.combine", &json!({"target":"Base","tools":["A","B"],"operation":operation,"keep_tools":keep_tools}))?;
                let said = result.get("warning").and_then(Value::as_str).unwrap_or_default().to_string();
                assert!((volume(&s, "Base") - 500.0).abs() < 1e-6, "{operation} {at:?}: {}", volume(&s, "Base"));
                match clear {
                    Some(name) => {
                        let note = format!("1 of the 2 tools lies clear of `Base` and {gives} it: {name}");
                        assert!(said.contains(&note), "{operation} {keep_tools} {at:?}: {said:?}");
                    }
                    None => assert!(!said.contains("clear of"), "{operation} {at:?}: {said:?}"),
                }
            }
        }
    }
    let mut s = crate::session();
    s.execute("solid.box", &json!({"length":10,"width":10,"height":10,"body_name":"Base"}))?;
    for (name, x) in [("A", 30.0), ("B", 50.0)] {
        s.execute("solid.box", &json!({"corner":[x,0,0],"length":10,"width":10,"height":10,"body_name":name,"operation":"new"}))?;
    }
    let result = s.execute("solid.combine", &json!({"target":"Base","tools":["A","B"],"operation":"cut"}))?;
    let said = result.get("warning").and_then(Value::as_str).unwrap_or_default().to_string();
    assert!(said.contains("the cut removes no material") && !said.contains("clear of"), "{said:?}");
    Ok(())
}

/// A join whose material lies wholly inside the body adds nothing and says so, naming the body, as
/// a cut that takes nothing does (#9969): a profile drawn inside the body, or an extrude run down
/// into it, is the usual cause. Reaching out of the body adds material and warns of nothing.
/// `Base` is a 10 mm cube at the origin, and the material a 4 mm cube or cylinder, or a 4 mm square.
#[test]
fn a_join_wholly_inside_the_body_says_it_adds_no_material() -> crate::Result<()> {
    for command in ["solid.box", "solid.cylinder", "solid.extrude", "solid.combine"] {
        for inside in [true, false] {
            let mut s = crate::session();
            s.execute("solid.box", &json!({"length":10,"width":10,"height":10,"body_name":"Base"}))?;
            // Inside the cube, or standing 3 mm out of its top.
            let z = if inside { 3.0 } else { 7.0 };
            let params = match command {
                "solid.box" => json!({"corner":[3,3,z],"length":4,"width":4,"height":4,"operation":"join"}),
                "solid.cylinder" => json!({"base":[5,5,z],"radius":2,"height":4,"operation":"join"}),
                "solid.extrude" => {
                    s.execute("sketch.create", &json!({"plane":"XY","offset":z,"name":"S"}))?;
                    s.execute("sketch.rectangle.two_point", &json!({"p0":[3,3],"p1":[7,7]}))?;
                    s.execute("sketch.finish", &json!({}))?;
                    json!({"sketch":"S","distance":4,"operation":"join"})
                }
                _ => {
                    s.execute("solid.box", &json!({"corner":[3,3,z],"length":4,"width":4,"height":4,"body_name":"Tool","operation":"new"}))?;
                    json!({"target":"Base","tools":["Tool"],"operation":"join","keep_tools":true})
                }
            };
            let result = s.execute(command, &params)?;
            let said = result.get("warning").and_then(Value::as_str).unwrap_or_default().to_string();
            if inside {
                assert!((volume(&s, "Base") - 1000.0).abs() < 1e-6, "{command}: {}", volume(&s, "Base"));
                assert!(said.contains("the join adds no material: what it builds lies inside"), "{command}: {said:?}");
                if command != "solid.combine" {
                    assert!(said.contains("inside `Base` already"), "{command}: {said:?}");
                }
            } else {
                assert!(volume(&s, "Base") > 1000.0, "{command}: {}", volume(&s, "Base"));
                assert!(!said.contains("adds no material"), "{command}: {said:?}");
            }
        }
    }
    Ok(())
}

/// A Thicken cut and a Boundary Fill cut whose tool lies clear of the body remove nothing and
/// say so, naming what to move, as a primitive cut does. Over the body each removes material and
/// warns of nothing. `Base` is a 10 mm cube at the origin.
#[test]
fn a_thicken_or_boundary_fill_cut_that_misses_the_body_says_it_removes_no_material() -> crate::Result<()> {
    for command in ["surface.thicken", "solid.boundary_fill"] {
        for x in [0.0, 20.0] {
            let mut s = crate::session();
            s.execute("solid.box", &json!({"length":10,"width":10,"height":10,"body_name":"Base"}))?;
            let (params, removed, hint) = if command == "surface.thicken" {
                // A sheet half across the cube at x + 5, 10 high, made a slab 2 thick about it.
                s.execute("sketch.create", &json!({"plane":"XY","name":"S"}))?;
                s.execute("sketch.line", &json!({"points":[[x + 5.0,-5],[x + 5.0,5]],"ids":["l1"]}))?;
                s.execute("sketch.finish", &json!({}))?;
                s.execute("surface.extrude", &json!({"sketch":"S","curves":["l1"],"distance":10,"body_name":"Sheet"}))?;
                (
                    json!({"bodies":["Sheet"],"thickness":2,"symmetric":true,"operation":"cut"}),
                    100.0,
                    "check that the thickened surface overlaps a body",
                )
            } else {
                // The cell two cubes share, x + 5 to x + 10.
                s.execute("solid.box", &json!({"corner":[x,0,0],"length":10,"width":10,"height":10,"body_name":"A","operation":"new"}))?;
                s.execute("solid.box", &json!({"corner":[x + 5.0,0,0],"length":10,"width":10,"height":10,"body_name":"B","operation":"new"}))?;
                (
                    json!({"tools":["A","B"],"cells":[[x + 7.0,5,5]],"remove_tools":true,"operation":"cut"}),
                    500.0,
                    "check that the cells overlap a body",
                )
            };
            let result = s.execute(command, &params)?;
            let said = result.get("warning").and_then(Value::as_str).unwrap_or_default().to_string();
            if x > 10.0 {
                assert!((volume(&s, "Base") - 1000.0).abs() < 1e-6, "{command}");
                assert!(said.contains(&format!("the cut removes no material; {hint}")), "{command}: {said:?}");
            } else {
                assert!((volume(&s, "Base") - (1000.0 - removed)).abs() < 1e-6, "{command}: {}", volume(&s, "Base"));
                assert!(!said.contains("removes no material"), "{command}: {said:?}");
            }
        }
    }
    Ok(())
}

#[test]
fn empty_intersection_in_a_saved_design_fails_and_keeps_the_target() -> crate::Result<()> {
    let mut s = crate::session();
    s.execute("solid.box", &json!({"length":10,"width":10,"height":10,"body_name":"Base"}))?;
    s.execute("solid.box", &json!({"length":10,"width":10,"height":40,"body_name":"Tall","operation":"new"}))?;
    s.execute("sketch.create", &json!({"plane":"XY","offset":5}))?;
    s.execute("sketch.rectangle.two_point", &json!({"p0":[0,0],"p1":[10,10]}))?;
    s.execute("sketch.finish", &json!({}))?;
    let result = s.execute("solid.extrude", &json!({"distance":10,"operation":"intersect","targets":["Tall","Base"]}))?;
    let id = result["feature"].as_u64().ok_or_else(|| crate::EngineError::Other("missing feature id".into()))?;
    assert!((volume(&s, "Base") - 500.0).abs() < 1e-6);
    let mut doc = solidcraft_doc::Document::from_json(&s.doc.to_json())?;
    if let Some(f) = doc.feature_mut(id)
        && let solidcraft_doc::FeatureKind::Extrude { extent, .. } = &mut f.kind
    {
        extent.start_offset = Some("20 mm".into());
    }
    let reopened = crate::session_new(solidcraft_doc::Document::from_json(&doc.to_json())?);
    assert!(reopened.model.result(id).and_then(|r| r.error.as_ref()).is_some_and(|e| e.contains("the intersection is empty")));
    assert_eq!(reopened.model.state().bodies.len(), 2);
    assert!((volume(&reopened, "Tall") - 4000.0).abs() < 1e-6);
    assert!((volume(&reopened, "Base") - 1000.0).abs() < 1e-6);
    Ok(())
}

#[test]
fn intersect_with_every_body_still_drops_the_ones_it_misses() -> crate::Result<()> {
    let mut s = crate::session();
    s.execute("solid.box", &json!({"length":10,"width":10,"height":10,"body_name":"Near"}))?;
    s.execute("solid.box", &json!({"corner":[30,0,0],"length":10,"width":10,"height":10,"body_name":"Far","operation":"new"}))?;
    s.execute("sketch.create", &json!({"plane":"XY"}))?;
    s.execute("sketch.rectangle.two_point", &json!({"p0":[0,0],"p1":[5,10]}))?;
    s.execute("sketch.finish", &json!({}))?;
    s.execute("solid.extrude", &json!({"distance":10,"operation":"intersect"}))?;
    assert_eq!(s.model.state().bodies.len(), 1);
    assert!((volume(&s, "Near") - 500.0).abs() < 1e-6);
    Ok(())
}

/// #451: a spherical shell (r 18.5 to 40, revolved on XY) cut from a block, or joined with it.
/// Swept with its two radial lines, the shell had zero-area faces on the axis joining the outer
/// sphere to the inner one, and a cut through the inner sphere's pole failed. As a solid with a
/// void, the boolean took its shells one at a time: a cut through both spheres kept only the piece
/// in the hollow, and a join failed.
#[test]
fn spherical_shell_cuts_and_joins_a_block_crossing_its_hollow() {
    let r: f64 = 18.5;
    // ∫∫ √(R² − y² − z²) dy dz over the blocks' 8 × 8 section, the inner integral in closed form,
    // the outer by Simpson's rule.
    let under = |big: f64| {
        let inner = |y: f64| {
            let a2 = big * big - y * y;
            let f = |z: f64| 0.5 * (z * (a2 - z * z).sqrt() + a2 * (z / a2.sqrt()).det_asin());
            f(4.0) - f(-4.0)
        };
        let n = 200;
        let h = 8.0 / n as f64;
        (0..n / 2).map(|i| -4.0 + 2.0 * i as f64 * h).map(|y| inner(y) + 4.0 * inner(y + h) + inner(y + 2.0 * h)).sum::<f64>() * h / 3.0
    };
    // From x = 8 to the inner sphere, and from the outer sphere to x = 50.
    let (hollow, beyond) = (under(r) - 8.0 * 64.0, 50.0 * 64.0 - under(40.0));
    let shell = 4.0 / 3.0 * std::f64::consts::PI * (40.0f64.det_powi(3) - r.det_powi(3));
    for (x0, length, operation, want) in [
        (-4.0, 8.0, "cut", 512.0),
        (8.0, 12.0, "cut", hollow),
        (8.0, 42.0, "cut", hollow + beyond),
        (8.0, 12.0, "join", shell + hollow),
        (8.0, 42.0, "join", shell + hollow + beyond),
    ] {
        let mut s = crate::session();
        let mut run = |c: &str, p: Value| s.execute(c, &p).unwrap();
        run("solid.box", json!({"corner": [x0, -4, -4], "length": length, "width": 8, "height": 8, "body_name": "Block"}));
        run("sketch.create", json!({"plane": "XY", "name": "Ring"}));
        run("sketch.line", json!({"points": [[-40, 0], [40, 0]]}));
        run("sketch.arc.center_point", json!({"center": [0, 0], "start": [40, 0], "end": [-40, 0]}));
        run("sketch.arc.center_point", json!({"center": [0, 0], "start": [r, 0], "end": [-r, 0]}));
        run("sketch.finish", json!({}));
        run("solid.revolve", json!({"sketch": "Ring", "profiles": [{"point": [0, 30]}], "axis": "l1", "operation": operation, "targets": ["Block"]}));
        // A cut through both spheres leaves two pieces, one each side of the shell.
        let state = s.model.state();
        let got: f64 = state.bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).sum();
        println!("#451 {operation} of the block from x = {x0} to {}: {got:.6} mm³ in {} bodies, expected {want:.6}", x0 + length, state.bodies.len());
        assert!((got - want).abs() < 1e-4 * want, "{operation} from x = {x0} to {}: {got} vs {want}", x0 + length);
        assert!(state.bodies.iter().all(|b| b.body.validity().is_empty()));
    }
}

/// #4434: a Join whose profile stands apart from the body still joins it, as a second piece of
/// `Body1`, and says so; scripts read it from the reply as History shows it. A join that meets
/// the body or closes a cavity (a void is not a piece) says nothing. Combine of bodies
/// chosen apart explicitly reports the disconnected result (#18974).
#[test]
fn join_that_meets_no_body_keeps_the_piece_and_says_so() {
    let apart = "`Body1` is now in 2 separate pieces";
    let two_squares = || {
        let mut s = crate::session();
        s.execute("sketch.create", &json!({"plane": "XY", "name": "Sketch1"})).unwrap();
        s.execute("sketch.rectangle.two_point", &json!({"p0": [0, 0], "p1": [20, 20]})).unwrap();
        s.execute("sketch.rectangle.two_point", &json!({"p0": [40, 0], "p1": [60, 20]})).unwrap();
        s.execute(
            "solid.extrude",
            &json!({"sketch": "Sketch1", "profiles": [{"point": [10, 10]}], "distance": 10, "operation": "new", "name": "Extrude1"}),
        )
        .unwrap();
        s
    };
    let mut s = two_squares();
    let join = s
        .execute(
            "solid.extrude",
            &json!({"sketch": "Sketch1", "profiles": [{"point": [50, 10]}], "distance": 10, "operation": "join", "name": "Extrude2"}),
        )
        .unwrap();
    assert!(join["warning"].as_str().is_some_and(|w| w.contains(apart) && w.contains("(New Body makes it a body of its own)")), "{join}");
    assert_eq!(s.model.results.last().and_then(|r| r.warning.as_deref()), join["warning"].as_str());
    assert_eq!(s.model.state().bodies.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["Body1"]);
    assert!((volume(&s, "Body1") - 8000.0).abs() < 1e-6, "{}", volume(&s, "Body1"));

    // Both profiles at once, one on the body and one apart: joined as one tool, still told.
    let mut s = two_squares();
    let both = s
        .execute("solid.extrude", &json!({"sketch": "Sketch1", "profiles": [{"point": [10, 10]}, {"point": [50, 10]}], "distance": 5, "start_offset": 10, "operation": "join"}))
        .unwrap();
    assert!(both["warning"].as_str().is_some_and(|w| w.contains(apart)), "{both}");

    // A box joined apart from the body, then one bridging both pieces: only the first is told.
    let mut s = two_squares();
    let box_apart = s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "center": [10, 40, 5], "operation": "join"})).unwrap();
    assert!(box_apart["warning"].as_str().is_some_and(|w| w.contains(apart)), "{box_apart}");
    let bridge = s.execute("solid.box", &json!({"length": 10, "width": 30, "height": 10, "center": [10, 25, 5], "operation": "join"})).unwrap();
    assert!(bridge["warning"].is_null(), "{bridge}");

    // A lid joined on a cup closes a cavity: one piece with a void, nothing to say.
    let mut s = crate::session();
    s.execute("solid.box", &json!({"length": 20, "width": 20, "height": 10, "center": [0, 0, 5], "operation": "new"})).unwrap();
    s.execute("solid.box", &json!({"length": 16, "width": 16, "height": 10, "center": [0, 0, 6], "operation": "cut"})).unwrap();
    let lid = s.execute("solid.box", &json!({"length": 20, "width": 20, "height": 2, "center": [0, 0, 11], "operation": "join"})).unwrap();
    assert_eq!(s.model.state().body("Body1").map(|b| b.body.shell_count()), Some(2));
    assert!(lid["warning"].is_null(), "{lid}");

    // Combine keeps the disconnected pieces in one body and reports them.
    let mut s = crate::session();
    s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "center": [0, 0, 5], "operation": "new", "body_name": "A"})).unwrap();
    s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "center": [30, 0, 5], "operation": "new", "body_name": "B"})).unwrap();
    let combine = s.execute("solid.combine", &json!({"target": "A", "tools": ["B"], "operation": "join"})).unwrap();
    assert!(combine["warning"].as_str().is_some_and(|w| w.contains("2 separate pieces")), "{combine}");
    assert_eq!(s.model.state().bodies.len(), 1);
    assert!((volume(&s, "A") - 2000.0).abs() < 1e-6);
}

#[test]
fn combine_join_reports_disconnected_pieces_but_not_a_connected_union() {
    for keep_tools in [false, true] {
        for (x, disconnected) in [(5.0, false), (30.0, true)] {
            let mut s = crate::session();
            s.execute("solid.box", &json!({"length":10,"width":10,"height":10,"corner":[0,0,0],"body_name":"A"})).unwrap();
            s.execute("solid.box", &json!({"length":10,"width":10,"height":10,"corner":[x,0,0],"operation":"new","body_name":"B"})).unwrap();
            let reply = s.execute("solid.combine", &json!({"target":"A","tools":["B"],"operation":"join","keep_tools":keep_tools})).unwrap();
            assert_eq!(reply["warning"].as_str().is_some_and(|w| w.contains("2 separate pieces")), disconnected, "{reply}");
            assert_eq!(s.model.state().bodies.len(), if keep_tools { 2 } else { 1 });
            assert!((volume(&s, "A") - if disconnected { 2000.0 } else { 1500.0 }).abs() < 1e-6);
        }
    }
}

/// #12996: a circular pattern of an untargeted cut made in a component, run with another
/// component active, cuts the bodies of the cut's own component, as the cut did.
#[test]
fn pattern_of_an_untargeted_cut_in_a_component_works_with_root_active() {
    let mut s = crate::session();
    let run = |s: &mut Session, command: &str, params: Value| s.execute(command, &params).unwrap();
    run(&mut s, "component.create", json!({"name": "Main Body"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-50, -50], "p1": [50, 50]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "20 mm", "operation": "new", "body_name": "Body1"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 20], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
    run(&mut s, "sketch.circle.center", json!({"center": [30, 0], "radius": 4}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "10 mm", "direction": "negative", "operation": "cut", "name": "Extrude62"}));
    let one_hole = volume(&s, "Body1");
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Other"}));
    run(&mut s, "solid.pattern.circular", json!({"features": ["Extrude62"], "axis": "Z", "count": 10}));
    let hole = 10.0 * 16.0 * std::f64::consts::PI;
    let got = volume(&s, "Body1");
    assert!((one_hole - got - 9.0 * hole).abs() < 0.02 * hole, "{one_hole} -> {got}");
}

/// #12996: when the component active for the pattern has a body of its own, the copies of an
/// untargeted cut keep cutting it, as they did before: saved designs rebuild the same.
#[test]
fn pattern_of_an_untargeted_cut_still_cuts_its_own_components_body() {
    let mut s = crate::session();
    let run = |s: &mut Session, command: &str, params: Value| s.execute(command, &params).unwrap();
    run(&mut s, "component.create", json!({"name": "Main Body"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-50, -50], "p1": [50, 50]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "20 mm", "operation": "new", "body_name": "Body1"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 20], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
    run(&mut s, "sketch.circle.center", json!({"center": [30, 0], "radius": 4}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "10 mm", "direction": "negative", "operation": "cut", "name": "Extrude62"}));
    let one_hole = volume(&s, "Body1");
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Other"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-50, -50], "p1": [50, 50]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "20 mm", "operation": "new", "body_name": "Plate2"}));
    let plate = volume(&s, "Plate2");
    run(&mut s, "solid.pattern.circular", json!({"features": ["Extrude62"], "axis": "Z", "count": 10}));
    let hole = 10.0 * 16.0 * std::f64::consts::PI;
    let (body1, plate2) = (volume(&s, "Body1"), volume(&s, "Plate2"));
    assert!((one_hole - body1).abs() < 0.02 * hole, "Body1 untouched: {one_hole} -> {body1}");
    assert!((plate - plate2 - 9.0 * hole).abs() < 0.02 * hole, "Plate2 cut: {plate} -> {plate2}");
}

/// Main Body, not grounded, with Body1 (x, y −50..50, z 0..20) and Extrude62, an untargeted cut
/// of a circle of radius 4 at x 30, 10 deep; then Other, created in the root and active.
fn untargeted_cut_in_main_body(s: &mut Session) {
    let mut run = |command: &str, params: Value| s.execute(command, &params).unwrap();
    run("component.create", json!({"name": "Main Body", "grounded": false}));
    run("sketch.create", json!({"plane": "XY"}));
    run("sketch.rectangle.two_point", json!({"p0": [-50, -50], "p1": [50, 50]}));
    run("sketch.finish", json!({}));
    run("solid.extrude", json!({"distance": "20 mm", "operation": "new", "body_name": "Body1"}));
    run("sketch.create", json!({"plane": {"origin": [0, 0, 20], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
    run("sketch.circle.center", json!({"center": [30, 0], "radius": 4}));
    run("sketch.finish", json!({}));
    run("solid.extrude", json!({"distance": "10 mm", "direction": "negative", "operation": "cut", "name": "Extrude62"}));
    run("component.activate", json!({"component": "root"}));
    run("component.create", json!({"name": "Other"}));
}

/// #19451: copies of an untargeted cut into the pattern's own component's body are checked where
/// they cut it: with the cut's part moved 200 mm along x, they miss Plate2 and say so.
#[test]
fn pattern_of_an_untargeted_cut_from_a_moved_part_says_its_copies_miss() {
    let mut s = crate::session();
    untargeted_cut_in_main_body(&mut s);
    let run = |s: &mut Session, command: &str, params: Value| s.execute(command, &params).unwrap();
    run(&mut s, "solid.box", json!({"corner": [-50, -50, 0], "length": 100, "width": 100, "height": 20, "operation": "new", "body_name": "Plate2"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Main Body:1", "translate": [200, 0, 0]}));
    let r = run(&mut s, "solid.pattern.circular", json!({"features": ["Extrude62"], "axis": "Z", "count": 10}));
    assert!(r["warning"].as_str().is_some_and(|w| w.contains("9 of 9 cut copies remove no material")), "{r}");
    assert!((volume(&s, "Plate2") - 200_000.0).abs() < 1e-6, "{}", volume(&s, "Plate2"));
}

/// #19451: copies of an untargeted cut that work on its own part's body read nothing that moves
/// with that part: driving a joint that turns it evaluates nothing again, as for a mirror (#14271).
#[test]
fn pattern_of_an_untargeted_cut_in_a_component_stays_while_a_joint_turns_it() {
    let mut s = crate::session();
    untargeted_cut_in_main_body(&mut s);
    let run = |s: &mut Session, command: &str, params: Value| s.execute(command, &params).unwrap();
    run(&mut s, "solid.pattern.circular", json!({"features": ["Extrude62"], "axis": "Z", "count": 10}));
    let pan = json!({"type": "revolute", "name": "Pan", "a": 0, "b": "Main Body", "at": {"occurrence": 0, "point": [0, 0, 0], "z": [0, 0, 1]}});
    run(&mut s, "joint.as_built", pan);
    for angle in [20, -35, 60] {
        run(&mut s, "joint.drive", json!({"joint": "Pan", "value": angle, "quiet": true}));
        assert_eq!(s.model.last_recomputed + s.model.last_restored, 0, "at {angle}°");
    }
}

/// #7317: a cut that opens on no face leaves a closed cavity and says so, with the void's volume.
/// A cut that opens on the outside, one that touches no material and a cup shelled on purpose
/// say nothing.
#[test]
fn cut_that_leaves_a_closed_cavity_says_so() {
    let plot = || {
        let mut s = crate::session();
        s.execute("solid.box", &json!({"corner": [-10, -20, 0], "length": 20, "width": 20, "height": 10, "operation": "new", "body_name": "Plot"}))
            .unwrap();
        s
    };
    let magnet = |height: f64| json!({"base": [0, -2.2, 5], "axis": [0, 1, 0], "radius": 3.1, "height": height, "operation": "cut", "targets": ["Plot"], "name": "Logement"});

    // Through the y = 0 face: one shell, nothing to say.
    let mut s = plot();
    let open = s.execute("solid.cylinder", &magnet(2.3)).unwrap();
    assert!(open["warning"].is_null(), "{open}");
    assert_eq!(s.model.state().body("Plot").map(|b| b.body.shell_count()), Some(1));

    // Shorter, it stops inside the body: a cavity of pi * 3.1² * 2.0 mm³, told in the reply and on the feature.
    let mut s = plot();
    let closed = s.execute("solid.cylinder", &magnet(2.0)).unwrap();
    assert_eq!(s.model.state().body("Plot").map(|b| b.body.shell_count()), Some(2));
    let note = closed["warning"].as_str().unwrap_or_default();
    assert!(note.contains("closed cavity") && note.contains("60.38"), "{closed}");
    assert_eq!(s.model.results.last().and_then(|r| r.warning.as_deref()), closed["warning"].as_str());

    // The same feature edited from the opening height to the closed one.
    let mut s = plot();
    s.execute("solid.cylinder", &magnet(2.3)).unwrap();
    s.execute("timeline.edit", &json!({"feature": "Logement", "set": {"height": "2.0"}})).unwrap();
    assert!(s.model.results.last().and_then(|r| r.warning.as_deref()).is_some_and(|w| w.contains("closed cavity")));

    // A cut that misses the body changes nothing and says nothing here.
    let mut s = plot();
    let away = s
        .execute(
            "solid.cylinder",
            &json!({"base": [0, 50, 5], "axis": [0, 1, 0], "radius": 3.1, "height": 2.0, "operation": "cut", "targets": ["Plot"]}),
        )
        .unwrap();
    assert!(!away["warning"].as_str().unwrap_or_default().contains("closed cavity"), "{away}");

    // A cup made by cutting from its top: open, no warning.
    let mut s = plot();
    let cup = s
        .execute("solid.box", &json!({"length": 16, "width": 16, "height": 10, "center": [0, -10, 6], "operation": "cut", "targets": ["Plot"]}))
        .unwrap();
    assert!(!cup["warning"].as_str().unwrap_or_default().contains("closed cavity"), "{cup}");

    // A Mirror or a Pattern of a closed cut beside the middle leaves a second cavity, and says so
    // as the cut does; a copy that opens on the outside says nothing.
    let side = |x: f64, height: f64| json!({"base": [x, -2.2, 5], "axis": [0, 1, 0], "radius": 3.1, "height": height, "operation": "cut", "targets": ["Plot"], "name": "Logement"});
    let copies = [
        ("solid.mirror", json!({"features": ["Logement"], "plane": {"origin": [0, 0, 0], "normal": [1, 0, 0]}})),
        ("solid.pattern.rectangular", json!({"features": ["Logement"], "dir1": [-1, 0, 0], "count1": 2, "spacing1": 8})),
    ];
    for (command, params) in &copies {
        let mut s = plot();
        s.execute("solid.cylinder", &side(4.0, 2.0)).unwrap();
        let copy = s.execute(command, params).unwrap();
        assert_eq!(s.model.state().body("Plot").map(|b| b.body.shell_count()), Some(3), "{command}");
        let note = copy["warning"].as_str().unwrap_or_default();
        assert!(note.contains("closed cavity inside `Plot`") && note.contains("60.38"), "{command}: {copy}");
        let mut s = plot();
        s.execute("solid.cylinder", &side(4.0, 2.3)).unwrap();
        let open = s.execute(command, params).unwrap();
        assert!(!open["warning"].as_str().unwrap_or_default().contains("closed cavity"), "{command}: {open}");
    }

    // A Combine that cuts with a 4 mm cube lying wholly inside the plot leaves a 64 mm³ cavity and
    // says so, and so does its Mirror; a cube that pokes out of the top face says nothing.
    let combine = |top: f64| {
        let mut s = plot();
        s.execute(
            "solid.box",
            &json!({"corner": [3, -12, top - 4.0], "length": 4, "width": 4, "height": 4, "operation": "new", "body_name": "Magnet"}),
        )
        .unwrap();
        let cut = s.execute("solid.combine", &json!({"target": "Plot", "tools": ["Magnet"], "operation": "cut"})).unwrap();
        (s, cut)
    };
    let (mut s, closed) = combine(7.0);
    assert_eq!(s.model.state().body("Plot").map(|b| b.body.shell_count()), Some(2));
    let note = closed["warning"].as_str().unwrap_or_default();
    assert!(note.contains("closed cavity inside `Plot`") && note.contains("64"), "{closed}");
    let copy = s.execute("solid.mirror", &json!({"features": ["Combine1"], "plane": {"origin": [0, 0, 0], "normal": [1, 0, 0]}})).unwrap();
    assert_eq!(s.model.state().body("Plot").map(|b| b.body.shell_count()), Some(3), "{copy}");
    assert!(copy["warning"].as_str().unwrap_or_default().contains("closed cavity inside `Plot`"), "{copy}");
    let (_, open) = combine(12.0);
    assert!(!open["warning"].as_str().unwrap_or_default().contains("closed cavity"), "{open}");
}

/// Issue #10: fuzzer seed 73. Extrude an arc-sided profile, fillet two top edges, then join a box.
/// The join's boolean union used to be refused by solidcore's boolean check as "Bad Gap:
/// Edge/Vertex gap across Edgeuse start larger than tol" (offset=7.7878382e-06,
/// tolerance=7.5978919e-06). Every failing seed of the boolean fuzzer is a reproducible bug,
/// fixed with a regression test that fails without the fix. Since the move to SMLib the fillet
/// before the join failed at its corner (Vertex Computation Failure): the two rounds' rails
/// cross twice on the back face and the solve took the far crossing (solidcore#3453, #24551).
#[test]
fn fuzz_seed_73_boolean_join_builds() {
    let s = replay(include_str!("../../../../examples/regressions/fuzz_seed_73_boolean_join.json"));
    let state = s.model.state();
    // Every step ran: every body is a sound solid, and the join produced one body.
    assert_eq!(state.bodies.len(), 1, "the join must leave one body: {:?}", state.bodies.iter().map(|b| &b.name).collect::<Vec<_>>());
    let b = &state.bodies[0];
    assert!(b.body.validity().is_empty(), "the joined body must be sound: {:?}", b.body.validity());
    let m = b.body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-5)).unwrap().measure();
    assert!(m.volume > 0.0, "the union must be a real solid: {}", m.volume);
    println!("#10 seed 73: joined body volume {volume:.2} mm³", volume = m.volume);
}

/// Issue #10: fuzzer seed 185. Box, join cylinder, cut cylinder, then rectangular pattern on the
/// cut cylinder. The pattern's boolean result was refused as "SMLib's result is not a closed
/// solid" (a pattern boolean result tolerance, topologically different from seed 73's "Bad Gap"
/// boolean tolerance issue). Every failing seed of the boolean fuzzer is a reproducible bug,
/// fixed with a regression test that fails without the fix.
#[test]
fn fuzz_seed_185_pattern_builds() {
    let s = replay(include_str!("../../../../examples/regressions/fuzz_seed_185_pattern.json"));
    let state = s.model.state();
    assert_eq!(state.bodies.len(), 1, "the pattern must leave one body: {:?}", state.bodies.iter().map(|b| &b.name).collect::<Vec<_>>());
    let b = &state.bodies[0];
    assert!(b.body.validity().is_empty(), "the pattern result must be sound: {:?}", b.body.validity());
    let m = b.body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-5)).unwrap().measure();
    assert!(m.volume > 0.0, "the pattern result must be a real solid: {}", m.volume);
    println!("#10 seed 185: pattern result volume {volume:.2} mm³", volume = m.volume);
}

/// Issue #10: fuzzer seed 141. A tube revolved from a 7.5..22.5 x 27.5 rectangle, cut by a
/// R10 sphere that touches the outer wall's seam at one point, (22.5, 0, -12.5). The sphere meets
/// the wall in a closed curve that reaches the wall's boundary only there, and its trace starts
/// there. That trace used to go round the curve until it stopped at 5,000 points (the kernel
/// test `a_closed_curve_touching_the_seam_is_traced_once_round`); now it closes on its start.
/// The cut keeps the shape it had: the seam split at the touch point and the curve one closed
/// edge from there, once round, on a curve that ends where the edge does.
#[test]
fn fuzz_seed_141_sphere_cut_curve_goes_round_once() {
    let s = replay(include_str!("../../../../examples/regressions/fuzz_seed_141_boolean_cut.json"));
    let state = s.model.state();
    assert_eq!(state.bodies.len(), 1, "the cut must leave one body: {:?}", state.bodies.iter().map(|b| &b.name).collect::<Vec<_>>());
    let b = &state.bodies[0];
    assert!(b.body.validity().is_empty(), "the cut body must be sound: {:?}", b.body.validity());
    let edges = b.body.edges(1e-3).unwrap();
    // the tube's 6 edges with the wall's seam split at the touch point, and the sphere's curve
    assert_eq!(edges.len(), 8, "the cut must add one edge and one vertex on the seam: {:?}", edges.iter().map(|e| e.length).collect::<Vec<_>>());
    let touch = Vec3::new(22.5, 0.0, -12.5);
    let at_touch = |p: Option<&Vec3>| p.is_some_and(|p| p.dist(touch) < 1e-6);
    let laps: Vec<_> = edges.iter().filter(|e| e.points.len() > 2 && at_touch(e.points.first()) && at_touch(e.points.last())).collect();
    let [lap] = laps.as_slice() else {
        panic!("the sphere's curve must be one closed edge from the seam point: {:?}", laps.iter().map(|e| (e.index, e.length)).collect::<Vec<_>>());
    };
    let rim = 2.0 * std::f64::consts::PI * 22.5;
    assert!(lap.length > 50.0 && lap.length < rim, "the closed edge must go round once: {} long", lap.length);
    let exact = b.body.edge_exact(lap.index).expect("the closed edge has a curve");
    // the parameter range of the curve the edge's interval is in, and its point count
    fn range(c: &solidcraft_kernel::api::record::brep::Curve) -> Option<(f64, f64, usize)> {
        use solidcraft_kernel::api::record::brep::Curve;
        match c {
            Curve::Spline { knots, points } => Some((*knots.first()?, *knots.last()?, points.len())),
            Curve::RationalSpline { knots, homogeneous } => Some((*knots.first()?, *knots.last()?, homogeneous.len())),
            Curve::Polyline { points } => Some((0.0, points.len().checked_sub(1)? as f64, points.len())),
            Curve::SurfaceIntersection { leader, .. } => range(leader),
            Curve::Line { .. } | Curve::Circle { .. } | Curve::Ellipse { .. } => None,
        }
    }
    let Some((c0, c1, count)) = range(exact.parameters()) else {
        panic!("the sphere's curve on the wall is a traced curve: {:?}", exact.curve);
    };
    let [t0, t1] = exact.interval;
    let near = |a: f64, b: f64| (a - b).abs() < 1e-9 * (1.0 + t1.abs());
    assert!(near(c0, t0) && near(c1, t1), "the curve must end where the closed edge does: curve {c0}..{c1}, edge {t0}..{t1}, {count} points");
}

/// Issue #10: fuzzer seed 178. Box, fillet, cut cylinder, cut box, shell, rectangular pattern,
/// then fillet. The final fillet was refused as "SMLib fillet: SMLib's check refuses the result:
/// Tolerance: Edge tolerance relative to brep tolerance (offset=0.083186985, tolerance=0.01)"
/// (a fillet result tolerance, topologically different from seed 73's "Bad Gap" boolean
/// tolerance issue). Every failing seed of the boolean fuzzer is a reproducible bug, fixed with a
/// regression test that fails without the fix.
#[test]
fn fuzz_seed_178_fillet_builds() {
    let s = replay(include_str!("../../../../examples/regressions/fuzz_seed_178_fillet.json"));
    let state = s.model.state();
    assert_eq!(state.bodies.len(), 1, "the fillet must leave one body: {:?}", state.bodies.iter().map(|b| &b.name).collect::<Vec<_>>());
    let b = &state.bodies[0];
    assert!(b.body.validity().is_empty(), "the filleted body must be sound: {:?}", b.body.validity());
    let m = b.body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-5)).unwrap().measure();
    assert!(m.volume > 0.0, "the fillet result must be a real solid: {}", m.volume);
    println!("#10 seed 178: filleted body volume {volume:.2} mm³", volume = m.volume);
}

/// A cut that leaves nothing of its target, although its tools could never cover it, is a failed
/// boolean, not an empty result (#15700). A loft with a box-shaped opening in each side, and a
/// box mirrored into the second opening with 0.2 mm of air all round: the box does not touch the
/// loft, yet the cut came back empty and deleted the loft without a word. Either the cut leaves
/// the loft as it was, or it is refused and the loft stays.
#[test]
fn cut_never_deletes_a_target_its_tools_cannot_cover() {
    let mut s = crate::session();
    let ring = json!([
        [0.0, 0.0],
        [10.0, 2.679],
        [17.321, 10.0],
        [20.0, 20.0],
        [17.321, 30.0],
        [10.0, 37.321],
        [0.0, 40.0],
        [-10.0, 37.321],
        [-17.321, 30.0],
        [-20.0, 20.0],
        [-17.321, 10.0],
        [-10.0, 2.679]
    ]);
    for (command, params) in [
        ("sketch.create", json!({"plane": "YZ", "offset": -30, "name": "Sec0"})),
        ("sketch.spline.fit_point", json!({"points": ring, "periodic": true})),
        ("sketch.finish", json!({})),
        ("sketch.create", json!({"plane": "YZ", "offset": 30, "name": "Sec1"})),
        ("sketch.spline.fit_point", json!({"points": ring, "periodic": true})),
        ("sketch.finish", json!({})),
        ("solid.loft", json!({"sections": [{"sketch": "Sec0"}, {"sketch": "Sec1"}], "body_name": "LoftBody", "operation": "new"})),
        ("solid.box", json!({"length": 15, "width": 20, "height": 8, "corner": [-25, 10, 16], "operation": "cut", "targets": ["LoftBody"]})),
        ("solid.box", json!({"length": 15, "width": 20, "height": 8, "corner": [10, 10, 16], "operation": "cut", "targets": ["LoftBody"]})),
        ("solid.box", json!({"length": 14.6, "width": 13, "height": 7.6, "corner": [-24.8, 12, 16.2], "body_name": "BoxA"})),
        ("solid.mirror", json!({"bodies": ["BoxA"], "plane": "YZ"})),
    ] {
        s.execute(command, &params).unwrap();
    }
    let faces = |s: &Session| s.model.state().body("LoftBody").map(|b| b.body.face_count());
    let (before, before_faces) = (volume(&s, "LoftBody"), faces(&s));
    assert!(before > 0.0 && before_faces.is_some(), "the loft must be built: {before} mm³");
    let cut = s.execute("solid.combine", &json!({"target": "LoftBody", "tools": ["BoxA (2)"], "operation": "cut", "keep_tools": true}));
    let after = volume(&s, "LoftBody");
    assert!(s.model.state().body("LoftBody").is_some(), "the cut deleted the loft: {cut:?}");
    assert!((after - before).abs() < 1e-6 * before, "the box does not touch the loft, yet its volume went from {before} to {after} mm³: {cut:?}");
    assert_eq!(faces(&s), before_faces, "{cut:?}");
    if let Err(e) = &cut {
        assert!(e.to_string().contains("the cut failed: it would remove all of `LoftBody`, which the tools do not cover"), "{e}");
    }
}

/// A slanted cut across a loft between two fit-point splines is made however unevenly the fit
/// points are spaced (#22319). The sections are one outline at two sizes: a fit-point spline over
/// a half circle of radius 20 (then 12, 30 mm up), closed by a line. The loft's side over the
/// spline is one face. With a fit point every 30 degrees the neighbouring chords are equal, and
/// the Extrude that cuts along the plane z = 15 + x / 2 was made. With fit points at 0, 20, 80,
/// 100, 160 and 180 degrees the chords differ by 2.88 times; each span was one unit of the
/// side's parameter, so the side's first derivative jumped where two spans met, and the cut was
/// refused by the kernel's check ("Bad CurveCusp"). Both are made now: what the cut leaves and
/// what an intersect with the same sketch keeps are the loft.
#[test]
fn a_slanted_cut_across_a_loft_between_unevenly_spaced_fit_point_splines_is_made() {
    let even = (
        json!([[20, 0], [17.320508076, 10], [10, 17.320508076], [0, 20], [-10, 17.320508076], [-17.320508076, 10], [-20, 0]]),
        json!([[12, 0], [10.392304845, 6], [6, 10.392304845], [0, 12], [-6, 10.392304845], [-10.392304845, 6], [-12, 0]]),
    );
    let uneven = (
        json!([
            [20, 0],
            [18.793852416, 6.840402867],
            [3.472963553, 19.69615506],
            [-3.472963553, 19.69615506],
            [-18.793852416, 6.840402867],
            [-20, 0]
        ]),
        json!([
            [12, 0],
            [11.276311449, 4.10424172],
            [2.083778132, 11.817693036],
            [-2.083778132, 11.817693036],
            [-11.276311449, 4.10424172],
            [-12, 0]
        ]),
    );
    for (name, (low, high)) in [("a point every 30 degrees", even), ("points at 0, 20, 80, 100, 160, 180 degrees", uneven)] {
        // The loft alone, then with the Extrude cutting or keeping what lies above the plane.
        let built = |operation: Option<&str>| -> Session {
            let mut s = crate::session();
            s.set_validation(solidcraft_kernel::Validation::EachStep);
            for (command, params) in [
                ("sketch.create", json!({"plane": "XY", "name": "Low"})),
                ("sketch.spline.fit_point", json!({"points": low.clone()})),
                ("sketch.line", json!({"points": [[-20, 0], [20, 0]]})),
                ("sketch.finish", json!({})),
                ("sketch.create", json!({"plane": "XY", "offset": 30, "name": "High"})),
                ("sketch.spline.fit_point", json!({"points": high.clone()})),
                ("sketch.line", json!({"points": [[-12, 0], [12, 0]]})),
                ("sketch.finish", json!({})),
                ("solid.loft", json!({"sections": [{"sketch": "Low"}, {"sketch": "High"}], "body_name": "Loft"})),
                ("sketch.create", json!({"plane": "XZ", "name": "Slant"})),
                ("sketch.line", json!({"points": [[-40, 5], [40, -35], [40, -60], [-40, -60], [-40, 5]]})),
                ("sketch.finish", json!({})),
            ] {
                s.execute(command, &params).unwrap_or_else(|e| panic!("{name}: {command}: {e}"));
            }
            if let Some(operation) = operation {
                let slanted = json!({"sketch": "Slant", "distance": 100, "direction": "symmetric", "operation": operation, "targets": ["Loft"]});
                s.execute("solid.extrude", &slanted).unwrap_or_else(|e| panic!("{name}: {operation}: {e}"));
            }
            s
        };
        let whole = built(None);
        // The side over the spline, the side on the line, and the two caps.
        assert_eq!(whole.model.state().body("Loft").map(|b| b.body.face_count()), Some(4), "{name}");
        let (cut, kept) = (built(Some("cut")), built(Some("intersect")));
        let state = cut.model.state();
        let body = state.body("Loft").unwrap_or_else(|| panic!("{name}: the cut left no body"));
        assert_eq!(body.body.shell_count(), 1, "{name}");
        assert!(body.body.validity().is_empty(), "{name}: {:?}", body.body.validity());
        let (all, below, over) = (volume(&whole, "Loft"), volume(&cut, "Loft"), volume(&kept, "Loft"));
        assert!(below > 0.0 && over > 0.0, "{name}: {below} and {over}");
        assert!((below + over - all).abs() < 1e-9 * all, "{name}: {below} + {over} against {all}");
    }
}

/// A cut still takes away a target that lies wholly inside its tools (#15700): a cube inside a
/// larger one, a cube cut by its exact copy, whose faces all coincide with the target's, and a
/// cube that only two tools together cover, each reaching past its middle.
#[test]
fn cut_removes_a_target_inside_its_tools() {
    let mut s = crate::session();
    for (command, params) in [
        ("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "operation": "new", "body_name": "Inner"})),
        ("solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [-5, -5, -5], "operation": "new", "body_name": "Outer"})),
        ("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [40, 0, 0], "operation": "new", "body_name": "Twin"})),
        ("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [40, 0, 0], "operation": "new", "body_name": "Copy"})),
        ("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [80, 0, 0], "operation": "new", "body_name": "Shared"})),
        ("solid.box", json!({"length": 11, "width": 20, "height": 20, "corner": [75, -5, -5], "operation": "new", "body_name": "Left"})),
        ("solid.box", json!({"length": 11, "width": 20, "height": 20, "corner": [84, -5, -5], "operation": "new", "body_name": "Right"})),
    ] {
        s.execute(command, &params).unwrap();
    }
    let cuts: [(&str, &[(&str, f64)]); 3] =
        [("Inner", &[("Outer", 8000.0)]), ("Twin", &[("Copy", 1000.0)]), ("Shared", &[("Left", 4400.0), ("Right", 4400.0)])];
    for (target, tools) in cuts {
        let names: Vec<&str> = tools.iter().map(|(n, _)| *n).collect();
        let cut = s.execute("solid.combine", &json!({"target": target, "tools": names, "operation": "cut", "keep_tools": true})).unwrap();
        assert_eq!(cut["removed_bodies"], json!([target]), "{cut}");
        assert!(s.model.state().body(target).is_none(), "{target} must be gone: {cut}");
        for (tool, kept) in tools {
            assert!((volume(&s, tool) - kept).abs() < 1e-6, "{tool} is kept as it was: {cut}");
        }
    }
}

/// #15727: a 2 mm cut up into the underside of a disc 1.5 thick with a 0.5 deep recess inside
/// r 12.3, from a rounded rectangle whose sketch plane is tilted 9e-12 off the underside, as a
/// sketch on a revolved body's face is. One rounded corner crosses the recess wall. The cut came
/// back empty and was refused as removing all of the body; it takes what the flat cut takes.
#[test]
fn cut_from_a_plane_a_hair_off_a_recessed_underside_keeps_the_body() {
    let cut = |tilt: f64| {
        let mut s = crate::session();
        for (command, params) in [
            ("solid.cylinder", json!({"center": [0, 0, 0], "radius": 17.3, "height": 1.5, "body_name": "Body1"})),
            ("solid.cylinder", json!({"center": [0, 0, 0], "radius": 12.3, "height": 0.5, "operation": "cut", "targets": ["Body1"]})),
            ("sketch.create", json!({"name": "C", "plane": {"origin": [0, 0, 0], "x_dir": [1.0, 0.0, tilt], "y_dir": [0, -1, 0]}})),
            ("sketch.rectangle.rounded", json!({"p0": [-7.9, -28.5], "p1": [7.9, -8.5], "radius": 1})),
            ("sketch.finish", json!({})),
        ] {
            s.execute(command, &params).unwrap();
        }
        let before = volume(&s, "Body1");
        let r = s.execute("solid.extrude", &json!({"sketch": "C", "distance": 2, "direction": "negative", "operation": "cut", "targets": ["Body1"]}));
        (s, before, r)
    };
    let (flat, before, r) = cut(0.0);
    r.unwrap();
    let want = volume(&flat, "Body1");
    assert!(want > 0.0 && want < before - 100.0, "the flat cut takes the notch: {before} -> {want} mm³");
    let (s, _, r) = cut(-8.95794308348415e-12);
    assert!(r.is_ok(), "{r:?}");
    let state = s.model.state();
    let names: Vec<&str> = state.bodies.iter().map(|b| b.name.as_str()).collect();
    assert_eq!(names, ["Body1"]);
    let body = &state.body("Body1").unwrap().body;
    assert!(body.validity().is_empty(), "{:?}", body.validity());
    let got = volume(&s, "Body1");
    assert!((got - want).abs() < 1e-6 * want, "the tilted cut leaves {got} mm³, the flat one {want}");
}

/// A long thin ellipse extruded off a flipped plane is a solid with positive volume. Its sketch
/// loop is one closed spline; the kernel took the region outside the body from a ray aimed at one
/// of its edges, which met the wall and the cap there but no edge, and classified the ray start
/// by the wall alone: the body came out inside out ("no mass"), and an intersect or a pattern
/// of it with this tool cut where it should have kept.
#[test]
fn a_long_thin_ellipse_extruded_from_a_flipped_plane_has_its_volume() {
    let mut s = crate::session();
    for (command, params) in [
        ("sketch.create", json!({"plane": "XZ", "flip": true})),
        ("sketch.ellipse", json!({"center": [0, 67.5], "major": [0, 135], "minor_radius": 5})),
        ("solid.extrude", json!({"distance": "-4 mm"})),
    ] {
        s.execute(command, &params).unwrap();
    }
    let want = std::f64::consts::PI * 67.5 * 5.0 * 4.0;
    let got = volume(&s, "Body1");
    assert!((got - want).abs() < 1e-3 * want, "volume {got}, an ellipse of semi-axes 67.5 and 5 over 4 mm is {want}");
}

/// #15913: eight fins thickened from a lofted blade surface and patterned round a hub's axis,
/// joined into the hub in one Combine. The fins' tips overlap in slivers at the axis, inside the
/// hub. The kernel's union paired fins with each other first and refused ("the union would delete
/// face 20"); the join now takes them into the hub one at a time, where each overlap lies inside.
#[test]
fn fins_meeting_at_the_axis_join_into_their_hub() {
    let s = replay(include_str!("../../../../examples/regressions/fins_joined_into_their_hub.json"));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let state = s.model.state();
    let names: Vec<&str> = state.bodies.iter().map(|b| b.name.as_str()).collect();
    assert_eq!(names, ["Body1", "Body2"], "the fins went into the hub; the blade surface stays");
    let hub = &state.body("Body1").unwrap().body;
    assert_eq!(hub.shell_count(), 1);
    assert!(hub.validity().is_empty(), "{:?}", hub.validity());
    // R10 x 10 hub (3141.59) and eight 278.10 fins, less what lies inside the hub and the tips'
    // overlaps.
    let v = volume(&s, "Body1");
    assert!((v - 4624.24).abs() < 0.05, "{v}");
}

/// #22146, second case: Pipe1, a 5 mm pipe along lines and arcs, and Pipe2 joined to it. Each pipe
/// builds alone with its volume (Pappus), and the join must give one valid body of both volumes:
/// the pipes touch without overlapping. The join failed SMLib's check on a torus face of Pipe1 read
/// back through the flat arrays ("SmSurfOfRevolution::Test #3 Midpoint").
#[test]
fn a_pipe_joined_to_a_pipe_of_lines_and_arcs_builds_one_body_of_both_volumes() {
    let s = replay(include_str!("../../../../examples/regressions/pipe_join_second_case.json"));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let state = s.model.state();
    let names: Vec<&str> = state.bodies.iter().map(|b| b.name.as_str()).collect();
    assert_eq!(names, ["Body1"], "Pipe2 joins Pipe1's body");
    let body = &state.body("Body1").unwrap().body;
    assert_eq!(body.shell_count(), 1);
    assert!(body.validity().is_empty(), "{:?}", body.validity());
    // Pipe1 10170.259935237927 and Pipe2 1002.8772940460799 mm^3, touching
    let want = 11173.137229284;
    let v = volume(&s, "Body1");
    assert!((v - want).abs() <= 1e-9 * want, "volume {v}, the two pipes' {want}");
}

/// #17004: a body whose 2 mm round has two pieces swept 0.45 degrees (plane-to-cone rounds kept as
/// surfaces of revolution) could not be read back into the kernel, so every later operation on it
/// failed with "an exact net's NURBS form is not a surface of revolution's parametrisation". The
/// design is #16948's; a 1 mm round on the cylinder's top rim, far from those pieces, now builds.
#[test]
fn a_body_with_round_pieces_swept_under_a_degree_takes_a_later_round() {
    use std::f64::consts::PI;
    let mut s = replay(include_str!("../../../../examples/regressions/round_pieces_swept_under_a_degree.json"));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let counts = |s: &Session| {
        let m = solidcraft_kernel::measure(&s.model.state().body("Body1").unwrap().body).unwrap();
        (m.merged.faces, m.merged.edges, m.merged.vertices)
    };
    assert_eq!(counts(&s), (17, 39, 24));
    let before = volume(&s, "Body1");
    s.execute("solid.fillet", &json!({"body": "Body1", "edges": [[0.0, 22.5, 30.0]], "radius": 1})).unwrap();
    let state = s.model.state();
    let body = &state.body("Body1").unwrap().body;
    assert_eq!(body.shell_count(), 1);
    assert!(body.validity().is_empty(), "{:?}", body.validity());
    // The rim, one circle with one vertex, becomes the round's face between two circles, with its
    // seam: one face, two edges (the second circle and the seam) and the second circle's vertex more.
    assert_eq!(counts(&s), (18, 41, 25));
    // Pappus: the round takes off the corner between a square and its 1 mm quarter circle,
    // r^2 (1 - pi/4), whose centroid lies r (10 - 3 pi) / (12 - 3 pi) in from each face, swept
    // round the rim of radius 22.5.
    let (r, rim) = (1.0, 22.5);
    let removed = 2.0 * PI * (rim - r * (10.0 - 3.0 * PI) / (12.0 - 3.0 * PI)) * r * r * (1.0 - PI / 4.0);
    let got = before - volume(&s, "Body1");
    assert!((got - removed).abs() < 1e-5, "removed {got} mm³, the rim's round takes {removed}");
}

/// #39126: a turned block away from the origin whose four uprights are rounded `r` and then its top
/// all round by `q`, a hair less. Each corner piece of the top's round turns about an axis it comes
/// within `r - q` of, where rounding turned the angles read off it, and the block was refused with
/// "an exact net's NURBS form is not a surface of revolution's parametrisation". 0.70.0 built them.
///
/// The top's round takes off the corner between a square and its quarter circle, `q² (1 - pi/4)`,
/// along the straight sides and, by Pappus, round the four corners at its centroid,
/// `q (10 - 3 pi) / (12 - 3 pi)` in from the side.
#[test]
fn a_top_round_a_hair_smaller_than_the_uprights_builds_away_from_the_origin() {
    use std::f64::consts::PI;
    for (at, size, axis, turn, uprights, top, r, q) in [
        (
            [-650.0, 195.0, 0.0],
            [17.279, 24.079, 30.1],
            [-1.0, -0.82, 0.35],
            165.3,
            [
                [-658.1108389046256, 193.1164526649656, -12.53670776958202],
                [-638.0661978608891, 187.57115847257108, -24.67179403823126],
                [-655.8859222857167, 209.79136474111357, -16.48143770858133],
                [-635.8412812419804, 204.24607054871905, -28.616523977230564],
            ],
            [-665.1092194997965, 199.57036136800522, -27.045780508663693],
            1.0,
            0.99995,
        ),
        (
            [0.0, 691.0, -158.404],
            [160.635, 170.45, 309.25],
            [0.02, -0.01, 0.51],
            30.0,
            [
                [-0.7036499121199975, 687.5656339460375, -3.8187463966612185],
                [-85.86437790277175, 835.1884268645044, -0.9267023005872836],
                [138.44337383977887, 767.7895298883903, -1.4030630939444464],
                [53.2826458491271, 915.4123228068574, 1.488981002129485],
            ],
            [68.16621205170944, 724.2432158632513, 151.97434885803597],
            10.323116,
            10.322280453292557,
        ),
        (
            [0.0, 439.0, 7.0],
            [63.046, 64.104, 120.685],
            [0.24, 0.45, -0.47],
            118.607399,
            [
                [13.446524682161375, 381.4303349716828, 19.08891842760842],
                [72.87028693039807, 390.64648340229917, -3.119231075893259],
                [-5.5755592552933475, 364.8548437257902, -38.68833945673363],
                [53.84820299294335, 374.07099215640665, -60.89648896023532],
            ],
            [17.382007395595387, 315.5729243204193, 2.2892079130458143],
            5.651,
            5.65,
        ),
    ] {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"corner": at, "length": size[0], "width": size[1], "height": size[2], "body_name": "A"})).unwrap();
        s.execute("solid.move", &json!({"bodies": ["A"], "origin": at, "axis": axis, "angle": format!("{turn} deg")})).unwrap();
        s.execute("solid.fillet", &json!({"body": "A", "edges": uprights, "radius": r})).unwrap();
        s.execute("solid.fillet", &json!({"body": "A", "edges": [top], "radius": q, "tangent_chain": true})).unwrap_or_else(|e| panic!("{r}: {e}"));
        let section = q * q * (1.0 - PI / 4.0);
        let round = 2.0 * (size[0] + size[1]) - 8.0 * r + 2.0 * PI * (r - q * (10.0 - 3.0 * PI) / (12.0 - 3.0 * PI));
        let want = size[2] * (size[0] * size[1] - (4.0 - PI) * r * r) - section * round;
        let got = volume(&s, "A");
        assert!((got - want).abs() < 1e-10 * want, "{r}: {got} against {want}");
        let state = s.model.state();
        assert!(state.body("A").unwrap().body.validity().is_empty(), "{r}");
    }
}

/// #15603: a circle (R 55) with a handle, extruded 16 mm. The concave arc (R 49) from the handle's
/// top meets the circle at a 6° bend, not tangentially, and the two circles cross again 5.5 mm on.
/// The 2 mm fillet of the arc and the handle's top was refused (status 1001): the kernel ran the
/// round on past the bend to end it on the circle's wall, where the sliver of the disc between
/// the two crossings stands across it. The round now ends at the bend, on a face square to the
/// arc. It takes its section, (1 - pi/4) r^2, along exactly the two edges: straight along the
/// handle and, by Pappus, round the arc's centre at the section's centroid (outside the arc).
#[test]
fn a_fillet_of_a_tangent_chain_ends_at_a_slight_bend() {
    let script = include_str!("../../../../examples/regressions/fillet_ending_at_a_slight_bend.json");
    let s = replay(script);
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let state = s.model.state();
    let body = &state.body("Body2").unwrap().body;
    assert_eq!(body.shell_count(), 1);
    assert!(body.validity().is_empty(), "{:?}", body.validity());
    let mut before: Value = serde_json::from_str(script).unwrap();
    before["commands"].as_array_mut().unwrap().pop();
    let removed = volume(&replay(&before.to_string()), "Body2") - volume(&s, "Body2");
    // the sketch's points: the arc's centre and its ends (the bend last), the handle's far end
    let centre = [63.456_646_255_239_15_f64, 82.214_682_667_011_74];
    let (arc_start, bend) = ([74.971_633_941_353_83_f64, 34.586_906_542_268_86], [35.728_226_336_305_426_f64, 41.814_995_430_607_56]);
    let handle_end = [156.619_250_155_198_76_f64, 54.326_885_432_751_18];
    let about = |p: [f64; 2]| (p[1] - centre[1]).det_atan2(p[0] - centre[0]);
    let (sweep, handle) = (about(arc_start) - about(bend), (handle_end[0] - arc_start[0]).det_hypot(handle_end[1] - arc_start[1]));
    let r = 2.0_f64;
    let (area, c) = ((1.0 - std::f64::consts::FRAC_PI_4) * r * r, r * (10.0 - 3.0 * std::f64::consts::PI) / (3.0 * (4.0 - std::f64::consts::PI)));
    let want = area * (sweep * (49.0 + c) + handle);
    assert!((removed - want).abs() < 1e-4, "removed {removed}, expected {want}");
}

/// #17356: the 2 mm fillet of the outer top edges, after the inner top edges were rounded, was
/// refused as cutting the part in pieces. The ray classifying a point beside the new round crosses
/// the inner round's face twice within one leaf of its search tree, and only the far crossing was found.
#[test]
fn outer_top_fillet_after_the_inner_round_builds_one_closed_body() {
    let s = replay(include_str!("../../../../examples/regressions/fillet_outer_top_after_inner_round.json"));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let state = s.model.state();
    assert_eq!(state.bodies.len(), 1);
    let body = &state.body("Body1").unwrap().body;
    assert_eq!(body.shell_count(), 1);
    assert!(body.validity().is_empty(), "{:?}", body.validity());
    // a recorded volume: the rim is seven tapered lobes, and its round has no closed form
    let (got, want) = (volume(&s, "Body1"), 323_074.223_6);
    assert!((got - want).abs() < 1e-6 * want, "volume {got}, want {want}");
}

/// #39425: a chamfer up each of the seven creases between the lobes of the same part. The crease
/// runs on between the two rounds of the rim, which end level in the top face: the faces are
/// tangent there, and no setback has an offset. Whether the angle came out as 180 degrees or a
/// rounding less decided how the chamfer was built, and one of the seven was refused at every
/// size from 0.001 mm on, with "the largest distance that fits is 0.0005 mm": one in 0.73.0, its
/// neighbour across the part once the rounds' last digits changed (#40230).
#[test]
fn each_crease_between_the_lobes_takes_a_chamfer() {
    // The creases by hand, from the sketch: neighbouring lobes are cones of 7 degrees about
    // centres 2 h apart, of radius r0 at the bottom. A crease lies on the middle plane between
    // two, at sqrt(r^2 - h^2) from the line of their centres.
    let slope = 7_f64.to_radians().det_tan();
    let (r0, h) = (27.950_849_719_f64, 12.127_419_187_f64);
    let crease = |z: f64| {
        let r = r0 + z * slope;
        (r, (r * r - h * h).sqrt())
    };
    // A chamfer of d fills d^2 / 2 sin w across the crease, w the angle between the walls
    // there. It is summed over the walls, up to where the 2 mm rounds begin.
    let filled = |d: f64| {
        let steps = 400_u32;
        let dz = 98.0 / f64::from(steps);
        (0..steps)
            .map(|i| {
                let (r, y) = crease((f64::from(i) + 0.5) * dz);
                let cos_turn = ((y * y - h * h) / (r * r) + slope * slope) / (1.0 + slope * slope);
                let rise = slope * r / y;
                0.5 * d * d * (1.0 - cos_turn * cos_turn).sqrt() * (1.0 + rise * rise).sqrt() * dz
            })
            .sum::<f64>()
    };
    let centers = [
        [25.0, 12.5],
        [5.814_351_515_617_966, 27.339_409_584_934_916],
        [-17.749_622_251_180_654, 21.591_686_130_091_66],
        [-27.947_768_436_529_955, -0.415_017_370_841_283_65],
        [-17.100_674_958_591_004, -22.109_204_326_719_187],
        [6.623_575_553_364_954_5, -27.154_709_478_999_514],
        [25.360_138_577_318_708, -11.752_164_538_466_58],
    ];
    let mut s = replay(include_str!("../../../../examples/regressions/fillet_outer_top_after_inner_round.json"));
    let before = volume(&s, "Body1");
    let mut chamfer = |lobe: usize, d: f64| {
        let ([ax, ay], [bx, by]) = (centers[lobe], centers[(lobe + 1) % centers.len()]);
        let (mx, my) = ((ax + bx) / 2.0, (ay + by) / 2.0);
        // away from the part's axis, square to the line between the centres
        let (dx, dy) = ((by - ay) / (2.0 * h), (ax - bx) / (2.0 * h));
        let out = crease(48.0).1.copysign(mx * dx + my * dy);
        let pick = json!([mx + out * dx, my + out * dy, 48.0]);
        s.execute("solid.chamfer", &json!({"body": "Body1", "edges": [pick], "distance": d})).unwrap_or_else(|e| panic!("lobe {lobe}, {d} mm: {e}"));
        let validity = s.model.state().body("Body1").unwrap().body.validity();
        assert!(validity.is_empty(), "lobe {lobe}, {d} mm: {validity:?}");
        let got = volume(&s, "Body1");
        s.execute("edit.undo", &json!({})).unwrap();
        got
    };
    // every crease, at the size the action matrix tries
    let all: Vec<f64> = (0..centers.len()).map(|lobe| chamfer(lobe, 0.346)).collect();
    for (lobe, got) in all.iter().enumerate() {
        // the piece between the rounds is not in the hand volume: 2 of the 100 mm
        let (added, by_hand) = (got - before, filled(0.346));
        assert!((added - by_hand).abs() < 0.03 * by_hand, "lobe {lobe}: {added}, by hand {by_hand}");
        // the seven are one shape turned
        assert!((got - all[0]).abs() < 1e-6, "lobe {lobe}: {got}, the first {}", all[0]);
    }
    // the two that were refused, at each size 0.73.0 builds on the others
    for lobe in [0, 5] {
        for d in [0.0005, 0.001, 0.01, 0.05, 0.1, 0.2, 0.3, 0.5, 1.0] {
            let (added, by_hand) = (chamfer(lobe, d) - before, filled(d));
            // the smallest add less than the volume's own rounding
            let room = 0.03 * by_hand + 1e-5;
            assert!((added - by_hand).abs() < room, "lobe {lobe}, {d} mm: {added}, by hand {by_hand}");
        }
    }
}

/// #39425: six lobes that widen by 1 degree, their top edges rounded 2.389, and a chamfer of 0.1195
/// up the crease between two of the rounds. 0.73.0 and 0.74.0 build it. It was refused ("the largest
/// distance that fits is 0.1173 mm") while a wall was read from beside the round instead of from its
/// apex: the rounds differed in their last digits only, but the crease between them was traced with other
/// stations. A wall of a real taper is read from its apex.
#[test]
fn a_chamfer_between_two_rounds_of_a_tapered_part_builds_as_before() {
    let lobes = [
        ([18.535012836163492, -69.06834690303788], [41.57711477637032, -56.94228047728713]),
        ([41.78572510513953, -30.905068058993685], [42.80529450256521, -4.886989209308467]),
        ([20.360712268976027, 8.312278844044215], [-1.6618202738050927, 22.204291267978668]),
        ([-24.315012836163454, 9.3663469030379], [-47.3571147763703, -2.7597195227128566]),
        ([-47.56572510513953, -28.79693194100631], [-48.58529450256521, -54.815010790691524]),
        ([-26.14071226897603, -68.01427884404421], [-4.118179726194885, -81.90629126797865]),
    ];
    let height = 37.45324522268399;
    let mut s = Session::default();
    let mut run = |command: &str, params: Value| s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"));
    run("sketch.create", json!({"plane": "XY", "name": "S"}));
    for (i, (start, through)) in lobes.iter().enumerate() {
        let end = lobes[(i + 1) % lobes.len()].0;
        run("sketch.arc.three_point", json!({"start": start, "through": through, "end": end}));
    }
    run("sketch.finish", json!({}));
    run("solid.extrude", json!({"sketch": "S", "distance": height, "taper": "1 deg", "operation": "new", "body_name": "Body1"}));
    // the middles of the six top edges
    let rim = [
        [43.37901012744491, -4.573559933795627, height],
        [-1.6464001762491152, 22.857858211428972, height],
        [-47.91541030369402, -2.419581854775398, height],
        [-49.15901012744489, -55.12844006620435, height],
        [-4.133599823750876, -82.5598582114289, height],
        [42.135410303694044, -57.282418145224575, height],
    ];
    run("solid.fillet", json!({"edges": rim, "radius": 2.389}));
    let before = volume(&s, "Body1");
    let pick = json!([20.26646292216093, 8.157579750882519, 36.81682057736754]);
    let chamfer = json!({"body": "Body1", "edges": [pick], "tangent_chain": false, "distance": 0.1195});
    s.execute("solid.chamfer", &chamfer).unwrap();
    let validity = s.model.state().body("Body1").unwrap().body.validity();
    assert!(validity.is_empty(), "{validity:?}");
    // By hand: the crease of two tori (circle radius 23.58, tube 2.389, centres 26.71 apart) is 4.161
    // long, its walls 2.061 rad apart at the foot, 2.405 in the middle and pi at the top. One offset,
    // the middle's, gives a triangle at each point of it, 0.02577 mm³ in all; below the foot the
    // chamfer runs out of the walls within 0.605 mm, about a pyramid of 0.00306 mm³.
    let (added, by_hand) = (volume(&s, "Body1") - before, 0.028_83);
    assert!((added - by_hand).abs() < 0.05 * by_hand, "{added}, by hand {by_hand}");
}

/// A section of #15701: an arch (a seven-point fit spline) on the plane x = `x`, offset 1 mm to
/// the side of `inside` with `chain: false`, which gives a fit spline of 97 points (the small arch)
/// or 193 (the large ones), and closed with two short lines between the ends. `last` is the
/// offset's last point.
/// An arch closed by its 1 mm offset toward `inside`, as #15701's scripts drew it. The offset is
/// given as the spline through the nodes that script's Offset made, `divisions` uniform spans of
/// each piece of the arch at the exact 1 mm normal (16 for the small arch, 97 nodes; 32 for the
/// large ones, 193): the sections the loft was reported on, whatever node count Offset picks now.
fn offset_arch(name: &str, x: f64, arch: Value, inside: Value, divisions: usize) -> [(&'static str, Value); 6] {
    use cad_values::Vec2;
    let mut sketch = solidcraft_sketch::Sketch::new();
    let points: Vec<usize> =
        arch.as_array().unwrap().iter().map(|p| sketch.add_point(Vec2::new(p[0].as_f64().unwrap(), p[1].as_f64().unwrap()), None).unwrap()).collect();
    let spline = solidcraft_sketch::CurveKind::Spline { pts: points, control: false, degree: 3, periodic: false, nurbs: None, handles: Vec::new() };
    let source = sketch.add_curve(spline, None).unwrap();
    let pieces = sketch.exact_segs(source).unwrap();
    let inside = Vec2::new(inside[0].as_f64().unwrap(), inside[1].as_f64().unwrap());
    let normal_point = |seg: &cad_values::Seg2, t: f64, d: f64| seg.point_at(t) + seg.derivative(t).normalized().unwrap().perp() * d;
    // The side `inside` lies on, as Offset's `side` picks it: nearer the offset crown.
    let crown = &pieces[pieces.len() / 2];
    let d = if normal_point(crown, 0.0, 1.0).dist(inside) < normal_point(crown, 0.0, -1.0).dist(inside) { 1.0 } else { -1.0 };
    let mut nodes = vec![normal_point(&pieces[0], 0.0, d)];
    for piece in &pieces {
        for i in 1..=divisions {
            nodes.push(normal_point(piece, i as f64 / divisions as f64, d));
        }
    }
    let nodes: Vec<[f64; 2]> = nodes.iter().map(|p| [p.x, p.y]).collect();
    let count = arch.as_array().unwrap().len();
    let (first, last) = (format!("p{}", count + 1), format!("p{}", count + nodes.len()));
    [
        ("sketch.create", json!({"plane": "YZ", "offset": x, "name": name})),
        ("sketch.spline.fit_point", json!({"points": arch})),
        ("sketch.spline.fit_point", json!({"points": nodes})),
        ("sketch.line", json!({"points": ["p1", first]})),
        ("sketch.line", json!({"points": [format!("p{count}"), last]})),
        ("sketch.finish", json!({})),
    ]
}

#[cfg(feature = "solidcore")]
/// #15701: arches offset to 97 points lofted to arches offset to 193. The loft split the small
/// section to 200 segments and paired the vertices in turn from the start that lined up best: the
/// small arch started near its crown, the large ones at a foot, so the side faces ran through each
/// other and the loft passed through itself. A cut across its legs then lost its edges on the
/// crossing faces: it removed 33 mm³ of the legs and reported success, and a box below z = -10 on
/// the two-section loft was refused ("no radial sector of the edge takes the new edge use"). The
/// sections are now matched corner to corner (#16943): each foot of the small arch, the outer and
/// the offset one, runs straight to the same foot of the next arch, and each cut takes everything
/// under it. What it leaves plus what an intersect with the same tool keeps (the two legs) is the
/// loft. Each section is four drawn curves (the arch, a short line, the offset arch, a short
/// line) meeting at corners, each one curve for the loft (#17014): four walls and two caps, 12
/// edges and 8 vertices, whatever the arches' spans (it was a wall per matched span: 182 faces
/// for three sections, 104 for two). The volumes are checked by their own relations (cut plus
/// legs is the loft, the two legs are equal), and the box's cut by the box's top, z = -10.
#[test]
fn a_loft_of_arches_offset_to_97_and_193_points_runs_foot_to_foot_and_cuts_its_legs() {
    use cad_values::Vec3;
    let small = offset_arch("Q1", 1.0, json!([[-10, -18], [-9, -12], [-6, -6], [0, -4], [6, -6], [9, -12], [10, -18]]), json!([0, -12]), 16);
    let high = offset_arch("Q2", 80.0, json!([[-60, -18], [-58, 0], [-45, 18], [0, 28], [45, 18], [58, 0], [60, -18]]), json!([0, 0]), 32);
    let low = offset_arch("Q3", 196.0, json!([[-50, -18], [-49, -8], [-38, 4], [0, 10], [38, 4], [49, -8], [50, -18]]), json!([0, -5]), 32);
    let trim = [
        ("sketch.create", json!({"plane": "XZ", "name": "RimTrim"})),
        ("sketch.spline.fit_point", json!({"points": [[-5, 15.5], [45, 8], [90, 3], [140, 8], [200, 15.5]]})),
        ("sketch.line", json!({"points": [[200, 15.5], [210, 15.5], [210, 30], [-10, 30], [-10, 15.5], [-5, 15.5]]})),
        ("sketch.finish", json!({})),
    ];
    let three = json!({"sections": [{"sketch": "Q1"}, {"sketch": "Q2"}, {"sketch": "Q3"}], "body_name": "Loft"});
    let two = json!({"sections": [{"sketch": "Q1"}, {"sketch": "Q2"}], "body_name": "Loft"});
    let leg_trim: fn(&str) -> Value =
        |op| json!({"sketch": "RimTrim", "distance": 200, "direction": "symmetric", "operation": op, "targets": ["Loft"]});
    let leg_box: fn(&str) -> Value =
        |op| json!({"length": 300, "width": 200, "height": 20, "corner": [-50, -100, -30], "operation": op, "targets": ["Loft"]});
    // The issue's two scripts: the steps before the loft, the loft, its far section's plane and the
    // outer foot there, the cut, and the expected results (the loft's volume and counts, the cut's,
    // the lowest z the cut leaves, and each leg an intersect keeps).
    let three_sections: Vec<(&str, Value)> = small.iter().chain(&high).chain(&low).chain(&trim).cloned().collect();
    let two_sections: Vec<(&str, Value)> = small.iter().chain(&high).cloned().collect();
    let cases = [
        ("A", three_sections, three, (196.0, 50.0), ("solid.extrude", leg_trim), None),
        ("B", two_sections, two, (80.0, 60.0), ("solid.box", leg_box), Some(-10.0)),
    ];
    for (case, steps, loft, (far, far_foot), (tool, params), floor) in cases {
        let lofted = || {
            let mut s = crate::session();
            for (command, p) in steps.iter().cloned().chain([("solid.loft", loft.clone())]) {
                s.execute(command, &p).unwrap_or_else(|e| panic!("{case} {command}: {e}"));
            }
            s
        };
        let measure = |b: &solidcraft_kernel::Body, what: &str| solidcraft_kernel::measure(b).unwrap_or_else(|e| panic!("{case} {what}: {e}"));
        // The bodies the tool leaves with `op`: each one's validity and measure.
        let after = |op: &str| {
            let mut s = lofted();
            s.execute(tool, &params(op)).unwrap_or_else(|e| panic!("{case} {op}: {e}"));
            s.model.state().bodies.iter().map(|b| (b.body.validity(), measure(&b.body, op))).collect::<Vec<_>>()
        };
        let s = lofted();
        let state = s.model.state();
        let body = &state.body("Loft").unwrap_or_else(|| panic!("{case}: no loft")).body;
        let m = measure(body, "loft");
        assert!(body.validity().is_empty() && m.shells == 1, "{case}: {:?}", body.validity());
        // Each foot of the small arch joins the same foot of the far one: the outer foot, and the
        // offset's end the short line runs to from it.
        let r = body.record();
        let point = |k: u32| Vec3::from(r.vertices[k as usize].point);
        let ends: Vec<(Vec3, Vec3)> = r.edges.iter().map(|e| (point(e.vertices[0]), point(e.vertices[1]))).collect();
        let joined = |p: Vec3, plane: f64| -> Vec<Vec3> {
            let others = ends.iter().filter_map(|&(a, b)| {
                if a.dist(p) < 1e-7 {
                    Some(b)
                } else if b.dist(p) < 1e-7 {
                    Some(a)
                } else {
                    None
                }
            });
            // In the section's own plane, only the short line (1 mm): the loft's next vertex along
            // the arch is farther away.
            let in_plane = (plane - p.x).abs() < 1e-7;
            others.filter(|q| (q.x - plane).abs() < 1e-7 && (!in_plane || q.dist(p) < 1.5)).collect()
        };
        for side in [-1.0, 1.0] {
            let (foot, its) = (Vec3::new(1.0, 10.0 * side, -18.0), Vec3::new(far, far_foot * side, -18.0));
            assert_eq!(joined(foot, far), [its], "{case}: the outer foot at y = {}", foot.y);
            let (inner, its_inner) = (joined(foot, 1.0), joined(its, far));
            assert!(inner.len() == 1 && its_inner.len() == 1, "{case}: {inner:?} {its_inner:?}");
            assert_eq!(joined(inner[0], far), its_inner, "{case}: the offset's foot at y = {}", inner[0].y);
        }
        assert_eq!((m.faces, m.edges, m.vertices), (6, 12, 8), "{case}: loft");
        let cut = after("cut");
        let [(validity, left)] = cut.as_slice() else { panic!("{case}: one body after the cut, not {}", cut.len()) };
        assert!(validity.is_empty() && left.shells == 1, "{case}: {validity:?}");
        if let Some(floor) = floor {
            assert!((left.bbox.min.z - floor).abs() < 1e-4, "{case}: lowest z {}", left.bbox.min.z);
        }
        let kept = after("intersect");
        assert_eq!(kept.len(), 2, "{case}: the two legs");
        for (validity, leg) in &kept {
            assert!(validity.is_empty() && leg.shells == 1, "{case}: {validity:?}");
        }
        // The arches are symmetric in y = 0: so are the two legs.
        assert!((kept[0].1.volume - kept[1].1.volume).abs() < 1e-6 * kept[0].1.volume, "{case}: legs {} and {}", kept[0].1.volume, kept[1].1.volume);
        let legs: f64 = kept.iter().map(|(_, k)| k.volume).sum();
        assert!((left.volume + legs - m.volume).abs() < 1e-6 * m.volume, "{case}: {} + {legs} vs {}", left.volume, m.volume);
    }
}

/// #42828 is about a step at a bend, where one wall ends below the other. Two walls trimmed by one
/// sloping plane each, equally high at a bend of 0.42 degrees, are no step: their rims cross a few
/// micrometres off the corner, and a side begun there lay almost on another one ("Face has partially
/// Coincident Edges"). A wall holds the sheet's area by the thickness, less the mitre on the inside
/// and more by it on the outside; what the slope changes in the mitre is below 1e-4.
#[test]
fn walls_equally_high_at_a_gentle_bend_with_rising_rims_thicken() {
    // the first wall's length, the second one's end, the height at the bend, the slope, the thickness
    for (first, end, height, slope, thickness, symmetric) in [
        (26.34, [72.498_759_812_996_84, 0.338_367_442_388_700_4], 13.59, 0.1016, -2.32, false),
        (26.34, [72.498_759_812_996_84, 0.338_367_442_388_700_4], 13.59, 0.1016, 2.32, true),
        (58.12, [117.078_415_913_654_54, -0.432_195_502_669_795_84], 15.69, 0.1322, 0.99, false),
        (46.25, [63.989_523_377_005_284, -0.130_039_827_295_830_7], 18.96, 0.1, 1.7, false),
    ] {
        let (dx, dy): (f64, f64) = (end[0] - first, end[1]);
        let second = (dx * dx + dy * dy).sqrt();
        let mut s = crate::session();
        for (name, points, rise, middle) in [
            ("A", json!([[0, 0], [first, 0]]), [-slope, 0.0], [first / 2.0, 0.0, 1.0]),
            ("B", json!([[first, 0], end]), [slope * dx / second, slope * dy / second], [first + dx / 2.0, dy / 2.0, 1.0]),
        ] {
            for (command, params) in [
                ("sketch.create", json!({"plane": "XY", "name": name})),
                ("sketch.line", json!({"points": points})),
                ("sketch.finish", json!({})),
                ("surface.extrude", json!({"sketch": name, "curves": ["l1"], "distance": 60, "body_name": name})),
                ("surface.trim", json!({"body": name, "plane": {"origin": [first, 0, height], "normal": [-rise[0], -rise[1], 1]}, "keep": [middle]})),
            ] {
                s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"));
            }
        }
        let what = format!("{first} by {height}, {thickness}, symmetric: {symmetric}");
        s.execute("surface.stitch", &json!({"bodies": ["A", "B"], "allow_open": true, "body_name": "Z"})).unwrap();
        s.execute("surface.thicken", &json!({"bodies": ["Z"], "thickness": thickness, "symmetric": symmetric, "body_name": "T"}))
            .unwrap_or_else(|e| panic!("{what}: {e}"));
        let area = height * (first + second) + 0.5 * slope * (first * first + second * second);
        let thick = f64::abs(thickness);
        // (each of these goes to the inside; half to either side has no mitre left over)
        let mitre = if symmetric { 0.0 } else { thick * thick * f64::abs(dy) / (second + dx) * height };
        let (got, want) = (volume(&s, "T"), area * thick - mitre);
        assert!((got - want).abs() < 1e-4, "{what}: {got}, not {want}");
    }
}

/// Two hollowed twisted vanes crossing at right angles join into one valid body. Each vane is a
/// 3 mm thickened ruled loft between two 40 mm lines a quarter turn apart, 50 mm apart in z,
/// shelled 3 mm with both broad faces removed; the second is the first turned a quarter turn
/// about z. The join itself builds, but SMLib's final check refuses it for tight-curvature
/// warnings on the intersection curves (Bad CurveCusp, Bad CurveKink)
/// ([T-69](https://tickets.solidcraft.io/t/69), #14150).
#[test]
fn crossed_hollow_twisted_vanes_join() {
    let mut s = crate::session();
    for (command, params) in [
        ("sketch.create", json!({"plane": "XY", "name": "Low"})),
        ("sketch.line", json!({"points": [[20, 0], [-20, 0]]})),
        ("sketch.finish", json!({})),
        ("sketch.create", json!({"plane": {"origin": [0, 0, 50], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "High"})),
        ("sketch.line", json!({"points": [[0, 20], [0, -20]]})),
        ("sketch.finish", json!({})),
        ("surface.loft", json!({"sections": [{"sketch": "Low", "curves": ["l1"]}, {"sketch": "High", "curves": ["l1"]}]})),
        ("surface.thicken", json!({"bodies": ["Body1"], "thickness": "3 mm", "symmetric": true, "body_name": "Vane"})),
        ("solid.move", json!({"bodies": ["Vane"], "angle": "90 deg", "origin": [0, 0, 25], "copy": true})),
        ("solid.shell", json!({"body": "Vane (2)", "faces": ["F3:side:l1@F5.1", "F4:inner(F3:side:l1)@F5.1"], "thickness": "3 mm"})),
        ("solid.shell", json!({"body": "Vane", "faces": ["F4:inner(F3:side:l1)", "F3:side:l1"], "thickness": "3 mm"})),
    ] {
        s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"));
    }
    let (a, b) = (volume(&s, "Vane"), volume(&s, "Vane (2)"));
    assert!(a > 0.0 && (a - b).abs() < 1e-6 * a, "{a} vs {b}");
    s.execute("solid.combine", &json!({"target": "Vane", "tools": ["Vane (2)"], "operation": "join"})).unwrap();
    let state = s.model.state();
    let joined = state.body("Vane").unwrap();
    assert!(joined.body.validity().is_empty(), "{:?}", joined.body.validity());
    assert!(state.body("Vane (2)").is_none());
    // The two cross near the z axis, so the union is more than either and less than both.
    let v = volume(&s, "Vane");
    assert!(v > a && v < a + b, "{v} vs {a} + {b}");
}

/// #19957: a 2 mm thickened ruled loft between a 100 mm line along x at z = 0 and one along y at
/// z = 100, joined with its copy turned a quarter turn about the z axis. The loft is the saddle
/// x = (1 - t) w, y = t w, z = 100 t, so each end face of a strip is a saddle too: z = -xy/100 for
/// the strip, z = xy/100 for its turned copy at the bottom. Those two cross along the x and y axes
/// and touch at the origin, where both have zero normal curvature along x and y; the coincidence
/// check took them for one surface, the end faces were never intersected and the join was
/// refused with the loop left open. Expected values: each strip is the offset of the saddle by
/// ±1 mm along its normal, whose volume, integrated numerically (Gauss-Legendre over w, t and
/// the offset), is 17215.0799 mm³; their common part, integrated in the first strip's
/// coordinates (Gauss-Kronrod, estimated error 3e-6 mm³), is 400.0143 mm³. The same integration
/// gives 400.0753 mm³ at 89°, where the kernel already built 400.0752.
#[test]
fn a_twisted_strip_joins_its_quarter_turned_copy() {
    let strips = |s: &mut Session| {
        for (command, params) in [
            ("sketch.create", json!({"plane": "XY", "name": "Low"})),
            ("sketch.line", json!({"points": [[50, 0], [-50, 0]]})),
            ("sketch.finish", json!({})),
            ("sketch.create", json!({"plane": {"origin": [0, 0, 100], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "High"})),
            ("sketch.line", json!({"points": [[0, 50], [0, -50]]})),
            ("sketch.finish", json!({})),
            ("surface.loft", json!({"sections": [{"sketch": "Low", "curves": ["l1"]}, {"sketch": "High", "curves": ["l1"]}]})),
            ("surface.thicken", json!({"bodies": ["Body1"], "thickness": "2 mm", "symmetric": true, "body_name": "Strip"})),
            ("solid.move", json!({"bodies": ["Strip"], "angle": "-90 deg", "origin": [0, 0, 50], "copy": true})),
        ] {
            s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"));
        }
    };
    let combined = |operation: &str| {
        let mut s = crate::session();
        strips(&mut s);
        let (a, b) = (volume(&s, "Strip"), volume(&s, "Strip (2)"));
        assert!((a - 17215.0799).abs() < 1e-6 * a && (a - b).abs() < 1e-6 * a, "{a} vs {b}");
        s.execute("solid.combine", &json!({"target": "Strip", "tools": ["Strip (2)"], "operation": operation}))
            .unwrap_or_else(|e| panic!("{operation}: {e}"));
        let state = s.model.state();
        let body = state.body("Strip").unwrap();
        assert!(body.body.validity().is_empty(), "{operation}: {:?}", body.body.validity());
        assert!(state.body("Strip (2)").is_none(), "{operation}");
        (a + b, volume(&s, "Strip"))
    };
    let (both, common) = combined("intersect");
    assert!((common - 400.0143).abs() < 1e-5 * common, "{common}");
    let (_, joined) = combined("join");
    assert!((joined + common - both).abs() < 1e-6 * both, "{joined} + {common} vs {both}");
}

/// #19957: a 2 mm thickened ruled loft between a 100 mm line along x at z = 0 and one along y at
/// z = 100, joined with and intersected with its copy turned about the z axis by 60° and by
/// 89.9°. Each end face of a strip is a saddle, z = -xy/100 for the strip at the bottom, and
/// the turned copy's is that saddle turned: the two cross along two lines through the origin,
/// where they touch with the normal z, a branch point (and so at the top). The intersector
/// traced each line through it and split it where the normals turn parallel along that line,
/// so the two lines' pieces ended 6e-6 to 4.5e-5 apart, more than the tolerance; the loop was
/// left open and both operations were refused. Expected values: each strip is the offset of
/// the saddle x = (1 - t) w, y = t w, z = 100 t by ±1 mm along its normal, 17215.0799 mm³ by
/// numerical integration (the kernel's 17215.0775); the common part, integrated in the first
/// strip's coordinates (adaptive Gauss-Kronrod, estimated error below 2e-7 mm³), is
/// 461.9442 mm³ at 60° (the rhombus 2 mm by 2 mm at 60° times 100 mm, 400 / sin 60°, less
/// the ends) and 400.0149 mm³ at 89.9°.
#[test]
fn a_twisted_strip_joins_its_turned_copy_through_the_end_faces_branch_point() {
    for (angle, common) in [("-60 deg", 461.9442), ("-89.9 deg", 400.0149)] {
        let strips = |s: &mut Session| {
            for (command, params) in [
                ("sketch.create", json!({"plane": "XY", "name": "Low"})),
                ("sketch.line", json!({"points": [[50, 0], [-50, 0]]})),
                ("sketch.finish", json!({})),
                ("sketch.create", json!({"plane": {"origin": [0, 0, 100], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "High"})),
                ("sketch.line", json!({"points": [[0, 50], [0, -50]]})),
                ("sketch.finish", json!({})),
                ("surface.loft", json!({"sections": [{"sketch": "Low", "curves": ["l1"]}, {"sketch": "High", "curves": ["l1"]}]})),
                ("surface.thicken", json!({"bodies": ["Body1"], "thickness": "2 mm", "symmetric": true, "body_name": "Strip"})),
                ("solid.move", json!({"bodies": ["Strip"], "angle": angle, "origin": [0, 0, 50], "copy": true})),
            ] {
                s.execute(command, &params).unwrap_or_else(|e| panic!("{angle} {command}: {e}"));
            }
        };
        let combined = |operation: &str| {
            let mut s = crate::session();
            strips(&mut s);
            let (a, b) = (volume(&s, "Strip"), volume(&s, "Strip (2)"));
            assert!((a - 17215.0799).abs() < 1e-6 * a && (a - b).abs() < 1e-6 * a, "{angle}: {a} vs {b}");
            s.execute("solid.combine", &json!({"target": "Strip", "tools": ["Strip (2)"], "operation": operation}))
                .unwrap_or_else(|e| panic!("{angle} {operation}: {e}"));
            let state = s.model.state();
            let body = state.body("Strip").unwrap();
            assert!(body.body.validity().is_empty(), "{angle} {operation}: {:?}", body.body.validity());
            assert!(state.body("Strip (2)").is_none(), "{angle} {operation}");
            (a + b, volume(&s, "Strip"))
        };
        let (both, got) = combined("intersect");
        assert!((got - common).abs() < 1e-5 * common, "{angle}: {got} vs {common}");
        let (_, joined) = combined("join");
        assert!((joined + got - both).abs() < 1e-6 * both, "{angle}: {joined} + {got} vs {both}");
    }
}

/// A cube with a 20 mm bore through its middle, cut by a Two Sides revolve, 90° each way, of
/// the bore's own circle about the cube's bottom edge 40 mm away. The torus meets the bore
/// tangentially along that circle. The boolean used to refuse the bore-first order with
/// "no radial sector of the edge takes the new edge use"
/// ([T-73](https://tickets.solidcraft.io/t/73)). Both cut orders must give the same volume.
#[test]
fn two_sided_revolve_cut_tangent_to_a_bore_matches_the_other_order() {
    let revolve = json!({"sketch": "S", "profiles": [{"curves": ["c1"]}], "axis": "l4", "angle": "90 deg", "angle2": "90 deg", "operation": "cut", "targets": ["Cube"]});
    let sketch = |s: &mut Session| {
        for (command, params) in [
            ("sketch.create", json!({"plane": "XY", "name": "S"})),
            ("sketch.rectangle.two_point", json!({"p0": [-40, -40], "p1": [40, 40]})),
            ("sketch.circle.center", json!({"center": [0, 0], "radius": 20})),
            ("sketch.finish", json!({})),
        ] {
            s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"));
        }
    };
    // The other order: the plain cube, the revolve cut, then the bore.
    let mut reference = crate::session();
    sketch(&mut reference);
    reference.execute("solid.box", &json!({"length": 80, "width": 80, "height": 80, "corner": [-40, -40, 0], "body_name": "Cube"})).unwrap();
    let solid = volume(&reference, "Cube");
    assert!((solid - 512000.0).abs() < 1e-6 * solid, "{solid}");
    reference.execute("solid.revolve", &revolve).unwrap();
    reference.execute("solid.cylinder", &json!({"radius": 20, "height": 80, "operation": "cut", "targets": ["Cube"]})).unwrap();
    let want = volume(&reference, "Cube");
    // The cube drawn with the circle as its hole, as the sketch's outer profile makes it.
    let mut s = crate::session();
    sketch(&mut s);
    s.execute("solid.extrude", &json!({"sketch": "S", "profiles": [{"curves": ["l1", "l2", "l3", "l4"]}], "distance": 80, "body_name": "Cube"}))
        .unwrap();
    let bored = volume(&s, "Cube");
    let bore = std::f64::consts::PI * 20.0 * 20.0 * 80.0;
    assert!((bored - (512000.0 - bore)).abs() < 1e-6 * bored, "{bored}");
    s.execute("solid.revolve", &revolve).unwrap();
    let state = s.model.state();
    let cube = state.body("Cube").unwrap();
    assert!(cube.body.validity().is_empty(), "{:?}", cube.body.validity());
    let got = volume(&s, "Cube");
    assert!((got - want).abs() < 1e-6 * want, "{got} vs {want}");
}

/// #18558: a boss joined to the top of an extruded closed spline outline, with its side a hair
/// inside the outline's rim, failed SMLib's result check ("Face has partially Coincident Edges").
/// The issue's 4 mm outline and the same outline 600 times larger, each with the boss's side
/// 1e-4, 1e-5 and 1e-6 mm inside the rim, join into one valid body that holds both volumes.
#[test]
fn a_boss_a_hair_inside_a_spline_outlines_rim_joins() {
    let outline = [[2.0, 0.0], [1.51, 1.14], [0.0, 1.35], [-1.51, 1.14], [-2.0, 0.0], [-1.31, -0.986], [0.0, -1.65], [1.31, -0.986]];
    for scale in [1.0, 600.0] {
        for inset in [1e-4, 1e-5, 1e-6] {
            let points: Vec<[f64; 2]> = outline.iter().map(|[x, y]| [x * scale, y * scale]).collect();
            let (height, radius) = (2.0 * scale, 0.145 * scale);
            let mut s = crate::session();
            for (command, params) in [
                ("sketch.create", json!({"plane": "XY", "name": "Outline"})),
                ("sketch.spline.fit_point", json!({"points": points, "periodic": true})),
                ("sketch.finish", json!({})),
                ("solid.extrude", json!({"sketch": "Outline", "distance": height, "operation": "new", "body_name": "Base"})),
            ] {
                s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"));
            }
            let base = volume(&s, "Base");
            let boss = json!({"diameter": 2.0 * radius, "height": 2.0 * radius, "base": [2.0 * scale - radius - inset, 0, height],
                "axis": [0, 0, 1], "operation": "join", "targets": ["Base"]});
            let case = format!("scale {scale}, boss side {inset} mm inside the rim");
            s.execute("solid.cylinder", &boss).unwrap_or_else(|e| panic!("{case}: {e}"));
            let state = s.model.state();
            assert_eq!(state.bodies.len(), 1, "{case}");
            let b = state.body("Base").unwrap_or_else(|| panic!("{case}: no Base"));
            assert!(b.body.validity().is_empty(), "{case}: {:?}", b.body.validity());
            solidcraft_kernel::check_kept(&b.body).unwrap_or_else(|e| panic!("{case}: {e}"));
            let want = base + std::f64::consts::PI * radius * radius * 2.0 * radius;
            let got = volume(&s, "Base");
            assert!((got - want).abs() < 1e-6 * want, "{case}: {got} vs {want} mm³");
        }
    }
}

/// #18556: a Ø3.8 notch cut 12.5 mm down into the rim of an extruded closed fit-point spline,
/// its side passing 0.00001 mm from the point where the periodic spline closes (+X), failed
/// SMLib's result check ("Bad CurveCusp" on a trim curve). The notch just past, on and just
/// across the closing point all cut one valid body that loses about half the notch's disc, and
/// the three agree.
#[test]
fn a_notch_beside_an_extruded_splines_closing_point_is_cut() {
    let outline = json!([[30, 0], [22.7, 15.1], [0, 18], [-22.7, 15.1], [-30, 0], [-19.7, -13.1], [0, -22], [19.7, -13.1]]);
    let disc = std::f64::consts::PI * 1.9 * 1.9 * 12.5;
    let mut cut = Vec::new();
    for centre in [1.90001, 1.9, 1.89999] {
        let mut s = crate::session();
        for (command, params) in [
            ("sketch.create", json!({"plane": "XY", "name": "Outline"})),
            ("sketch.spline.fit_point", json!({"points": outline, "periodic": true})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"sketch": "Outline", "distance": 25, "operation": "new", "body_name": "Base"})),
        ] {
            s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"));
        }
        let solid = volume(&s, "Base");
        for (command, params) in [
            ("sketch.create", json!({"plane": "XY", "name": "Notch", "offset": 25})),
            ("sketch.circle.center", json!({"center": [30, centre], "diameter": 3.8})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"sketch": "Notch", "distance": 12.5, "direction": "negative", "operation": "cut", "targets": ["Base"]})),
        ] {
            s.execute(command, &params).unwrap_or_else(|e| panic!("notch at y = {centre}, {command}: {e}"));
        }
        let state = s.model.state();
        assert_eq!(state.bodies.len(), 1, "notch at y = {centre}");
        let base = state.body("Base").unwrap();
        assert!(base.body.validity().is_empty(), "notch at y = {centre}: {:?}", base.body.validity());
        let removed = solid - volume(&s, "Base");
        assert!(removed > 0.4 * disc && removed < 0.6 * disc, "notch at y = {centre} removed {removed} of a {disc} mm³ disc");
        cut.push(removed);
    }
    assert!(cut.iter().all(|r| (r - cut[0]).abs() < 1e-3), "{cut:?}");
}

/// #19695: the upper half of a torus (centre circle Ø1000, tube Ø1) with a Ø0.12 notch on the
/// flat face's outer rim 0.0001 clear of the 0° seam and a Ø0.2 cross cylinder along Y 0.05
/// above the flat face; the next cut, a Ø0.1 × 0.2 hole in the flat face, failed in 0.45.0 with
/// "flat arrays: a circle NURBS SMLib's circle test rejects". The hole and its two pattern
/// copies are cut, and the volume is the half torus less exactly what each tool takes: the cross
/// cylinder's part above the flat face over its 0.8 length, the three holes whole, and the notch
/// (integrated over its disc against the tube's height).
#[test]
fn a_hole_in_a_notched_cross_cut_large_half_torus_is_cut() {
    let script = json!({"commands": [
        {"command": "solid.torus", "params": {"center": [0.0, 0.0, 0.0], "major": 500.0, "minor": 0.5, "operation": "new", "body_name": "Part"}},
        {"command": "solid.box", "params": {"length": 1003.0, "width": 1003.0, "height": 1.5, "corner": [-501.5, -501.5, -1.5], "operation": "cut", "targets": ["Part"]}},
        {"command": "solid.cylinder", "params": {"radius": 0.06, "height": 0.25, "base": [500.4999963915984, 0.060099999855567805, 0.0], "axis": "Z", "operation": "cut", "targets": ["Part"]}},
        {"command": "solid.cylinder", "params": {"radius": 0.1, "height": 0.8, "base": [500.0, -0.4, 0.05], "axis": "Y", "operation": "cut", "targets": ["Part"]}},
        {"command": "solid.cylinder", "params": {"radius": 0.05, "height": 0.2, "base": [499.6, -0.15, 0.0], "axis": "Z", "operation": "cut", "targets": ["Part"], "name": "Hole1"}},
        {"command": "solid.pattern.rectangular", "params": {"features": ["Hole1"], "dir1": [0.0, 1.0, 0.0], "count1": 3, "spacing1": 0.15}}
    ]});
    let s = replay(&script.to_string());
    let bodies = &s.model.state().bodies;
    assert_eq!(bodies.len(), 1);
    let body = &bodies[0].body;
    assert!(body.validity().is_empty() && body.shell_count() == 1, "{:?}, {} shells", body.validity(), body.shell_count());
    use solidcraft_kernel::PointClass::{Inside, Outside};
    let class = |x: f64, y: f64, z: f64| body.classify_point(cad_values::Vec3::new(x, y, z)).unwrap();
    for y in [-0.15, 0.0, 0.15] {
        assert_eq!(class(499.6, y, 0.1), Outside, "the hole at y {y} is cut");
        assert_eq!(class(499.6, y, 0.25), Inside, "the hole at y {y} stops at 0.2");
    }
    assert_eq!(class(499.6, 0.075, 0.1), Inside, "between the holes");
    assert_eq!(class(500.0, 0.0, 0.1), Outside, "the cross cut");
    assert_eq!(class(500.47, 0.0601, 0.05), Outside, "the notch");
    let pi = std::f64::consts::PI;
    let half_torus = pi * pi * 500.0 * 0.25;
    // The cross cylinder (r 0.1, axis 0.05 above the face) less its segment below the face.
    let (r, theta) = (0.1, 2.0 * (0.5f64).det_acos());
    let cross = (pi * r * r - r * r / 2.0 * (theta - theta.det_sin())) * 0.8;
    let holes = 3.0 * pi * 0.05 * 0.05 * 0.2;
    let (cx, cy, cr, n) = (500.4999963915984, 0.060099999855567805, 0.06, 2000);
    let cell = 2.0 * cr / n as f64;
    let mut notch = 0.0;
    for i in 0..n {
        for j in 0..n {
            let (x, y) = (cx - cr + (i as f64 + 0.5) * cell, cy - cr + (j as f64 + 0.5) * cell);
            let h = 0.25 - (x.det_hypot(y) - 500.0).det_powi(2);
            if (x - cx).det_hypot(y - cy) <= cr && h > 0.0 {
                notch += h.sqrt().min(0.25) * cell * cell;
            }
        }
    }
    let want = half_torus - cross - holes - notch;
    let got = volume(&s, "Part");
    assert!((got - want).abs() < 5e-5, "volume {got}, want {want} (notch {notch}, cross {cross}, holes {holes})");
}

/// #43257: two walls stitched at a corner of 0.15 to 0.3 degrees, their tops sloping down to it, thickened
/// half to each side. 0.75.0 built them. Then two halves joined with rims almost on each other were taken as
/// built and refused by the last check ("Face has partially Coincident Edges"). What one side gains at the
/// corner the other loses, so the wall holds the sheet's area by the thickness.
#[test]
fn walls_with_sloping_tops_at_a_gentle_corner_thicken_half_each_way() {
    for (degrees, first, second, height, slope, thickness) in
        [(0.2, 56.23, 52.28, 17.95, 0.1547, 0.72), (0.15, 35.52, 50.4, 23.5, 0.1, 1.37), (0.3, 57.86, 29.7, 17.52, 0.1, 0.41)]
    {
        let (sin, cos) = f64::to_radians(degrees).det_sin_cos();
        let end = [first + second * cos, second * sin];
        let mut s = crate::session();
        for (name, points, normal, inside) in [
            ("A", json!([[0, 0], [first, 0]]), json!([slope, 0, 1]), json!([first / 2.0, 0, 1])),
            ("B", json!([[first, 0], end]), json!([-slope * cos, -slope * sin, 1]), json!([(first + end[0]) / 2.0, end[1] / 2.0, 1])),
        ] {
            for (command, params) in [
                ("sketch.create", json!({"plane": "XY", "name": name})),
                ("sketch.line", json!({"points": points})),
                ("sketch.finish", json!({})),
                ("surface.extrude", json!({"sketch": name, "curves": ["l1"], "distance": 3.0 * height, "body_name": name})),
                ("surface.trim", json!({"body": name, "plane": {"origin": [first, 0, height], "normal": normal}, "keep": [inside]})),
            ] {
                s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"));
            }
        }
        s.execute("surface.stitch", &json!({"bodies": ["A", "B"], "allow_open": true, "body_name": "Z"})).unwrap();
        s.execute("surface.thicken", &json!({"bodies": ["Z"], "thickness": thickness, "symmetric": true, "body_name": "T"}))
            .unwrap_or_else(|e| panic!("{degrees} degrees: {e}"));
        let want = thickness * (height * (first + second) + 0.5 * slope * (first * first + second * second));
        let got = volume(&s, "T");
        assert!((got - want).abs() < 1e-7 * want, "{degrees} degrees: {got}, not {want}");
    }
}

/// Dynamic feature-body selection on `solid.combine`: selecting a `Pattern` feature in
/// `tool_features` automatically catches new bodies when the pattern count grows, drops them
/// cleanly when the count shrinks (down to 1), and skips the feature with a warning when
/// suppressed.
#[test]
fn combine_with_pattern_tool_feature_tracks_count_changes_and_suppression() {
    let mut s = {
        let mut s = Session::default();
        s.param_check = crate::schema::ParamCheck::Strict;
        s
    };
    s.execute("parameters.add", &json!({"name": "n", "expression": "3", "unit": ""})).unwrap();
    s.execute("solid.box", &json!({"length": 120, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "Base"})).unwrap();
    s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [5, 5, 10], "operation": "new", "body_name": "Boss"})).unwrap();
    let pat = s
        .execute("solid.pattern.rectangular", &json!({"bodies": ["Boss"], "dir1": [1, 0, 0], "count1": "n", "spacing1": 20, "name": "BossPattern"}))
        .unwrap();
    let pat_id = pat["feature"].as_u64().unwrap();
    assert_eq!(s.model.state().bodies.len(), 4, "Base + Boss + 2 pattern copies");

    s.execute("solid.combine", &json!({"target": "Base", "tools": ["Boss"], "tool_features": ["BossPattern"], "operation": "join"})).unwrap();
    assert_eq!(s.model.state().bodies.len(), 1, "all patterned copies are joined into Base");
    assert!((volume(&s, "Base") - 27_000.0).abs() < 1e-3, "120*20*10 + 3*1000 = 27000, got {}", volume(&s, "Base"));

    // Increasing pattern count automatically catches the new bodies.
    s.execute("parameters.change", &json!({"name": "n", "expression": "5"})).unwrap();
    assert_eq!(s.model.state().bodies.len(), 1, "all 5 bosses joined into Base");
    assert!((volume(&s, "Base") - 29_000.0).abs() < 1e-3, "24000 + 5*1000 = 29000, got {}", volume(&s, "Base"));

    // Decreasing count to 1 leaves 0 pattern copy bodies: Combine still succeeds with only the seed boss.
    s.execute("parameters.change", &json!({"name": "n", "expression": "1"})).unwrap();
    assert_eq!(s.model.state().bodies.len(), 1);
    assert!((volume(&s, "Base") - 25_000.0).abs() < 1e-3, "24000 + 1*1000 = 25000, got {}", volume(&s, "Base"));

    // Suppressing and unsuppressing the pattern feature updates the combine cleanly.
    s.execute("parameters.change", &json!({"name": "n", "expression": "4"})).unwrap();
    assert!((volume(&s, "Base") - 28_000.0).abs() < 1e-3);
    s.execute("timeline.suppress", &json!({"feature": pat_id, "suppressed": true})).unwrap();
    assert_eq!(s.model.state().bodies.len(), 1);
    assert!((volume(&s, "Base") - 25_000.0).abs() < 1e-3, "suppressed pattern leaves only seed boss");
    s.execute("timeline.suppress", &json!({"feature": pat_id, "suppressed": false})).unwrap();
    assert_eq!(s.model.state().bodies.len(), 1);
    assert!((volume(&s, "Base") - 28_000.0).abs() < 1e-3, "unsuppressed pattern rejoins copies");

    // Save/load JSON round-trip preserves `tool_features` and rebuilds identically.
    let saved = serde_json::to_string(&*s.doc).unwrap();
    let reloaded_doc: solidcraft_doc::Document = serde_json::from_str(&saved).unwrap();
    let mut s_reloaded = Session::new(reloaded_doc);
    s_reloaded.model.evaluate(&s_reloaded.doc);
    assert_eq!(s_reloaded.model.state().bodies.len(), 1);
    assert!((volume(&s_reloaded, "Base") - 28_000.0).abs() < 1e-3);
}

/// Dynamic feature-body selection works across `solid.move`, `solid.scale`, `solid.remove`,
/// `solid.bounding_solid`, `solid.align`, `solid.extrude` (`target_features`), and `surface.thicken`
/// when an upstream pattern's count changes.
#[test]
fn feature_body_selection_works_across_multi_body_commands_and_targets() {
    // 1. Scale + Move + BoundingSolid + Remove driven by a Pattern feature.
    let mut s = {
        let mut s = Session::default();
        s.param_check = crate::schema::ParamCheck::Strict;
        s
    };
    s.execute("parameters.add", &json!({"name": "n", "expression": "3", "unit": ""})).unwrap();
    s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Seed"})).unwrap();
    let pat = s
        .execute("solid.pattern.rectangular", &json!({"bodies": ["Seed"], "dir1": [1, 0, 0], "count1": "n", "spacing1": 25, "name": "Pat"}))
        .unwrap();
    let pat_id = pat["feature"].as_u64().unwrap();
    // Scale only the patterned copies by 2x along Z (each becomes 10*10*20 = 2000 mm^3).
    s.execute("solid.scale", &json!({"body_features": [pat_id], "factors": [1, 1, 2]})).unwrap();
    // Move the patterned copies +5 in Y.
    s.execute("solid.move", &json!({"body_features": [pat_id], "translate": [0, 5, 0]})).unwrap();
    // Bounding solid around the patterned copies alone.
    s.execute("solid.bounding_solid", &json!({"body_features": [pat_id], "body_name": "PatBounds"})).unwrap();
    let total_pat_vol = |s: &Session| -> f64 { s.model.state().bodies.iter().filter(|b| b.feature == pat_id).map(|b| volume(s, &b.name)).sum() };
    assert!((total_pat_vol(&s) - 4_000.0).abs() < 1e-3, "2 copies * 2000 = 4000");
    assert!((volume(&s, "Seed") - 1_000.0).abs() < 1e-3, "Seed untouched");
    // Bounds cover copies at x=[25..35] and x=[50..60] => length 35, y=[5..15] => width 10, z=[0..20] => height 20 => 7000.
    assert!((volume(&s, "PatBounds") - 7_000.0).abs() < 1e-1, "bounds vol {}", volume(&s, "PatBounds"));

    // Grow pattern count from 3 to 4: Scale, Move, and BoundingSolid all catch the 3rd copy!
    s.execute("parameters.change", &json!({"name": "n", "expression": "4"})).unwrap();
    assert!((total_pat_vol(&s) - 6_000.0).abs() < 1e-3, "3 copies * 2000 = 6000");
    // Bounds now span x=[25..85] => length 60, width 10, height 20 => 12000.
    assert!((volume(&s, "PatBounds") - 12_000.0).abs() < 1e-1, "grown bounds vol {}", volume(&s, "PatBounds"));

    // Remove all patterned copies dynamically via `body_features`.
    s.execute("solid.remove", &json!({"body_features": [pat_id]})).unwrap();
    assert_eq!(s.model.state().bodies.iter().filter(|b| b.feature == pat_id).count(), 0);
    assert!(s.model.state().body("Seed").is_some());

    // 2. Extrude Cut with `target_features`: cuts every body created by the pattern while leaving
    //    an unrelated body overlapping the same cut volume untouched!
    let mut s2 = {
        let mut s = Session::default();
        s.param_check = crate::schema::ParamCheck::Strict;
        s
    };
    s2.execute("parameters.add", &json!({"name": "n", "expression": "3", "unit": ""})).unwrap();
    s2.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Seed"})).unwrap();
    let pat2 = s2
        .execute("solid.pattern.rectangular", &json!({"bodies": ["Seed"], "dir1": [1, 0, 0], "count1": "n", "spacing1": 20, "name": "Row"}))
        .unwrap();
    let pat2_id = pat2["feature"].as_u64().unwrap();
    // Unrelated body sitting in the exact same cut corridor.
    s2.execute("solid.box", &json!({"length": 100, "width": 4, "height": 10, "corner": [0, 3, 0], "operation": "new", "body_name": "KeepMe"}))
        .unwrap();
    s2.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
    s2.execute("sketch.rectangle.two_point", &json!({"p0": [0, 3], "p1": [100, 7]})).unwrap();
    s2.execute("sketch.finish", &json!({})).unwrap();
    s2.execute("solid.extrude", &json!({"distance": 5, "operation": "cut", "target_features": [pat2_id]})).unwrap();
    // Each copy loses a 10 * 4 * 5 = 200 mm^3 slot (remaining 800 each), while Seed and KeepMe stay intact.
    assert!((volume(&s2, "Seed") - 1_000.0).abs() < 1e-3);
    assert!((volume(&s2, "KeepMe") - 4_000.0).abs() < 1e-3);
    let copy_vols =
        |s: &Session| -> Vec<f64> { s.model.state().bodies.iter().filter(|b| b.feature == pat2_id).map(|b| volume(s, &b.name)).collect() };
    let v3 = copy_vols(&s2);
    assert_eq!(v3.len(), 2);
    assert!(v3.iter().all(|v| (*v - 800.0).abs() < 1e-3), "{v3:?}");
    // Increase count to 4: the newly added 3rd copy is also cut automatically!
    s2.execute("parameters.change", &json!({"name": "n", "expression": "4"})).unwrap();
    let v4 = copy_vols(&s2);
    assert_eq!(v4.len(), 3);
    assert!(v4.iter().all(|v| (*v - 800.0).abs() < 1e-3), "{v4:?}");
    // Decrease count to 1 (0 copy bodies): cut errors (0 bodies left) and does NOT fall back to cutting Seed or KeepMe!
    let ext_id = s2.doc.features.last().unwrap().id;
    s2.execute("parameters.change", &json!({"name": "n", "expression": "1"})).unwrap();
    assert!(s2.model.result(ext_id).and_then(|r| r.error.as_ref()).is_some(), "0 target bodies left must error");
    assert!((volume(&s2, "Seed") - 1_000.0).abs() < 1e-3);
    assert!((volume(&s2, "KeepMe") - 4_000.0).abs() < 1e-3);

    // 3. Align via `body_features` and surface Thicken via `body_features`.
    let mut s3 = {
        let mut s = Session::default();
        s.param_check = crate::schema::ParamCheck::Strict;
        s
    };
    s3.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "A"})).unwrap();
    let p3 = s3.execute("solid.pattern.rectangular", &json!({"bodies": ["A"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 20})).unwrap();
    let p3_id = p3["feature"].as_u64().unwrap();
    s3.execute("solid.align", &json!({"body_features": [p3_id], "from": [20, 0, 0], "to": [20, 10, 0]})).unwrap();
    let moved_copy = s3.model.state().bodies.iter().find(|b| b.feature == p3_id).unwrap().clone();
    let bb = moved_copy.mesh().bounds();
    assert!((bb.min.y - 10.0).abs() < 1e-3, "aligned copy shifted to y=10, got {bb:?}");

    // 4. Modifying features (Combine, Shell, Move) can themselves be selected as `body_features`
    //    inputs, and downstream features update automatically when their upstream inputs change.
    let mut s4 = {
        let mut s = Session::default();
        s.param_check = crate::schema::ParamCheck::Strict;
        s
    };
    s4.execute("parameters.add", &json!({"name": "n", "expression": "3", "unit": ""})).unwrap();
    s4.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Base"})).unwrap();
    s4.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [8, 0, 0], "operation": "new", "body_name": "Tab"})).unwrap();
    let pat4 = s4
        .execute("solid.pattern.rectangular", &json!({"bodies": ["Tab"], "dir1": [1, 0, 0], "count1": "n", "spacing1": 8, "name": "Tabs"}))
        .unwrap();
    let pat4_id = pat4["feature"].as_u64().unwrap();
    let comb4 = s4
        .execute("solid.combine", &json!({"target": "Base", "tools": ["Tab"], "tool_features": [pat4_id], "operation": "join", "name": "Combine1"}))
        .unwrap();
    let comb4_id = comb4["feature"].as_u64().unwrap();
    // Move driven by `Combine1` (a modifying feature whose output body kept `Base`'s creator id).
    let mv4 = s4.execute("solid.move", &json!({"body_features": [comb4_id], "translate": [0, 20, 0], "name": "Move1"})).unwrap();
    let mv4_id = mv4["feature"].as_u64().unwrap();
    assert!(s4.model.result(mv4_id).and_then(|r| r.warning.as_ref()).is_none(), "Move1 should resolve Combine1 without warning");
    let bb1 = s4.model.state().body("Base").unwrap().mesh().bounds();
    assert!((bb1.min.y - 20.0).abs() < 1e-3 && (bb1.max.x - 34.0).abs() < 1e-3, "got {bb1:?}");
    // Shell on `Base`, then Scale driven by `Shell1` (another modifying feature).
    let sh4 = s4.execute("solid.shell", &json!({"body": "Base", "thickness": 1.0, "faces": [[5, 25, 10]], "name": "Shell1"})).unwrap();
    let sh4_id = sh4["feature"].as_u64().unwrap();
    let sc4 = s4.execute("solid.scale", &json!({"body_features": [sh4_id], "factors": [1, 1, 2], "name": "Scale1"})).unwrap();
    let sc4_id = sc4["feature"].as_u64().unwrap();
    assert!(s4.model.result(sc4_id).and_then(|r| r.warning.as_ref()).is_none(), "Scale1 should resolve Shell1 without warning");
    assert!((s4.model.state().body("Base").unwrap().mesh().bounds().max.z - 20.0).abs() < 1e-3);

    // Changing upstream pattern count from 3 to 5 updates Combine1 -> Move1 -> Shell1 -> Scale1!
    s4.execute("parameters.change", &json!({"name": "n", "expression": "5"})).unwrap();
    let bb2 = s4.model.state().body("Base").unwrap().mesh().bounds();
    assert!((bb2.min.y - 20.0).abs() < 1e-3 && (bb2.max.x - 50.0).abs() < 1e-3 && (bb2.max.z - 20.0).abs() < 1e-3, "got {bb2:?}");

    // 5. Partial failure tolerance: when one input produces 0 bodies (or is missing)
    //    while another input still has live bodies, the feature warns and processes the remaining
    //    bodies; it errors only when 0 live bodies remain.
    let mut s5 = {
        let mut s = Session::default();
        s.param_check = crate::schema::ParamCheck::Strict;
        s
    };
    s5.execute("parameters.add", &json!({"name": "n", "expression": "2", "unit": ""})).unwrap();
    let b5 = s5.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Keep"})).unwrap();
    let b5_id = b5["feature"].as_u64().unwrap();
    let p5 = s5
        .execute("solid.pattern.rectangular", &json!({"bodies": ["Keep"], "dir1": [1, 0, 0], "count1": "n", "spacing1": 25, "name": "TempPat"}))
        .unwrap();
    let p5_id = p5["feature"].as_u64().unwrap();
    let mv_partial = s5.execute("solid.move", &json!({"body_features": [p5_id, b5_id], "translate": [0, 15, 0], "name": "MovePartial"})).unwrap();
    let mv_partial_id = mv_partial["feature"].as_u64().unwrap();
    let mv_only = s5.execute("solid.move", &json!({"body_features": [p5_id], "translate": [0, 0, 10], "name": "MoveOnlyPat"})).unwrap();
    let mv_only_id = mv_only["feature"].as_u64().unwrap();
    // Shrink pattern to 1 (0 copies): MovePartial warns and STILL moves Keep; MoveOnlyPat errors (0 bodies left).
    s5.execute("parameters.change", &json!({"name": "n", "expression": "1"})).unwrap();
    let r_partial = s5.model.result(mv_partial_id).unwrap();
    assert!(r_partial.error.is_none(), "remaining body must still be moved: {:?}", r_partial.error);
    assert!(r_partial.warning.is_some(), "empty feature input must warn");
    assert!((s5.model.state().body("Keep").unwrap().mesh().bounds().min.y - 15.0).abs() < 1e-3);
    let r_only = s5.model.result(mv_only_id).unwrap();
    assert!(r_only.error.is_some(), "0 bodies left must error");
}

#[test]
fn feature_body_selection_preserves_material_saved_cache_and_guards() {
    // 1. Feature-selected Move copy inherits source material, including after partial failure
    //    when an earlier static seed is suppressed or removed.
    let mut s = {
        let mut s = Session::default();
        s.param_check = crate::schema::ParamCheck::Strict;
        s
    };
    let ba = s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "BlockA"})).unwrap();
    let ba_id = ba["feature"].as_u64().unwrap();
    let bb = s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0], "body_name": "BlockB"})).unwrap();
    let bb_id = bb["feature"].as_u64().unwrap();
    s.doc_mut().materials.insert("BlockA".into(), "Aluminum".into());
    s.doc_mut().materials.insert("BlockB".into(), "Steel".into());
    let mv = s
        .execute("solid.move", &json!({"bodies": ["BlockA"], "body_features": [bb_id], "translate": [0, 30, 0], "copy": true, "name": "CopyMove"}))
        .unwrap();
    let mv_id = mv["feature"].as_u64().unwrap();
    let created: Vec<String> = mv["created_bodies"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
    assert_eq!(created.len(), 2);
    assert_eq!(s.doc.body_material(&created[0]), "Aluminum");
    assert_eq!(s.doc.body_material(&created[1]), "Steel", "feature-selected Move copy must inherit source material");

    // Suppressing BlockA skips it during Move copy; the sole surviving copy of BlockB must still
    // inherit Steel rather than misaligning to BlockA's Aluminum.
    s.execute("timeline.suppress", &json!({"feature": ba_id, "suppressed": true})).unwrap();
    let surviving: Vec<String> = s.model.state().bodies.iter().filter(|b| b.feature == mv_id).map(|b| b.name.clone()).collect();
    assert_eq!(surviving.len(), 1, "only BlockB copy survives while BlockA is suppressed");
    assert_eq!(s.doc.body_material(&surviving[0]), "Steel", "surviving copy of BlockB must inherit Steel, not Aluminum");

    // Un-suppressing BlockA restores both copies with their respective materials.
    s.execute("timeline.suppress", &json!({"feature": ba_id, "suppressed": false})).unwrap();
    let restored: Vec<String> = s.model.state().bodies.iter().filter(|b| b.feature == mv_id).map(|b| b.name.clone()).collect();
    assert_eq!(restored.len(), 2);
    assert_eq!(s.doc.body_material(&restored[0]), "Aluminum");
    assert_eq!(s.doc.body_material(&restored[1]), "Steel");

    // Removing BlockA before CopyMove also keeps BlockB's copy inheriting Steel.
    let mut s_rem = {
        let mut s = Session::default();
        s.param_check = crate::schema::ParamCheck::Strict;
        s
    };
    s_rem.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "BlockA"})).unwrap();
    let bb_rem = s_rem.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0], "body_name": "BlockB"})).unwrap();
    let bb_rem_id = bb_rem["feature"].as_u64().unwrap();
    s_rem.doc_mut().materials.insert("BlockA".into(), "Aluminum".into());
    s_rem.doc_mut().materials.insert("BlockB".into(), "Steel".into());
    s_rem.execute("solid.remove", &json!({"bodies": ["BlockA"], "name": "RemA"})).unwrap();
    let mv_rem = s_rem
        .execute(
            "solid.move",
            &json!({"bodies": ["BlockA"], "body_features": [bb_rem_id], "translate": [0, 30, 0], "copy": true, "name": "CopyAfterRem"}),
        )
        .unwrap();
    let copy_after_rem = mv_rem["created_bodies"].as_array().unwrap()[0].as_str().unwrap().to_string();
    assert_eq!(s_rem.doc.body_material(&copy_after_rem), "Steel", "removed static seed must not steal BlockB copy's material");

    // 2. SavedModel persists `feature_bodies` for modifying features (Combine) across save/reopen.
    let mut s2 = {
        let mut s = Session::default();
        s.param_check = crate::schema::ParamCheck::Strict;
        s
    };
    s2.execute("solid.box", &json!({"length": 20, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Base"})).unwrap();
    s2.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0], "body_name": "Add"})).unwrap();
    let comb = s2.execute("solid.combine", &json!({"target": "Base", "tools": ["Add"], "operation": "join", "name": "Comb1"})).unwrap();
    let comb_id = comb["feature"].as_u64().unwrap();
    let mv2 = s2.execute("solid.move", &json!({"body_features": [comb_id], "translate": [0, 15, 0], "name": "MoveComb"})).unwrap();
    let mv2_id = mv2["feature"].as_u64().unwrap();
    let saved = s2.model.saved(&s2.doc).expect("Model::saved");
    let mut reopened = Session::default();
    reopened.doc = s2.doc.clone();
    reopened.model = solidcraft_doc::Model::adopt(&reopened.doc, &saved).expect("Model::adopt");
    reopened
        .execute(
            "timeline.redefine",
            &json!({"feature": mv2_id, "command": "solid.move", "params": {"body_features": [comb_id], "translate": [0, 25, 0]}}),
        )
        .unwrap();
    assert!(reopened.model.result(mv2_id).and_then(|r| r.error.as_ref()).is_none(), "reopened Combine feature_bodies must resolve");
    assert!((reopened.model.state().body("Base").unwrap().mesh().bounds().min.y - 25.0).abs() < 1e-3);

    // 3. Emboss rejects empty-resolved target_features rather than searching all bodies.
    let mut s3 = {
        let mut s = Session::default();
        s.param_check = crate::schema::ParamCheck::Strict;
        s
    };
    s3.execute("parameters.add", &json!({"name": "n", "expression": "1", "unit": ""})).unwrap();
    s3.execute("solid.box", &json!({"length": 20, "width": 20, "height": 10, "body_name": "Other"})).unwrap();
    let pat = s3.execute("solid.pattern.rectangular", &json!({"bodies": ["Other"], "dir1": [1, 0, 0], "count1": "n", "spacing1": 30})).unwrap();
    let pat_id = pat["feature"].as_u64().unwrap();
    s3.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
    s3.execute("sketch.circle.center", &json!({"center": [5, 5], "radius": 2})).unwrap();
    s3.execute("sketch.finish", &json!({})).unwrap();
    let err = s3.execute("solid.emboss", &json!({"depth": 1, "face": [5, 5, 10], "target_features": [pat_id]})).unwrap_err();
    assert!(err.to_string().contains("no bodies"), "unexpected error: {err}");
}

/// Regression tests for review findings on feature-body selection:
/// 1. Adopting a saved model written before `feature_bodies` existed derives `feature_bodies`
///    from state diffs so modifying features (Combine, Fillet) resolve immediately.
/// 2. Align's mixed-frame refusal only applies when `body_features` is non-empty, preserving
///    pre-PR saved Aligns while refusing mixed-frame feature picks.
/// 3. Move (in-place and copy) and Scale picked by feature in a rotated placed component map
///    vectors and origins into the body's frame and refuse mixed-frame picks.
/// 4. Scaling a perforated sheet metal body by `body_features` scales its sheet hole record.
#[test]
fn feature_body_selection_review_regressions() {
    let strict = || {
        let mut s = Session::default();
        s.param_check = crate::schema::ParamCheck::Strict;
        s
    };

    // 1. Saved model without `feature_bodies` derives modifying-feature ownership on adopt.
    {
        let mut s = strict();
        s.execute("solid.box", &json!({"length": 20, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Base"})).unwrap();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0], "body_name": "Add"})).unwrap();
        let comb = s.execute("solid.combine", &json!({"target": "Base", "tools": ["Add"], "operation": "join", "name": "Comb1"})).unwrap();
        let comb_id = comb["feature"].as_u64().unwrap();
        let fil = s.execute("solid.fillet", &json!({"edges": [[10, 0, 10]], "radius": 1.0, "name": "Fil1"})).unwrap();
        let fil_id = fil["feature"].as_u64().unwrap();

        let mut saved = s.model.saved(&s.doc).expect("Model::saved");
        let mut stripped = 0usize;
        if let Some(states) = saved.records.get_mut("states").and_then(Value::as_array_mut) {
            for state in states {
                if state.as_object_mut().and_then(|o| o.remove("feature_bodies")).is_some() {
                    stripped += 1;
                }
            }
        }
        assert!(stripped >= 1, "expected feature_bodies entries in saved states");

        let mut reopened = strict();
        reopened.doc = s.doc.clone();
        reopened.model = solidcraft_doc::Model::adopt(&reopened.doc, &saved).expect("Model::adopt");
        assert_eq!(reopened.model.state().feature_body_names(comb_id), vec!["Base"], "Combine derived on adopt");
        assert_eq!(reopened.model.state().feature_body_names(fil_id), vec!["Base"], "Fillet derived on adopt");

        let mv_comb = reopened.execute("solid.move", &json!({"body_features": [comb_id], "translate": [0, 25, 0], "name": "MoveComb"})).unwrap();
        assert!(reopened.model.result(mv_comb["feature"].as_u64().unwrap()).and_then(|r| r.warning.as_ref()).is_none());
        let bb1 = reopened.model.state().body("Base").unwrap().mesh().bounds();
        assert!((bb1.min.y - 25.0).abs() < 1e-3 && (bb1.max.x - 30.0).abs() < 1e-3, "got {bb1:?}");

        let mv_fil = reopened.execute("solid.move", &json!({"body_features": [fil_id], "translate": [0, 0, 15], "name": "MoveFil"})).unwrap();
        assert!(reopened.model.result(mv_fil["feature"].as_u64().unwrap()).and_then(|r| r.warning.as_ref()).is_none());
        let bb2 = reopened.model.state().body("Base").unwrap().mesh().bounds();
        assert!((bb2.min.y - 25.0).abs() < 1e-3 && (bb2.min.z - 15.0).abs() < 1e-3, "got {bb2:?}");
    }

    // 2. Align: legacy explicit multi-frame bodies still evaluate; mixed-frame `body_features` is refused.
    {
        let mut s = strict();
        s.execute("component.create", &json!({"name": "CompA", "grounded": false})).unwrap();
        let a_id =
            s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "body_name": "BoxA"})).unwrap()["feature"].as_u64().unwrap();
        s.execute("component.activate", &json!({"component": 0})).unwrap();
        s.execute("component.create", &json!({"name": "CompB", "grounded": false})).unwrap();
        let b_id =
            s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "body_name": "BoxB"})).unwrap()["feature"].as_u64().unwrap();
        s.execute("component.activate", &json!({"component": 0})).unwrap();
        s.execute("occurrence.move", &json!({"occurrence": "CompB:1", "translate": [100, 0, 0]})).unwrap();

        let err = s.execute("solid.align", &json!({"body_features": [a_id, b_id], "from": [0, 0, 0], "to": [10, 0, 0]})).unwrap_err().to_string();
        assert!(err.contains("component frame"), "mixed-frame Align feature pick must be refused: {err}");

        // A pre-PR saved Align with explicit `bodies` across two placed components and empty
        // `body_features` must continue to evaluate without a new mixed-frame error.
        let mut legacy = (*s.doc).clone();
        let align_id = legacy
            .add_feature(
                solidcraft_doc::FeatureKind::Align {
                    bodies: vec![solidcraft_doc::BodyName("BoxA".into()), solidcraft_doc::BodyName("BoxB".into())],
                    body_features: Vec::new(),
                    from: solidcraft_doc::Position(Vec3::new(0.0, 0.0, 0.0)),
                    to: solidcraft_doc::Position(Vec3::new(10.0, 0.0, 0.0)),
                    from_normal: None,
                    to_normal: None,
                    flip: false,
                    flip_moves_only: false,
                    coaxial: false,
                    from_plane: None,
                    to_plane: None,
                    axes: None,
                    from_frame: None,
                    to_frame: None,
                    angle: None,
                },
                Some("LegacyAlign"),
            )
            .unwrap();
        let mut model = solidcraft_doc::Model::default();
        model.evaluate(&legacy);
        assert!(
            model.result(align_id).and_then(|r| r.error.as_ref()).is_none(),
            "legacy Align must still evaluate: {:?}",
            model.result(align_id).and_then(|r| r.error.as_ref())
        );
    }

    // 3. Move (in-place + copy) and Scale picked by feature in a rotated placed component + mixed-frame refusal.
    {
        let mut s = strict();
        s.execute("component.create", &json!({"name": "RotPart", "grounded": false})).unwrap();
        let peg_id =
            s.execute("solid.box", &json!({"length": 10, "width": 6, "height": 4, "corner": [0, 0, 0], "body_name": "Peg"})).unwrap()["feature"]
                .as_u64()
                .unwrap();
        s.execute("component.activate", &json!({"component": 0})).unwrap();
        // Rotate 90 deg CCW about Z, then translate (+100, +20, 0): W(x, y, z) = (100 - y, 20 + x, z).
        s.execute("occurrence.move", &json!({"occurrence": "RotPart:1", "axis": [0, 0, 1], "angle": "90 deg"})).unwrap();
        s.execute("occurrence.move", &json!({"occurrence": "RotPart:1", "translate": [100, 20, 0]})).unwrap();

        let world_bounds = |s: &Session, name: &str| {
            let world = solidcraft_doc::world_state(&s.placed_document(), &s.model.state()).unwrap();
            world.bodies.iter().find(|b| b.name == name || b.source_name.as_deref() == Some(name)).unwrap().mesh().bounds()
        };
        let b0 = world_bounds(&s, "Peg");
        assert!(
            (b0.min.x - 94.0).abs() < 1e-3 && (b0.max.x - 100.0).abs() < 1e-3 && (b0.min.y - 20.0).abs() < 1e-3 && (b0.max.y - 30.0).abs() < 1e-3,
            "initial {b0:?}"
        );

        // Move by world +10 X: must move along world X to [104..110] x [20..30] x [0..4].
        s.execute("solid.move", &json!({"body_features": [peg_id], "translate": [10, 0, 0]})).unwrap();
        let b1 = world_bounds(&s, "Peg");
        assert!(
            (b1.min.x - 104.0).abs() < 1e-3 && (b1.max.x - 110.0).abs() < 1e-3 && (b1.min.y - 20.0).abs() < 1e-3 && (b1.max.y - 30.0).abs() < 1e-3,
            "moved in rotated component: {b1:?}"
        );

        // Scale 2x about world corner [104, 20, 0]: must anchor at [104, 20, 0] and expand to [104..116] x [20..40] x [0..8].
        s.execute("solid.scale", &json!({"body_features": [peg_id], "origin": [104, 20, 0], "factor": 2.0})).unwrap();
        let b2 = world_bounds(&s, "Peg");
        assert!(
            (b2.min.x - 104.0).abs() < 1e-3
                && (b2.max.x - 116.0).abs() < 1e-3
                && (b2.min.y - 20.0).abs() < 1e-3
                && (b2.max.y - 40.0).abs() < 1e-3
                && (b2.max.z - 8.0).abs() < 1e-3,
            "scaled in rotated component: {b2:?}"
        );

        // Move with copy: true from root by world +50 Y must land in root at [104..116] x [70..90] x [0..8].
        let cp = s.execute("solid.move", &json!({"body_features": [peg_id], "translate": [0, 50, 0], "copy": true})).unwrap();
        let copied_name = cp["created_bodies"][0].as_str().unwrap().to_string();
        let bc = world_bounds(&s, &copied_name);
        assert!(
            (bc.min.x - 104.0).abs() < 1e-3
                && (bc.max.x - 116.0).abs() < 1e-3
                && (bc.min.y - 70.0).abs() < 1e-3
                && (bc.max.y - 90.0).abs() < 1e-3
                && (bc.max.z - 8.0).abs() < 1e-3,
            "copied from rotated component into root: {bc:?}"
        );

        // Mixed-frame feature picks across root and RotPart are refused for both Move and Scale.
        let root_box =
            s.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5, "body_name": "RootBox"})).unwrap()["feature"].as_u64().unwrap();
        let mv_err = s.execute("solid.move", &json!({"body_features": [peg_id, root_box], "translate": [1, 0, 0]})).unwrap_err().to_string();
        assert!(mv_err.contains("component frame"), "mixed-frame Move must be refused: {mv_err}");
        let sc_err = s.execute("solid.scale", &json!({"body_features": [peg_id, root_box], "factor": 2.0})).unwrap_err().to_string();
        assert!(sc_err.contains("component frame"), "mixed-frame Scale must be refused: {sc_err}");
    }

    // 4. Scaling a perforated sheet metal body via `body_features` scales its perforation record.
    {
        let mut s = strict();
        s.execute("sheet.manage_rules", &json!({"name": "Panel 0.8", "thickness": "0.8", "active": true})).unwrap();
        s.execute("sketch.create", &json!({"plane": "XY", "name": "Blank"})).unwrap();
        s.execute("sketch.rectangle.two_point", &json!({"p0": [0, 0], "p1": [20, 10]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("sheet.flange", &json!({"sketch": "Blank", "body_name": "Panel"})).unwrap();
        let perf_id = s.execute("sheet.perforate", &json!({"diameter": "2", "pitch": "10", "margin": "1", "pattern": "square"})).unwrap()["feature"]
            .as_u64()
            .unwrap();
        assert!(s.model.state().surface_sheets[0].scaled.is_none(), "unscaled before solid.scale");
        s.execute("solid.scale", &json!({"body_features": [perf_id], "factor": 2.0})).unwrap();
        let scaled = s.model.state().surface_sheets[0].scaled.expect("sheet perforation record must scale when scaled by feature");
        assert!((scaled[0][0] - 2.0).abs() < 1e-6 && (scaled[1][1] - 2.0).abs() < 1e-6, "got {scaled:?}");
    }
}

/// `Feature::participant_features` lets `solid.hole` and primitive booleans (`solid.box`,
/// `solid.cylinder`, `solid.sphere`, `solid.torus`, `solid.cone`, `solid.wedge`) target upstream
/// features dynamically so downstream cuts/joins/holes follow body count changes, preserve
/// references across edits and save/reopen, and warn/error on partial/total loss.
#[test]
fn feature_body_selection_participant_features_for_primitives_and_holes() {
    let strict = || {
        let mut s = Session::default();
        s.param_check = crate::schema::ParamCheck::Strict;
        s
    };
    let vol = |s: &Session, name: &str| {
        let st = s.model.state();
        let body = st.body(name).unwrap_or_else(|| {
            let live: Vec<&str> = st.bodies.iter().map(|b| b.name.as_str()).collect();
            panic!("missing body `{name}` (live: {live:?})")
        });
        solidcraft_kernel::measure(&body.body).unwrap().volume
    };

    // 1. Primitive Box Cut with `target_features` tracks pattern count growth and leaves bystanders untouched.
    {
        let mut s = strict();
        s.execute("parameters.add", &json!({"name": "n", "expression": "2", "unit": ""})).unwrap();
        // Plates along X: each 4 x 20 x 10 (volume = 800), spaced by 10 mm along X (x in [0..4], [10..14], ...).
        s.execute("solid.box", &json!({"length": 4, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "Plate", "name": "PlateBox"}))
            .unwrap();
        let pat_id = s
            .execute("solid.pattern.rectangular", &json!({"bodies": ["Plate"], "dir1": [1, 0, 0], "count1": "n", "spacing1": 10, "name": "PlatePat"}))
            .unwrap()["feature"]
            .as_u64()
            .unwrap();
        // Bystander overlapping the cut box at x = [5..8], must stay untouched (volume = 3 * 20 * 10 = 600).
        s.execute("solid.box", &json!({"length": 3, "width": 20, "height": 10, "corner": [5, 0, 0], "operation": "new", "body_name": "Bystander"}))
            .unwrap();
        // Cut box spanning x = [-5..60], y = [5..15] (10 mm wide), z = [5..10] (5 mm deep):
        // cuts a U-slot removing 4 * 10 * 5 = 200 from the seed Plate and every patterned copy (leaving 600).
        let cut_id = s
            .execute(
                "solid.box",
                &json!({
                    "length": 65,
                    "width": 10,
                    "height": 5,
                    "corner": [-5, 5, 5],
                    "operation": "cut",
                    "targets": ["Plate"],
                    "target_features": ["PlatePat"],
                    "name": "SlotCut"
                }),
            )
            .unwrap()["feature"]
            .as_u64()
            .unwrap();
        assert_eq!(s.doc.feature(cut_id).unwrap().participants, vec!["Plate".to_string()]);
        assert_eq!(s.doc.feature(cut_id).unwrap().participant_features, vec![solidcraft_doc::FeatureId(pat_id)]);
        assert!((vol(&s, "Plate") - 600.0).abs() < 1e-3, "Plate got {}", vol(&s, "Plate"));
        assert!((vol(&s, "Plate (2)") - 600.0).abs() < 1e-3, "Plate (2) got {}", vol(&s, "Plate (2)"));
        assert!((vol(&s, "Bystander") - 600.0).abs() < 1e-3, "bystander must not be cut");

        // Growing `n` from 2 to 4 automatically cuts the 2 newly created plates too.
        s.execute("parameters.change", &json!({"name": "n", "expression": "4"})).unwrap();
        for name in ["Plate", "Plate (2)", "Plate (3)", "Plate (4)"] {
            assert!((vol(&s, name) - 600.0).abs() < 1e-3, "{name} expected 600, got {}", vol(&s, name));
        }
        assert!((vol(&s, "Bystander") - 600.0).abs() < 1e-3);

        // `timeline.redefine` changing only width keeps both `participants` and `participant_features` intact.
        s.execute(
            "timeline.redefine",
            &json!({
                "feature": cut_id,
                "command": "solid.box",
                "params": {"length": 65, "width": 5, "height": 5, "corner": [-5, 5, 5], "operation": "cut"}
            }),
        )
        .unwrap();
        assert_eq!(s.doc.feature(cut_id).unwrap().participants, vec!["Plate".to_string()]);
        assert_eq!(s.doc.feature(cut_id).unwrap().participant_features, vec![solidcraft_doc::FeatureId(pat_id)]);
        // Now removes 4 * 5 * 5 = 100 per plate -> 700 remaining.
        for name in ["Plate", "Plate (2)", "Plate (3)", "Plate (4)"] {
            assert!((vol(&s, name) - 700.0).abs() < 1e-3, "{name} after redefine expected 700, got {}", vol(&s, name));
        }

        // Save/reopen round-trip preserves `participant_features`.
        let saved = serde_json::to_string(&*s.doc).unwrap();
        let reopened = solidcraft_doc::format::read(&saved).unwrap();
        assert_eq!(reopened.feature(cut_id).unwrap().participant_features, vec![solidcraft_doc::FeatureId(pat_id)]);
    }

    // 2. Hole with feature-only `target_features` drills through stacked patterned plates as count
    //    grows, leaves a collinear bystander undrilled, and warns/errors on partial/total loss.
    {
        let mut s = strict();
        s.execute("parameters.add", &json!({"name": "n", "expression": "2", "unit": ""})).unwrap();
        // Plates stacked along X: each 4 x 20 x 20 (volume = 1600), spaced by 10 mm along X.
        let box_id = s
            .execute("solid.box", &json!({"length": 4, "width": 20, "height": 20, "corner": [0, 0, 0], "body_name": "P", "name": "PlateBox"}))
            .unwrap()["feature"]
            .as_u64()
            .unwrap();
        let pat_id = s
            .execute("solid.pattern.rectangular", &json!({"bodies": ["P"], "dir1": [1, 0, 0], "count1": "n", "spacing1": 10, "name": "PlatePat"}))
            .unwrap()["feature"]
            .as_u64()
            .unwrap();
        // Collinear bystander at x = [5..8] (volume = 3 * 20 * 20 = 1200) must stay undrilled.
        s.execute("solid.box", &json!({"length": 3, "width": 20, "height": 20, "corner": [5, 0, 0], "operation": "new", "body_name": "Guard"}))
            .unwrap();

        // Through-all hole along +X at (0, 10, 10), diameter 6 (radius 3) -> removes pi * 9 * 4 per plate.
        let hole_vol = std::f64::consts::PI * 9.0 * 4.0;
        let hole_id = s
            .execute(
                "solid.hole",
                &json!({
                    "position": [0, 10, 10],
                    "direction": [1, 0, 0],
                    "diameter": 6,
                    "target_features": ["PlateBox", "PlatePat"],
                    "name": "ThruHole"
                }),
            )
            .unwrap()["feature"]
            .as_u64()
            .unwrap();
        assert!(s.doc.feature(hole_id).unwrap().participants.is_empty());
        assert_eq!(s.doc.feature(hole_id).unwrap().participant_features, vec![solidcraft_doc::FeatureId(box_id), solidcraft_doc::FeatureId(pat_id)]);
        assert!((vol(&s, "P") - (1600.0 - hole_vol)).abs() < 1e-2);
        assert!((vol(&s, "P (2)") - (1600.0 - hole_vol)).abs() < 1e-2);
        assert!((vol(&s, "Guard") - 1200.0).abs() < 1e-3, "Guard must not be drilled");

        // Growing `n` to 4 drills all 4 patterned plates and still spares Guard.
        s.execute("parameters.change", &json!({"name": "n", "expression": "4"})).unwrap();
        for name in ["P", "P (2)", "P (3)", "P (4)"] {
            assert!((vol(&s, name) - (1600.0 - hole_vol)).abs() < 1e-2, "{name} got {}", vol(&s, name));
        }
        assert!((vol(&s, "Guard") - 1200.0).abs() < 1e-3);

        // Suppressing PlatePat alone warns and still drills PlateBox (`P`); suppressing both errors.
        s.execute("timeline.suppress", &json!({"feature": pat_id, "suppressed": true})).unwrap();
        let partial = s.model.result(hole_id).unwrap();
        assert!(partial.error.is_none(), "expected warning while PlateBox is live: {:?}", partial.error);
        assert!(partial.warning.is_some(), "expected warning for suppressed PlatePat");
        assert!((vol(&s, "P") - (1600.0 - hole_vol)).abs() < 1e-2);

        s.execute("timeline.suppress", &json!({"feature": box_id, "suppressed": true})).unwrap();
        assert!(s.model.result(hole_id).and_then(|r| r.error.as_ref()).is_some(), "Hole with 0 remaining live target bodies must error");
    }

    // 3. Partial-failure tolerance on a primitive Join: suppressing one referenced feature warns
    //    and still joins the remaining live explicit target body.
    {
        let mut s = strict();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Keep", "name": "KeepBox"}))
            .unwrap();
        let drop_id = s
            .execute(
                "solid.box",
                &json!({"length": 10, "width": 10, "height": 10, "corner": [30, 0, 0], "operation": "new", "body_name": "Drop", "name": "DropBox"}),
            )
            .unwrap()["feature"]
            .as_u64()
            .unwrap();
        let cyl_id = s
            .execute(
                "solid.cylinder",
                &json!({
                    "base": [5, 5, 10],
                    "axis": [0, 0, 1],
                    "radius": 2,
                    "height": 5,
                    "operation": "join",
                    "targets": ["Keep"],
                    "target_features": [drop_id],
                    "name": "PinJoin"
                }),
            )
            .unwrap()["feature"]
            .as_u64()
            .unwrap();
        s.execute("timeline.suppress", &json!({"feature": drop_id, "suppressed": true})).unwrap();
        let res = s.model.result(cyl_id).unwrap();
        assert!(res.error.is_none(), "expected warning, not error: {:?}", res.error);
        assert!(res.warning.is_some(), "expected warning for suppressed target feature");
        let expected = 1000.0 + std::f64::consts::PI * 4.0 * 5.0;
        assert!((vol(&s, "Keep") - expected).abs() < 1e-2, "Keep expected {expected}, got {}", vol(&s, "Keep"));
    }

    // 4. Review regressions: reject `"*"` + `target_features`, scalar `target_features` on
    //    `timeline.redefine`, `timeline.copy`/`paste` preserving `participant_features`, and
    //    implicit Hole direction at a shared face scoped by `target_features`.
    {
        let mut s = strict();
        let a_id = s
            .execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "A", "name": "BoxA"}))
            .unwrap()["feature"]
            .as_u64()
            .unwrap();
        let b_id = s
            .execute(
                "solid.box",
                &json!({"length": 10, "width": 10, "height": 10, "corner": [10, 0, 0], "operation": "new", "body_name": "B", "name": "BoxB"}),
            )
            .unwrap()["feature"]
            .as_u64()
            .unwrap();

        // Reject `"*"` combined with `target_features`.
        let err = s
            .execute(
                "solid.box",
                &json!({"length": 4, "width": 4, "height": 4, "corner": [8, 3, 3], "operation": "cut", "targets": ["*"], "target_features": [b_id]}),
            )
            .unwrap_err()
            .to_string();
        assert!(err.contains("target_features"), "expected refusal for `*` + target_features, got: {err}");

        // Implicit Hole direction at the shared x=10 face targeting only BoxB must drill into B (+X), not A (-X).
        let hole_id = s
            .execute("solid.hole", &json!({"position": [10, 5, 5], "diameter": 4, "depth": 5, "target_features": [b_id], "name": "SharedHole"}))
            .unwrap()["feature"]
            .as_u64()
            .unwrap();
        let hole_vol = std::f64::consts::PI * 4.0 * 5.0;
        assert!((vol(&s, "A") - 1000.0).abs() < 1e-3, "A must stay untouched: {}", vol(&s, "A"));
        assert!((vol(&s, "B") - (1000.0 - hole_vol)).abs() < 1e-2, "B must be drilled inward: {}", vol(&s, "B"));

        // Redefining a cut with scalar `"target_features": "BoxB"` replaces old static `targets: ["A"]`.
        let cut_id = s
            .execute(
                "solid.box",
                &json!({"length": 6, "width": 4, "height": 4, "corner": [7, 3, 3], "operation": "cut", "targets": ["A"], "name": "ScalarCut"}),
            )
            .unwrap()["feature"]
            .as_u64()
            .unwrap();
        s.execute(
            "timeline.redefine",
            &json!({
                "feature": cut_id,
                "command": "solid.box",
                "params": {"length": 6, "width": 4, "height": 4, "corner": [7, 3, 3], "operation": "cut", "target_features": "BoxB"}
            }),
        )
        .unwrap();
        assert!(s.doc.feature(cut_id).unwrap().participants.is_empty(), "scalar target_features must clear old participants");
        assert_eq!(s.doc.feature(cut_id).unwrap().participant_features, vec![solidcraft_doc::FeatureId(b_id)]);

        // Same-design `timeline.copy` + `timeline.paste` preserves & remaps `participant_features`.
        let _ = a_id;
        s.execute("timeline.copy", &json!({"features": [hole_id]})).unwrap();
        s.execute("timeline.paste", &json!({})).unwrap();
        let pasted_id = s.doc.features.last().unwrap().id;
        assert_ne!(pasted_id, hole_id);
        assert_eq!(
            s.doc.feature(pasted_id).unwrap().participant_features,
            vec![solidcraft_doc::FeatureId(b_id)],
            "timeline.paste must keep unmapped upstream participant_features"
        );
    }
}

/// A 4 x 20 x 20 mm "Plate", its copy "Plate (2)" 10 mm further along X by the pattern "Pat", and
/// a body "Extra" of the same size at x = 35: 1600 mm^3 each.
fn plate_its_copy_and_extra() -> Session {
    let mut s = Session::default();
    s.param_check = crate::schema::ParamCheck::Strict;
    for (command, params) in [
        ("solid.box", json!({"length": 4, "width": 20, "height": 20, "corner": [0, 0, 0], "body_name": "Plate"})),
        ("solid.pattern.rectangular", json!({"bodies": ["Plate"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 10, "name": "Pat"})),
        ("solid.box", json!({"length": 4, "width": 20, "height": 20, "corner": [35, 0, 0], "operation": "new", "body_name": "Extra"})),
    ] {
        s.execute(command, &params).unwrap();
    }
    s
}

/// A 5 mm hole along X at the middle of all three plates, with `more` saying which it drills.
fn hole_along_the_plates(more: &serde_json::Value) -> serde_json::Value {
    let mut p = json!({"position": [0, 10, 10], "direction": [1, 0, 0], "diameter": 5, "name": "H"});
    for (key, value) in more.as_object().unwrap() {
        p[key.as_str()] = value.clone();
    }
    p
}

/// Whether each of "Plate", "Plate (2)" and "Extra" is drilled: through 4 mm the hole takes
/// pi * 2.5^2 * 4 = 78.54 mm^3 of a plate's 1600.
fn plates_drilled(s: &Session) -> [bool; 3] {
    let st = s.model.state();
    ["Plate", "Plate (2)", "Extra"].map(|name| {
        let removed = 1600.0 - solidcraft_kernel::measure(&st.body(name).unwrap().body).unwrap().volume;
        let hole = std::f64::consts::PI * 2.5 * 2.5 * 4.0;
        assert!(removed.abs() < 1e-6 || (removed - hole).abs() < 1e-6, "{name}: {removed}");
        removed > 1.0
    })
}

/// A hole's `body` that its `target_features` don't make is refused, made or edited, as one that
/// `targets` leave out is: it would stay undrilled without a word.
#[test]
fn a_hole_refuses_a_body_its_target_features_leave_out() {
    let mut s = plate_its_copy_and_extra();
    let before = s.doc.to_json();
    // The pattern makes the copy alone: "Plate" is its source.
    for body in ["Plate", "Extra"] {
        let p = hole_along_the_plates(&json!({"target_features": ["Pat"], "body": body}));
        let e = s.execute("solid.hole", &p).unwrap_err().to_string();
        assert!(e.contains(&format!("`{body}`, which `target_features` leaves out")), "{e}");
        assert_eq!(s.doc.to_json(), before, "{body}");
    }
    let made = hole_along_the_plates(&json!({"target_features": ["Pat"], "body": "Plate (2)"}));
    s.execute("solid.hole", &made).unwrap();
    assert_eq!(plates_drilled(&s), [false, true, false]);

    let edited = hole_along_the_plates(&json!({"target_features": ["Pat"], "body": "Extra"}));
    let e = s.execute("timeline.redefine", &json!({"feature": "H", "command": "solid.hole", "params": edited})).unwrap_err().to_string();
    assert!(e.contains("`target_features` leaves out"), "{e}");
    assert_eq!(plates_drilled(&s), [false, true, false]);
}

/// With `targets` and `target_features` together, a hole's `body` may be one of either, and both
/// are drilled; one that is in neither is refused.
#[test]
fn a_hole_takes_a_body_its_target_features_make_beside_targets() {
    for body in ["Plate (2)", "Extra"] {
        let mut s = plate_its_copy_and_extra();
        let p = hole_along_the_plates(&json!({"targets": ["Extra"], "target_features": ["Pat"], "body": body}));
        s.execute("solid.hole", &p).unwrap();
        assert_eq!(plates_drilled(&s), [false, true, true], "{body}");
    }
    let mut s = plate_its_copy_and_extra();
    let p = hole_along_the_plates(&json!({"targets": ["Extra"], "target_features": ["Pat"], "body": "Plate"}));
    let e = s.execute("solid.hole", &p).unwrap_err().to_string();
    assert!(e.contains("`Plate`, which `targets` leaves out"), "{e}");
    assert_eq!(plates_drilled(&s), [false, false, false]);
}

/// #29925: a ball r 0.1 with a hole r 0.05 cut through it, the hole's axis 0.05001 from the
/// centre, so it breaks out through the side by 1e-5 and leaves of the ball's seam two arcs
/// 1e-5 long, from each pole to the hole. Moved by (100000, -200000, 50000), it measured as
/// before only up to about 1e5 from the origin: SMLib's circle test scales its zero with the
/// distance (2e-5 there), so the arcs went in as circles it calls points, and were refused.
/// The volume is Viviani's remainder a³ (2π/3 + 8/9) for a = 0.1 with the hole g = 1e-5 off
/// it, plus (4/3) a² g to first order: 0.0029834173246, the rest second order in g (below 2e-10);
/// inside the bracket the issue gives, [0.0029834172960, 0.0029834201531]. A translation changes
/// it by rounding alone.
#[test]
fn a_ball_with_a_hole_breaking_out_by_a_tolerance_measures_after_a_long_move() {
    let measured = |dx: f64, dy: f64, dz: f64| {
        let script = json!({"commands": [
            {"command": "solid.sphere", "params": {"center": [0.0, 0.0, 0.0], "radius": 0.1, "operation": "new", "body_name": "A"}},
            {"command": "solid.cylinder", "params": {"radius": 0.05, "height": 0.3, "base": [0.05001, 0.0, -0.15], "axis": [0, 0, 1], "operation": "cut", "targets": ["A"]}},
            {"command": "solid.move", "params": {"bodies": ["A"], "matrix": [[1.0, 0.0, 0.0, dx], [0.0, 1.0, 0.0, dy], [0.0, 0.0, 1.0, dz]]}}
        ]});
        let s = replay(&script.to_string());
        let state = s.model.state();
        let body = &state.body("A").unwrap().body;
        match solidcraft_kernel::measure(body) {
            Ok(m) => m.volume,
            Err(e) => panic!("moved by ({dx}, {dy}, {dz}): {e:?}"),
        }
    };
    let (a, g, pi) = (0.1_f64, 1e-5, std::f64::consts::PI);
    let want = a * a * a * (2.0 * pi / 3.0 + 8.0 / 9.0) + 4.0 / 3.0 * a * a * g;
    let still = measured(0.0, 0.0, 0.0);
    let moved = measured(100000.0, -200000.0, 50000.0);
    for got in [still, moved] {
        assert!((got - want).abs() < 2e-10, "volume {got}, want {want}");
        assert!(0.0029834172960 < got && got < 0.0029834201531, "volume {got}");
    }
    assert!((moved - still).abs() < 1e-12, "moved {moved}, still {still}");
}

/// A through-all cut whose joints are rounded to 9 decimals, the straight edge lying on
/// the tube's end face. Those literals are the rounded input, not a stand-in for `SQRT_2`.
/// The same notch with √2 at full precision builds the same solid. Tube R 10, r 9, height 12
/// (z from −6 to 6). The volume is the issue's integral of the notch through the wall; the
/// uncut tube, 228π, is not that volume.
#[test]
#[allow(clippy::approx_constant)]
fn rounded_profile_joints_cut_through_coincident_end_face() {
    let notch = |which: &str, inner: f64, outer: f64| {
        let mut s = crate::session();
        for (command, params) in [
            ("sketch.create", json!({"plane": "XY"})),
            ("sketch.circle.center", json!({"center": [0, 0], "radius": 10})),
            ("sketch.circle.center", json!({"center": [0, 0], "radius": 9})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"distance": 12, "direction": "symmetric"})),
            ("sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [0, 0, -1], "y_dir": [0, 1, 0]}})),
            ("sketch.arc.center_point", json!({"center": [5.5, 0], "start": [5.0, inner], "end": [5.0, -inner], "clockwise": false})),
            ("sketch.arc.center_point", json!({"center": [4.5, outer], "start": [5.0, inner], "end": [6, outer], "clockwise": false})),
            ("sketch.arc.center_point", json!({"center": [4.5, -outer], "start": [5.0, -inner], "end": [6, -outer], "clockwise": true})),
            ("sketch.line", json!({"points": [[6, outer], [6, -outer]], "infer": false})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"through_all": true, "operation": "cut", "direction": "negative"})),
        ] {
            s.execute(command, &params).unwrap_or_else(|e| panic!("{which} {command}: {e}"));
        }
        let body = s.model.state().body("Body1").unwrap().body.clone();
        assert!(body.validity().is_empty(), "{which}: {:?}", body.validity());
        volume(&s, "Body1")
    };
    let u = notch("unrounded", 2.0_f64.sqrt(), 2.0 * 2.0_f64.sqrt());
    println!("unrounded coincident-end-face notch: {u:.12} mm³");
    assert!((u - 710.5969315245).abs() < 1e-3, "unrounded volume {u:.12}");
    let rounded = notch("rounded", 1.414213562, 2.828427125);
    assert!((rounded - u).abs() < 1e-6, "rounded {rounded:.12} vs unrounded {u:.12}");
}

/// #23062: the upper half of a torus (centre circle Ø1000, tube Ø1) with both edges of its flat
/// face rounded with 0.05, and a Ø0.1 notch 0.25 deep centred on the flat face's outer rim at +Y.
/// The cut was refused by the check's test 11 ("Bad SpeedPt") on a UV trim of the outer round:
/// the round's two parameters have very different lengths on the surface, and the trim, read in
/// raw (u, v), slowed to 3.5e-4 against a tolerance of 4.4e-4; on the surface its slowest speed
/// is 0.97. The notch is cut into one valid body. Its volume against the analytic one is
/// solidcore's kernel case `booleans/23062-notch-through-thin-round-on-large-half-torus`.
#[test]
fn a_notch_through_a_thin_round_on_a_large_half_torus_is_cut() {
    let s = replay(
        &json!({"commands": [
            {"command": "solid.torus", "params": {"center": [0.0, 0.0, 0.0], "major": 500.0, "minor": 0.5, "operation": "new", "body_name": "Part"}},
            {"command": "solid.box", "params": {"length": 1003.0, "width": 1003.0, "height": 1.5, "corner": [-501.5, -501.5, -1.5], "operation": "cut", "targets": ["Part"]}},
            {"command": "solid.fillet", "params": {"edges": [[0.0, -499.5, 0.0], [0.0, -500.5, 0.0]], "radius": 0.05}},
            {"command": "solid.cylinder", "params": {"radius": 0.05, "height": 0.25, "base": [0.0, 500.5, 0.0], "axis": "Z", "operation": "cut", "targets": ["Part"]}}
        ]})
        .to_string(),
    );
    let bodies = &s.model.state().bodies;
    assert_eq!(bodies.len(), 1);
    let body = &bodies[0].body;
    assert!(body.validity().is_empty() && body.shell_count() == 1, "{:?}, {} shells", body.validity(), body.shell_count());
    use solidcraft_kernel::PointClass::{Inside, Outside};
    let class = |x: f64, y: f64, z: f64| body.classify_point(cad_values::Vec3::new(x, y, z)).unwrap();
    assert_eq!(class(0.0, 500.46, 0.05), Outside, "the notch");
    assert_eq!(class(0.0, 500.38, 0.05), Inside, "beside the notch");
}

/// #6472: a cradle whose trough, a cylinder of radius 100 along y with its axis at x = 109,
/// z = 100, touches the bottom plane along x = 109 (where the cradle's bottom is split), is
/// joined with a box [20, 198] x [20, 70] x [0, 25] that fills the trough. The bottom face of the
/// cradle inside the box lies on the box's bottom, and every point the union classifies on its
/// edges is on the box's boundary; a ray fired from the one on the split line runs along the
/// box's edge there, missed its start and found the box's inside, so the union deleted the face
/// and refused the join ("the union deleted face 8 and the solid it bounded merged into the
/// outside"). Points on the other body's boundary are not classified to a region now, and the
/// join builds. It adds the trough's 50 mm between y = 20 and 70: its cross-section is the
/// circle's segment below z = 25, 75 from the axis, S = 100² acos(0.75) - 75 sqrt(100² - 75²).
/// The design is the reporter's `YooPai_FilBox_4L_Cradle` up to that join.
#[test]
fn a_box_filling_a_trough_that_touches_the_bottom_joins() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/cradle-trough-fill-union.sc");
    let mut s = crate::session();
    let opened = s.execute("doc.open", &json!({"path": path.to_string_lossy()})).unwrap();
    assert_eq!(opened["errors"], 0, "{opened}");
    let joined = volume(&s, "Body1");
    s.execute("timeline.roll_to", &json!({"feature": "Extrude3"})).unwrap();
    let cradle = volume(&s, "Body1");
    let segment = 100.0_f64.det_powi(2) * 0.75_f64.det_acos() - 75.0 * (100.0_f64.det_powi(2) - 75.0_f64.det_powi(2)).sqrt();
    let want = cradle + 50.0 * segment;
    assert!((joined - want).abs() < 1e-6, "{joined} against {want} (cradle {cradle})");
}

/// #24090: the same two bodies as the join above, cut and intersected. Both were refused: the
/// cradle's bottom faces inside the box lie on the box's bottom, but the edge between them, on
/// the line where the trough touches the bottom, is a second edge beside the edge between the
/// trough's two faces, and the box's split line was related to that one. The bottom pairs were
/// not taken as coincident; the box's bottom was put inside the cradle from the trough's edge,
/// and the cradle's bottom stayed unclassified, so a cut kept both bottoms and an intersection
/// kept two copies of one.
///
/// Expected, from the geometry: the box is B = 178 x 50 x 25; the part of it in the trough is
/// 50 S (S as in the join above), so the intersection is B - 50 S, the cut the cradle less that,
/// and the join and the intersection add up to the cradle and the box. The cut leaves the cradle
/// apart at y 20 and 70 (two pieces); the intersection fills the box's box, in two pieces as well: the
/// trough reaches the bottom at x = 109 along the whole of 20 < y < 70, so the part left of that
/// line and the part right of it share the line and no material, and by symmetry each is half
/// (#38620; it was one body touching itself along the line). Volumes are SMLib's,
/// integrated on the exact faces to within 2e-7 of a primitive's closed form
/// (`solidcraft_smlib::MEASURE_ACCURACY`), the bound below.
#[test]
fn a_box_filling_a_trough_that_touches_the_bottom_cuts_and_intersects() {
    const MEASURED: f64 = 2e-7;
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/cradle-trough-fill-union.sc");
    let close = |got: f64, want: f64| got.is_finite() && want.is_finite() && (got - want).abs() <= MEASURED * got.abs().max(want.abs());
    let segment = 100.0_f64.det_powi(2) * 0.75_f64.det_acos() - 75.0 * (100.0_f64.det_powi(2) - 75.0_f64.det_powi(2)).sqrt();
    let boxed = 178.0 * 50.0 * 25.0;
    let filled = boxed - 50.0 * segment;
    let mut results = Vec::new();
    for operation in ["cut", "intersect"] {
        let mut s = crate::session();
        let opened = s.execute("doc.open", &json!({"path": path.to_string_lossy()})).unwrap();
        assert_eq!(opened["errors"], 0, "{opened}");
        let joined = volume(&s, "Body1");
        s.execute("timeline.edit", &json!({"feature": "Extrude4", "set": {"operation": operation}})).unwrap_or_else(|e| panic!("{operation}: {e}"));
        // (a cut that leaves pieces apart gives each its own body)
        let state = s.model.state();
        let pieces: Vec<_> = state
            .bodies
            .iter()
            .map(|b| {
                assert!(b.body.validity().is_empty(), "{operation} {}: {:?}", b.name, b.body.validity());
                solidcraft_kernel::measure(&b.body).unwrap()
            })
            .collect();
        s.execute("timeline.roll_to", &json!({"feature": "Extrude3"})).unwrap();
        let cradle = volume(&s, "Body1");
        results.push((joined, cradle, pieces));
    }
    let (joined, cradle, cut) = &results[0];
    let want = cradle - filled;
    let cut_volume: f64 = cut.iter().map(|m| m.volume).sum();
    assert!(close(cut_volume, want), "cut {cut_volume} against {want} (cradle {cradle})");
    assert_eq!(cut.len(), 2, "cut: the pieces before y = 20 and after y = 70");
    let mut ys: Vec<(f64, f64)> = cut.iter().map(|m| (m.bbox.min.y, m.bbox.max.y)).collect();
    ys.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert!(ys[0].0.abs() <= MEASURED * 90.0 && close(ys[0].1, 20.0) && close(ys[1].0, 70.0) && close(ys[1].1, 90.0), "cut pieces in y {ys:?}");
    assert!(cut.iter().all(|m| m.shells == 1), "cut: one shell each");
    let common = &results[1].2;
    assert_eq!(common.len(), 2, "intersect: the two halves on either side of the trough's lowest line");
    assert!(common.iter().all(|m| m.shells == 1 && close(m.volume, filled / 2.0)), "intersect: halves of {filled}");
    let mut xs: Vec<(f64, f64)> = common.iter().map(|m| (m.bbox.min.x, m.bbox.max.x)).collect();
    xs.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert!(close(xs[0].1, 109.0) && close(xs[1].0, 109.0), "intersect halves in x {xs:?}");
    let common_volume: f64 = common.iter().map(|m| m.volume).sum();
    assert!(close(joined + common_volume, cradle + boxed), "join {joined} + intersect {common_volume} against cradle {cradle} + box {boxed}");
    let (lo, hi) = common.iter().skip(1).fold((common[0].bbox.min, common[0].bbox.max), |(lo, hi), m| (lo.min(m.bbox.min), hi.max(m.bbox.max)));
    assert!(
        close(lo.x, 20.0) && close(hi.x, 198.0) && close(lo.y, 20.0) && close(hi.y, 70.0) && lo.z.abs() <= MEASURED * 25.0 && close(hi.z, 25.0),
        "intersect box {lo:?} {hi:?}"
    );
}

/// #24090 the other way round: the box is the target and the cradle the tool, so the cradle's two
/// edges on the touching line are in the tool. The join was refused ("the union deleted face 5
/// and the solid it bounded merged into the outside"): the box's split edge was related to the
/// trough's edge, not to the edge the cradle's bottom faces share. Expected as above: the join
/// is the cradle and the trough's 50 mm, 50 S; the cut leaves the box's part in the trough, 50 S;
/// the intersection is B - 50 S. Bound as above.
#[test]
fn a_box_filling_a_trough_that_touches_the_bottom_combines_with_the_cradle_as_tool() {
    const MEASURED: f64 = 2e-7;
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/cradle-trough-fill-union.sc");
    let close = |got: f64, want: f64| got.is_finite() && want.is_finite() && (got - want).abs() <= MEASURED * got.abs().max(want.abs());
    let segment = 100.0_f64.det_powi(2) * 0.75_f64.det_acos() - 75.0 * (100.0_f64.det_powi(2) - 75.0_f64.det_powi(2)).sqrt();
    let boxed = 178.0 * 50.0 * 25.0;
    for operation in ["join", "cut", "intersect"] {
        let mut s = crate::session();
        let opened = s.execute("doc.open", &json!({"path": path.to_string_lossy()})).unwrap();
        assert_eq!(opened["errors"], 0, "{opened}");
        s.execute("timeline.edit", &json!({"feature": "Extrude4", "set": {"operation": "new_body"}})).unwrap();
        let cradle = volume(&s, "Body1");
        assert!(close(volume(&s, "Body2"), boxed), "the box alone: {}", volume(&s, "Body2"));
        s.execute("solid.combine", &json!({"target": "Body2", "tools": ["Body1"], "operation": operation}))
            .unwrap_or_else(|e| panic!("{operation}: {e}"));
        let state = s.model.state();
        let mut total = 0.0;
        for b in &state.bodies {
            assert!(b.body.validity().is_empty(), "{operation} {}: {:?}", b.name, b.body.validity());
            total += solidcraft_kernel::measure(&b.body).unwrap().volume;
        }
        let want = match operation {
            "join" => cradle + 50.0 * segment,
            "cut" => 50.0 * segment,
            _ => boxed - 50.0 * segment,
        };
        assert!(close(total, want), "{operation}: {total} against {want} (cradle {cradle})");
    }
}

/// #42255: a block that stands on a slab with two rounded edges, sunk 3e-6 into it, is joined. The
/// first try leaves the slab open to the outside, because its rule for placing a face takes
/// another region than the plain search; the repeat with the plain search builds, and was left out
/// as if it were the first try again. Expected, by the parts themselves: the join is both less what
/// they share, the block's 3e-6 in the slab under at most its whole foot, 49.4 x 80. The digits
/// matter: such a join is a near thing, and at a radius of exactly 0.978 no version builds it.
#[test]
fn a_block_sunk_a_hair_into_a_slab_with_two_rounded_edges_joins() {
    let mut s = crate::session();
    s.execute("solid.box", &json!({"corner": [0, 0, 0], "length": 100, "width": 80, "height": 20, "operation": "new", "body_name": "A"})).unwrap();
    s.execute("solid.fillet", &json!({"edges": [[50, 80, 20]], "radius": 3.26, "body": "A", "type": "curvature"})).unwrap();
    s.execute("solid.fillet", &json!({"edges": [[0, 32, 20]], "radius": 0.9779999999999999, "body": "A", "type": "chord"})).unwrap();
    let (length, width) = (49.39875963048885, 96.97168705956476);
    let block =
        json!({"corner": [0.6012403695111519, -20, 19.999997], "length": length, "width": width, "height": 30, "operation": "new", "body_name": "B"});
    s.execute("solid.box", &block).unwrap();
    let both = volume(&s, "A") + volume(&s, "B");
    s.execute("solid.combine", &json!({"target": "B", "tools": ["A"], "operation": "join"})).unwrap();
    assert_eq!(s.model.state().bodies.len(), 1);
    let shared = both - volume(&s, "B");
    assert!((-1e-3..=3e-6 * length * 80.0 + 1e-3).contains(&shared), "shared {shared}");
}

/// #42255: another such join, of which only the union the other way round, with each face placed as
/// in the first try, gives a body.
/// Expected, by the parts themselves: both less what they share, the block's foot 3e-6 deep.
#[test]
fn a_block_sunk_a_hair_over_the_corner_of_two_rounds_joins_the_other_way_round() {
    let mut s = crate::session();
    s.execute("solid.box", &json!({"corner": [0, 0, 0], "length": 100, "width": 80, "height": 20, "operation": "new", "body_name": "A"})).unwrap();
    s.execute("solid.fillet", &json!({"edges": [[100, 40, 20]], "radius": 4.292487758, "body": "A", "type": "curvature"})).unwrap();
    s.execute("solid.fillet", &json!({"edges": [[50, 80, 20]], "radius": 1.159418563, "body": "A"})).unwrap();
    let (x, length, width) = (75.51320000000001, 31.579366, 92.109481);
    let block = json!({"corner": [x, -11.486048000000002, 19.999997], "length": length, "width": width, "height": 7.455485, "operation": "new", "body_name": "B"});
    s.execute("solid.box", &block).unwrap();
    let both = volume(&s, "A") + volume(&s, "B");
    s.execute("solid.combine", &json!({"target": "B", "tools": ["A"], "operation": "join"})).unwrap();
    assert_eq!(s.model.state().bodies.len(), 1);
    let shared = both - volume(&s, "B");
    assert!((-1e-3..=3e-6 * (100.0 - x) * 80.0 + 1e-3).contains(&shared), "shared {shared}");
}

/// #42255: a cylinder sunk 3e-6 into the corner of a slab with two rounded edges is joined. The
/// first try leaves the slab open to the outside, the repeat with the plain search fails another
/// way, and only the join the other way round builds: it is still tried. Expected, by the parts
/// themselves: both less what they share, at most 3e-6 under the quarter of the cylinder's foot
/// that stands on the slab.
#[test]
fn a_cylinder_sunk_a_hair_into_a_slab_s_rounded_corner_joins() {
    let mut s = crate::session();
    s.execute("solid.box", &json!({"corner": [0, 0, 0], "length": 100, "width": 80, "height": 20, "operation": "new", "body_name": "A"})).unwrap();
    s.execute("solid.fillet", &json!({"edges": [[50, 80, 20]], "radius": 1.036099398, "body": "A"})).unwrap();
    s.execute("solid.fillet", &json!({"edges": [[0, 32, 20]], "radius": 0.518049699, "body": "A", "type": "curvature"})).unwrap();
    let radius = 29.751231;
    let post =
        json!({"base": [-1.403254, 75.260011, 19.999997], "axis": "Z", "radius": radius, "height": 34.580132, "operation": "new", "body_name": "B"});
    s.execute("solid.cylinder", &post).unwrap();
    let both = volume(&s, "A") + volume(&s, "B");
    s.execute("solid.combine", &json!({"target": "A", "tools": ["B"], "operation": "join"})).unwrap();
    assert_eq!(s.model.state().bodies.len(), 1);
    let shared = both - volume(&s, "A");
    assert!((-1e-3..=3e-6 * radius * 34.5 + 1e-3).contains(&shared), "shared {shared}");
}

/// Reads `pipe` to its end on its own thread, so a child that fills a pipe's buffer (about 64 KiB)
/// is never left blocked on a write. Bytes that are not UTF-8 are replaced, not an error, and past
/// [`OUTPUT_KEPT`] the middle is read and dropped, with a marker that counts it.
fn drain_pipe<R: std::io::Read + Send + 'static>(pipe: Option<R>) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut kept = HeadAndTail::default();
        if let Some(mut pipe) = pipe {
            let mut chunk = [0u8; 64 << 10];
            while let Ok(n) = pipe.read(&mut chunk) {
                if n == 0 {
                    break;
                }
                kept.push(&chunk[..n]);
            }
        }
        kept.into_text()
    })
}

/// The exit status of `child` (`None` if it did not exit within `limit` and was killed and reaped),
/// with its stdout and stderr, both read while it runs. The 20 ms sleep is only how a hang is noticed.
/// Only `child` is killed: a grandchild that inherited the pipes and keeps them open holds the
/// reads, and so this call, up past `limit` until it exits.
fn wait_child_output(child: &mut std::process::Child, limit: std::time::Duration) -> (Option<std::process::ExitStatus>, String, String) {
    let stdout = drain_pipe(child.stdout.take());
    let stderr = drain_pipe(child.stderr.take());
    let start = std::time::Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break Some(status);
        }
        if start.elapsed() >= limit {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    (status, stdout.join().unwrap_or_default(), stderr.join().unwrap_or_default())
}

/// One `Vm*:` field of a `/proc` status file, in bytes.
fn vm_kib_bytes(status: &str, key: &str) -> u64 {
    let kb: u64 = status.lines().find_map(|line| line.strip_prefix(key)).unwrap().trim().trim_end_matches("kB").trim().parse().unwrap();
    kb * 1024
}

#[test]
fn own_process_probe_is_isolated() {
    println!("probe-outer {}", std::process::id());
    let Some(own) = in_own_process("unit::boolean_regression_tests::own_process_probe_is_isolated") else {
        println!("probe-parent {}", std::process::id());
        return;
    };
    println!("probe-child {}", std::process::id());
    own.measuring();
    println!("probe-done");
}

/// any leaked value, including empty, takes the child branch. An open stdin hangs; `/dev/null` skips isolation.
#[test]
fn own_process_leaked_env_does_not_hang_or_drop_isolation() {
    let probe = "unit::boolean_regression_tests::own_process_probe_is_isolated";
    let spawn = |value: &str, stdin: std::process::Stdio| {
        std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", probe, "--nocapture", "--test-threads=1"])
            .env("SOLIDCRAFT_TEST_OWN_PROCESS", value)
            .stdin(stdin)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap()
    };
    // Never written: the child branch blocks in `measuring`.
    let leaked = "1";
    let mut hung = spawn(leaked, std::process::Stdio::piped());
    let (status, stdout, stderr) = wait_child_output(&mut hung, std::time::Duration::from_secs(45));
    assert!(status.is_some(), "leaked SOLIDCRAFT_TEST_OWN_PROCESS={leaked:?} hung on an open stdin\nstdout:\n{stdout}\nstderr:\n{stderr}");
    for value in [leaked, "", probe, "zzzz"] {
        let mut child = spawn(value, std::process::Stdio::null());
        let (status, stdout, stderr) = wait_child_output(&mut child, std::time::Duration::from_secs(45));
        assert!(
            status.is_some_and(|s| s.success()) && stdout.contains("probe-parent"),
            "leaked SOLIDCRAFT_TEST_OWN_PROCESS={value:?} status {status:?}\nstdout:\n{stdout}\nstderr:\n{stderr}"
        );
    }
}

#[test]
#[ignore]
fn own_process_probe_when_ignored() {
    let Some(own) = in_own_process("unit::boolean_regression_tests::own_process_probe_when_ignored") else {
        println!("ignored-parent");
        return;
    };
    own.measuring();
    println!("ignored-child-ran");
}

/// an ignored test's child is spawned without `--ignored` or `--include-ignored`.
#[test]
fn own_process_ignored_child_runs() {
    let name = "unit::boolean_regression_tests::own_process_probe_when_ignored";
    for flag in ["--ignored", "--include-ignored"] {
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([flag, "--exact", name, "--nocapture", "--test-threads=1"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let (status, stdout, stderr) = wait_child_output(&mut child, std::time::Duration::from_secs(90));
        assert!(
            status.is_some_and(|s| s.success()) && stdout.contains("ignored-parent"),
            "flag {flag} status {status:?}\nstdout:\n{stdout}\nstderr:\n{stderr}"
        );
    }
}

/// a ~300 MiB high-water gap keeps the 1.1 GiB neighbour from raising the peak by a full gibibyte.
#[test]
fn own_process_neighbour_clears_a_high_water_gap() {
    let name = "unit::boolean_regression_tests::own_process_neighbour_clears_a_high_water_gap";
    if std::env::var_os("SOLIDCRAFT_GAP_INNER").is_none() {
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name, "--nocapture", "--test-threads=1"])
            .env("SOLIDCRAFT_GAP_INNER", "1")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let (status, stdout, stderr) = wait_child_output(&mut child, std::time::Duration::from_secs(120));
        assert!(status.is_some_and(|s| s.success()), "high-water gap child status {status:?}\nstdout:\n{stdout}\nstderr:\n{stderr}");
        return;
    }

    let bump = vec![1u8; 300 << 20];
    std::hint::black_box(&bump);
    drop(bump);
    let status = match std::fs::read_to_string("/proc/self/status") {
        Ok(status) => status,
        Err(_) => return,
    };
    let hwm = vm_kib_bytes(&status, "VmHWM:");
    let rss = vm_kib_bytes(&status, "VmRSS:");
    let gap = hwm.saturating_sub(rss);
    assert!(gap > 200 << 20, "high-water gap is {} MB", gap >> 20);

    let Some(own) = in_own_process(name) else { return };
    let self_status = std::fs::read_to_string("/proc/self/status").unwrap();
    let ppid: u64 = self_status.lines().find_map(|line| line.strip_prefix("PPid:")).unwrap().trim().parse().unwrap();
    let parent = std::fs::read_to_string(format!("/proc/{ppid}/status")).unwrap();
    let hwm_before = vm_kib_bytes(&parent, "VmHWM:");
    let rss_before = vm_kib_bytes(&parent, "VmRSS:");
    let parent_gap = hwm_before.saturating_sub(rss_before);
    assert!(parent_gap > 200 << 20, "parent high-water gap is {} MB", parent_gap >> 20);
    own.measuring();
    let parent = std::fs::read_to_string(format!("/proc/{ppid}/status")).unwrap();
    let hwm_after = vm_kib_bytes(&parent, "VmHWM:");
    let rss_after = vm_kib_bytes(&parent, "VmRSS:");
    let peak = hwm_after.saturating_sub(hwm_before);
    let resident = rss_after.saturating_sub(rss_before);
    assert!(peak >= (1 << 30), "neighbour raised the peak by {} MB and the resident by {} MB", peak >> 20, resident >> 20);
}

#[test]
fn own_process_memory_bound_counts_resident_growth() {
    let err = own_work_memory_error(10 << 30, 1 << 30, (10 << 30) + (200 << 20), (1 << 30) + (1100 << 20));
    assert!(err.is_some(), "1100 MB resident growth must fail the 1 GiB bound when the peak moves only 200 MB, got {err:?}");
    assert!(own_work_memory_error(100 << 20, 80 << 20, 140 << 20, 110 << 20).is_none());
    assert!(own_work_memory_error(0, 0, 1 << 30, 0).is_some());
}

const PROBE: &str = "unit::boolean_regression_tests::own_process_probe_is_isolated";

/// The helper reads both pipes while the child runs: a child that writes far more than a pipe holds
/// (64 KiB), bytes that are not UTF-8 included, to both of them, neither blocks nor loses output.
/// Read only after the exit, as the helper once did, it waits on a full pipe until the limit
/// kills it. The limit is only how a hang is noticed.
#[test]
fn own_process_helper_drains_large_and_non_utf8_output() {
    let name = "unit::boolean_regression_tests::own_process_helper_drains_large_and_non_utf8_output";
    if std::env::var_os("SOLIDCRAFT_LARGE_PIPE_PROBE").is_some() {
        use std::io::Write;
        let payload = vec![b'a'; 256 * 1024];
        let mut out = std::io::stdout().lock();
        out.write_all(b"\xff\n").unwrap();
        out.write_all(&payload).unwrap();
        out.flush().unwrap();
        let mut err = std::io::stderr().lock();
        err.write_all(b"\xfe\n").unwrap();
        err.write_all(&payload).unwrap();
        err.flush().unwrap();
        return;
    }
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "--nocapture", "--test-threads=1", "--", name])
        .env("SOLIDCRAFT_LARGE_PIPE_PROBE", "1")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let (status, stdout, stderr) = wait_child_output(&mut child, std::time::Duration::from_secs(60));
    assert!(
        status.is_some_and(|s| s.success()),
        "status {status:?} (None: it blocked on a full pipe), stdout {} B, stderr {} B",
        stdout.len(),
        stderr.len()
    );
    assert!(stdout.len() >= 256 * 1024 && stdout.contains('\u{FFFD}'), "stdout is {} B", stdout.len());
    assert!(stderr.len() >= 256 * 1024 && stderr.contains('\u{FFFD}'), "stderr is {} B", stderr.len());
}

/// A child that outlives its limit is killed and reaped, and what it wrote so far is returned.
#[cfg(unix)]
#[test]
fn own_process_helper_kills_and_reaps_a_child_past_its_limit() {
    let mut child = std::process::Command::new("sh")
        .args(["-c", "echo started; exec sleep 1000"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let (status, stdout, _) = wait_child_output(&mut child, std::time::Duration::ZERO);
    assert!(status.is_none(), "{status:?}");
    // Reaped: a second wait finds the status already taken, with no process left to signal.
    assert!(child.try_wait().unwrap().is_some_and(|s| !s.success()));
    assert!(stdout.is_empty() || stdout == "started\n", "{stdout:?}");
}

/// The `/proc` readings refuse a number that would overflow instead of wrapping to a small one.
#[test]
fn own_process_proc_readings_refuse_an_overflowing_number() {
    assert_eq!(proc_status_bytes("VmHWM:\t18446744073709551615 kB\n", "VmHWM"), None);
    assert_eq!(proc_status_bytes("VmHWM:\t64 kB\n", "VmHWM"), Some(65536));
}

/// A fresh temp dir for one own-process regression run.
fn own_process_scratch(label: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("solidcraft-own-process-test-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A proof left by a dead parent, in the old form (the bare name) and the new (a dead pid), plus a
/// leaked nonce: the top-level process is not a child. It runs as a parent, with isolation.
#[test]
fn own_process_stale_proof_with_a_leaked_nonce_is_not_a_child() {
    let dir = own_process_scratch("stale");
    let nonce = "0123456789abcdef0123456789abcdef";
    for body in [PROBE.to_string(), format!("2147483646\n{PROBE}")] {
        std::fs::write(dir.join(format!("solidcraft-own-process-{nonce}")), &body).unwrap();
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", PROBE, "--nocapture", "--test-threads=1"])
            .env("TMPDIR", &dir)
            .env(OWN_PROCESS, nonce)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let (status, stdout, stderr) = wait_child_output(&mut child, std::time::Duration::from_secs(90));
        assert!(
            status.is_some_and(|s| s.success()) && stdout.contains("probe-parent"),
            "stale proof {body:?}: status {status:?}\nstdout:\n{stdout}\nstderr:\n{stderr}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `--ignored` as the value of `--skip` is not the flag: the child still runs the test.
#[test]
fn own_process_skip_value_ignored_is_not_the_flag() {
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", PROBE, "--skip", "--ignored", "--nocapture", "--test-threads=1"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let (status, stdout, stderr) = wait_child_output(&mut child, std::time::Duration::from_secs(90));
    assert!(status.is_some_and(|s| s.success()) && stdout.contains("probe-parent"), "status {status:?}\nstdout:\n{stdout}\nstderr:\n{stderr}");
}

/// A child that cannot read its proof (here a umask without owner read) fails with a message and
/// spawns nothing. The run is capped: the proofs in its own temp dir are counted, and past three
/// the whole process group is killed (the chain once ran to 8,000 processes).
#[cfg(unix)]
#[test]
fn own_process_child_with_an_unreadable_proof_fails_and_does_not_respawn() {
    use std::os::unix::process::CommandExt;
    let dir = own_process_scratch("unreadable");
    let mut child = std::process::Command::new("sh")
        .arg("-c")
        .arg(r#"umask 0477; exec "$0" --exact "$1" --nocapture --test-threads=1"#)
        .arg(std::env::current_exe().unwrap())
        .arg(PROBE)
        .env("TMPDIR", &dir)
        .env_remove(OWN_PROCESS)
        .env_remove(OWN_PROCESS_DEPTH)
        .process_group(0)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let group = child.id();
    let (out, err) = (drain_pipe(child.stdout.take()), drain_pipe(child.stderr.take()));
    let start = std::time::Instant::now();
    let (mut status, mut runaway) = (None, false);
    while status.is_none() {
        status = child.try_wait().unwrap();
        let proofs = std::fs::read_dir(&dir).map_or(0, |entries| entries.count());
        if status.is_none() && (proofs > 3 || start.elapsed() > std::time::Duration::from_secs(60)) {
            runaway = true;
            let _ = std::process::Command::new("kill").args(["-KILL", "--", &format!("-{group}")]).status();
            let _ = child.kill();
            status = child.wait().ok();
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let _ = child.wait();
    let proofs = std::fs::read_dir(&dir).map_or(0, |entries| entries.count());
    let (stdout, stderr) = (out.join().unwrap_or_default(), err.join().unwrap_or_default());
    let as_root = std::process::Command::new("id").arg("-u").output().is_ok_and(|out| out.stdout.starts_with(b"0"));
    let _ = std::fs::remove_dir_all(&dir);
    assert!(!runaway, "the own-process chain kept spawning (killed)\nstdout:\n{stdout}\nstderr:\n{stderr}");
    // Root reads the proof whatever the mode, so only a user can see the failure.
    if !as_root {
        assert!(
            status.is_some_and(|s| !s.success()) && format!("{stdout}{stderr}").contains("cannot verify its proof"),
            "status {status:?}, {proofs} proofs\nstdout:\n{stdout}\nstderr:\n{stderr}"
        );
    }
}

/// Two own-process tests in one process leave a neighbour of about 1.1 GiB each, not a second of
/// 2.1 GiB: the first one's freed neighbour is not counted again in the peak-minus-resident gap.
#[test]
fn own_process_second_neighbour_does_not_grow() {
    let name = "unit::boolean_regression_tests::own_process_second_neighbour_does_not_grow";
    if std::env::var_os("SOLIDCRAFT_NEIGHBOUR_INNER").is_none() {
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name, "--nocapture", "--test-threads=1"])
            .env("SOLIDCRAFT_NEIGHBOUR_INNER", "1")
            .env_remove(OWN_PROCESS)
            .env_remove(OWN_PROCESS_DEPTH)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let (status, stdout, stderr) = wait_child_output(&mut child, std::time::Duration::from_secs(180));
        assert!(status.is_some_and(|s| s.success()), "status {status:?}\nstdout:\n{stdout}\nstderr:\n{stderr}");
        return;
    }
    if let Some(own) = in_own_process(name) {
        own.measuring();
        return;
    }
    assert!(in_own_process(name).is_none());
    let Ok(status) = std::fs::read_to_string("/proc/self/status") else { return };
    let hwm = vm_kib_bytes(&status, "VmHWM:");
    assert!(hwm < 1800 << 20, "the second neighbour raised this process's peak to {} MB", hwm >> 20);
}

/// Runs a command, panicking with its error.
fn exec(s: &mut Session, command: &str, params: Value) -> Value {
    s.execute(command, &params).unwrap_or_else(|error| panic!("{command} {params}: {error}"))
}

/// #11393: two prisms standing on the plane z = 10, one on each side, whose spline edges there
/// are almost the same curve (the upper profile's middle control point 1e-4 mm higher, so the
/// edges are at most 5e-5 mm apart). Their join failed (status 1001). It joins into one closed
/// body, and as the prisms only touch along that plane, the join's volume is the sum of the two.
#[test]
fn two_prisms_touching_along_near_coincident_spline_edges_join() {
    let mut s = crate::session();
    for (offset, middle, name) in [(0.0, 9.0, "A"), (10.0, 9.0001, "B")] {
        exec(&mut s, "sketch.create", json!({"plane": "XY", "offset": offset}));
        exec(&mut s, "sketch.spline.control_point", json!({"points": [[0, 0], [2, 6], [8, middle], [14, 6], [16, 0]]}));
        exec(&mut s, "sketch.line", json!({"points": [[16, 0], [0, 0]]}));
        exec(&mut s, "sketch.finish", json!({}));
        exec(&mut s, "solid.extrude", json!({"distance": "10", "operation": "new", "body_name": name}));
    }
    let (a, b) = (volume(&s, "A"), volume(&s, "B"));
    exec(&mut s, "solid.combine", json!({"target": "A", "tools": ["B"], "operation": "join"}));
    let st = s.model.state();
    assert_eq!(st.bodies.len(), 1);
    assert!(st.body("A").unwrap().body.validity().is_empty(), "{:?}", st.body("A").unwrap().body.validity());
    let joined = volume(&s, "A");
    assert!((joined - (a + b)).abs() < 1e-6 * (a + b), "{joined} vs {a} + {b}");
}

/// The outline of #19258 and #19260 (a stress-corpus part): eight cubic control-point splines
/// closed round the origin, through (1200, 0), (909, 606), (0, 720), (-909, 606), (-1200, 0),
/// (-789, -526), (0, -880) and (789, -526), padded 1000 mm.
fn spline_pad(s: &mut Session) {
    let spans: [[[f64; 2]; 4]; 8] = [
        [[1200.0, 0.0], [1189.6918583665367, 309.4500397569905], [1079.083192535555, 504.4243896495235], [909.0, 606.0]],
        [[909.0, 606.0], [677.2153236904834, 744.4244358013509], [334.97761651681634, 709.3935381528902], [0.0, 720.0]],
        [[0.0, 720.0], [-334.9776165168165, 730.6064618471098], [-662.6951423767825, 786.8502831897902], [-909.0, 606.0]],
        [[-909.0, 606.0], [-1089.738076341297, 473.29237659005753], [-1226.638696405886, 212.91908804452765], [-1200.0, 0.0]],
        [[-1200.0, 0.0], [-1173.54822876461, -211.4250233114752], [-985.8442169600575, -376.0594868948474], [-789.0, -526.0]],
        [[-789.0, -526.0], [-533.9912952363893, -720.2456660857597], [-263.64275738845066, -889.8307535684761], [0.0, -880.0]],
        [[0.0, -880.0], [263.64275738845066, -870.1692464315238], [520.5797343174133, -680.9226518118551], [789.0, -526.0]],
        [[789.0, -526.0], [996.1967584929247, -406.4133838742908], [1210.2358088472424, -307.2786121255424], [1200.0, 0.0]],
    ];
    exec(s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
    for points in spans {
        exec(s, "sketch.spline.control_point", json!({"points": points}));
    }
    exec(s, "sketch.finish", json!({}));
    exec(s, "solid.extrude", json!({"sketch": "Outline", "distance": "1000 mm", "operation": "new", "body_name": "Body1"}));
}

/// A circle of radius `r` about (x, y) on the level z, cut `depth` mm down into the body.
fn blind_cut(s: &mut Session, name: &str, (x, y, z): (f64, f64, f64), r: f64, depth: f64) {
    exec(s, "sketch.create", json!({"plane": {"origin": [x, y, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
    exec(s, "sketch.circle.center", json!({"center": [0, 0], "radius": r}));
    exec(s, "sketch.finish", json!({}));
    exec(s, "solid.extrude", json!({"distance": depth, "direction": "negative", "operation": "cut", "name": name}));
}

/// The Pocket of #19258 and #19260: a 75 mm radius circle about (1124.99998, 0) cut 500 mm down
/// from z = 500, its rim passing the outline's vertex at (1200, 0) 2e-5 mm inside it. The tool
/// is the outline's material but for a sliver beside that vertex, so the cut takes the tool's
/// cylinder, π 75² 500 mm³, less that sliver: under 0.1 % of it. The body stays one closed body.
fn assert_pocket_takes_its_cylinder(s: &Session, before: f64, what: &str) {
    let st = s.model.state();
    assert_eq!(st.bodies.len(), 1, "{what}: one body, not pieces of the tool");
    let body = &st.body("Body1").unwrap().body;
    assert!(body.validity().is_empty(), "{what}: {:?}", body.validity());
    let removed = before - volume(s, "Body1");
    let cylinder = std::f64::consts::PI * 75.0 * 75.0 * 500.0;
    assert!(removed <= cylinder * (1.0 + 1e-9) && removed > cylinder * 0.999, "{what}: removed {removed} of {cylinder}");
}

/// #19258: the blind Pocket into the spline pad was refused, "it would remove all of `Body1`,
/// which the tools do not cover".
#[test]
fn a_blind_cut_whose_rim_grazes_a_spline_outlines_vertex_takes_only_its_cylinder() {
    let mut s = crate::session();
    spline_pad(&mut s);
    let before = volume(&s, "Body1");
    blind_cut(&mut s, "Pocket", (1124.99998, 0.0, 500.0), 75.0, 500.0);
    assert_pocket_takes_its_cylinder(&s, before, "#19258");
}

/// #19260: the same Pocket after a 65 mm radius hole about (-1072, -190) cut 400 mm down from
/// z = 600 and patterned three times 190 mm along X left two small cylinders in place of the
/// body, with no error. One body stays, less the Pocket's cylinder.
#[test]
fn a_blind_cut_after_a_hole_pattern_keeps_the_spline_body() {
    let mut s = crate::session();
    spline_pad(&mut s);
    blind_cut(&mut s, "Hole1", (-1072.0, -190.0, 600.0), 65.0, 400.0);
    exec(&mut s, "solid.pattern.rectangular", json!({"features": ["Hole1"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 190}));
    assert_eq!(s.model.state().bodies.len(), 1);
    let before = volume(&s, "Body1");
    blind_cut(&mut s, "Pocket", (1124.99998, 0.0, 500.0), 75.0, 500.0);
    assert_pocket_takes_its_cylinder(&s, before, "#19260");
}

/// A ring that carries four diagonal ribs joins a tube with four diagonal ribs of the same
/// thickness. One side of one tube rib is rounded 0.5 mm where it meets the bore. The ribs' sides
/// coincide at z = -60 and z = -40. The control cases have no round, ring ribs 3.5 mm thick, or the
/// ring at z = -120, where the ribs do not meet.
#[test]
fn a_rounded_tube_rib_root_joins_a_ring_with_the_same_ribs() {
    // The control cases: a miss here panics before the joins of coinciding ribs.
    for (z, tr, fillet) in [(-60.0, 3.0, false), (-60.0, 3.5, true), (-120.0, 3.0, true)] {
        ribbed_ring_join(z, tr, fillet).unwrap_or_else(|e| panic!("Z={z} TR={tr} fillet={fillet}: {e}"));
    }
    let mut refused = Vec::new();
    for (z, tr, fillet) in [(-60.0, 3.0, true), (-40.0, 3.0, true)] {
        if let Err(e) = ribbed_ring_join(z, tr, fillet) {
            refused.push(format!("Z={z} TR={tr} fillet={fillet}: {e}"));
        }
    }
    assert!(refused.is_empty(), "join must return Ok: {refused:?}");
}

/// A 0.0001 mm round on the same bore-root edge is valid input. It must leave the tube
/// valid, and the ring at z = -40 with 3 mm ribs must join. The round's own volume delta is
/// about 2e-7 mm³, so the 0.05 mm³ tolerance on the unrounded closed form still covers it.
#[test]
fn a_tiny_rib_root_round_leaves_a_valid_tube_the_ring_joins() {
    let z = -40.0;
    let tr = 3.0;
    let mut s = crate::session();
    tube_with_diagonal_ribs(&mut s, None).unwrap_or_else(|e| panic!("{e}"));
    let sharp_faces = s.model.state().body("Tube").expect("Tube").body.face_count();
    let fillet = s.execute("solid.fillet", &json!({"body": "Tube", "radius": "0.0001 mm", "edges": [bore_root_point()]}));
    assert!(fillet.is_ok(), "fillet: {fillet:?}");
    let tube = s.model.state().body("Tube").expect("Tube").body.clone();
    assert!(tube.validity().is_empty(), "Tube after fillet: {:?}", tube.validity());
    assert_eq!(tube.face_count(), sharp_faces + 1, "the round adds one face");
    ring_with_diagonal_ribs(&mut s, z, tr).unwrap_or_else(|e| panic!("{e}"));
    let joined = s.execute("solid.combine", &json!({"target": "Tube", "tools": ["Ring"], "operation": "join"}));
    assert!(joined.is_ok(), "join Ring into Tube: {joined:?}");
    let state = s.model.state();
    let names: Vec<&str> = state.bodies.iter().map(|b| b.name.as_str()).collect();
    assert_eq!(names, ["Tube"], "bodies {names:?}");
    let body = &state.body("Tube").unwrap().body;
    assert!(body.validity().is_empty(), "{:?}", body.validity());
    let measured = solidcraft_kernel::measure(body).unwrap();
    assert_eq!(measured.measured_by, "smlib");
    let want = ribbed_tube_and_ring_volume(z, tr);
    let got = measured.volume;
    assert!((got - want).abs() < 0.05, "volume {got}, closed form {want}");
}

fn step(s: &mut Session, command: &str, params: Value) -> Result<(), String> {
    s.execute(command, &params).map(|_| ()).map_err(|e| format!("{command}: {e}"))
}

/// Rectangle in the sketch of a YZ revolve: sketch x is world +Y (radius), sketch y is world +Z.
fn annulus_profile(ri: f64, ro: f64, z0: f64, z1: f64) -> Value {
    json!([[ri, z0], [ro, z0], [ro, z1], [ri, z1]])
}

/// Corners of one diagonal rib, rotated `angle_deg` from +X. Local x runs along the diagonal
/// from `r0` to `r1`; local y is across the thickness.
fn rib_points(angle_deg: f64, r0: f64, r1: f64, thickness: f64) -> Vec<[f64; 2]> {
    let half = thickness / 2.0;
    let t = angle_deg.to_radians();
    let (c, s) = (t.det_cos(), t.det_sin());
    // Six decimals, as a typed sketch point has, so the ribs' sides coincide only to that precision.
    let at = |x: f64, y: f64| [((x * c - y * s) * 1.0e6).round() / 1.0e6, ((x * s + y * c) * 1.0e6).round() / 1.0e6];
    vec![at(r0, -half), at(r1, -half), at(r1, half), at(r0, half)]
}

fn revolve_annulus(s: &mut Session, name: &str, ri: f64, ro: f64, z0: f64, z1: f64) -> Result<(), String> {
    let sketch = format!("{name}Profile");
    step(s, "sketch.create", json!({"plane": "YZ", "name": sketch}))?;
    step(s, "sketch.line", json!({"points": annulus_profile(ri, ro, z0, z1), "closed": true, "infer": false}))?;
    step(s, "sketch.finish", json!({}))?;
    step(s, "solid.revolve", json!({"sketch": sketch, "axis": "Z", "angle": "360 deg", "operation": "new", "body_name": name}))
}

fn join_diagonal_ribs(s: &mut Session, target: &str, tag: &str, z_plane: f64, depth: f64, r0: f64, r1: f64, thickness: f64) -> Result<(), String> {
    for k in 0..4 {
        let sketch = format!("{tag}{k}");
        let body = format!("{tag}Body{k}");
        let angle = 45.0 + 90.0 * (k as f64);
        step(s, "sketch.create", json!({"plane": {"origin": [0, 0, z_plane], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": sketch}))?;
        step(s, "sketch.line", json!({"points": rib_points(angle, r0, r1, thickness), "closed": true, "infer": false}))?;
        step(s, "sketch.finish", json!({}))?;
        step(s, "solid.extrude", json!({"sketch": sketch, "distance": depth, "direction": "negative", "operation": "new", "body_name": body}))?;
        step(s, "solid.combine", json!({"target": target, "tools": [body], "operation": "join"}))?;
    }
    Ok(())
}

/// Point on the 45° tube rib's positive-thickness side where that side meets the bore, at z = -40.
/// `w` is the local radial coordinate of the bore on that side; `h` is cos 45° = sin 45°.
fn bore_root_point() -> [f64; 3] {
    let w = (22.0_f64 * 22.0 - 1.5 * 1.5).sqrt();
    let h = 0.5_f64.sqrt();
    let round4 = |v: f64| (v * 10_000.0).round() / 10_000.0;
    [round4(h * (w - 1.5)), round4(h * (w + 1.5)), -40.0]
}

fn ribbed_ring_join(z: f64, tr: f64, fillet: bool) -> Result<(), String> {
    let mut s = crate::session();
    tube_with_diagonal_ribs(&mut s, fillet.then_some("0.5 mm"))?;
    ring_with_diagonal_ribs(&mut s, z, tr)?;
    s.execute("solid.combine", &json!({"target": "Tube", "tools": ["Ring"], "operation": "join"}))
        .map_err(|e| format!("join Ring into Tube: {e}"))?;
    check_joined_tube(&s, z, tr, fillet);
    Ok(())
}

/// Tube (annulus 22..25, from z = 0 to -300) and four 3 mm diagonal ribs. `bore_root_radius`
/// rounds the bore-root edge; `None` leaves it sharp.
fn tube_with_diagonal_ribs(s: &mut Session, bore_root_radius: Option<&str>) -> Result<(), String> {
    revolve_annulus(s, "Tube", 22.0, 25.0, 0.0, -300.0)?;
    join_diagonal_ribs(s, "Tube", "TubeRib", 0.0, 80.0, 19.5, 22.5, 3.0)?;
    if let Some(radius) = bore_root_radius {
        step(s, "solid.fillet", json!({"body": "Tube", "radius": radius, "edges": [bore_root_point()]}))?;
    }
    Ok(())
}

fn ring_with_diagonal_ribs(s: &mut Session, z: f64, tr: f64) -> Result<(), String> {
    revolve_annulus(s, "Ring", 5.0, 19.5, z, z - 20.0)?;
    join_diagonal_ribs(s, "Ring", "RingRib", z - 14.0, 6.0, 16.5, 23.5, tr)
}

fn check_joined_tube(s: &Session, z: f64, tr: f64, fillet: bool) {
    let state = s.model.state();
    let names: Vec<&str> = state.bodies.iter().map(|b| b.name.as_str()).collect();
    assert_eq!(names, ["Tube"], "Z={z} TR={tr} fillet={fillet}: bodies {names:?}");
    let body = &state.body("Tube").unwrap().body;
    assert!(body.validity().is_empty(), "Z={z} TR={tr} fillet={fillet}: {:?}", body.validity());
    let measured = solidcraft_kernel::measure(body).unwrap();
    assert_eq!(measured.measured_by, "smlib");
    let want = ribbed_tube_and_ring_volume(z, tr);
    let got = measured.volume;
    let want = if fillet { want + rib_root_round_volume(0.5, z, tr) } else { want };
    assert!((got - want).abs() < 0.05, "Z={z} TR={tr} fillet={fillet}: volume {got}, closed form {want}");
}

/// Closed form, in mm³, of the material a round of radius `r` adds in the corner between the 45° tube rib's
/// side (local y = 1.5) and the bore (radius 22) over the rib's 80 mm. The corner is internal, so the round fills it.
/// The round's axis is at `c = (sqrt((22-r)²-(1.5+r)²), 1.5+r)`, at radius 22-r. It meets the side at
/// `(c.x, 1.5)` and the bore at `22/(22-r)*c`. The section is the quadrilateral of those two points, the corner
/// and `c`, plus the bore's segment between the corner and the round's bore contact (subtending `theta`), less the round's
/// sector, whose angle is 90° plus the axis's own angle `beta` off the rib's local x.
/// A ring rib 3.5 mm thick (half 1.75) covers the strip of it below `y = 1.75`, for its 6 mm height. The strip's area is
/// the integral of `sqrt(22²-y²) - c.x - sqrt(r²-(y-1.5-r)²)` from 1.5 to 1.75, from the primitives
/// `(y*sqrt(22²-y²) + 22²*asin(y/22))/2` and `(u*sqrt(r²-u²) + r²*asin(u/r))/2`, with `u = y-1.5-r` going from -r to 0.25-r.
/// A ring rib 3 mm thick has its side in the tube rib's, so it covers nothing; at z = -120 the ring rib is below the ribs.
fn rib_root_round_volume(r: f64, z: f64, tr: f64) -> f64 {
    let (bore, side) = (22.0_f64, 1.5_f64);
    let cy = side + r;
    let cx = ((bore - r).det_powi(2) - cy * cy).sqrt();
    let beta = (cy / cx).det_atan();
    let corner = ((bore * bore - side * side).sqrt(), side);
    let contact = (bore * beta.det_cos(), bore * beta.det_sin());
    let quad = [(cx, side), corner, contact, (cx, cy)];
    let twice: f64 = (0..4).map(|i| quad[i].0 * quad[(i + 1) % 4].1 - quad[(i + 1) % 4].0 * quad[i].1).sum();
    let theta = beta - (side / bore).det_asin();
    let segment = bore * bore / 2.0 * (theta - theta.det_sin());
    let sector = r * r / 2.0 * (std::f64::consts::FRAC_PI_2 + beta);
    let section = twice.abs() / 2.0 + segment - sector;
    let half = tr / 2.0;
    let covered = if half > side && z - 14.0 > -80.0 {
        let big = |y: f64| (y * (bore * bore - y * y).sqrt() + bore * bore * (y / bore).det_asin()) / 2.0;
        let small = |u: f64| (u * (r * r - u * u).max(0.0).sqrt() + r * r * (u / r).clamp(-1.0, 1.0).det_asin()) / 2.0;
        6.0 * (big(half) - big(side) - cx * (half - side) - (small(half - cy) - small(-r)))
    } else {
        0.0
    };
    80.0 * section - covered
}

/// Closed form with no fillet, in mm³. A rib's local x runs along the diagonal and local y
/// across its thickness. When a cylinder of radius `r` cuts both long sides of the rectangle
/// `|y| <= half`, `x >= xin` (the inner edge is inside the circle and the outer edge is outside),
/// the rectangle's area inside the cylinder is
/// `∫_{-half}^{half} (sqrt(r²-y²) - xin) dy = half*sqrt(r²-half²) + r²*asin(half/r) - xin*(2*half)`.
///
/// Tube wall: annulus 22..25, height 300. `V_ann = π*(25²-22²)*300`.
/// Tube ribs (x from 19.5 to 22.5, half-thickness 1.5, height 80) add only the bore; the rest
/// is already in the wall, and the outer corner `sqrt(22.5²+1.5²)` is inside r = 25.
/// `V_tube_ribs = 4*80*area(22, 19.5, 1.5)`.
/// Ring: annulus 5..19.5, height 20. `V_ring = π*(19.5²-5²)*20`.
/// Ring ribs: x from 16.5 to 23.5, half-thickness `a = TR/2` (1.5 or 1.75), height 6.
/// Full prisms `V_rr = 4*6*7*TR`. Both thicknesses still meet the cutting condition
/// (`sqrt(19.5²-a²) > 16.5`, `sqrt(22²-a²) > 16.5`) and stay inside the tube
/// (`sqrt(23.5²+a²) < 25`), and the inner edge is outside the ring's bore (`r > 5`).
/// Subtract the prism parts already counted:
/// inside the ring, `4*6*area(19.5, 16.5, a)`;
/// inside the tube wall, the rectangle outside r = 22, written as the strip `|y|<=a` from
/// x = 0 to x = 23.5 minus the part of that strip inside the circle. x in [0, 16.5] is inside
/// the circle, so it cancels: `4*6*(23.5*(2a) - (a*sqrt(22²-a²) + 22²*asin(a/22)))`;
/// overlapping a tube rib in the bore. The ring rib contains the tube rib's rectangle
/// (`TR >= 3`), so the shared section is `area(22, 19.5, 1.5)`. Ring ribs occupy [Z-20, Z-14]
/// and tube ribs [-80, 0]; that overlap has length Lz (6 at Z = -60 and Z = -40, 0 at Z = -120).
/// `V = V_ann + V_tube_ribs + V_ring + V_rr - ring_in_ring - ring_in_wall - 4*Lz*area(22, 19.5, 1.5)`.
/// Integration tolerance is 0.05 mm³. One missing tube rib changes the volume by hundreds of mm³;
/// a missing ring rib that a tube rib covers changes it by the least, 0.35 mm³ (`TR = 3`).
fn ribbed_tube_and_ring_volume(z: f64, tr: f64) -> f64 {
    let area = |r: f64, xin: f64, half: f64| half * (r * r - half * half).sqrt() + r * r * (half / r).det_asin() - xin * (2.0 * half);
    let pi = std::f64::consts::PI;
    let a = tr / 2.0;
    let v_ann = pi * (25.0 * 25.0 - 22.0 * 22.0) * 300.0;
    let v_tube_ribs = 4.0 * 80.0 * area(22.0, 19.5, 1.5);
    let v_ring = pi * (19.5 * 19.5 - 5.0 * 5.0) * 20.0;
    let v_rr = 4.0 * 6.0 * (23.5 - 16.5) * tr;
    let ring_in_ring = 4.0 * 6.0 * area(19.5, 16.5, a);
    let to_circle = a * (22.0 * 22.0 - a * a).sqrt() + 22.0 * 22.0 * (a / 22.0).det_asin();
    let ring_in_wall = 4.0 * 6.0 * (23.5 * (2.0 * a) - to_circle);
    let lz = ((z - 14.0).min(0.0) - (z - 20.0).max(-80.0)).max(0.0);
    let bore_overlap = 4.0 * lz * area(22.0, 19.5, 1.5);
    v_ann + v_tube_ribs + v_ring + v_rr - ring_in_ring - ring_in_wall - bore_overlap
}

/// Report #24466: replay the saved design's 50 mm ruled sheet, thickened by 5 mm on
/// one side, and its quarter-turn copy. Unlike #19957's symmetric 2 mm offset,
/// this covers an asymmetric offset and the saved construction-plane workflow.
/// The strips cross at the z axis, so their join must have one shell and consume
/// the copied tool when keep_tools is false.
#[test]
fn join_thickened_twisted_loft_and_rotated_copy() {
    let doc = solidcraft_doc::Document::from_json(r#"{"features":[{"id":1,"name":"Sketch1","plane":{"name":"XY","type":"origin"},"sketch":{"constraints":[{"id":"k1","l":0,"p":0,"type":"midpoint"}],"counters":{"k":1,"l":1},"curves":[{"a":1,"b":2,"construction":false,"id":"l1","type":"line"}],"points":[{"fixed":true,"id":"origin","pos":[0.0,0.0]},{"fixed":false,"id":"l1.start","pos":[25.0,0.0]},{"fixed":false,"id":"l1.end","pos":[-25.0,0.0]}]},"suppressed":false,"type":"sketch"},{"id":2,"name":"Plane1","param_names":["d1"],"plane":{"base":{"name":"XY","type":"origin"},"distance":"100","type":"offset"},"suppressed":false,"type":"construction_plane"},{"id":3,"name":"Sketch2","plane":{"feature":2,"type":"construction"},"sketch":{"constraints":[{"id":"k1","l":0,"p":0,"type":"midpoint"}],"counters":{"k":1,"l":1},"curves":[{"a":1,"b":2,"construction":false,"id":"l1","type":"line"}],"points":[{"fixed":true,"id":"origin","pos":[0.0,0.0]},{"fixed":false,"id":"l1.start","pos":[0.0,25.0]},{"fixed":false,"id":"l1.end","pos":[0.0,-25.0]}]},"suppressed":false,"type":"sketch"},{"body_names":["Body1"],"faced":true,"id":4,"name":"SurfaceLoft1","sections":[{"curves":["l1"],"sketch":1},{"curves":["l1"],"sketch":3}],"stays_surface":true,"suppressed":false,"type":"surface_loft"},{"bodies":["Body1"],"body_names":["Body2"],"id":5,"name":"Thicken1","operation":"new_body","param_names":["d2"],"suppressed":false,"symmetric":false,"thickness":"5","type":"thicken"},{"angle":"-90 deg","bodies":["Body2"],"body_names":["Body2 (2)"],"copy":true,"copy_frames":[[[1.0,0.0,0.0,0.0],[0.0,1.0,0.0,0.0],[0.0,0.0,1.0,0.0],[0.0,0.0,0.0,1.0]]],"id":6,"name":"Move1","origin":["0 mm","0 mm","50 mm"],"param_names":["d3","d4","d5","d6"],"rotate_axis":[0.0,0.0,1.0],"suppressed":false,"translate":["0 mm","0 mm","0 mm"],"type":"move"}],"format":"solidcraft/75","name":"Boolean_failure","next_component_color_index":0,"next_id":7,"params":[],"reserved_body_names":["Body1","Body2"],"units":"mm","visibility":{"hidden_bodies":["Body1"],"hidden_occurrences":[],"hidden_origin":[],"hidden_sketches":[],"shown_sketches":[]}}"#).unwrap();
    let mut s = crate::session_new(doc);
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    s.execute("solid.combine", &json!({"target": "Body2", "tools": ["Body2 (2)"], "operation": "join", "keep_tools": false})).unwrap();
    let state = s.model.state();
    let body = &state.body("Body2").unwrap().body;
    assert!(body.validity().is_empty(), "{:?}", body.validity());
    assert_eq!(body.shell_count(), 1);
    assert!(state.body("Body2 (2)").is_none());
}

/// #25609: picking two adjacent regions split by a line that crosses a fit-point spline between
/// two of its fit points extrudes cleanly as one valid solid (both `new` and `join` onto a base
/// body), matching the combined volume of extruding the two regions separately.
#[test]
fn extruding_two_regions_split_across_a_fit_spline_between_fit_points() {
    let build_sketch = |s: &mut Session| {
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        s.execute("sketch.spline.fit_point", &json!({"points": [[-6, 1], [0, 0], [10, 3], [20, 4.5], [30, 3], [39, 0.5], [41, -0.5], [44, -2]]}))
            .unwrap();
        s.execute("sketch.line", &json!({"points": [[44, -2], [49, -2], [49, 20], [-11, 20], [-6, 1]]})).unwrap();
        s.execute("sketch.line", &json!({"points": [[0, 0], [41, 0]]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
    };

    // Baseline: extrude each region alone and sum their volumes.
    let mut sum_vol = 0.0;
    for pt in [[20.0, 12.0], [20.0, 2.0]] {
        let mut s = crate::session();
        build_sketch(&mut s);
        s.execute("solid.extrude", &json!({"profiles": [{"point": pt}], "distance": 10, "operation": "new", "body_name": "Part"})).unwrap();
        sum_vol += volume(&s, "Part");
    }

    // Joint pick as `new` (exact #25609 repro).
    let mut s_new = crate::session();
    build_sketch(&mut s_new);
    s_new
        .execute(
            "solid.extrude",
            &json!({"profiles": [{"point": [20, 12]}, {"point": [20, 2]}], "distance": 10, "operation": "new", "body_name": "Part"}),
        )
        .unwrap();
    let state = s_new.model.state();
    assert_eq!(state.bodies.len(), 1);
    let body = state.body("Part").unwrap();
    assert!(body.body.validity().is_empty(), "{:?}", body.body.validity());
    let vol_new = volume(&s_new, "Part");
    assert!((vol_new - sum_vol).abs() < 1e-4, "new volume {vol_new} vs separate sum {sum_vol}");

    // Joint pick as `join` onto a base plate under the sketch.
    let mut s_join = crate::session();
    s_join.execute("solid.box", &json!({"length": 80, "width": 40, "height": 5, "corner": [-20, -10, -5], "body_name": "Base"})).unwrap();
    let base_vol = 80.0 * 40.0 * 5.0;
    build_sketch(&mut s_join);
    s_join
        .execute(
            "solid.extrude",
            &json!({"profiles": [{"point": [20, 12]}, {"point": [20, 2]}], "distance": 10, "operation": "join", "targets": ["Base"]}),
        )
        .unwrap();
    let state_join = s_join.model.state();
    assert_eq!(state_join.bodies.len(), 1);
    let joined = state_join.body("Base").unwrap();
    assert!(joined.body.validity().is_empty(), "{:?}", joined.body.validity());
    let vol_join = volume(&s_join, "Base");
    assert!((vol_join - (base_vol + sum_vol)).abs() < 1e-4, "join volume {vol_join} vs {}", base_vol + sum_vol);
}

/// #22139: the lower plate meets the upper one at z = 0, with its first sketch corner
/// shifted by 2e-5 mm in both directions. The original public sketch/extrude path must
/// join them, including the first extrusion's rebuilt operand, as one closed body.
#[test]
fn joining_thin_plates_with_a_slightly_shifted_corner_builds() {
    let mut s = crate::session();
    let d = 2e-5;
    for (command, params) in [
        ("sketch.create", json!({"plane": "XY", "name": "Top sketch"})),
        ("sketch.line", json!({"points": [[0, 0], [70, 0], [70, 35], [0, 35], [0, 0]]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"distance": 0.3, "operation": "new", "name": "Top", "body_name": "Plate"})),
        ("sketch.create", json!({"plane": {"origin": [0, 0, -0.6], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Lower sketch"})),
        ("sketch.line", json!({"points": [[d, d], [70, 0], [70, 35], [0, 35], [d, d]]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"distance": 0.6, "operation": "join", "name": "Lower"})),
    ] {
        let result = s.execute(command, &params);
        assert!(result.is_ok(), "{command}: {result:?}");
    }
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.as_ref()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    let state = s.model.state();
    assert_eq!(state.bodies.len(), 1);
    let body = &state.body("Plate").unwrap().body;
    let validity = body.validity();
    assert!(validity.is_empty(), "{validity:?}");

    // Shoelace removes d*(70+35)/2 from the lower rectangle's area. The plates'
    // interiors do not overlap, so their volumes add. Use measure's documented
    // 1e-8 relative integration accuracy (kernel/src/measure.rs), not a fitted bound.
    let expected = 70.0 * 35.0 * 0.3 + (70.0 * 35.0 - d * (70.0 + 35.0) / 2.0) * 0.6;
    let got = solidcraft_kernel::measure(body).unwrap().volume;
    assert!((got - expected).abs() <= 1e-8 * expected, "volume {got} vs {expected}");
}

/// A slot 6 × 1.5 mm with half-round ends, debossed 0.3 mm into a solid cylinder of radius
/// 30 and its floor edges chamfered 0.3 mm (the full depth, so the chamfers meet the rim),
/// cut from a revolved band (radii 29 to 30, z 11 to 19) whose outer face lies on the
/// cylinder's, keeping the cylinder. The cut leaves the band where the pocket is. With one
/// half-round end drawn as two quarter arcs the cut failed (tangency-labs/solidcraft#29265):
/// "boolean::merge::p2::make_faceuse: the radial sector search at a common edge found no
/// face use of the other operand".
#[test]
fn a_band_cut_by_a_cylinder_with_a_full_depth_chamfered_pocket_split_at_an_arc_builds() {
    const R: f64 = 30.0;
    const HEIGHT: f64 = 40.0;
    const DEPTH: f64 = 0.3;
    const HALF: f64 = 3.0;
    const ZLO: f64 = 14.25;
    const ZHI: f64 = 15.75;
    fn band_and_sleeve(split_end: bool) -> (f64, f64) {
        let (end, zc) = ((ZHI - ZLO) / 2.0, (ZHI + ZLO) / 2.0);
        let q = std::f64::consts::FRAC_1_SQRT_2 * end;
        let right_end = if split_end {
            vec![
                json!({"start": [HALF, ZLO], "end": [HALF + end, zc], "through": [HALF + q, zc - q]}),
                json!({"start": [HALF + end, zc], "end": [HALF, ZHI], "through": [HALF + q, zc + q]}),
            ]
        } else {
            vec![json!({"start": [HALF, ZLO], "end": [HALF, ZHI], "through": [HALF + end, zc]})]
        };
        let mut s = Session::default();
        let mut steps = vec![
            ("solid.cylinder", json!({"radius": R, "height": HEIGHT, "body_name": "Sleeve"})),
            ("sketch.create", json!({"plane": {"origin": [0, R, 0], "x_dir": [-1, 0, 0], "y_dir": [0, 0, 1]}})),
            ("sketch.line", json!({"points": [[-HALF, ZLO], [HALF, ZLO]]})),
        ];
        steps.extend(right_end.into_iter().map(|p| ("sketch.arc.three_point", p)));
        steps.extend([
            ("sketch.line", json!({"points": [[HALF, ZHI], [-HALF, ZHI]]})),
            ("sketch.arc.three_point", json!({"start": [-HALF, ZHI], "end": [-HALF, ZLO], "through": [-HALF - end, zc]})),
            ("sketch.finish", json!({})),
            ("solid.emboss", json!({"profiles": "all", "face": [0, R, zc], "depth": DEPTH, "mode": "deboss", "targets": ["Sleeve"]})),
            ("solid.chamfer", json!({"body": "Sleeve", "edges": [[0, R - DEPTH, ZLO]], "distance": "0.3 mm", "tangent_chain": true})),
            ("sketch.create", json!({"plane": "XZ"})),
            ("sketch.line", json!({"points": [[R - 1.0, -11], [R, -11], [R, -19], [R - 1.0, -19]], "closed": true})),
            ("sketch.finish", json!({})),
            (
                "solid.revolve",
                json!({"axis": "y", "angle": "360 deg", "operation": "new", "body_name": "Band", "profiles": [{"point": [R - 0.5, -15]}]}),
            ),
            ("solid.combine", json!({"operation": "cut", "target": "Band", "tools": ["Sleeve"], "keep_tools": true})),
        ]);
        for (command, params) in steps {
            let result = s.execute(command, &params);
            assert!(result.is_ok(), "split end {split_end}, {command}: {result:?}");
        }
        let state = s.model.state();
        for b in &state.bodies {
            assert!(b.body.validity().is_empty(), "split end {split_end}, {}: {:?}", b.name, b.body.validity());
        }
        (volume(&s, "Band"), volume(&s, "Sleeve"))
    }

    let (band, sleeve) = band_and_sleeve(true);
    let (band_whole_end, sleeve_whole_end) = band_and_sleeve(false);
    // Drawing a half-round end as two quarter arcs changes no geometry.
    assert!((band - band_whole_end).abs() < 1e-6, "band {band} vs {band_whole_end} with the end drawn whole");
    assert!((sleeve - sleeve_whole_end).abs() < 1e-6, "sleeve {sleeve} vs {sleeve_whole_end} with the end drawn whole");
    // The band keeps exactly the pocket, which the cylinder (kept) lost.
    let cylinder = std::f64::consts::PI * R * R * HEIGHT;
    assert!((band + sleeve - cylinder).abs() < 1e-6 * cylinder, "band {band} + sleeve {sleeve} vs cylinder {cylinder}");
    // The slot wrapped onto the cylinder, DEPTH deep with radial walls: area / R * (R² - (R-DEPTH)²) / 2.
    // A chamfer on its floor edges fills in less than DEPTH² / 2 times the outline's length at the rim.
    let (length, width) = (2.0 * HALF, ZHI - ZLO);
    let area = length * width + std::f64::consts::PI * (width / 2.0).det_powi(2);
    let pocket = area / R * (R * R - (R - DEPTH).det_powi(2)) / 2.0;
    let fill_bound = DEPTH * DEPTH / 2.0 * (2.0 * length + std::f64::consts::PI * width);
    assert!(band < pocket && band > pocket - fill_bound, "band {band} outside ({}, {pocket})", pocket - fill_bound);
}

/// A circular pocket of radius 0.36 mm debossed 0.2 mm into a radius-30 cylinder and
/// chamfered 0.2 mm (the full depth), cut from a revolved band (radii 29 to 30) whose flat
/// ends sit at z = 14.64 and z = 15.36, tangent to the pocket's rim (#29753). Before
/// merging adjacent same-edge intervals whose common split point lies on a neighbour edge,
/// both ends left an unmated vertex ~0.003 mm off the apex and failed in `make_faceuse`
/// ("no radial sector lies between the faces") or in `create_line_segment` for a wider band.
#[test]
fn a_band_cut_by_a_cylinder_with_a_full_depth_chamfered_round_pocket_builds() {
    const R: f64 = 30.0;
    const HEIGHT: f64 = 40.0;
    const RADIUS: f64 = 0.36;
    const DEPTH: f64 = 0.2;
    const ZC: f64 = 15.0;

    fn run_round_pocket(z_lo: f64, z_hi: f64, chamfer: f64) -> (solidcraft_kernel::BodyMeasure, f64) {
        let mut s = Session::default();
        for (command, params) in [
            ("solid.cylinder", json!({"radius": R, "height": HEIGHT, "body_name": "Sleeve"})),
            ("sketch.create", json!({"plane": {"origin": [0, R, 0], "x_dir": [-1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Dots"})),
            ("sketch.circle.center", json!({"center": [0.0, ZC], "radius": RADIUS})),
            ("sketch.finish", json!({})),
            (
                "solid.emboss",
                json!({"sketch": "Dots", "profiles": "all", "face": [0, R, ZC], "depth": DEPTH, "mode": "deboss", "targets": ["Sleeve"]}),
            ),
            ("solid.chamfer", json!({"body": "Sleeve", "edges": [[-0.0, R - DEPTH, ZC + RADIUS]], "distance": format!("{chamfer} mm")})),
            ("sketch.create", json!({"plane": "XZ", "name": "Ring"})),
            ("sketch.line", json!({"points": [[R - 1.0, -z_lo], [R, -z_lo], [R, -z_hi], [R - 1.0, -z_hi]], "closed": true})),
            ("sketch.finish", json!({})),
            (
                "solid.revolve",
                json!({"sketch": "Ring", "axis": "y", "angle": "360 deg", "operation": "new", "body_name": "Band", "profiles": [{"point": [R - 0.5, -(z_lo + z_hi) / 2.0]}]}),
            ),
            ("solid.combine", json!({"operation": "cut", "target": "Band", "tools": ["Sleeve"], "keep_tools": true})),
        ] {
            let result = s.execute(command, &params);
            assert!(result.is_ok(), "z=[{z_lo}, {z_hi}] chamfer={chamfer} {command}: {result:?}");
        }
        let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.as_ref()).collect();
        assert!(errors.is_empty(), "z=[{z_lo}, {z_hi}] chamfer={chamfer}: {errors:?}");
        let state = s.model.state();
        for name in ["Band", "Sleeve"] {
            let body = &state.body(name).unwrap().body;
            let validity = body.validity();
            assert!(validity.is_empty(), "z=[{z_lo}, {z_hi}] chamfer={chamfer} {name}: {validity:?}");
            assert_eq!(body.shell_count(), 1, "z=[{z_lo}, {z_hi}] chamfer={chamfer} {name}");
        }
        let band_body = &state.body("Band").unwrap().body;
        let sleeve_body = &state.body("Sleeve").unwrap().body;
        let m_band = solidcraft_kernel::measure(band_body).unwrap();
        assert!(
            m_band.bbox.min.x >= -RADIUS - 1e-3 && m_band.bbox.max.x <= RADIUS + 1e-3,
            "z=[{z_lo}, {z_hi}] chamfer={chamfer} Band x bbox outside pocket: {:?}",
            m_band.bbox
        );
        assert!(
            m_band.bbox.min.y >= R - DEPTH - 1e-2 && m_band.bbox.max.y <= R + 1e-3,
            "z=[{z_lo}, {z_hi}] chamfer={chamfer} Band y bbox outside pocket: {:?}",
            m_band.bbox
        );
        assert!(
            m_band.bbox.min.z >= ZC - RADIUS - 1e-3 && m_band.bbox.max.z <= ZC + RADIUS + 1e-3,
            "z=[{z_lo}, {z_hi}] chamfer={chamfer} Band z bbox outside pocket: {:?}",
            m_band.bbox
        );
        let tol = solidcraft_kernel::MeshTolerance::chord(0.001);
        let band_mesh = band_body.mesh(&tol).unwrap();
        let sleeve_mesh = sleeve_body.mesh(&tol).unwrap();
        let in_pocket = Vec3::new(0.0, R - 0.05, ZC);
        assert!(band_mesh.contains(in_pocket) && !sleeve_mesh.contains(in_pocket), "pocket interior should stay in Band");
        for outside in [Vec3::new(1.0, R - 0.5, ZC), Vec3::new(0.0, R - 0.5, ZC), Vec3::new(0.0, -(R - 0.5), ZC)] {
            assert!(!band_mesh.contains(outside) && sleeve_mesh.contains(outside), "point {outside:?} should be removed from Band");
        }
        if (chamfer - DEPTH).abs() < 1e-9 {
            let in_chamfer = Vec3::new(0.30, R - DEPTH + 0.03, ZC);
            assert!(!band_mesh.contains(in_chamfer) && sleeve_mesh.contains(in_chamfer), "full chamfer bevel should be outside Band");
        }
        let sleeve = volume(&s, "Sleeve");
        (m_band, sleeve)
    }

    let cylinder = std::f64::consts::PI * R * R * HEIGHT;
    let area = std::f64::consts::PI * RADIUS * RADIUS;
    let pocket = area / R * (R * R - (R - DEPTH).det_powi(2)) / 2.0;
    let fill_bound = DEPTH * DEPTH / 2.0 * (2.0 * std::f64::consts::PI * RADIUS);

    let (m_band, sleeve) = run_round_pocket(ZC - RADIUS, ZC + RADIUS, DEPTH);
    let band = m_band.volume;
    assert_eq!(m_band.faces, 6, "touching full-chamfer Band faces: {:?}", m_band);
    assert!((band + sleeve - cylinder).abs() < 1e-6 * cylinder, "band {band} + sleeve {sleeve} vs cylinder {cylinder}");
    assert!(band < pocket && band > pocket - fill_bound, "band {band} outside ({}, {pocket})", pocket - fill_bound);
    assert!(m_band.centroid.x.abs() < 1e-5, "Band centroid x not symmetric: {:?}", m_band.centroid);
    assert!((m_band.centroid.z - ZC).abs() < 1e-5, "Band centroid z not centered at {ZC}: {:?}", m_band.centroid);

    let (m_wide, sleeve_wide) = run_round_pocket(14.5, 15.5, DEPTH);
    let band_wide = m_wide.volume;
    assert_eq!(m_wide.faces, 6, "wide full-chamfer Band faces: {:?}", m_wide);
    assert!((band_wide + sleeve_wide - cylinder).abs() < 1e-6 * cylinder, "band_wide {band_wide} + sleeve_wide {sleeve_wide} vs cylinder {cylinder}");
    assert!((band_wide - band).abs() < 1e-6, "band_wide {band_wide} vs touching band {band}");

    let (m_half, sleeve_half_chamfer) = run_round_pocket(ZC - RADIUS, ZC + RADIUS, 0.1);
    let band_half_chamfer = m_half.volume;
    assert_eq!(m_half.faces, 8, "half-chamfer Band faces: {:?}", m_half);
    assert!(
        (band_half_chamfer + sleeve_half_chamfer - cylinder).abs() < 1e-6 * cylinder,
        "half chamfer conservation failed: {band_half_chamfer} + {sleeve_half_chamfer} vs {cylinder}"
    );
    assert!(
        band < band_half_chamfer && band_half_chamfer < pocket,
        "expected band ({band}) < half_chamfer ({band_half_chamfer}) < pocket ({pocket})"
    );
}

/// #28719: cutting a revolved ring with a coaxial cylinder whose debossed slot's floor chamfer
/// meets the outer rim (depth == chamfer distance == 0.2 mm). During intersection-loop closing,
/// `IIREdgeBrep` split the rim B-spline edge while both classifications still pointed to the
/// edge's live curve, which `MakeVertexSplitEdge` trimmed in place to one half so the other half
/// clamped to the split vertex and failed with `EdgeMergeOverreaches`. When libm rounding splits
/// the torus wall on `Sleeve` just past the arc apex (`0.2 - 1e-12 mm` on macOS, `0.2 mm` on
/// Linux x86_64), cutting `Band` also isolates a two-edge sliver between coincident edges at the
/// apex, which `collapse_proved_coincident_two_edge_faces` collapses cleanly.
#[test]
fn cutting_revolved_band_with_debossed_pocket_chamfer_meeting_rim() {
    for chamfer in [0.2_f64, 0.2_f64 - 1e-12] {
        let mut s = Session::default();
        for (command, params) in [
            ("solid.cylinder", json!({"radius": 22.0, "height": 20, "body_name": "Sleeve"})),
            ("sketch.create", json!({"plane": {"origin": [0, 22.0, 0], "x_dir": [-1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Badge"})),
            ("sketch.line", json!({"points": [[-0.5, 6], [-0.5, 8]]})),
            ("sketch.arc.three_point", json!({"start": [-0.5, 8], "end": [0.5, 8], "through": [0, 8.5]})),
            ("sketch.line", json!({"points": [[0.5, 8], [0.5, 6]]})),
            ("sketch.arc.three_point", json!({"start": [0.5, 6], "end": [-0.5, 6], "through": [0, 5.5]})),
            ("sketch.finish", json!({})),
            (
                "solid.emboss",
                json!({"sketch": "Badge", "profiles": "all", "face": [0, 22.0, 7.0], "depth": 0.2, "mode": "deboss", "targets": ["Sleeve"]}),
            ),
            (
                "solid.chamfer",
                json!({"body": "Sleeve", "edges": [[-0.4954118937887585, 21.79437007705184, 7.0]], "distance": format!("{chamfer:.17} mm"), "tangent_chain": true}),
            ),
            ("sketch.create", json!({"plane": "XZ", "name": "Ring"})),
            ("sketch.line", json!({"points": [[21.0, -10], [22.0, -10], [22.0, -4], [21.0, -4]], "closed": true})),
            ("sketch.finish", json!({})),
            (
                "solid.revolve",
                json!({"sketch": "Ring", "axis": "y", "angle": "360 deg", "operation": "new", "body_name": "Band", "profiles": [{"point": [21.5, -7]}]}),
            ),
            ("solid.combine", json!({"operation": "cut", "target": "Band", "tools": ["Sleeve"], "keep_tools": true})),
        ] {
            let result = s.execute(command, &params);
            assert!(result.is_ok(), "chamfer={chamfer} {command}: {result:?}");
        }
        let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.as_ref()).collect();
        assert!(errors.is_empty(), "chamfer={chamfer} {errors:?}");

        let state = s.model.state();
        let band = &state.body("Band").unwrap().body;
        let validity = band.validity();
        assert!(validity.is_empty(), "chamfer={chamfer} {validity:?}");
        assert_eq!(band.shell_count(), 1, "chamfer={chamfer}");

        let m = solidcraft_kernel::measure(band).unwrap();
        assert!((11..=12).contains(&m.merged.faces), "chamfer={chamfer} unexpected face count: {:?}", m.merged);
        // Planar frustum of the chamfered 2 mm × 1 mm rounded slot (depth = chamfer = 0.2 mm):
        // ∫_0^0.2 (2*(0.6 + 2s) + π*(0.3 + s)²) ds = 0.32 + π*(0.5³ - 0.3³)/3 ≈ 0.4226 mm³,
        // slightly reduced by cylindrical curvature at R = 22 mm (≈ 0.4219 mm³).
        assert!(m.volume > 0.42 && m.volume < 0.425, "chamfer={chamfer} unexpected Band volume: {}", m.volume);
        assert!(m.centroid.x.abs() < 1e-6, "chamfer={chamfer} Band centroid not symmetric in X: {:?}", m.centroid);
        assert!((m.centroid.z - 7.0).abs() < 1e-6, "chamfer={chamfer} Band centroid not centered at z = 7: {:?}", m.centroid);
    }
}

/// #19256: two radius-0.18 bosses on a radius-1.5 cylindrical base.
/// The bosses' centres are 0.35999 mm apart: their walls almost touch.
#[test]
fn joining_almost_overlapping_cylindrical_bosses_builds() {
    let mut s = crate::session();
    s.execute("solid.cylinder", &json!({"radius": 1.5, "height": 4, "body_name": "Base"})).unwrap();
    for y in [-0.179995, 0.179995] {
        for (command, params) in [
            ("sketch.create", json!({"plane": {"origin": [1.2, y, 4], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}})),
            ("sketch.circle.center", json!({"center": [0, 0], "radius": 0.18})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"distance": 0.36, "operation": "join", "targets": ["Base"]})),
        ] {
            s.execute(command, &params).unwrap();
        }
    }
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let state = s.model.state();
    assert_eq!(state.bodies.len(), 1);
    let body = &state.body("Base").unwrap().body;
    assert!(body.validity().is_empty(), "{:?}", body.validity());
    assert_eq!(body.shell_count(), 1);
    // The base plus two discs, less their lens, extruded through 0.36 mm.
    // For equal radii r and centre separation d, the lens has area
    // 2 r² acos(d/(2r)) - d/2 sqrt(4r²-d²).
    let r: f64 = 0.18;
    let d: f64 = 0.35999;
    let lens = 2.0 * r * r * (d / (2.0 * r)).det_acos() - d / 2.0 * (4.0 * r * r - d * d).sqrt();
    let want = std::f64::consts::PI * 1.5 * 1.5 * 4.0 + (2.0 * std::f64::consts::PI * r * r - lens) * 0.36;
    let got = volume(&s, "Base");
    assert!((got - want).abs() < 1e-7, "{got} expected {want}");
}

/// The block and boss share only their z = 25 boundary, so their volumes add.
#[test]
fn a_boss_overhanging_a_block_edge_by_two_tolerances_joins() {
    for base_x in [4.99998, 5.00002, 5.0, 4.99999, 4.99997, 4.99995, 4.9999] {
        let mut s = crate::session();
        s.execute(
            "solid.box",
            &json!({"length": 60.0, "width": 40.0, "height": 25.0, "corner": [0.0, 0.0, 0.0], "operation": "new", "body_name": "A"}),
        )
        .unwrap();
        s.execute(
            "solid.cylinder",
            &json!({"radius": 5.0, "height": 10.0, "base": [base_x, 20.0, 25.0], "axis": [0, 0, 1], "operation": "join", "targets": ["A"]}),
        )
        .unwrap();
        let state = s.model.state();
        assert_eq!(state.bodies.len(), 1);
        let body = &state.body("A").unwrap().body;
        assert!(body.validity().is_empty(), "{:?}", body.validity());
        assert_eq!(body.shell_count(), 1);
        let measured = solidcraft_kernel::measure(body).unwrap().volume;
        let expected = 60000.0 + 250.0 * std::f64::consts::PI;
        println!("base_x={base_x}, volume={measured:.15}, expected={expected:.15}");
        assert!((measured - expected).abs() <= expected * 1e-9);
    }
}

// Refs #500: disc volume 2π40² minus the tool overlap π20² × 1.
#[test]
fn revolved_cut_removes_only_the_overlapping_half_of_a_disc() {
    let mut s = crate::session();
    for (command, params) in [
        ("solid.cylinder", json!({"radius": 40, "height": 2, "base": [-1, 0, 0], "axis": "X", "body_name": "Disc"})),
        ("sketch.create", json!({"plane": "XZ", "name": "R"})),
        ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [60, 20]})),
        ("sketch.finish", json!({})),
        ("solid.revolve", json!({"sketch": "R", "axis": "X", "operation": "cut", "targets": ["Disc"]})),
    ] {
        s.execute(command, &params).unwrap();
    }
    let state = s.model.state();
    assert_eq!(state.bodies.len(), 1);
    let body = &state.bodies[0].body;
    assert!(body.validity().is_empty(), "{:?}", body.validity());
    assert_eq!(body.shell_count(), 1);
    let expected = 2800.0 * std::f64::consts::PI;
    let actual = volume(&s, "Disc");
    assert!((actual - expected).abs() < 1e-5, "{actual} expected {expected}");
}

// Refs #559: 70×50×30 − 66×46×28 = 19992; subtract the Ø1 × 30 bore.
#[test]
fn rim_hole_removes_a_full_height_cylinder_from_the_shell() {
    let mut s = crate::session();
    for (command, params) in [
        ("solid.box", json!({"corner": [-35, -25, 0], "length": 70, "width": 50, "height": 30})),
        ("solid.shell", json!({"faces": [[0, 0, 30]], "thickness": 2})),
        ("solid.hole", json!({"position": [0, 24, 30], "diameter": 1})),
    ] {
        s.execute(command, &params).unwrap();
    }
    let state = s.model.state();
    assert_eq!(state.bodies.len(), 1);
    let body = &state.bodies[0].body;
    assert!(body.validity().is_empty(), "{:?}", body.validity());
    assert_eq!(body.shell_count(), 1);
    let expected = 19992.0 - 30.0 * std::f64::consts::PI * cad_geom::det::powi(0.5_f64, 2);
    let actual = volume(&s, "Body1");
    assert!((actual - expected).abs() < 1e-5, "{actual} expected {expected}");
}

// Refs #562: four R3 corners remove 9(4−π) from each section; height becomes 11.
#[test]
fn pulling_a_rounded_floor_preserves_its_analytic_section() {
    let mut s = crate::session();
    for (command, params) in [
        ("solid.box", json!({"corner": [-30, -20, 0], "length": 60, "width": 40, "height": 10})),
        ("solid.fillet", json!({"edges": [[30, 20, 5], [-30, 20, 5], [-30, -20, 5], [30, -20, 5]], "radius": 3})),
        ("solid.press_pull", json!({"face": [0, 0, 0], "distance": 1})),
    ] {
        s.execute(command, &params).unwrap();
    }
    let state = s.model.state();
    assert_eq!(state.bodies.len(), 1);
    let body = &state.bodies[0].body;
    assert!(body.validity().is_empty(), "{:?}", body.validity());
    assert_eq!(body.shell_count(), 1);
    let expected = 11.0 * (60.0 * 40.0 - 9.0 * (4.0 - std::f64::consts::PI));
    let actual = volume(&s, "Body1");
    assert!((actual - expected).abs() < 1e-5, "{actual} expected {expected}");
}

/// Joining a bevelled tongue (`y = -5 + 5e-10`) into a spline arc wall across its
/// planar-to-BSpline seam keeps vertex images within the proto vertex's absorbed ball as one solid
/// instead of failing in `make_faceuse` when a closed-loop partner edge leaves `vertex_mate`
/// broken or the second vertex image outside vertex tolerance.
#[test]
fn spline_arc_seam_join_tongue_builds_one_solid() {
    let script = include_str!("../../../../examples/regressions/spline_arc_seam_join_tongue.json");
    let mut before_val: serde_json::Value = serde_json::from_str(script).unwrap();
    before_val["commands"].as_array_mut().unwrap().pop();
    let s_before = replay(&before_val.to_string());
    assert!(
        s_before.model.results.iter().all(|r| r.error.is_none()),
        "{:?}",
        s_before.model.results.iter().filter_map(|r| r.error.as_ref()).collect::<Vec<_>>()
    );
    let v_wall = volume(&s_before, "Wall");
    let v_tongue = volume(&s_before, "Tongue");
    // Analytical trapezoidal prism `Tongue`: area = (6.4 + 4.0) / 2 * 1.9 = 9.88 mm², volume = 29.64 mm³.
    assert!((v_tongue - 29.64).abs() < 1e-4, "unexpected tongue={v_tongue}");

    let s = replay(script);
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.as_ref()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    let state = s.model.state();
    assert_eq!(state.bodies.len(), 1);
    let wall = &state.body("Wall").unwrap().body;
    let validity = wall.validity();
    assert!(validity.is_empty(), "{validity:?}");
    assert_eq!(wall.shell_count(), 1);

    let v_joined = solidcraft_kernel::measure(wall).unwrap().volume;
    let s_int = replay(&script.replace("\"operation\": \"join\"", "\"operation\": \"intersect\""));
    assert!(
        s_int.model.results.iter().all(|r| r.error.is_none()),
        "{:?}",
        s_int.model.results.iter().filter_map(|r| r.error.as_ref()).collect::<Vec<_>>()
    );
    let v_int = volume(&s_int, "Wall");
    assert!(
        v_joined > v_wall && v_joined < v_wall + v_tongue,
        "join={v_joined} should exceed wall={v_wall} and be less than wall+tongue={}",
        v_wall + v_tongue
    );
    assert!(
        (v_joined + v_int - (v_wall + v_tongue)).abs() < 1e-4,
        "volume conservation failed: join={v_joined} intersect={v_int} wall={v_wall} tongue={v_tongue}"
    );
}

/// #25632: original synthetic cubic walls, with a rim on the panel plane and
/// a second shallow crossing, exercise spline/plane tangent-patch classification.
/// This STEP is constructed here from our own square sections and control points;
/// it contains no reporter data. Each section has half-width r(v) = 4 - 3v,
/// and y(v) = .006v - 3.012v² + 1.006v³. The nonzero root t of y(v)=0
/// starts the portion removed below the panel top. Integrating
/// -4(4-3v)² y'(v) from t to 1 gives 40.366400381042 mm³.
/// The 2e-3 mm³ assertion allowance bounds the stated 1e-6 mm uncertainty
/// over less than 2000 mm² of panel and tool boundary.
#[test]
fn square_spline_flare_cuts_panel_at_its_rim() {
    let step = r#"ISO-10303-21;
HEADER;
FILE_DESCRIPTION(('Original synthetic square flare'),'2;1');
FILE_NAME('synthetic','',(''),(''),'','','');
FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));
ENDSEC;
DATA;
#1=CARTESIAN_POINT('',(4.0,1.0,4.0));
#2=CARTESIAN_POINT('',(-4.0,1.0,4.0));
#3=CARTESIAN_POINT('',(-4.0,1.0,-4.0));
#4=CARTESIAN_POINT('',(4.0,1.0,-4.0));
#5=CARTESIAN_POINT('',(4.0,0.0,4.0));
#6=CARTESIAN_POINT('',(-4.0,0.0,4.0));
#7=CARTESIAN_POINT('',(-4.0,0.0,-4.0));
#8=CARTESIAN_POINT('',(4.0,0.0,-4.0));
#9=CARTESIAN_POINT('',(1.0,-2.0,1.0));
#10=CARTESIAN_POINT('',(-1.0,-2.0,1.0));
#11=CARTESIAN_POINT('',(-1.0,-2.0,-1.0));
#12=CARTESIAN_POINT('',(1.0,-2.0,-1.0));
#13=VERTEX_POINT('',#1);
#14=VERTEX_POINT('',#2);
#15=VERTEX_POINT('',#3);
#16=VERTEX_POINT('',#4);
#17=VERTEX_POINT('',#5);
#18=VERTEX_POINT('',#6);
#19=VERTEX_POINT('',#7);
#20=VERTEX_POINT('',#8);
#21=VERTEX_POINT('',#9);
#22=VERTEX_POINT('',#10);
#23=VERTEX_POINT('',#11);
#24=VERTEX_POINT('',#12);
#25=B_SPLINE_CURVE_WITH_KNOTS('',1,(#1,#2),.UNSPECIFIED.,.F.,.F.,(2,2),(0.,1.),.UNSPECIFIED.);
#26=EDGE_CURVE('',#13,#14,#25,.T.);
#27=B_SPLINE_CURVE_WITH_KNOTS('',1,(#2,#3),.UNSPECIFIED.,.F.,.F.,(2,2),(0.,1.),.UNSPECIFIED.);
#28=EDGE_CURVE('',#14,#15,#27,.T.);
#29=B_SPLINE_CURVE_WITH_KNOTS('',1,(#3,#4),.UNSPECIFIED.,.F.,.F.,(2,2),(0.,1.),.UNSPECIFIED.);
#30=EDGE_CURVE('',#15,#16,#29,.T.);
#31=B_SPLINE_CURVE_WITH_KNOTS('',1,(#4,#1),.UNSPECIFIED.,.F.,.F.,(2,2),(0.,1.),.UNSPECIFIED.);
#32=EDGE_CURVE('',#16,#13,#31,.T.);
#33=B_SPLINE_CURVE_WITH_KNOTS('',1,(#5,#6),.UNSPECIFIED.,.F.,.F.,(2,2),(0.,1.),.UNSPECIFIED.);
#34=EDGE_CURVE('',#17,#18,#33,.T.);
#35=B_SPLINE_CURVE_WITH_KNOTS('',1,(#6,#7),.UNSPECIFIED.,.F.,.F.,(2,2),(0.,1.),.UNSPECIFIED.);
#36=EDGE_CURVE('',#18,#19,#35,.T.);
#37=B_SPLINE_CURVE_WITH_KNOTS('',1,(#7,#8),.UNSPECIFIED.,.F.,.F.,(2,2),(0.,1.),.UNSPECIFIED.);
#38=EDGE_CURVE('',#19,#20,#37,.T.);
#39=B_SPLINE_CURVE_WITH_KNOTS('',1,(#8,#5),.UNSPECIFIED.,.F.,.F.,(2,2),(0.,1.),.UNSPECIFIED.);
#40=EDGE_CURVE('',#20,#17,#39,.T.);
#41=B_SPLINE_CURVE_WITH_KNOTS('',1,(#9,#10),.UNSPECIFIED.,.F.,.F.,(2,2),(0.,1.),.UNSPECIFIED.);
#42=EDGE_CURVE('',#21,#22,#41,.T.);
#43=B_SPLINE_CURVE_WITH_KNOTS('',1,(#10,#11),.UNSPECIFIED.,.F.,.F.,(2,2),(0.,1.),.UNSPECIFIED.);
#44=EDGE_CURVE('',#22,#23,#43,.T.);
#45=B_SPLINE_CURVE_WITH_KNOTS('',1,(#11,#12),.UNSPECIFIED.,.F.,.F.,(2,2),(0.,1.),.UNSPECIFIED.);
#46=EDGE_CURVE('',#23,#24,#45,.T.);
#47=B_SPLINE_CURVE_WITH_KNOTS('',1,(#12,#9),.UNSPECIFIED.,.F.,.F.,(2,2),(0.,1.),.UNSPECIFIED.);
#48=EDGE_CURVE('',#24,#21,#47,.T.);
#49=B_SPLINE_CURVE_WITH_KNOTS('',1,(#1,#5),.UNSPECIFIED.,.F.,.F.,(2,2),(0.,1.),.UNSPECIFIED.);
#50=EDGE_CURVE('',#13,#17,#49,.T.);
#51=B_SPLINE_CURVE_WITH_KNOTS('',1,(#2,#6),.UNSPECIFIED.,.F.,.F.,(2,2),(0.,1.),.UNSPECIFIED.);
#52=EDGE_CURVE('',#14,#18,#51,.T.);
#53=B_SPLINE_CURVE_WITH_KNOTS('',1,(#3,#7),.UNSPECIFIED.,.F.,.F.,(2,2),(0.,1.),.UNSPECIFIED.);
#54=EDGE_CURVE('',#15,#19,#53,.T.);
#55=B_SPLINE_CURVE_WITH_KNOTS('',1,(#4,#8),.UNSPECIFIED.,.F.,.F.,(2,2),(0.,1.),.UNSPECIFIED.);
#56=EDGE_CURVE('',#16,#20,#55,.T.);
#57=B_SPLINE_SURFACE_WITH_KNOTS('',1,1,((#1,#5),(#2,#6)),.UNSPECIFIED.,.F.,.F.,.F.,(2,2),(2,2),(0.,1.),(0.,1.),.UNSPECIFIED.);
#58=ORIENTED_EDGE('',*,*,#26,.T.);
#59=ORIENTED_EDGE('',*,*,#52,.T.);
#60=ORIENTED_EDGE('',*,*,#34,.F.);
#61=ORIENTED_EDGE('',*,*,#50,.F.);
#62=EDGE_LOOP('',(#58,#59,#60,#61));
#63=FACE_OUTER_BOUND('',#62,.T.);
#64=ADVANCED_FACE('',(#63),#57,.T.);
#65=B_SPLINE_SURFACE_WITH_KNOTS('',1,1,((#2,#6),(#3,#7)),.UNSPECIFIED.,.F.,.F.,.F.,(2,2),(2,2),(0.,1.),(0.,1.),.UNSPECIFIED.);
#66=ORIENTED_EDGE('',*,*,#28,.T.);
#67=ORIENTED_EDGE('',*,*,#54,.T.);
#68=ORIENTED_EDGE('',*,*,#36,.F.);
#69=ORIENTED_EDGE('',*,*,#52,.F.);
#70=EDGE_LOOP('',(#66,#67,#68,#69));
#71=FACE_OUTER_BOUND('',#70,.T.);
#72=ADVANCED_FACE('',(#71),#65,.T.);
#73=B_SPLINE_SURFACE_WITH_KNOTS('',1,1,((#3,#7),(#4,#8)),.UNSPECIFIED.,.F.,.F.,.F.,(2,2),(2,2),(0.,1.),(0.,1.),.UNSPECIFIED.);
#74=ORIENTED_EDGE('',*,*,#30,.T.);
#75=ORIENTED_EDGE('',*,*,#56,.T.);
#76=ORIENTED_EDGE('',*,*,#38,.F.);
#77=ORIENTED_EDGE('',*,*,#54,.F.);
#78=EDGE_LOOP('',(#74,#75,#76,#77));
#79=FACE_OUTER_BOUND('',#78,.T.);
#80=ADVANCED_FACE('',(#79),#73,.T.);
#81=B_SPLINE_SURFACE_WITH_KNOTS('',1,1,((#4,#8),(#1,#5)),.UNSPECIFIED.,.F.,.F.,.F.,(2,2),(2,2),(0.,1.),(0.,1.),.UNSPECIFIED.);
#82=ORIENTED_EDGE('',*,*,#32,.T.);
#83=ORIENTED_EDGE('',*,*,#50,.T.);
#84=ORIENTED_EDGE('',*,*,#40,.F.);
#85=ORIENTED_EDGE('',*,*,#56,.F.);
#86=EDGE_LOOP('',(#82,#83,#84,#85));
#87=FACE_OUTER_BOUND('',#86,.T.);
#88=ADVANCED_FACE('',(#87),#81,.T.);
#89=CARTESIAN_POINT('',(3.0,0.002,3.0));
#90=CARTESIAN_POINT('',(2.0,-1.0,2.0));
#91=B_SPLINE_CURVE_WITH_KNOTS('',3,(#5,#89,#90,#9),.UNSPECIFIED.,.F.,.F.,(4,4),(0.,1.),.UNSPECIFIED.);
#92=EDGE_CURVE('',#17,#21,#91,.T.);
#93=CARTESIAN_POINT('',(-3.0,0.002,3.0));
#94=CARTESIAN_POINT('',(-2.0,-1.0,2.0));
#95=B_SPLINE_CURVE_WITH_KNOTS('',3,(#6,#93,#94,#10),.UNSPECIFIED.,.F.,.F.,(4,4),(0.,1.),.UNSPECIFIED.);
#96=EDGE_CURVE('',#18,#22,#95,.T.);
#97=CARTESIAN_POINT('',(-3.0,0.002,-3.0));
#98=CARTESIAN_POINT('',(-2.0,-1.0,-2.0));
#99=B_SPLINE_CURVE_WITH_KNOTS('',3,(#7,#97,#98,#11),.UNSPECIFIED.,.F.,.F.,(4,4),(0.,1.),.UNSPECIFIED.);
#100=EDGE_CURVE('',#19,#23,#99,.T.);
#101=CARTESIAN_POINT('',(3.0,0.002,-3.0));
#102=CARTESIAN_POINT('',(2.0,-1.0,-2.0));
#103=B_SPLINE_CURVE_WITH_KNOTS('',3,(#8,#101,#102,#12),.UNSPECIFIED.,.F.,.F.,(4,4),(0.,1.),.UNSPECIFIED.);
#104=EDGE_CURVE('',#20,#24,#103,.T.);
#105=B_SPLINE_SURFACE_WITH_KNOTS('',1,3,((#5,#89,#90,#9),(#6,#93,#94,#10)),.UNSPECIFIED.,.F.,.F.,.F.,(2,2),(4,4),(0.,1.),(0.,1.),.UNSPECIFIED.);
#106=ORIENTED_EDGE('',*,*,#34,.T.);
#107=ORIENTED_EDGE('',*,*,#96,.T.);
#108=ORIENTED_EDGE('',*,*,#42,.F.);
#109=ORIENTED_EDGE('',*,*,#92,.F.);
#110=EDGE_LOOP('',(#106,#107,#108,#109));
#111=FACE_OUTER_BOUND('',#110,.T.);
#112=ADVANCED_FACE('',(#111),#105,.T.);
#113=B_SPLINE_SURFACE_WITH_KNOTS('',1,3,((#6,#93,#94,#10),(#7,#97,#98,#11)),.UNSPECIFIED.,.F.,.F.,.F.,(2,2),(4,4),(0.,1.),(0.,1.),.UNSPECIFIED.);
#114=ORIENTED_EDGE('',*,*,#36,.T.);
#115=ORIENTED_EDGE('',*,*,#100,.T.);
#116=ORIENTED_EDGE('',*,*,#44,.F.);
#117=ORIENTED_EDGE('',*,*,#96,.F.);
#118=EDGE_LOOP('',(#114,#115,#116,#117));
#119=FACE_OUTER_BOUND('',#118,.T.);
#120=ADVANCED_FACE('',(#119),#113,.T.);
#121=B_SPLINE_SURFACE_WITH_KNOTS('',1,3,((#7,#97,#98,#11),(#8,#101,#102,#12)),.UNSPECIFIED.,.F.,.F.,.F.,(2,2),(4,4),(0.,1.),(0.,1.),.UNSPECIFIED.);
#122=ORIENTED_EDGE('',*,*,#38,.T.);
#123=ORIENTED_EDGE('',*,*,#104,.T.);
#124=ORIENTED_EDGE('',*,*,#46,.F.);
#125=ORIENTED_EDGE('',*,*,#100,.F.);
#126=EDGE_LOOP('',(#122,#123,#124,#125));
#127=FACE_OUTER_BOUND('',#126,.T.);
#128=ADVANCED_FACE('',(#127),#121,.T.);
#129=B_SPLINE_SURFACE_WITH_KNOTS('',1,3,((#8,#101,#102,#12),(#5,#89,#90,#9)),.UNSPECIFIED.,.F.,.F.,.F.,(2,2),(4,4),(0.,1.),(0.,1.),.UNSPECIFIED.);
#130=ORIENTED_EDGE('',*,*,#40,.T.);
#131=ORIENTED_EDGE('',*,*,#92,.T.);
#132=ORIENTED_EDGE('',*,*,#48,.F.);
#133=ORIENTED_EDGE('',*,*,#104,.F.);
#134=EDGE_LOOP('',(#130,#131,#132,#133));
#135=FACE_OUTER_BOUND('',#134,.T.);
#136=ADVANCED_FACE('',(#135),#129,.T.);
#137=CARTESIAN_POINT('',(0.0,1.0,0.0));
#138=DIRECTION('',(0.,1.,0.));
#139=DIRECTION('',(1.,0.,0.));
#140=AXIS2_PLACEMENT_3D('',#137,#138,#139);
#141=PLANE('',#140);
#142=ORIENTED_EDGE('',*,*,#32,.F.);
#143=ORIENTED_EDGE('',*,*,#30,.F.);
#144=ORIENTED_EDGE('',*,*,#28,.F.);
#145=ORIENTED_EDGE('',*,*,#26,.F.);
#146=EDGE_LOOP('',(#142,#143,#144,#145));
#147=FACE_OUTER_BOUND('',#146,.T.);
#148=ADVANCED_FACE('',(#147),#141,.T.);
#149=CARTESIAN_POINT('',(0.0,-2.0,0.0));
#150=DIRECTION('',(0.,-1.,0.));
#151=DIRECTION('',(1.,0.,0.));
#152=AXIS2_PLACEMENT_3D('',#149,#150,#151);
#153=PLANE('',#152);
#154=ORIENTED_EDGE('',*,*,#42,.T.);
#155=ORIENTED_EDGE('',*,*,#44,.T.);
#156=ORIENTED_EDGE('',*,*,#46,.T.);
#157=ORIENTED_EDGE('',*,*,#48,.T.);
#158=EDGE_LOOP('',(#154,#155,#156,#157));
#159=FACE_OUTER_BOUND('',#158,.T.);
#160=ADVANCED_FACE('',(#159),#153,.T.);
#161=CLOSED_SHELL('',(#64,#72,#80,#88,#112,#120,#128,#136,#148,#160));
#162=MANIFOLD_SOLID_BREP('Synthetic flare',#161);
#163=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));
#164=(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.));
#165=(NAMED_UNIT(*)SI_UNIT($,.STERADIAN.)SOLID_ANGLE_UNIT());
#166=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-6),#163,'','');
#167=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#166))GLOBAL_UNIT_ASSIGNED_CONTEXT((#163,#164,#165))REPRESENTATION_CONTEXT('',''));
#168=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#162),#167);
ENDSEC;
END-ISO-10303-21;
"#;
    let mut s = Session::default();
    s.execute("solid.box", &json!({"corner": [-10, -3, -10], "length": 20, "width": 3, "height": 20, "body_name": "Panel"})).unwrap();
    s.execute(
        "timeline.add",
        &json!({"feature": {
            "type": "import", "name": "Tool", "file": "synthetic.step", "body_names": ["Tool"], "step": step
        }}),
    )
    .unwrap();
    let tool = s.model.state().body("Tool").unwrap().body.clone();
    assert_eq!(tool.face_count(), 10);
    assert!(tool.validity().is_empty(), "{:?}", tool.validity());
    let tool_volume = volume(&s, "Tool");
    assert!((tool_volume - 104.366400000000).abs() < 2e-3, "{tool_volume}");
    let cut = s.execute("solid.combine", &json!({"target": "Panel", "tools": ["Tool"], "operation": "cut"}));
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(cut.is_ok() && errors.is_empty(), "cut: {cut:?}; feature errors: {errors:?}");
    let panel = s.model.state().body("Panel").unwrap().body.clone();
    assert!(panel.validity().is_empty(), "{:?}", panel.validity());
    assert_eq!(panel.shell_count(), 1);
    assert_eq!(s.model.state().bodies.len(), 1);
    let remaining = volume(&s, "Panel");
    assert!((remaining - 1159.633599618958).abs() < 2e-3, "{remaining}");
}

/// Command-built flare: the wide rim lies in the panel's z=0 face, and
/// the cubic meridian initially rises before crossing that face again.
/// The tool extends beyond both panel faces and stays inside its side walls,
/// so the cut must leave one closed, connected panel with a through hole.
#[test]
fn revolved_spline_flare_cuts_panel_at_its_rim() {
    let mut s = Session::default();
    for (command, params) in [
        ("sketch.create", json!({"plane": "YZ", "name": "FlareProfile"})),
        ("sketch.line", json!({"points": [[0, 4], [36, 4], [36, 0]], "infer": false})),
        ("sketch.spline.control_point", json!({"points": [[36, 0], [34, 0.002], [30, -1], [28, -8]]})),
        ("sketch.line", json!({"points": [[28, -8], [26, -22], [0, -22], [0, 4]], "infer": false})),
        ("sketch.finish", json!({})),
        ("solid.revolve", json!({"sketch": "FlareProfile", "axis": "Z", "angle": "360 deg", "operation": "new", "body_name": "Tool"})),
        ("solid.box", json!({"corner": [-55, -55, -18], "length": 110, "width": 110, "height": 18, "body_name": "Panel"})),
    ] {
        s.execute(command, &params).unwrap_or_else(|error| panic!("{command}: {error:?}"));
    }
    {
        let state = s.model.state();
        let tool = &state.body("Tool").unwrap().body;
        assert!(tool.validity().is_empty(), "{:?}", tool.validity());
        assert_eq!(tool.shell_count(), 1);
    }

    let cut = s.execute("solid.combine", &json!({"target": "Panel", "tools": ["Tool"], "operation": "cut"}));
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(cut.is_ok() && errors.is_empty(), "cut: {cut:?}; feature errors: {errors:?}");
    {
        let state = s.model.state();
        let panel = &state.body("Panel").unwrap().body;
        assert!(panel.validity().is_empty(), "{:?}", panel.validity());
        assert_eq!(panel.shell_count(), 1);
        assert_eq!(state.bodies.len(), 1);
    }
    // Every section contains the radius-26 disc and lies inside radius 36.
    // Thus these enclosing cylinders bound the removed volume independently
    // of the spline's shallow second intersection with the top face.
    let removed = 110.0 * 110.0 * 18.0 - volume(&s, "Panel");
    let pi = std::f64::consts::PI;
    assert!(removed > pi * 26.0 * 26.0 * 18.0, "{removed}");
    assert!(removed < pi * 36.0 * 36.0 * 18.0, "{removed}");
}

/// Original curved-rim variant of #25632: non-rational bicubic surfaces with
/// two simple interior knots in each direction and cubic spline rim edges.
/// The unit quadrant is the Bezier [(0,1),(-.55,1),(-1,.55),(-1,0)],
/// giving section area (6277/2000) r². The meridian control pairs (r,y) are
/// [(40,0),(38,.001),(36,-.5),(34,-3),(33,-5),(32,-6)], with knots .25,.75.
/// Integrate -(6277/2000) r(v)² y'(v) from the second y=0 root to v=1,
/// then add the bore frustum from y=-6 to -16 (bottom radius 214/7).
/// Each span integrand is polynomial of degree at most eight. The 0.05 mm³ allowance covers a 1e-6 mm
/// displacement over less than 50,000 mm² of combined boundary area.
#[test]
fn synthetic_spline_flare_cuts_panel_at_its_rim() {
    let step = r#"ISO-10303-21;
HEADER;
FILE_DESCRIPTION(('Original polynomial curved flare'),'2;1');
FILE_NAME('synthetic','',(''),(''),'','','');
FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));
ENDSEC;
DATA;
#1=CARTESIAN_POINT('',(0.0,4.0,40.0));
#2=CARTESIAN_POINT('',(-40.0,4.0,0.0));
#3=CARTESIAN_POINT('',(0.0,4.0,-40.0));
#4=CARTESIAN_POINT('',(40.0,4.0,0.0));
#5=CARTESIAN_POINT('',(0.0,0.0,40.0));
#6=CARTESIAN_POINT('',(-40.0,0.0,0.0));
#7=CARTESIAN_POINT('',(0.0,0.0,-40.0));
#8=CARTESIAN_POINT('',(40.0,0.0,0.0));
#9=CARTESIAN_POINT('',(0.0,-6.0,32.0));
#10=CARTESIAN_POINT('',(-32.0,-6.0,0.0));
#11=CARTESIAN_POINT('',(0.0,-6.0,-32.0));
#12=CARTESIAN_POINT('',(32.0,-6.0,0.0));
#13=CARTESIAN_POINT('',(0.0,-20.0,30.0));
#14=CARTESIAN_POINT('',(-30.0,-20.0,0.0));
#15=CARTESIAN_POINT('',(0.0,-20.0,-30.0));
#16=CARTESIAN_POINT('',(30.0,-20.0,0.0));
#17=VERTEX_POINT('',#1);
#18=VERTEX_POINT('',#2);
#19=VERTEX_POINT('',#3);
#20=VERTEX_POINT('',#4);
#21=VERTEX_POINT('',#5);
#22=VERTEX_POINT('',#6);
#23=VERTEX_POINT('',#7);
#24=VERTEX_POINT('',#8);
#25=VERTEX_POINT('',#9);
#26=VERTEX_POINT('',#10);
#27=VERTEX_POINT('',#11);
#28=VERTEX_POINT('',#12);
#29=VERTEX_POINT('',#13);
#30=VERTEX_POINT('',#14);
#31=VERTEX_POINT('',#15);
#32=VERTEX_POINT('',#16);
#33=CARTESIAN_POINT('',(-5.5,4.0,40.0));
#34=CARTESIAN_POINT('',(-21.25,4.0,36.625));
#35=CARTESIAN_POINT('',(-36.625,4.0,21.25));
#36=CARTESIAN_POINT('',(-40.0,4.0,5.5));
#37=B_SPLINE_CURVE_WITH_KNOTS('',3,(#1,#33,#34,#35,#36,#2),.UNSPECIFIED.,.F.,.F.,(4,1,1,4),(0.,.25,.75,1.),.UNSPECIFIED.);
#38=EDGE_CURVE('',#17,#18,#37,.T.);
#39=CARTESIAN_POINT('',(-40.0,4.0,-5.5));
#40=CARTESIAN_POINT('',(-36.625,4.0,-21.25));
#41=CARTESIAN_POINT('',(-21.25,4.0,-36.625));
#42=CARTESIAN_POINT('',(-5.5,4.0,-40.0));
#43=B_SPLINE_CURVE_WITH_KNOTS('',3,(#2,#39,#40,#41,#42,#3),.UNSPECIFIED.,.F.,.F.,(4,1,1,4),(0.,.25,.75,1.),.UNSPECIFIED.);
#44=EDGE_CURVE('',#18,#19,#43,.T.);
#45=CARTESIAN_POINT('',(5.5,4.0,-40.0));
#46=CARTESIAN_POINT('',(21.25,4.0,-36.625));
#47=CARTESIAN_POINT('',(36.625,4.0,-21.25));
#48=CARTESIAN_POINT('',(40.0,4.0,-5.5));
#49=B_SPLINE_CURVE_WITH_KNOTS('',3,(#3,#45,#46,#47,#48,#4),.UNSPECIFIED.,.F.,.F.,(4,1,1,4),(0.,.25,.75,1.),.UNSPECIFIED.);
#50=EDGE_CURVE('',#19,#20,#49,.T.);
#51=CARTESIAN_POINT('',(40.0,4.0,5.5));
#52=CARTESIAN_POINT('',(36.625,4.0,21.25));
#53=CARTESIAN_POINT('',(21.25,4.0,36.625));
#54=CARTESIAN_POINT('',(5.5,4.0,40.0));
#55=B_SPLINE_CURVE_WITH_KNOTS('',3,(#4,#51,#52,#53,#54,#1),.UNSPECIFIED.,.F.,.F.,(4,1,1,4),(0.,.25,.75,1.),.UNSPECIFIED.);
#56=EDGE_CURVE('',#20,#17,#55,.T.);
#57=CARTESIAN_POINT('',(-5.5,0.0,40.0));
#58=CARTESIAN_POINT('',(-21.25,0.0,36.625));
#59=CARTESIAN_POINT('',(-36.625,0.0,21.25));
#60=CARTESIAN_POINT('',(-40.0,0.0,5.5));
#61=B_SPLINE_CURVE_WITH_KNOTS('',3,(#5,#57,#58,#59,#60,#6),.UNSPECIFIED.,.F.,.F.,(4,1,1,4),(0.,.25,.75,1.),.UNSPECIFIED.);
#62=EDGE_CURVE('',#21,#22,#61,.T.);
#63=CARTESIAN_POINT('',(-40.0,0.0,-5.5));
#64=CARTESIAN_POINT('',(-36.625,0.0,-21.25));
#65=CARTESIAN_POINT('',(-21.25,0.0,-36.625));
#66=CARTESIAN_POINT('',(-5.5,0.0,-40.0));
#67=B_SPLINE_CURVE_WITH_KNOTS('',3,(#6,#63,#64,#65,#66,#7),.UNSPECIFIED.,.F.,.F.,(4,1,1,4),(0.,.25,.75,1.),.UNSPECIFIED.);
#68=EDGE_CURVE('',#22,#23,#67,.T.);
#69=CARTESIAN_POINT('',(5.5,0.0,-40.0));
#70=CARTESIAN_POINT('',(21.25,0.0,-36.625));
#71=CARTESIAN_POINT('',(36.625,0.0,-21.25));
#72=CARTESIAN_POINT('',(40.0,0.0,-5.5));
#73=B_SPLINE_CURVE_WITH_KNOTS('',3,(#7,#69,#70,#71,#72,#8),.UNSPECIFIED.,.F.,.F.,(4,1,1,4),(0.,.25,.75,1.),.UNSPECIFIED.);
#74=EDGE_CURVE('',#23,#24,#73,.T.);
#75=CARTESIAN_POINT('',(40.0,0.0,5.5));
#76=CARTESIAN_POINT('',(36.625,0.0,21.25));
#77=CARTESIAN_POINT('',(21.25,0.0,36.625));
#78=CARTESIAN_POINT('',(5.5,0.0,40.0));
#79=B_SPLINE_CURVE_WITH_KNOTS('',3,(#8,#75,#76,#77,#78,#5),.UNSPECIFIED.,.F.,.F.,(4,1,1,4),(0.,.25,.75,1.),.UNSPECIFIED.);
#80=EDGE_CURVE('',#24,#21,#79,.T.);
#81=CARTESIAN_POINT('',(-4.4,-6.0,32.0));
#82=CARTESIAN_POINT('',(-17.0,-6.0,29.3));
#83=CARTESIAN_POINT('',(-29.3,-6.0,17.0));
#84=CARTESIAN_POINT('',(-32.0,-6.0,4.4));
#85=B_SPLINE_CURVE_WITH_KNOTS('',3,(#9,#81,#82,#83,#84,#10),.UNSPECIFIED.,.F.,.F.,(4,1,1,4),(0.,.25,.75,1.),.UNSPECIFIED.);
#86=EDGE_CURVE('',#25,#26,#85,.T.);
#87=CARTESIAN_POINT('',(-32.0,-6.0,-4.4));
#88=CARTESIAN_POINT('',(-29.3,-6.0,-17.0));
#89=CARTESIAN_POINT('',(-17.0,-6.0,-29.3));
#90=CARTESIAN_POINT('',(-4.4,-6.0,-32.0));
#91=B_SPLINE_CURVE_WITH_KNOTS('',3,(#10,#87,#88,#89,#90,#11),.UNSPECIFIED.,.F.,.F.,(4,1,1,4),(0.,.25,.75,1.),.UNSPECIFIED.);
#92=EDGE_CURVE('',#26,#27,#91,.T.);
#93=CARTESIAN_POINT('',(4.4,-6.0,-32.0));
#94=CARTESIAN_POINT('',(17.0,-6.0,-29.3));
#95=CARTESIAN_POINT('',(29.3,-6.0,-17.0));
#96=CARTESIAN_POINT('',(32.0,-6.0,-4.4));
#97=B_SPLINE_CURVE_WITH_KNOTS('',3,(#11,#93,#94,#95,#96,#12),.UNSPECIFIED.,.F.,.F.,(4,1,1,4),(0.,.25,.75,1.),.UNSPECIFIED.);
#98=EDGE_CURVE('',#27,#28,#97,.T.);
#99=CARTESIAN_POINT('',(32.0,-6.0,4.4));
#100=CARTESIAN_POINT('',(29.3,-6.0,17.0));
#101=CARTESIAN_POINT('',(17.0,-6.0,29.3));
#102=CARTESIAN_POINT('',(4.4,-6.0,32.0));
#103=B_SPLINE_CURVE_WITH_KNOTS('',3,(#12,#99,#100,#101,#102,#9),.UNSPECIFIED.,.F.,.F.,(4,1,1,4),(0.,.25,.75,1.),.UNSPECIFIED.);
#104=EDGE_CURVE('',#28,#25,#103,.T.);
#105=CARTESIAN_POINT('',(-4.125,-20.0,30.0));
#106=CARTESIAN_POINT('',(-15.9375,-20.0,27.46875));
#107=CARTESIAN_POINT('',(-27.46875,-20.0,15.9375));
#108=CARTESIAN_POINT('',(-30.0,-20.0,4.125));
#109=B_SPLINE_CURVE_WITH_KNOTS('',3,(#13,#105,#106,#107,#108,#14),.UNSPECIFIED.,.F.,.F.,(4,1,1,4),(0.,.25,.75,1.),.UNSPECIFIED.);
#110=EDGE_CURVE('',#29,#30,#109,.T.);
#111=CARTESIAN_POINT('',(-30.0,-20.0,-4.125));
#112=CARTESIAN_POINT('',(-27.46875,-20.0,-15.9375));
#113=CARTESIAN_POINT('',(-15.9375,-20.0,-27.46875));
#114=CARTESIAN_POINT('',(-4.125,-20.0,-30.0));
#115=B_SPLINE_CURVE_WITH_KNOTS('',3,(#14,#111,#112,#113,#114,#15),.UNSPECIFIED.,.F.,.F.,(4,1,1,4),(0.,.25,.75,1.),.UNSPECIFIED.);
#116=EDGE_CURVE('',#30,#31,#115,.T.);
#117=CARTESIAN_POINT('',(4.125,-20.0,-30.0));
#118=CARTESIAN_POINT('',(15.9375,-20.0,-27.46875));
#119=CARTESIAN_POINT('',(27.46875,-20.0,-15.9375));
#120=CARTESIAN_POINT('',(30.0,-20.0,-4.125));
#121=B_SPLINE_CURVE_WITH_KNOTS('',3,(#15,#117,#118,#119,#120,#16),.UNSPECIFIED.,.F.,.F.,(4,1,1,4),(0.,.25,.75,1.),.UNSPECIFIED.);
#122=EDGE_CURVE('',#31,#32,#121,.T.);
#123=CARTESIAN_POINT('',(30.0,-20.0,4.125));
#124=CARTESIAN_POINT('',(27.46875,-20.0,15.9375));
#125=CARTESIAN_POINT('',(15.9375,-20.0,27.46875));
#126=CARTESIAN_POINT('',(4.125,-20.0,30.0));
#127=B_SPLINE_CURVE_WITH_KNOTS('',3,(#16,#123,#124,#125,#126,#13),.UNSPECIFIED.,.F.,.F.,(4,1,1,4),(0.,.25,.75,1.),.UNSPECIFIED.);
#128=EDGE_CURVE('',#32,#29,#127,.T.);
#129=CARTESIAN_POINT('',(0.0,2.6666666666666665,40.0));
#130=CARTESIAN_POINT('',(0.0,1.3333333333333333,40.0));
#131=B_SPLINE_CURVE_WITH_KNOTS('',3,(#1,#129,#130,#5),.UNSPECIFIED.,.F.,.F.,(4,4),(0.,1.),.UNSPECIFIED.);
#132=EDGE_CURVE('',#17,#21,#131,.T.);
#133=CARTESIAN_POINT('',(-40.0,2.6666666666666665,0.0));
#134=CARTESIAN_POINT('',(-40.0,1.3333333333333333,0.0));
#135=B_SPLINE_CURVE_WITH_KNOTS('',3,(#2,#133,#134,#6),.UNSPECIFIED.,.F.,.F.,(4,4),(0.,1.),.UNSPECIFIED.);
#136=EDGE_CURVE('',#18,#22,#135,.T.);
#137=CARTESIAN_POINT('',(0.0,2.6666666666666665,-40.0));
#138=CARTESIAN_POINT('',(0.0,1.3333333333333333,-40.0));
#139=B_SPLINE_CURVE_WITH_KNOTS('',3,(#3,#137,#138,#7),.UNSPECIFIED.,.F.,.F.,(4,4),(0.,1.),.UNSPECIFIED.);
#140=EDGE_CURVE('',#19,#23,#139,.T.);
#141=CARTESIAN_POINT('',(40.0,2.6666666666666665,0.0));
#142=CARTESIAN_POINT('',(40.0,1.3333333333333333,0.0));
#143=B_SPLINE_CURVE_WITH_KNOTS('',3,(#4,#141,#142,#8),.UNSPECIFIED.,.F.,.F.,(4,4),(0.,1.),.UNSPECIFIED.);
#144=EDGE_CURVE('',#20,#24,#143,.T.);
#145=CARTESIAN_POINT('',(0.0,4.0,40.0));
#146=CARTESIAN_POINT('',(0.0,2.6666666666666665,40.0));
#147=CARTESIAN_POINT('',(0.0,1.3333333333333333,40.0));
#148=CARTESIAN_POINT('',(0.0,0.0,40.0));
#149=CARTESIAN_POINT('',(-5.5,4.0,40.0));
#150=CARTESIAN_POINT('',(-5.5,2.6666666666666665,40.0));
#151=CARTESIAN_POINT('',(-5.5,1.3333333333333333,40.0));
#152=CARTESIAN_POINT('',(-5.5,0.0,40.0));
#153=CARTESIAN_POINT('',(-21.25,4.0,36.625));
#154=CARTESIAN_POINT('',(-21.25,2.6666666666666665,36.625));
#155=CARTESIAN_POINT('',(-21.25,1.3333333333333333,36.625));
#156=CARTESIAN_POINT('',(-21.25,0.0,36.625));
#157=CARTESIAN_POINT('',(-36.625,4.0,21.25));
#158=CARTESIAN_POINT('',(-36.625,2.6666666666666665,21.25));
#159=CARTESIAN_POINT('',(-36.625,1.3333333333333333,21.25));
#160=CARTESIAN_POINT('',(-36.625,0.0,21.25));
#161=CARTESIAN_POINT('',(-40.0,4.0,5.5));
#162=CARTESIAN_POINT('',(-40.0,2.6666666666666665,5.5));
#163=CARTESIAN_POINT('',(-40.0,1.3333333333333333,5.5));
#164=CARTESIAN_POINT('',(-40.0,0.0,5.5));
#165=CARTESIAN_POINT('',(-40.0,4.0,0.0));
#166=CARTESIAN_POINT('',(-40.0,2.6666666666666665,0.0));
#167=CARTESIAN_POINT('',(-40.0,1.3333333333333333,0.0));
#168=CARTESIAN_POINT('',(-40.0,0.0,0.0));
#169=B_SPLINE_SURFACE_WITH_KNOTS('',3,3,((#145,#146,#147,#148),(#149,#150,#151,#152),(#153,#154,#155,#156),(#157,#158,#159,#160),(#161,#162,#163,#164),(#165,#166,#167,#168)),.UNSPECIFIED.,.F.,.F.,.F.,(4,1,1,4),(4,4),(0.,.25,.75,1.),(0.,1.),.UNSPECIFIED.);
#170=ORIENTED_EDGE('',*,*,#38,.T.);
#171=ORIENTED_EDGE('',*,*,#136,.T.);
#172=ORIENTED_EDGE('',*,*,#62,.F.);
#173=ORIENTED_EDGE('',*,*,#132,.F.);
#174=EDGE_LOOP('',(#170,#171,#172,#173));
#175=FACE_OUTER_BOUND('',#174,.T.);
#176=ADVANCED_FACE('',(#175),#169,.T.);
#177=CARTESIAN_POINT('',(-40.0,4.0,0.0));
#178=CARTESIAN_POINT('',(-40.0,2.6666666666666665,0.0));
#179=CARTESIAN_POINT('',(-40.0,1.3333333333333333,0.0));
#180=CARTESIAN_POINT('',(-40.0,0.0,0.0));
#181=CARTESIAN_POINT('',(-40.0,4.0,-5.5));
#182=CARTESIAN_POINT('',(-40.0,2.6666666666666665,-5.5));
#183=CARTESIAN_POINT('',(-40.0,1.3333333333333333,-5.5));
#184=CARTESIAN_POINT('',(-40.0,0.0,-5.5));
#185=CARTESIAN_POINT('',(-36.625,4.0,-21.25));
#186=CARTESIAN_POINT('',(-36.625,2.6666666666666665,-21.25));
#187=CARTESIAN_POINT('',(-36.625,1.3333333333333333,-21.25));
#188=CARTESIAN_POINT('',(-36.625,0.0,-21.25));
#189=CARTESIAN_POINT('',(-21.25,4.0,-36.625));
#190=CARTESIAN_POINT('',(-21.25,2.6666666666666665,-36.625));
#191=CARTESIAN_POINT('',(-21.25,1.3333333333333333,-36.625));
#192=CARTESIAN_POINT('',(-21.25,0.0,-36.625));
#193=CARTESIAN_POINT('',(-5.5,4.0,-40.0));
#194=CARTESIAN_POINT('',(-5.5,2.6666666666666665,-40.0));
#195=CARTESIAN_POINT('',(-5.5,1.3333333333333333,-40.0));
#196=CARTESIAN_POINT('',(-5.5,0.0,-40.0));
#197=CARTESIAN_POINT('',(0.0,4.0,-40.0));
#198=CARTESIAN_POINT('',(0.0,2.6666666666666665,-40.0));
#199=CARTESIAN_POINT('',(0.0,1.3333333333333333,-40.0));
#200=CARTESIAN_POINT('',(0.0,0.0,-40.0));
#201=B_SPLINE_SURFACE_WITH_KNOTS('',3,3,((#177,#178,#179,#180),(#181,#182,#183,#184),(#185,#186,#187,#188),(#189,#190,#191,#192),(#193,#194,#195,#196),(#197,#198,#199,#200)),.UNSPECIFIED.,.F.,.F.,.F.,(4,1,1,4),(4,4),(0.,.25,.75,1.),(0.,1.),.UNSPECIFIED.);
#202=ORIENTED_EDGE('',*,*,#44,.T.);
#203=ORIENTED_EDGE('',*,*,#140,.T.);
#204=ORIENTED_EDGE('',*,*,#68,.F.);
#205=ORIENTED_EDGE('',*,*,#136,.F.);
#206=EDGE_LOOP('',(#202,#203,#204,#205));
#207=FACE_OUTER_BOUND('',#206,.T.);
#208=ADVANCED_FACE('',(#207),#201,.T.);
#209=CARTESIAN_POINT('',(0.0,4.0,-40.0));
#210=CARTESIAN_POINT('',(0.0,2.6666666666666665,-40.0));
#211=CARTESIAN_POINT('',(0.0,1.3333333333333333,-40.0));
#212=CARTESIAN_POINT('',(0.0,0.0,-40.0));
#213=CARTESIAN_POINT('',(5.5,4.0,-40.0));
#214=CARTESIAN_POINT('',(5.5,2.6666666666666665,-40.0));
#215=CARTESIAN_POINT('',(5.5,1.3333333333333333,-40.0));
#216=CARTESIAN_POINT('',(5.5,0.0,-40.0));
#217=CARTESIAN_POINT('',(21.25,4.0,-36.625));
#218=CARTESIAN_POINT('',(21.25,2.6666666666666665,-36.625));
#219=CARTESIAN_POINT('',(21.25,1.3333333333333333,-36.625));
#220=CARTESIAN_POINT('',(21.25,0.0,-36.625));
#221=CARTESIAN_POINT('',(36.625,4.0,-21.25));
#222=CARTESIAN_POINT('',(36.625,2.6666666666666665,-21.25));
#223=CARTESIAN_POINT('',(36.625,1.3333333333333333,-21.25));
#224=CARTESIAN_POINT('',(36.625,0.0,-21.25));
#225=CARTESIAN_POINT('',(40.0,4.0,-5.5));
#226=CARTESIAN_POINT('',(40.0,2.6666666666666665,-5.5));
#227=CARTESIAN_POINT('',(40.0,1.3333333333333333,-5.5));
#228=CARTESIAN_POINT('',(40.0,0.0,-5.5));
#229=CARTESIAN_POINT('',(40.0,4.0,0.0));
#230=CARTESIAN_POINT('',(40.0,2.6666666666666665,0.0));
#231=CARTESIAN_POINT('',(40.0,1.3333333333333333,0.0));
#232=CARTESIAN_POINT('',(40.0,0.0,0.0));
#233=B_SPLINE_SURFACE_WITH_KNOTS('',3,3,((#209,#210,#211,#212),(#213,#214,#215,#216),(#217,#218,#219,#220),(#221,#222,#223,#224),(#225,#226,#227,#228),(#229,#230,#231,#232)),.UNSPECIFIED.,.F.,.F.,.F.,(4,1,1,4),(4,4),(0.,.25,.75,1.),(0.,1.),.UNSPECIFIED.);
#234=ORIENTED_EDGE('',*,*,#50,.T.);
#235=ORIENTED_EDGE('',*,*,#144,.T.);
#236=ORIENTED_EDGE('',*,*,#74,.F.);
#237=ORIENTED_EDGE('',*,*,#140,.F.);
#238=EDGE_LOOP('',(#234,#235,#236,#237));
#239=FACE_OUTER_BOUND('',#238,.T.);
#240=ADVANCED_FACE('',(#239),#233,.T.);
#241=CARTESIAN_POINT('',(40.0,4.0,0.0));
#242=CARTESIAN_POINT('',(40.0,2.6666666666666665,0.0));
#243=CARTESIAN_POINT('',(40.0,1.3333333333333333,0.0));
#244=CARTESIAN_POINT('',(40.0,0.0,0.0));
#245=CARTESIAN_POINT('',(40.0,4.0,5.5));
#246=CARTESIAN_POINT('',(40.0,2.6666666666666665,5.5));
#247=CARTESIAN_POINT('',(40.0,1.3333333333333333,5.5));
#248=CARTESIAN_POINT('',(40.0,0.0,5.5));
#249=CARTESIAN_POINT('',(36.625,4.0,21.25));
#250=CARTESIAN_POINT('',(36.625,2.6666666666666665,21.25));
#251=CARTESIAN_POINT('',(36.625,1.3333333333333333,21.25));
#252=CARTESIAN_POINT('',(36.625,0.0,21.25));
#253=CARTESIAN_POINT('',(21.25,4.0,36.625));
#254=CARTESIAN_POINT('',(21.25,2.6666666666666665,36.625));
#255=CARTESIAN_POINT('',(21.25,1.3333333333333333,36.625));
#256=CARTESIAN_POINT('',(21.25,0.0,36.625));
#257=CARTESIAN_POINT('',(5.5,4.0,40.0));
#258=CARTESIAN_POINT('',(5.5,2.6666666666666665,40.0));
#259=CARTESIAN_POINT('',(5.5,1.3333333333333333,40.0));
#260=CARTESIAN_POINT('',(5.5,0.0,40.0));
#261=CARTESIAN_POINT('',(0.0,4.0,40.0));
#262=CARTESIAN_POINT('',(0.0,2.6666666666666665,40.0));
#263=CARTESIAN_POINT('',(0.0,1.3333333333333333,40.0));
#264=CARTESIAN_POINT('',(0.0,0.0,40.0));
#265=B_SPLINE_SURFACE_WITH_KNOTS('',3,3,((#241,#242,#243,#244),(#245,#246,#247,#248),(#249,#250,#251,#252),(#253,#254,#255,#256),(#257,#258,#259,#260),(#261,#262,#263,#264)),.UNSPECIFIED.,.F.,.F.,.F.,(4,1,1,4),(4,4),(0.,.25,.75,1.),(0.,1.),.UNSPECIFIED.);
#266=ORIENTED_EDGE('',*,*,#56,.T.);
#267=ORIENTED_EDGE('',*,*,#132,.T.);
#268=ORIENTED_EDGE('',*,*,#80,.F.);
#269=ORIENTED_EDGE('',*,*,#144,.F.);
#270=EDGE_LOOP('',(#266,#267,#268,#269));
#271=FACE_OUTER_BOUND('',#270,.T.);
#272=ADVANCED_FACE('',(#271),#265,.T.);
#273=CARTESIAN_POINT('',(0.0,0.001,38.0));
#274=CARTESIAN_POINT('',(0.0,-0.5,36.0));
#275=CARTESIAN_POINT('',(0.0,-3.0,34.0));
#276=CARTESIAN_POINT('',(0.0,-5.0,33.0));
#277=B_SPLINE_CURVE_WITH_KNOTS('',3,(#5,#273,#274,#275,#276,#9),.UNSPECIFIED.,.F.,.F.,(4,1,1,4),(0.,.25,.75,1.),.UNSPECIFIED.);
#278=EDGE_CURVE('',#21,#25,#277,.T.);
#279=CARTESIAN_POINT('',(-38.0,0.001,0.0));
#280=CARTESIAN_POINT('',(-36.0,-0.5,0.0));
#281=CARTESIAN_POINT('',(-34.0,-3.0,0.0));
#282=CARTESIAN_POINT('',(-33.0,-5.0,0.0));
#283=B_SPLINE_CURVE_WITH_KNOTS('',3,(#6,#279,#280,#281,#282,#10),.UNSPECIFIED.,.F.,.F.,(4,1,1,4),(0.,.25,.75,1.),.UNSPECIFIED.);
#284=EDGE_CURVE('',#22,#26,#283,.T.);
#285=CARTESIAN_POINT('',(0.0,0.001,-38.0));
#286=CARTESIAN_POINT('',(0.0,-0.5,-36.0));
#287=CARTESIAN_POINT('',(0.0,-3.0,-34.0));
#288=CARTESIAN_POINT('',(0.0,-5.0,-33.0));
#289=B_SPLINE_CURVE_WITH_KNOTS('',3,(#7,#285,#286,#287,#288,#11),.UNSPECIFIED.,.F.,.F.,(4,1,1,4),(0.,.25,.75,1.),.UNSPECIFIED.);
#290=EDGE_CURVE('',#23,#27,#289,.T.);
#291=CARTESIAN_POINT('',(38.0,0.001,0.0));
#292=CARTESIAN_POINT('',(36.0,-0.5,0.0));
#293=CARTESIAN_POINT('',(34.0,-3.0,0.0));
#294=CARTESIAN_POINT('',(33.0,-5.0,0.0));
#295=B_SPLINE_CURVE_WITH_KNOTS('',3,(#8,#291,#292,#293,#294,#12),.UNSPECIFIED.,.F.,.F.,(4,1,1,4),(0.,.25,.75,1.),.UNSPECIFIED.);
#296=EDGE_CURVE('',#24,#28,#295,.T.);
#297=CARTESIAN_POINT('',(0.0,0.0,40.0));
#298=CARTESIAN_POINT('',(0.0,0.001,38.0));
#299=CARTESIAN_POINT('',(0.0,-0.5,36.0));
#300=CARTESIAN_POINT('',(0.0,-3.0,34.0));
#301=CARTESIAN_POINT('',(0.0,-5.0,33.0));
#302=CARTESIAN_POINT('',(0.0,-6.0,32.0));
#303=CARTESIAN_POINT('',(-5.5,0.0,40.0));
#304=CARTESIAN_POINT('',(-5.225,0.001,38.0));
#305=CARTESIAN_POINT('',(-4.95,-0.5,36.0));
#306=CARTESIAN_POINT('',(-4.675,-3.0,34.0));
#307=CARTESIAN_POINT('',(-4.5375,-5.0,33.0));
#308=CARTESIAN_POINT('',(-4.4,-6.0,32.0));
#309=CARTESIAN_POINT('',(-21.25,0.0,36.625));
#310=CARTESIAN_POINT('',(-20.1875,0.001,34.79375));
#311=CARTESIAN_POINT('',(-19.125,-0.5,32.9625));
#312=CARTESIAN_POINT('',(-18.0625,-3.0,31.13125));
#313=CARTESIAN_POINT('',(-17.53125,-5.0,30.215625));
#314=CARTESIAN_POINT('',(-17.0,-6.0,29.3));
#315=CARTESIAN_POINT('',(-36.625,0.0,21.25));
#316=CARTESIAN_POINT('',(-34.79375,0.001,20.1875));
#317=CARTESIAN_POINT('',(-32.9625,-0.5,19.125));
#318=CARTESIAN_POINT('',(-31.13125,-3.0,18.0625));
#319=CARTESIAN_POINT('',(-30.215625,-5.0,17.53125));
#320=CARTESIAN_POINT('',(-29.3,-6.0,17.0));
#321=CARTESIAN_POINT('',(-40.0,0.0,5.5));
#322=CARTESIAN_POINT('',(-38.0,0.001,5.225));
#323=CARTESIAN_POINT('',(-36.0,-0.5,4.95));
#324=CARTESIAN_POINT('',(-34.0,-3.0,4.675));
#325=CARTESIAN_POINT('',(-33.0,-5.0,4.5375));
#326=CARTESIAN_POINT('',(-32.0,-6.0,4.4));
#327=CARTESIAN_POINT('',(-40.0,0.0,0.0));
#328=CARTESIAN_POINT('',(-38.0,0.001,0.0));
#329=CARTESIAN_POINT('',(-36.0,-0.5,0.0));
#330=CARTESIAN_POINT('',(-34.0,-3.0,0.0));
#331=CARTESIAN_POINT('',(-33.0,-5.0,0.0));
#332=CARTESIAN_POINT('',(-32.0,-6.0,0.0));
#333=B_SPLINE_SURFACE_WITH_KNOTS('',3,3,((#297,#298,#299,#300,#301,#302),(#303,#304,#305,#306,#307,#308),(#309,#310,#311,#312,#313,#314),(#315,#316,#317,#318,#319,#320),(#321,#322,#323,#324,#325,#326),(#327,#328,#329,#330,#331,#332)),.UNSPECIFIED.,.F.,.F.,.F.,(4,1,1,4),(4,1,1,4),(0.,.25,.75,1.),(0.,.25,.75,1.),.UNSPECIFIED.);
#334=ORIENTED_EDGE('',*,*,#62,.T.);
#335=ORIENTED_EDGE('',*,*,#284,.T.);
#336=ORIENTED_EDGE('',*,*,#86,.F.);
#337=ORIENTED_EDGE('',*,*,#278,.F.);
#338=EDGE_LOOP('',(#334,#335,#336,#337));
#339=FACE_OUTER_BOUND('',#338,.T.);
#340=ADVANCED_FACE('',(#339),#333,.T.);
#341=CARTESIAN_POINT('',(-40.0,0.0,0.0));
#342=CARTESIAN_POINT('',(-38.0,0.001,0.0));
#343=CARTESIAN_POINT('',(-36.0,-0.5,0.0));
#344=CARTESIAN_POINT('',(-34.0,-3.0,0.0));
#345=CARTESIAN_POINT('',(-33.0,-5.0,0.0));
#346=CARTESIAN_POINT('',(-32.0,-6.0,0.0));
#347=CARTESIAN_POINT('',(-40.0,0.0,-5.5));
#348=CARTESIAN_POINT('',(-38.0,0.001,-5.225));
#349=CARTESIAN_POINT('',(-36.0,-0.5,-4.95));
#350=CARTESIAN_POINT('',(-34.0,-3.0,-4.675));
#351=CARTESIAN_POINT('',(-33.0,-5.0,-4.5375));
#352=CARTESIAN_POINT('',(-32.0,-6.0,-4.4));
#353=CARTESIAN_POINT('',(-36.625,0.0,-21.25));
#354=CARTESIAN_POINT('',(-34.79375,0.001,-20.1875));
#355=CARTESIAN_POINT('',(-32.9625,-0.5,-19.125));
#356=CARTESIAN_POINT('',(-31.13125,-3.0,-18.0625));
#357=CARTESIAN_POINT('',(-30.215625,-5.0,-17.53125));
#358=CARTESIAN_POINT('',(-29.3,-6.0,-17.0));
#359=CARTESIAN_POINT('',(-21.25,0.0,-36.625));
#360=CARTESIAN_POINT('',(-20.1875,0.001,-34.79375));
#361=CARTESIAN_POINT('',(-19.125,-0.5,-32.9625));
#362=CARTESIAN_POINT('',(-18.0625,-3.0,-31.13125));
#363=CARTESIAN_POINT('',(-17.53125,-5.0,-30.215625));
#364=CARTESIAN_POINT('',(-17.0,-6.0,-29.3));
#365=CARTESIAN_POINT('',(-5.5,0.0,-40.0));
#366=CARTESIAN_POINT('',(-5.225,0.001,-38.0));
#367=CARTESIAN_POINT('',(-4.95,-0.5,-36.0));
#368=CARTESIAN_POINT('',(-4.675,-3.0,-34.0));
#369=CARTESIAN_POINT('',(-4.5375,-5.0,-33.0));
#370=CARTESIAN_POINT('',(-4.4,-6.0,-32.0));
#371=CARTESIAN_POINT('',(0.0,0.0,-40.0));
#372=CARTESIAN_POINT('',(0.0,0.001,-38.0));
#373=CARTESIAN_POINT('',(0.0,-0.5,-36.0));
#374=CARTESIAN_POINT('',(0.0,-3.0,-34.0));
#375=CARTESIAN_POINT('',(0.0,-5.0,-33.0));
#376=CARTESIAN_POINT('',(0.0,-6.0,-32.0));
#377=B_SPLINE_SURFACE_WITH_KNOTS('',3,3,((#341,#342,#343,#344,#345,#346),(#347,#348,#349,#350,#351,#352),(#353,#354,#355,#356,#357,#358),(#359,#360,#361,#362,#363,#364),(#365,#366,#367,#368,#369,#370),(#371,#372,#373,#374,#375,#376)),.UNSPECIFIED.,.F.,.F.,.F.,(4,1,1,4),(4,1,1,4),(0.,.25,.75,1.),(0.,.25,.75,1.),.UNSPECIFIED.);
#378=ORIENTED_EDGE('',*,*,#68,.T.);
#379=ORIENTED_EDGE('',*,*,#290,.T.);
#380=ORIENTED_EDGE('',*,*,#92,.F.);
#381=ORIENTED_EDGE('',*,*,#284,.F.);
#382=EDGE_LOOP('',(#378,#379,#380,#381));
#383=FACE_OUTER_BOUND('',#382,.T.);
#384=ADVANCED_FACE('',(#383),#377,.T.);
#385=CARTESIAN_POINT('',(0.0,0.0,-40.0));
#386=CARTESIAN_POINT('',(0.0,0.001,-38.0));
#387=CARTESIAN_POINT('',(0.0,-0.5,-36.0));
#388=CARTESIAN_POINT('',(0.0,-3.0,-34.0));
#389=CARTESIAN_POINT('',(0.0,-5.0,-33.0));
#390=CARTESIAN_POINT('',(0.0,-6.0,-32.0));
#391=CARTESIAN_POINT('',(5.5,0.0,-40.0));
#392=CARTESIAN_POINT('',(5.225,0.001,-38.0));
#393=CARTESIAN_POINT('',(4.95,-0.5,-36.0));
#394=CARTESIAN_POINT('',(4.675,-3.0,-34.0));
#395=CARTESIAN_POINT('',(4.5375,-5.0,-33.0));
#396=CARTESIAN_POINT('',(4.4,-6.0,-32.0));
#397=CARTESIAN_POINT('',(21.25,0.0,-36.625));
#398=CARTESIAN_POINT('',(20.1875,0.001,-34.79375));
#399=CARTESIAN_POINT('',(19.125,-0.5,-32.9625));
#400=CARTESIAN_POINT('',(18.0625,-3.0,-31.13125));
#401=CARTESIAN_POINT('',(17.53125,-5.0,-30.215625));
#402=CARTESIAN_POINT('',(17.0,-6.0,-29.3));
#403=CARTESIAN_POINT('',(36.625,0.0,-21.25));
#404=CARTESIAN_POINT('',(34.79375,0.001,-20.1875));
#405=CARTESIAN_POINT('',(32.9625,-0.5,-19.125));
#406=CARTESIAN_POINT('',(31.13125,-3.0,-18.0625));
#407=CARTESIAN_POINT('',(30.215625,-5.0,-17.53125));
#408=CARTESIAN_POINT('',(29.3,-6.0,-17.0));
#409=CARTESIAN_POINT('',(40.0,0.0,-5.5));
#410=CARTESIAN_POINT('',(38.0,0.001,-5.225));
#411=CARTESIAN_POINT('',(36.0,-0.5,-4.95));
#412=CARTESIAN_POINT('',(34.0,-3.0,-4.675));
#413=CARTESIAN_POINT('',(33.0,-5.0,-4.5375));
#414=CARTESIAN_POINT('',(32.0,-6.0,-4.4));
#415=CARTESIAN_POINT('',(40.0,0.0,0.0));
#416=CARTESIAN_POINT('',(38.0,0.001,0.0));
#417=CARTESIAN_POINT('',(36.0,-0.5,0.0));
#418=CARTESIAN_POINT('',(34.0,-3.0,0.0));
#419=CARTESIAN_POINT('',(33.0,-5.0,0.0));
#420=CARTESIAN_POINT('',(32.0,-6.0,0.0));
#421=B_SPLINE_SURFACE_WITH_KNOTS('',3,3,((#385,#386,#387,#388,#389,#390),(#391,#392,#393,#394,#395,#396),(#397,#398,#399,#400,#401,#402),(#403,#404,#405,#406,#407,#408),(#409,#410,#411,#412,#413,#414),(#415,#416,#417,#418,#419,#420)),.UNSPECIFIED.,.F.,.F.,.F.,(4,1,1,4),(4,1,1,4),(0.,.25,.75,1.),(0.,.25,.75,1.),.UNSPECIFIED.);
#422=ORIENTED_EDGE('',*,*,#74,.T.);
#423=ORIENTED_EDGE('',*,*,#296,.T.);
#424=ORIENTED_EDGE('',*,*,#98,.F.);
#425=ORIENTED_EDGE('',*,*,#290,.F.);
#426=EDGE_LOOP('',(#422,#423,#424,#425));
#427=FACE_OUTER_BOUND('',#426,.T.);
#428=ADVANCED_FACE('',(#427),#421,.T.);
#429=CARTESIAN_POINT('',(40.0,0.0,0.0));
#430=CARTESIAN_POINT('',(38.0,0.001,0.0));
#431=CARTESIAN_POINT('',(36.0,-0.5,0.0));
#432=CARTESIAN_POINT('',(34.0,-3.0,0.0));
#433=CARTESIAN_POINT('',(33.0,-5.0,0.0));
#434=CARTESIAN_POINT('',(32.0,-6.0,0.0));
#435=CARTESIAN_POINT('',(40.0,0.0,5.5));
#436=CARTESIAN_POINT('',(38.0,0.001,5.225));
#437=CARTESIAN_POINT('',(36.0,-0.5,4.95));
#438=CARTESIAN_POINT('',(34.0,-3.0,4.675));
#439=CARTESIAN_POINT('',(33.0,-5.0,4.5375));
#440=CARTESIAN_POINT('',(32.0,-6.0,4.4));
#441=CARTESIAN_POINT('',(36.625,0.0,21.25));
#442=CARTESIAN_POINT('',(34.79375,0.001,20.1875));
#443=CARTESIAN_POINT('',(32.9625,-0.5,19.125));
#444=CARTESIAN_POINT('',(31.13125,-3.0,18.0625));
#445=CARTESIAN_POINT('',(30.215625,-5.0,17.53125));
#446=CARTESIAN_POINT('',(29.3,-6.0,17.0));
#447=CARTESIAN_POINT('',(21.25,0.0,36.625));
#448=CARTESIAN_POINT('',(20.1875,0.001,34.79375));
#449=CARTESIAN_POINT('',(19.125,-0.5,32.9625));
#450=CARTESIAN_POINT('',(18.0625,-3.0,31.13125));
#451=CARTESIAN_POINT('',(17.53125,-5.0,30.215625));
#452=CARTESIAN_POINT('',(17.0,-6.0,29.3));
#453=CARTESIAN_POINT('',(5.5,0.0,40.0));
#454=CARTESIAN_POINT('',(5.225,0.001,38.0));
#455=CARTESIAN_POINT('',(4.95,-0.5,36.0));
#456=CARTESIAN_POINT('',(4.675,-3.0,34.0));
#457=CARTESIAN_POINT('',(4.5375,-5.0,33.0));
#458=CARTESIAN_POINT('',(4.4,-6.0,32.0));
#459=CARTESIAN_POINT('',(0.0,0.0,40.0));
#460=CARTESIAN_POINT('',(0.0,0.001,38.0));
#461=CARTESIAN_POINT('',(0.0,-0.5,36.0));
#462=CARTESIAN_POINT('',(0.0,-3.0,34.0));
#463=CARTESIAN_POINT('',(0.0,-5.0,33.0));
#464=CARTESIAN_POINT('',(0.0,-6.0,32.0));
#465=B_SPLINE_SURFACE_WITH_KNOTS('',3,3,((#429,#430,#431,#432,#433,#434),(#435,#436,#437,#438,#439,#440),(#441,#442,#443,#444,#445,#446),(#447,#448,#449,#450,#451,#452),(#453,#454,#455,#456,#457,#458),(#459,#460,#461,#462,#463,#464)),.UNSPECIFIED.,.F.,.F.,.F.,(4,1,1,4),(4,1,1,4),(0.,.25,.75,1.),(0.,.25,.75,1.),.UNSPECIFIED.);
#466=ORIENTED_EDGE('',*,*,#80,.T.);
#467=ORIENTED_EDGE('',*,*,#278,.T.);
#468=ORIENTED_EDGE('',*,*,#104,.F.);
#469=ORIENTED_EDGE('',*,*,#296,.F.);
#470=EDGE_LOOP('',(#466,#467,#468,#469));
#471=FACE_OUTER_BOUND('',#470,.T.);
#472=ADVANCED_FACE('',(#471),#465,.T.);
#473=CARTESIAN_POINT('',(0.0,-10.666666666666666,31.333333333333332));
#474=CARTESIAN_POINT('',(0.0,-15.333333333333334,30.666666666666668));
#475=B_SPLINE_CURVE_WITH_KNOTS('',3,(#9,#473,#474,#13),.UNSPECIFIED.,.F.,.F.,(4,4),(0.,1.),.UNSPECIFIED.);
#476=EDGE_CURVE('',#25,#29,#475,.T.);
#477=CARTESIAN_POINT('',(-31.333333333333332,-10.666666666666666,0.0));
#478=CARTESIAN_POINT('',(-30.666666666666668,-15.333333333333334,0.0));
#479=B_SPLINE_CURVE_WITH_KNOTS('',3,(#10,#477,#478,#14),.UNSPECIFIED.,.F.,.F.,(4,4),(0.,1.),.UNSPECIFIED.);
#480=EDGE_CURVE('',#26,#30,#479,.T.);
#481=CARTESIAN_POINT('',(0.0,-10.666666666666666,-31.333333333333332));
#482=CARTESIAN_POINT('',(0.0,-15.333333333333334,-30.666666666666668));
#483=B_SPLINE_CURVE_WITH_KNOTS('',3,(#11,#481,#482,#15),.UNSPECIFIED.,.F.,.F.,(4,4),(0.,1.),.UNSPECIFIED.);
#484=EDGE_CURVE('',#27,#31,#483,.T.);
#485=CARTESIAN_POINT('',(31.333333333333332,-10.666666666666666,0.0));
#486=CARTESIAN_POINT('',(30.666666666666668,-15.333333333333334,0.0));
#487=B_SPLINE_CURVE_WITH_KNOTS('',3,(#12,#485,#486,#16),.UNSPECIFIED.,.F.,.F.,(4,4),(0.,1.),.UNSPECIFIED.);
#488=EDGE_CURVE('',#28,#32,#487,.T.);
#489=CARTESIAN_POINT('',(0.0,-6.0,32.0));
#490=CARTESIAN_POINT('',(0.0,-10.666666666666666,31.333333333333332));
#491=CARTESIAN_POINT('',(0.0,-15.333333333333334,30.666666666666668));
#492=CARTESIAN_POINT('',(0.0,-20.0,30.0));
#493=CARTESIAN_POINT('',(-4.4,-6.0,32.0));
#494=CARTESIAN_POINT('',(-4.308333333333334,-10.666666666666666,31.333333333333332));
#495=CARTESIAN_POINT('',(-4.216666666666667,-15.333333333333334,30.666666666666668));
#496=CARTESIAN_POINT('',(-4.125,-20.0,30.0));
#497=CARTESIAN_POINT('',(-17.0,-6.0,29.3));
#498=CARTESIAN_POINT('',(-16.645833333333332,-10.666666666666666,28.689583333333335));
#499=CARTESIAN_POINT('',(-16.291666666666668,-15.333333333333334,28.079166666666666));
#500=CARTESIAN_POINT('',(-15.9375,-20.0,27.46875));
#501=CARTESIAN_POINT('',(-29.3,-6.0,17.0));
#502=CARTESIAN_POINT('',(-28.689583333333335,-10.666666666666666,16.645833333333332));
#503=CARTESIAN_POINT('',(-28.079166666666666,-15.333333333333334,16.291666666666668));
#504=CARTESIAN_POINT('',(-27.46875,-20.0,15.9375));
#505=CARTESIAN_POINT('',(-32.0,-6.0,4.4));
#506=CARTESIAN_POINT('',(-31.333333333333332,-10.666666666666666,4.308333333333334));
#507=CARTESIAN_POINT('',(-30.666666666666668,-15.333333333333334,4.216666666666667));
#508=CARTESIAN_POINT('',(-30.0,-20.0,4.125));
#509=CARTESIAN_POINT('',(-32.0,-6.0,0.0));
#510=CARTESIAN_POINT('',(-31.333333333333332,-10.666666666666666,0.0));
#511=CARTESIAN_POINT('',(-30.666666666666668,-15.333333333333334,0.0));
#512=CARTESIAN_POINT('',(-30.0,-20.0,0.0));
#513=B_SPLINE_SURFACE_WITH_KNOTS('',3,3,((#489,#490,#491,#492),(#493,#494,#495,#496),(#497,#498,#499,#500),(#501,#502,#503,#504),(#505,#506,#507,#508),(#509,#510,#511,#512)),.UNSPECIFIED.,.F.,.F.,.F.,(4,1,1,4),(4,4),(0.,.25,.75,1.),(0.,1.),.UNSPECIFIED.);
#514=ORIENTED_EDGE('',*,*,#86,.T.);
#515=ORIENTED_EDGE('',*,*,#480,.T.);
#516=ORIENTED_EDGE('',*,*,#110,.F.);
#517=ORIENTED_EDGE('',*,*,#476,.F.);
#518=EDGE_LOOP('',(#514,#515,#516,#517));
#519=FACE_OUTER_BOUND('',#518,.T.);
#520=ADVANCED_FACE('',(#519),#513,.T.);
#521=CARTESIAN_POINT('',(-32.0,-6.0,0.0));
#522=CARTESIAN_POINT('',(-31.333333333333332,-10.666666666666666,0.0));
#523=CARTESIAN_POINT('',(-30.666666666666668,-15.333333333333334,0.0));
#524=CARTESIAN_POINT('',(-30.0,-20.0,0.0));
#525=CARTESIAN_POINT('',(-32.0,-6.0,-4.4));
#526=CARTESIAN_POINT('',(-31.333333333333332,-10.666666666666666,-4.308333333333334));
#527=CARTESIAN_POINT('',(-30.666666666666668,-15.333333333333334,-4.216666666666667));
#528=CARTESIAN_POINT('',(-30.0,-20.0,-4.125));
#529=CARTESIAN_POINT('',(-29.3,-6.0,-17.0));
#530=CARTESIAN_POINT('',(-28.689583333333335,-10.666666666666666,-16.645833333333332));
#531=CARTESIAN_POINT('',(-28.079166666666666,-15.333333333333334,-16.291666666666668));
#532=CARTESIAN_POINT('',(-27.46875,-20.0,-15.9375));
#533=CARTESIAN_POINT('',(-17.0,-6.0,-29.3));
#534=CARTESIAN_POINT('',(-16.645833333333332,-10.666666666666666,-28.689583333333335));
#535=CARTESIAN_POINT('',(-16.291666666666668,-15.333333333333334,-28.079166666666666));
#536=CARTESIAN_POINT('',(-15.9375,-20.0,-27.46875));
#537=CARTESIAN_POINT('',(-4.4,-6.0,-32.0));
#538=CARTESIAN_POINT('',(-4.308333333333334,-10.666666666666666,-31.333333333333332));
#539=CARTESIAN_POINT('',(-4.216666666666667,-15.333333333333334,-30.666666666666668));
#540=CARTESIAN_POINT('',(-4.125,-20.0,-30.0));
#541=CARTESIAN_POINT('',(0.0,-6.0,-32.0));
#542=CARTESIAN_POINT('',(0.0,-10.666666666666666,-31.333333333333332));
#543=CARTESIAN_POINT('',(0.0,-15.333333333333334,-30.666666666666668));
#544=CARTESIAN_POINT('',(0.0,-20.0,-30.0));
#545=B_SPLINE_SURFACE_WITH_KNOTS('',3,3,((#521,#522,#523,#524),(#525,#526,#527,#528),(#529,#530,#531,#532),(#533,#534,#535,#536),(#537,#538,#539,#540),(#541,#542,#543,#544)),.UNSPECIFIED.,.F.,.F.,.F.,(4,1,1,4),(4,4),(0.,.25,.75,1.),(0.,1.),.UNSPECIFIED.);
#546=ORIENTED_EDGE('',*,*,#92,.T.);
#547=ORIENTED_EDGE('',*,*,#484,.T.);
#548=ORIENTED_EDGE('',*,*,#116,.F.);
#549=ORIENTED_EDGE('',*,*,#480,.F.);
#550=EDGE_LOOP('',(#546,#547,#548,#549));
#551=FACE_OUTER_BOUND('',#550,.T.);
#552=ADVANCED_FACE('',(#551),#545,.T.);
#553=CARTESIAN_POINT('',(0.0,-6.0,-32.0));
#554=CARTESIAN_POINT('',(0.0,-10.666666666666666,-31.333333333333332));
#555=CARTESIAN_POINT('',(0.0,-15.333333333333334,-30.666666666666668));
#556=CARTESIAN_POINT('',(0.0,-20.0,-30.0));
#557=CARTESIAN_POINT('',(4.4,-6.0,-32.0));
#558=CARTESIAN_POINT('',(4.308333333333334,-10.666666666666666,-31.333333333333332));
#559=CARTESIAN_POINT('',(4.216666666666667,-15.333333333333334,-30.666666666666668));
#560=CARTESIAN_POINT('',(4.125,-20.0,-30.0));
#561=CARTESIAN_POINT('',(17.0,-6.0,-29.3));
#562=CARTESIAN_POINT('',(16.645833333333332,-10.666666666666666,-28.689583333333335));
#563=CARTESIAN_POINT('',(16.291666666666668,-15.333333333333334,-28.079166666666666));
#564=CARTESIAN_POINT('',(15.9375,-20.0,-27.46875));
#565=CARTESIAN_POINT('',(29.3,-6.0,-17.0));
#566=CARTESIAN_POINT('',(28.689583333333335,-10.666666666666666,-16.645833333333332));
#567=CARTESIAN_POINT('',(28.079166666666666,-15.333333333333334,-16.291666666666668));
#568=CARTESIAN_POINT('',(27.46875,-20.0,-15.9375));
#569=CARTESIAN_POINT('',(32.0,-6.0,-4.4));
#570=CARTESIAN_POINT('',(31.333333333333332,-10.666666666666666,-4.308333333333334));
#571=CARTESIAN_POINT('',(30.666666666666668,-15.333333333333334,-4.216666666666667));
#572=CARTESIAN_POINT('',(30.0,-20.0,-4.125));
#573=CARTESIAN_POINT('',(32.0,-6.0,0.0));
#574=CARTESIAN_POINT('',(31.333333333333332,-10.666666666666666,0.0));
#575=CARTESIAN_POINT('',(30.666666666666668,-15.333333333333334,0.0));
#576=CARTESIAN_POINT('',(30.0,-20.0,0.0));
#577=B_SPLINE_SURFACE_WITH_KNOTS('',3,3,((#553,#554,#555,#556),(#557,#558,#559,#560),(#561,#562,#563,#564),(#565,#566,#567,#568),(#569,#570,#571,#572),(#573,#574,#575,#576)),.UNSPECIFIED.,.F.,.F.,.F.,(4,1,1,4),(4,4),(0.,.25,.75,1.),(0.,1.),.UNSPECIFIED.);
#578=ORIENTED_EDGE('',*,*,#98,.T.);
#579=ORIENTED_EDGE('',*,*,#488,.T.);
#580=ORIENTED_EDGE('',*,*,#122,.F.);
#581=ORIENTED_EDGE('',*,*,#484,.F.);
#582=EDGE_LOOP('',(#578,#579,#580,#581));
#583=FACE_OUTER_BOUND('',#582,.T.);
#584=ADVANCED_FACE('',(#583),#577,.T.);
#585=CARTESIAN_POINT('',(32.0,-6.0,0.0));
#586=CARTESIAN_POINT('',(31.333333333333332,-10.666666666666666,0.0));
#587=CARTESIAN_POINT('',(30.666666666666668,-15.333333333333334,0.0));
#588=CARTESIAN_POINT('',(30.0,-20.0,0.0));
#589=CARTESIAN_POINT('',(32.0,-6.0,4.4));
#590=CARTESIAN_POINT('',(31.333333333333332,-10.666666666666666,4.308333333333334));
#591=CARTESIAN_POINT('',(30.666666666666668,-15.333333333333334,4.216666666666667));
#592=CARTESIAN_POINT('',(30.0,-20.0,4.125));
#593=CARTESIAN_POINT('',(29.3,-6.0,17.0));
#594=CARTESIAN_POINT('',(28.689583333333335,-10.666666666666666,16.645833333333332));
#595=CARTESIAN_POINT('',(28.079166666666666,-15.333333333333334,16.291666666666668));
#596=CARTESIAN_POINT('',(27.46875,-20.0,15.9375));
#597=CARTESIAN_POINT('',(17.0,-6.0,29.3));
#598=CARTESIAN_POINT('',(16.645833333333332,-10.666666666666666,28.689583333333335));
#599=CARTESIAN_POINT('',(16.291666666666668,-15.333333333333334,28.079166666666666));
#600=CARTESIAN_POINT('',(15.9375,-20.0,27.46875));
#601=CARTESIAN_POINT('',(4.4,-6.0,32.0));
#602=CARTESIAN_POINT('',(4.308333333333334,-10.666666666666666,31.333333333333332));
#603=CARTESIAN_POINT('',(4.216666666666667,-15.333333333333334,30.666666666666668));
#604=CARTESIAN_POINT('',(4.125,-20.0,30.0));
#605=CARTESIAN_POINT('',(0.0,-6.0,32.0));
#606=CARTESIAN_POINT('',(0.0,-10.666666666666666,31.333333333333332));
#607=CARTESIAN_POINT('',(0.0,-15.333333333333334,30.666666666666668));
#608=CARTESIAN_POINT('',(0.0,-20.0,30.0));
#609=B_SPLINE_SURFACE_WITH_KNOTS('',3,3,((#585,#586,#587,#588),(#589,#590,#591,#592),(#593,#594,#595,#596),(#597,#598,#599,#600),(#601,#602,#603,#604),(#605,#606,#607,#608)),.UNSPECIFIED.,.F.,.F.,.F.,(4,1,1,4),(4,4),(0.,.25,.75,1.),(0.,1.),.UNSPECIFIED.);
#610=ORIENTED_EDGE('',*,*,#104,.T.);
#611=ORIENTED_EDGE('',*,*,#476,.T.);
#612=ORIENTED_EDGE('',*,*,#128,.F.);
#613=ORIENTED_EDGE('',*,*,#488,.F.);
#614=EDGE_LOOP('',(#610,#611,#612,#613));
#615=FACE_OUTER_BOUND('',#614,.T.);
#616=ADVANCED_FACE('',(#615),#609,.T.);
#617=CARTESIAN_POINT('',(0.0,4.0,0.0));
#618=DIRECTION('',(0.,1.,0.));
#619=DIRECTION('',(1.,0.,0.));
#620=AXIS2_PLACEMENT_3D('',#617,#618,#619);
#621=PLANE('',#620);
#622=ORIENTED_EDGE('',*,*,#56,.F.);
#623=ORIENTED_EDGE('',*,*,#50,.F.);
#624=ORIENTED_EDGE('',*,*,#44,.F.);
#625=ORIENTED_EDGE('',*,*,#38,.F.);
#626=EDGE_LOOP('',(#622,#623,#624,#625));
#627=FACE_OUTER_BOUND('',#626,.T.);
#628=ADVANCED_FACE('',(#627),#621,.T.);
#629=CARTESIAN_POINT('',(0.0,-20.0,0.0));
#630=DIRECTION('',(0.,-1.,0.));
#631=DIRECTION('',(1.,0.,0.));
#632=AXIS2_PLACEMENT_3D('',#629,#630,#631);
#633=PLANE('',#632);
#634=ORIENTED_EDGE('',*,*,#110,.T.);
#635=ORIENTED_EDGE('',*,*,#116,.T.);
#636=ORIENTED_EDGE('',*,*,#122,.T.);
#637=ORIENTED_EDGE('',*,*,#128,.T.);
#638=EDGE_LOOP('',(#634,#635,#636,#637));
#639=FACE_OUTER_BOUND('',#638,.T.);
#640=ADVANCED_FACE('',(#639),#633,.T.);
#641=CLOSED_SHELL('',(#176,#208,#240,#272,#340,#384,#428,#472,#520,#552,#584,#616,#628,#640));
#642=MANIFOLD_SOLID_BREP('Original curved flare',#641);
#643=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));
#644=(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.));
#645=(NAMED_UNIT(*)SI_UNIT($,.STERADIAN.)SOLID_ANGLE_UNIT());
#646=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-6),#643,'','');
#647=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#646))GLOBAL_UNIT_ASSIGNED_CONTEXT((#643,#644,#645))REPRESENTATION_CONTEXT('',''));
#648=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#642),#647);
ENDSEC;
END-ISO-10303-21;
"#;
    let mut s = Session::default();
    s.execute("solid.box", &json!({"corner": [-50, -16, -50], "length": 100, "width": 16, "height": 100, "body_name": "Panel"})).unwrap();
    s.execute(
        "timeline.add",
        &json!({"feature": {
            "type": "import", "name": "Tool", "file": "synthetic.step", "body_names": ["Tool"], "step": step
        }}),
    )
    .unwrap();
    let tool = s.model.state().body("Tool").unwrap().body.clone();
    assert_eq!(tool.face_count(), 14);
    assert!(tool.validity().is_empty(), "{:?}", tool.validity());
    let tool_volume = volume(&s, "Tool");
    assert!((tool_volume - 84632.0304045955).abs() < 0.05, "{tool_volume}");
    let cut = s.execute("solid.combine", &json!({"target": "Panel", "tools": ["Tool"], "operation": "cut"}));
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(cut.is_ok() && errors.is_empty(), "cut: {cut:?}; feature errors: {errors:?}");
    let panel = s.model.state().body("Panel").unwrap().body.clone();
    assert!(panel.validity().is_empty(), "{:?}", panel.validity());
    assert_eq!(panel.shell_count(), 1);
    assert_eq!(s.model.state().bodies.len(), 1);
    let remaining = volume(&s, "Panel");
    assert!((remaining - 106969.547419167).abs() < 0.05, "{remaining}");
}

/// Mirroring an open 5-face box across its open boundary plane with `combine: true` closes the
/// shell into a watertight closed surface body (area 600, volume 0, 1 shell, 0 open edges)
/// instead of failing with `portable B-rep: shell count`; `surface.stitch` then turns it into a
/// 10x10x10 solid (#31037).
#[test]
fn mirror_combine_open_surface_closes_shell_31037() {
    let mut s = crate::session();
    s.execute("solid.box", &json!({"body_name": "OpenBox", "corner": [0, -5, -5], "length": 5, "width": 10, "height": 10})).unwrap();
    s.execute("face.delete", &json!({"body": "OpenBox", "faces": [[0, 0, 0]], "heal": false})).unwrap();
    assert!(s.model.state().body("OpenBox").unwrap().is_surface());

    s.execute("solid.mirror", &json!({"bodies": ["OpenBox"], "plane": "YZ", "combine": true})).unwrap();
    {
        let state = s.model.state();
        assert_eq!(state.bodies.len(), 1);
        let mb = state.body("OpenBox").unwrap();
        assert!(mb.is_surface(), "mirrored combined shell should stay a surface body");
        assert!(mb.is_closed_sheet(), "mirrored combined shell should be a closed sheet");
        assert!(!mb.is_closed(), "mirrored combined shell should not be a solid yet");
        assert_eq!(mb.body.shell_count(), 1);
        assert_eq!(mb.body.open_edge_count().unwrap(), 0);
        assert_eq!(mb.body.material_region_count(), 0);
        assert!(mb.body.validity().is_empty(), "{:?}", mb.body.validity());
        let m = solidcraft_kernel::measure(&mb.body).unwrap();
        assert!((m.area - 600.0).abs() < 1e-4, "area={}", m.area);
        assert!(m.volume.abs() < 1e-9, "volume={}", m.volume);
        let bb = mb.body.exact_bounds().unwrap();
        assert!((bb.min.x + 5.0).abs() < 1e-4 && (bb.max.x - 5.0).abs() < 1e-4, "bbox={bb:?}");
        assert!((bb.min.y + 5.0).abs() < 1e-4 && (bb.max.y - 5.0).abs() < 1e-4, "bbox={bb:?}");
        assert!((bb.min.z + 5.0).abs() < 1e-4 && (bb.max.z - 5.0).abs() < 1e-4, "bbox={bb:?}");
    }
    let measured = s.execute("inspect.measure", &json!({"bodies": ["OpenBox"]})).unwrap();
    assert_eq!(measured["bodies"][0]["closed"].as_bool(), Some(false), "{measured}");
    assert!(measured["bodies"][0]["volume_mm3"].is_null(), "{measured}");

    s.execute("surface.stitch", &json!({"bodies": ["OpenBox"]})).unwrap();
    let state = s.model.state();
    let mb = state.body("OpenBox").unwrap();
    assert!(!mb.is_surface());
    assert!(!mb.is_closed_sheet());
    assert!(mb.is_closed());
    assert_eq!(mb.body.shell_count(), 1);
    assert_eq!(mb.body.material_region_count(), 1);
    assert!(mb.body.validity().is_empty(), "{:?}", mb.body.validity());
    let m = solidcraft_kernel::measure(&mb.body).unwrap();
    assert!((m.volume - 1000.0).abs() < 1e-4, "volume={}", m.volume);
    assert!((m.area - 600.0).abs() < 1e-4, "area={}", m.area);
}

/// Mirroring a reversed open 5-face box across its open boundary plane with `combine: true`
/// closes as a surface body and `surface.stitch` orients it outward with positive volume (#31037).
#[test]
fn mirror_combine_reversed_open_surface_closes_as_sheet_and_stitches_outward() {
    let mut s = crate::session();
    s.execute("solid.box", &json!({"body_name": "OpenBox", "corner": [0, -5, -5], "length": 5, "width": 10, "height": 10})).unwrap();
    s.execute("face.delete", &json!({"body": "OpenBox", "faces": [[0, 0, 0]], "heal": false})).unwrap();
    s.execute("surface.reverse_normal", &json!({"body": "OpenBox"})).unwrap();
    s.execute("solid.mirror", &json!({"bodies": ["OpenBox"], "plane": "YZ", "combine": true})).unwrap();
    {
        let state = s.model.state();
        let mb = state.body("OpenBox").unwrap();
        assert!(mb.is_surface());
        assert!(mb.is_closed_sheet());
        assert!(!mb.is_closed());
        assert_eq!(mb.body.shell_count(), 1);
        assert_eq!(mb.body.open_edge_count().unwrap(), 0);
        let m = solidcraft_kernel::measure(&mb.body).unwrap();
        assert!((m.area - 600.0).abs() < 1e-4, "area={}", m.area);
        assert!(m.volume.abs() < 1e-9, "volume={}", m.volume);
    }

    s.execute("surface.stitch", &json!({"bodies": ["OpenBox"]})).unwrap();
    let state = s.model.state();
    let mb = state.body("OpenBox").unwrap();
    assert!(!mb.is_surface());
    assert!(mb.is_closed());
    assert!(mb.body.validity().is_empty(), "{:?}", mb.body.validity());
    let m = solidcraft_kernel::measure(&mb.body).unwrap();
    assert!((m.volume - 1000.0).abs() < 1e-4, "volume={}", m.volume);
    assert!((m.area - 600.0).abs() < 1e-4, "area={}", m.area);
}

/// Mirroring an open 5-face box whose open boundary is past the mirror plane (`x = -1`, mirrored
/// across `YZ`) with `combine: true` closes as a surface body, and `surface.stitch` turns it into
/// a 10x10x10 solid (#31037).
#[test]
fn mirror_combine_crossing_open_surface_closes_shell() {
    let mut s = crate::session();
    s.execute("solid.box", &json!({"body_name": "OpenBox", "corner": [-1, -5, -5], "length": 6, "width": 10, "height": 10})).unwrap();
    s.execute("face.delete", &json!({"body": "OpenBox", "faces": [[-1, 0, 0]], "heal": false})).unwrap();
    s.execute("solid.mirror", &json!({"bodies": ["OpenBox"], "plane": "YZ", "combine": true})).unwrap();
    {
        let state = s.model.state();
        let mb = state.body("OpenBox").unwrap();
        assert!(mb.is_surface());
        assert!(mb.is_closed_sheet());
        assert!(!mb.is_closed());
        assert_eq!(mb.body.shell_count(), 1);
        assert_eq!(mb.body.open_edge_count().unwrap(), 0);
        let m = solidcraft_kernel::measure(&mb.body).unwrap();
        assert!((m.area - 600.0).abs() < 1e-4, "area={}", m.area);
        assert!(m.volume.abs() < 1e-9, "volume={}", m.volume);
    }

    s.execute("surface.stitch", &json!({"bodies": ["OpenBox"]})).unwrap();
    let state = s.model.state();
    let mb = state.body("OpenBox").unwrap();
    assert!(!mb.is_surface());
    assert!(mb.is_closed());
    assert!(mb.body.validity().is_empty(), "{:?}", mb.body.validity());
    let m = solidcraft_kernel::measure(&mb.body).unwrap();
    assert!((m.volume - 1000.0).abs() < 1e-4, "volume={}", m.volume);
    assert!((m.area - 600.0).abs() < 1e-4, "area={}", m.area);
}

/// Mirroring an open 4-face tube across its boundary plane with `combine: true` stays an open
/// surface body (#31037).
#[test]
fn mirror_combine_open_tube_stays_open() {
    let mut s = crate::session();
    s.execute("solid.box", &json!({"body_name": "Tube", "corner": [0, -5, -5], "length": 5, "width": 10, "height": 10})).unwrap();
    s.execute("face.delete", &json!({"body": "Tube", "faces": [[0, 0, 0], [5, 0, 0]], "heal": false})).unwrap();
    s.execute("solid.mirror", &json!({"bodies": ["Tube"], "plane": "YZ", "combine": true})).unwrap();
    let state = s.model.state();
    let mb = state.body("Tube").unwrap();
    assert!(mb.is_surface(), "open tube should remain a surface body");
    assert!(!mb.is_closed_sheet(), "open tube must not report as a closed sheet");
    assert!(mb.body.open_edge_count().unwrap() > 0);
    assert_eq!(mb.body.face_count(), 4);
    let m = solidcraft_kernel::measure(&mb.body).unwrap();
    assert!((m.area - 400.0).abs() < 1e-4, "area={}", m.area);
}

/// The can of #35984: radius 10, z from -20 to 0 (XZ's own y runs down), its bottom, wall and top
/// turned all the way about Z by Surface Revolve, a surface body that closes on itself; with the
/// flat square `Knife` of side 30 across it at z = -8.
fn closed_can_and_knife() -> Session {
    let mut s = crate::session();
    let mut run = |cmd: &str, p: serde_json::Value| s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"));
    run("sketch.create", json!({"plane": "XZ", "name": "S"}));
    run("sketch.line", json!({"points": [[0, 0], [10, 0], [10, 20], [0, 20]]}));
    run("sketch.finish", json!({}));
    run("surface.revolve", json!({"sketch": "S", "axis": "Z", "curves": ["l1", "l2", "l3"], "body_name": "Can"}));
    run("sketch.create", json!({"plane": "XY", "offset": -8, "name": "K"}));
    run("sketch.rectangle.two_point", json!({"p0": [-15, -15], "p1": [15, 15]}));
    run("sketch.finish", json!({}));
    run("surface.patch", json!({"sketch": "K", "body_name": "Knife"}));
    assert!(s.model.state().body("Can").unwrap().is_closed_sheet());
    s
}

/// Body `name`'s area, face count and whether it is an open surface body.
fn sheet_of(s: &Session, name: &str) -> (f64, usize, bool) {
    let state = s.model.state();
    let b = state.body(name).unwrap_or_else(|| panic!("no body {name}"));
    (solidcraft_kernel::measure(&b.body).unwrap().area, b.body.face_count(), b.is_surface() && !b.is_closed_sheet())
}

/// Surface Trim cuts a surface that closes on itself by a whole surface body and in a mutual trim
/// (#35984). The can's top and 8 of its wall are 100π + 2π·10·8 = 260π, the rest 340π; the square
/// keeps the disc inside the can, 100π, or the 900 - 100π round it. The trim saves and opens
/// again, and undoes. Sewn, the 260π and the disc close a solid of 100π·8 = 800π.
#[test]
fn a_whole_surface_trims_a_closed_revolved_surface() {
    use std::f64::consts::PI;
    let mut s = closed_can_and_knife();
    let near = |got: (f64, usize, bool), want: f64, faces: usize, what: &str| {
        assert!((got.0 - want).abs() < want * 1e-9, "{what}: {} vs {want}", got.0);
        assert_eq!((got.1, got.2), (faces, true), "{what}");
    };
    for (keep, want) in [([5, 0, 0], 260.0 * PI), ([5, 0, -20], 340.0 * PI)] {
        s.execute("surface.trim", &json!({"body": "Can", "tool": {"body": "Knife"}, "keep": keep})).unwrap();
        near(sheet_of(&s, "Can"), want, 2, "by the whole sheet");
        near(sheet_of(&s, "Knife"), 900.0, 1, "the cutting sheet stays");
        let again = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        near(sheet_of(&again, "Can"), want, 2, "opened again");
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(s.model.state().body("Can").unwrap().is_closed_sheet(), "undone");
    }
    // Every piece kept, the can still closes: the closed surface body it was, its wall in two.
    s.execute("surface.trim", &json!({"body": "Can", "tool": {"body": "Knife"}, "keep": [[5, 0, 0], [5, 0, -20]]})).unwrap();
    {
        let state = s.model.state();
        let whole = state.body("Can").unwrap();
        assert!(whole.is_closed_sheet() && !whole.body.is_surface() && whole.body.face_count() == 4);
        let area = solidcraft_kernel::measure(&whole.body).unwrap().area;
        assert!((area - 600.0 * PI).abs() < 600.0 * PI * 1e-9, "{area}");
    }
    s.execute("edit.undo", &json!({})).unwrap();
    for (keep, keep_with, can, knife) in
        [([5, 0, 0], [1, 1, -8], 260.0 * PI, 100.0 * PI), ([5, 0, -20], [14, 14, -8], 340.0 * PI, 900.0 - 100.0 * PI)]
    {
        for with in [json!({"with": "Knife", "keep_with": keep_with}), json!({"with": ["Knife"], "keep_with": [keep_with]})] {
            let mut p = with.clone();
            p["body"] = json!("Can");
            p["keep"] = json!(keep);
            s.execute("surface.trim", &p).unwrap();
            near(sheet_of(&s, "Can"), can, 2, "mutual, the can");
            near(sheet_of(&s, "Knife"), knife, 1, "mutual, the square");
            s.execute("edit.undo", &json!({})).unwrap();
        }
    }
    s.execute("surface.trim", &json!({"body": "Knife", "keep": [1, 1, -8], "with": "Can", "keep_with": [5, 0, 0], "stitch": true})).unwrap();
    let state = s.model.state();
    let sewn = state.body("Knife").unwrap();
    assert!(state.body("Can").is_none() && sewn.is_closed(), "sewn closed");
    let volume = solidcraft_kernel::measure(&sewn.body).unwrap().volume;
    assert!((volume - 800.0 * PI).abs() < 800.0 * PI * 1e-9, "{volume}");
}

/// The ring of radii 10 and 20 and height 10 round Y, `Ring`, as a surface body that closes on
/// itself: made in the design, and read from the STEP file of that one.
fn closed_ring_drawn_and_read() -> (Session, Session) {
    let mut drawn = crate::session();
    let mut run = |cmd: &str, p: serde_json::Value| drawn.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"));
    run("sketch.create", json!({"plane": "XY", "name": "P"}));
    run("sketch.rectangle.two_point", json!({"p0": [10, 0], "p1": [20, 10]}));
    run("sketch.finish", json!({}));
    run("surface.revolve", json!({"sketch": "P", "axis": "y", "body_name": "Ring"}));
    let step = {
        let state = drawn.model.state();
        let ring = state.body("Ring").unwrap().exchange_body().unwrap();
        solidcraft_kernel::step_export(&[ring.as_ref()], "SolidCraft").unwrap()
    };
    let mut read = Session::default();
    // As a new STEP import is made: without the marker the closed shells are read as a solid, as 0.69.0 did.
    let import = json!({"feature": {"type": "import", "name": "Ring", "file": "ring.step", "body_names": ["Ring"], "step": step, "closed_surface_models": true}});
    read.execute("timeline.add", &import).unwrap();
    (drawn, read)
}

/// `Ring` is a closed surface body of `area`, with no volume and no mass.
fn assert_ring_is_a_closed_surface(s: &mut Session, area: f64, what: &str) {
    {
        let state = s.model.state();
        let ring = state.body("Ring").unwrap();
        assert!(ring.is_surface() && ring.is_closed_sheet() && !ring.is_closed(), "{what}: a closed surface body");
    }
    let m = s.execute("inspect.measure", &json!({"bodies": ["Ring"]})).unwrap();
    let got = &m["bodies"][0];
    assert!((got["area_mm2"].as_f64().unwrap() - area).abs() < area * 1e-9, "{what}: {got}");
    assert_eq!(got["closed"].as_bool(), Some(false), "{what}: {got}");
    assert!(got["volume_mm3"].is_null() && got["mass_g"].is_null(), "{what}: {got}");
}

/// Offset Face leaves a surface body that closes on itself a surface body, read from a STEP file
/// as much as made in the design (#40402: the one read became a solid). The ring of radii 10 and
/// 20 and height 10 has 2π·(10 + 20)·10 + 2·300π = 1200π of area, and 1320π with an end moved out
/// by 2. It has no volume, before or after, nor when the design is opened again; Stitch still
/// makes the solid of 300π·12 = 3600π.
#[test]
fn offset_face_leaves_an_imported_closed_surface_a_surface() {
    use std::f64::consts::PI;
    let (mut drawn, mut read) = closed_ring_drawn_and_read();
    for (s, what) in [(&mut drawn, "made in the design"), (&mut read, "read from STEP")] {
        assert_ring_is_a_closed_surface(s, 1200.0 * PI, what);
        s.execute("solid.offset_face", &json!({"body": "Ring", "faces": [[15, 10, 0]], "distance": 2})).unwrap();
        assert_ring_is_a_closed_surface(s, 1320.0 * PI, what);
        let mut again = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert_ring_is_a_closed_surface(&mut again, 1320.0 * PI, what);
        s.execute("surface.stitch", &json!({"bodies": ["Ring"]})).unwrap();
        assert!(s.model.state().body("Ring").unwrap().is_closed(), "{what}: stitched");
        let volume = volume(s, "Ring");
        assert!((volume - 3600.0 * PI).abs() < 3600.0 * PI * 1e-9, "{what}: {volume}");
    }
}

/// Transform Face, Draft and Reverse Normal leave it a surface body too (#40402). Transform Face
/// moves the end out by 2, to 1320π. Draft turns the outer wall by 2° about the end at y = 0, so
/// the wall is a cone from radius 20 to r = 20 - 10·tan 2°: the bore 200π, the ends 300π and
/// π(r² - 100), the wall π(20 + r)·10/cos 2°. Reverse Normal turns every face over and keeps the
/// 1200π, which Measure gives though the record it leaves is inside out.
#[test]
fn face_edits_leave_an_imported_closed_surface_a_surface() {
    use std::f64::consts::PI;
    let (sin, cos) = 2f64.to_radians().det_sin_cos();
    let r = 20.0 - 10.0 * sin / cos;
    let drafted = PI * (200.0 + 300.0 + (r * r - 100.0) + (20.0 + r) * 10.0 / cos);
    for (command, params, area) in [
        ("solid.transform_face", json!({"body": "Ring", "face": [15, 10, 0], "translate": [0, 2, 0]}), 1320.0 * PI),
        ("solid.draft", json!({"body": "Ring", "faces": [[20, 5, 0]], "angle": "2 deg", "neutral": "XZ"}), drafted),
        ("surface.reverse_normal", json!({"body": "Ring"}), 1200.0 * PI),
    ] {
        let (mut drawn, mut read) = closed_ring_drawn_and_read();
        for (s, what) in [(&mut drawn, "made in the design"), (&mut read, "read from STEP")] {
            let what = format!("{command}, {what}");
            s.execute(command, &params).unwrap_or_else(|e| panic!("{what}: {e}"));
            assert_ring_is_a_closed_surface(s, area, &what);
        }
    }
}

/// A mutual trim of three takes a closed surface too: the can, the flat square at z = -8 and an
/// upright one at x = 0 that stands on it. The can keeps half its top and half of 8 of its wall,
/// 50π + 80π = 130π, the flat square half its disc inside, 50π, and the upright one the 20 by 8
/// inside the can, 160.
#[test]
fn a_mutual_trim_of_three_takes_a_closed_revolved_surface() {
    let mut s = closed_can_and_knife();
    s.execute("sketch.create", &json!({"plane": "YZ", "name": "U"})).unwrap();
    s.execute("sketch.rectangle.two_point", &json!({"p0": [-30, -8], "p1": [30, 30]})).unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();
    s.execute("surface.patch", &json!({"sketch": "U", "body_name": "Upright"})).unwrap();
    let trim = json!({"body": "Can", "keep": [5, 0, 0], "with": ["Knife", "Upright"], "keep_with": [[5, 1, -8], [0, 1, -4]]});
    s.execute("surface.trim", &trim).unwrap();
    let pi = std::f64::consts::PI;
    for (name, want) in [("Can", 130.0 * pi), ("Knife", 50.0 * pi), ("Upright", 160.0)] {
        let (area, _, open) = sheet_of(&s, name);
        assert!((area - want).abs() < want * 1e-9 && open, "{name}: {area} vs {want}");
    }
}

/// One surface body of several shells, some closed, is trimmed again and again (#35984). Two cans
/// of radius 10 and height 20 on one axis are 600π each; the first cut at z = -8 keeps 260π and the
/// other stays closed, written to STEP as the solid the kernel holds, as an uncut can is. Cut
/// again, the other one keeps its top and 10 of its wall, 300π, and the first its top and 5, 200π.
/// The same with the second can made without its top, 500π, and the first closed from the start.
#[test]
fn a_surface_of_open_and_closed_shells_is_trimmed_again() {
    let pi = std::f64::consts::PI;
    let (top, other) = (json!([5, 0, 0]), json!([10, 0, -31]));
    for (points, curves, faces, whole) in [
        (json!([[0, 30], [10, 30], [10, 50], [0, 50]]), json!(["l1", "l2", "l3", "l4", "l5", "l6"]), 3, 600.0 * pi),
        (json!([[10, 30], [10, 50], [0, 50]]), json!(["l1", "l2", "l3", "l4", "l5"]), 2, 500.0 * pi),
    ] {
        let mut s = crate::session();
        let mut run = |cmd: &str, p: serde_json::Value| s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"));
        run("sketch.create", json!({"plane": "XZ", "name": "S"}));
        run("sketch.line", json!({"points": [[0, 0], [10, 0], [10, 20], [0, 20]]}));
        run("sketch.line", json!({"points": points}));
        run("sketch.finish", json!({}));
        run("surface.revolve", json!({"sketch": "S", "axis": "Z", "curves": curves, "body_name": "Can"}));
        for (z, name) in [(-8, "First"), (-40, "Second"), (-5, "Third")] {
            run("sketch.create", json!({"plane": "XY", "offset": z, "name": format!("S{name}")}));
            run("sketch.rectangle.two_point", json!({"p0": [-15, -15], "p1": [15, 15]}));
            run("sketch.finish", json!({}));
            run("surface.patch", json!({"sketch": format!("S{name}"), "body_name": name}));
        }
        let near = |s: &Session, want: f64, count: usize, what: &str| {
            let (area, got, open) = sheet_of(s, "Can");
            assert!((area - want).abs() < want * 1e-9 && got == count && open, "{what}: {area} vs {want}, {got} faces");
        };
        s.execute("surface.trim", &json!({"body": "Can", "tool": {"body": "First"}, "keep": [top, other]})).unwrap();
        near(&s, 260.0 * pi + whole, 2 + faces, "the first cut");
        let step = solidcraft_kernel::step_export(&[&s.model.state().body("Can").unwrap().body], "SolidCraft").unwrap();
        assert_eq!(step.matches("ADVANCED_FACE(").count(), 2 + faces, "every face is written");
        assert_eq!(step.matches("MANIFOLD_SOLID_BREP(").count(), usize::from(faces == 3));
        // The second can's top (where it has one) and 10 of its wall, by the whole sheet and in a mutual trim.
        let left = 200.0 * pi + if faces == 3 { 100.0 * pi } else { 0.0 };
        for trim in [
            json!({"body": "Can", "tool": {"body": "Second"}, "keep": [top, other]}),
            json!({"body": "Can", "keep": [top, other], "with": "Second", "keep_with": [1, 1, -40]}),
        ] {
            s.execute("surface.trim", &trim).unwrap();
            near(&s, 260.0 * pi + left, 1 + faces, "the other can");
            s.execute("edit.undo", &json!({})).unwrap();
        }
        s.execute("surface.trim", &json!({"body": "Can", "tool": {"body": "Third"}, "keep": [top, other]})).unwrap();
        near(&s, 200.0 * pi + whole, 2 + faces, "the first can again");
    }
}

/// A solid is still no surface to trim: as the body to cut and on either side of a mutual trim it
/// is refused by name, and the design is left as it was. As the cutting body it cuts (#34048): the
/// box, 10 x 10 across the square, keeps the 100 of it inside. A saved trim whose
/// surface an earlier edit closes into a solid is refused in the rebuild, and the solid stays: the
/// can's Stitch, given its missing lid, makes 100π·20 = 2000π.
#[test]
fn a_trim_by_a_whole_surface_refuses_solids() {
    let mut s = closed_can_and_knife();
    s.execute("solid.box", &json!({"corner": [-5, -5, -12], "length": 10, "width": 10, "height": 8, "operation": "new", "body_name": "Box"}))
        .unwrap();
    let before = s.doc.to_json();
    for (p, says) in [
        (json!({"body": "Box", "tool": {"body": "Knife"}, "keep": [0, 0, -4]}), "`Box` is a solid"),
        (json!({"body": "Knife", "keep": [0, 0, -8], "with": "Box", "keep_with": [0, 0, -4]}), "`Box` is a solid"),
        (json!({"body": "Can", "keep": [5, 0, 0], "with": ["Knife", "Box"], "keep_with": [[0, 0, -8], [0, 0, -4]]}), "`Box` is a solid"),
    ] {
        let e = s.execute("surface.trim", &p).unwrap_err().to_string();
        assert!(e.contains(says), "{p}: {e}");
        assert_eq!(s.doc.to_json(), before, "{p}: the design is as it was");
    }
    s.execute("surface.trim", &json!({"body": "Knife", "tool": {"body": "Box"}, "keep": [0, 0, -8]})).unwrap();
    assert!((sheet_of(&s, "Knife").0 - 100.0).abs() < 1e-7, "{}", sheet_of(&s, "Knife").0);

    let mut s = closed_can_and_knife();
    for (curve, name) in [("l1", "Top"), ("l2", "Wall"), ("l3", "Lid")] {
        s.execute("surface.revolve", &json!({"sketch": "S", "axis": "Z", "curves": [curve], "body_name": name})).unwrap();
    }
    s.execute("surface.stitch", &json!({"bodies": ["Top", "Wall"], "name": "Join", "allow_open": true})).unwrap();
    s.execute("surface.trim", &json!({"body": "Top", "tool": {"body": "Knife"}, "keep": [5, 0, 0], "name": "Cut"})).unwrap();
    let want = 260.0 * std::f64::consts::PI;
    assert!((sheet_of(&s, "Top").0 - want).abs() < want * 1e-9, "{}", sheet_of(&s, "Top").0);
    let closed = json!({"feature": "Join", "command": "surface.stitch", "params": {"bodies": ["Top", "Wall", "Lid"], "allow_open": true}});
    s.execute("timeline.redefine", &closed).unwrap();
    let cut = s.doc.find_feature("Cut").unwrap().id;
    let error = s.model.results.iter().find(|r| r.id == cut).and_then(|r| r.error.clone());
    assert!(error.as_ref().is_some_and(|e| e.contains("`Top` is a solid")), "{error:?}");
    let volume = solidcraft_kernel::measure(&s.model.state().body("Top").unwrap().body).unwrap().volume;
    assert!((volume - 2000.0 * std::f64::consts::PI).abs() < 1e-5, "{volume}");
}

/// Circular pattern of an open 5-face box (`join: true`, 2 copies over 360 deg around Z) closes
/// as a surface body, and `surface.stitch` turns it into a valid 10x10x10 solid (#31037).
#[test]
fn circular_pattern_join_open_surface_closes_shell() {
    let mut s = crate::session();
    s.execute("solid.box", &json!({"body_name": "OpenBox", "corner": [0, -5, -5], "length": 5, "width": 10, "height": 10})).unwrap();
    s.execute("face.delete", &json!({"body": "OpenBox", "faces": [[0, 0, 0]], "heal": false})).unwrap();
    s.execute("solid.pattern.circular", &json!({"bodies": ["OpenBox"], "axis": "Z", "count": 2, "angle": "360 deg", "join": true})).unwrap();
    {
        let state = s.model.state();
        let mb = state.body("OpenBox").unwrap();
        assert!(mb.is_surface());
        assert!(mb.is_closed_sheet());
        assert!(!mb.is_closed());
        assert_eq!(mb.body.shell_count(), 1);
        assert_eq!(mb.body.open_edge_count().unwrap(), 0);
        let m = solidcraft_kernel::measure(&mb.body).unwrap();
        assert!((m.area - 600.0).abs() < 1e-4, "area={}", m.area);
        assert!(m.volume.abs() < 1e-9, "volume={}", m.volume);
    }

    s.execute("surface.stitch", &json!({"bodies": ["OpenBox"]})).unwrap();
    let state = s.model.state();
    let mb = state.body("OpenBox").unwrap();
    assert!(!mb.is_surface());
    assert!(mb.is_closed());
    assert!(mb.body.validity().is_empty(), "{:?}", mb.body.validity());
    let m = solidcraft_kernel::measure(&mb.body).unwrap();
    assert!((m.volume - 1000.0).abs() < 1e-4, "volume={}", m.volume);
    assert!((m.area - 600.0).abs() < 1e-4, "area={}", m.area);
}

/// Refs #12785: refilling a hex pocket must preserve a side hole ending at its corner.
/// The hole ends at x=-r, outside the hex except for its corner. After filling,
/// volume is just the block less the cylinder of length 50.145-r.
#[test]
fn filling_a_hex_pocket_preserves_a_side_hole_ending_at_its_corner() {
    let r = 6.3685;
    let points: Vec<[f64; 2]> = (0..6)
        .map(|i| {
            let angle = f64::from(i) * std::f64::consts::PI / 3.0;
            [r * angle.det_cos(), r * angle.det_sin()]
        })
        .collect();
    let mut s = crate::session();
    s.run_script(&json!({"commands": [
        {"command": "solid.box", "params": {"length": 100.29, "width": 32, "height": 10, "corner": [-50.145, -16, 0]}},
        {"command": "sketch.create", "params": {"plane": "XY"}},
        {"command": "sketch.line", "params": {"points": points, "closed": true}},
        {"command": "sketch.finish", "params": {}},
        {"command": "solid.extrude", "params": {"sketch": 2, "distance": 10, "operation": "cut"}},
        {"command": "solid.cylinder", "params": {"radius": 1.25, "height": 50.145-r, "base": [-50.145, 0, 5], "axis": "X", "operation": "cut"}},
        {"command": "solid.extrude", "params": {"sketch": 2, "distance": 10, "operation": "join", "exact_regions": true}}
    ]}))
    .unwrap();
    let bodies = &s.model.state().bodies;
    assert_eq!(bodies.len(), 1);
    assert!(bodies[0].body.validity().is_empty(), "{:?}", bodies[0].body.validity());
    let want = 100.29 * 32.0 * 10.0 - std::f64::consts::PI * 1.25 * 1.25 * (50.145 - r);
    let got = solidcraft_kernel::measure(&bodies[0].body).unwrap().volume;
    assert!((got - want).abs() < 1e-6, "{got} vs {want}");
}

/// `solid.hole` `point_features` dynamically tracks added points and growing sketch patterns
/// across multiple upstream sketches, tolerates partial suppression/deletion with warnings, fails
/// cleanly when 0 points remain, deduplicates mixed static+dynamic picks, and survives save/reload.
#[test]
fn feature_point_selection_hole_tracks_sketch_and_multi_sketch_changes() {
    let mut s = crate::session();
    let plate_box = s
        .execute("solid.box", &json!({"length": 120, "width": 80, "height": 10, "corner": [0, 0, 0], "body_name": "Plate", "name": "PlateBox"}))
        .unwrap()["feature"]
        .as_u64()
        .unwrap();

    // Sketch 1 on top face (Z = 10): 1 seed point + a 2-count rectangular sketch pattern -> 2 hole sites,
    // plus a construction guide line whose endpoints must NOT be drilled.
    let sk1 = s
        .execute("sketch.create", &json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "HoleSk1"}))
        .unwrap()["sketch"]
        .as_u64()
        .unwrap();
    let p1 = "p1".to_string();
    s.execute("sketch.point", &json!({"point": [15, 20], "id": p1})).unwrap();
    s.execute("sketch.line", &json!({"points": [[5, 5], [115, 5]], "ids": ["guide"], "construction": true})).unwrap();
    let pat =
        s.execute("sketch.pattern.rectangular", &json!({"entities": [p1], "direction": "guide", "count": 2, "spacing": 20})).unwrap()["pattern"]
            .as_str()
            .unwrap()
            .to_string();
    s.execute("sketch.finish", &json!({})).unwrap();

    // Sketch 2 on top face (Z = 10): 1 standalone point.
    let sk2 = s
        .execute("sketch.create", &json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "HoleSk2"}))
        .unwrap()["sketch"]
        .as_u64()
        .unwrap();
    s.execute("sketch.point", &json!({"point": [95, 60]})).unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();

    // Refusals: non-sketch feature, combining with `position`, or combining with `single: true`.
    assert!(s.execute("solid.hole", &json!({"point_features": [plate_box], "diameter": 6, "depth": 10})).is_err());
    assert!(s.execute("solid.hole", &json!({"point_features": [sk1], "position": [10, 10, 10], "diameter": 6, "depth": 10})).is_err());
    assert!(s.execute("solid.hole", &json!({"point_features": [sk1], "single": true, "diameter": 6, "depth": 10})).is_err());

    // 1. Multi-sketch dynamic Hole (`point_features: [sk1, sk2]`): 2 + 1 = 3 holes.
    let hole_id = s.execute("solid.hole", &json!({"point_features": [sk1, sk2], "diameter": 6, "depth": 10, "name": "DynHoles"})).unwrap()["feature"]
        .as_u64()
        .unwrap();

    let base_vol = 120.0 * 80.0 * 10.0;
    let one_hole_vol = std::f64::consts::PI * 3.0 * 3.0 * 10.0;
    let plate_vol = |s: &solidcraft_engine::Session| solidcraft_kernel::measure(&s.model.state().body("Plate").unwrap().body).unwrap().volume;
    assert!((plate_vol(&s) - (base_vol - 3.0 * one_hole_vol)).abs() < 1e-2, "expected 3 holes, got vol {}", plate_vol(&s));

    // 2. Grow the sketch pattern in Sk1 (count 2 -> 4) AND add a standalone point:
    //    total holes should automatically jump from 3 -> 6 (5 in Sk1 + 1 in Sk2)!
    s.execute("sketch.edit", &json!({"sketch": sk1})).unwrap();
    s.execute("sketch.pattern.rectangular", &json!({"pattern": pat, "count": 4})).unwrap();
    s.execute("sketch.point", &json!({"point": [15, 60]})).unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();
    assert!((plate_vol(&s) - (base_vol - 6.0 * one_hole_vol)).abs() < 1e-2, "expected 6 holes after sketch edit, got vol {}", plate_vol(&s));

    // 3. Partial-failure tolerance: suppressing Sk2 warns and still drills Sk1's 5 holes.
    s.execute("timeline.suppress", &json!({"feature": sk2, "suppressed": true})).unwrap();
    assert!((plate_vol(&s) - (base_vol - 5.0 * one_hole_vol)).abs() < 1e-2, "expected 5 holes with Sk2 suppressed, got vol {}", plate_vol(&s));
    assert!(
        s.model.result(hole_id).unwrap().warning.as_deref().is_some_and(|w| w.contains("suppressed")),
        "expected suppression warning: {:?}",
        s.model.result(hole_id).unwrap().warning
    );

    // 4. Deleting Sk2 does NOT cascade-delete DynHoles; it warns and still drills Sk1's 5 holes.
    s.execute("timeline.delete", &json!({"feature": sk2})).unwrap();
    assert!(s.doc.feature(hole_id).is_some(), "Hole with point_features must survive deleting one of its sketches");
    assert!((plate_vol(&s) - (base_vol - 5.0 * one_hole_vol)).abs() < 1e-2, "expected 5 holes after deleting Sk2, got vol {}", plate_vol(&s));
    assert!(
        s.model.result(hole_id).unwrap().warning.as_deref().is_some_and(|w| w.contains("no longer exists")),
        "expected missing-feature warning: {:?}",
        s.model.result(hole_id).unwrap().warning
    );

    // 5. Suppressing the last remaining sketch (Sk1) leaves 0 points and errors cleanly.
    s.execute("timeline.suppress", &json!({"feature": sk1, "suppressed": true})).unwrap();
    assert!(s.model.result(hole_id).unwrap().error.as_deref().is_some_and(|e| e.contains("no sketch points remain")));
    assert!((plate_vol(&s) - base_vol).abs() < 1e-2, "no holes should be cut when all point_features are unavailable");

    // 6. Unsuppress Sk1 and verify save/reload round-trip preserves `point_features`.
    s.execute("timeline.suppress", &json!({"feature": sk1, "suppressed": false})).unwrap();
    let saved = serde_json::to_string(&*s.doc).unwrap();
    let loaded = solidcraft_doc::format::read(&saved).unwrap();
    assert_eq!(loaded.feature(hole_id).unwrap().kind.feature_point_ids(), &[solidcraft_doc::FeatureId(sk1), solidcraft_doc::FeatureId(sk2)]);

    // 7. Mixed static `sketch` + `points` AND dynamic `point_features` naming the same sketch
    //    deduplicates overlapping points cleanly (still 5 holes, never double-drilled).
    s.execute("timeline.delete", &json!({"feature": hole_id})).unwrap();
    let mixed_id = s
        .execute("solid.hole", &json!({"sketch": sk1, "points": [p1], "point_features": [sk1], "diameter": 6, "depth": 10, "name": "MixedHoles"}))
        .unwrap()["feature"]
        .as_u64()
        .unwrap();
    assert!(s.model.result(mixed_id).unwrap().error.is_none());
    assert!((plate_vol(&s) - (base_vol - 5.0 * one_hole_vol)).abs() < 1e-2, "mixed static+dynamic must deduplicate, got vol {}", plate_vol(&s));

    // 8. Per-point exclusions (`excluded_points`): excluding `p1` from followed `sk1` leaves 4
    //    holes, persists across sketch edits (adding a new point drills the new point while `p1`
    //    stays out), and survives save/reload round-trip.
    s.execute("timeline.delete", &json!({"feature": mixed_id})).unwrap();
    assert!(s.execute("solid.hole", &json!({"sketch": sk1, "excluded_points": [p1], "diameter": 6, "depth": 10})).is_err());
    let ex_id = s
        .execute("solid.hole", &json!({"point_features": [sk1], "excluded_points": [format!("{sk1}:{p1}")], "diameter": 6, "depth": 10}))
        .unwrap()["feature"]
        .as_u64()
        .unwrap();
    assert!(s.model.result(ex_id).unwrap().error.is_none());
    assert!((plate_vol(&s) - (base_vol - 4.0 * one_hole_vol)).abs() < 1e-2, "excluding 1 of 5 points must leave 4 holes: {}", plate_vol(&s));

    // Add a 6th point to Sk1: new point gets a hole (4 -> 5), while excluded `p1` stays out.
    s.execute("sketch.edit", &json!({"sketch": sk1})).unwrap();
    s.execute("sketch.point", &json!({"point": [100, 35]})).unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();
    assert!(s.model.result(ex_id).unwrap().error.is_none());
    assert!(
        (plate_vol(&s) - (base_vol - 5.0 * one_hole_vol)).abs() < 1e-2,
        "new point gets a hole while excluded point stays out: {}",
        plate_vol(&s)
    );

    // Save/reload preserves `excluded_points`.
    let saved_ex = serde_json::to_string(&*s.doc).unwrap();
    let loaded_ex = solidcraft_doc::format::read(&saved_ex).unwrap();
    let solidcraft_doc::FeatureKind::Hole { points: Some(sp), .. } = &loaded_ex.feature(ex_id).unwrap().kind else {
        panic!("expected Hole with SketchPoints");
    };
    assert_eq!(sp.excluded_points, vec![solidcraft_doc::ExcludedSketchPoint { sketch: solidcraft_doc::FeatureId(sk1), point: p1.clone() }]);
}

/// Regressions from PR #35052 review for dynamic `Hole::point_features`:
/// 1. Construction-only circle/ellipse centres are excluded while centres shared with regular circles stay.
/// 2. Nonparallel sketch normals are refused while parallel sketches remain valid.
/// 3. Dynamic-only holes on offset planes keep interior starts just like static `sketch` holes.
/// 4. String sketch names in `point_features` prefer the active component.
/// 5. Dynamic sketches on a body face preserve implicit face-body participant scoping.
/// 6. Cross-component source sketches are transformed into one common tool frame.
/// 7. Dynamic hole face roles remain stable when adding another live sketch source.
#[test]
fn feature_point_selection_hole_review_regressions() {
    let one_hole_vol = |r: f64, h: f64| std::f64::consts::PI * r * r * h;

    // 1. Construction-only circle & ellipse centres are excluded; shared regular circle centre is kept.
    {
        let mut s = crate::session();
        s.execute("solid.box", &json!({"length": 100, "width": 60, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"})).unwrap();
        let sk = s.execute("sketch.create", &json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}})).unwrap()["sketch"]
            .as_u64()
            .unwrap();
        s.execute("sketch.circle.center", &json!({"center": [20, 20], "radius": 8, "construction": true})).unwrap();
        s.execute("sketch.ellipse", &json!({"center": [50, 20], "major": [58, 20], "minor_radius": 5, "construction": true})).unwrap();
        s.execute("sketch.circle.center", &json!({"center": [80, 20], "radius": 6, "construction": true})).unwrap();
        s.execute("sketch.circle.center", &json!({"center": [80, 20], "radius": 3, "construction": false})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        let ids = solidcraft_doc::sketch_point_feature_hole_ids(&s.model.state().sketch(sk).unwrap().sketch);
        assert_eq!(ids.len(), 1, "only shared regular circle centre should qualify, got {ids:?}");
        s.execute("solid.hole", &json!({"point_features": [sk], "diameter": 4, "depth": 10})).unwrap();
        let v = solidcraft_kernel::measure(&s.model.state().body("Plate").unwrap().body).unwrap().volume;
        assert!((v - (100.0 * 60.0 * 10.0 - one_hole_vol(2.0, 10.0))).abs() < 1e-2, "got vol {v}");
    }

    // 2. Nonparallel sketch normals are refused.
    {
        let mut s = crate::session();
        s.execute("solid.box", &json!({"length": 60, "width": 60, "height": 20, "corner": [0, 0, 0], "body_name": "Block"})).unwrap();
        let sk_xy = s.execute("sketch.create", &json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
        s.execute("sketch.point", &json!({"point": [20, 20]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        let sk_yz = s.execute("sketch.create", &json!({"plane": "YZ"})).unwrap()["sketch"].as_u64().unwrap();
        s.execute("sketch.point", &json!({"point": [20, 10]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        let err = s.execute("solid.hole", &json!({"point_features": [sk_xy, sk_yz], "diameter": 6, "depth": 10})).unwrap_err();
        assert!(err.to_string().contains("parallel planes"), "unexpected error: {err}");
    }

    // 3. Dynamic-only hole on an offset plane keeps its interior start, matching static sketch hole.
    {
        let run_offset = |dynamic: bool| -> f64 {
            let mut s = crate::session();
            s.execute("solid.box", &json!({"length": 40, "width": 40, "height": 20, "corner": [0, 0, 0], "body_name": "Block"})).unwrap();
            let plane =
                s.execute("construct.plane.offset", &json!({"base": "XY", "offset": 12, "name": "Mid"})).unwrap()["feature"].as_u64().unwrap();
            let sk = s.execute("sketch.create", &json!({"plane": plane, "name": "OffSk"})).unwrap()["sketch"].as_u64().unwrap();
            s.execute("sketch.point", &json!({"point": [20, 20], "id": "p"})).unwrap();
            s.execute("sketch.finish", &json!({})).unwrap();
            let params = if dynamic {
                json!({"point_features": [sk], "diameter": 6, "depth": 10})
            } else {
                json!({"sketch": sk, "points": ["p"], "diameter": 6, "depth": 10})
            };
            s.execute("solid.hole", &params).unwrap();
            solidcraft_kernel::measure(&s.model.state().body("Block").unwrap().body).unwrap().volume
        };
        let v_static = run_offset(false);
        let v_dyn = run_offset(true);
        assert!((v_dyn - v_static).abs() < 1e-2, "dynamic offset-plane hole vol {v_dyn} != static {v_static}");
    }

    // 4 & 6. Active-component name resolution + cross-component common tool frame.
    {
        let mut s = crate::session();
        s.execute("solid.box", &json!({"length": 140, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "Bar"})).unwrap();
        s.execute("component.create", &json!({"name": "CompA"})).unwrap();
        let sk_a = s
            .execute("sketch.create", &json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Sites"}))
            .unwrap()["sketch"]
            .as_u64()
            .unwrap();
        s.execute("sketch.point", &json!({"point": [10, 20]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();

        s.execute("component.activate", &json!({"component": 0})).unwrap();
        s.execute("component.create", &json!({"name": "CompB"})).unwrap();
        let sk_b = s
            .execute("sketch.create", &json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Sites"}))
            .unwrap()["sketch"]
            .as_u64()
            .unwrap();
        s.execute("sketch.point", &json!({"point": [10, 20]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("occurrence.move", &json!({"occurrence": "CompB:1", "translate": [100, 0, 0]})).unwrap();

        // String name `"Sites"` in active CompB resolves to sk_b, not CompA's sk_a.
        let h_name = s.execute("solid.hole", &json!({"point_features": ["Sites"], "diameter": 6, "depth": 10})).unwrap()["feature"].as_u64().unwrap();
        assert_eq!(s.doc.feature(h_name).unwrap().kind.feature_point_ids(), &[solidcraft_doc::FeatureId(sk_b)]);
        s.execute("timeline.delete", &json!({"feature": h_name})).unwrap();

        // Combined cross-component [sk_a, sk_b] places holes at X=10 and X=110 on Bar (2 distinct holes).
        s.execute("component.activate", &json!({"component": 0})).unwrap();
        s.execute("solid.hole", &json!({"point_features": [sk_a, sk_b], "targets": ["Bar"], "diameter": 6, "depth": 10})).unwrap();
        let is_drilled = |s: &solidcraft_engine::Session, x: f64| {
            let st = s.model.state();
            matches!(st.body("Bar").unwrap().body.classify_point(Vec3::new(x, 20.0, 5.0)), Ok(solidcraft_kernel::PointClass::Outside))
        };
        assert!(is_drilled(&s, 10.0), "hole from sk_a must be at X=10");
        assert!(is_drilled(&s, 110.0), "hole from sk_b must be at X=110");
        assert!(!is_drilled(&s, 70.0), "X=70 must not be drilled before second move");

        // Moving CompB after creating the hole moves its hole from X=110 to X=70.
        s.execute("occurrence.move", &json!({"occurrence": "CompB:1", "translate": [-40, 0, 0]})).unwrap();
        assert!(is_drilled(&s, 10.0), "hole from sk_a must remain at X=10");
        assert!(!is_drilled(&s, 110.0), "old CompB hole at X=110 must move");
        assert!(is_drilled(&s, 70.0), "moved CompB hole must now be at X=70");
        let bar_vol = solidcraft_kernel::measure(&s.model.state().body("Bar").unwrap().body).unwrap().volume;
        assert!(
            (bar_vol - (140.0 * 40.0 * 10.0 - 2.0 * one_hole_vol(3.0, 10.0))).abs() < 1e-2,
            "expected 2 distinct holes after move, got vol {bar_vol}"
        );
    }

    // 5. Dynamic sketch on a body's top face keeps implicit face-body participant scope (leaves body below uncut).
    {
        let mut s = crate::session();
        s.execute("solid.box", &json!({"length": 40, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "Lower"})).unwrap();
        s.execute("solid.box", &json!({"length": 40, "width": 40, "height": 10, "corner": [0, 0, 10], "operation": "new", "body_name": "Upper"}))
            .unwrap();
        let sk = s.execute("sketch.create", &json!({"plane": {"face": [20, 20, 20]}, "project_edges": false})).unwrap()["sketch"].as_u64().unwrap();
        s.execute("sketch.point", &json!({"point": [20, 20]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        let hole_id = s.execute("solid.hole", &json!({"point_features": [sk], "diameter": 6})).unwrap()["feature"].as_u64().unwrap();
        assert_eq!(s.doc.feature(hole_id).unwrap().participants, vec!["Upper".to_string()]);
        let lower_vol = solidcraft_kernel::measure(&s.model.state().body("Lower").unwrap().body).unwrap().volume;
        assert!((lower_vol - 40.0 * 40.0 * 10.0).abs() < 1e-2, "Lower body must remain uncut: {lower_vol}");
    }

    // 7. Dynamic hole face roles stay qualified (`point:s{sk}_{pid}`) when adding a second live sketch.
    {
        let mut s = crate::session();
        s.execute("solid.box", &json!({"length": 100, "width": 60, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"})).unwrap();
        let sk1 = s.execute("sketch.create", &json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}})).unwrap()["sketch"]
            .as_u64()
            .unwrap();
        s.execute("sketch.point", &json!({"point": [20, 30], "id": "a"})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        let sk2 = s.execute("sketch.create", &json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}})).unwrap()["sketch"]
            .as_u64()
            .unwrap();
        s.execute("sketch.point", &json!({"point": [70, 30], "id": "b"})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        let hole_id = s.execute("solid.hole", &json!({"point_features": [sk1], "diameter": 6, "depth": 10})).unwrap()["feature"].as_u64().unwrap();
        let role_prefix = format!("point:s{sk1}_a");
        let has_role = |s: &solidcraft_engine::Session| {
            let st = s.model.state();
            solidcraft_doc::naming::face_names(st.body("Plate").unwrap()).iter().any(|n| n.contains(&role_prefix))
        };
        assert!(has_role(&s), "single dynamic sketch should already use qualified role {role_prefix}");
        s.execute(
            "timeline.redefine",
            &json!({"feature": hole_id, "command": "solid.hole", "params": {"point_features": [sk1, sk2], "diameter": 6, "depth": 10}}),
        )
        .unwrap();
        assert!(has_role(&s), "adding sk2 must preserve sk1's qualified face role {role_prefix}");
    }

    // 8. Opposite-side sketches (one on top, one on underside) are refused with a clear message
    //    instead of silently skipping the second side.
    {
        let mut s = crate::session();
        s.execute("solid.box", &json!({"length": 120, "width": 80, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"})).unwrap();
        let top = s
            .execute("sketch.create", &json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "TopSk"}))
            .unwrap()["sketch"]
            .as_u64()
            .unwrap();
        s.execute("sketch.point", &json!({"point": [20, 40]})).unwrap();
        s.execute("sketch.point", &json!({"point": [50, 40]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        let under = s
            .execute("sketch.create", &json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "UnderSk"}))
            .unwrap()["sketch"]
            .as_u64()
            .unwrap();
        s.execute("sketch.point", &json!({"point": [80, 40]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();

        let err_tu = s.execute("solid.hole", &json!({"point_features": [top, under], "diameter": 6, "depth": 4})).unwrap_err();
        let msg_tu = format!("{err_tu:?}");
        assert!(msg_tu.contains("opposite direction") && msg_tu.contains("UnderSk"), "expected opposite-direction refusal naming UnderSk: {msg_tu}");

        let err_ut = s.execute("solid.hole", &json!({"point_features": [under, top], "diameter": 6, "depth": 4})).unwrap_err();
        let msg_ut = format!("{err_ut:?}");
        assert!(msg_ut.contains("opposite direction") && msg_ut.contains("TopSk"), "expected opposite-direction refusal naming TopSk: {msg_ut}");
    }

    // 9. Converting a hole from picked points on sketch B to follow B (keeping `sketch: B`)
    //    preserves the plain `point:q0` face role (even after adding another sketch C).
    {
        let mut s = crate::session();
        s.execute("solid.box", &json!({"length": 100, "width": 60, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"})).unwrap();
        let sk_b = s.execute("sketch.create", &json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}})).unwrap()["sketch"]
            .as_u64()
            .unwrap();
        s.execute("sketch.point", &json!({"point": [25, 30], "id": "q0"})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        let sk_c = s.execute("sketch.create", &json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}})).unwrap()["sketch"]
            .as_u64()
            .unwrap();
        s.execute("sketch.point", &json!({"point": [70, 30], "id": "c0"})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();

        let hole_id =
            s.execute("solid.hole", &json!({"sketch": sk_b, "points": ["q0"], "diameter": 6, "depth": 10})).unwrap()["feature"].as_u64().unwrap();
        let has_plain = |s: &solidcraft_engine::Session| {
            let st = s.model.state();
            solidcraft_doc::naming::face_names(st.body("Plate").unwrap()).iter().any(|n| n.contains("point:q0:"))
        };
        let has_c = |s: &solidcraft_engine::Session| {
            let st = s.model.state();
            solidcraft_doc::naming::face_names(st.body("Plate").unwrap()).iter().any(|n| n.contains(&format!("point:s{sk_c}_c0:")))
        };
        assert!(has_plain(&s), "initial picked-point hole must use plain point:q0 face role");

        s.execute(
            "timeline.redefine",
            &json!({"feature": hole_id, "command": "solid.hole", "params": {"sketch": sk_b, "point_features": [sk_b], "diameter": 6, "depth": 10}}),
        )
        .unwrap();
        assert!(has_plain(&s), "following original sketch B must preserve plain point:q0 face role");

        s.execute(
            "timeline.redefine",
            &json!({"feature": hole_id, "command": "solid.hole", "params": {"sketch": sk_b, "point_features": [sk_b, sk_c], "diameter": 6, "depth": 10}}),
        )
        .unwrap();
        assert!(has_plain(&s), "adding sketch C must keep sketch B's plain point:q0 face role");
        assert!(has_c(&s), "sketch C added alongside B must use qualified role");
    }

    // 10. Legacy `solid.hole` with `sketch` alone still drills the centre of a construction
    //     circle (matching main / 0.70.0), while `point_features` excludes it.
    {
        let mut s = crate::session();
        s.execute("solid.box", &json!({"length": 100, "width": 60, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"})).unwrap();
        let sk = s.execute("sketch.create", &json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}})).unwrap()["sketch"]
            .as_u64()
            .unwrap();
        s.execute("sketch.point", &json!({"point": [20, 30]})).unwrap();
        s.execute("sketch.circle.center", &json!({"center": [60, 30], "radius": 8, "construction": true})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();

        let hole_legacy = s.execute("solid.hole", &json!({"sketch": sk, "diameter": 6, "depth": 10})).unwrap()["feature"].as_u64().unwrap();
        let one_hole = std::f64::consts::PI * 3.0 * 3.0 * 10.0;
        let plate_vol = 100.0 * 60.0 * 10.0;
        let vol_legacy = solidcraft_kernel::measure(&s.model.state().body("Plate").unwrap().body).unwrap().volume;
        assert!((vol_legacy - (plate_vol - 2.0 * one_hole)).abs() < 1e-2, "legacy sketch-alone hole should drill 2 holes: {vol_legacy}");

        s.execute("timeline.delete", &json!({"feature": hole_legacy})).unwrap();
        s.execute("solid.hole", &json!({"point_features": [sk], "diameter": 6, "depth": 10})).unwrap();
        let vol_dyn = solidcraft_kernel::measure(&s.model.state().body("Plate").unwrap().body).unwrap().volume;
        assert!((vol_dyn - (plate_vol - one_hole)).abs() < 1e-2, "point_features hole should exclude construction circle centre: {vol_dyn}");
    }

    // 11. Deleting the original sketch B after editing a hole to follow B and C (keeping `sketch: B`
    //     for plain face names) must NOT delete the hole: C's hole remains with a warning.
    {
        let mut s = crate::session();
        s.execute("solid.box", &json!({"length": 100, "width": 60, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"})).unwrap();
        let sk_b = s.execute("sketch.create", &json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}})).unwrap()["sketch"]
            .as_u64()
            .unwrap();
        s.execute("sketch.point", &json!({"point": [25, 30], "id": "q0"})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        let sk_c = s.execute("sketch.create", &json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}})).unwrap()["sketch"]
            .as_u64()
            .unwrap();
        s.execute("sketch.point", &json!({"point": [75, 30], "id": "c0"})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();

        let hole_id =
            s.execute("solid.hole", &json!({"sketch": sk_b, "points": ["q0"], "diameter": 6, "depth": 10})).unwrap()["feature"].as_u64().unwrap();
        s.execute(
            "timeline.redefine",
            &json!({"feature": hole_id, "command": "solid.hole", "params": {"sketch": sk_b, "point_features": [sk_b, sk_c], "diameter": 6, "depth": 10}}),
        )
        .unwrap();
        assert!(s.doc.feature(hole_id).unwrap().kind.input_sketches().is_empty(), "original sketch must not be a hard input when ids is empty");

        s.execute("timeline.delete", &json!({"feature": sk_b})).unwrap();
        assert!(s.doc.feature(hole_id).is_some(), "deleting sketch B must keep the hole for C");
        let vol = solidcraft_kernel::measure(&s.model.state().body("Plate").unwrap().body).unwrap().volume;
        let expected = 100.0 * 60.0 * 10.0 - one_hole_vol(3.0, 10.0);
        assert!((vol - expected).abs() < 1e-2, "C's hole must remain after deleting B: {vol} vs {expected}");
    }
}

/// The split retains both parts of a radius 20 bar of length 20. The bore removes
/// pi * 6² * 18, and the two half discs remove pi * 4² * 2 from its floor.
/// Both holes lie inside the bar, hence the total is (8000 - 648 - 32) pi mm³.
fn check_half_disc_cut_beside_split(gap: f64) {
    let mut s = crate::session();
    let y = 8.0 + gap;
    let plane = |x: f64| json!({"origin": [x, 0, 0], "x_dir": [0, 0, -1], "y_dir": [0, 1, 0]});
    for (command, params) in [
        ("sketch.create", json!({"plane": plane(0.0)})),
        ("sketch.circle.center", json!({"center": [0, 0], "radius": 20})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"distance": 20, "start_offset": 10, "body_name": "Bar"})),
        ("solid.split_body", json!({"body": "Bar", "plane": {"origin": [0, 8, 0], "normal": [0, 1, 0]}})),
        ("sketch.create", json!({"plane": plane(30.0)})),
        ("sketch.circle.center", json!({"center": [0, y], "radius": 6})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"distance": 18, "direction": "negative", "operation": "cut"})),
        ("sketch.create", json!({"plane": plane(12.0)})),
        ("sketch.circle.center", json!({"center": [0, y], "radius": 4})),
        ("sketch.line", json!({"points": [[-6, y], [6, y]], "infer": false})),
        ("sketch.finish", json!({})),
        (
            "solid.extrude",
            json!({"distance": 2, "direction": "negative", "operation": "cut", "profiles": [{"point": [0, y + 2.0]}, {"point": [0, y - 2.0]}]}),
        ),
    ] {
        s.execute(command, &params).unwrap();
    }
    // A plane through the bar leaves two solids; subsequent cuts cannot join them.
    assert_eq!(s.model.state().bodies.len(), 2);
    let mut total = 0.0;
    for b in &s.model.state().bodies {
        assert!(b.body.validity().is_empty(), "{:?}", b.body.validity());
        let m = solidcraft_kernel::measure(&b.body).unwrap();
        assert!(b.body.is_manifold_solid().unwrap());
        total += m.volume;
    }
    assert!((total - 7320.0 * std::f64::consts::PI).abs() < 1e-3, "{total}");
}

#[test]
fn half_disc_cut_beside_split_zero() {
    check_half_disc_cut_beside_split(0.0);
}

#[test]
fn half_disc_cut_beside_split_1e8() {
    check_half_disc_cut_beside_split(1e-8);
}

#[test]
fn half_disc_cut_beside_split_1e7() {
    check_half_disc_cut_beside_split(1e-7);
}

#[test]
fn half_disc_cut_beside_split_5e6() {
    check_half_disc_cut_beside_split(5e-6);
}

/// #38458: a 90 degree bend and a straight pipe of the same radius that start on one circle, some meters
/// from the origin. The pipes touch where the curve they cross in runs into that circle. Rounding put the
/// curve's end up to 1.3e-3 mm beside where the curve arrived, a kink the check refused (the first two
/// pairs), or the curve stopped 6e-5 mm before the circle and the loop stayed open (the last). The volumes
/// are from the pipes' own, `π² r² c / 2` (bend) and `π r² h`, and what they share: at each height `z` the
/// part of the bend's disc `ρ <= c + w` beyond `x = c - w`, `w² = r² - z²`, integrated over `z`.
#[test]
fn two_pipes_parting_from_one_circle_far_from_the_origin_are_combined() {
    let pi = std::f64::consts::PI;
    for (c, r, height, shift, shared) in [
        (4.166, 2.701, 8.56, [-1884.8511, -1347.7167, -62.4102], 103.653602146),
        (4.645, 2.612, 9.162, [3174.7588, 1254.9954, -3542.6472], 99.461555850),
        (7.921, 4.488, 17.023, [-893.3901, -985.9278, 608.6991], 502.935570952),
    ] {
        let (bend, pipe) = (pi * pi * r * r * c / 2.0, pi * r * r * height);
        for (operation, volume) in [("join", bend + pipe - shared), ("cut", bend - shared), ("intersect", shared)] {
            let mut s = crate::session();
            let mut run = |command: &str, params: Value| s.execute(command, &params).unwrap();
            run("sketch.create", json!({"plane": "XZ", "name": "sT"}));
            run("sketch.circle.center", json!({"center": [c, 0], "radius": r}));
            run("sketch.finish", json!({}));
            run("solid.revolve", json!({"sketch": "sT", "axis": "Z", "angle": "90 deg", "operation": "new", "body_name": "T"}));
            run(
                "solid.cylinder",
                json!({
                    "base": [c, 0, 0], "radius": r, "height": height, "axis": [0, 1, 0],
                    "operation": "new", "body_name": "A"
                }),
            );
            run("solid.move", json!({"bodies": ["T", "A"], "translate": shift}));
            run("solid.combine", json!({"operation": operation, "target": "T", "tools": ["A"]}));
            let state = s.model.state();
            assert_eq!(state.bodies.len(), 1);
            let measured = solidcraft_kernel::measure(&state.bodies[0].body).unwrap().volume;
            assert!((measured - volume).abs() < 2e-5 * volume, "{operation} {c}: {measured} is not {volume}");
        }
    }
}

/// `solid.living_hinge` `target_features` dynamically tracks upstream body count changes, refuses
/// silent fallback to all bodies when the referenced feature is suppressed, and survives save/reload.
#[test]
fn feature_body_selection_living_hinge_target_features() {
    let mut s = crate::session();
    s.execute("solid.box", &json!({"length": 30, "width": 30, "height": 3, "corner": [0, 0, 0], "body_name": "Plate", "name": "PlateBox"})).unwrap();
    let pat_id = s
        .execute("solid.pattern.rectangular", &json!({"bodies": ["Plate"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 40, "name": "PlatePat"}))
        .unwrap()["feature"]
        .as_u64()
        .unwrap();
    let sk = s.execute("sketch.create", &json!({"plane": "XY", "name": "HingeSk"})).unwrap()["sketch"].as_u64().unwrap();
    // Two separate hinge bands: one on Plate (2) (x=40..70) and one on future Plate (3) (x=80..110).
    s.execute("sketch.rectangle.two_point", &json!({"p0": [45, 5], "p1": [65, 25]})).unwrap();
    s.execute("sketch.rectangle.two_point", &json!({"p0": [85, 5], "p1": [105, 25]})).unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();

    let hinge_id = s
        .execute(
            "solid.living_hinge",
            &json!({
                "sketch": sk,
                "slot_length": 10,
                "bridge": 3,
                "row_spacing": 4,
                "slot_width": 0.5,
                "angle": "90 deg",
                "target_features": [pat_id],
                "name": "PatHinge"
            }),
        )
        .unwrap()["feature"]
        .as_u64()
        .unwrap();

    let uncut_vol = 30.0 * 30.0 * 3.0;
    {
        let st = s.model.state();
        let v1 = solidcraft_kernel::measure(&st.body("Plate").unwrap().body).unwrap().volume;
        let v2 = solidcraft_kernel::measure(&st.body("Plate (2)").unwrap().body).unwrap().volume;
        assert!((v1 - uncut_vol).abs() < 1e-3, "seed Plate must stay uncut: {v1}");
        assert!(v2 < uncut_vol - 1.0, "Plate (2) must be cut by LivingHinge: {v2}");
    }

    // Grow pattern count 2 -> 3: Plate (3) is cut automatically.
    s.execute("timeline.edit", &json!({"feature": pat_id, "set": {"pattern.count1": 3}})).unwrap();
    {
        let st = s.model.state();
        let v1 = solidcraft_kernel::measure(&st.body("Plate").unwrap().body).unwrap().volume;
        let v2 = solidcraft_kernel::measure(&st.body("Plate (2)").unwrap().body).unwrap().volume;
        let v3 = solidcraft_kernel::measure(&st.body("Plate (3)").unwrap().body).unwrap().volume;
        assert!((v1 - uncut_vol).abs() < 1e-3, "seed Plate must stay uncut after grow: {v1}");
        assert!(v2 < uncut_vol - 1.0, "Plate (2) must stay cut: {v2}");
        assert!(v3 < uncut_vol - 1.0, "Plate (3) must be cut automatically: {v3}");
    }

    // Suppressing the pattern leaves zero targets and fails instead of silently cutting Plate.
    s.execute("timeline.suppress", &json!({"feature": pat_id, "suppressed": true})).unwrap();
    let res = s.model.result(hinge_id).unwrap();
    assert!(res.error.is_some(), "expected LivingHinge error when pattern is suppressed");
    let v1 = solidcraft_kernel::measure(&s.model.state().body("Plate").unwrap().body).unwrap().volume;
    assert!((v1 - uncut_vol).abs() < 1e-3, "suppressed target_features must not fall back to Plate: {v1}");

    // Unsuppress and verify save/reload round-trip preserves `target_features`.
    s.execute("timeline.suppress", &json!({"feature": pat_id, "suppressed": false})).unwrap();
    let saved = serde_json::to_string(&*s.doc).unwrap();
    let loaded = solidcraft_doc::format::read(&saved).unwrap();
    let loaded_hinge = loaded.feature(hinge_id).unwrap();
    assert_eq!(loaded_hinge.kind.target_features(), &[solidcraft_doc::FeatureId(pat_id)]);
}

/// `solid.split_body` `tool_body_features` dynamically splits with all live surface bodies of
/// upstream features (both alongside a primary `tool` and standalone without `tool`), warns and
/// keeps cutting with surviving tools when a feature is suppressed, and survives save/reload.
#[test]
fn feature_body_selection_split_tool_body_features() {
    let mut s = crate::session();
    s.execute("solid.box", &json!({"length": 100, "width": 20, "height": 20, "corner": [0, 0, 0], "body_name": "Block"})).unwrap();
    // Vertical surface sheet at X = 25 spanning Y = -5..25, Z = -5..25.
    let sk = s.execute("sketch.create", &json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
    s.execute("sketch.line", &json!({"points": [[25, -5], [25, 25]]})).unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();
    let line = s.model.state().sketch(sk).unwrap().sketch.curves[0].id.clone();
    s.execute("surface.extrude", &json!({"sketch": sk, "curves": [line], "distance": 30, "start_offset": -5, "body_name": "Sheet"})).unwrap();
    let pat_id = s
        .execute("solid.pattern.rectangular", &json!({"bodies": ["Sheet"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 25, "name": "SheetPat"}))
        .unwrap()["feature"]
        .as_u64()
        .unwrap();

    // Refusals: incompatible with tool_sheet != "body" or sketch curves.
    assert!(
        s.execute(
            "solid.split_body",
            &json!({"body": "Block", "tool": {"body": "Sheet", "point": [25, 10, 10]}, "tool_sheet": "extended", "tool_body_features": [pat_id]})
        )
        .is_err()
    );
    assert!(s.execute("solid.split_body", &json!({"body": "Block", "tool_sheet": "extended", "tool_body_features": [pat_id]})).is_err());

    // 1. Mixed primary `tool` ("Sheet" at X=25) + dynamic `tool_body_features` ([SheetPat] at X=50).
    let split_id = s
        .execute(
            "solid.split_body",
            &json!({
                "body": "Block",
                "tool": {"body": "Sheet", "point": [25, 10, 10]},
                "tool_sheet": "body",
                "tool_body_features": [pat_id],
                "name": "MixedSplit"
            }),
        )
        .unwrap()["feature"]
        .as_u64()
        .unwrap();

    let solid_count = |s: &solidcraft_engine::Session| s.model.state().bodies.iter().filter(|b| !b.is_surface()).count();
    assert_eq!(solid_count(&s), 3, "X=25 and X=50 sheets should split Block into 3 solids");

    // Grow SheetPat count 2 -> 3 (adds X=75 sheet): Block automatically splits into 4 solids.
    s.execute("timeline.edit", &json!({"feature": pat_id, "set": {"pattern.count1": 3}})).unwrap();
    assert_eq!(solid_count(&s), 4, "X=25, X=50, X=75 sheets should split Block into 4 solids");

    // Suppress SheetPat: MixedSplit warns and still splits with primary Sheet (2 solids).
    s.execute("timeline.suppress", &json!({"feature": pat_id, "suppressed": true})).unwrap();
    assert_eq!(solid_count(&s), 2, "suppressed pattern should still split with primary Sheet");
    assert!(
        s.model.result(split_id).unwrap().warning.as_deref().is_some_and(|w| w.contains("suppressed")),
        "expected suppression warning: {:?}",
        s.model.result(split_id).unwrap().warning
    );

    // Unsuppress and remove MixedSplit, then test standalone feature-only `tool_body_features` (no `tool`).
    s.execute("timeline.suppress", &json!({"feature": pat_id, "suppressed": false})).unwrap();
    s.execute("timeline.delete", &json!({"feature": split_id})).unwrap();
    let feat_only_id = s
        .execute(
            "solid.split_body",
            &json!({
                "body": "Block",
                "tool_sheet": "body",
                "tool_body_features": [pat_id],
                "name": "FeatureOnlySplit"
            }),
        )
        .unwrap()["feature"]
        .as_u64()
        .unwrap();
    assert_eq!(solid_count(&s), 3, "SheetPat alone (X=50, X=75) should split Block into 3 solids");

    // Save/reload round-trip preserves `tool_body_features`.
    let saved = serde_json::to_string(&*s.doc).unwrap();
    let loaded = solidcraft_doc::format::read(&saved).unwrap();
    assert_eq!(loaded.feature(feat_only_id).unwrap().kind.feature_body_ids(), vec![solidcraft_doc::FeatureId(pat_id)]);
}

/// A cut's result holds the geometry it left alone together with the body it cut (#28872), so no
/// later step may change that body: the one an undo brings back is the one there was, to the bit.
#[cfg(feature = "solidcore")]
#[test]
fn undo_after_a_cut_brings_back_the_body_there_was() {
    let mut s = crate::session();
    let hole = |i: usize| json!({"diameter": 4, "height": 20, "base": [10.0 + 10.0 * i as f64, 10, -5], "operation": "cut", "targets": ["Plate"]});
    s.execute("solid.box", &json!({"length": 60, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"})).unwrap();
    for i in 0..3 {
        s.execute("solid.cylinder", &hole(i)).unwrap();
    }
    let plate = |s: &Session| s.model.state().body("Plate").unwrap().body.clone();
    let saved = |body: &solidcraft_kernel::Body| serde_json::to_string(body.record()).unwrap();
    let held = plate(&s);
    let before = saved(&held);
    // Another cut, then a move and a cut across the plate's end, each on a body that shares with the last.
    let steps = [
        ("solid.cylinder", hole(3)),
        ("solid.move", json!({"bodies": ["Plate"], "translate": [1, 2, 3]})),
        ("solid.box", json!({"length": 10, "width": 40, "height": 40, "corner": [55, -10, -10], "operation": "cut", "targets": ["Plate"]})),
    ];
    let mut after = Vec::new();
    for (command, params) in &steps {
        s.execute(command, params).unwrap_or_else(|e| panic!("{command}: {e}"));
        assert_ne!(saved(&plate(&s)), before, "{command} changes the plate");
        assert_eq!(saved(&held), before, "{command} changed the body of an older step");
        after.push(saved(&plate(&s)));
    }
    for want in after.iter().rev().skip(1).chain([&before]) {
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(&saved(&plate(&s)), want);
    }
    for want in &after {
        s.execute("edit.redo", &json!({})).unwrap();
        assert_eq!(&saved(&plate(&s)), want);
    }
    assert_eq!(saved(&held), before);
}

/// #35136: a tool whose corner C stands a hair above the part's top face z = 0, where the
/// tool's end face cuts it. Toward +y the tool's top falls 1e-3 per unit from C; toward -y it
/// is an arc of radius 9.9 that falls 2e-3 per unit there. With C 1e-7 up, the arc crosses the
/// top face 5e-5 from C: more than the vertices' tolerance of 1e-5, less than the 1e-4 within
/// which the boolean makes the two points one vertex, so the end face's line has no piece of
/// its own between them. Kept as one, it made the cut refused. The heights go from just
/// below the face to past the intersection tolerance of 2e-5. The volume is the closed
/// form's within that tolerance over the cut's length times the part's width, on the two
/// edges C's walls cross the top face in.
#[test]
fn a_cut_whose_tool_corner_is_a_hair_above_the_face_it_ends_in_builds() {
    const LENGTH: f64 = 14.4;
    const WIDTH: f64 = 0.301;
    const HEIGHT: f64 = 3.0;
    const CUT: f64 = 7.0;
    const YC: f64 = 0.17003;
    const STEEP: f64 = 2e-3;
    const RADIUS: f64 = 9.9;
    // the arc's centre from C, and its area under z = 0 from y = 0 to where it crosses it
    let unit = 1.0_f64.det_hypot(STEEP);
    let (cy, dz) = (YC + RADIUS * STEEP / unit, -RADIUS / unit);
    let expected = |h: f64, fall: f64| {
        let cz = h + dz;
        let crossing = YC.min(cy - (RADIUS * RADIUS - cz * cz).sqrt());
        let half_disc = |u: f64| (u * (RADIUS * RADIUS - u * u).sqrt() + RADIUS * RADIUS * (u / RADIUS).det_asin()) / 2.0;
        let under_arc = -(cz * crossing + half_disc(crossing - cy) - half_disc(-cy));
        let under_line = |y: f64| fall / 2.0 * (y - YC) * (y - YC) - h * (y - YC);
        let line_crossing = YC.max(YC + h / fall);
        let under_line = if line_crossing < WIDTH { under_line(WIDTH) - under_line(line_crossing) } else { 0.0 };
        LENGTH * WIDTH * HEIGHT - CUT * (WIDTH * HEIGHT - under_arc - under_line)
    };
    assert!((expected(1e-7, 1e-3) - 6.683042).abs() < 1e-6, "{}", expected(1e-7, 1e-3));
    let mut wrong = Vec::new();
    let heights = [0.0, 1e-9, -1e-9, 1e-8, 5e-8, 1e-7, 2e-7, 3e-7, 5e-7, 1e-6, 3e-6, 1e-5, 1.5e-5, 1.9e-5, 3e-5, 1e-4];
    // and the other wall's crossing 2.5e-5 past C
    for (h, fall) in heights.map(|h| (h, 1e-3)).into_iter().chain([(5e-7, 2e-2)]) {
        let mut s = crate::session();
        // the section with C at 1e-7, moved to C at h
        let at = |y: f64, z: f64| [y, z - 1e-7 + h];
        let (corner, end) = (at(YC, 1e-7), at(-0.6238739848427551, -0.033476875030983066));
        let mut built = Ok(());
        for (command, params) in [
            (
                "solid.box",
                json!({"corner": [0, 0, -HEIGHT], "length": LENGTH, "width": WIDTH, "height": HEIGHT, "operation": "new", "body_name": "A"}),
            ),
            ("sketch.create", json!({"plane": {"origin": [-13.6, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "T"})),
            ("sketch.line", json!({"points": [end, [end[0], -3.5], [0.8, -3.5], at(0.8, 1e-7 - fall * (0.8 - YC)), corner]})),
            ("sketch.arc.three_point", json!({"start": corner, "through": at(-0.2272580005204009, -0.008769980318987791), "end": end})),
            ("solid.extrude", json!({"sketch": "T", "distance": 13.6 + CUT, "operation": "cut", "targets": ["A"]})),
        ] {
            built = built.and_then(|()| s.execute(command, &params).map(drop));
        }
        if let Err(e) = built {
            wrong.push(format!("C at {h:e}, falling {fall}: {e}"));
            continue;
        }
        let (got, want) = (volume(&s, "A"), expected(h, fall));
        if (got - want).abs() > 2.0 * 2e-5 * WIDTH * CUT {
            wrong.push(format!("C at {h:e}, falling {fall}: {got} mm³, the closed form gives {want}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A block on a slab, over the curvature-continuous round of one top edge and the round of the
/// one beside it, joined either way round. Where the block's bottom plane meets the first round
/// the whole intersection curve is a run a few thousandths long beside an edge, ending at its
/// vertex. Kept as a run of its own (#35538) it made the join refused; 0.71.0 builds it. The
/// block touches the slab, or goes 1e-7 into it, so the volume is the two bodies' together, less
/// at most 1e-7 over the 50 x 80 they share.
#[test]
fn a_block_over_the_rounds_of_a_slab_s_top_edges_joins() {
    let mut wrong = Vec::new();
    // the slab, its two radii, how far the block goes in, its corner in x and end in y, its height
    for (slab, radii, depth, x, y, high) in [
        ([1000.0, 800.0, 200.0], [50.0, 20.0], 0.0, 4.444858583623579, 821.9712602266618, 300.0),
        ([100.0, 80.0, 20.0], [6.74, 1.18], 1e-7, 0.22903455273995124, 75.26560867815229, 30.0),
    ] {
        let [l, w, h] = slab;
        for (target, tool) in [("A", "B"), ("B", "A")] {
            let mut s = crate::session();
            for (command, params) in [
                ("solid.box", json!({"corner": [0, 0, 0], "length": l, "width": w, "height": h, "body_name": "A"})),
                ("solid.fillet", json!({"edges": [[l / 2.0, w, h]], "radius": radii[0], "type": "curvature", "body": "A"})),
                ("solid.fillet", json!({"edges": [[0, w * 0.4, h]], "radius": radii[1], "body": "A"})),
                ("solid.box", json!({"corner": [x, -h, h - depth], "length": l / 2.0 - x, "width": y + h, "height": high, "body_name": "B"})),
            ] {
                s.execute(command, &params).unwrap();
            }
            let both = volume(&s, "A") + volume(&s, "B");
            if let Err(e) = s.execute("solid.combine", &json!({"target": target, "tools": [tool], "operation": "join"})) {
                wrong.push(format!("{slab:?}, {tool} joined to {target}: {e}"));
                continue;
            }
            let joined = s.model.state().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).sum::<f64>();
            let shared = depth * l / 2.0 * w;
            if s.model.state().bodies.len() != 1 || (joined - both).abs() > shared + 1e-9 * both {
                wrong.push(format!("{slab:?}, {tool} joined to {target}: {joined} mm³, the two bodies have {both}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Imports the plate in the STEP text `step`, raises its top face by `distance` joined to it, and
/// returns the volume of the one body left, its number of faces, and whether it is valid.
fn top_of_imported_plate_raised(step: &str, distance: f64) -> (f64, usize, bool) {
    let mut s = Session::default();
    let import = json!({"feature": {"type": "import", "name": "Plate", "file": "plate.step", "body_names": ["Plate"], "step": step}});
    s.execute("timeline.add", &import).unwrap();
    // 6000 - 160 pi: the hole's wall is the cylinder, whatever its rim is written as
    let plate = volume(&s, "Plate");
    assert!((plate - (6000.0 - 160.0 * std::f64::consts::PI)).abs() < 1e-6, "{plate}");
    let raise = json!({"face": [2, 2, 10], "face_body": "Plate", "distance": distance, "operation": "join", "targets": ["Plate"]});
    s.execute("solid.extrude", &raise).unwrap();
    let state = s.model.state();
    assert_eq!(state.bodies.len(), 1);
    let body = &state.bodies[0].body;
    (solidcraft_kernel::measure(body).unwrap().volume, body.face_count(), body.validity().is_empty())
}

/// #32857: a 30 x 20 x 10 plate with a hole of radius 4 through it, the hole's rim on the top written
/// as a cubic spline through 18 points of the circle, up to 2.26e-3 mm off the hole's wall between
/// them. Raising the top by 5 and joining it was refused: where the rim runs inside the wall's
/// cylinder, the circle that cylinder cuts in the raised part's underside was made a second edge
/// beside the raised part's own rim, and the plate's rim was asked to stand for both.
///
/// The plate has `6000 - 160 pi` mm³ and the raised part `5 (600 - A)`, with `A` the area inside the
/// spline: `(1/2) ∮ x dy - y dx`, which is `(6 b01 + 3 b02 + b03 + 3 b12 + 3 b13 + 6 b23) / 20` for each
/// of its 18 Bezier pieces, `bij` the cross product of its control points i and j. Summed in exact
/// fractions from the poles in the file, `A` is 50.25996686776741 mm² (the circle has
/// 50.26548245743669), so the whole has 8246.045341086796 mm³. The faces: top, bottom, four sides,
/// the hole's cylinder, and the raised part's spline wall above it.
///
/// Raised by 5.3442 the whole has `5.3442 (600 - A)` more than the plate, 8435.265860 mm³. The circle
/// is there further from the plate's rim than that rim's own tolerance, and within the face's.
#[test]
fn a_top_raised_round_a_hole_whose_rim_lies_off_its_wall_joins() {
    let step = include_str!("../../../../examples/regressions/plate_hole_rim_spline_18_points.step");
    for distance in [5.0, 5.3442] {
        let (volume, faces, valid) = top_of_imported_plate_raised(step, distance);
        let expected = 6000.0 - 160.0 * std::f64::consts::PI + distance * (600.0 - 50.25996686776741);
        assert!((volume - expected).abs() < 1e-6, "{distance}: {volume} expected {expected}");
        assert_eq!(faces, 8);
        assert!(valid);
    }
}

/// The neighbour of the case above that always joined: the rim through 24 points, up to 5.0e-4 mm
/// off the wall. The area inside its spline, summed the same way, is 50.264252238541495 mm².
#[test]
fn a_top_raised_round_a_hole_whose_rim_is_nearer_its_wall_still_joins() {
    let step = include_str!("../../../../examples/regressions/plate_hole_rim_spline_24_points.step");
    let (volume, faces, valid) = top_of_imported_plate_raised(step, 5.0);
    let expected = 6000.0 - 160.0 * std::f64::consts::PI + 5.0 * (600.0 - 50.264252238541495);
    assert!((volume - expected).abs() < 1e-6, "{volume} expected {expected}");
    assert_eq!(faces, 8);
    assert!(valid);
}

/// #29630: a cylinder along X whose lowest line passes within 0.0001 mm of a triangular prism's
/// sloping bottom face. At Ø15.1 the slit it leaves there ends in a tip of radius
/// 7.55 * 0.0002 / 4.7862 = 3.15e-4 mm, and the cut was refused ("Bad CurveCusp"); 0.01 mm either
/// side it was made. All three are made, and each leaves the closed form's volume.
#[test]
fn a_cylinder_grazing_a_triangular_prisms_planar_face_cuts() {
    // The section's corners: bottom left, bottom right, and right.
    let (a, b, c) = ([-2.3934, -7.5499], [2.3928, -7.5501], [8.2373, -3.7476]);
    // The cylinder ends at x = -16 + 22.5, inside the prism.
    let end = 6.5;
    // What is left: the area times 100, less the integral of 2 sqrt(r^2 - y^2) over the part of
    // the section with x < 6.5 and |y| < r. F(y) = y sqrt(r^2 - y^2) + r^2 asin(y / r) is that
    // integrand's antiderivative (constant below -r) and H(y) is F's, so a side y(x) of slope m
    // gives the integral of F(y(x)) dx as (H(y1) - H(y0)) / m: the top side's less the two below.
    let left = |r: f64| {
        let h = |y: f64| {
            let s = y.max(-r);
            let w = (r * r - s * s).max(0.0).sqrt();
            let below = (y - s) * -std::f64::consts::FRAC_PI_2 * r * r;
            -w * w * w / 3.0 + r * r * (s * (s / r).det_asin() + w) + below
        };
        let side = |p: [f64; 2], q: [f64; 2], x1: f64| {
            let m = (q[1] - p[1]) / (q[0] - p[0]);
            (h(p[1] + m * (x1 - p[0])) - h(p[1])) / m
        };
        let area = ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])) / 2.0;
        area * 100.0 - (side(a, c, end) - side(a, b, b[0]) - side(b, c, end))
    };
    // The same closed form at 50 digits.
    for (diameter, want) in [(15.09, 846.305986729093), (15.1, 846.063239004219), (15.11, 845.828677824611)] {
        // In f64 the bottom side's slope of 4.2e-5 divides a difference of terms near 700, each
        // rounded by about 1e-13: the closed form holds to about 1e-7 here.
        assert!((left(diameter / 2.0) - want).abs() < 1e-6, "diameter {diameter}: {} vs {want}", left(diameter / 2.0));
        let mut s = crate::session();
        for (command, params) in [
            ("sketch.create", json!({"plane": "XY", "name": "Section"})),
            ("sketch.line", json!({"points": [c, a, b], "closed": true})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"sketch": "Section", "profiles": [0], "distance": 100, "direction": "symmetric", "body_name": "Prism"})),
            (
                "solid.cylinder",
                json!({"diameter": diameter, "height": 22.5, "base": [-16, 0, 25], "axis": [1, 0, 0], "operation": "cut", "targets": ["Prism"]}),
            ),
        ] {
            s.execute(command, &params).unwrap_or_else(|e| panic!("diameter {diameter}, {command}: {e}"));
        }
        let state = s.model.state();
        assert_eq!(state.bodies.len(), 1, "diameter {diameter}");
        let body = &state.body("Prism").unwrap().body;
        assert!(body.validity().is_empty(), "diameter {diameter}: {:?}", body.validity());
        assert_eq!(body.shell_count(), 1, "diameter {diameter}");
        solidcraft_kernel::check_kept(body).unwrap_or_else(|e| panic!("diameter {diameter}: {e}"));
        let got = volume(&s, "Prism");
        assert!((got - want).abs() < 1e-6, "diameter {diameter}: {got} vs {want}");
    }
}

/// #38403: a cone whose point goes 4.5e-5 mm (2.3e-5 mm in the second case) into a block, through a
/// face tilted by about a millionth of a radian. The join was refused because the check for lost
/// material looked from the cone's point along that face, missed where the line comes through it, and
/// took the point for outside. The volumes are block + cone - overlap, the overlap being the cone's
/// tip above the face, under 2e-13 mm³.
#[test]
fn a_cone_whose_point_just_enters_a_tilted_face_is_joined() {
    for (height, left, right, cone_first, volume) in [
        (14.665482585573576, 14.665369715296984, 14.665504786973218, true, 959456.1014113384),
        (9.732218249947076, 9.732135489092775, 9.732255139820714, false, 957389.5419224185),
    ] {
        let mut s = crate::session();
        let mut run = |command: &str, params: Value| s.execute(command, &params).unwrap();
        let cone = json!({
            "base": [0, 0, 62], "radius": 20, "top_radius": 0, "height": height, "axis": "Y",
            "operation": "new", "body_name": "C"
        });
        if cone_first {
            run("solid.cone", cone.clone());
        }
        run("sketch.create", json!({"plane": "XY", "name": "S"}));
        let (top_left, top_right) = ([-62.0, right + 62.0], [62.0, right + 62.0]);
        run("sketch.line", json!({"points": [[-62, left], [62, right], top_right, top_left, [-62, left]]}));
        run("sketch.finish", json!({}));
        run("solid.extrude", json!({"sketch": "S", "distance": 124, "operation": "new", "body_name": "B"}));
        if !cone_first {
            run("solid.cone", cone);
        }
        run("solid.combine", json!({"operation": "join", "target": "C", "tools": ["B"]}));
        let state = s.model.state();
        assert_eq!(state.bodies.len(), 1);
        let measured = solidcraft_kernel::measure(&state.bodies[0].body).unwrap().volume;
        assert!((measured - volume).abs() < 1e-3, "{measured} is not {volume}");
    }
}

/// Runs `op` between a plate and a box flush with its lower side, and gives the total volume of
/// the bodies left. The plate, `height` thick, lies between y 3 and the cubic spline through
/// `points` (its control polygon, on uniform knots 1 apart, with x running evenly); the box has a
/// face on y = 0 and lies below it, or above it (`above`). `turned` turns both about a skew axis.
fn spline_plate_and_flush_box(points: &[[f64; 2]], height: f64, above: bool, turned: bool, op: &str) -> f64 {
    let inner = points.len() - 3;
    let knots: Vec<f64> = [0; 3].into_iter().chain(0..=inner).chain([inner; 3]).map(|k| k as f64).collect();
    spline_plate_and_box(points, 3, &knots, 3.0, height, above, turned, op)
}

/// [`spline_plate_and_flush_box`] with the spline of any degree and knots, the plate reaching up
/// to y `top` and the box as deep.
#[allow(clippy::too_many_arguments)]
fn spline_plate_and_box(points: &[[f64; 2]], degree: usize, knots: &[f64], top: f64, height: f64, above: bool, turned: bool, op: &str) -> f64 {
    let (first, last) = (points[0], points[points.len() - 1]);
    let (y, width) = if above { (0.0, top + 1.0) } else { (-top, top) };
    let mut s = crate::session();
    for (command, params) in [
        ("sketch.create", json!({"plane": "XY"})),
        ("sketch.spline.control_knots", json!({"points": points, "degree": degree, "knots": knots})),
        ("sketch.line", json!({"points": [first, [first[0], top], [last[0], top], last]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"distance": height, "body_name": "Plate"})),
        (
            "solid.box",
            json!({"corner": [first[0] - 1.0, y, -1], "length": last[0] - first[0] + 2.0, "width": width, "height": height + 2.0, "operation": "new_body", "body_name": "Box"}),
        ),
    ] {
        s.execute(command, &params).unwrap();
    }
    if turned {
        s.execute("solid.move", &json!({"bodies": ["Plate", "Box"], "axis": [1, 2, 3], "angle": "37 deg"})).unwrap();
    }
    let (target, tool, op) = if op == "box minus plate" { ("Box", "Plate", "cut") } else { ("Plate", "Box", op) };
    s.execute("solid.combine", &json!({"target": target, "tools": [tool], "operation": op})).unwrap();
    let state = s.model.state();
    state
        .bodies
        .iter()
        .map(|b| {
            assert!(b.body.validity().is_empty(), "{:?}", b.body.validity());
            solidcraft_kernel::measure(&b.body).unwrap().volume
        })
        .sum()
}

/// #36480: a spline side that runs along the box's face for part of its length (four or more
/// control points in a row on y = 0) and leaves it with equal curvature was read as touching the
/// face along a line, and the combine was refused. The areas are exact integrals of the cubic
/// pieces, y dx, none of them measured from a body:
/// - one flat side, the end bent down by control heights -1, -1: 181/120 below y = 0, and 3·7 above;
/// - the issue's plate: 40.120833… in all, 1.8391885473894636 of it below y = 0 (that part's ends are
///   roots of cubics, so it has no short closed form; the box above y = 0 leaves the same split).
#[test]
fn a_spline_side_partly_flush_with_the_tool_cuts_exactly() {
    let near = |got: f64, want: f64, what: &str| assert!((got - want).abs() < 1e-6 * want, "{what}: {got} expected {want}");

    let one_end: Vec<[f64; 2]> = [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, -1.0, -1.0].iter().zip(0..).map(|(&y, x)| [f64::from(x), y]).collect();
    let below = 181.0 / 120.0;
    for (h, turned) in [(2.0, false), (2.0, true), (0.02, false)] {
        let what = format!("one end, height {h}, turned {turned}");
        near(spline_plate_and_flush_box(&one_end, h, false, turned, "cut"), 21.0 * h, &what);
        near(spline_plate_and_flush_box(&one_end, h, false, turned, "intersect"), below * h, &what);
        near(spline_plate_and_flush_box(&one_end, h, false, turned, "join"), 21.0 * h + 27.0 * (h + 2.0), &what);
        near(spline_plate_and_flush_box(&one_end, h, false, turned, "box minus plate"), 27.0 * (h + 2.0) - below * h, &what);
    }

    let heights = [-1.0, 0.0, 0.0, 0.0, 0.0, 0.0, -1.0, -0.5, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0];
    let both_ends: Vec<[f64; 2]> = heights.iter().zip(0..).map(|(&y, x)| [f64::from(x), y]).collect();
    // 3·13 less the integral of the spline's height
    let (all, below) = (40.0 + 29.0 / 240.0, 1.839_188_547_389_463_6);
    for (h, turned) in [(2.0, false), (2.0, true), (0.02, false)] {
        let what = format!("the issue's plate, height {h}, turned {turned}");
        near(spline_plate_and_flush_box(&both_ends, h, false, turned, "cut"), (all - below) * h, &what);
        near(spline_plate_and_flush_box(&both_ends, h, false, turned, "intersect"), below * h, &what);
        near(spline_plate_and_flush_box(&both_ends, h, false, turned, "box minus plate"), 45.0 * (h + 2.0) - below * h, &what);
    }
    near(spline_plate_and_flush_box(&both_ends, 2.0, true, false, "cut"), below * 2.0, "box on the other side");
    near(spline_plate_and_flush_box(&both_ends, 2.0, true, false, "intersect"), (all - below) * 2.0, "box on the other side");

    // flush along the whole side: the plate is the 7 x 3 rectangle, and the box only touches it
    let whole: Vec<[f64; 2]> = (0..8).map(|x| [f64::from(x), 0.0]).collect();
    near(spline_plate_and_flush_box(&whole, 2.0, false, false, "cut"), 42.0, "whole side");
    near(spline_plate_and_flush_box(&whole, 2.0, false, false, "join"), 42.0 + 27.0 * 4.0, "whole side");
}

/// The area between y = 0 and what of a clamped cubic B-spline with the control points `(i, ys[i])`,
/// on knots 1 apart, lies above it: the integral of y dx by the midpoint rule, both from the
/// spline's own recursion (de Boor).
fn area_of_the_crests(ys: &[f64]) -> f64 {
    let spans = ys.len() - 3;
    let knot = |i: usize| i.saturating_sub(3).min(spans) as f64;
    let at = |span: usize, t: f64| {
        let mut d: Vec<[f64; 2]> = (span..span + 4).map(|i| [i as f64, ys[i]]).collect();
        for r in 1..4 {
            for j in (r..4).rev() {
                let (low, high) = (knot(span + j), knot(span + j + 4 - r));
                let share = (t - low) / (high - low);
                let ([x0, y0], [x1, y1]) = (d[j - 1], d[j]);
                d[j] = [(1.0 - share) * x0 + share * x1, (1.0 - share) * y0 + share * y1];
            }
        }
        d[3]
    };
    let steps = 20_000;
    let mut area = 0.0;
    for span in 0..spans {
        let place = |i: f64| at(span, span as f64 + i / f64::from(steps));
        for i in 0..steps {
            let i = f64::from(i);
            area += place(i + 0.5)[1].max(0.0) * (place(i + 1.0)[0] - place(i)[0]);
        }
    }
    area
}

/// A plate from y = -3 up to a wavy side is joined to a box whose face on y = 0 runs along that
/// side. The first try leaves a solid open, and the one the other way round came out closed
/// without some of the plate's crests past the box: 0.378 mm³ of the first part, and of the second
/// all of its crest, 0.0012 mm³ and under a thousandth high. A join holds all of both, or it is
/// refused. The union is the box and 2 mm of the area of the crests.
#[test]
fn a_join_the_other_way_round_does_not_leave_out_the_crests_of_a_wave() {
    let long = [
        0.0,
        0.0,
        0.0,
        -0.0007915225378389997,
        -0.0005248312416434496,
        0.00045876426009175674,
        0.0,
        0.01147934181233648,
        0.17860815980529568,
        0.0,
        -0.0038717465912892607,
        -0.0014410469806884626,
        0.002974339262460113,
        0.6030849771986889,
    ];
    let short = [0.0, 0.0, 0.0, 0.00022494608905180172, 0.0005870418324132369, 0.0, -0.06939300344554211, 0.0];
    for (ys, crests) in [(&long[..], 1.130_453_1), (&short[..], 0.001_211_6)] {
        let (spans, end) = (ys.len() - 3, (ys.len() - 1) as f64);
        let above = 2.0 * area_of_the_crests(ys);
        assert!((above - crests).abs() < 1e-6, "{above}");
        let points: Vec<[f64; 2]> = ys.iter().enumerate().map(|(i, &y)| [i as f64, y]).collect();
        let knots: Vec<usize> = [0; 3].into_iter().chain(0..=spans).chain([spans; 3]).collect();
        let mut s = crate::session();
        for (command, params) in [
            ("sketch.create", json!({"plane": "XY"})),
            ("sketch.spline.control_knots", json!({"points": points, "degree": 3, "knots": knots})),
            ("sketch.line", json!({"points": [[0, ys[0]], [0, -3], [end, -3], [end, ys[ys.len() - 1]]]})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"distance": 2, "body_name": "Plate"})),
            ("solid.box", json!({"corner": [-1, -5, -1], "length": end + 2.0, "width": 5, "height": 4, "operation": "new", "body_name": "Box"})),
        ] {
            s.execute(command, &params).unwrap();
        }
        let joined = s.execute("solid.combine", &json!({"target": "Plate", "tools": ["Box"], "operation": "join"}));
        if joined.is_ok() {
            let (got, want) = (volume(&s, "Plate"), 20.0 * (end + 2.0) + above);
            assert!((got - want).abs() < 1e-5, "{got} expected {want}");
        }
    }
}

/// #36480: contacts one reading cannot settle. Closed forms: over `[-10, 10]` with knots at -0.05
/// and 0.05 and only the end heights not 0, the side is `((|x| - 0.05) / 9.95)^3` times that end's
/// height beyond the flat piece, 9.95 / 4 of area on each side; `a (x / 20)^4` over `[-20, 20]`
/// has the area `8 a`.
/// - A side that goes through the face with a short flat piece on the way was refused when that
///   piece was read as coincident.
/// - A true fourth-order touch on a large plate builds only when it is read as coincident, which
///   0.69.0 always did: the combine is tried again with the other reading.
#[test]
fn a_spline_side_combines_whichever_way_its_contact_reads() {
    let near = |got: f64, want: f64, what: &str| assert!((got - want).abs() < 1e-6 * want, "{what}: {got} expected {want}");

    let knots = [-10.0, -10.0, -10.0, -10.0, -0.05, 0.05, 10.0, 10.0, 10.0, 10.0];
    let quarter = 9.95 / 4.0;
    for (ends, above, below) in [([1.0, -1.0], quarter, quarter), ([-1.0, 1.0], quarter, quarter), ([-1.0, -1.0], 0.0, 2.0 * quarter)] {
        // the control points stand over the means of three knots in a row
        let points: Vec<[f64; 2]> =
            [ends[0], 0.0, 0.0, 0.0, 0.0, ends[1]].iter().enumerate().map(|(i, &y)| [knots[i + 1..i + 4].iter().sum::<f64>() / 3.0, y]).collect();
        // (turned, a crossing is refused by every version so far)
        for turned in [false, true].into_iter().take(if ends[0] == ends[1] { 2 } else { 1 }) {
            let what = format!("ends {ends:?}, turned {turned}");
            let run = |op| spline_plate_and_box(&points, 3, &knots, 15.0, 10.0, false, turned, op);
            near(run("cut"), (300.0 - above) * 10.0, &what);
            near(run("intersect"), below * 10.0, &what);
            near(run("box minus plate"), 22.0 * 15.0 * 12.0 - below * 10.0, &what);
        }
    }

    let knots = [-20.0, -20.0, -20.0, -20.0, -20.0, 20.0, 20.0, 20.0, 20.0, 20.0];
    for (a, height, turned, op, want) in [
        (-1.85, 20.0, true, "intersect", 8.0 * 1.85 * 20.0),
        (-10.4, 20.0, false, "intersect", 8.0 * 10.4 * 20.0),
        (0.774, 1.0, false, "cut", 1200.0 - 8.0 * 0.774),
    ] {
        let points: Vec<[f64; 2]> = [a, -a, a, -a, a].iter().zip(-2..).map(|(&y, i)| [10.0 * f64::from(i), y]).collect();
        near(spline_plate_and_box(&points, 4, &knots, 30.0, height, false, turned, op), want, &format!("{op} {a}"));
    }
}

/// The volume left of a cylinder of radius 304.8 along X from x = 0 to 260 after cutting a prism
/// on `plane` with the corners `quad`, its extrusion `extrude`.
fn cut_cylinder_volume(plane: Value, quad: [[f64; 2]; 4], extrude: Value) -> f64 {
    let mut s = crate::session();
    s.execute("solid.cylinder", &json!({"base": [0, 0, 0], "axis": "X", "radius": 304.8, "height": 260, "body_name": "Rod"})).unwrap();
    s.execute("sketch.create", &plane).unwrap();
    for i in 0..4 {
        s.execute("sketch.line", &json!({"points": [quad[i], quad[(i + 1) % 4]]})).unwrap();
    }
    s.execute("sketch.finish", &json!({})).unwrap();
    s.execute("solid.extrude", &extrude).unwrap();
    volume(&s, "Rod")
}

/// The area under the circle of radius 304.8 and above the height `h`, from y = 0 to `y`:
/// the integral of √(R² − y²) − h, which is (y √(R² − y²) + R² asin(y / R)) / 2 − h y.
fn under_the_circle(y: f64, h: f64) -> f64 {
    let r = 304.8_f64;
    0.5 * (y * (r * r - y * y).sqrt() + r * r * (y / r).det_asin()) - h * y
}

/// #36448: flat walls leaning `d` over their 110 mm along the cylinder's axis cut it in ellipses
/// about 33528 / d mm long, past 10⁹ mm for d below 3.3·10⁻⁵, and the cut was refused.
///
/// The prism runs from z = 250 to 350 over x = 75..185 and y from −130 to −100, both walls moved
/// by −s with s = d (x − 75) / 110. With f(y) = √(R² − y²) − 250 and G its integral from 0, the
/// section at x removes A(s) = G(130 + s) − G(100 + s), and A'(0) = f(130) − f(100). The mean of
/// A over s from 0 to d is A(0) + A'(0) d / 2 to within d² / 40, so what is left is
/// π R² · 260 − 110 A(0) + 55 d (√(R² − 100²) − √(R² − 130²)).
#[test]
fn a_cut_by_walls_leaning_a_hair_against_a_cylinder_s_axis_builds() {
    let r = 304.8_f64;
    let straight = std::f64::consts::PI * r * r * 260.0 - 110.0 * (under_the_circle(130.0, 250.0) - under_the_circle(100.0, 250.0));
    let slope = (r * r - 100.0 * 100.0).sqrt() - (r * r - 130.0 * 130.0).sqrt();
    for d in [0.0, 0.000_002, 0.000_024, 0.001] {
        let got = cut_cylinder_volume(
            json!({"plane": "XY", "offset": 350}),
            [[75.0, -130.0], [185.0, -130.0 - d], [185.0, -100.0 - d], [75.0, -100.0]],
            json!({"distance": "-100", "operation": "cut"}),
        );
        let want = straight + 55.0 * d * slope;
        assert!((got - want).abs() < 0.005, "d = {d}: {got} expected {want}");
    }
}

/// #36448 in the other plane: the prism's floor leans, z = 250 + t with t = d (x − 75) / 110, and
/// its walls at y = −150 and −200 run along the axis. The floor at height h meets the cylinder at
/// |y| = Y = √(R² − h²), so the section removes B(h) = G(Y) − G(150) with G the integral of
/// √(R² − y²) − h from 0, and dB/dh = −(Y − 150). What is left is
/// π R² · 260 − 110 B(250) + 55 d (Y − 150), Y at h = 250.
#[test]
fn a_cut_by_a_floor_leaning_a_hair_against_a_cylinder_s_axis_builds() {
    let r = 304.8_f64;
    let edge = (r * r - 250.0 * 250.0).sqrt();
    let straight = std::f64::consts::PI * r * r * 260.0 - 110.0 * (under_the_circle(edge, 250.0) - under_the_circle(150.0, 250.0));
    for d in [0.0, 0.000_024, 0.001] {
        // the sketch's x is X and its y is Z, and it extrudes toward −Y
        let got = cut_cylinder_volume(
            json!({"plane": {"origin": [0, -150, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}),
            [[75.0, 250.0], [185.0, 250.0 + d], [185.0, 350.0], [75.0, 350.0]],
            json!({"distance": 50, "operation": "cut"}),
        );
        let want = straight + 55.0 * d * (edge - 150.0);
        assert!((got - want).abs() < 0.005, "d = {d}: {got} expected {want}");
    }
}

/// #32271: a ball tilted about (1, 1, 0) is cut out of a block that has a corner line parallel to
/// z a hair beside the ball's centre. The circle each side of the block cuts from the ball starts
/// a new arc at its highest point, which lies that hair from the corner: the arc's first piece is
/// about 1e-8 of the ball's round, and where it starts at the rim of the ball's trimmed face it
/// was laid along that rim, a kink the check refused. The block loses the part of the ball with
/// x > h and y > k: pi r^3 / 3 - (h + k) pi r^2 / 2 + 2 r h k, less terms in h^3 and k^3 under
/// 1e-10 mm^3.
#[test]
fn a_tilted_ball_is_cut_out_of_a_block_with_a_corner_beside_its_centre() {
    for (r, h, k, tilt) in [(20.0_f64, 0.00006_f64, -0.0000015_f64, 45), (50.0, -0.00006, -0.0000025, 30), (100.0, 0.0003, -0.0000025, 45)] {
        let case = format!("r = {r}, h = {h}, k = {k}, tilt {tilt}");
        let mut s = crate::session();
        for (command, params) in [
            ("solid.sphere", json!({"center": [0, 0, 0], "radius": r, "operation": "new", "body_name": "Ball"})),
            ("solid.move", json!({"bodies": ["Ball"], "origin": [0, 0, 0], "axis": [1, 1, 0], "angle": tilt})),
            (
                "solid.box",
                json!({"corner": [h, k, -2.0 * r], "length": 2.0 * r, "width": 2.0 * r, "height": 4.0 * r, "operation": "new", "body_name": "Block"}),
            ),
            ("solid.combine", json!({"target": "Block", "tools": ["Ball"], "operation": "cut"})),
        ] {
            s.execute(command, &params).unwrap_or_else(|e| panic!("{case}: {command}: {e}"));
        }
        let state = s.model.state();
        assert_eq!(state.bodies.len(), 1, "{case}");
        let body = &state.bodies[0].body;
        assert!(body.validity().is_empty(), "{case}: {:?}", body.validity());
        // The block's six sides, and the ball's part in two pieces that meet at the ball's seam, as
        // with a corner 3 mm from its centre.
        assert_eq!(body.face_count(), 8, "{case}");
        let pi = std::f64::consts::PI;
        let r3 = r * r * r;
        let want = 16.0 * r3 - (pi * r3 / 3.0 - (h + k) * pi * r * r / 2.0 + 2.0 * r * h * k);
        let got = volume(&s, "Block");
        assert!((got - want).abs() < 1e-9 * want, "{case}: {got} expected {want}");
    }
}

/// #37283: two balls of radius 6 at the origin, A turned about Z, Y and Z again, each with the
/// quarter a tall box takes beyond its corner on the Z axis cut away, then joined. A box turned
/// `q` degrees takes the longitudes `q..q + 90`, so the join lacks only the longitudes both
/// cuts take, `w` degrees of them: a wedge of the ball whose volume is `w / 360` of it.
/// - quarters at 60 and 160 degrees: 60..150 and 160..250 do not meet, so the whole ball,
///   4/3 pi 6^3 = 288 pi = 904.778684.
/// - quarters at 45 and 120 degrees: 45..135 and 120..210 share 15 degrees, so
///   288 pi (1 - 15 / 360) = 276 pi = 867.079572.
/// - quarters at 75 and 160 degrees: 75..165 and 160..250 share 5 degrees, so
///   288 pi (1 - 5 / 360) = 284 pi = 892.212314. These two build with the latitude taken from the
///   height alone away from the poles.
/// - quarters at 60 and 160, and 45 and 135 degrees, with other turns: the whole ball. These two
///   build at the second try, with every latitude from the distance to the axis.
#[test]
fn turned_balls_cut_through_their_poles_join() {
    for (turns, quarters, want) in [
        ([90, 90, 40], [60, 160], 288.0),
        ([210, 90, 200], [45, 120], 276.0),
        ([300, 90, 150], [75, 160], 284.0),
        ([300, 30, 150], [75, 160], 284.0),
        ([240, 90, 150], [60, 160], 288.0),
        ([300, 50, 200], [45, 135], 288.0),
    ] {
        let want = want * std::f64::consts::PI;
        let mut s = crate::session();
        let mut run = |command: &str, params: Value| {
            s.execute(command, &params).unwrap_or_else(|e| panic!("{turns:?} {command}: {e}"));
        };
        for name in ["A", "B"] {
            run("solid.sphere", json!({"center": [0, 0, 0], "radius": 6, "operation": "new", "body_name": name}));
        }
        for (axis, angle) in [[0, 0, 1], [0, 1, 0], [0, 0, 1]].into_iter().zip(turns) {
            run("solid.move", json!({"bodies": ["A"], "axis": axis, "origin": [0, 0, 0], "angle": format!("{angle} deg")}));
        }
        for ((body, tool), angle) in [("A", "QA"), ("B", "QB")].into_iter().zip(quarters) {
            run("solid.box", json!({"corner": [0, 0, -40], "length": 60, "width": 60, "height": 80, "operation": "new", "body_name": tool}));
            run("solid.move", json!({"bodies": [tool], "axis": [0, 0, 1], "origin": [0, 0, 0], "angle": format!("{angle} deg")}));
            run("solid.combine", json!({"target": body, "tools": [tool], "operation": "cut"}));
        }
        run("solid.combine", json!({"target": "A", "tools": ["B"], "operation": "join"}));
        let state = s.model.state();
        assert_eq!(state.bodies.len(), 1, "{turns:?}");
        for b in &state.bodies {
            assert!(b.body.validity().is_empty(), "{turns:?}: {:?}", b.body.validity());
        }
        let got = volume(&s, "A");
        assert!((got - want).abs() < 1e-6 * want, "{turns:?}: {got} expected {want}");
    }
}

/// #37283: two balls of radius 120 at the origin, each turned from its own half circle and with a
/// wedge of longitudes taken off by a prism along Z, then joined. A is turned about X and loses
/// 270..360 degrees, B is turned about Z and loses 210..276.46618394499177, so the join lacks the
/// longitudes both lose, 270..276.46618394499177: it is 4/3 pi 120^3 (1 - 6.46618394499177 / 360) =
/// 7108219.1316. With the latitude taken from the height alone the join passed every check and had
/// no positive volume; with every latitude from the distance to the axis it is right.
#[test]
fn a_ball_join_that_comes_out_without_a_volume_is_done_the_other_way() {
    let (r, lost) = (120.0_f64, 6.466_183_944_991_77);
    let mut s = crate::session();
    let mut run = |command: &str, params: Value| {
        s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"));
    };
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let b_x = [-0.536_923_575_407_261_2, -0.843_630_887_397_968_1, 0.0];
    for (name, x_dir, y_dir, axis, from, wide) in
        [("A", [0.0, half, -half], [1.0, 0.0, 0.0], "X", 270.0, 90.0), ("B", b_x, [0.0, 0.0, 1.0], "Z", 210.0, 60.0 + lost)]
    {
        run("sketch.create", json!({"name": format!("P{name}"), "plane": {"origin": [0, 0, 0], "x_dir": x_dir, "y_dir": y_dir}}));
        run("sketch.arc.three_point", json!({"start": [0, -r], "end": [0, r], "through": [r, 0]}));
        run("sketch.line", json!({"points": [[0, r], [0, -r]], "infer": false}));
        run("sketch.finish", json!({}));
        run("solid.revolve", json!({"sketch": format!("P{name}"), "axis": axis, "angle": "360 deg", "operation": "new", "body_name": name}));
        let mut points = vec![[0.0, 0.0]];
        points.extend((0..=2).map(|k| {
            let a = (from + wide * f64::from(k) / 2.0_f64).to_radians();
            [1200.0 * cad_geom::det::cos(a), 1200.0 * cad_geom::det::sin(a)]
        }));
        points.push([0.0, 0.0]);
        run("sketch.create", json!({"name": format!("W{name}"), "plane": {"origin": [0, 0, -600], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
        run("sketch.line", json!({"points": points, "infer": false}));
        run("sketch.finish", json!({}));
        run("solid.extrude", json!({"sketch": format!("W{name}"), "distance": 1600, "operation": "cut", "targets": [name]}));
    }
    run("solid.combine", json!({"target": "A", "tools": ["B"], "operation": "join"}));
    let state = s.model.state();
    assert_eq!(state.bodies.len(), 1);
    assert!(state.bodies[0].body.validity().is_empty(), "{:?}", state.bodies[0].body.validity());
    let want = 4.0 / 3.0 * std::f64::consts::PI * (r * r * r) * (1.0 - lost / 360.0);
    let got = volume(&s, "A");
    assert!((got - want).abs() < 1e-6 * want, "{got} expected {want}");
}

/// Two balls with one centre, the first turned about z, y and z, a quarter cut out of each along z.
/// Growing one ball's face over the other reaches a pole. The first three joins build only with the
/// pole kept off the merged face (#38337); the others only with the pole on it (#35230), and were
/// refused, each with another message. The volume is the ball's, 4/3 pi r^3, less the part of the
/// turn both cuts take: 0, 40, 45 and 50 degrees of 360.
#[test]
fn ball_parts_whose_growth_reaches_a_pole_still_join() {
    for (radius, [a, b, c], cuts, [into, other], both) in [
        (6.0, [120, 30, 40], [45, 135], ["A", "B"], 0.0),
        (6.0, [220, 200, 290], [130, 180], ["A", "B"], 40.0),
        (10.876, [180, 90, 45], [135, 90], ["A", "B"], 45.0),
        (6.0, [30, 50, 0], [0, 100], ["A", "B"], 0.0),
        (6.0, [180, 90, 40], [0, 120], ["B", "A"], 0.0),
        (6.0, [90, 50, 200], [60, 100], ["B", "A"], 50.0),
        (6.0, [120, 50, 150], [45, 160], ["B", "A"], 0.0),
        (6.0, [180, 30, 150], [60, 160], ["B", "A"], 0.0),
    ] {
        let want = 4.0 / 3.0 * std::f64::consts::PI * radius * radius * radius * (1.0 - both / 360.0);
        let mut s = crate::session();
        let mut run = |command: &str, params: Value| {
            s.execute(command, &params).unwrap_or_else(|e| panic!("{a} {b} {c}, {cuts:?}: {command}: {e}"));
        };
        for name in ["A", "B"] {
            run("solid.sphere", json!({"center": [0, 0, 0], "radius": radius, "operation": "new", "body_name": name}));
        }
        for (axis, angle) in [([0, 0, 1], a), ([0, 1, 0], b), ([0, 0, 1], c)] {
            run("solid.move", json!({"bodies": ["A"], "axis": axis, "origin": [0, 0, 0], "angle": format!("{angle} deg")}));
        }
        for (body, tool, angle) in [("A", "QA", cuts[0]), ("B", "QB", cuts[1])] {
            run("solid.box", json!({"corner": [0, 0, -40], "length": 60, "width": 60, "height": 80, "operation": "new", "body_name": tool}));
            run("solid.move", json!({"bodies": [tool], "axis": [0, 0, 1], "origin": [0, 0, 0], "angle": format!("{angle} deg")}));
            run("solid.combine", json!({"target": body, "tools": [tool], "operation": "cut"}));
        }
        run("solid.combine", json!({"target": into, "tools": [other], "operation": "join"}));
        let state = s.model.state();
        assert_eq!(state.bodies.len(), 1, "{a} {b} {c}, {cuts:?}");
        let volume = solidcraft_kernel::measure(&state.bodies[0].body).unwrap().volume;
        assert!((volume - want).abs() < 1e-6 * want, "{a} {b} {c}, {cuts:?}: {volume}, not {want}");
    }
}

/// The joins of #38360: balls of one size and centre, turned against each other, each with a
/// wedge cut out through the poles, the wedges with nothing in common, so together they are the
/// whole ball, 4/3 pi r^3. The joined body passed every check and held almost nothing (1e-8 mm3).
/// A join can't hold less than its largest piece, so it is the whole ball, or it is refused. The
/// two of two pieces build since #38250; the one of three may still be refused.
#[test]
fn joined_ball_pieces_hold_the_whole_ball_or_are_refused() {
    for (case, script, r, builds) in [
        ("two pieces", include_str!("../../../../examples/regressions/ball_pieces_join_1.json"), 120.0_f64, true),
        ("two pieces turned otherwise", include_str!("../../../../examples/regressions/ball_pieces_join_2.json"), 120.0, true),
        ("three pieces", include_str!("../../../../examples/regressions/ball_pieces_join_3.json"), 6.0, false),
    ] {
        let script: Value = serde_json::from_str(script).unwrap();
        let (join, pieces) = script["commands"].as_array().unwrap().split_last().unwrap();
        let mut s = crate::session();
        for c in pieces {
            s.execute(c["command"].as_str().unwrap(), &c["params"]).unwrap_or_else(|e| panic!("{case}: {e}"));
        }
        if let Err(e) = s.execute(join["command"].as_str().unwrap(), &join["params"]) {
            assert!(!builds, "{case}: refused: {e}");
            println!("{case}: refused: {e}");
            continue;
        }
        let state = s.model.state();
        assert_eq!(state.bodies.len(), 1, "{case}");
        let want = 4.0 / 3.0 * std::f64::consts::PI * (r * r * r);
        let got = volume(&s, "A");
        assert!((got - want).abs() < 1e-6 * want, "{case}: {got} expected {want}");
    }
}

/// Two balls of radius 40 on one centre, turned against each other, each less a wedge between two
/// planes through Z, joined: the ball less what the two wedges have in common, an angle `w` of it,
/// `2/3 r^3 (2 pi - w)`. In the first the wedges have nothing in common; in the second the first
/// wedge ends 2.12 round and the other begins at a quarter turn. A piece's outline between its two
/// poles was put on the ball so that it turned the wrong way, and both joins were refused ("edge
/// endpoints within face domain") until #42891.
#[test]
fn joined_ball_pieces_whose_outlines_run_between_the_poles() {
    let (r, pi) = (40.0_f64, std::f64::consts::PI);
    let piece = |name: &str, axis: [f64; 3], x_dir: [f64; 3], from: f64, turn: f64| {
        let far: Vec<[f64; 2]> = (0..4)
            .map(|k| {
                let (sin, cos) = (from + turn * f64::from(k) / 3.0).det_sin_cos();
                [10.0 * r * cos, 10.0 * r * sin]
            })
            .collect();
        let points: Vec<[f64; 2]> = std::iter::once([0.0, 0.0]).chain(far).chain([[0.0, 0.0]]).collect();
        let (half, wedge) = (format!("P{name}"), format!("W{name}"));
        [
            ("sketch.create", json!({"name": half, "plane": {"origin": [0, 0, 0], "x_dir": x_dir, "y_dir": axis}})),
            ("sketch.arc.three_point", json!({"start": [0, -r], "end": [0, r], "through": [r, 0]})),
            ("sketch.line", json!({"points": [[0, r], [0, -r]], "infer": false})),
            ("sketch.finish", json!({})),
            (
                "solid.revolve",
                json!({"sketch": half, "axis": {"origin": [0, 0, 0], "dir": axis}, "angle": "360 deg", "operation": "new", "body_name": name}),
            ),
            ("sketch.create", json!({"name": wedge, "plane": {"origin": [0, 0, -5.0 * r], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}})),
            ("sketch.line", json!({"points": points, "infer": false})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"sketch": wedge, "distance": 12.0 * r, "operation": "cut", "targets": [name]})),
        ]
    };
    let upright = [0.0, 0.0, 1.0];
    for (case, a, b, common) in [
        (
            "nothing in common",
            piece("A", upright, [0.5269143652613679, -0.8499183794231124, 0.0], 3.5556777209626493, 2.5504692118657735),
            piece("B", [0.0, 0.6, 0.8], [0.5139462985906663, 0.6862578883958788, -0.5146934162969091], pi / 2.0, pi / 3.0),
            0.0,
        ),
        (
            "wedges that overlap",
            piece("A", upright, [0.4848226239535749, -0.8746124989403995, 0.0], 0.0, 2.1203443646676083),
            piece("B", [0.6, 0.0, 0.8], [-0.6797915707841364, 0.5272028491998426, 0.5098436780881024], pi / 2.0, pi / 3.0),
            2.1203443646676083 - pi / 2.0,
        ),
    ] {
        let mut s = crate::session();
        let join = ("solid.combine", json!({"target": "A", "tools": ["B"], "operation": "join"}));
        for (command, params) in a.into_iter().chain(b).chain([join]) {
            s.execute(command, &params).unwrap_or_else(|e| panic!("{case}: {command}: {e}"));
        }
        assert_eq!(s.model.state().bodies.len(), 1, "{case}");
        let want = 2.0 / 3.0 * (r * r * r) * (2.0 * pi - common);
        let got = volume(&s, "A");
        assert!((got - want).abs() < 1e-6 * want, "{case}: {got} expected {want}");
    }
}

/// Joins that hold exactly their largest piece, or all of them, stay joins: a ball inside a
/// block (the block, 40^3) and inside a larger ball (4/3 pi 10^3), and a half ball standing on a
/// block's top (40^3 + 2/3 pi 10^3).
#[test]
fn a_ball_inside_or_on_another_piece_joins() {
    let ball = |r: f64| 4.0 / 3.0 * std::f64::consts::PI * (r * r * r);
    let block = json!({"corner": [-20, -20, -20], "length": 40, "width": 40, "height": 40, "operation": "new", "body_name": "A"});
    let sphere = |r: f64, z: f64, name: &str| json!({"center": [0, 0, z], "radius": r, "operation": "new", "body_name": name});
    for (case, target, tool, half, want) in [
        ("inside a block", ("solid.box", block.clone()), sphere(5.0, 0.0, "B"), false, 64000.0),
        ("inside a ball", ("solid.sphere", sphere(10.0, 0.0, "A")), sphere(5.0, 0.0, "B"), false, ball(10.0)),
        ("standing on a block", ("solid.box", block), sphere(10.0, 20.0, "B"), true, 64000.0 + ball(10.0) / 2.0),
    ] {
        let mut s = crate::session();
        let mut run = |command: &str, params: Value| {
            s.execute(command, &params).unwrap_or_else(|e| panic!("{case}: {command}: {e}"));
        };
        run(target.0, target.1);
        run("solid.sphere", tool);
        if half {
            run("solid.box", json!({"corner": [-15, -15, 5], "length": 30, "width": 30, "height": 15, "operation": "new", "body_name": "C"}));
            run("solid.combine", json!({"target": "B", "tools": ["C"], "operation": "cut"}));
        }
        run("solid.combine", json!({"target": "A", "tools": ["B"], "operation": "join"}));
        assert_eq!(s.model.state().bodies.len(), 1, "{case}");
        let got = volume(&s, "A");
        assert!((got - want).abs() < 1e-6 * want, "{case}: {got} expected {want}");
    }
}

/// Opens the STEP text `file`, cuts the cylinder of radius `r` along `y` through (`x`, 5) and returns
/// the volume of the one body left, and whether it is valid.
fn imported_wall_drilled(name: &str, file: &str, x: f64, r: f64) -> (f64, bool) {
    let path = std::env::temp_dir().join(format!("solidcraft-{name}-{}.step", std::process::id()));
    std::fs::write(&path, file).unwrap();
    let mut s = crate::session();
    let opened = s.execute("doc.open", &json!({"path": path.to_string_lossy()}));
    std::fs::remove_file(&path).unwrap();
    opened.unwrap();
    s.execute("solid.cylinder", &json!({"base": [x, -5, 5], "axis": [0, 1, 0], "radius": r, "height": 50, "operation": "cut"})).unwrap();
    let state = s.model.state();
    assert_eq!(state.bodies.len(), 1);
    let body = &state.bodies[0].body;
    (solidcraft_kernel::measure(body).unwrap().volume, body.validity().is_empty())
}

/// #37162: a wall imported as a cubic with two triple knots 2e-9 apart, and a hole across that
/// place. The hole's rim turned a corner at each of the two, with a span too short to be a curve
/// between them, and was refused. The wall is the same cubic without the extra knots: the part has
/// 870.7 mm² under it, 10 mm thick, and the 4 mm hole takes the integral of its chord times the
/// wall's height, 255.252736 mm³.
#[test]
fn a_hole_across_two_knots_a_hair_apart_in_an_imported_wall_is_cut() {
    let wall = include_str!("../../../../examples/regressions/spline_wall_two_breaks_a_hair_apart.step");
    let (volume, valid) = imported_wall_drilled("two-breaks", wall, 20.0, 2.0);
    assert!(valid);
    assert!((volume - (8707.0 - 255.252736)).abs() < 1e-5, "{volume}");
}

/// #37607: the level faces of a slot run along the wall across both knot lines, where their edges
/// were the wall's own isocurve, with a piece between the two knots too short to be a curve. The
/// slot 6 long at x = 17 takes 4 times the area under the wall from x = 17 to x = 23 (the integral
/// of the file's three cubic Bezier pieces) from the block's 8707 mm³. Everything above z = 5 is
/// half the block. The slot at x = 28, clear of the knots, takes 4 times the area from 28 to 34. The
/// flat above z = 4.703 from x = 29.647 on, clear of them too, takes 5.297 times the area from there
/// to the block's end at x = 40, 228.41596473268794 mm².
#[test]
fn a_slot_or_flat_cut_along_two_knots_a_hair_apart_is_cut() {
    let wall = include_str!("../../../../examples/regressions/spline_wall_two_breaks_a_hair_apart.step");
    for (corner, size, want) in [
        ([17.0, -5.0, 3.0], [6, 50, 4], 8217.327126182356),
        ([-5.0, -5.0, 5.0], [50, 50, 10], 4353.5),
        ([28.0, -5.0, 3.0], [6, 50, 4], 8169.182045258571),
        ([29.647, -5.0, 4.703], [60, 50, 10], 7497.080634810952),
    ] {
        let path = std::env::temp_dir().join(format!("solidcraft-two-breaks-slot-{}-{}.step", corner[0], std::process::id()));
        std::fs::write(&path, wall).unwrap();
        let mut s = crate::session();
        let opened = s.execute("doc.open", &json!({"path": path.to_string_lossy()}));
        std::fs::remove_file(&path).unwrap();
        opened.unwrap();
        let cut = json!({"corner": corner, "length": size[0], "width": size[1], "height": size[2], "operation": "cut"});
        s.execute("solid.box", &cut).unwrap();
        let state = s.model.state();
        assert_eq!(state.bodies.len(), 1);
        let body = &state.bodies[0].body;
        let volume = solidcraft_kernel::measure(body).unwrap().volume;
        assert!((volume - want).abs() < 1e-3, "{corner:?}: {volume} against {want}");
        assert!(body.validity().is_empty(), "{corner:?}: {:?}", body.validity());
    }
}

/// #37607: the slot at x = 17 with the block and its cutter turned 30 degrees about z, and the flat
/// above z = 4.703 with both turned 30 degrees about x. Turned, the numbers of the wall and of the
/// cutter's faces are rounded, and `main` refused both. The volumes are the unturned ones.
#[test]
fn a_slot_or_flat_along_two_knots_a_hair_apart_is_cut_in_a_turned_block() {
    let wall = include_str!("../../../../examples/regressions/spline_wall_two_breaks_a_hair_apart.step");
    let (sin, cos) = (0.5, 0.75_f64.sqrt());
    let about_z = |[x, y, z]: [f64; 3]| [x * cos - y * sin, x * sin + y * cos, z];
    let about_x = |[x, y, z]: [f64; 3]| [x, y * cos - z * sin, y * sin + z * cos];
    let cases: [(&str, &dyn Fn([f64; 3]) -> [f64; 3], [f64; 3], [f64; 3], f64); 2] = [
        ("slot, about z", &about_z, [17.0, -5.0, 3.0], [6.0, 50.0, 4.0], 8217.327126182356),
        ("flat, about x", &about_x, [29.647, -5.0, 4.703], [60.0, 50.0, 10.0], 7497.080634810952),
    ];
    for (case, turn, corner, [length, width, height], want) in cases {
        // Each point and direction of the file stands on a line of its own.
        let turned: String = wall
            .lines()
            .map(|line| {
                let numbers = (line.contains("CARTESIAN_POINT(") || line.contains("DIRECTION("))
                    .then(|| line.split_once(",(").and_then(|(head, rest)| Some((head, rest.strip_suffix("));")?))))
                    .flatten();
                let Some((head, numbers)) = numbers else { return format!("{line}\n") };
                let at: Vec<f64> = numbers.split(',').map(|n| n.trim().parse().unwrap()).collect();
                let [x, y, z] = turn([at[0], at[1], at[2]]);
                format!("{head},({x:.17},{y:.17},{z:.17}));\n")
            })
            .collect();
        assert_ne!(turned, wall, "{case}");
        let path = std::env::temp_dir().join(format!("solidcraft-two-breaks-turned-{}-{}.step", corner[0], std::process::id()));
        std::fs::write(&path, turned).unwrap();
        let mut s = crate::session();
        let opened = s.execute("doc.open", &json!({"path": path.to_string_lossy()}));
        std::fs::remove_file(&path).unwrap();
        opened.unwrap();
        let mut run = |command: &str, params: Value| {
            s.execute(command, &params).unwrap_or_else(|e| panic!("{case}: {command}: {e}"));
        };
        let plane = json!({"origin": turn(corner), "x_dir": turn([1.0, 0.0, 0.0]), "y_dir": turn([0.0, 1.0, 0.0])});
        run("sketch.create", json!({"plane": plane, "name": "Cutter"}));
        run("sketch.line", json!({"points": [[0.0, 0.0], [length, 0.0], [length, width], [0.0, width]], "closed": true}));
        run("sketch.finish", json!({}));
        run("solid.extrude", json!({"sketch": "Cutter", "distance": height, "operation": "cut"}));
        let state = s.model.state();
        assert_eq!(state.bodies.len(), 1, "{case}");
        let body = &state.bodies[0].body;
        let volume = solidcraft_kernel::measure(body).unwrap().volume;
        assert!((volume - want).abs() < 1e-3, "{case}: {volume} against {want}");
        assert!(body.validity().is_empty(), "{case}: {:?}", body.validity());
    }
}

/// #37162: the same kind of wall with the strip between the two knots (8.3e-10 apart, 5.7e-7 mm) far
/// faster than the wall on either side of it. One corner in place of the two would be a kink of the
/// rim's trim there, which the check refuses, so the two stay and the hole is cut as before. The part
/// under the wall has 7989.561931 mm³; the hole of radius 1.097 at x = 17.254 leaves 7913.565900 mm³
/// (the integral of its chord times the wall's height).
#[test]
fn a_hole_across_two_knots_with_a_fast_strip_between_them_is_still_cut() {
    let wall = include_str!("../../../../examples/regressions/spline_wall_two_breaks_fast_strip.step");
    let (volume, _) = imported_wall_drilled("fast-strip", wall, 17.254, 1.097);
    assert!((volume - 7913.565900279562).abs() < 1e-4, "{volume}");
}

/// solidcore#3780: two parts of a ball of radius 6, their cuts apart, joined to the whole ball,
/// written to STEP and read back: 4/3 pi 6^3 = 288 pi = 904.778684 mm3 both times. The seam comes
/// back in two arcs, and the second had no place on the sphere's parameters.
#[test]
fn a_ball_joined_of_two_parts_comes_back_from_its_step_file() {
    let script: Value = serde_json::from_str(include_str!("../../../../examples/regressions/ball_joined_with_its_seam_in_two_arcs.json")).unwrap();
    let mut s = crate::session();
    for c in script["commands"].as_array().unwrap() {
        s.execute(c["command"].as_str().unwrap(), &c["params"]).unwrap();
    }
    let path = std::env::temp_dir().join(format!("solidcraft-ball-two-arcs-{}.step", std::process::id()));
    let file = json!({"path": path.to_string_lossy()});
    s.execute("file.export_step", &file).unwrap();
    let mut back = crate::session();
    let read = back.execute("file.insert_step", &file);
    std::fs::remove_file(&path).unwrap();
    read.unwrap();
    for (name, session) in [("joined", &s), ("read back", &back)] {
        let state = session.model.state();
        assert_eq!(state.bodies.len(), 1, "{name}");
        let body = &state.bodies[0].body;
        assert!(body.validity().is_empty(), "{name}: {:?}", body.validity());
        let volume = solidcraft_kernel::measure(body).unwrap().volume;
        assert!((volume - 288.0 * std::f64::consts::PI).abs() < 1e-6, "{name}: {volume}");
    }
}

/// #38714: a ball of radius 6 less a wedge of 150 degrees, joined to the same ball less a wedge of
/// 90 degrees elsewhere. The wedges do not overlap, so the join is the whole ball, 4/3 pi 6^3 =
/// 288 pi. It came out as a body without a volume, with no message: it is the ball or refused.
#[test]
fn a_join_of_two_ball_pieces_is_the_whole_ball_or_refused() {
    let script: Value = serde_json::from_str(include_str!("../../../../examples/regressions/ball_pieces_joined_without_a_volume.json")).unwrap();
    let (join, pieces) = script["commands"].as_array().unwrap().split_last().unwrap();
    let mut s = crate::session();
    for c in pieces {
        s.execute(c["command"].as_str().unwrap(), &c["params"]).unwrap();
    }
    assert!(s.model.results.iter().all(|r| r.error.is_none()));
    let ball = 288.0 * std::f64::consts::PI;
    for (name, part) in [("A", 210.0 / 360.0), ("B", 0.75)] {
        assert!((volume(&s, name) - ball * part).abs() < 1e-6 * ball, "{name}");
    }
    assert_eq!(join["command"], "solid.combine");
    let made = s.execute("solid.combine", &join["params"]);
    if made.is_err() || s.model.results.iter().any(|r| r.error.is_some()) {
        return;
    }
    let state = s.model.state();
    assert_eq!(state.bodies.len(), 1);
    let volume = solidcraft_kernel::measure(&state.bodies[0].body).map(|m| m.volume);
    assert!(volume.as_ref().is_ok_and(|v| (v - ball).abs() < 1e-6 * ball), "{volume:?}");
}

/// Two balls of radius 6 with one centre, the first turned about z, y and z, a quarter cut out of
/// each along z from the two angles given. The quarters do not overlap, so the join is the whole
/// ball, 288 pi. solidcore#3780: with the seam put in by the union stored as a curve of its own,
/// these were refused.
#[test]
fn ball_parts_joined_with_an_edge_through_the_seam_still_build() {
    for ([a, b, c], first, second) in [
        ([270, 50, 40], 0, 135),
        ([30, 90, 200], 0, 120),
        ([210, 30, 40], 0, 100),
        ([60, 30, 200], 0, 135),
        ([120, 50, 200], 0, 135),
        ([300, 30, 40], 0, 120),
        ([60, 30, 200], 0, 160),
        ([100, 90, 300], 90, 180),
    ] {
        let want = 288.0 * std::f64::consts::PI;
        let mut s = crate::session();
        let mut run = |command: &str, params: Value| {
            s.execute(command, &params).unwrap_or_else(|e| panic!("{a} {b} {c}, {first} {second}: {command}: {e}"));
        };
        for name in ["A", "B"] {
            run("solid.sphere", json!({"center": [0, 0, 0], "radius": 6, "operation": "new", "body_name": name}));
        }
        for (axis, angle) in [([0, 0, 1], a), ([0, 1, 0], b), ([0, 0, 1], c)] {
            run("solid.move", json!({"bodies": ["A"], "axis": axis, "origin": [0, 0, 0], "angle": format!("{angle} deg")}));
        }
        for (body, tool, angle) in [("A", "QA", first), ("B", "QB", second)] {
            run("solid.box", json!({"corner": [0, 0, -40], "length": 60, "width": 60, "height": 80, "operation": "new", "body_name": tool}));
            run("solid.move", json!({"bodies": [tool], "axis": [0, 0, 1], "origin": [0, 0, 0], "angle": format!("{angle} deg")}));
            run("solid.combine", json!({"target": body, "tools": [tool], "operation": "cut"}));
        }
        run("solid.combine", json!({"target": "A", "tools": ["B"], "operation": "join"}));
        let state = s.model.state();
        assert_eq!(state.bodies.len(), 1);
        assert!(state.bodies[0].body.validity().is_empty(), "{a} {b} {c}, {first} {second}: {:?}", state.bodies[0].body.validity());
        let got = volume(&s, "A");
        assert!((got - want).abs() < 1e-6 * want, "{a} {b} {c}, {first} {second}: {got} expected {want}");
    }
}

/// #29866: a block that leans over a cone's tip and takes 1e-5 to 2e-5 mm of it, at 17 and at 20
/// degrees. The section is an ellipse with one side nearer the apex. Read with the reach of a
/// section square to the axis, that side was taken onto the apex, and both were refused ("relating
/// the operands' entities failed", "too large U Dir gap"). The tip itself is below the volumes'
/// rounding: the cut leaves the cone's `pi / 3 r^2 h`, the join adds the block's.
#[test]
fn a_block_leaning_over_a_cone_s_tip_cuts_and_joins() {
    let shallow = json!([
        [-0.2, 0.04532137519518839],
        [0.8, 0.35465762480481167],
        [0.8, 0.6546576248048117],
        [-0.2, 0.6546576248048117],
        [-0.2, 0.04532137519518839]
    ]);
    let steep = json!([
        [-2.45, -0.507644930342912],
        [2.45, 1.3034411572530422],
        [2.45, 3.753441157253042],
        [-2.45, 3.753441157253042],
        [-2.45, -0.507644930342912]
    ]);
    // (the block's outline and depth, the area of the outline, the cone's base, radius and height)
    let (shallow_area, steep_area) = ((0.6093362496048116 + 0.3) / 2.0, 4.9 * (4.261086087595954 + 2.45) / 2.0);
    for (outline, depth, area, base, r, h) in
        [(shallow, 1.0, shallow_area, [0.3, 0.0, 0.5], 0.4, 0.2), (steep, 4.9, steep_area, [0.0, 0.0, 2.45], 0.15, 0.39791462713267234)]
    {
        let cone = std::f64::consts::PI / 3.0 * r * r * h;
        for (op, want) in [("cut", cone), ("join", cone + area * depth)] {
            let mut s = crate::session();
            let mut run = |name: &str, params: Value| {
                if let Err(e) = s.execute(name, &params) {
                    panic!("{op}, radius {r}: {name}: {e}");
                }
            };
            run("solid.cone", json!({"base": base, "radius": r, "top_radius": 0, "height": h, "axis": "Y", "operation": "new", "body_name": "C"}));
            run("sketch.create", json!({"plane": "XY", "name": "S"}));
            run("sketch.line", json!({"points": outline}));
            run("sketch.finish", json!({}));
            run("solid.extrude", json!({"sketch": "S", "distance": depth, "operation": "new", "body_name": "B"}));
            run("solid.combine", json!({"operation": op, "target": "C", "tools": ["B"]}));
            // (joined at so small a tip, the cone and the block can stay two bodies)
            let mut got = 0.0;
            for body in s.model.state().bodies.iter().map(|b| &b.body) {
                assert!(body.validity().is_empty(), "{op}, radius {r}: {:?}", body.validity());
                got += solidcraft_kernel::measure(body).unwrap().volume;
            }
            assert!((got - want).abs() < 1e-9 * want.max(1.0), "{op}, radius {r}: {got} expected {want}");
        }
    }
}

/// #36830: two imported walls crossing where each has two triple knots a hair apart, the tool's pair
/// 3e-6 mm beside the part's. A trace that has turned on the part's lines has to turn on both of the
/// tool's: with those passed over, the strip between them was lost and the cut was refused. What is
/// cut off and what is left add up to the part, 8707 mm³.
#[test]
fn two_imported_walls_crossing_where_both_have_two_knots_a_hair_apart_are_cut() {
    let dir = std::env::temp_dir().join(format!("sc-walls-crossing-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (part, tool) = (dir.join("part.step"), dir.join("tool.step"));
    let text = include_str!("../../../../examples/regressions/spline_walls_crossing_at_their_breaks_part.step");
    std::fs::write(&part, text).unwrap();
    let text = include_str!("../../../../examples/regressions/spline_walls_crossing_at_their_breaks_tool.step");
    std::fs::write(&tool, text).unwrap();
    let volume = |operation: &str| {
        let mut s = crate::session();
        s.execute("doc.open", &json!({"path": part.to_string_lossy()})).unwrap();
        s.execute("file.insert_step", &json!({"path": tool.to_string_lossy()})).unwrap();
        let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
        let [target, tool] = &names[..] else { panic!("{names:?}") };
        s.execute(
            "solid.move",
            &json!({
                "bodies": [tool],
                "axis": [0.9927123834179058, 0.05192531932538789, 0.10874688511262008],
                "angle": "148.05858093884638 deg",
                "origin": [20.25, 20.25, 5.0],
                "translate": [-5.512120440225117e-07, 1.332567921166006e-06, 2.7117897395651046e-06],
            }),
        )
        .unwrap();
        s.execute("solid.combine", &json!({"target": target, "tools": [tool], "operation": operation})).unwrap();
        let state = s.model.state();
        assert_eq!(state.bodies.len(), 1);
        solidcraft_kernel::measure(&state.bodies[0].body).unwrap().volume
    };
    let (left, off) = (volume("cut"), volume("intersect"));
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(left > 0.0 && off > 0.0);
    assert!((left + off - 8707.0).abs() < 1e-3, "{left} + {off}");
}

/// #37500: the walls of the test above, with the check after each step and with the check at the
/// feature's end. 1063.1332 mm³ is the integral of the region under both walls, and 7643.8668 mm³
/// is the rest of the part's 8707 mm³.
#[test]
fn two_imported_walls_crossing_at_their_knots_are_cut_with_the_check_after_each_step_too() {
    let dir = std::env::temp_dir().join(format!("sc-walls-crossing-each-step-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (part, tool) = (dir.join("part.step"), dir.join("tool.step"));
    let text = include_str!("../../../../examples/regressions/spline_walls_crossing_at_their_breaks_part.step");
    std::fs::write(&part, text).unwrap();
    let text = include_str!("../../../../examples/regressions/spline_walls_crossing_at_their_breaks_tool.step");
    std::fs::write(&tool, text).unwrap();
    let volume = |mode: solidcraft_kernel::Validation, operation: &str| {
        let mut s = crate::session();
        s.set_validation(mode);
        s.execute("doc.open", &json!({"path": part.to_string_lossy()})).unwrap();
        s.execute("file.insert_step", &json!({"path": tool.to_string_lossy()})).unwrap();
        let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
        let [target, tool] = &names[..] else { panic!("{names:?}") };
        s.execute(
            "solid.move",
            &json!({
                "bodies": [tool],
                "axis": [0.9927123834179058, 0.05192531932538789, 0.10874688511262008],
                "angle": "148.05858093884638 deg",
                "origin": [20.25, 20.25, 5.0],
                "translate": [-5.512120440225117e-07, 1.332567921166006e-06, 2.7117897395651046e-06],
            }),
        )
        .unwrap();
        s.execute("solid.combine", &json!({"target": target, "tools": [tool], "operation": operation})).unwrap();
        let state = s.model.state();
        assert_eq!(state.bodies.len(), 1);
        solidcraft_kernel::measure(&state.bodies[0].body).unwrap().volume
    };
    for mode in [solidcraft_kernel::Validation::EachFeature, solidcraft_kernel::Validation::EachStep] {
        let (left, off) = (volume(mode, "cut"), volume(mode, "intersect"));
        assert!((left - 7643.8668).abs() < 1e-3, "{mode:?}: {left} left");
        assert!((off - 1063.1332).abs() < 1e-3, "{mode:?}: {off} cut off");
        assert!((left + off - 8707.0).abs() < 1e-3, "{mode:?}: {left} + {off}");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// #37969: two parallel cylinders of radius 450 and height 1390 that overlap by 1e-6 mm. Joined, one
/// of them was lost without a word, as its only two vertices, its seam's, lie where the two touch. The
/// common part is under 1e-6 * 0.06 * 1390 mm³, so the join holds twice pi * 450² * 1390 mm³, or it
/// is refused and both stay.
#[test]
fn a_join_of_two_cylinders_that_barely_overlap_never_loses_one() {
    let mut s = crate::session();
    for (name, base) in [("A", [0.0, 0.0, 0.0]), ("B", [-736.0691666235471, -517.882399919245, 0.0])] {
        s.execute(
            "solid.cylinder",
            &json!({"base": base, "axis": [0, 0, 1], "radius": 450.0, "height": 1390.0, "operation": "new", "body_name": name}),
        )
        .unwrap();
    }
    let joined = s.execute("solid.combine", &json!({"target": "A", "tools": ["B"], "operation": "join"}));
    if let Err(e) = &joined {
        assert!(e.to_string().contains("the union lost material"), "{e}");
    }
    let held: f64 = s.model.state().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).sum();
    let want = 2.0 * std::f64::consts::PI * 450.0 * 450.0 * 1390.0;
    assert!((held - want).abs() < 1e-6 * want, "{held} mm³ of {want}, joined: {}", joined.is_ok());
}

/// #38238: a box intersected with an imported prism, whose edges lie 0.00819 mm off their faces,
/// built only when the prism had been measured before. `combine-imported-part-0.69.0.sc` was
/// saved by the 0.69.0 release CLI that way (`inspect.center_of_mass`, then the Combine): it
/// opens with the shape it was saved with, rebuilds to it, and the same Combine builds in a new
/// design with nothing measured.
#[test]
fn an_imported_part_combines_the_same_measured_or_not_and_as_saved_by_0_69_0() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR"));
    // The prism's base (a parallelogram, given by two sides) by the 9.187 mm the box reaches up it.
    let expected = (4.177784_f64 * 1.69846 + 19.558786 * 7.951541) * 9.187;
    let path = crates.join("src/tests/fixtures/combine-imported-part-0.69.0.sc");
    let (_, saved) = crate::io::read_design_with_stale_model(&std::fs::read(&path).unwrap()).expect("the file holds the bodies 0.69.0 made");
    let volumes: Vec<f64> = saved.bodies.iter().map(|b| solidcraft_kernel::measure(b).unwrap().volume).collect();
    assert!(volumes.iter().any(|v| (v - expected).abs() < 1e-5 * expected), "the saved Combine: {volumes:?}");
    let mut opened = crate::session();
    // Opened in a window: the rebuild runs beside it and is taken by `settle_recheck`.
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    let reply = opened.execute("doc.open", &json!({"path": path})).unwrap();
    assert!(opened.rechecking(), "the saved bodies are compared with a rebuild: {reply}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(!opened.rechecking() && !said.contains("differently"), "{said}");
    let rebuilt = Session::new(solidcraft_doc::Document::from_json(&opened.doc.to_json()).unwrap());
    let mut new = crate::session();
    let part = crates.join("../kernel-solidcore/tests/fixtures/edges-off-their-faces.step");
    new.execute("doc.open", &json!({"path": part, "reuse_import": false})).unwrap();
    new.execute(
        "solid.box",
        &json!({"corner": [-13.952, -6.0, -8.0], "length": 24.129, "width": 33.257, "height": 17.187, "operation": "new", "body_name": "Tool"}),
    )
    .unwrap();
    new.execute("solid.combine", &json!({"target": "Tool", "tools": ["Part"], "operation": "intersect"})).unwrap();
    for (what, s) in [("opened", &opened), ("rebuilt", &rebuilt), ("new", &new)] {
        let made = volume(s, "Tool");
        assert!((made - expected).abs() < 1e-5 * expected, "{what}: {made} for {expected}");
    }
}

/// #29854: `half-ball-0.70.0.sc` is a ball of radius 250 cut in half 0.00005 mm past its axis,
/// saved by the 0.70.0 release's code: half the ball and a slab of that thickness. 0.70.0 put the
/// cut's ends on the poles and saved 0.4047 mm³ too much. The app shows the body as it was saved,
/// and the volume worked out by hand once it is rebuilt beside the window, with nothing said. A
/// session that rebuilds a design as it opens it has that volume at once. `reuse_import` is off so
/// that no model this build kept from an earlier open stands in for the saved one.
#[test]
fn half_a_ball_cut_beside_its_poles_by_0_70_0_rebuilds_to_the_right_volume() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/half-ball-0.70.0.sc");
    let (r, h) = (250.0_f64, 5e-5_f64);
    let right = std::f64::consts::PI * (2.0 / 3.0 * r * r * r + r * r * h - h * h * h / 3.0);
    let volume = |s: &mut Session| s.execute("inspect.measure", &json!({})).unwrap()["bodies"][0]["volume_mm3"].as_f64().unwrap();
    for shown_first in [false, true] {
        let mut opened = crate::session();
        if shown_first {
            opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
        }
        opened.execute("doc.open", &json!({"path": path.to_string_lossy(), "reuse_import": false})).unwrap();
        let shown = volume(&mut opened);
        let too_much = if shown_first { 0.4047 } else { 0.0 };
        // An eightieth of what 0.70.0 saved too much.
        assert!((shown - right - too_much).abs() < 5e-3, "opened, shown first {shown_first}: {shown} against {right}");
        let said = opened.settle_recheck(true);
        let rebuilt = volume(&mut opened);
        assert!((rebuilt - right).abs() < 5e-3, "rebuilt: {rebuilt} against {right}, {said:?}");
        assert!(said.is_empty(), "{said:?}");
    }
}

/// #40001: `leaning-barrel-0.73.0.sc` is a STEP barrel between two flats, its side a torus that
/// leans 3e-8 rad off the rims, inserted and saved by the 0.73.0 release CLI. A build between the
/// releases left the side out when it read the file again, and showed the open rest. The design
/// opens closed with its three faces and the volume worked out by hand, and nothing is said.
#[test]
fn a_leaning_barrel_saved_by_0_73_0_opens_with_its_side() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/leaning-barrel-0.73.0.sc");
    for shown_first in [false, true] {
        let mut opened = crate::session();
        if shown_first {
            opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
        }
        let answer = opened.execute("doc.open", &json!({"path": path.to_string_lossy(), "reuse_import": false})).unwrap();
        assert!(!answer.to_string().contains("came out differently"), "shown first {shown_first}: {answer}");
        let said = opened.settle_recheck(true);
        assert!(said.is_empty(), "shown first {shown_first}: {said:?}");
        let m = opened.execute("inspect.measure", &json!({})).unwrap();
        let bodies = m["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 1, "{m}");
        assert_eq!((&bodies[0]["closed"], &bodies[0]["faces"]), (&json!(true), &json!(3)), "{m}");
        let volume = bodies[0]["volume_mm3"].as_f64().unwrap();
        assert!((volume - 150384.381583).abs() < 1e-3, "shown first {shown_first}: {volume}");
    }
}

/// #39099: Blend Surface, stitched, from one solid slot's rim to that of another above it, turned a
/// quarter. `blend-ending-on-a-slot-0.71.0.sc` was saved by the 0.71.0 release CLI. The check
/// refused the sewn body: two of its edges were left narrower than the next step made them. The
/// blend builds again, in the saved design and in a new one. Its boundary now lies nearer the
/// slots' edges than the 0.0322 mm it was saved with, so the design keeps the saved body and says
/// it came out differently. With "Certify geometry" off, as in a new design: with it on, 0.70.0 and
/// 0.71.0 refuse the blend too.
#[test]
fn a_blend_that_ends_on_a_slot_builds_as_saved_by_0_71_0() {
    solidcraft_kernel::rigor::following_designs(blend_that_ends_on_a_slot);
}

fn blend_that_ends_on_a_slot() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/blend-ending-on-a-slot-0.71.0.sc");
    let mut opened = crate::session();
    assert!(!opened.doc.certify_geometry);
    let reply = opened.execute("doc.open", &json!({"path": path})).unwrap();
    assert!(reply.to_string().contains("differently"), "{reply}");
    let rebuilt = Session::new(solidcraft_io::read_design(&std::fs::read(&path).unwrap()).unwrap());
    let mut new = crate::session();
    for (sketch, z, body, lines) in [
        ("SLow", 0.0, "Low", [[[-10.0, -10.0], [10.0, -10.0]], [[10.0, 10.0], [-10.0, 10.0]]]),
        (
            "SHigh",
            40.0,
            "High",
            [[[15.042234337, -17.481777999], [15.042234337, 17.481777999]], [[-15.042234337, 17.481777999], [-15.042234337, -17.481777999]]],
        ),
    ] {
        let plane = json!({"origin": [0, 0, z], "normal": [0, 0, 1], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
        new.execute("sketch.create", &json!({"plane": plane, "name": sketch})).unwrap();
        let through = if z == 0.0 { [[20.0, 0.0], [-20.0, 0.0]] } else { [[0.0, 32.524012336], [0.0, -32.524012336]] };
        for (i, line) in lines.iter().enumerate() {
            new.execute("sketch.line", &json!({"points": line})).unwrap();
            let arc = json!({"start": line[1], "end": lines[1 - i][0], "through": through[i]});
            new.execute("sketch.arc.three_point", &arc).unwrap();
        }
        new.execute("sketch.finish", &json!({})).unwrap();
        new.execute("solid.extrude", &json!({"sketch": sketch, "distance": 10, "operation": "new", "body_name": body})).unwrap();
    }
    let low = json!([[1, -10, 10], [19.553364891, 2.955202067, 10], [1, 10, 10], [-19.553364891, 2.955202067, 10]]);
    let high =
        json!([[15.042234337, 1.7481778, 40], [-4.4452842, 31.852173339, 40], [-15.042234337, 1.7481778, 40], [-4.4452842, -31.852173339, 40]]);
    let blend = json!({"from": {"body": "Low", "edges": low}, "to": {"body": "High", "edges": high}, "continuity": ["g2", "g0"], "stitch": true});
    new.execute("surface.blend", &blend).unwrap();
    // The rebuilt blend's boundary lies within 0.0005 mm of the slots' edges.
    for (what, s, volume) in [("opened", &opened, 58571.585), ("rebuilt", &rebuilt, 58572.522), ("new", &new, 58572.522)] {
        let bodies = s.model.state().bodies.clone();
        assert!(s.model.results.iter().all(|r| r.error.is_none()) && bodies.len() == 1 && bodies[0].is_closed(), "{what}");
        let made = solidcraft_kernel::measure(&bodies[0].body).unwrap().volume;
        assert!((made - volume).abs() < 1e-2, "{what}: {made} mm³");
    }
}

/// #39583: a block turned in its plane, with an open slot, cut by and intersected with a tool that
/// ends flush with the block's far side. The corners are written to 4 decimals, so the tool's wall
/// parts from the block's by a few 1e-6 mm from the slot on; the one was read as inside the tool and
/// its partner as before, and the result was refused as not closed. The volumes are those of the
/// boxes along the turned sides whose corners are rounded: 24 x 18 x 10 less 12 x 18 x 6 and the
/// slot's 1 x 18 x 2, in two bodies, the smaller 3 x 18 x 2; and 9 x 16 x 12 less the slot's
/// 3 x 9 x 10. The rounding is worth about 1e-5 of them.
#[test]
fn a_tool_flush_with_a_turned_blocks_far_side_across_a_slot_builds() {
    let cut = [
        ("sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "A"})),
        ("sketch.line", json!({"points": [[0.0, 0.0], [22.6924, 7.8136], [16.8322, 24.833], [-5.8602, 17.0193]], "closed": true})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "A", "distance": 10, "operation": "new", "body_name": "A"})),
        ("sketch.create", json!({"plane": {"origin": [0, 0, 8], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "S0"})),
        ("sketch.line", json!({"points": [[3.1621, 0.0312], [4.1076, 0.3568], [-2.4037, 19.2671], [-3.3492, 18.9416]], "closed": true})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "S0", "distance": 3, "operation": "new", "body_name": "S0"})),
        ("solid.combine", json!({"target": "A", "tools": ["S0"], "operation": "cut"})),
        ("sketch.create", json!({"plane": {"origin": [0, 0, 2], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "B"})),
        ("sketch.line", json!({"points": [[0.0, 0.0], [11.3462, 3.9068], [5.486, 20.9262], [-5.8602, 17.0193]], "closed": true})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "B", "distance": 6, "operation": "new", "body_name": "B"})),
        ("solid.combine", json!({"target": "A", "tools": ["B"], "operation": "cut"})),
    ];
    let intersect = [
        ("sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "A"})),
        ("sketch.line", json!({"points": [[0.0, 0.0], [5.5347, 16.0738], [-2.975, 19.0039], [-8.5097, 2.9301]], "closed": true})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "A", "distance": 18, "operation": "new", "body_name": "A"})),
        ("sketch.create", json!({"plane": {"origin": [0, 0, 4], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "S0"})),
        ("sketch.line", json!({"points": [[1.2711, 0.62], [2.2478, 3.4565], [-8.1529, 7.0378], [-9.1296, 4.2012]], "closed": true})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "S0", "distance": 15, "operation": "new", "body_name": "S0"})),
        ("solid.combine", json!({"target": "A", "tools": ["S0"], "operation": "cut"})),
        ("sketch.create", json!({"plane": {"origin": [0, 0, 2], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "B"})),
        ("sketch.line", json!({"points": [[0.9455, -0.3256], [6.1546, 14.8027], [-3.3006, 18.0584], [-8.5097, 2.9301]], "closed": true})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "B", "distance": 12, "operation": "new", "body_name": "B"})),
        ("solid.combine", json!({"target": "A", "tools": ["B"], "operation": "intersect"})),
    ];
    let made = |commands: &[(&str, serde_json::Value)]| {
        let mut s = crate::session();
        for (name, params) in commands {
            s.execute(name, params).unwrap_or_else(|e| panic!("{name}: {e}"));
        }
        s
    };
    let volumes = |s: &Session| {
        let mut v: Vec<f64> = s.model.state().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).collect();
        v.sort_by(f64::total_cmp);
        v
    };
    for (what, s, expected) in [("cut", &made(&cut), vec![108.0, 2880.0]), ("intersect", &made(&intersect), vec![1458.0])] {
        let got = volumes(s);
        assert!(got.len() == expected.len(), "{what}: {got:?} for {expected:?}");
        assert!(got.iter().zip(&expected).all(|(g, e)| (g - e).abs() < 1e-3 * e), "{what}: {got:?} for {expected:?}");
    }
}

#[test]
fn feature_body_selection_finger_joint_body_features() {
    let mut s = crate::session();
    let box_a = s.execute("solid.box", &json!({"length": 100, "width": 3, "height": 50, "body_name": "A", "operation": "new"})).unwrap()["feature"]
        .as_u64()
        .unwrap();
    let box_b = s
        .execute("solid.box", &json!({"corner": [20, -48.5, 0], "length": 3, "width": 100, "height": 50, "body_name": "B", "operation": "new"}))
        .unwrap()["feature"]
        .as_u64()
        .unwrap();
    // 1. Pure body_features (no `bodies` key): joins A and B.
    let fj = s.execute("solid.finger_joint", &json!({"body_features": [box_a, box_b], "count": 3})).unwrap()["feature"].as_u64().unwrap();
    assert!(
        matches!(
            &s.doc.feature(fj).unwrap().kind,
            solidcraft_doc::FeatureKind::FingerJoint { bodies, body_features, .. }
                if bodies.is_empty() && body_features.iter().map(|id| id.0).collect::<Vec<_>>() == [box_a, box_b]
        ),
        "expected empty explicit bodies and both feature ids"
    );
    assert!(s.doc.feature(fj).unwrap().kind.has_feature_body_inputs());
    assert_eq!(s.doc.feature(fj).unwrap().kind.feature_body_ids().iter().map(|id| id.0).collect::<Vec<_>>(), vec![box_a, box_b]);

    // Save/reload round-trip preserves body_features.
    let json_doc = serde_json::to_string(&s.doc).unwrap();
    let loaded: solidcraft_doc::Document = serde_json::from_str(&json_doc).unwrap();
    assert!(matches!(
        &loaded.feature(fj).unwrap().kind,
        solidcraft_doc::FeatureKind::FingerJoint { bodies, body_features, .. }
            if bodies.is_empty() && body_features.iter().map(|id| id.0).collect::<Vec<_>>() == [box_a, box_b]
    ));

    // Suppressing one referenced feature leaves < 2 resolved bodies -> feature error naming it.
    s.execute("timeline.suppress", &json!({"feature": box_b, "suppressed": true})).unwrap();
    let err = s.model.result(fj).unwrap().error.clone().expect("expected error when < 2 bodies remain");
    assert!(err.contains("suppressed"), "expected suppressed reason in error: {err}");
    s.execute("timeline.suppress", &json!({"feature": box_b, "suppressed": false})).unwrap();
    assert!(s.model.result(fj).unwrap().error.is_none(), "error should clear after unsuppress");

    // 2. Mixed explicit body + upstream pattern feature: growing the pattern cuts the new copy too.
    let mut s2 = crate::session();
    s2.execute("solid.box", &json!({"length": 100, "width": 3, "height": 50, "body_name": "A", "operation": "new"})).unwrap();
    s2.execute("solid.box", &json!({"corner": [20, -48.5, 0], "length": 3, "width": 100, "height": 50, "body_name": "B", "operation": "new"}))
        .unwrap();
    let pat = s2.execute("solid.pattern.rectangular", &json!({"bodies": ["B"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 30})).unwrap()["feature"]
        .as_u64()
        .unwrap();
    let fj2 = s2.execute("solid.finger_joint", &json!({"bodies": ["A"], "body_features": [pat], "count": 3})).unwrap()["feature"].as_u64().unwrap();
    assert!(s2.model.result(fj2).unwrap().error.is_none());
    let vol_2 = solidcraft_kernel::measure(&s2.model.state().body("A").unwrap().body).unwrap().volume;
    s2.execute("timeline.edit", &json!({"feature": pat, "set": {"pattern.count1": 3}})).unwrap();
    assert!(s2.model.result(fj2).unwrap().error.is_none());
    let vol_3 = solidcraft_kernel::measure(&s2.model.state().body("A").unwrap().body).unwrap().volume;
    assert!(vol_3 < vol_2 - 1e-3, "expected 3rd patterned board to also cut A: before={vol_2}, after={vol_3}");

    // 3. Three-plate anchor order: picking A by feature first before explicit bodies B and C cuts all three.
    let mut s3 = crate::session();
    let feat_a = s3.execute("solid.box", &json!({"length": 100, "width": 3, "height": 50, "body_name": "A", "operation": "new"})).unwrap()["feature"]
        .as_u64()
        .unwrap();
    s3.execute("solid.box", &json!({"corner": [20, -48.5, 0], "length": 3, "width": 100, "height": 50, "body_name": "B", "operation": "new"}))
        .unwrap();
    s3.execute("solid.box", &json!({"corner": [60, -48.5, 0], "length": 3, "width": 100, "height": 50, "body_name": "C", "operation": "new"}))
        .unwrap();
    let before: Vec<f64> =
        ["A", "B", "C"].iter().map(|n| solidcraft_kernel::measure(&s3.model.state().body(n).unwrap().body).unwrap().volume).collect();
    let fj3 = s3
        .execute("solid.finger_joint", &json!({"bodies": ["B", "C"], "body_features": [feat_a], "features_first": true, "count": 3}))
        .unwrap()["feature"]
        .as_u64()
        .unwrap();
    assert!(s3.model.result(fj3).unwrap().error.is_none());
    for (i, n) in ["A", "B", "C"].iter().enumerate() {
        let after = solidcraft_kernel::measure(&s3.model.state().body(n).unwrap().body).unwrap().volume;
        assert!(after < before[i] - 1e-3, "expected plate {n} to be cut when A is feature-first anchor: before={}, after={after}", before[i]);
    }
}

#[test]
fn feature_body_selection_tab_slot_plate_features() {
    let mut s = crate::session();
    let bottom = s
        .execute("solid.box", &json!({"corner": [0, 0, 0], "length": 160, "width": 100, "height": 6, "body_name": "Bottom", "operation": "new"}))
        .unwrap()["feature"]
        .as_u64()
        .unwrap();
    s.execute("solid.box", &json!({"corner": [20, 15, 6], "length": 120, "width": 6, "height": 60, "body_name": "Wall", "operation": "new"}))
        .unwrap();
    let pat =
        s.execute("solid.pattern.rectangular", &json!({"bodies": ["Wall"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 30})).unwrap()["feature"]
            .as_u64()
            .unwrap();

    let ts =
        s.execute("solid.tab_slot", &json!({"tab_plate_features": [pat], "slot_plate_features": [bottom]})).unwrap()["feature"].as_u64().unwrap();
    assert!(s.model.result(ts).unwrap().error.is_none());
    assert!(s.doc.feature(ts).unwrap().kind.has_feature_body_inputs());
    assert_eq!(s.doc.feature(ts).unwrap().kind.feature_body_ids().iter().map(|id| id.0).collect::<Vec<_>>(), vec![pat, bottom]);
    let vol_2 = solidcraft_kernel::measure(&s.model.state().body("Bottom").unwrap().body).unwrap().volume;

    // Growing pattern count1 2 -> 3 adds a 2nd patterned wall, cutting more slots in Bottom.
    s.execute("timeline.edit", &json!({"feature": pat, "set": {"pattern.count1": 3}})).unwrap();
    assert!(s.model.result(ts).unwrap().error.is_none());
    let vol_3 = solidcraft_kernel::measure(&s.model.state().body("Bottom").unwrap().body).unwrap().volume;
    assert!(vol_3 < vol_2 - 1.0, "expected 2nd patterned wall to cut additional slots in Bottom: before={vol_2}, after={vol_3}");

    // Save/reload round-trip preserves tab_plate_features and slot_plate_features.
    let saved = serde_json::to_string(&*s.doc).unwrap();
    let loaded = solidcraft_doc::format::read(&saved).unwrap();
    assert_eq!(loaded.feature(ts).unwrap().kind.feature_body_ids().iter().map(|id| id.0).collect::<Vec<_>>(), vec![pat, bottom]);

    // Suppressing the tab plate feature errors naming it; unsuppressing recovers cleanly.
    s.execute("timeline.suppress", &json!({"feature": pat, "suppressed": true})).unwrap();
    assert!(s.model.result(ts).unwrap().error.as_deref().is_some_and(|e| e.contains("suppressed")));
    s.execute("timeline.suppress", &json!({"feature": pat, "suppressed": false})).unwrap();
    assert!(s.model.result(ts).unwrap().error.is_none());

    // Width jitter stability across body rename and copy/paste.
    let make_jitter_design = || {
        let mut d = crate::session();
        let floor = d
            .execute("solid.box", &json!({"corner": [0, 0, 0], "length": 160, "width": 100, "height": 6, "body_name": "Floor", "operation": "new"}))
            .unwrap()["feature"]
            .as_u64()
            .unwrap();
        let wall = d
            .execute("solid.box", &json!({"corner": [20, 15, 6], "length": 120, "width": 6, "height": 60, "body_name": "Wall", "operation": "new"}))
            .unwrap()["feature"]
            .as_u64()
            .unwrap();
        let ribs =
            d.execute("solid.pattern.rectangular", &json!({"bodies": ["Wall"], "dir1": [0, 1, 0], "count1": 3, "spacing1": 30})).unwrap()["feature"]
                .as_u64()
                .unwrap();
        let joint = d
            .execute("solid.tab_slot", &json!({"tab_plate_features": [ribs], "slot_plate_features": [floor], "width_jitter": "4 mm", "seed": 5}))
            .unwrap()["feature"]
            .as_u64()
            .unwrap();
        (d, floor, wall, ribs, joint)
    };
    let (mut s_plain, _, wall_plain, ribs_plain, _) = make_jitter_design();
    let rib2_name = s_plain.model.state().feature_body_names(ribs_plain)[1].to_string();
    s_plain.execute("timeline.edit", &json!({"feature": wall_plain, "set": {"height": "50 mm"}})).unwrap();
    let vol_plain = solidcraft_kernel::measure(&s_plain.model.state().body(&rib2_name).unwrap().body).unwrap().volume;

    let (mut s_ren, floor_ren, wall_ren, ribs_ren, joint_ren) = make_jitter_design();
    let rib2_orig = s_ren.model.state().feature_body_names(ribs_ren)[1].to_string();
    s_ren.execute("body.rename", &json!({"body": rib2_orig, "name": "RibRenamed"})).unwrap();
    s_ren.execute("timeline.edit", &json!({"feature": wall_ren, "set": {"height": "50 mm"}})).unwrap();
    let vol_renamed = solidcraft_kernel::measure(&s_ren.model.state().body("RibRenamed").unwrap().body).unwrap().volume;
    assert!((vol_plain - vol_renamed).abs() < 1e-3, "renaming a rib must keep identical width_jitter tabs: {vol_plain} vs {vol_renamed}");

    // Copy and paste floor, wall, pattern, and joint: pasted floor volume matches original.
    let floor_vol_orig = solidcraft_kernel::measure(&s_ren.model.state().body("Floor").unwrap().body).unwrap().volume;
    let before_len = s_ren.doc.features.len();
    s_ren.execute("timeline.copy", &json!({"features": [floor_ren, wall_ren, ribs_ren, joint_ren]})).unwrap();
    s_ren.execute("timeline.paste", &json!({})).unwrap();
    let pasted_floor_id = s_ren.doc.features[before_len].id;
    let pasted_floor_name = s_ren.model.state().feature_body_names(pasted_floor_id)[0].to_string();
    let floor_vol_pasted = solidcraft_kernel::measure(&s_ren.model.state().body(&pasted_floor_name).unwrap().body).unwrap().volume;
    assert!(
        (floor_vol_orig - floor_vol_pasted).abs() < 1e-3,
        "pasted joint must keep identical width_jitter slots: {floor_vol_orig} vs {floor_vol_pasted}"
    );
}

/// #32271: a quarter notch cut out of a ball along the axis its poles lie on, the notch's corner
/// line a gap g to one side of both poles, as modelled and with ball and notch turned and moved
/// far off. Beside the poles and the seam between them the cut was refused; the ball is turned
/// about its centre for it, which changes no point of the ball. Of the part of the ball with
/// y > g, pi (2 r^3 / 3 - r^2 g + g^3 / 3), the notch takes the half with x > 0.
#[test]
fn a_ball_notched_beside_its_poles_is_cut() {
    let far = [100_000.0, -200_000.0, 50_000.0];
    for (r, g, turned, to) in [
        (10.0_f64, 0.00002_f64, false, None),
        (10.0, -0.00002, false, None),
        (10.0, 0.00002, true, Some(far)),
        (10.0, -0.00002, true, None),
        (0.1, -0.00002, false, Some(far)),
        (10_000.0, 0.00002, true, None),
        (10_000.0, -0.00001, false, None),
    ] {
        let case = format!("r = {r}, g = {g}, turned: {turned}, to {to:?}");
        let mut s = crate::session();
        let mut run = |command: &str, params: Value| {
            s.execute(command, &params).unwrap_or_else(|e| panic!("{case}: {command}: {e}"));
        };
        run("solid.sphere", json!({"center": [0, 0, 0], "radius": r, "operation": "new", "body_name": "A"}));
        run(
            "solid.box",
            json!({"corner": [0.0, g, -2.0 * r], "length": 2.0 * r, "width": 2.0 * r - g, "height": 4.0 * r, "operation": "new", "body_name": "K"}),
        );
        if turned {
            for (axis, angle) in [([0, 0, 1], 40), ([1, 0, 0], 23)] {
                run("solid.move", json!({"bodies": ["A", "K"], "origin": [0, 0, 0], "axis": axis, "angle": angle}));
            }
        }
        if let Some(to) = to {
            run("solid.move", json!({"bodies": ["A", "K"], "translate": to}));
        }
        run("solid.combine", json!({"target": "A", "tools": ["K"], "operation": "cut"}));
        let state = s.model.state();
        assert_eq!(state.bodies.len(), 1, "{case}");
        let body = &state.bodies[0].body;
        assert!(body.validity().is_empty(), "{case}: {:?}", body.validity());
        assert_eq!(body.face_count(), 3, "{case}");
        let r3 = r * r * r;
        let want = std::f64::consts::PI * (4.0 / 3.0 * r3 - (2.0 / 3.0 * r3 - r * r * g + g * g * g / 3.0) / 2.0);
        let got = volume(&s, "A");
        assert!((got - want).abs() < 1e-9 * want, "{case}: {got} expected {want}");
    }
}

/// #32271: a ball turned about its centre to be cut beside its poles is still the same ball: it
/// keeps its place as the target, and each face of the result has the name and the colour it has
/// where the notch lies 1 mm off the poles and the ball is cut as it is. So does a ball that is
/// the tool, cut out of the block instead.
#[test]
fn a_ball_notched_beside_its_poles_keeps_its_names_and_colours() {
    let made = |g: f64, target: &str, tool: &str| {
        let mut s = crate::session();
        let mut run = |command: &str, params: Value| {
            s.execute(command, &params).unwrap_or_else(|e| panic!("g = {g}: {command}: {e}"));
        };
        run("solid.sphere", json!({"center": [0, 0, 0], "radius": 10, "operation": "new", "body_name": "A"}));
        run("solid.box", json!({"corner": [0, g, -20], "length": 20, "width": 20.0 - g, "height": 40, "operation": "new", "body_name": "K"}));
        run("appearance.assign", json!({"body": "A", "faces": [[-10, 0, 0]], "color": "#ff0000"}));
        run("appearance.assign", json!({"body": "K", "faces": [[0, 5, 0]], "color": "#00ff00"}));
        run("solid.combine", json!({"target": target, "tools": [tool], "operation": "cut"}));
        let state = s.model.state();
        assert_eq!(state.bodies.len(), 1, "g = {g}");
        let left = state.body(target).unwrap();
        let colours = s.doc.face_colors(left);
        let mut faces: Vec<_> = solidcraft_doc::naming::face_names(left)
            .iter()
            .enumerate()
            .map(|(i, name)| (name.clone(), colours.iter().find(|(at, _)| *at == i).map(|(_, look)| look.color)))
            .collect();
        faces.sort();
        (left.feature, faces)
    };
    for (target, tool) in [("A", "K"), ("K", "A")] {
        let plain = made(1.0, target, tool);
        // the target's painted face; a cut leaves the tool's colour behind
        assert_eq!(plain.1.iter().filter(|(_, colour)| colour.is_some()).count(), 1, "{plain:?}");
        for g in [0.00002, -0.00002] {
            assert_eq!(made(g, target, tool), plain, "g = {g}, target {target}");
        }
    }
}

#[test]
fn feature_body_selection_sketch_project_and_intersect() {
    let mut s = crate::session();
    s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "body_name": "A", "operation": "new"})).unwrap();
    let pat = s.execute("solid.pattern.rectangular", &json!({"bodies": ["A"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 20})).unwrap()["feature"]
        .as_u64()
        .unwrap();

    // 1. Sketch Project referencing upstream pattern feature tracks body count growth.
    let sk_proj = s.execute("sketch.create", &json!({"plane": "XY", "name": "SkProj"})).unwrap()["sketch"].as_u64().unwrap();
    s.execute("sketch.project", &json!({"refs": [{"feature": pat}]})).unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();
    assert_eq!(s.doc.sketch(sk_proj).unwrap().links[0].source, solidcraft_sketch::LinkSource::FeatureBodies { feature: pat });
    let curves_2 = s.model.state().sketch(sk_proj).unwrap().sketch.curves.len();
    assert_eq!(curves_2, 4, "expected 1 projected rectangle (4 curves) for count1=2");

    // Growing pattern count1 from 2 -> 3 adds the new copy's silhouette automatically.
    s.execute("timeline.edit", &json!({"feature": pat, "set": {"pattern.count1": 3}})).unwrap();
    let curves_3 = s.model.state().sketch(sk_proj).unwrap().sketch.curves.len();
    assert_eq!(curves_3, 8, "expected 2 projected rectangles (8 curves) after count1=3");

    // 2. Sketch Intersect referencing upstream pattern feature tracks body count shrink.
    let plane_z5 = s.execute("construct.plane.offset", &json!({"base": "XY", "offset": 5})).unwrap()["feature"].as_u64().unwrap();
    let sk_int = s.execute("sketch.create", &json!({"plane": plane_z5, "name": "SkInt"})).unwrap()["sketch"].as_u64().unwrap();
    s.execute("sketch.intersect", &json!({"refs": [{"feature": pat}]})).unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();
    assert_eq!(s.model.state().sketch(sk_int).unwrap().sketch.curves.len(), 8);

    s.execute("timeline.edit", &json!({"feature": pat, "set": {"pattern.count1": 2}})).unwrap();
    assert_eq!(s.model.state().sketch(sk_int).unwrap().sketch.curves.len(), 4);

    // Save/reload round-trip preserves LinkSource::FeatureBodies.
    let saved = serde_json::to_string(&*s.doc).unwrap();
    let loaded = solidcraft_doc::format::read(&saved).unwrap();
    assert_eq!(loaded.sketch(sk_proj).unwrap().links[0].source, solidcraft_sketch::LinkSource::FeatureBodies { feature: pat });

    // Refuses a feature that does not supply bodies (a sketch).
    s.execute("sketch.edit", &json!({"sketch": sk_int})).unwrap();
    assert!(s.execute("sketch.project", &json!({"refs": [{"feature": sk_proj}]})).is_err());
    s.execute("sketch.finish", &json!({})).unwrap();

    // 3. Singly-placed component projects cleanly; multi-placed component is refused with placement error.
    let mut s_comp = crate::session();
    let comp_a = s_comp.execute("component.create", &json!({"name": "PartA", "activate": true})).unwrap()["component"].as_u64().unwrap();
    let stock_a = s_comp
        .execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "name": "Stock", "body_name": "PartABox", "operation": "new"}))
        .unwrap()["feature"]
        .as_u64()
        .unwrap();
    s_comp.execute("component.activate", &json!({"component": 0})).unwrap();
    let sk_once = s_comp.execute("sketch.create", &json!({"plane": "XY", "name": "SkOnce"})).unwrap()["sketch"].as_u64().unwrap();
    s_comp.execute("sketch.project", &json!({"refs": [{"feature": stock_a}]})).unwrap();
    s_comp.execute("sketch.finish", &json!({})).unwrap();
    assert_eq!(s_comp.model.state().sketch(sk_once).unwrap().sketch.curves.len(), 4);

    // Place PartA a second time: projecting its feature from outside must be refused.
    s_comp.execute("occurrence.copy", &json!({"component": comp_a, "translate": [30, 0, 0]})).unwrap();
    let _sk_twice = s_comp.execute("sketch.create", &json!({"plane": "XY", "name": "SkTwice"})).unwrap()["sketch"].as_u64().unwrap();
    let err = s_comp.execute("sketch.project", &json!({"refs": [{"feature": stock_a}]})).unwrap_err().to_string();
    assert!(err.contains("placed more than once"), "expected multi-placement refusal: {err}");
    s_comp.execute("sketch.finish", &json!({})).unwrap();

    // 4. Component-scoped name lookup: component B's sketch projecting `"Stock"` picks B's Stock, not A's.
    let _comp_b = s_comp.execute("component.create", &json!({"name": "PartB", "activate": true})).unwrap()["component"].as_u64().unwrap();
    let stock_b = s_comp
        .execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "name": "Stock", "body_name": "PartBBox", "operation": "new"}))
        .unwrap()["feature"]
        .as_u64()
        .unwrap();
    let sk_b = s_comp.execute("sketch.create", &json!({"plane": "XY", "name": "SkB"})).unwrap()["sketch"].as_u64().unwrap();
    s_comp.execute("sketch.project", &json!({"refs": [{"feature": "Stock"}]})).unwrap();
    s_comp.execute("sketch.finish", &json!({})).unwrap();
    assert_eq!(s_comp.doc.sketch(sk_b).unwrap().links[0].source, solidcraft_sketch::LinkSource::FeatureBodies { feature: stock_b });
}

/// A Draft that 0.72.0 builds and that #39690 refused until #40736 took it out. Two L-shaped floors,
/// the upper one over all but the quarter x, y > 0 and the lower one over all but the quarter
/// x, y < 0, have a stepped channel along y between them. The channel's floor z = 0 over x < 0,
/// y > 0 ends at (0, 0, 0) in a corner of two inside and two outside edges. Drafted 2 degrees about
/// x = 0 it rises by `-x tan(2)`, which adds the integral of -x over its 6.4 x 10.
#[test]
fn a_channels_floor_beside_a_stepped_corner_is_drafted() {
    let mut s = crate::session();
    let mut run = |name: &str, params: Value| {
        s.execute(name, &params).unwrap_or_else(|e| panic!("{name} {params}: {e}"));
    };
    let upright = json!({"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]});
    for (name, plane, points, extrude) in [
        (
            "Upper",
            json!("XY"),
            json!([[0, 0], [10, 0], [10, -10], [-10, -10], [-10, 10], [0, 10]]),
            json!({"sketch": "Upper", "distance": 10, "operation": "new", "body_name": "B"}),
        ),
        (
            "Lower",
            json!("XY"),
            json!([[0, 0], [-10, 0], [-10, 10], [10, 10], [10, -10], [0, -10]]),
            json!({"sketch": "Lower", "distance": -10, "operation": "join", "targets": ["B"]}),
        ),
        (
            "Channel",
            upright,
            json!([[0, -2.6], [7.4, -2.6], [7.4, 2.6], [-6.4, 2.6], [-6.4, 0], [0, 0]]),
            json!({"sketch": "Channel", "distance": 40, "direction": "symmetric", "operation": "cut", "targets": ["B"]}),
        ),
    ] {
        run("sketch.create", json!({"plane": plane, "name": name}));
        run("sketch.line", json!({"points": points, "closed": true}));
        run("sketch.finish", json!({}));
        run("solid.extrude", extrude);
    }
    run("solid.draft", json!({"angle": "2 deg", "faces": [[-3, 5, 0]], "neutral": {"normal": [1, 0, 0], "origin": [0, 5, -1]}}));
    // the channel's section over x < 0 is 6.4 x 2.6, over x > 0 7.4 x 5.2; on y > 0 its 7.4 x 2.6
    // above z = 0 is empty already
    let channel = 10.0 * 2.6 * (6.4 + 7.4) + 10.0 * 2.6 * (6.4 + 2.0 * 7.4);
    let want = 6000.0 - channel + 2.0_f64.to_radians().det_tan() * 10.0 * 6.4 * 6.4 / 2.0;
    let got = volume(&s, "B");
    assert!((got - want).abs() < 1e-6 * want, "{got}, not {want}");
}

/// The sensor enclosure's case shelled again through the top of its snap-fit arm, at 0.4, 0.5 and
/// 0.6 mm: the last two were refused after #37821. The faces stay the same up to 0.48 mm, so the
/// volume is a cubic in the wall `t`, which four thinner walls give. Past 0.48 the inset of the
/// hook's upright, `1.5 + t` before the arm's end, is behind the inset of its slope where that
/// meets the open top, `2.125 t` before the end. The cubic then leaves out the slope's wall
/// between the two, a triangle `3.125 t - 1.5` wide and `5 t / 3 - 0.8` high along the arm's
/// `6 - 2 t`.
#[test]
fn the_sensor_enclosures_snap_fit_arm_can_be_shelled_from_its_top() {
    let script: Value =
        serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/package-inputs/examples/acceptance/sensor_enclosure.json"))).unwrap();
    let mut s = crate::session();
    s.run_script(&script).unwrap();
    let mut volume = |t: f64| {
        s.execute("solid.shell", &json!({"faces": [[1, -25.8, 20]], "thickness": t})).unwrap_or_else(|e| panic!("{t}: {e}"));
        let m = s.execute("inspect.measure", &json!({})).unwrap();
        let case = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == "Case").unwrap().clone();
        assert_eq!(case["closed"], true, "{t}: {case}");
        s.execute("edit.undo", &json!({})).unwrap();
        case["volume_mm3"].as_f64().unwrap()
    };
    let known = [0.1, 0.2, 0.3, 0.45].map(|t| (t, volume(t)));
    let cubic = |t: f64| {
        let others = |a: f64| known.iter().map(move |k| k.0).filter(move |b| *b != a);
        known.iter().map(|&(a, v)| v * others(a).map(|b| (t - b) / (a - b)).product::<f64>()).sum::<f64>()
    };
    for (t, behind) in [(0.4, false), (0.5, true), (0.6, true)] {
        let slope = if behind { (3.125 * t - 1.5) * (5.0 * t / 3.0 - 0.8) / 2.0 * (6.0 - 2.0 * t) } else { 0.0 };
        let (got, want) = (volume(t), cubic(t) + slope);
        assert!((got - want).abs() < 1e-4, "{t}: {got}, not {want}");
    }
}

/// The heights above y = 0, 0.1 … 10 of [`creased_lens`]'s top along its middle control points: an arch
/// `2 sin(π y / 10)`, to six decimals.
fn arch_heights() -> Vec<f64> {
    (0..=100u32).map(|j| (2e6 * (std::f64::consts::PI * f64::from(j) / 100.0).det_sin()).round() / 1e6).collect()
}

/// #40382: a solid over the square 0…10 with a flat bottom at z = 0, its top one face, quadratic in x
/// and straight in y between 99 slight creases (at most 1.1 degrees, which the kernel's check
/// allows). Its height at (10 u, y) is `2 u (1 - u) h(y)`, `h` straight between [`arch_heights`]: its
/// four edges lie at z = 0 and it bulges to z = 1.
fn creased_lens() -> Session {
    creased_lens_weighing(None)
}

/// [`creased_lens`], its top a rational net with every weight `weight`, which leaves its shape as it is.
fn creased_lens_weighing(weight: Option<f64>) -> Session {
    let heights = arch_heights();
    let row = |x: f64, share: f64| -> Vec<[f64; 3]> { heights.iter().zip(0u32..).map(|(h, j)| [x, f64::from(j) / 10.0, h * share]).collect() };
    let mut s = crate::session();
    let mut top = json!({"control_points": [row(0.0, 0.0), row(5.0, 1.0), row(10.0, 0.0)], "degree": {"u": 2, "v": 1}});
    if let Some(weight) = weight {
        top["weights"] = json!(vec![vec![weight; heights.len()]; 3]);
    }
    let base = json!({"control_points": [[[0, 0, 0], [0, 10, 0]], [[10, 0, 0], [10, 10, 0]]], "degree": {"u": 1, "v": 1}});
    for (command, params) in [
        ("surface.from_net", json!({"net": top, "body_name": "Top"})),
        ("surface.from_net", json!({"net": base, "body_name": "Base"})),
        ("surface.stitch", json!({"bodies": ["Top", "Base"], "body_name": "Lens"})),
    ] {
        s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"));
    }
    s
}

/// The lens's volume under its top from x = `x0` to `x1` and from `y` in tenths of a mm `y0` to `y1`:
/// the integral of `2 u (1 - u)` over u is `u² - 2 u³ / 3`, that of `h` its trapezoids.
fn under_the_arch(x0: f64, x1: f64, y0: usize, y1: usize) -> f64 {
    let across = |x: f64| {
        let u = x / 10.0;
        u * u * (1.0 - 2.0 / 3.0 * u)
    };
    let heights = arch_heights();
    let along: f64 = heights[y0..=y1].windows(2).map(|h| (h[0] + h[1]) / 2.0 / 10.0).sum();
    10.0 * (across(x1) - across(x0)) * along
}

/// #40382: a tool that meets a face only where it bulges out of its edges. The face's box, made of
/// its edges, passed it over: the cut took nothing, the join counted the common part twice, the
/// intersect was refused as empty, the split as beside the body, and of two tools in one cut the one
/// over the bulge was left out with no word, as Interference left out the overlap. The tool is the
/// box 4…6 x 4…6 from z = 0.8 up, whose bottom lies wholly in the lens (0.91 high at its corners).
///
/// A trim holds the rim where tool and bulge cross to 1e-5 mm, so the walls beside it are off by at
/// most a strip that wide along it. The rims here are at most 20 mm long and the walls at most 2 mm
/// apart, 1 mm from the middle between them: 2e-4 mm³ in all, of the 0.68 that were missed.
#[test]
fn a_tool_that_meets_only_a_faces_bulge_is_not_passed_over() {
    let whole = under_the_arch(0.0, 10.0, 0, 100);
    let common = under_the_arch(4.0, 6.0, 40, 60) - 0.8 * 4.0;
    let tool = json!({"corner": [4, 4, 0.8], "length": 2, "width": 2, "height": 2.2, "operation": "new", "body_name": "Tool"});
    let volumes = |s: &Session| {
        let mut v: Vec<f64> = s.model.state().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).collect();
        v.sort_by(f64::total_cmp);
        v
    };
    let near = |got: &[f64], want: f64| got.len() == 1 && (got[0] - want).abs() < 2e-4;
    assert!(near(&volumes(&creased_lens()), whole), "the lens, {whole}: {:?}", volumes(&creased_lens()));
    for (operation, want) in [("cut", whole - common), ("join", whole + 8.8 - common), ("intersect", common)] {
        let mut s = creased_lens();
        s.execute("solid.box", &tool).unwrap();
        s.execute("solid.combine", &json!({"target": "Lens", "tools": ["Tool"], "operation": operation}))
            .unwrap_or_else(|e| panic!("{operation}: {e}"));
        assert!(near(&volumes(&s), want), "{operation}, {want}: {:?}", volumes(&s));
        assert_eq!(s.model.state().bodies[0].body.shell_count(), 1, "{operation}");
    }

    // The common scale of a net's weights does not move it: 1e-10 throughout, as a STEP file may
    // give them, cuts the same.
    let mut s = creased_lens_weighing(Some(1e-10));
    s.execute("solid.box", &tool).unwrap();
    s.execute("solid.combine", &json!({"target": "Lens", "tools": ["Tool"], "operation": "cut"})).unwrap();
    assert!(near(&volumes(&s), whole - common), "weights of 1e-10, {}: {:?}", whole - common, volumes(&s));

    let mut s = creased_lens();
    s.execute("solid.box", &tool).unwrap();
    let found = s.execute("inspect.interference", &json!({})).unwrap();
    assert_eq!((&found["count"], &found["unchecked"]), (&json!(1), &json!([])), "{found}");
    let overlap = found["interferences"][0]["volume_mm3"].as_f64().unwrap();
    assert!((overlap - common).abs() < 2e-4, "interference, {common}: {overlap}");

    // a second tool, right through the lens at y = 1…2, was always cut
    let mut s = creased_lens();
    s.execute("solid.box", &tool).unwrap();
    s.execute("solid.box", &json!({"corner": [4, 1, -1], "length": 2, "width": 1, "height": 4, "operation": "new", "body_name": "Through"})).unwrap();
    s.execute("solid.combine", &json!({"target": "Lens", "tools": ["Through", "Tool"], "operation": "cut"})).unwrap();
    let want = whole - common - under_the_arch(4.0, 6.0, 10, 20);
    assert!(near(&volumes(&s), want), "two tools, {want}: {:?}", volumes(&s));

    // By a plane at half its height: two pieces. Over each y the top is above the plane between
    // u = 1/2 ± √(1 - 1/h) / 2, so the upper piece's section is known there; integrated over y in
    // fine steps it holds 9.4939 mm³.
    let mut s = creased_lens();
    s.execute("solid.split_body", &json!({"body": "Lens", "plane": {"origin": [0, 0, 0.5], "normal": [0, 0, 1]}})).unwrap();
    let pieces = volumes(&s);
    assert_eq!(pieces.len(), 2, "{pieces:?}");
    assert!((pieces[0] - 9.4939).abs() < 1e-3 && (pieces[0] + pieces[1] - whole).abs() < 1e-3, "{pieces:?} for {whole}");
}

/// #40877: the top of a 60 x 30 x 5 plate with holes of radius 5 that touch, cut one by one, is
/// extruded and press-pulled. The hole cut second is two arcs in that face; joined to one circle
/// with its seam away from the other hole, the face's two loops touched and were refused.
/// Sketched at once, three holes in a row were refused too, and of three round a corner the pull
/// left one hole uncut.
#[test]
fn a_face_with_touching_holes_is_extruded_and_press_pulled() {
    let run = |s: &mut Session, name: &str, params: Value| {
        s.execute(name, &params).unwrap_or_else(|e| panic!("{name} {params}: {e}"));
    };
    let circle = |s: &mut Session, at: &[f64; 2]| run(s, "sketch.circle.center", json!({"center": at, "radius": 5}));
    for holes in [
        &[[20.0, 15.0], [30.0, 15.0]][..],
        &[[30.0, 10.0], [30.0, 20.0]],
        &[[20.0, 15.0], [30.0, 15.0], [40.0, 15.0]],
        &[[20.0, 10.0], [30.0, 10.0], [20.0, 20.0]],
    ] {
        let mut drilled = crate::session();
        run(&mut drilled, "solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 30, "height": 5, "body_name": "P"}));
        for (i, at) in holes.iter().enumerate() {
            let name = format!("S{i}");
            run(&mut drilled, "sketch.create", json!({"plane": "XY", "name": name}));
            circle(&mut drilled, at);
            run(&mut drilled, "sketch.finish", json!({}));
            run(&mut drilled, "solid.extrude", json!({"sketch": name, "operation": "cut", "targets": ["P"], "through_all": true}));
        }
        let mut sketched = crate::session();
        run(&mut sketched, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(&mut sketched, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [60, 30]}));
        for at in holes {
            circle(&mut sketched, at);
        }
        run(&mut sketched, "sketch.finish", json!({}));
        run(&mut sketched, "solid.extrude", json!({"sketch": "S", "distance": 5, "operation": "new", "body_name": "P"}));
        let area = 1800.0 - 25.0 * std::f64::consts::PI * holes.len() as f64;
        for (how, plate) in [("drilled", &drilled), ("sketched", &sketched)] {
            for (command, params, height) in [
                ("solid.extrude", json!({"face": [5, 5, 5], "distance": 5, "operation": "join"}), 10.0),
                ("solid.press_pull", json!({"face": [5, 5, 5], "distance": 3}), 8.0),
            ] {
                let mut s = plate.scratch();
                run(&mut s, command, params);
                let got = volume(&s, "P");
                assert!((got - area * height).abs() < 1e-6 * got, "{how} {holes:?} {command}: {got}, not {}", area * height);
                // as Measure counts them, the pieces of one wall as one face
                let measured = s.execute("inspect.measure", &json!({})).unwrap();
                assert_eq!(measured["total"]["faces"], json!(6 + holes.len()), "{how} {holes:?} {command}");
            }
        }
    }
}

/// #40877: plates of 70 x 44 x 5 with holes that touch, drawn in one sketch: a slot between two
/// circles round a corner, a rectangle with a circle on its side and one on that, and a circle on
/// the long side of a slot. The plate, a new body drawn from its top and the top pulled by 3 each
/// have the plate's area times their height.
#[test]
fn a_plate_with_uneven_touching_holes_is_extruded_and_pulled() {
    use std::f64::consts::PI;
    let slot = |x: f64, y: f64, to: f64, r: f64| {
        vec![
            ("sketch.line", json!({"points": [[x, y - r], [to, y - r]]})),
            ("sketch.arc.three_point", json!({"start": [to, y - r], "through": [to + r, y], "end": [to, y + r]})),
            ("sketch.line", json!({"points": [[to, y + r], [x, y + r]]})),
            ("sketch.arc.three_point", json!({"start": [x, y + r], "through": [x - r, y], "end": [x, y - r]})),
        ]
    };
    let circle = |x: f64, y: f64, r: f64| vec![("sketch.circle.center", json!({"center": [x, y], "radius": r}))];
    let corners = [[13.911713442741004, 26.097231495004703], [20.299713442741, 30.139231495004704]];
    let y = 28.866459914355563;
    let cases = [
        (
            [
                slot(41.70100721075212, y, 46.92800721075212, 1.584),
                circle(34.66700721075212, y, 5.45),
                circle(34.66700721075212, 20.22545991435556, 3.191),
            ]
            .concat(),
            PI * (1.584 * 1.584 + 5.45 * 5.45 + 3.191 * 3.191) + 2.0 * 1.584 * 5.227,
        ),
        (
            [
                vec![("sketch.rectangle.two_point", json!({"p0": corners[0], "p1": corners[1]}))],
                circle(8.291713442741003, 28.118231495004704, 5.62),
                circle(8.173730560174375, 38.475559530720346, 4.738),
            ]
            .concat(),
            6.388 * 4.042 + PI * (5.62 * 5.62 + 4.738 * 4.738),
        ),
        ([slot(20.0, 20.0, 40.0, 3.0), circle(29.0, 27.0, 4.0)].concat(), PI * 25.0 + 120.0),
    ];
    for (i, (holes, area)) in cases.into_iter().enumerate() {
        let mut plate = crate::session();
        let run = |s: &mut Session, name: &str, params: &Value| {
            s.execute(name, params).unwrap_or_else(|e| panic!("{i} {name} {params}: {e}"));
        };
        run(&mut plate, "sketch.create", &json!({"plane": "XY", "name": "S"}));
        run(&mut plate, "sketch.rectangle.two_point", &json!({"p0": [0, 0], "p1": [70, 44]}));
        for (command, params) in &holes {
            run(&mut plate, command, params);
        }
        run(&mut plate, "sketch.finish", &json!({}));
        run(
            &mut plate,
            "solid.extrude",
            &json!({"sketch": "S", "distance": 5, "operation": "new", "body_name": "P", "profiles": [{"point": [69.7, 0.3]}]}),
        );
        let left = 3080.0 - area;
        let check = |s: &Session, what: &str, body: &str, want: f64| {
            let got = volume(s, body);
            assert!((got - want).abs() < 1e-6 * want, "{i} {what}: {got}, not {want}");
        };
        check(&plate, "plate", "P", 5.0 * left);
        let mut s = plate.scratch();
        run(&mut s, "solid.extrude", &json!({"face": [69.7, 0.3, 5], "distance": 3, "operation": "new", "body_name": "N"}));
        check(&s, "new body", "N", 3.0 * left);
        run(&mut plate, "solid.press_pull", &json!({"face": [69.7, 0.3, 5], "distance": 3}));
        check(&plate, "pulled", "P", 8.0 * left);
    }
}

/// A plate with two holes whose walls are each cut where they touch, at (-8, 6): the wall of one
/// was joined to the other's there, and its Shell was refused with "the walls would meet along a
/// line". The points are written out in full, as their last digits decided it. The floor of the
/// hollow plate is as thick as its wall, and its walls stand on that between the outline moved in
/// and the holes grown by the wall.
#[test]
#[allow(clippy::excessive_precision, clippy::unreadable_literal)]
fn a_plate_with_touching_holes_cut_at_the_same_line_is_shelled() {
    use cad_geom::det::DetMath;
    use std::f64::consts::PI;
    let holes: [[f64; 3]; 5] = [[0.0, 0.0, 2.0], [-8.0, 0.0, 6.0], [-19.0, 0.0, 5.0], [-8.0, 8.5, 2.5], [-12.5, 8.5, 2.0]];
    let arcs: [[[f64; 2]; 3]; 18] = [
        [[2.0, 0.0], [1.0000000000000002, 1.7320508075688772], [-0.9999999999999996, 1.7320508075688774]],
        [[-0.9999999999999996, 1.7320508075688774], [-2.0, 2.4492935982947064e-16], [-1.0000000000000009, -1.7320508075688767]],
        [[-1.0000000000000009, -1.7320508075688767], [0.9999999999999987, -1.732050807568878], [2.0, 0.0]],
        [[-8.0, 6.000000000000001], [-13.196152422706632, 3.0000000000000027], [-13.196152422706632, -2.9999999999999973]],
        [[-13.196152422706632, -2.9999999999999973], [-8.000000000000002, -5.999999999999999], [-2.8038475772933698, -3.0000000000000018]],
        [[-2.8038475772933698, -3.0000000000000018], [-2.803847577293366, 2.9999999999999964], [-8.0, 6.000000000000001]],
        [[-17.771585913601506, 4.846751368941653], [-21.55855082910637, 4.295790690301279], [-23.84675136894165, 1.228414086398497]],
        [[-23.84675136894165, 1.228414086398497], [-23.295790690301274, -2.558550829106367], [-20.228414086398494, -4.846751368941646]],
        [[-20.228414086398494, -4.846751368941646], [-16.44144917089363, -4.295790690301273], [-14.15324863105835, -1.2284140863984931]],
        [[-14.15324863105835, -1.2284140863984931], [-14.704209309698724, 2.558550829106371], [-17.771585913601506, 4.846751368941653]],
        [[-6.220063447790279, 10.255512993431772], [-7.982729935967403, 10.999940348265998], [-9.755512993431768, 10.279936552209723]],
        [[-9.755512993431768, 10.279936552209723], [-10.499940348265994, 8.517270064032598], [-9.779936552209719, 6.744487006568232]],
        [[-9.779936552209719, 6.744487006568232], [-8.017270064032596, 6.000059651734006], [-6.24448700656823, 6.720063447790281]],
        [[-6.24448700656823, 6.720063447790281], [-5.500059651734003, 8.482729935967404], [-6.220063447790279, 10.255512993431772]],
        [[-10.5, 8.500000000000002], [-11.085786437626904, 9.914213562373096], [-12.5, 10.500000000000002]],
        [[-12.5, 10.500000000000002], [-13.914213562373096, 9.914213562373098], [-14.5, 8.500000000000002]],
        [[-14.5, 8.500000000000002], [-13.914213562373096, 7.085786437626907], [-12.5, 6.500000000000002]],
        [[-12.5, 6.500000000000002], [-11.085786437626906, 7.085786437626906], [-10.5, 8.500000000000002]],
    ];
    let touching = [(0, 1), (1, 2), (1, 3), (3, 4)];
    let mut s = crate::session();
    s.execute("sketch.create", &json!({"plane": "XY", "name": "S"})).unwrap();
    s.execute("sketch.line", &json!({"points": [[-27, -9], [5, -9], [5, 14], [-27, 14], [-27, -9]], "infer": false})).unwrap();
    for [start, through, end] in arcs {
        s.execute("sketch.arc.three_point", &json!({"start": start, "through": through, "end": end})).unwrap();
    }
    s.execute("sketch.finish", &json!({})).unwrap();
    s.execute("solid.extrude", &json!({"sketch": "S", "distance": 5, "operation": "new", "body_name": "P"})).unwrap();
    let round = |grown: f64| holes.iter().map(|h| PI * (h[2] + grown) * (h[2] + grown)).sum::<f64>();
    let area = 32.0 * 23.0 - round(0.0);
    assert!((volume(&s, "P") - 5.0 * area).abs() < 1e-6 * area);
    let wall = 0.5;
    s.execute("solid.shell", &json!({"faces": [[-26.3, -8.3, 5]], "thickness": wall})).unwrap();
    // what two grown holes share
    let shared: f64 = touching
        .iter()
        .map(|&(i, j)| {
            let ([x, y, r], [u, v, q]) = (holes[i], holes[j]);
            let (r, q, d) = (r + wall, q + wall, (u - x).det_hypot(v - y));
            let (a, b) = ((d * d + r * r - q * q) / (2.0 * d), (d * d + q * q - r * r) / (2.0 * d));
            r * r * (a / r).det_acos() + q * q * (b / q).det_acos() - d * (r * r - a * a).sqrt()
        })
        .sum();
    let room = (32.0 - 2.0 * wall) * (23.0 - 2.0 * wall) - round(wall) + shared;
    let want = 5.0 * area - (5.0 - wall) * room;
    let got = volume(&s, "P");
    assert!((got - want).abs() < 1e-6 * want, "{got}, not {want}");
}

/// Rings whose bore touches the disc's wall from inside, at (radius, 0): the top is moved up. The
/// walls of the disc and the bore leave the line where they touch in one direction, as those of two
/// holes side by side do, but they belong together there, and joined as in two holes the move was
/// refused. The two rings failed one after the other, by different rules.
#[test]
#[allow(clippy::excessive_precision, clippy::unreadable_literal)]
fn a_ring_with_a_bore_that_touches_its_wall_is_pulled() {
    use std::f64::consts::PI;
    for [radius, height, bore, x, up] in [
        [4.04_f64, 4.127, 2.607, 1.4329999999999998, 1.428],
        [2.909318523502869, 4.827708362397066, 1.749523105516593, 1.159795417986276, 1.238699331641705],
    ] {
        let mut s = crate::session();
        s.execute("solid.cylinder", &json!({"base": [0, 0, 0], "radius": radius, "height": height, "operation": "new", "body_name": "P"})).unwrap();
        let hole = json!({"base": [x, 0, -1], "radius": bore, "height": height + 2.0, "operation": "cut", "targets": ["P"]});
        s.execute("solid.cylinder", &hole).unwrap();
        let area = PI * (radius * radius - bore * bore);
        let part = volume(&s, "P");
        assert!((part - area * height).abs() < 1e-6 * part, "{radius}: {part}");
        for d in [up, 0.3, 3.0] {
            let mut s = s.scratch();
            s.execute("solid.offset_face", &json!({"body": "P", "faces": [[-bore, 0, height]], "distance": d}))
                .unwrap_or_else(|e| panic!("{radius} by {d}: {e}"));
            let (got, want) = (volume(&s, "P"), area * (height + d));
            assert!((got - want).abs() < 1e-6 * want, "{radius} by {d}: {got}, not {want}");
        }
    }
}
