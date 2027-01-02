//! Sketch points placed by parameters: a coordinate typed as an expression fixes the point
//! where it comes to, and the point follows the parameters without a dimension or a solve.

use cad_geom::det::DetMath;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::record::Vec2;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap_or(f64::NAN)
}

fn no_trouble(s: &Session) {
    for r in &s.model.results {
        assert!(r.error.is_none() && r.warning.is_none(), "{}: {:?} {:?}", r.name, r.error, r.warning);
    }
}

/// Where point `id` of sketch `S` is in the evaluated model.
fn solved(s: &Session, id: &str) -> Vec2 {
    let f = s.doc.find_feature("S").unwrap().id;
    let st = s.model.state();
    let sk = &st.sketch(f).unwrap().sketch;
    sk.points.iter().find(|q| q.id == id).unwrap().pos
}

fn reopened(s: &Session) -> Session {
    crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap())
}

/// A point placed by an expression that reads another point's coordinate follows it (#19232):
/// the expression names the point and the coordinate (`p1.x`).
#[test]
fn a_point_expression_reads_another_points_coordinate() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "W", "expression": "40 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    // A base point, placed by a parameter.
    run(&mut s, "sketch.point", json!({"point": ["W", 0], "id": "base"}));
    // A point derived from it: 10 mm to its right, and at its height.
    run(&mut s, "sketch.point", json!({"point": ["base.x + 10 mm", "base.y"], "id": "derived"}));
    run(&mut s, "sketch.finish", json!({}));
    no_trouble(&s);
    assert_eq!(solved(&s, "base"), Vec2::new(40.0, 0.0));
    assert_eq!(solved(&s, "derived"), Vec2::new(50.0, 0.0));
    // The base point moves with its parameter: the derived point follows it.
    run(&mut s, "parameters.change", json!({"name": "W", "expression": "70 mm"}));
    no_trouble(&s);
    assert_eq!(solved(&s, "base"), Vec2::new(70.0, 0.0));
    assert_eq!(solved(&s, "derived"), Vec2::new(80.0, 0.0));
    // The design file keeps the expressions, and the points follow after it is opened again.
    let r = reopened(&s);
    no_trouble(&r);
    assert_eq!(solved(&r, "derived"), Vec2::new(80.0, 0.0));
}

/// #44118: a coordinate typed as `x = 20 mm` makes the parameter `x`, and the point follows it: the
/// sketch is the one drawn with an `x` that was there before, with the same ids. The name was dropped,
/// or kept on the point as text (`x = w * 2`) with no parameter.
#[test]
fn a_coordinate_typed_as_a_definition_defines_the_parameter() {
    let shapes = [
        ("sketch.point", json!({"point": ["@", 3]})),
        ("sketch.line", json!({"points": [[0, 0], ["@", 30], [50, 50]]})),
        ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": ["@", 30]})),
        ("sketch.rectangle.two_point", json!({"p0": ["@", 30], "p1": [0, 0]})),
        ("sketch.rectangle.center", json!({"center": [0, 0], "corner": ["@", 30]})),
        ("sketch.rectangle.rounded", json!({"p0": [0, 0], "p1": ["@", 30], "radius": 2})),
        ("sketch.circle.center", json!({"center": ["@", 5], "radius": 3})),
        ("sketch.arc.three_point", json!({"start": [0, 0], "through": [5, 9], "end": ["@", 0]})),
        ("sketch.arc.center_point", json!({"center": ["@", 0], "start": [50, 0], "sweep": 90})),
        ("sketch.slot.center_to_center", json!({"p0": [0, 0], "p1": ["@", 30], "width": 4})),
        ("sketch.ellipse", json!({"center": ["@", 0], "major": [60, 0], "minor_radius": 5})),
        ("sketch.polygon.circumscribed", json!({"center": ["@", 0], "sides": 6, "radius": 5})),
        ("sketch.spline.fit_point", json!({"points": [[0, 0], [10, 9], ["@", 30]]})),
        ("sketch.construction_line.horizontal", json!({"at": ["@", 7], "length": 5})),
        ("sketch.line3d", json!({"points": [[0, 0, 0], ["@", 0, 5]]})),
        ("sketch.point3d", json!({"point": [0, 5, "@"]})),
    ];
    for (command, params) in &shapes {
        let draw = |first: Option<&str>, coordinate: &str| {
            let mut s = crate::session();
            run(&mut s, "parameters.add", json!({"name": "w", "expression": "10 mm"}));
            if let Some(expression) = first {
                run(&mut s, "parameters.add", json!({"name": "x", "expression": expression}));
            }
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
            run(&mut s, "sketch.options", json!({"sketch_3d": command.contains("3d")}));
            let p = serde_json::from_str(&params.to_string().replace('@', coordinate)).unwrap();
            let undo = s.undo.len();
            run(&mut s, command, p);
            assert_eq!(s.undo.len(), undo + 1, "{command}");
            s
        };
        let stored = |s: &Session| serde_json::to_value(s.doc.sketch(s.doc.find_feature("S").unwrap().id).unwrap()).unwrap();
        for (text, expression) in [("x = 20 mm", "20 mm"), ("#x = 2 * w", "2 * w")] {
            let (mut s, mut given) = (draw(None, text), draw(Some(expression), "x"));
            assert_eq!(s.doc.param("x").map(|p| p.expr.as_str()), Some(expression), "{command} {text}");
            assert_eq!(stored(&s), stored(&given), "{command} {text}");
            for s in [&mut s, &mut given] {
                run(s, "sketch.finish", json!({}));
                run(s, "parameters.change", json!({"name": "x", "expression": "25 mm"}));
                assert!(s.model.results.iter().all(|r| r.error.is_none()), "{command} {text}");
            }
            assert_eq!(stored(&reopened(&s)), stored(&reopened(&given)), "{command} {text} at 25 mm");
        }
    }
}

/// #44118: what a coordinate cannot define, and one that defines two.
#[test]
fn a_coordinate_definition_is_refused_or_shared_as_other_values_are() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "taken", "expression": "3 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.point", json!({"point": [10, 0], "id": "a"}));
    let before = s.doc.to_json();
    for (point, says) in [
        (json!(["taken = 5 mm", 0]), "already a parameter `taken`"),
        (json!(["b = 5 mm", "b = 6 mm"]), "defined twice"),
        (json!(["b = a.x + 5 mm", 0]), "cannot read a point's coordinate"),
        (json!(["b =", 0]), "needs a value"),
    ] {
        let e = s.execute("sketch.point", &json!({"point": point})).unwrap_err().to_string();
        assert!(e.contains(says), "{point}: {e}");
        assert_eq!(s.doc.to_json(), before, "{point}");
    }
    // Both corners of a pair, and one name in two places.
    let pair = json!({"p0": ["l = 20 mm", "b = 5 mm"], "p1": ["r = 60 mm", 40]});
    let r = run(&mut s, "sketch.rectangle.two_point", pair);
    run(&mut s, "sketch.point", json!({"point": ["same = 7 mm", "same = 7 mm"], "id": "q"}));
    run(&mut s, "sketch.finish", json!({}));
    for (name, value) in [("l", "25 mm"), ("b", "8 mm"), ("r", "70 mm"), ("same", "9 mm")] {
        run(&mut s, "parameters.change", json!({"name": name, "expression": value}));
    }
    no_trouble(&s);
    assert_eq!((corner_at(&s, &r, "bottom_left"), corner_at(&s, &r, "top_right")), (Vec2::new(25.0, 8.0), Vec2::new(70.0, 40.0)));
    assert_eq!(solved(&s, "q"), Vec2::new(9.0, 9.0));
}

/// #44118: a bare number in a named coordinate is read as in one without a name, whatever the design's
/// unit: the point is where it would be without the name, and the parameter is as long.
#[test]
fn a_coordinate_definition_reads_bare_numbers_as_the_coordinate_does() {
    for text in ["1", "1/4", "1 in", "w + 1", "3 mm"] {
        for (command, key, sketch_3d) in [("sketch.point", json!(["@", 0]), false), ("sketch.point3d", json!(["@", 0, 0]), true)] {
            let place = |coordinate: &str| {
                let mut s = crate::session();
                run(&mut s, "document.units", json!({"units": "in"}));
                run(&mut s, "parameters.add", json!({"name": "w", "expression": "10 mm"}));
                run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
                run(&mut s, "sketch.options", json!({"sketch_3d": sketch_3d}));
                let p: Value = serde_json::from_str(&json!({"point": key}).to_string().replace('@', coordinate)).unwrap();
                run(&mut s, command, p);
                run(&mut s, "sketch.finish", json!({}));
                let s = reopened(&s);
                let state = s.model.state();
                let sketch = serde_json::to_value(&state.sketch(s.doc.find_feature("S").unwrap().id).unwrap().sketch).unwrap();
                let x = if sketch_3d { &sketch["wires"][0]["pts"][0][0] } else { &sketch["points"][1]["pos"][0] };
                (x.as_f64().unwrap_or_else(|| panic!("{sketch}")), s)
            };
            let (plain, _) = place(text);
            let (named, s) = place(&format!("x = {text}"));
            let x = s.doc.eval("x", solidcraft_doc::expr::Kind::Length).unwrap();
            assert!((named - plain).abs() < 1e-9 && (x - plain).abs() < 1e-9, "{command} {text}: {plain}, named {named}, x {x}");
        }
    }
}

/// #44118: a design saved with `x = w / 2` as a point's text, and no `x`, keeps it: the point follows
/// `w`, and a value named in another command leaves it alone, also when an `x` was made since.
#[test]
fn a_saved_coordinate_that_holds_a_definition_as_text_is_left_as_it_is() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "10 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.point", json!({"point": ["w / 2", 0], "id": "a"}));
    run(&mut s, "sketch.finish", json!({}));
    let mut doc = (*s.doc).clone();
    let f = doc.find_feature("S").unwrap().id;
    let raw = |doc: &solidcraft_doc::Document| {
        let a = doc.sketch(f).unwrap().points.iter().find(|p| p.id == "a").unwrap();
        a.exprs.as_deref().and_then(|e| e.x.clone())
    };
    doc.sketch_mut(f).unwrap().points.iter_mut().find(|p| p.id == "a").unwrap().exprs.as_mut().unwrap().x = Some("x = w / 2".into());
    let mut s = crate::session_new(doc);
    let (mut s2, mut s3) = (reopened(&s), reopened(&s));
    for s in [&mut s, &mut s2] {
        no_trouble(s);
        assert_eq!(solved(s, "a"), Vec2::new(5.0, 0.0));
        run(s, "parameters.add", json!({"name": "x", "expression": "1 mm"}));
        run(s, "solid.box", json!({"length": "l = 4 mm", "width": 2, "height": 1}));
        assert!(s.doc.param("l").is_some());
        run(s, "parameters.change", json!({"name": "w", "expression": "30 mm"}));
        assert_eq!((solved(s, "a"), raw(&s.doc).as_deref()), (Vec2::new(15.0, 0.0), Some("x = w / 2")));
    }
    // The same text typed now for the point's other coordinate is a definition.
    run(&mut s3, "sketch.edit", json!({"sketch": "S"}));
    let r = run(&mut s3, "sketch.point", json!({"point": ["x = w / 2", "x = w / 2"], "id": "a"}));
    assert_eq!(r["defined"], "x", "{r}");
    run(&mut s3, "sketch.finish", json!({}));
    assert_eq!((solved(&s3, "a"), raw(&s3.doc).as_deref()), (Vec2::new(5.0, 5.0), Some("x = w / 2")));
    run(&mut s3, "parameters.change", json!({"name": "x", "expression": "4 mm"}));
    no_trouble(&s3);
    assert_eq!(solved(&s3, "a"), Vec2::new(5.0, 4.0));
}

/// A point that reads another point's coordinate is placed where that point is, and the two
/// are worked out in the order the names allow: a point read by another waits for it.
#[test]
fn a_point_reads_a_point_that_reads_another_one() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.point", json!({"point": [10, 20], "id": "a"}));
    run(&mut s, "sketch.point", json!({"point": ["a.x + 5 mm", "a.y - 5 mm"], "id": "b"}));
    // The last point reads the one before it, whatever the order they were made in.
    run(&mut s, "sketch.point", json!({"point": ["b.x - 5 mm", "b.y + 5 mm"], "id": "c"}));
    run(&mut s, "sketch.finish", json!({}));
    no_trouble(&s);
    assert_eq!(solved(&s, "b"), Vec2::new(15.0, 15.0));
    assert_eq!(solved(&s, "c"), Vec2::new(10.0, 20.0));
}

/// An expression that names no point is refused, and the point is not made.
#[test]
fn a_point_expression_that_names_no_point_is_refused() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.point", json!({"point": [10, 0], "id": "a"}));
    for bad in [json!(["nope.x", 0]), json!(["a.z", 0]), json!([0, "nope.y"])] {
        let e = s.execute("sketch.point", &json!({"point": bad})).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(!e.is_empty(), "{bad}");
    }
    let f = s.doc.find_feature("S").unwrap().id;
    assert_eq!(s.doc.sketch(f).unwrap().points.len(), 2, "the origin and the one point");
}

/// Two points whose expressions read each other's coordinate are a cycle: the sketch is in
/// error, naming the points in it.
#[test]
fn two_points_reading_each_other_are_refused() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.point", json!({"point": [10, 0], "id": "a"}));
    run(&mut s, "sketch.point", json!({"point": [20, 0], "id": "b"}));
    run(&mut s, "sketch.finish", json!({}));
    let mut doc = (*s.doc).clone();
    let f = doc.find_feature("S").unwrap().id;
    {
        let sk = doc.sketch_mut(f).unwrap();
        let a = sk.points.iter_mut().find(|p| p.id == "a").unwrap();
        a.exprs = Some(Box::new(solidcraft_sketch::PointExprs { x: Some("b.x".into()), y: None }));
        let b = sk.points.iter_mut().find(|p| p.id == "b").unwrap();
        b.exprs = Some(Box::new(solidcraft_sketch::PointExprs { x: Some("a.x".into()), y: None }));
    }
    let r = crate::session_new(doc);
    let errors: Vec<String> = r.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.iter().any(|e| e.contains("circular reference")), "{errors:?}");
}

#[test]
fn an_outline_through_points_typed_as_expressions_follows_its_parameters() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "W", "expression": "40 mm"}));
    run(&mut s, "parameters.add", json!({"name": "H", "expression": "30 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], ["W", 0], ["W", "H / 2 + H / 2"], [0, "H"]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 10}));
    no_trouble(&s);
    assert!((volume(&mut s) - 40.0 * 30.0 * 10.0).abs() < 1e-6);
    // One change of both: the outline follows without a dimension.
    run(&mut s, "parameters.change", json!({"name": "W", "expression": "70 mm"}));
    run(&mut s, "parameters.change", json!({"name": "H", "expression": "2 in"}));
    no_trouble(&s);
    assert!((volume(&mut s) - 70.0 * 50.8 * 10.0).abs() < 1e-6);
    assert!(s.doc.to_json().contains("\"exprs\""), "the design file keeps the expressions");
    let mut r = reopened(&s);
    no_trouble(&r);
    assert!((volume(&mut r) - 70.0 * 50.8 * 10.0).abs() < 1e-6);
    // Editing the sketch later keeps the points where the parameters put them.
    run(&mut s, "sketch.edit", json!({"sketch": "S"}));
    run(&mut s, "sketch.point", json!({"point": [200, 200]}));
    run(&mut s, "sketch.finish", json!({}));
    assert!((volume(&mut s) - 70.0 * 50.8 * 10.0).abs() < 1e-6);
}

#[test]
fn a_placed_point_is_fixed_listed_with_its_parameters_and_renamed_with_them() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "W", "expression": "60 mm"}));
    run(&mut s, "parameters.add", json!({"name": "H", "expression": "30 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.point", json!({"point": ["W / 2", "H / 3"], "id": "c"}));
    run(&mut s, "sketch.circle.center", json!({"center": ["W / 4", 5], "radius": 2, "id": "hole"}));
    // A text without a parameter is just a number: a free point.
    run(&mut s, "sketch.point", json!({"point": ["5", "6"], "id": "free"}));
    run(&mut s, "sketch.finish", json!({}));
    no_trouble(&s);
    assert_eq!(solved(&s, "c"), Vec2::new(30.0, 10.0));
    let f = s.doc.find_feature("S").unwrap().id;
    let sk = s.doc.sketch(f).unwrap();
    let c = sk.points.iter().find(|q| q.id == "c").unwrap();
    assert!(c.fixed && c.exprs.as_ref().is_some_and(|e| e.x.as_deref() == Some("W / 2")), "{c:?}");
    let free = sk.points.iter().find(|q| q.id == "free").unwrap();
    assert!(!free.fixed && free.exprs.is_none() && free.pos == Vec2::new(5.0, 6.0), "{free:?}");
    run(&mut s, "parameters.change", json!({"name": "W", "expression": "100 mm"}));
    assert_eq!(solved(&s, "c"), Vec2::new(50.0, 10.0));
    let centre = s.doc.sketch(f).unwrap().curves.iter().find(|c| c.id == "hole").map(|c| c.kind.point_ids()).unwrap_or_default();
    let centre_id = s.doc.sketch(f).unwrap().points.get(centre[0]).unwrap().id.clone();
    assert_eq!(solved(&s, &centre_id), Vec2::new(25.0, 5.0));
    // The parameter knows the point uses it; a rename reaches the expression.
    let users = run(&mut s, "parameters.users", json!({"name": "H"}));
    assert!(users.to_string().contains("Point Y"), "{users}");
    run(&mut s, "parameters.rename", json!({"name": "W", "new_name": "width"}));
    let c = s.doc.sketch(f).unwrap().points.iter().find(|q| q.id == "c").unwrap().clone();
    assert_eq!(c.exprs.and_then(|e| e.x), Some("width / 2".to_string()));
    run(&mut s, "parameters.change", json!({"name": "width", "expression": "80 mm"}));
    no_trouble(&s);
    assert_eq!(solved(&s, "c"), Vec2::new(40.0, 10.0));
}

#[test]
fn a_point_expression_that_cannot_be_worked_out_is_refused() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "turn", "expression": "30 deg"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    for bad in [json!(["nope", 0]), json!(["turn", 0]), json!([0, ""]), json!(["1 / 0", 0]), json!(["1e300 * 1e300", 0])] {
        assert!(s.execute("sketch.point", &json!({"point": bad})).is_err(), "{bad}");
        assert!(s.execute("sketch.line", &json!({"points": [[0, 0], bad]})).is_err(), "{bad}");
    }
    assert_eq!(s.doc.sketch(s.doc.find_feature("S").unwrap().id).unwrap().points.len(), 1, "only the origin");
}

#[test]
fn a_point_its_parameters_put_out_of_range_is_an_error_not_a_crash() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "W", "expression": "40 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.point", json!({"point": ["W", 0], "id": "c"}));
    run(&mut s, "sketch.finish", json!({}));
    let changed = s.execute("parameters.change", &json!({"name": "W", "expression": "1e12 mm"}));
    let failed = s.model.results.iter().any(|r| r.error.as_deref().is_some_and(|e| e.contains("out of range")));
    assert!(changed.is_err() || failed, "{changed:?}");
    run(&mut s, "parameters.change", json!({"name": "W", "expression": "50 mm"}));
    no_trouble(&s);
    assert_eq!(solved(&s, "c"), Vec2::new(50.0, 0.0));
    // A design file whose point expression cannot be worked out opens with that sketch in error.
    let file = s.doc.to_json();
    let hostile = file.replace("\"x\": \"W\"", "\"x\": \"W * 1e300 * 1e300\"").replace("\"x\":\"W\"", "\"x\":\"W * 1e300 * 1e300\"");
    assert_ne!(hostile, file, "the point's expression is in the file");
    let r = crate::session_new(solidcraft_doc::Document::from_json(&hostile).unwrap());
    assert!(r.model.results.iter().any(|r| r.error.is_some()), "the sketch reports the bad point");
}

/// A line from a point placed by parameters, tangent to an arc at the arc's start (the end they
/// share): the two tangents from the point are mirror images, and the sketch was drawn on one.
/// Moved by its parameters, the line stays on the side it was drawn on (the arc's centre keeps
/// its side of the line; the other tangent solves every constraint too), and where the move can
/// only end on the other side (a straight walk there runs through the arc) it says so.
#[test]
fn a_tangent_from_a_placed_point_keeps_the_side_it_was_drawn_on() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "ex", "expression": "30 mm"}));
    run(&mut s, "parameters.add", json!({"name": "ey", "expression": "-12 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    let r = 7.5_f64;
    let e0 = Vec2::new(30.0, -12.0);
    // The tangent point left of origin -> E, and the arc on from it.
    let a = e0.y.det_atan2(e0.x) + (r / e0.len()).det_acos();
    let at = |t: f64| [r * t.det_cos(), r * t.det_sin()];
    run(&mut s, "sketch.point", json!({"point": ["ex", "ey"], "id": "e"}));
    run(&mut s, "sketch.point", json!({"point": [0, 0], "id": "o"}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["o"], "fixed": true}));
    run(&mut s, "sketch.point", json!({"point": at(a + 1.2), "id": "q"}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["q"], "fixed": true}));
    run(&mut s, "sketch.arc.three_point", json!({"start": at(a), "end": at(a + 1.2), "through": at(a + 0.6), "connect": false, "id": "round"}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "round.center", "b": "o"}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "round.end", "b": "q"}));
    run(&mut s, "sketch.line", json!({"points": ["e", "round.start"], "ids": ["flank"]}));
    run(&mut s, "sketch.constraint.tangent", json!({"a": "flank", "b": "round"}));
    run(&mut s, "sketch.finish", json!({}));
    no_trouble(&s);
    let f = s.doc.find_feature("S").unwrap().id;
    // +1: the tangent point left of origin -> E, as drawn.
    // The flank's two ends: the placed point, then the tangent point.
    let ends = |s: &Session| {
        let st = s.model.state();
        let sk = &st.sketch(f).unwrap().sketch;
        let Some(solidcraft_sketch::CurveKind::Line { a, b }) = sk.curves.iter().find(|c| c.id == "flank").map(|c| &c.kind) else {
            panic!("no flank")
        };
        (sk.points[*a].pos, sk.points[*b].pos)
    };
    let side = |s: &Session| {
        let (e, t) = ends(s);
        (e.cross(t).signum(), (t.len() - r).abs() < 1e-6)
    };
    assert_eq!(side(&s), (1.0, true));
    let mut flipped = Vec::new();
    for (x, y) in [(12, -25), (-20, -18), (-28, 5), (-10, 26), (18, 22), (30, -12), (-30, -2), (25, 15), (5, -30), (-25, 20), (30, -12)] {
        // Both coordinates in one change, so the point goes straight there and not through a
        // corner one coordinate at a time. A move that would turn the sketch over is refused, the
        // values as they were (#23248): that says so as much as a warning does.
        let mut refused = false;
        let before = ends(&s);
        match s.execute("parameters.change", &json!({"changes": {"ex": format!("{x} mm"), "ey": format!("{y} mm")}})) {
            Ok(_) => {}
            Err(e) if e.to_string().contains("the values were not changed") => refused = true,
            Err(e) => panic!("({x}, {y}): {e}"),
        }
        // A refused move leaves the flank where it was, not just a warning beside it.
        if refused {
            assert_eq!(ends(&s), before, "({x}, {y}): refused, but the flank moved");
        }
        let (sd, on) = side(&s);
        let warned = refused || s.model.results.iter().any(|r| r.warning.is_some() || r.error.is_some());
        assert!(on || warned, "({x}, {y}): the tangent point is off the arc without a word");
        if sd != 1.0 && !warned {
            flipped.push((x, y));
        }
        // Reached in a straight walk that stays clear of the arc: kept, and nothing to say.
        if [(12, -25), (-20, -18), (5, -30), (25, 15)].contains(&(x, y)) {
            assert!(sd == 1.0 && !warned, "({x}, {y}): side {sd}, warned {warned}");
        }
    }
    assert!(flipped.is_empty(), "the tangent went over to the other side, without a word, at {flipped:?}");
}

#[test]
fn a_rectangle_corner_typed_as_an_expression_follows_its_parameters() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "W", "expression": "40 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    let c = run(&mut s, "sketch.rectangle.center", json!({"center": [0, 0], "corner": ["W / 2", "W / 4"]}));
    // A second one, from two corners, one of them mixing a number and an expression.
    let t = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [100, 100], "p1": ["100 + W", 100 + 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 10}));
    no_trouble(&s);
    let corner = |r: &Value, k: &str| r["corners"][k].as_str().unwrap_or_default().to_string();
    assert_eq!(solved(&s, &corner(&c, "top_right")), Vec2::new(20.0, 10.0));
    assert_eq!(solved(&s, &corner(&t, "top_right")), Vec2::new(140.0, 110.0));
    run(&mut s, "parameters.change", json!({"name": "W", "expression": "80 mm"}));
    no_trouble(&s);
    assert_eq!(solved(&s, &corner(&c, "bottom_left")), Vec2::new(-40.0, -20.0));
    assert_eq!(solved(&s, &corner(&c, "top_right")), Vec2::new(40.0, 20.0));
    // The other corners are solved, not placed: equal within the solver's tolerance.
    let br = solved(&s, &corner(&t, "bottom_right"));
    assert!((br.x - 180.0).abs() < 1e-6 && (br.y - 100.0).abs() < 1e-6, "{br:?}");
    assert!((volume(&mut s) - (80.0 * 40.0 + 80.0 * 10.0) * 10.0).abs() < 1e-6);
    // The design file keeps them.
    let mut r = reopened(&s);
    no_trouble(&r);
    assert!((volume(&mut r) - (80.0 * 40.0 + 80.0 * 10.0) * 10.0).abs() < 1e-6);
    // An expression that cannot be worked out is refused, and draws nothing.
    run(&mut s, "sketch.edit", json!({"sketch": "S"}));
    let points = s.doc.sketch(s.doc.find_feature("S").unwrap().id).unwrap().points.len();
    assert!(s.execute("sketch.rectangle.center", &json!({"center": [0, 0], "corner": ["nope", 5]})).is_err());
    assert!(s.execute("sketch.rectangle.two_point", &json!({"p0": [0, 0], "p1": [5, "nope"]})).is_err());
    assert_eq!(s.doc.sketch(s.doc.find_feature("S").unwrap().id).unwrap().points.len(), points);
}

#[test]
fn a_circle_size_typed_as_an_expression_is_a_dimension_that_follows_its_parameters() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "X", "expression": "10 mm"}));
    run(&mut s, "parameters.add", json!({"name": "R", "expression": "4 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.circle.center", json!({"center": ["X", 0], "radius": "R", "id": "a"}));
    run(&mut s, "sketch.circle.center", json!({"center": [50, 0], "diameter": "R * 4", "id": "b"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 10}));
    no_trouble(&s);
    let radius = |s: &Session, id: &str| {
        let f = s.doc.find_feature("S").unwrap().id;
        let st = s.model.state();
        let sk = &st.sketch(f).unwrap().sketch;
        let c = sk.curves.iter().find(|c| c.id == id).unwrap();
        match c.kind {
            solidcraft_sketch::CurveKind::Circle { r, .. } => r,
            _ => f64::NAN,
        }
    };
    assert!((radius(&s, "a") - 4.0).abs() < 1e-9 && (radius(&s, "b") - 8.0).abs() < 1e-9);
    let before = volume(&mut s);
    run(&mut s, "parameters.change", json!({"name": "R", "expression": "9 mm"}));
    no_trouble(&s);
    assert!((radius(&s, "a") - 9.0).abs() < 1e-9 && (radius(&s, "b") - 18.0).abs() < 1e-9);
    assert!(volume(&mut s) > before);
    // A value that is no size is refused with its own message, not a missing one.
    run(&mut s, "sketch.edit", json!({"sketch": "S"}));
    for bad in [json!({"center": [0, 0], "radius": "nope"}), json!({"center": [0, 0], "radius": "0 mm"}), json!({"center": [0, 0], "radius": true})] {
        let e = s.execute("sketch.circle.center", &bad).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(!e.is_empty() && !e.contains("needs `radius` or `diameter`"), "{bad}: {e}");
    }
    // `radius` wins over `diameter` whatever its form: a bad one is refused, not passed over.
    for bad in [json!({"center": [0, 0], "radius": true, "diameter": 10}), json!({"center": [0, 0], "radius": [1], "diameter": "R"})] {
        let e = s.execute("sketch.circle.center", &bad).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(e.contains("`radius` must be a number"), "{bad}: {e}");
    }
    let e = s.execute("sketch.circle.center", &json!({"center": [0, 0]})).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(e.contains("needs `radius` or `diameter`"), "{e}");
    run(&mut s, "sketch.circle.center", json!({"center": [100, 0], "radius": "R", "diameter": 30, "id": "c"}));
    run(&mut s, "sketch.circle.center", json!({"center": [150, 0], "radius": 5, "diameter": "5 * 2", "id": "d"}));
    run(&mut s, "sketch.finish", json!({}));
    assert!((circle_radius(&s, "c") - 9.0).abs() < 1e-9 && (circle_radius(&s, "d") - 5.0).abs() < 1e-9);
}

/// A slot's `width` typed as an expression is a dimension driven by the parameters it names, as a
/// circle's radius is; a number typed as text reads in the design's unit (#15857).
#[test]
fn a_slot_width_typed_as_an_expression_is_a_dimension_that_follows_its_parameters() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "slot_w", "expression": "6 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    let slots = [
        ("sketch.slot.overall", json!({"p0": [0, 0], "p1": [30, 0], "width": "slot_w"})),
        ("sketch.slot.center_to_center", json!({"p0": [0, 20], "p1": [30, 20], "width": "slot_w"})),
        ("sketch.slot.center_point", json!({"center": [15, 40], "end": [30, 40], "width": "slot_w"})),
        ("sketch.slot.arc_center", json!({"center": [100, 0], "start": [120, 0], "end": [100, 20], "width": "slot_w"})),
        ("sketch.slot.arc_three_point", json!({"start": [150, 0], "through": [170, 20], "end": [190, 0], "width": "slot_w"})),
    ];
    let mut caps = Vec::new();
    for (command, params) in &slots {
        let out = run(&mut s, command, params.clone());
        caps.push(out["curves"][1].as_str().unwrap_or_default().to_string());
    }
    let text = run(&mut s, "sketch.slot.overall", json!({"p0": [0, 60], "p1": [30, 60], "width": "6"}));
    let text_cap = text["curves"][1].as_str().unwrap_or_default().to_string();
    run(&mut s, "sketch.finish", json!({}));
    no_trouble(&s);
    for cap in &caps {
        assert!((arc_radius(&s, cap) - 3.0).abs() < 1e-6, "{cap}: {}", arc_radius(&s, cap));
    }
    run(&mut s, "parameters.change", json!({"name": "slot_w", "expression": "10 mm"}));
    no_trouble(&s);
    for cap in &caps {
        assert!((arc_radius(&s, cap) - 5.0).abs() < 1e-6, "{cap}: {}", arc_radius(&s, cap));
    }
    // "6" names no parameter: the slot is 6 mm wide and follows nothing.
    assert!((arc_radius(&s, &text_cap) - 3.0).abs() < 1e-6);
    // A width that is no size is refused with its own message, and draws nothing.
    run(&mut s, "sketch.edit", json!({"sketch": "S"}));
    let curves = s.doc.sketch(s.doc.find_feature("S").unwrap().id).unwrap().curves.len();
    for (bad, why) in
        [(json!("nope"), "width"), (json!("0 mm"), "must be positive"), (json!(-2), "must be positive"), (json!(true), "must be a number")]
    {
        let e =
            s.execute("sketch.slot.overall", &json!({"p0": [0, 80], "p1": [30, 80], "width": bad})).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(e.contains(why), "{bad}: {e}");
    }
    assert_eq!(s.doc.sketch(s.doc.find_feature("S").unwrap().id).unwrap().curves.len(), curves);
}

/// The radius of arc `id` of sketch `S` in the evaluated model.
fn arc_radius(s: &Session, id: &str) -> f64 {
    let f = s.doc.find_feature("S").unwrap().id;
    let st = s.model.state();
    let sk = &st.sketch(f).unwrap().sketch;
    match sk.curves.iter().find(|c| c.id == id).map(|c| &c.kind) {
        Some(solidcraft_sketch::CurveKind::Arc { c, a, .. }) => sk.points[*c].pos.dist(sk.points[*a].pos),
        _ => f64::NAN,
    }
}

fn circle_radius(s: &Session, id: &str) -> f64 {
    let f = s.doc.find_feature("S").unwrap().id;
    let st = s.model.state();
    let sk = &st.sketch(f).unwrap().sketch;
    match sk.curves.iter().find(|c| c.id == id).map(|c| &c.kind) {
        Some(solidcraft_sketch::CurveKind::Circle { r, .. }) => *r,
        _ => f64::NAN,
    }
}

fn corner_at(s: &Session, r: &Value, k: &str) -> Vec2 {
    solved(s, r["corners"][k].as_str().unwrap_or_default())
}

#[test]
fn a_centre_rectangle_follows_its_parameters_from_any_quadrant_and_an_expression_centre() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "W", "expression": "40 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    let rects: Vec<Value> = [(1.0, 1.0), (-1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)]
        .iter()
        .enumerate()
        .map(|(i, (sx, sy))| {
            let at = 200.0 * i as f64;
            let corner = json!([format!("{at} + {sx} * W / 2"), format!("{sy} * W / 4")]);
            run(
                &mut s,
                "sketch.rectangle.center", // The centre is held by an expression (a plain-number centre stays free: it moves with the solver).
                json!({"center": [format!("{at} + 0 * W"), "0 * W"], "corner": corner}),
            )
        })
        .collect();
    // An expression centre too, with a corner expressed from it.
    let c = run(&mut s, "sketch.rectangle.center", json!({"center": [1000, "W"], "corner": [1010, "W + 5"]}));
    let e = run(&mut s, "sketch.rectangle.center", json!({"center": ["W * 20", "-W"], "corner": ["W * 20 + 10", "-W - 5"]}));
    run(&mut s, "sketch.finish", json!({}));
    no_trouble(&s);
    run(&mut s, "parameters.change", json!({"name": "W", "expression": "80 mm"}));
    no_trouble(&s);
    for (i, r) in rects.iter().enumerate() {
        let at = 200.0 * i as f64;
        let (bl, tr) = (corner_at(&s, r, "bottom_left"), corner_at(&s, r, "top_right"));
        assert!((bl.x - (at - 40.0)).abs() < 1e-6 && (bl.y + 20.0).abs() < 1e-6, "{i}: {bl:?}");
        assert!((tr.x - (at + 40.0)).abs() < 1e-6 && (tr.y - 20.0).abs() < 1e-6, "{i}: {tr:?}");
    }
    let (bl, tr) = (corner_at(&s, &c, "bottom_left"), corner_at(&s, &c, "top_right"));
    assert!((bl.x - 990.0).abs() < 1e-6 && (bl.y - 75.0).abs() < 1e-6 && (tr.x - 1010.0).abs() < 1e-6 && (tr.y - 85.0).abs() < 1e-6, "{bl:?} {tr:?}");
    let (bl, tr) = (corner_at(&s, &e, "bottom_left"), corner_at(&s, &e, "top_right"));
    assert!(
        (bl.x - 1590.0).abs() < 1e-6 && (bl.y + 85.0).abs() < 1e-6 && (tr.x - 1610.0).abs() < 1e-6 && (tr.y + 75.0).abs() < 1e-6,
        "{bl:?} {tr:?}"
    );
}

#[test]
fn a_two_point_rectangle_drawn_from_swapped_corners_follows_its_parameters() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "W", "expression": "40 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    // p0 is the top right, p1 the bottom left: each coordinate is kept with its corner.
    let r = run(&mut s, "sketch.rectangle.two_point", json!({"p0": ["W", "W / 2"], "p1": [0, 0]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "parameters.change", json!({"name": "W", "expression": "60 mm"}));
    no_trouble(&s);
    assert_eq!(corner_at(&s, &r, "top_right"), Vec2::new(60.0, 30.0));
    let bl = corner_at(&s, &r, "bottom_left");
    assert!(bl.x.abs() < 1e-9 && bl.y.abs() < 1e-9, "{bl:?}");
}

#[test]
fn a_size_expression_reads_in_the_design_unit_and_one_naming_no_parameter_is_a_number() {
    let mut s = crate::session();
    run(&mut s, "document.units", json!({"units": "in"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    let params = s.doc.params.len();
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": "1", "id": "a"}));
    run(&mut s, "sketch.circle.center", json!({"center": [50, 0], "radius": "2 in", "id": "b"}));
    run(&mut s, "sketch.circle.center", json!({"center": [100, 0], "diameter": "1", "id": "c"}));
    // An expression naming no parameter is the number it comes to: no dimension behind it.
    assert_eq!(s.doc.params.len(), params);
    assert!(
        (circle_radius(&s, "a") - 25.4).abs() < 1e-9 && (circle_radius(&s, "b") - 50.8).abs() < 1e-9 && (circle_radius(&s, "c") - 12.7).abs() < 1e-9
    );
    run(&mut s, "parameters.add", json!({"name": "R", "expression": "1 in"}));
    run(&mut s, "sketch.circle.center", json!({"center": [150, 0], "radius": "R / 2", "id": "d"}));
    run(&mut s, "sketch.finish", json!({}));
    no_trouble(&s);
    assert!((circle_radius(&s, "d") - 12.7).abs() < 1e-9);
    run(&mut s, "parameters.change", json!({"name": "R", "expression": "2 in"}));
    no_trouble(&s);
    assert!((circle_radius(&s, "d") - 25.4).abs() < 1e-9);
    // The 2-tangent circle reads a bare number typed as text the same way.
    run(&mut s, "sketch.edit", json!({"sketch": "S"}));
    let x = run(&mut s, "sketch.line", json!({"points": [[200, 0], [300, 0]]}));
    let y = run(&mut s, "sketch.line", json!({"points": [[200, 0], [200, 100]], "connect": false}));
    let t = run(&mut s, "sketch.circle.two_tangent", json!({"curves": [x["curves"][0], y["curves"][0]], "radius": "1", "near": [225, 25]}));
    let id = t["curves"][0].as_str().unwrap_or_default().to_string();
    assert!((circle_radius_live(&s, &id) - 25.4).abs() < 1e-6);
}

/// The radius of circle `id` in the sketch being edited.
fn circle_radius_live(s: &Session, id: &str) -> f64 {
    let f = s.doc.find_feature("S").unwrap().id;
    match s.doc.sketch(f).ok().and_then(|sk| sk.curves.iter().find(|c| c.id == id).map(|c| c.kind.clone())) {
        Some(solidcraft_sketch::CurveKind::Circle { r, .. }) => r,
        _ => f64::NAN,
    }
}

#[test]
fn a_rejected_size_or_corner_expression_leaves_nothing_behind() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "W", "expression": "40 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    let f = s.doc.find_feature("S").unwrap().id;
    let count = |s: &Session| {
        let sk = s.doc.sketch(f).unwrap();
        (sk.points.len(), sk.curves.len(), sk.constraints.len(), s.doc.params.len())
    };
    let before = count(&s);
    let tries = [
        ("sketch.circle.center", json!({"center": ["W", 0], "radius": "W - 40"})),
        ("sketch.circle.center", json!({"center": ["W", 0], "radius": "nope"})),
        ("sketch.circle.center", json!({"center": ["W", 0], "radius": "W", "id": "bad|id"})),
        ("sketch.rectangle.center", json!({"center": ["W", 0], "corner": ["W", 5]})),
        ("sketch.rectangle.two_point", json!({"p0": ["W", 0], "p1": ["W", 5]})),
    ];
    for (cmd, p) in tries {
        assert!(s.execute(cmd, &p).is_err(), "{cmd} {p}");
        assert_eq!(count(&s), before, "{cmd} {p}");
    }
}

/// A corner typed as an expression that comes to 0 when drawn lands on the origin; it must not
/// be tied to it by the automatic Coincident a snapped click gets, or the next parameter change
/// conflicts with the tie (#10703).
#[test]
fn a_rectangle_corner_whose_expression_is_zero_when_drawn_is_not_tied_to_the_origin() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "x0", "expression": "0 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    let r = run(&mut s, "sketch.rectangle.two_point", json!({"p0": ["x0", 0], "p1": [40, 30]}));
    assert_eq!(r["constraints"].as_array().map(Vec::len), Some(4), "the four side constraints, no Coincident to the origin: {r}");
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 10}));
    no_trouble(&s);
    assert!((volume(&mut s) - 40.0 * 30.0 * 10.0).abs() < 1e-6);
    run(&mut s, "parameters.change", json!({"name": "x0", "expression": "15 mm"}));
    no_trouble(&s);
    assert!((volume(&mut s) - 25.0 * 30.0 * 10.0).abs() < 1e-6);
}

/// The same for a lone `sketch.point`: an expression that comes to the origin at draw time
/// leaves the point free, and it follows the parameter from there (#10703).
#[test]
fn a_point_whose_expression_is_zero_when_drawn_is_not_tied_to_the_origin() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "x0", "expression": "0 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    let r = run(&mut s, "sketch.point", json!({"point": ["x0", 0], "id": "p"}));
    assert_eq!(r["constraints"].as_array().map(Vec::len), Some(0), "no Coincident to the origin: {r}");
    run(&mut s, "sketch.finish", json!({}));
    no_trouble(&s);
    run(&mut s, "parameters.change", json!({"name": "x0", "expression": "15 mm"}));
    no_trouble(&s);
    assert_eq!(solved(&s, "p"), Vec2::new(15.0, 0.0));
}

/// A corner given as plain numbers on the origin still snaps to it, as a clicked point does:
/// only expression-placed points are exempt from the automatic Coincident.
#[test]
fn a_plain_corner_on_the_origin_still_snaps_to_it() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    let r = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    assert_eq!(r["constraints"].as_array().map(Vec::len), Some(5), "the four side constraints plus the Coincident to the origin: {r}");
    run(&mut s, "sketch.finish", json!({}));
    no_trouble(&s);
}

/// Centre, major axis end and minor radius of the ellipse in sketch `S` whose id is `id`, as
/// the solved sketch stores them.
fn ellipse_at(s: &Session, id: &str) -> (Vec2, Vec2, f64) {
    let f = s.doc.find_feature("S").unwrap().id;
    let st = s.model.state();
    let sk = &st.sketch(f).unwrap().sketch;
    match sk.curves.iter().find(|c| c.id == id).map(|c| &c.kind) {
        Some(solidcraft_sketch::CurveKind::Ellipse { c, m, r }) => (sk.points[*c].pos, sk.points[*m].pos, *r),
        _ => (Vec2::new(f64::NAN, f64::NAN), Vec2::new(f64::NAN, f64::NAN), f64::NAN),
    }
}

#[test]
fn an_ellipse_typed_with_expressions_follows_its_parameters() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "W", "expression": "40 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    // Centre, major axis end and minor radius as in sketch.line points and circle sizes.
    let r = run(&mut s, "sketch.ellipse", json!({"center": ["W / 2", 0], "major": ["W", 0], "minor_radius": "W / 4"}));
    let id = r["curves"][0].as_str().unwrap_or_default().to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 10}));
    no_trouble(&s);
    let (c, m, r) = ellipse_at(&s, &id);
    assert!(c == Vec2::new(20.0, 0.0) && m == Vec2::new(40.0, 0.0) && (r - 10.0).abs() < 1e-9, "{c:?} {m:?} {r}");
    assert!((volume(&mut s) - std::f64::consts::PI * 20.0 * 10.0 * 10.0).abs() < 1e-3);
    run(&mut s, "parameters.change", json!({"name": "W", "expression": "60 mm"}));
    no_trouble(&s);
    let (c, m, r) = ellipse_at(&s, &id);
    assert!(c == Vec2::new(30.0, 0.0) && m == Vec2::new(60.0, 0.0) && (r - 15.0).abs() < 1e-9, "{c:?} {m:?} {r}");
    assert!((volume(&mut s) - std::f64::consts::PI * 30.0 * 15.0 * 10.0).abs() < 1e-3);
    let mut r = reopened(&s);
    no_trouble(&r);
    assert!((volume(&mut r) - std::f64::consts::PI * 30.0 * 15.0 * 10.0).abs() < 1e-3);
}

/// Where point `id` of sketch `S` is stored in the design.
fn stored(s: &Session, id: &str) -> Vec2 {
    let f = s.doc.find_feature("S").unwrap().id;
    s.doc.sketch(f).unwrap().points.iter().find(|q| q.id == id).unwrap().pos
}

/// In an inch design `w + 1` is one inch past `w`, for the edit that stores the point as for the
/// rebuild that shows it, and released from Fix the point stays there (#39384).
#[test]
fn an_edit_in_an_inch_design_keeps_a_point_expression_in_inches() {
    let mut s = crate::session();
    run(&mut s, "document.units", json!({"units": "in"}));
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "2 in"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.point", json!({"point": ["w + 1", 0], "id": "a"}));
    // A point that reads another one's coordinate, and a rectangle's corner.
    run(&mut s, "sketch.point", json!({"point": ["a.x + 1", "w"], "id": "b"}));
    let r = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-10, -10], "p1": ["-(w + 1)", "-(w + 2)"]}));
    for (id, want) in [("a", Vec2::new(76.2, 0.0)), ("b", Vec2::new(101.6, 50.8))] {
        assert!((stored(&s, id) - want).len() < 1e-9, "{id} stored at {:?}", stored(&s, id));
        assert!((solved(&s, id) - want).len() < 1e-9, "{id} shown at {:?}", solved(&s, id));
    }
    let f = s.doc.find_feature("S").unwrap().id;
    let far = s.doc.sketch(f).unwrap().points.iter().map(|p| p.pos).fold(Vec2::ZERO, |m, p| Vec2::new(m.x.min(p.x), m.y.min(p.y)));
    assert!((far - Vec2::new(-76.2, -101.6)).len() < 1e-9, "corner stored at {far:?}: {r}");
    run(&mut s, "sketch.constraint.fix", json!({"entity": "a", "fixed": false}));
    assert!((stored(&s, "a") - Vec2::new(76.2, 0.0)).len() < 1e-9, "released at {:?}", stored(&s, "a"));
    assert!((solved(&s, "a") - Vec2::new(76.2, 0.0)).len() < 1e-9, "released, shown at {:?}", solved(&s, "a"));
    no_trouble(&s);
}
