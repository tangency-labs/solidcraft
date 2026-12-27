use super::*;
use cad_geom::det::DetMath;

/// A level sheet `Floor`, z = 0 over x from -30 to -5, `width` wide about y = 0, and an upright one,
/// `Wall`, on x = 0 over y from -30 to 30 and z from `foot` up 20. With `foot` 4 mm they stop 5 and 4
/// short of the line x = 0, z = 0. Leaves a sketch `Curve` open.
fn sheets(s: &mut Session, width: &str, foot: &str) {
    run(s, "parameters.add", json!({"name": "width", "expression": width}));
    run(s, "parameters.add", json!({"name": "foot", "expression": foot}));
    run(s, "sketch.create", json!({"plane": "XZ", "name": "F"}));
    run(s, "sketch.line", json!({"points": [[-30, 0], [-5, 0]]}));
    run(s, "sketch.finish", json!({}));
    run(s, "surface.extrude", json!({"sketch": "F", "curves": ["l1"], "distance": "width", "body_name": "Floor", "direction": "symmetric"}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "W"}));
    run(s, "sketch.line", json!({"points": [[0, -30], [0, 30]]}));
    run(s, "sketch.finish", json!({}));
    run(s, "surface.extrude", json!({"sketch": "W", "curves": ["l1"], "distance": 20, "start_offset": "foot", "body_name": "Wall"}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "Curve"}));
}

/// The ends' y of the curve of the sketch `Curve`, the lower first, and its wire's id: one curve, on
/// x = 0, z = 0 all along.
fn curve_of(s: &Session, what: &str) -> ([f64; 2], String) {
    let st = s.model.state();
    let sk = &st.sketches.iter().find(|k| k.name == "Curve").unwrap().sketch;
    assert!(sk.links.iter().all(|l| !l.lost), "{what}: the link is kept");
    let [wire] = sk.wires.as_slice() else { panic!("{what}: {} curves", sk.wires.len()) };
    assert!(wire.pts.iter().all(|p| p.x.abs().max(p.z.abs()) < 1e-5), "{what}: {:?}", wire.pts);
    let (p, q) = (wire.pts.first().unwrap().y, wire.pts.last().unwrap().y);
    ([p.min(q), p.max(q)], wire.id.clone())
}

fn runs(s: &Session, half: f64, what: &str) -> String {
    let ([from, to], id) = curve_of(s, what);
    assert!((from + half).abs().max((to - half).abs()) < 1e-5, "{what}: y from {from} to {to}, not {half} either way");
    id
}

/// Two sheets that stop short of each other are refused without `past_edge`, the design left as it was,
/// and meet along x = 0, z = 0 with it, whichever is given first: the same curve, as wide as the
/// narrower one.
#[test]
fn two_sheets_short_of_each_other_give_the_line_they_would_meet_along() {
    for (a, b) in [("Floor", "Wall"), ("Wall", "Floor")] {
        let mut s = Session::default();
        sheets(&mut s, "40 mm", "4 mm");
        for as_is in [json!({"a": {"body": a}, "b": {"body": b}}), json!({"a": {"body": a}, "b": {"body": b}, "past_edge": false})] {
            let e = s.execute("sketch.intersection_curve", &as_is).unwrap_err().to_string();
            assert!(e.contains("projects to nothing"), "{e}");
        }
        assert!(s.model.state().sketch(s.active_sketch.unwrap()).unwrap().sketch.links.is_empty());
        let r = run(&mut s, "sketch.intersection_curve", json!({"a": {"body": a}, "b": {"body": b}, "past_edge": true}));
        assert!(r.get("cut_at_edge").is_none(), "{r}");
        runs(&s, 20.0, a);
    }
}

/// A level sheet of a component moved by (0, 5, 3), so at z = 3 over x = -30…-5, y = -15…25, and an upright
/// one of the root on x = 0 over y = -20…20 from z = 5 up: they are continued where they stand, to the line
/// x = 0, z = 3 over y = -15…20, in a sketch whose plane is square to neither.
#[test]
fn sheets_are_continued_where_their_components_stand() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "F"}));
    run(&mut s, "sketch.line", json!({"points": [[-30, 0], [-5, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "F", "curves": ["l1"], "distance": 40, "body_name": "Floor", "direction": "symmetric"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [0, 5, 3]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "W"}));
    run(&mut s, "sketch.line", json!({"points": [[0, -20], [0, 20]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "W", "curves": ["l1"], "distance": 20, "start_offset": 5, "body_name": "Wall"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [3, 4, 5], "x_dir": [0.6, 0, 0.8], "y_dir": [0, 1, 0]}, "name": "Curve"}));
    run(&mut s, "sketch.intersection_curve", json!({"a": {"body": "Floor"}, "b": {"body": "Wall"}, "past_edge": true}));
    let st = s.model.state();
    let [wire] = st.sketch(s.active_sketch.unwrap()).unwrap().sketch.wires.as_slice() else { panic!("one curve") };
    assert!(wire.pts.iter().all(|p| p.x.abs().max((p.z - 3.0).abs()) < 1e-5), "{:?}", wire.pts);
    let (p, q) = (wire.pts.first().unwrap().y, wire.pts.last().unwrap().y);
    assert!((p.min(q) + 15.0).abs().max((p.max(q) - 20.0).abs()) < 1e-5, "y from {p} to {q}");
}

/// The curve follows a parameter: 40 wide, then 30, then with the wall crossing the floor's level
/// rather than short of it. It keeps its id throughout, through Undo and Redo, and saved and opened.
/// Without the option the link saves no `past_edge`.
#[test]
fn a_curve_past_the_edges_follows_a_parameter_and_is_saved() {
    let mut s = Session::default();
    sheets(&mut s, "40 mm", "4 mm");
    run(&mut s, "sketch.intersection_curve", json!({"a": {"body": "Floor"}, "b": {"body": "Wall"}, "past_edge": true}));
    run(&mut s, "sketch.finish", json!({}));
    let id = runs(&s, 20.0, "made");
    run(&mut s, "parameters.change", json!({"name": "width", "expression": "30 mm"}));
    assert_eq!(runs(&s, 15.0, "narrower"), id);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(runs(&s, 20.0, "undone"), id);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(runs(&s, 15.0, "redone"), id);
    run(&mut s, "parameters.change", json!({"name": "foot", "expression": "-6 mm"}));
    assert_eq!(runs(&s, 15.0, "only the floor short"), id);

    let saved = s.doc.to_json();
    assert_eq!(saved.matches("\"past_edge\"").count(), 1, "{saved}");
    let mut opened = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap());
    assert_eq!(runs(&opened, 15.0, "opened"), id);
    run(&mut opened, "parameters.change", json!({"name": "width", "expression": "50 mm"}));
    assert_eq!(runs(&opened, 25.0, "opened and wider"), id);
}

/// A sketch curve has no edge to continue past here, and `past_edge` is true or false: both refused,
/// and nothing is linked.
#[test]
fn past_edge_takes_bodies_and_faces_and_a_yes_or_no() {
    let mut s = Session::default();
    sheets(&mut s, "40 mm", "4 mm");
    let refused = |s: &mut Session, p: Value| s.execute("sketch.intersection_curve", &p).unwrap_err().to_string();
    let e = refused(&mut s, json!({"a": {"body": "Floor"}, "b": {"sketch": "W", "curve": "l1"}, "past_edge": true}));
    assert!(e.contains("continues bodies and faces"), "{e}");
    let e = refused(&mut s, json!({"a": {"body": "Floor"}, "b": {"body": "Wall"}, "past_edge": "yes"}));
    assert!(e.contains("past_edge"), "{e}");
    assert!(s.model.state().sketch(s.active_sketch.unwrap()).unwrap().sketch.links.is_empty());
}

/// A curve the option can't run on past every edge says so: a round wall (radius 20 about the origin, 60°
/// either way of x, from z = -2 up) with a notch in its foot, |y| < 5 up to z = 5, over the floor z = 0.
/// The notch's top faces the floor and can't be continued on the round surface, so the curve is the two
/// arcs beside it, and the reply names the link in `cut_at_edge`.
#[test]
fn a_curve_cut_short_at_an_edge_that_cant_run_on_is_told() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, -2], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "W"}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [10, -300f64.sqrt()], "sweep": 120}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "W", "curves": ["a1"], "distance": 24, "body_name": "Wall"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "N"}));
    run(&mut s, "sketch.line", json!({"points": [[-5, -5], [-5, 5], [5, 5], [5, -5]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.trim", json!({"body": "Wall", "curves": {"sketch": "N"}, "keep": [20, 0, 15]}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "F"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-40, -40], "p1": [40, 40]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.patch", json!({"sketch": "F", "body_name": "Floor"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Curve"}));
    let r = run(&mut s, "sketch.intersection_curve", json!({"a": {"body": "Wall"}, "b": {"body": "Floor"}, "past_edge": true}));
    let link = r["link"].as_str().unwrap();
    assert_eq!(r["cut_at_edge"], json!([link]), "{r}");
    let st = s.model.state();
    let wires = &st.sketch(s.active_sketch.unwrap()).unwrap().sketch.wires;
    assert_eq!(wires.len(), 2, "the arc on each side of the notch");
    for p in wires.iter().flat_map(|w| &w.pts) {
        assert!((p.x.det_hypot(p.y) - 20.0).abs().max(p.z.abs()) < 1e-3 && p.y.abs() > 5.0 - 1e-3, "{p:?}");
    }
}

/// `intersection-curve-0.72.0.sc` was saved by SolidCraft 0.72.0: a level sheet whose far side slants
/// across an upright one on x = 0, from (2, -20) to (-2, 20), their intersection curve, from y = -20 to
/// where that side crosses, y = 0, and a rod of radius 1 along it: 20π. Opened, rebuilt, and made
/// again after the wall is made taller, it stays there. A curve made now past the edge runs on to
/// y = 20.
#[test]
fn an_intersection_curve_saved_by_0_72_0_stays_as_saved() {
    let as_saved = |s: &mut Session, what: &str| {
        let ([from, to], _) = curve_of(s, what);
        assert!((from + 20.0).abs().max(to.abs()) < 1e-5, "{what}: y from {from} to {to}");
        let m = run(s, "inspect.measure", json!({}));
        let rod = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == "Rod").unwrap()["volume_mm3"].as_f64().unwrap();
        assert!((rod / (20.0 * PI) - 1.0).abs() < 1e-6, "{what}: {rod}");
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/intersection-curve-0.72.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    as_saved(&mut s, "opened");
    let said = s.settle_recheck(true);
    assert!(said.is_empty(), "nothing came out differently: {said:?}");
    as_saved(&mut s, "rebuilt");
    run(&mut s, "parameters.change", json!({"name": "wall_h", "expression": "30 mm"}));
    as_saved(&mut s, "made again");

    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Past"}));
    run(&mut s, "sketch.intersection_curve", json!({"a": {"body": "Floor"}, "b": {"body": "Wall"}, "past_edge": true}));
    let st = s.model.state();
    let wires = &st.sketch(s.active_sketch.unwrap()).unwrap().sketch.wires;
    assert_eq!(wires.len(), 1);
    let (p, q) = (wires[0].pts.first().unwrap().y, wires[0].pts.last().unwrap().y);
    assert!((p.min(q) + 20.0).abs().max((p.max(q) - 20.0).abs()) < 1e-5, "y from {p} to {q}");
}
