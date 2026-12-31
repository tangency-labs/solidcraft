//! `sketch.draft_curve`: the curves along which faces have a draft angle to the pull direction,
//! against closed forms. A ball of radius r has the angle a on the circle at height `r sin a`, of
//! radius `r cos a`; a cylinder lying across the pull on two lines at that height, `r cos a` to
//! each side; a round of radius r between a wall and a top on `r - r sin a` under the top.

use std::f64::consts::{PI, TAU};

use cad_geom::det::DetMath;
use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_doc::Document;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::eval::CurveEval as _;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

/// The exact pieces of each 3D curve of the sketch `name`, as `n` steps along each: point and
/// unit tangent.
fn curves_of(s: &Session, name: &str, n: usize) -> Vec<Vec<Vec<(Vec3, Vec3)>>> {
    let st = s.model.state();
    let ss = st.sketches.iter().find(|ss| ss.name == name).unwrap();
    let wires = ss.sketch.wires.iter();
    wires
        .map(|w| {
            assert!(!w.exact.is_empty(), "an exact curve");
            w.exact
                .iter()
                .map(|piece| {
                    let e = solidcraft_kernel::record_curve(&piece.curve).unwrap();
                    let [a, b] = piece.interval;
                    let at = |k: usize| a + (b - a) * k as f64 / n as f64;
                    (0..=n).map(|k| e.derivs(at(k)).unwrap()).collect()
                })
                .collect()
        })
        .collect()
}

fn points_of(s: &Session, name: &str, n: usize) -> Vec<Vec<Vec3>> {
    curves_of(s, name, n).into_iter().map(|w| w.into_iter().flatten().map(|(p, _)| p).collect()).collect()
}

/// The length of a sampled curve, by its chords.
fn length(points: &[Vec3]) -> f64 {
    points.windows(2).map(|w| w[0].dist(w[1])).sum()
}

fn closes(points: &[Vec3]) -> bool {
    points[0].dist(points[points.len() - 1]) < 1e-6
}

/// No gap between the pieces of a curve.
fn joined(points: &[Vec<(Vec3, Vec3)>]) -> bool {
    points.windows(2).all(|w| w[0].last().unwrap().0.dist(w[1][0].0) < 1e-6)
}

/// Every point of the curves is within 0.001 mm of a face of `body`, and a face there (two where the
/// curve ends on an edge) has the angle within 0.01 degrees, measured as Draft Analysis shows it:
/// the arc sine of the outward normal along the pull.
fn has_the_angle(s: &Session, name: &str, body: &str, pull: Vec3, degrees: f64) {
    let st = s.model.state();
    let body = &st.body(body).unwrap().body;
    let pull = pull * (1.0 / pull.len());
    let mut seen = 0;
    for p in points_of(s, name, 24).into_iter().flatten() {
        let faces = body.faces_within(p, 1e-3).unwrap();
        assert!(!faces.is_empty(), "{p:?} is off the body");
        let angles: Vec<f64> = (faces.iter())
            .filter_map(|&(face, _)| {
                let foot = body.point_lies_on_face(face, p, 1e-3).unwrap()?;
                Some(body.face_normal_at(face, foot).unwrap()?.dot(pull).clamp(-1.0, 1.0).det_asin().to_degrees())
            })
            .collect();
        assert!(angles.iter().any(|a| (a - degrees).abs() < 0.01), "{p:?}: {angles:?}, not {degrees}");
        seen += 1;
    }
    assert!(seen > 20, "{seen} points");
}

fn sketch(s: &mut Session, name: &str) {
    run(s, "sketch.create", json!({"plane": "XY", "name": name}));
}

fn ball(s: &mut Session) {
    run(s, "solid.sphere", json!({"radius": 10, "center": [0, 0, 0], "body_name": "Ball"}));
    sketch(s, "Lines");
}

fn bar(s: &mut Session) {
    run(s, "solid.cylinder", json!({"radius": 10, "height": 40, "base": [0, 0, 0], "axis": "X", "body_name": "Bar"}));
}

/// The issue's table: the ball's row, and its circle under the middle at -30 degrees.
#[test]
fn a_ball_has_a_circle() {
    for (degrees, z, radius, long) in [(0.0, 0.0, 10.0, 62.832), (30.0, 5.0, 8.660, 54.414), (-30.0, -5.0, 8.660, 54.414)] {
        let mut s = crate::session();
        ball(&mut s);
        let r = run(&mut s, "sketch.draft_curve", json!({"faces": [[10, 0, 0]], "body": "Ball", "pull": [0, 0, 1], "angle": degrees}));
        assert_eq!(r["wires"].as_array().unwrap().len(), 1, "{r}");
        assert_eq!((&r["everywhere"], &r["nowhere"], &r["unclear"]), (&json!([]), &json!([]), &json!([])));
        let made = points_of(&s, "Lines", 2000);
        assert_eq!(made.len(), 1);
        assert!(closes(&made[0]));
        assert!((length(&made[0]) - long).abs() < 1e-3, "{}", length(&made[0]));
        for p in &made[0] {
            assert!((p.z - z).abs() < 1e-3 && (p.x.det_hypot(p.y) - radius).abs() < 1e-3, "{p:?}");
        }
        has_the_angle(&s, "Lines", "Ball", Vec3::Z, degrees);
    }
}

#[test]
fn a_lying_cylinder_has_two_lines() {
    for (degrees, z, y) in [(0.0, 0.0, 10.0), (30.0, 5.0, 8.660)] {
        let mut s = crate::session();
        bar(&mut s);
        sketch(&mut s, "Lines");
        let r = run(&mut s, "sketch.draft_curve", json!({"faces": [[20, 0, 10], [20, 0, -10]], "body": "Bar", "angle": degrees}));
        assert_eq!(r["wires"].as_array().unwrap().len(), 2, "{r}");
        let mut sides: Vec<f64> = Vec::new();
        for line in points_of(&s, "Lines", 40) {
            assert!((length(&line) - 40.0).abs() < 1e-3);
            assert!(line.iter().all(|p| (p.z - z).abs() < 1e-3 && (p.y.abs() - y).abs() < 1e-3), "{line:?}");
            sides.push(line[0].y);
        }
        assert!(sides[0] * sides[1] < 0.0, "one on each side: {sides:?}");
        has_the_angle(&s, "Lines", "Bar", Vec3::Z, degrees);
    }
}

/// A cone with its walls at 30 degrees to the axis has that angle everywhere: no curve, the reason
/// names the face, and the design stays as it was. At another angle none of it is reached.
#[test]
fn faces_without_a_curve_are_named_and_leave_the_sketch_as_it_was() {
    let mut s = crate::session();
    let high = 10.0 * 3.0_f64.sqrt();
    run(&mut s, "solid.cone", json!({"radius": 20, "top_radius": 10, "height": high, "body_name": "Cone"}));
    sketch(&mut s, "Lines");
    let wall = [15.0, 0.0, high / 2.0];
    let saved = s.doc.to_json();
    for (degrees, said) in [(30.0, "has this angle everywhere"), (31.0, "doesn't reach this angle")] {
        let e = s.execute("sketch.draft_curve", &json!({"faces": [wall], "body": "Cone", "angle": degrees})).unwrap_err().to_string();
        assert!(e.contains(said), "{e}");
        assert_eq!(s.doc.to_json(), saved, "{e}");
    }
    let e = s.execute("sketch.draft_curve", &json!({"faces": [wall, [0, 0, high]], "body": "Cone", "angle": 30})).unwrap_err().to_string();
    assert!(e.contains("has this angle everywhere; ") && e.contains("doesn't reach this angle"), "{e}");
}

/// A block 60 x 40 x 20 with its upright edges rounded at 5 and its top edge all round at 3.
fn rounded_block(s: &mut Session) {
    run(s, "solid.box", json!({"length": 60, "width": 40, "height": 20, "corner": [0, 0, 0], "body_name": "Block"}));
    run(s, "solid.fillet", json!({"edges": [[0, 0, 10], [60, 0, 10], [60, 40, 10], [0, 40, 10]], "radius": 5}));
    run(s, "solid.fillet", json!({"edges": [[30, 0, 20]], "radius": 3}));
}

/// Every face of the block's top round: over the four sides and the four corners.
fn top_round() -> Vec<[f64; 3]> {
    // The middle of the round, 45 degrees: 3 - 3/√2 in from the walls and under the top.
    let d = 3.0 - 3.0 / 2.0_f64.sqrt();
    let corner = |x: f64, y: f64, sx: f64, sy: f64| {
        let r = (5.0 - d) / 2.0_f64.sqrt();
        [x + sx * r, y + sy * r, 20.0 - d]
    };
    vec![
        [30.0, d, 20.0 - d],
        [60.0 - d, 20.0, 20.0 - d],
        [30.0, 40.0 - d, 20.0 - d],
        [d, 20.0, 20.0 - d],
        corner(5.0, 5.0, -1.0, -1.0),
        corner(55.0, 5.0, 1.0, -1.0),
        corner(55.0, 35.0, 1.0, 1.0),
        corner(5.0, 35.0, -1.0, 1.0),
    ]
}

/// The curve runs on over the edges of eight tangent faces, as one closed curve without a gap or a
/// corner: at the angle a it is `3 - 3 sin a` under the top and `3 - 3 cos a` in from the walls.
#[test]
fn over_tangent_faces_the_curve_is_one() {
    for degrees in [30.0_f64, 60.0] {
        let mut s = crate::session();
        rounded_block(&mut s);
        sketch(&mut s, "Lines");
        let r = run(&mut s, "sketch.draft_curve", json!({"faces": top_round(), "body": "Block", "angle": degrees}));
        assert_eq!(r["wires"].as_array().unwrap().len(), 1, "{r}");
        let (sin, cos) = degrees.to_radians().det_sin_cos();
        let made = curves_of(&s, "Lines", 400);
        assert!(joined(&made[0]));
        for w in made[0].windows(2) {
            let (a, b) = (w[0].last().unwrap().1, w[1][0].1);
            assert!((a.dot(b) / (a.len() * b.len()) - 1.0).abs() < 1e-6, "a corner between {a:?} and {b:?}");
        }
        let points: Vec<Vec3> = made[0].iter().flatten().map(|(p, _)| *p).collect();
        assert!(closes(&points));
        assert!(points.iter().all(|p| (p.z - (17.0 + 3.0 * sin)).abs() < 1e-3));
        // Four sides of 50 and 30, and a whole turn of the corners' radius 5 less the way in.
        let want = 2.0 * (50.0 + 30.0) + TAU * (5.0 - (3.0 - 3.0 * cos));
        assert!((length(&points) - want).abs() < 1e-3, "{} not {want}", length(&points));
        has_the_angle(&s, "Lines", "Block", Vec3::Z, degrees);
    }
}

/// With the walls too, at 0 degrees the curve is where the round begins, and the walls are named as
/// having the angle everywhere; the top never reaches it.
#[test]
fn a_reply_names_the_faces_without_a_curve() {
    let mut s = crate::session();
    rounded_block(&mut s);
    sketch(&mut s, "Lines");
    let mut faces = top_round();
    faces.extend([[30.0, 0.0, 10.0], [30.0, 20.0, 20.0]]);
    let r = run(&mut s, "sketch.draft_curve", json!({"faces": faces, "body": "Block", "angle": 0}));
    let at = |key: &str| r[key].as_array().unwrap().iter().map(|f| f["at"].clone()).collect::<Vec<_>>();
    assert_eq!(at("everywhere"), [json!([30.0, 0.0, 10.0])], "{r}");
    assert_eq!(at("nowhere"), [json!([30.0, 20.0, 20.0])], "{r}");
    assert!(r["everywhere"][0]["name"].as_str().is_some_and(|n| !n.is_empty()), "{r}");
    let made = points_of(&s, "Lines", 10);
    assert_eq!(made.len(), 1);
    assert!(closes(&made[0]) && made[0].iter().all(|p| (p.z - 17.0).abs() < 1e-3));
}

/// A torus about the pull has two circles: on the outside of its tube and on the inside, both
/// `8 sin a` over the middle, `30 ± 8 cos a` round.
#[test]
fn a_torus_has_both_circles() {
    let mut s = crate::session();
    run(&mut s, "solid.torus", json!({"major": 30, "minor": 8, "body_name": "Ring"}));
    let middle = {
        let st = s.model.state();
        let bounds = st.body("Ring").unwrap().body.exact_bounds().unwrap();
        (bounds.min.z + bounds.max.z) / 2.0
    };
    sketch(&mut s, "Lines");
    let r = run(&mut s, "sketch.draft_curve", json!({"faces": [[38, 0, middle], [22, 0, middle]], "body": "Ring", "angle": 25}));
    assert_eq!(r["wires"].as_array().unwrap().len(), 2, "{r}");
    let (sin, cos) = 25.0_f64.to_radians().det_sin_cos();
    let mut radii: Vec<f64> = Vec::new();
    for circle in points_of(&s, "Lines", 200) {
        assert!(closes(&circle));
        let radius = circle[0].x.det_hypot(circle[0].y);
        assert!(circle.iter().all(|p| (p.z - middle - 8.0 * sin).abs() < 1e-3 && (p.x.det_hypot(p.y) - radius).abs() < 1e-3));
        radii.push(radius);
    }
    radii.sort_by(f64::total_cmp);
    assert!((radii[0] - (30.0 - 8.0 * cos)).abs() < 1e-3 && (radii[1] - (30.0 + 8.0 * cos)).abs() < 1e-3, "{radii:?}");
    has_the_angle(&s, "Lines", "Ring", Vec3::Z, 25.0);
}

/// A spline face: the parabola `h (1 - x² / a²)`, a = 20 and h = 10, as a cubic, extruded square to
/// it. Its slope is `2 h x / a²`, so it has the angle d at `x = ± a² / (2 h tan d)`: two lines.
#[test]
fn a_spline_face_has_its_two_lines() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Arch"}));
    // The quadratic (-20, 0), (0, 20), (20, 0) raised to degree 3.
    let third = 1.0 / 3.0;
    run(&mut s, "sketch.spline.control_point", json!({"points": [[-20, 0], [-20.0 * third, 40.0 * third], [20.0 * third, 40.0 * third], [20, 0]]}));
    run(&mut s, "sketch.line", json!({"points": [[-20, 0], [20, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Arch", "distance": 30, "body_name": "Arch body"}));
    // The way up of an XZ sketch is the app's to choose: the pull goes out of the arch's top.
    let (middle, up) = {
        let st = s.model.state();
        let bounds = st.body("Arch body").unwrap().body.exact_bounds().unwrap();
        ((bounds.min.y + bounds.max.y) / 2.0, if bounds.max.z > 5.0 { 1.0 } else { -1.0 })
    };
    sketch(&mut s, "Lines");
    let r = run(&mut s, "sketch.draft_curve", json!({"faces": [[0, middle, 10.0 * up]], "body": "Arch body", "pull": [0, 0, up], "angle": 60}));
    assert_eq!(r["wires"].as_array().unwrap().len(), 2, "{r}");
    let x = 400.0 / (20.0 * 3.0_f64.sqrt());
    for line in points_of(&s, "Lines", 60) {
        assert!((length(&line) - 30.0).abs() < 1e-3);
        for p in &line {
            assert!((p.x.abs() - x).abs() < 1e-3 && (p.z * up - 10.0 * (1.0 - x * x / 400.0)).abs() < 1e-3, "{p:?}");
        }
    }
    has_the_angle(&s, "Lines", "Arch body", Vec3::Z * up, 60.0);
}

/// Either side of the curve is on its own side of the border Draft Analysis draws: its colour turns
/// where the arc sine of the normal along the pull passes the angle.
#[test]
fn the_curve_is_the_border_draft_analysis_shows() {
    let mut s = crate::session();
    run(&mut s, "solid.torus", json!({"major": 30, "minor": 8, "body_name": "Ring"}));
    sketch(&mut s, "Lines");
    let pull = Vec3::new(1.0, 2.0, 3.0);
    let r = run(&mut s, "sketch.draft_curve", json!({"faces": [[38, 0, 0]], "body": "Ring", "pull": [1, 2, 3], "angle": 20}));
    assert_eq!(r["unclear"], json!([]), "{r}");
    has_the_angle(&s, "Lines", "Ring", pull, 20.0);
    let st = s.model.state();
    let body = &st.body("Ring").unwrap().body;
    let along = pull * (1.0 / pull.len());
    let angle_at = |p: Vec3| {
        let (_, face) = body.nearest_face(p).unwrap();
        let foot = body.point_lies_on_face(face, p, 1.0).unwrap().unwrap();
        body.face_normal_at(face, foot).unwrap().map(|n| n.dot(along).clamp(-1.0, 1.0).det_asin().to_degrees())
    };
    let mut crossed = 0;
    for (p, t) in curves_of(&s, "Lines", 24).into_iter().flatten().flatten() {
        let (_, face) = body.nearest_face(p).unwrap();
        let foot = body.point_lies_on_face(face, p, 1e-3).unwrap().unwrap();
        let Some(n) = body.face_normal_at(face, foot).unwrap() else { continue };
        // 0.2 mm to each side along the face, square to the curve.
        let side = t.cross(n);
        let side = side * (0.2 / side.len());
        let (Some(a), Some(b)) = (angle_at(p + side), angle_at(p - side)) else { continue };
        assert!((a - 20.0) * (b - 20.0) < 0.0, "{p:?}: {a} and {b}");
        crossed += 1;
    }
    assert!(crossed > 40, "{crossed}");
}

/// The curve is a link of the sketch: the ball made ⌀30 has its 30 degree circle at z = 7.5, also
/// once the design is saved and opened, and the curve keeps its id.
#[test]
fn the_curve_follows_the_body_and_a_saved_design() {
    let mut s = crate::session();
    ball(&mut s);
    let r = run(&mut s, "sketch.draft_curve", json!({"faces": [[10, 0, 0]], "body": "Ball", "angle": 30}));
    run(&mut s, "sketch.finish", json!({}));
    let feature = s.doc.features[0].name.clone();
    run(&mut s, "timeline.edit", json!({"feature": feature, "set": {"radius": "15"}}));
    let check = |s: &Session| {
        let made = points_of(s, "Lines", 200);
        assert_eq!(made.len(), 1);
        for p in &made[0] {
            assert!((p.z - 7.5).abs() < 1e-3 && (p.x.det_hypot(p.y) - 7.5 * 3.0_f64.sqrt()).abs() < 1e-3, "{p:?}");
        }
        let st = s.model.state();
        let ss = st.sketches.iter().find(|ss| ss.name == "Lines").unwrap();
        assert_eq!(json!(ss.sketch.wires[0].id), r["wires"][0]);
        let warning = s.model.result(ss.feature).and_then(|r| r.warning.clone());
        assert_eq!(warning, None);
    };
    check(&s);
    let opened = Session::new(Document::from_json(&s.doc.to_json()).unwrap());
    check(&opened);
}

/// `link` changes the curve in place, and one undo takes the change back.
#[test]
fn a_link_is_changed_in_place() {
    let mut s = crate::session();
    ball(&mut s);
    let r = run(&mut s, "sketch.draft_curve", json!({"faces": [[10, 0, 0]], "body": "Ball", "angle": 30}));
    let e = run(&mut s, "sketch.draft_curve", json!({"faces": [[10, 0, 0]], "body": "Ball", "angle": -30, "link": r["link"]}));
    assert_eq!((&e["link"], &e["wires"]), (&r["link"], &r["wires"]));
    let height = |s: &Session| points_of(s, "Lines", 4)[0][0].z;
    assert!((height(&s) + 5.0).abs() < 1e-3);
    run(&mut s, "edit.undo", json!({}));
    assert!((height(&s) - 5.0).abs() < 1e-3);
    // An edit that leaves no curve is refused and keeps the one there is.
    let saved = s.doc.to_json();
    assert!(s.execute("sketch.draft_curve", &json!({"faces": [[10, 0, 0]], "angle": 30, "link": "nothing"})).is_err());
    assert_eq!(s.doc.to_json(), saved);
}

/// A sketch in one component and the ball in another that has been moved: the circle is where the
/// ball is shown.
#[test]
fn a_moved_parts_curve_is_where_the_part_is_shown() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part", "parent": "root", "grounded": true}));
    let part = s.doc.occurrence_of(s.doc.find_component("Part").unwrap()).unwrap().id;
    run(&mut s, "solid.sphere", json!({"radius": 10, "center": [0, 0, 0], "body_name": "Ball"}));
    run(&mut s, "occurrence.move", json!({"occurrence": part, "translate": [100, 0, 20], "move_grounded": true}));
    run(&mut s, "component.create", json!({"name": "Work", "parent": "root", "grounded": true}));
    sketch(&mut s, "Lines");
    let r = run(&mut s, "sketch.draft_curve", json!({"faces": [[110, 0, 20]], "body": "Ball", "angle": 30}));
    assert_eq!(r["wires"].as_array().unwrap().len(), 1, "{r}");
    for p in &points_of(&s, "Lines", 60)[0] {
        assert!((p.z - 25.0).abs() < 1e-3 && ((p.x - 100.0).det_hypot(p.y) - 75.0_f64.sqrt()).abs() < 1e-3, "{p:?}");
    }
}

/// A part with a ball at its origin and a sketch of its own, moved by (100, 0, 20) and, `turned`, by 90
/// degrees about the world's X: the part's (x, y, z) is then shown at (100 + x, -z, 20 + y).
fn part_with_its_own_sketch(turned: bool) -> Session {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part", "parent": "root", "grounded": true}));
    let part = s.doc.occurrence_of(s.doc.find_component("Part").unwrap()).unwrap().id;
    run(&mut s, "solid.sphere", json!({"radius": 10, "center": [0, 0, 0], "body_name": "Ball"}));
    let mut to = json!({"occurrence": part, "translate": [100, 0, 20], "move_grounded": true});
    if turned {
        to["axis"] = json!([1, 0, 0]);
        to["angle"] = json!("90 deg");
    }
    run(&mut s, "occurrence.move", to);
    sketch(&mut s, "Lines");
    s
}

/// The one link of the sketch being edited, as stored.
fn stored(s: &Session) -> (String, solidcraft_sketch::LinkSource) {
    let sk = s.doc.sketch(s.active_sketch.unwrap()).unwrap();
    assert_eq!(sk.links.len(), 1);
    (sk.links[0].id.clone(), sk.links[0].source.clone())
}

/// The pull is a direction of the world however it is written, also in a sketch of a part that has
/// been moved or turned: Z, `[0, 0, 1]` and none at all are one direction, and the ball's circle at 30
/// degrees is 5 over its middle as it is shown.
#[test]
fn a_pull_by_name_by_numbers_or_none_is_the_worlds() {
    for turned in [false, true] {
        let mut sources = Vec::new();
        for pull in [json!([0, 0, 1]), json!("Z"), json!(" z "), json!({"x": 0, "y": 0, "z": 2}), Value::Null, json!("none")] {
            let mut s = part_with_its_own_sketch(turned);
            let mut p = json!({"faces": [[110, 0, 20]], "body": "Ball", "angle": 30, "pull": pull});
            if pull == json!("none") {
                p.as_object_mut().unwrap().remove("pull");
            }
            run(&mut s, "sketch.draft_curve", p);
            for q in &points_of(&s, "Lines", 40)[0] {
                // Up in the world is the turned part's y.
                let (up, side) = if turned { (q.y, q.z) } else { (q.z, q.y) };
                assert!((up - 5.0).abs() < 1e-4 && (q.x.det_hypot(side) - 75.0_f64.sqrt()).abs() < 1e-4, "{turned} {pull}: {q:?}");
            }
            sources.push(stored(&s).1);
        }
        assert!(sources.iter().all(|x| *x == sources[0]), "{turned}: {sources:?}");
        // The other axes too: X stays X in both, the world's Y is the turned part's -z.
        let mut s = part_with_its_own_sketch(turned);
        run(&mut s, "sketch.draft_curve", json!({"faces": [[110, 0, 20]], "body": "Ball", "angle": 30, "pull": "Y"}));
        for q in &points_of(&s, "Lines", 40)[0] {
            let along = if turned { -q.z } else { q.y };
            assert!((along - 5.0).abs() < 1e-4, "{turned}: {q:?}");
        }
        assert!(s.execute("sketch.draft_curve", &json!({"faces": [[110, 0, 20]], "body": "Ball", "pull": "up"})).is_err());
    }
}

/// An edit that gives the same faces and the same pull in the world keeps the stored ones to the
/// last digit, however often, in a part that is moved, turned or both by crooked values.
#[test]
fn an_edit_without_a_change_keeps_what_is_stored() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part", "parent": "root", "grounded": true}));
    let part = s.doc.occurrence_of(s.doc.find_component("Part").unwrap()).unwrap().id;
    run(&mut s, "solid.sphere", json!({"radius": 10, "center": [0, 0, 0], "body_name": "Ball"}));
    let to = json!({"occurrence": part, "translate": [1234.567, -0.1, 20.3], "axis": [1, 2, 3], "angle": "37 deg", "move_grounded": true});
    run(&mut s, "occurrence.move", to);
    sketch(&mut s, "Lines");
    let frame = s.doc.component_transform(s.doc.find_component("Part").unwrap());
    let shown = |p: Vec3| solidcraft_doc::apply_point(&frame, p);
    let turned = |v: Vec3| solidcraft_doc::apply_vector(&frame, v);
    // Three points on the ball in the part, and a slanted pull.
    let spots = [Vec3::new(6.0, 0.0, 8.0), Vec3::new(0.0, -10.0, 0.0), Vec3::new(-4.8, 3.6, 8.0)].map(shown);
    let pull = Vec3::new(0.3, -0.7, 0.9);
    let point = |p: Vec3| json!([p.x, p.y, p.z]);
    run(&mut s, "sketch.draft_curve", json!({"faces": spots.map(point), "body": "Ball", "angle": 30, "pull": point(pull)}));
    let (link, first) = stored(&s);
    let curve = points_of(&s, "Lines", 16);
    for _ in 0..5 {
        let solidcraft_sketch::LinkSource::DraftCurve { faces, pull, .. } = stored(&s).1 else { panic!() };
        let faces: Vec<Value> = faces.iter().map(|p| point(shown(*p))).collect();
        run(&mut s, "sketch.draft_curve", json!({"faces": faces, "body": "Ball", "angle": 30, "pull": point(turned(pull)), "link": link}));
        assert_eq!(stored(&s), (link.clone(), first.clone()));
        assert_eq!(points_of(&s, "Lines", 16), curve);
    }
    // A change is one, a small one too.
    let near = Vec3::new(pull.x + 1e-6, pull.y, pull.z);
    run(&mut s, "sketch.draft_curve", json!({"faces": spots.map(point), "body": "Ball", "angle": 30, "pull": point(near), "link": link}));
    assert_ne!(stored(&s).1, first);
}

/// Split Face takes the curve: the ball at 30 degrees falls into a cap `2 π r (r - 5)` and the rest.
#[test]
fn split_face_takes_the_curve() {
    let mut s = crate::session();
    ball(&mut s);
    let r = run(&mut s, "sketch.draft_curve", json!({"faces": [[10, 0, 0]], "body": "Ball", "angle": 30}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.split_face", json!({"faces": [[10, 0, 0]], "body": "Ball", "sketch": "Lines", "wires": r["wires"]}));
    let st = s.model.state();
    let body = &st.body("Ball").unwrap().body;
    // The faces of the cap, found on it all round.
    let on_cap = |k: i32| {
        let (sin, cos) = (TAU * f64::from(k) / 16.0 + 0.1).det_sin_cos();
        body.nearest_face(Vec3::new(6.0 * cos, 6.0 * sin, 8.0)).unwrap().1
    };
    let mut cap_faces: Vec<usize> = (0..16).map(on_cap).collect();
    cap_faces.sort_unstable();
    cap_faces.dedup();
    let area = |f: usize| body.face_area(f).unwrap().unwrap();
    let cap: f64 = cap_faces.iter().map(|f| area(*f)).sum();
    let whole: f64 = (0..body.face_count()).map(area).sum();
    assert!((cap - TAU * 10.0 * 5.0).abs() < 1e-3, "{cap}");
    assert!((whole - 4.0 * PI * 100.0).abs() < 1e-3, "{whole}");
}

#[test]
fn hostile_parameters_are_refused() {
    let mut s = crate::session();
    ball(&mut s);
    let saved = s.doc.to_json();
    for p in [
        json!({}),
        json!({"faces": []}),
        json!({"faces": [[10, 0]]}),
        json!({"faces": [[1e300, 0, 0]]}),
        json!({"faces": [[10, 0, 0]], "body": "Nothing"}),
        json!({"faces": [[10, 0, 0]], "pull": [0, 0, 0]}),
        json!({"faces": [[10, 0, 0]], "pull": "up"}),
        json!({"faces": [[10, 0, 0]], "angle": 90}),
        json!({"faces": [[10, 0, 0]], "angle": -90}),
        json!({"faces": [[10, 0, 0]], "angle": 1e300}),
        json!({"faces": [[10, 0, 0]], "angle": "steep"}),
        json!({"faces": [[10, 0, 0]], "link": ""}),
        json!({"faces": [[10, 0, 0]], "link": 3}),
    ] {
        assert!(s.execute("sketch.draft_curve", &p).is_err(), "{p}");
        assert_eq!(s.doc.to_json(), saved, "{p}: a refused curve changed the design");
    }
}
