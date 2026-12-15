use cad_values::Vec2;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;
use solidcraft_sketch::{Constraint, ConstraintKind, CurveKind, LinkKind, Sketch};

use crate::{Sel, Session};

fn run(s: &mut Session, cmd: &str, params: Value) -> Value {
    s.execute(cmd, &params).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

fn strs(v: &Value) -> Vec<String> {
    v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default()
}

fn sketch(s: &Session, id: u64) -> &Sketch {
    s.doc.sketch(id).unwrap()
}

fn pos(sk: &Sketch, curve: &str) -> Vec<Vec2> {
    let c = &sk.curves[sk.curve_index(curve).unwrap()];
    c.kind.point_ids().iter().map(|i| sk.point(*i).unwrap()).collect()
}

/// A sketch on XY with a dimensioned, constrained rectangle tied to the origin, a circle with a
/// diameter, an arc, a spline and a point.
fn drawing() -> (Session, Vec<String>, String) {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "A"}));
    let rect = strs(&run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]}))["curves"]);
    run(&mut s, "sketch.constraint.coincident", json!({"a": format!("{}.start", rect[0]), "b": "origin"}));
    run(&mut s, "sketch.dimension", json!({"entities": [rect[0]], "value": 20}));
    run(&mut s, "sketch.dimension", json!({"entities": [rect[1]], "value": 10}));
    let circle = strs(&run(&mut s, "sketch.circle.center", json!({"center": [40, 5], "diameter": 6}))["curves"])[0].clone();
    run(&mut s, "sketch.dimension", json!({"entities": [circle], "type": "diameter", "value": 6}));
    (s, rect, circle)
}

#[test]
fn copy_paste_keeps_internal_constraints_and_dimensions_and_drops_outside_ones() {
    let (mut s, rect, circle) = drawing();
    let sid = s.active_sketch.unwrap();
    let mut entities = rect.clone();
    entities.push(circle.clone());
    let copied = run(&mut s, "sketch.copy", json!({"entities": entities}));
    assert_eq!(copied["curves"], 5);
    let before = sketch(&s, sid).clone();
    let params_before = s.doc.params.len();
    let undo = s.undo.len();
    let out = run(&mut s, "sketch.paste", json!({"at": [100, 50]}));
    assert_eq!(s.undo.len(), undo + 1, "one paste, one undo step");
    let pasted = strs(&out["curves"]);
    assert_eq!(pasted.len(), 5);
    let sk = sketch(&s, sid);
    // The originals are where they were.
    for c in entities.iter() {
        assert_eq!(pos(sk, c), pos(&before, c));
    }
    // Centred on `at`: the copy's bounding box (0..43 x 0..10) centre goes to (100, 50).
    let p0 = pos(sk, &pasted[0]);
    assert!(p0[0].dist(Vec2::new(100.0 - 21.5, 50.0 - 5.0)) < 1e-6, "{p0:?}");
    // The horizontal/vertical, coincident-corner and parallel constraints and the three dimensions
    // came along; the coincidence with the origin did not.
    let new_cons: Vec<_> = sk.constraints.iter().filter(|c| !before.constraints.iter().any(|b| b.id == c.id)).collect();
    let internal = before.constraints.iter().filter(|c| !c.kind.refers_to_point(0)).count();
    assert_eq!(new_cons.len(), internal, "{new_cons:#?}");
    assert!(!new_cons.iter().any(|c| c.kind.refers_to_point(0)));
    let dims: Vec<_> = new_cons.iter().filter(|c| c.kind.is_dimension()).collect();
    assert_eq!(dims.len(), 3);
    // Each pasted dimension has its own parameter.
    assert_eq!(s.doc.params.len(), params_before + 3);
    assert!(dims.iter().all(|d| d.param.is_some() && !before.constraints.iter().any(|b| b.param == d.param)));
    let length = dims
        .iter()
        .find(|d| matches!(d.kind, ConstraintKind::Length { .. } | ConstraintKind::Distance { .. }))
        .and_then(|d| d.param.clone())
        .unwrap();
    // The paste is selected.
    let sel: Vec<_> = s.selection.iter().filter_map(|x| if let Sel::SketchCurve { id, .. } = x { Some(id.clone()) } else { None }).collect();
    assert_eq!(sel, pasted);
    // The pasted rectangle is free to move (the original is held by the origin): dragging it moves it.
    run(&mut s, "sketch.drag", json!({"entity": pasted[0], "from": [p0[0].x, p0[0].y], "to": [p0[0].x + 5.0, p0[0].y + 5.0]}));
    let moved = pos(sketch(&s, sid), &pasted[0]);
    assert!(moved[0].dist(p0[0]) > 1.0, "{moved:?}");
    assert_eq!(pos(sketch(&s, sid), &rect[0]), pos(&before, &rect[0]));
    // Editing a pasted dimension changes the copy only.
    run(&mut s, "parameters.change", json!({"name": length, "expression": "30"}));
    let sk = sketch(&s, sid);
    let span = |c: &str| {
        let p = pos(sk, c);
        p[0].dist(p[1])
    };
    assert!((span(&rect[0]) - 20.0).abs() < 1e-6 && (span(&rect[1]) - 10.0).abs() < 1e-6);
    assert!(pasted[..4].iter().any(|c| (span(c) - 30.0).abs() < 1e-6), "{:?}", pasted.iter().map(|c| span(c)).collect::<Vec<_>>());
}

#[test]
fn paste_is_one_undo_step() {
    let (mut s, rect, circle) = drawing();
    let sid = s.active_sketch.unwrap();
    let before = s.doc.to_json();
    run(&mut s, "sketch.copy", json!({"entities": [rect[0], rect[1], circle]}));
    run(&mut s, "sketch.paste", json!({}));
    assert_ne!(s.doc.to_json(), before);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
    assert_eq!(s.active_sketch, Some(sid));
}

#[test]
fn paste_without_a_position_steps_away_from_the_original_each_time() {
    let (mut s, rect, _) = drawing();
    let sid = s.active_sketch.unwrap();
    run(&mut s, "sketch.copy", json!({"entities": [rect[0]]}));
    let a = strs(&run(&mut s, "sketch.paste", json!({}))["curves"]);
    let b = strs(&run(&mut s, "sketch.paste", json!({}))["curves"]);
    let sk = sketch(&s, sid);
    let (o, pa, pb) = (pos(sk, &rect[0])[0], pos(sk, &a[0])[0], pos(sk, &b[0])[0]);
    // A 20 mm line: steps of 2 mm.
    assert!(pa.dist(o + Vec2::new(2.0, -2.0)) < 1e-6, "{o:?} {pa:?}");
    assert!(pb.dist(o + Vec2::new(4.0, -4.0)) < 1e-6, "{o:?} {pb:?}");
}

#[test]
fn every_kind_of_sketch_geometry_pastes() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let line = strs(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]]}))["curves"]);
    let arc = strs(&run(&mut s, "sketch.arc.three_point", json!({"start": [20, 0], "end": [30, 0], "through": [25, 4]}))["curves"]);
    let circle = strs(&run(&mut s, "sketch.circle.center", json!({"center": [40, 0], "radius": 3}))["curves"]);
    let spline = strs(&run(&mut s, "sketch.spline.fit_point", json!({"points": [[0, 10], [5, 14], [10, 10], [15, 13]]}))["curves"]);
    let point = run(&mut s, "sketch.point", json!({"point": [50, 5]}));
    let point_id = strs(&point["points"]).first().cloned().unwrap_or_else(|| point["point"].as_str().unwrap().to_string());
    let text = run(&mut s, "sketch.text", json!({"text": "Hi", "at": [0, 20], "height": 5}));
    let text_curve = strs(&text["curves"])[0].clone();
    let sid = s.active_sketch.unwrap();
    let before = sketch(&s, sid).clone();
    let mut all: Vec<String> = [line, arc, circle, spline].concat();
    all.push(point_id.clone());
    all.push(text_curve);
    // Copy from the selection, as Ctrl+C does.
    s.selection = all
        .iter()
        .map(|id| if *id == point_id { Sel::SketchPoint { id: id.clone() } } else { Sel::SketchCurve { id: id.clone(), sketch: None } })
        .collect();
    run(&mut s, "sketch.copy", json!({}));
    let out = run(&mut s, "sketch.paste", json!({"translate": [0, 100]}));
    let sk = sketch(&s, sid);
    let new_curves: Vec<_> = sk.curves.iter().filter(|c| !before.curves.iter().any(|b| b.id == c.id)).collect();
    let kinds = |pred: fn(&CurveKind) -> bool| new_curves.iter().filter(|c| pred(&c.kind)).count();
    assert_eq!(kinds(|k| matches!(k, CurveKind::Arc { .. })), 1);
    assert_eq!(kinds(|k| matches!(k, CurveKind::Circle { .. })), 1);
    assert_eq!(
        kinds(|k| matches!(k, CurveKind::Spline { .. }))
            - before.curves.iter().filter(|c| c.link.is_some() && matches!(c.kind, CurveKind::Spline { .. })).count(),
        1
    );
    // The text came as a new, editable text 100 mm up.
    let texts: Vec<_> = sk.links.iter().filter(|l| l.kind == LinkKind::Text).collect();
    assert_eq!(texts.len(), 2);
    let Some(solidcraft_sketch::LinkSource::Text { at, text, .. }) =
        texts.iter().map(|l| &l.source).find(|src| !before.links.iter().any(|b| &b.source == *src))
    else {
        panic!()
    };
    assert_eq!(text, "Hi");
    assert!(at.dist(Vec2::new(0.0, 120.0)) < 1e-9);
    // The lone point.
    assert_eq!(strs(&out["points"]).len(), 1);
    let q = sk.resolve_point(&strs(&out["points"])[0]).and_then(|i| sk.point(i)).unwrap();
    assert!(q.dist(Vec2::new(50.0, 105.0)) < 1e-9);
    // Every pasted curve is selected.
    assert_eq!(s.selection.len(), strs(&out["curves"]).len() + 1);
}

#[test]
fn paste_into_another_sketch_lands_on_its_plane() {
    let (mut s, rect, circle) = drawing();
    run(&mut s, "sketch.copy", json!({"entities": [rect[0], rect[1], rect[2], rect[3], circle]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "B"}));
    let b = s.active_sketch.unwrap();
    let out = run(&mut s, "sketch.paste", json!({}));
    let sk = sketch(&s, b);
    let pasted = strs(&out["curves"]);
    assert_eq!(pasted.len(), 5);
    // Same sketch coordinates, on B's plane; constraints and dimensions came along.
    let p = pos(sk, &pasted[0]);
    assert!(p[0].dist(Vec2::new(0.0, 0.0)) < 1e-6 && p[1].dist(Vec2::new(20.0, 0.0)) < 1e-6, "{p:?}");
    assert_eq!(sk.constraints.iter().filter(|c| c.kind.is_dimension()).count(), 3);
    assert!(!sk.constraints.iter().any(|c| c.kind.refers_to_point(0)));
    let st = s.world_state().unwrap();
    let ss = st.sketch(b).unwrap();
    let w = ss.plane.to_world(Vec2::new(20.0, 10.0));
    assert!(w.y.abs() < 1e-9 && (w.x - 20.0).abs() < 1e-9, "{w:?}");
    // A profile closes on B.
    run(&mut s, "sketch.finish", json!({}));
    assert!(!s.model.state().sketches.iter().find(|x| x.feature == b).unwrap().profiles.is_empty());
}

#[test]
fn copy_and_paste_refuse_politely() {
    let mut s = crate::session();
    assert!(s.execute("sketch.copy", &json!({"entities": ["l1"]})).is_err());
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    assert!(s.execute("sketch.paste", &json!({})).is_err(), "nothing copied");
    assert!(s.execute("sketch.copy", &json!({})).is_err(), "nothing selected");
    assert!(s.execute("sketch.copy", &json!({"entities": ["nope"]})).is_err());
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]]}));
    run(&mut s, "sketch.copy", json!({"entities": ["l1"]}));
    for bad in [json!({"at": [f64::MAX, 0]}), json!({"at": "x"}), json!({"translate": [1e308, 1e308]})] {
        let doc = s.doc.to_json();
        assert!(s.execute("sketch.paste", &bad).is_err(), "{bad}");
        assert_eq!(s.doc.to_json(), doc);
    }
}

#[test]
fn cut_copies_and_deletes_in_one_step_and_pastes_back_in_place() {
    let (mut s, rect, circle) = drawing();
    let sid = s.active_sketch.unwrap();
    let before = sketch(&s, sid).clone();
    let undo = s.undo.len();
    run(&mut s, "sketch.cut", json!({"entities": [circle]}));
    assert_eq!(s.undo.len(), undo + 1);
    assert!(sketch(&s, sid).curve_index(&circle).is_none());
    // Pasted back without a position: where it was, with its diameter.
    let pasted = strs(&run(&mut s, "sketch.paste", json!({}))["curves"]);
    let sk = sketch(&s, sid);
    assert_eq!(pos(sk, &pasted[0]), pos(&before, &circle));
    assert!(sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Diameter { .. })));
    assert_eq!(pos(sk, &rect[0]), pos(&before, &rect[0]));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(sketch(&s, sid), &before);
}

/// Parameters that are not a JSON object (a number, text, a list) are an error, not a panic:
/// `sketch.cut` and `sketch.paste` add keys to a copy of the parameters, and serde_json panics
/// when a key is set on anything but an object (#1536, found by `hostile_params_never_panic`).
#[test]
fn clipboard_commands_refuse_parameters_that_are_not_an_object() {
    let (mut s, rect, _) = drawing();
    run(&mut s, "sketch.copy", json!({"entities": [rect[0].clone()]}));
    for id in ["sketch.cut", "sketch.copy", "sketch.paste"] {
        for hostile in [json!(true), json!(-1), json!(1e308), json!("nope"), json!([]), json!([0, 0, 0]), json!([{"x": 1}])] {
            let result = s.execute(id, &hostile);
            assert!(!matches!(result, Err(crate::EngineError::Internal(..))), "{id} {hostile} panicked inside the command: {result:?}");
            assert!(result.is_err(), "{id} {hostile} should be refused");
        }
    }
    // Nothing was cut or pasted by the refused calls.
    assert!(s.execute("sketch.paste", &json!({})).is_ok(), "the clipboard still holds the copy");
}

/// Sketch geometry copied in one design pastes into a sketch of another (#9258): at the same
/// coordinates, with its constraints and dimensions. A dimension that named the first design's
/// parameter keeps its value as a number in its unit (the other design's `w` is another thing);
/// one typed as a number keeps it.
#[test]
fn sketch_geometry_pastes_into_another_design_with_values_not_foreign_parameters() {
    let mut a = crate::session();
    run(&mut a, "parameters.change", json!({"name": "w", "expression": "1 in"}));
    run(&mut a, "sketch.create", json!({"plane": "XY"}));
    let rect = strs(&run(&mut a, "sketch.rectangle.two_point", json!({"p0": [5, 5], "p1": [30, 15]}))["curves"]);
    run(&mut a, "sketch.dimension", json!({"entities": [rect[0]], "value": "w"}));
    run(&mut a, "sketch.dimension", json!({"entities": [rect[1]], "value": 10}));
    let sa = a.active_sketch.unwrap();
    let corner = pos(sketch(&a, sa), &rect[0]);
    run(&mut a, "sketch.copy", json!({"entities": rect}));
    let clip = a.sketch_clipboard.clone().unwrap();

    let mut b = crate::session();
    // Another design with its own `w`, and a sketch with the copied one's id.
    run(&mut b, "parameters.change", json!({"name": "w", "expression": "3 mm"}));
    run(&mut b, "sketch.create", json!({"plane": "XZ"}));
    let sb = b.active_sketch.unwrap();
    assert_eq!(sb, sa, "same id: the copy must still not be offset as if pasted back into its own sketch");
    b.sketch_clipboard = Some(clip.for_another_design());
    let pasted = strs(&run(&mut b, "sketch.paste", json!({}))["curves"]);
    assert_eq!(pasted.len(), 4);
    let sk = sketch(&b, sb);
    let at = pos(sk, &pasted[0]);
    assert!(at.iter().zip(&corner).all(|(p, q)| p.dist(*q) < 1e-6), "{at:?} vs {corner:?}");
    let exprs: Vec<String> = sk.constraints.iter().filter_map(|c| c.param.as_ref()).filter_map(|n| b.doc.param(n)).map(|p| p.expr.clone()).collect();
    assert_eq!(exprs.len(), 2, "{exprs:?}");
    assert!(exprs.iter().all(|e| solidcraft_doc::expr::references(e).is_empty()), "{exprs:?}");
    assert!(exprs.iter().any(|e| e == "10"), "{exprs:?}");
    let width = sk.constraints.iter().filter_map(|c| c.kind.value()).fold(0.0_f64, f64::max);
    assert!((width - 25.4).abs() < 1e-6, "the width stays 1 in, not the other design's w: {width}");
    assert!(b.doc.params.iter().filter(|p| p.name == "w").all(|p| p.expr == "3 mm"), "its own w is untouched");
    // Each paste without a position lands at the copied coordinates.
    let again = strs(&run(&mut b, "sketch.paste", json!({}))["curves"]);
    let at = pos(sketch(&b, sb), &again[0]);
    assert!(at.iter().zip(&corner).all(|(p, q)| p.dist(*q) < 1e-6), "{at:?}");
}

fn volume(s: &Session) -> f64 {
    s.model.state().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).sum()
}

/// A design with sketch `Small` (a 10 x 10 square from the origin) extruded 5 mm, then sketch
/// `Big` (a dimensioned 30 x 20 rectangle tied to the origin) on the same plane.
fn two_sketches() -> Session {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Small"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Small", "distance": 5.0, "operation": "new_body"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Big"}));
    let rect = strs(&run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [30, 20]}))["curves"]);
    run(&mut s, "sketch.constraint.coincident", json!({"a": format!("{}.start", rect[0]), "b": "origin"}));
    run(&mut s, "sketch.dimension", json!({"entities": [rect[0]], "value": 30}));
    run(&mut s, "sketch.dimension", json!({"entities": [rect[1]], "value": 20}));
    run(&mut s, "sketch.finish", json!({}));
    s
}

/// Replace Sketch (#11125): the sketch keeps its feature, and the extrude built on it now makes
/// the other sketch's shape (10 x 10 x 5 = 500 mm³ becomes 30 x 20 x 5 = 3000 mm³). The copy's
/// constraints come along, the one to the origin tied to this sketch's origin, its dimensions
/// with their own parameters; the source is untouched; one undo step puts it all back.
#[test]
fn replace_sketch_gives_a_sketch_another_sketchs_contents_and_keeps_its_features() {
    let mut s = two_sketches();
    assert!((volume(&s) - 500.0).abs() < 1e-6, "{}", volume(&s));
    let small = s.doc.find_feature("Small").unwrap().id;
    let big = s.doc.find_feature("Big").unwrap().id;
    let features = s.doc.features.len();
    let params = s.doc.params.len();
    let source = s.doc.sketch(big).unwrap().clone();
    let before = s.doc.to_json();

    let out = run(&mut s, "sketch.replace", json!({"sketch": "Small", "from": "Big"}));
    assert_eq!(out["sketch_id"], json!(small));
    assert_eq!(strs(&out["curves"]).len(), 4);
    assert_eq!(s.doc.features.len(), features, "no feature added or removed");
    assert_eq!(s.doc.find_feature("Small").map(|f| f.id), Some(small), "the sketch keeps its id and name");
    assert!((volume(&s) - 3000.0).abs() < 1e-6, "the extrude follows: {}", volume(&s));
    let sk = sketch(&s, small);
    assert_eq!(sk.constraints.len(), source.constraints.len(), "every constraint comes along");
    assert_eq!(sk.points.iter().filter(|q| q.id == "origin").count(), 1, "one origin");
    let origin = sk.points.iter().position(|q| q.id == "origin").unwrap();
    assert!(
        sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Coincident { p, q } if p == origin || q == origin)),
        "the corner stays tied to the origin: {:?}",
        sk.constraints
    );
    let names: Vec<String> = sk.constraints.iter().filter_map(|c| c.param.clone()).collect();
    let theirs: Vec<String> = source.constraints.iter().filter_map(|c| c.param.clone()).collect();
    assert_eq!(names.len(), 2);
    assert!(names.iter().all(|n| !theirs.contains(n)), "its own parameters: {names:?} vs {theirs:?}");
    assert_eq!(s.doc.params.len(), params + 2);
    assert_eq!(serde_json::to_value(s.doc.sketch(big).unwrap()).unwrap(), serde_json::to_value(&source).unwrap(), "the source is untouched");
    // Its dimensions drive it: a new width changes this sketch only.
    run(&mut s, "parameters.change", json!({"name": names[0], "expression": "40"}));
    assert!((volume(&s) - 4000.0).abs() < 1e-6, "{}", volume(&s));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before, "one undo step");
}

/// A sketch's name belongs to the component that holds it (#11258). The components Left and Right
/// each hold a sketch `Source`, Left's made first. Replacing Right's `Target` from `Source` takes
/// Right's own (three lines), not Left's (one line). From the design root, which holds neither,
/// the shared name is refused with both ids.
#[test]
fn replace_sketch_takes_its_source_from_the_component_that_asks() {
    let mut s = crate::session();
    let make = |s: &mut Session, name: &str, lines: &[[[f64; 2]; 2]]| {
        let id = run(s, "sketch.create", json!({"plane": "XY", "name": name}))["sketch"].as_u64().unwrap();
        for line in lines {
            run(s, "sketch.line", json!({"points": line}));
        }
        run(s, "sketch.finish", json!({}));
        id
    };
    run(&mut s, "component.create", json!({"name": "Left"}));
    let left = make(&mut s, "Source", &[[[0.0, 0.0], [10.0, 0.0]]]);
    run(&mut s, "component.create", json!({"name": "Right", "parent": 0}));
    let right = make(&mut s, "Source", &[[[0.0, 0.0], [10.0, 0.0]], [[0.0, 5.0], [10.0, 5.0]], [[0.0, 9.0], [10.0, 9.0]]]);
    let target = make(&mut s, "Target", &[[[0.0, 0.0], [1.0, 1.0]]]);
    assert_eq!(sketch(&s, right).curves.len(), 3);
    run(&mut s, "sketch.replace", json!({"sketch": target, "from": "Source"}));
    assert_eq!(sketch(&s, target).curves.len(), 3, "Right's own `Source` came in, not Left's");
    run(&mut s, "component.activate", json!({"component": 0}));
    let why = s.execute("sketch.replace", &json!({"sketch": target, "from": "Source"})).unwrap_err().to_string();
    assert!(why.contains(&format!("{left}, {right}")), "{why}");
}

/// The old contents' dimension parameters go with them, unless something else uses them; a
/// parameter the user made stays.
#[test]
fn replace_sketch_drops_the_old_dimension_parameters_nothing_else_uses() {
    let mut s = two_sketches();
    run(&mut s, "parameters.change", json!({"name": "w", "expression": "12"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Third"}));
    let rect = strs(&run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [12, 8]}))["curves"]);
    run(&mut s, "sketch.dimension", json!({"entities": [rect[0]], "value": "w"}));
    run(&mut s, "sketch.dimension", json!({"entities": [rect[1]], "value": 8}));
    run(&mut s, "sketch.finish", json!({}));
    let third = s.doc.find_feature("Third").unwrap().id;
    let params: Vec<String> = sketch(&s, third).constraints.iter().filter_map(|c| c.param.clone()).collect();
    assert_eq!(params.len(), 2, "{params:?}");
    run(&mut s, "sketch.replace", json!({"sketch": third, "from": "Small"}));
    for name in &params {
        let kept = s.doc.param(name);
        assert!(kept.is_none_or(|p| !p.model), "`{name}` went with the old dimension: {kept:?}");
    }
    assert!(s.doc.param("w").is_some(), "the user's parameter stays");
}

/// A feature that names the old contents' curves (here a profile picked by its curve ids) never
/// takes the new contents' curves that happen to get the same ids: the new ids carry on from the
/// old ones, so the reference finds nothing and the feature says so, instead of quietly building
/// from unrelated geometry (30 x 20 x 5 = 3000 mm³ here).
#[test]
fn replace_sketch_never_rebinds_a_reference_to_an_old_curve_onto_a_new_one() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Small"}));
    let square = strs(&run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}))["curves"]);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Small", "distance": 5.0, "operation": "new_body", "profiles": [{"curves": square}]}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Big"}));
    let rect = strs(&run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [30, 20]}))["curves"]);
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(square, rect, "both sketches numbered their curves alike: {square:?} {rect:?}");
    assert!((volume(&s) - 500.0).abs() < 1e-6, "{}", volume(&s));
    let before = s.doc.to_json();
    match s.execute("sketch.replace", &json!({"sketch": "Small", "from": "Big"})) {
        Ok(out) => {
            let new = strs(&out["curves"]);
            assert!(new.iter().all(|id| !square.contains(id)), "new ids, not the old ones again: {new:?} vs {square:?}");
            assert!(s.model.results.iter().any(|r| r.error.is_some()), "the extrude says its curves are gone");
        }
        Err(_) => assert_eq!(s.doc.to_json(), before, "a refused replace changes nothing"),
    }
    assert!((volume(&s) - 3000.0).abs() > 1.0, "never built from the unrelated new curves: {}", volume(&s));
}

/// The issue's case (#21550): a sketch's edited copy is brought back with `keep_ids`, and the
/// features that name its curves still build. The extrude picks its profile by curve ids and the
/// fillet's edge is named after the extrude's side faces, which carry those ids. Here the square
/// (10 x 10 x 5) becomes a 12 x 10 rectangle with the same ids, so the result is
/// 12 x 10 x 5 = 600 mm³ less the R1 round on one 5 mm upright edge, (1 - π/4) x 5 mm³.
/// Without `keep_ids` the same replace leaves the fillet's edge unknown.
#[test]
fn replace_sketch_with_keep_ids_keeps_the_features_built_on_its_curves() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Part"}));
    let square = strs(&run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}))["curves"]);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Part", "distance": 5.0, "operation": "new_body", "profiles": [{"curves": square}]}));
    run(&mut s, "solid.fillet", json!({"edges": [[10, 10, 2.5]], "radius": 1}));
    let round = (1.0 - std::f64::consts::FRAC_PI_4) * 5.0;
    assert!((volume(&s) - (500.0 - round)).abs() < 1e-3, "{}", volume(&s));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Edited"}));
    let edited = strs(&run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [12, 10]}))["curves"]);
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(square, edited, "both sketches numbered their curves alike: {square:?} {edited:?}");
    let before = s.doc.to_json();

    let out = run(&mut s, "sketch.replace", json!({"sketch": "Part", "from": "Edited", "keep_ids": true}));
    assert_eq!(strs(&out["curves"]), square, "the source's curve ids");
    for id in &square {
        assert_eq!(out["ids"][id], json!(id), "{out}");
    }
    let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "the extrude and the fillet still find their curves: {errors:?}");
    assert!((volume(&s) - (600.0 - round)).abs() < 1e-3, "{}", volume(&s));

    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before, "one undo step");
    // The default renumbers, so the features that named the old curves say so.
    if let Ok(out) = s.execute("sketch.replace", &json!({"sketch": "Part", "from": "Edited"})) {
        let new = strs(&out["curves"]);
        assert!(new.iter().all(|id| !square.contains(id)), "new ids: {new:?}");
        for (from, to) in square.iter().zip(&new) {
            assert_eq!(out["ids"][from], json!(to), "{out}");
        }
        assert!(s.model.results.iter().any(|r| r.error.is_some()), "a feature says its curves are gone");
    }
}

/// `keep_ids` also gives the copied points their source ids, and the ids of what the target
/// sketch held before are free to take: nothing of the old contents is left to clash with.
#[test]
fn replace_sketch_with_keep_ids_keeps_point_ids_over_the_old_contents() {
    let mut s = two_sketches();
    let big = s.doc.find_feature("Big").unwrap().id;
    let small = s.doc.find_feature("Small").unwrap().id;
    let source = s.doc.sketch(big).unwrap().clone();
    let out = run(&mut s, "sketch.replace", json!({"sketch": "Small", "from": "Big", "keep_ids": true}));
    let sk = sketch(&s, small);
    let ids = |k: &Sketch| -> Vec<String> { k.curves.iter().map(|c| c.id.clone()).chain(k.points.iter().map(|q| q.id.clone())).collect() };
    let (mut mine, mut theirs) = (ids(sk), ids(&source));
    mine.sort();
    theirs.sort();
    assert_eq!(mine, theirs, "the same curve and point ids as the source");
    let map = out["ids"].as_object().unwrap();
    assert!(map.iter().all(|(k, v)| v.as_str() == Some(k.as_str())), "{map:?}");
    assert!((volume(&s) - 3000.0).abs() < 1e-6, "{}", volume(&s));
}

/// Sketch contents come from a sketch in another design file, at the same sketch coordinates; a
/// dimension that named that design's parameter keeps its value, without the parameter.
#[test]
fn replace_sketch_takes_a_sketch_from_another_design_file() {
    let dir = std::env::temp_dir().join(format!("solidcraft-replace-sketch-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Other.sc");
    let mut other = crate::session();
    run(&mut other, "parameters.change", json!({"name": "w", "expression": "1 in"}));
    run(&mut other, "sketch.create", json!({"plane": "XZ", "name": "Plate"}));
    let rect = strs(&run(&mut other, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [25.4, 10]}))["curves"]);
    run(&mut other, "sketch.dimension", json!({"entities": [rect[0]], "value": "w"}));
    run(&mut other, "sketch.finish", json!({}));
    run(&mut other, "file.save_as", json!({"path": path.to_string_lossy()}));

    let mut s = two_sketches();
    let file = path.to_string_lossy().to_string();
    let out = run(&mut s, "sketch.replace", json!({"sketch": "Small", "from": "Plate", "file": file}));
    assert_eq!(out["file"], json!(file));
    assert!((volume(&s) - 25.4 * 10.0 * 5.0).abs() < 1e-6, "{}", volume(&s));
    assert!(s.doc.param("w").is_none(), "the other design's parameter is not brought in");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn replace_sketch_refuses_bad_requests_and_leaves_the_design_as_it_was() {
    let mut s = two_sketches();
    let before = s.doc.to_json();
    let extrude = s.doc.features.iter().find(|f| !matches!(f.kind, solidcraft_doc::FeatureKind::Sketch { .. })).unwrap().id;
    for bad in [
        json!({"sketch": "Small"}),
        json!({"sketch": "Small", "from": "Small"}),
        json!({"sketch": "Small", "from": "Nope"}),
        json!({"sketch": "Small", "from": 1.5}),
        json!({"sketch": "Small", "from": [1]}),
        json!({"sketch": "Small", "from": extrude}),
        json!({"sketch": "Nope", "from": "Big"}),
        json!({"from": "Big"}),
        json!({"sketch": "Small", "from": "Big", "file": 3}),
        json!({"sketch": "Small", "from": "Big", "keep_ids": "yes"}),
        json!({"sketch": "Small", "from": "Big", "keep_ids": 1}),
        json!({"sketch": "Small", "from": "Big", "file": "Z:/no/such/file.solidcraft"}),
        json!([1, 2]),
        json!("text"),
    ] {
        assert!(s.execute("sketch.replace", &bad).is_err(), "{bad}");
        assert_eq!(s.doc.to_json(), before, "{bad}");
    }
}

/// Copying a shape that uses `Equal` constraints to tie its edges to an earlier shape in the same
/// sketch keeps those `Equal` constraints on paste in that sketch, while positional outside
/// constraints (like coincidence to the origin) are still dropped so the copy moves freely (#15664).
#[test]
fn copy_paste_keeps_external_equal_constraints_within_same_sketch() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "A"}));
    let rect1 = strs(&run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]}))["curves"]);
    run(&mut s, "sketch.constraint.coincident", json!({"a": format!("{}.start", rect1[0]), "b": "origin"}));
    run(&mut s, "sketch.dimension", json!({"entities": [rect1[0]], "value": 20}));
    let width_param = sketch(&s, s.active_sketch.unwrap()).constraints.iter().find(|c| c.kind.is_dimension()).and_then(|c| c.param.clone()).unwrap();
    run(&mut s, "sketch.dimension", json!({"entities": [rect1[1]], "value": 10}));

    // Copy rect1 -> paste rect2, delete rect2's dimensions, and tie rect2 to rect1 via Equal
    // (covering both `a` external and `b` external) plus a coincident anchor to the origin.
    run(&mut s, "sketch.copy", json!({"entities": rect1}));
    let paste2 = run(&mut s, "sketch.paste", json!({"at": [50, 0]}));
    let rect2 = strs(&paste2["curves"]);
    let sid = s.active_sketch.unwrap();
    let rect2_dims: Vec<String> = sketch(&s, sid)
        .constraints
        .iter()
        .filter(|c| strs(&paste2["constraints"]).contains(&c.id) && c.kind.is_dimension())
        .map(|c| c.id.clone())
        .collect();
    run(&mut s, "sketch.delete", json!({"entities": rect2_dims}));
    run(&mut s, "sketch.constraint.equal", json!({"a": rect1[0], "b": rect2[0]}));
    run(&mut s, "sketch.constraint.equal", json!({"a": rect2[1], "b": rect1[1]}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": format!("{}.start", rect2[0]), "b": "origin"}));

    // Copy rect2 -> paste rect3: both external Equals come along, while the origin coincidence drops.
    let copied = run(&mut s, "sketch.copy", json!({"entities": rect2}));
    let before = sketch(&s, sid).clone();
    let paste3 = run(&mut s, "sketch.paste", json!({"at": [120, 40]}));
    let rect3 = strs(&paste3["curves"]);
    assert_eq!(rect3.len(), 4);
    assert_eq!(strs(&paste3["constraints"]).len(), copied["constraints"].as_u64().unwrap() as usize);

    let sk = sketch(&s, sid);
    let new_cons: Vec<_> = sk.constraints.iter().filter(|c| !before.constraints.iter().any(|b| b.id == c.id)).collect();
    assert!(!new_cons.iter().any(|c| c.kind.refers_to_point(0)), "origin anchor stays behind: {new_cons:#?}");
    let r1_0 = sk.curve_index(&rect1[0]).unwrap();
    let r1_1 = sk.curve_index(&rect1[1]).unwrap();
    let r3_0 = sk.curve_index(&rect3[0]).unwrap();
    let r3_1 = sk.curve_index(&rect3[1]).unwrap();
    assert!(new_cons.iter().any(|c| c.kind == ConstraintKind::Equal { a: r1_0, b: r3_0 }), "{new_cons:#?}");
    assert!(new_cons.iter().any(|c| c.kind == ConstraintKind::Equal { a: r3_1, b: r1_1 }), "{new_cons:#?}");

    // The pasted shape moves freely, and resizing rect1 drives both rect2 and rect3.
    let p0 = pos(sk, &rect3[0])[0];
    run(&mut s, "sketch.drag", json!({"entity": rect3[0], "from": [p0.x, p0.y], "to": [p0.x + 10.0, p0.y + 5.0]}));
    assert!(pos(sketch(&s, sid), &rect3[0])[0].dist(p0) > 1.0);
    run(&mut s, "parameters.change", json!({"name": width_param, "expression": "35"}));
    let span = |c: &str| {
        let p = pos(sketch(&s, sid), c);
        p[0].dist(p[1])
    };
    assert!((span(&rect1[0]) - 35.0).abs() < 1e-6);
    assert!((span(&rect2[0]) - 35.0).abs() < 1e-6);
    assert!((span(&rect3[0]) - 35.0).abs() < 1e-6);
}

/// `sketch.cut` + `sketch.paste` in the same sketch keeps external `Equal` constraints when the
/// referenced curve still exists, and drops them cleanly when that curve was deleted.
#[test]
fn cut_paste_keeps_external_equal_while_referenced_curve_exists() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let l1 = strs(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0]]}))["curves"])[0].clone();
    let l2 = strs(&run(&mut s, "sketch.line", json!({"points": [[0, 10], [20, 10]]}))["curves"])[0].clone();
    let l3 = strs(&run(&mut s, "sketch.line", json!({"points": [[0, 20], [15, 20]]}))["curves"])[0].clone();
    let l4 = strs(&run(&mut s, "sketch.line", json!({"points": [[0, 30], [15, 30]]}))["curves"])[0].clone();
    run(&mut s, "sketch.dimension", json!({"entities": [l1], "value": 20}));
    let sid = s.active_sketch.unwrap();
    let param = sketch(&s, sid).constraints.iter().find(|c| c.kind.is_dimension()).and_then(|c| c.param.clone()).unwrap();
    run(&mut s, "sketch.constraint.equal", json!({"a": l1, "b": l2}));
    run(&mut s, "sketch.constraint.equal", json!({"a": l3, "b": l4}));

    run(&mut s, "sketch.cut", json!({"entities": [l2]}));
    let pasted = strs(&run(&mut s, "sketch.paste", json!({}))["curves"])[0].clone();
    let sk = sketch(&s, sid);
    let i1 = sk.curve_index(&l1).unwrap();
    let ip = sk.curve_index(&pasted).unwrap();
    assert!(sk.constraints.iter().any(|c| c.kind == ConstraintKind::Equal { a: i1, b: ip }));
    run(&mut s, "parameters.change", json!({"name": param, "expression": "28"}));
    let p = pos(sketch(&s, sid), &pasted);
    assert!((p[0].dist(p[1]) - 28.0).abs() < 1e-6);

    // If the referenced curve is deleted before paste, the dangling Equal is dropped without error.
    run(&mut s, "sketch.copy", json!({"entities": [l4]}));
    run(&mut s, "sketch.delete", json!({"entities": [l3]}));
    let out = run(&mut s, "sketch.paste", json!({"translate": [0, 10]}));
    assert_eq!(strs(&out["curves"]).len(), 1);
    assert!(strs(&out["constraints"]).is_empty());
}

/// External `Equal` constraints are never carried into another sketch or another design, even when
/// the target sketch has a curve with the same id.
#[test]
fn external_equal_is_dropped_when_pasting_to_another_sketch_or_design() {
    let mut a = crate::session();
    run(&mut a, "sketch.create", json!({"plane": "XY", "name": "A"}));
    let l1 = strs(&run(&mut a, "sketch.line", json!({"points": [[0, 0], [20, 0]]}))["curves"])[0].clone();
    let l2 = strs(&run(&mut a, "sketch.line", json!({"points": [[0, 10], [20, 10]]}))["curves"])[0].clone();
    run(&mut a, "sketch.constraint.equal", json!({"a": l1, "b": l2}));
    run(&mut a, "sketch.copy", json!({"entities": [l2]}));
    let clip = a.sketch_clipboard.clone().unwrap();

    // Pasting into a second sketch in the same design drops the external Equal.
    run(&mut a, "sketch.finish", json!({}));
    run(&mut a, "sketch.create", json!({"plane": "XZ", "name": "B"}));
    let sb = a.active_sketch.unwrap();
    run(&mut a, "sketch.line", json!({"points": [[0, 0], [50, 0]]}));
    let out_b = run(&mut a, "sketch.paste", json!({}));
    assert_eq!(strs(&out_b["curves"]).len(), 1);
    assert!(strs(&out_b["constraints"]).is_empty());
    assert!(!sketch(&a, sb).constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Equal { .. })));

    // Pasting into another design (even with matching sketch and curve ids) drops the external Equal.
    let mut b = crate::session();
    run(&mut b, "sketch.create", json!({"plane": "XY", "name": "A"}));
    let sb2 = b.active_sketch.unwrap();
    assert_eq!(sb2, 1);
    let other_l1 = strs(&run(&mut b, "sketch.line", json!({"points": [[0, 0], [50, 0]]}))["curves"])[0].clone();
    assert_eq!(other_l1, l1);
    b.sketch_clipboard = Some(clip.for_another_design());
    let out_other = run(&mut b, "sketch.paste", json!({}));
    assert_eq!(strs(&out_other["curves"]).len(), 1);
    assert!(strs(&out_other["constraints"]).is_empty());
    assert!(!sketch(&b, sb2).constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Equal { .. })));
}

#[test]
fn copied_spline_keeps_its_guides_and_can_delete_one_after_paste() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let out = run(&mut s, "sketch.spline.fit_point", json!({"points": [[0, 0], [8, 6], [17, 2], [25, 10], [20, 18], [3, 15]]}));
    let spline = out["curves"][0].as_str().unwrap().to_owned();
    let sid = s.active_sketch.unwrap();
    run(&mut s, "sketch.spline.handles", json!({"curve": spline}));
    run(&mut s, "sketch.copy", json!({"entities": [spline]}));
    run(&mut s, "sketch.paste", json!({"at": [100, 50]}));
    let sk = sketch(&s, sid);
    sk.validate_spline_handles().unwrap();
    let pasted = sk.curves.iter().find(|c| c.id != spline && matches!(c.kind, CurveKind::Spline { .. })).unwrap();
    let guides: Vec<_> = sk.curves.iter().filter(|c| c.spline_handle_of.as_deref() == Some(pasted.id.as_str())).collect();
    assert_eq!(guides.len(), 6);
    let third = guides[2].id.clone();
    run(&mut s, "sketch.delete", json!({"entities": [third]}));
    let sk = sketch(&s, sid);
    sk.validate_spline_handles().unwrap();
    let back: Sketch = serde_json::from_str(&serde_json::to_string(sk).unwrap()).unwrap();
    back.validate_spline_handles().unwrap();
}

fn spline_with_guides(control: bool) -> (Session, u64, String, Vec<String>) {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Source"}));
    let sid = s.active_sketch.unwrap();
    let command = if control { "sketch.spline.control_point" } else { "sketch.spline.fit_point" };
    let spline = run(&mut s, command, json!({"points": [[2, 3], [8, 6], [17, 2], [25, 10]]}))["curves"][0].as_str().unwrap().to_owned();
    let command = if control { "sketch.spline.control_polygon" } else { "sketch.spline.handles" };
    run(&mut s, command, json!({"curve": spline}));
    let guides = sketch(&s, sid)
        .curves
        .iter()
        .filter(|c| c.spline_handle_of.as_deref() == Some(spline.as_str()) || c.spline_control_polygon_of.as_deref() == Some(spline.as_str()))
        .map(|c| c.id.clone())
        .collect();
    (s, sid, spline, guides)
}

fn assert_owned_spline_guides(sk: &Sketch, spline: &str, control: bool) {
    sk.validate_spline_handles().unwrap();
    let CurveKind::Spline { pts, handles, control: actual_control, .. } = &sk.curves[sk.curve_index(spline).unwrap()].kind else {
        panic!("expected a spline");
    };
    assert_eq!(*actual_control, control);
    let guides: Vec<_> = sk
        .curves
        .iter()
        .filter(|c| if control { c.spline_control_polygon_of.as_deref() == Some(spline) } else { c.spline_handle_of.as_deref() == Some(spline) })
        .collect();
    assert_eq!(guides.len(), if control { pts.len() - 1 } else { pts.len() });
    for (i, guide) in guides.iter().enumerate() {
        assert!(guide.construction);
        let CurveKind::Line { a, b } = guide.kind else { panic!("expected a guide line") };
        let endpoints = if control { [pts[i], pts[i + 1]] } else { [pts[i], handles[i]] };
        assert!([a, b] == endpoints || [b, a] == endpoints);
    }
}

#[test]
fn copied_guides_without_their_spline_become_plain_construction_lines() {
    for control in [false, true] {
        let (mut s, sid, _, guides) = spline_with_guides(control);
        run(&mut s, "sketch.copy", json!({"entities": guides}));
        let pasted = strs(&run(&mut s, "sketch.paste", json!({"at": [100, 50]}))["curves"]);
        assert_eq!(pasted.len(), guides.len());
        let sk = sketch(&s, sid);
        for id in pasted {
            let curve = &sk.curves[sk.curve_index(&id).unwrap()];
            assert!(matches!(curve.kind, CurveKind::Line { .. }) && curve.construction);
            assert!(curve.spline_handle_of.is_none());
            assert!(curve.spline_control_polygon_of.is_none());
        }
        sk.validate_spline_handles().unwrap();
    }
}

#[test]
fn partial_guide_selection_copies_all_guides_and_repeated_pastes_are_independent() {
    for control in [false, true] {
        let (mut s, sid, spline, guides) = spline_with_guides(control);
        run(&mut s, "sketch.copy", json!({"entities": [spline, guides[0]]}));
        let mut owners = vec![spline];
        for at in [[100, 50], [200, 50]] {
            let pasted = strs(&run(&mut s, "sketch.paste", json!({"at": at}))["curves"]);
            assert_eq!(pasted.len(), guides.len() + 1);
            let sk = sketch(&s, sid);
            let owner = pasted.iter().find(|id| matches!(sk.curves[sk.curve_index(id).unwrap()].kind, CurveKind::Spline { .. })).unwrap();
            assert!(!owners.contains(owner));
            assert_owned_spline_guides(sk, owner, control);
            owners.push(owner.clone());
        }
        let sk = sketch(&s, sid);
        for owner in &owners {
            assert_owned_spline_guides(sk, owner, control);
        }
        // Each paste has new points as well as new curve/owner ids.
        let points: Vec<Vec<usize>> = owners
            .iter()
            .map(|owner| {
                let CurveKind::Spline { pts, handles, .. } = &sk.curves[sk.curve_index(owner).unwrap()].kind else { panic!("expected a spline") };
                pts.iter().chain(handles).copied().collect()
            })
            .collect();
        for i in 0..points.len() {
            for j in 0..i {
                assert!(points[i].iter().all(|p| !points[j].contains(p)));
            }
        }
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sketch.create", json!({"plane": "XZ"}));
        let target = s.active_sketch.unwrap();
        run(&mut s, "sketch.paste", json!({"at": [50, 50]}));
        let sk = sketch(&s, target);
        assert_eq!(sk.curves.len(), guides.len() + 1);
        let owner = sk.curves.iter().find(|c| matches!(c.kind, CurveKind::Spline { .. })).unwrap();
        assert_owned_spline_guides(sk, &owner.id, control);
        for owner in owners {
            assert_owned_spline_guides(sketch(&s, sid), &owner, control);
        }
    }
}

#[test]
fn replace_spline_remaps_guide_owners_with_and_without_keep_ids() {
    for control in [false, true] {
        for keep_ids in [false, true] {
            let (mut s, source, spline, guides) = spline_with_guides(control);
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Target"}));
            let target = s.active_sketch.unwrap();
            run(&mut s, "sketch.line", json!({"points": [[40, 40], [50, 40]]}));
            run(&mut s, "sketch.replace", json!({"from": "Source", "keep_ids": keep_ids}));
            let sk = sketch(&s, target);
            assert_eq!(sk.curves.len(), guides.len() + 1);
            let owner = sk.curves.iter().find(|c| matches!(c.kind, CurveKind::Spline { .. })).unwrap();
            assert_owned_spline_guides(sk, &owner.id, control);
            if keep_ids {
                assert_eq!(owner.id, spline);
                for guide in &guides {
                    assert!(sk.curve_index(guide).is_some());
                }
                let original = sketch(&s, source);
                let CurveKind::Spline { pts: original_pts, handles: original_handles, .. } =
                    &original.curves[original.curve_index(&spline).unwrap()].kind
                else {
                    panic!("expected a spline")
                };
                let CurveKind::Spline { pts, handles, .. } = &owner.kind else { panic!("expected a spline") };
                for (a, b) in original_pts.iter().chain(original_handles).zip(pts.iter().chain(handles)) {
                    assert_eq!(original.points[*a].id, sk.points[*b].id);
                }
            }
            assert_owned_spline_guides(sketch(&s, source), &spline, control);
        }
    }
}

/// A suppressed dimension is kept by copy and paste (#26053): the copy is suppressed too, so it
/// drives nothing until restored, and the original stays suppressed.
#[test]
fn copy_paste_keeps_a_dimension_suppressed() {
    let (mut s, rect, _circle) = drawing();
    let sid = s.active_sketch.unwrap();
    let dim = sketch(&s, sid).constraints.iter().find(|c| c.kind.is_dimension()).map(|c| c.id.clone()).unwrap();
    run(&mut s, "sketch.suppress", json!({"constraints": [dim], "suppressed": true}));
    let count = |s: &Session| sketch(s, sid).constraints.iter().filter(|c| c.suppressed).count();
    assert_eq!(count(&s), 1);
    run(&mut s, "sketch.copy", json!({"entities": rect}));
    let out = run(&mut s, "sketch.paste", json!({"at": [100, 50]}));
    let sk = sketch(&s, sid);
    let pasted: Vec<_> = sk.constraints.iter().filter(|c| strs(&out["constraints"]).contains(&c.id) && c.kind.is_dimension()).collect();
    assert_eq!(pasted.len(), 2, "both rectangle dimensions came along: {pasted:?}");
    assert_eq!(pasted.iter().filter(|c| c.suppressed).count(), 1, "the one that was suppressed: {pasted:?}");
    assert_eq!(count(&s), 2, "the original and its copy");
}

/// A suppressed Equal that ties a copied curve to one left behind is re-attached suppressed
/// (#26053), so the copy is not held to the other circle until it is restored.
#[test]
fn copy_paste_keeps_an_external_equal_suppressed() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "A"}));
    let c1 = strs(&run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "diameter": 6}))["curves"])[0].clone();
    let c2 = strs(&run(&mut s, "sketch.circle.center", json!({"center": [30, 0], "diameter": 8}))["curves"])[0].clone();
    run(&mut s, "sketch.constraint.equal", json!({"a": c1, "b": c2}));
    let sid = s.active_sketch.unwrap();
    let equal = sketch(&s, sid).constraints.iter().find(|c| matches!(c.kind, ConstraintKind::Equal { .. })).map(|c| c.id.clone()).unwrap();
    run(&mut s, "sketch.suppress", json!({"constraints": [equal], "suppressed": true}));
    run(&mut s, "sketch.copy", json!({"entities": [c2]}));
    let out = run(&mut s, "sketch.paste", json!({"at": [60, 0]}));
    let sk = sketch(&s, sid);
    let made: Vec<_> =
        sk.constraints.iter().filter(|c| strs(&out["constraints"]).contains(&c.id) && matches!(c.kind, ConstraintKind::Equal { .. })).collect();
    assert_eq!(made.len(), 1, "the Equal to the circle left behind comes along: {out}");
    assert!(made[0].suppressed, "{made:?}");
}

/// A line held Horizontal that also has a suppressed Horizontal twin: copy and paste gives the
/// pasted line one driving Horizontal (the suppressed twin says the same thing the driving one
/// does, so it must not turn the driving one off) and names it once in the reply (#26053).
#[test]
fn copy_paste_of_a_driving_constraint_with_a_suppressed_twin_stays_driving() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let line = strs(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "connect": false, "infer": false}))["curves"])[0].clone();
    let sid = s.active_sketch.unwrap();
    let li = sketch(&s, sid).curve_index(&line).unwrap();
    {
        let sk = s.doc_mut().sketch_mut(sid).unwrap();
        sk.constraints.retain(|c| !matches!(c.kind, ConstraintKind::Horizontal { .. }));
        let driving = solidcraft_sketch::Constraint {
            id: "kh".into(),
            kind: ConstraintKind::Horizontal { l: li },
            param: None,
            driven: false,
            driven_param: None,
            suppressed: false,
            text: None,
            tolerance: None,
            role: Default::default(),
            count: None,
        };
        let mut twin = driving.clone();
        twin.id = "kt".into();
        twin.suppressed = true;
        sk.constraints.push(driving);
        sk.constraints.push(twin);
    }
    run(&mut s, "sketch.copy", json!({"entities": [line]}));
    let out = run(&mut s, "sketch.paste", json!({"at": [100, 50]}));
    let sk = sketch(&s, sid);
    let made = strs(&out["curves"])[0].clone();
    let mi = sk.curve_index(&made).unwrap();
    let on_copy: Vec<_> = sk.constraints.iter().filter(|c| matches!(c.kind, ConstraintKind::Horizontal { l } if l == mi)).collect();
    assert_eq!(on_copy.len(), 1, "{:?}", sk.constraints);
    assert!(!on_copy[0].suppressed, "the pasted line's Horizontal drives: {on_copy:?}");
    let listed = strs(&out["constraints"]);
    assert_eq!(listed.iter().filter(|id| **id == on_copy[0].id).count(), 1, "named once: {out}");
}

/// A copied circle held Equal to one left behind by a driving Equal that also has a suppressed twin:
/// the paste re-attaches one driving Equal (the twin must not turn it off) and names it once
/// (#26053).
#[test]
fn copy_paste_of_an_external_equal_with_a_suppressed_twin_stays_driving() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "A"}));
    let c1 = strs(&run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "diameter": 6}))["curves"])[0].clone();
    let c2 = strs(&run(&mut s, "sketch.circle.center", json!({"center": [30, 0], "diameter": 8}))["curves"])[0].clone();
    run(&mut s, "sketch.constraint.equal", json!({"a": c1, "b": c2}));
    let sid = s.active_sketch.unwrap();
    {
        let sk = s.doc_mut().sketch_mut(sid).unwrap();
        let mut twin = sk.constraints.iter().find(|c| matches!(c.kind, ConstraintKind::Equal { .. })).cloned().unwrap();
        twin.id = "kt".into();
        twin.suppressed = true;
        sk.constraints.push(twin);
    }
    run(&mut s, "sketch.copy", json!({"entities": [c2]}));
    let out = run(&mut s, "sketch.paste", json!({"at": [60, 0]}));
    let sk = sketch(&s, sid);
    let listed = strs(&out["constraints"]);
    let made: Vec<_> = sk.constraints.iter().filter(|c| listed.contains(&c.id) && matches!(c.kind, ConstraintKind::Equal { .. })).collect();
    assert_eq!(made.len(), 1, "{out}");
    assert!(!made[0].suppressed, "the pasted Equal drives: {made:?}");
    assert_eq!(listed.iter().filter(|id| **id == made[0].id).count(), 1, "named once: {out}");
}

/// A clip holding two suppressed twins of one constraint (an old or hand-edited file) pastes one
/// suppressed constraint: the second twin must not bring the first back (#26053).
#[test]
fn copy_paste_of_two_suppressed_twins_stays_suppressed() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let line = strs(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "connect": false, "infer": false}))["curves"])[0].clone();
    let sid = s.active_sketch.unwrap();
    let li = sketch(&s, sid).curve_index(&line).unwrap();
    {
        let sk = s.doc_mut().sketch_mut(sid).unwrap();
        sk.constraints.retain(|c| !matches!(c.kind, ConstraintKind::Horizontal { .. }));
        for id in ["ka", "kb"] {
            sk.constraints.push(solidcraft_sketch::Constraint {
                id: id.into(),
                kind: ConstraintKind::Horizontal { l: li },
                param: None,
                driven: false,
                driven_param: None,
                suppressed: true,
                text: None,
                tolerance: None,
                role: Default::default(),
                count: None,
            });
        }
    }
    run(&mut s, "sketch.copy", json!({"entities": [line]}));
    let out = run(&mut s, "sketch.paste", json!({"at": [100, 50]}));
    let sk = sketch(&s, sid);
    let mi = sk.curve_index(&strs(&out["curves"])[0]).unwrap();
    let on_copy: Vec<_> = sk.constraints.iter().filter(|c| matches!(c.kind, ConstraintKind::Horizontal { l } if l == mi)).collect();
    assert!(!on_copy.is_empty() && on_copy.iter().all(|c| c.suppressed), "the copy holds nothing: {on_copy:?}");
}

/// The suppressed twin is listed before the driving one: the source is effectively driving, so the
/// paste holds one driving constraint, not a suppressed one (#26053).
#[test]
fn copy_paste_of_a_suppressed_twin_listed_before_its_driving_one_stays_driving() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let line = strs(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "connect": false, "infer": false}))["curves"])[0].clone();
    let sid = s.active_sketch.unwrap();
    let li = sketch(&s, sid).curve_index(&line).unwrap();
    {
        let sk = s.doc_mut().sketch_mut(sid).unwrap();
        sk.constraints.retain(|c| !matches!(c.kind, ConstraintKind::Horizontal { .. }));
        for (id, suppressed) in [("kt", true), ("kh", false)] {
            sk.constraints.push(solidcraft_sketch::Constraint {
                id: id.into(),
                kind: ConstraintKind::Horizontal { l: li },
                param: None,
                driven: false,
                driven_param: None,
                suppressed,
                text: None,
                tolerance: None,
                role: Default::default(),
                count: None,
            });
        }
    }
    run(&mut s, "sketch.copy", json!({"entities": [line]}));
    let out = run(&mut s, "sketch.paste", json!({"at": [100, 50]}));
    let sk = sketch(&s, sid);
    let mi = sk.curve_index(&strs(&out["curves"])[0]).unwrap();
    let on_copy: Vec<_> = sk.constraints.iter().filter(|c| matches!(c.kind, ConstraintKind::Horizontal { l } if l == mi)).collect();
    assert_eq!(on_copy.len(), 1, "{:?}", sk.constraints);
    assert!(!on_copy[0].suppressed, "the pasted line's Horizontal drives: {on_copy:?}");
    let listed = strs(&out["constraints"]);
    assert_eq!(listed.iter().filter(|id| **id == on_copy[0].id).count(), 1, "named once: {out}");
}

/// The external Equal's suppressed twin comes before the driving one: the pasted Equal drives and
/// is listed once (#26053).
#[test]
fn copy_paste_of_an_external_equal_with_a_suppressed_twin_listed_first_stays_driving() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "A"}));
    let c1 = strs(&run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "diameter": 6}))["curves"])[0].clone();
    let c2 = strs(&run(&mut s, "sketch.circle.center", json!({"center": [30, 0], "diameter": 8}))["curves"])[0].clone();
    run(&mut s, "sketch.constraint.equal", json!({"a": c1, "b": c2}));
    let sid = s.active_sketch.unwrap();
    {
        let sk = s.doc_mut().sketch_mut(sid).unwrap();
        let at = sk.constraints.iter().position(|c| matches!(c.kind, ConstraintKind::Equal { .. })).unwrap();
        let mut twin = sk.constraints[at].clone();
        twin.id = "kt".into();
        twin.suppressed = true;
        sk.constraints.insert(at, twin);
    }
    run(&mut s, "sketch.copy", json!({"entities": [c2]}));
    let out = run(&mut s, "sketch.paste", json!({"at": [60, 0]}));
    let sk = sketch(&s, sid);
    let listed = strs(&out["constraints"]);
    let made: Vec<_> = sk.constraints.iter().filter(|c| listed.contains(&c.id) && matches!(c.kind, ConstraintKind::Equal { .. })).collect();
    assert_eq!(made.len(), 1, "{out}");
    assert!(!made[0].suppressed, "the pasted Equal drives: {made:?}");
    assert_eq!(listed.iter().filter(|id| **id == made[0].id).count(), 1, "named once: {out}");
}

/// A hand-edited clip whose geometric constraint carries a parameter makes no parameter: a kind
/// that takes none has nothing to hold it, so it would be left behind unused (#26053).
#[test]
fn paste_of_a_geometric_constraint_carrying_a_parameter_leaves_no_orphan() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let line = strs(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "connect": false, "infer": false}))["curves"])[0].clone();
    run(&mut s, "sketch.copy", json!({"entities": [line]}));
    let before = s.doc.params.len();
    if let Some(clip) = s.sketch_clipboard.as_mut() {
        clip.constraints.push(super::ClipConstraint {
            kind: ConstraintKind::Horizontal { l: 0 },
            param: Some(("5".into(), "mm".into())),
            driven: false,
            suppressed: false,
            text: None,
            tolerance: None,
            role: Default::default(),
            count: None,
        });
    }
    run(&mut s, "sketch.paste", json!({"at": [100, 50]}));
    assert_eq!(s.doc.params.len(), before, "no parameter for a constraint that takes none: {:?}", s.doc.params);
}

/// The dimensions that drive the offsets that made `curves`.
fn offset_dims<'a>(sk: &'a Sketch, curves: &[String]) -> Vec<&'a Constraint> {
    sk.constraints.iter().filter(|c| matches!(&c.kind, ConstraintKind::OffsetDistance { output, .. } if curves.contains(output))).collect()
}

/// The parameter of the one dimension that drives the offsets that made `curves`.
fn offset_param(s: &Session, sketch_id: u64, curves: &[String]) -> String {
    let dims = offset_dims(sketch(s, sketch_id), curves);
    assert_eq!(dims.len(), 1, "one dimension: {dims:#?}");
    dims[0].param.clone().unwrap()
}

/// How far line `b` is to the left of line `a`.
fn left_of(sk: &Sketch, a: &str, b: &str) -> f64 {
    let (p, q) = (pos(sk, a), pos(sk, b));
    (p[1] - p[0]).normalized().unwrap().cross(q[0] - p[0])
}

/// Each of `copies` is the curve of `originals` in its place, moved by `t`.
fn assert_moved_copies(sk: &Sketch, originals: &[String], copies: &[String], t: Vec2) {
    assert_eq!(originals.len(), copies.len());
    for (a, b) in originals.iter().zip(copies) {
        let (p, q) = (sk.polyline(sk.curve_index(a).unwrap()), sk.polyline(sk.curve_index(b).unwrap()));
        assert_eq!(p.len(), q.len(), "{a} and {b}");
        assert!(p.iter().zip(&q).all(|(p, q)| (*p + t).dist(*q) < 1e-6), "{b} is not {a} moved by {t:?}");
    }
}

/// A sketch on XY with a 20 mm line (`l1`) and its offset at `distance`. Returns the offset line.
fn offset_line(s: &mut Session, distance: Value) -> String {
    run(s, "sketch.create", json!({"plane": "XY"}));
    run(s, "sketch.line", json!({"points": [[10, 10], [30, 10]]}));
    strs(&run(s, "sketch.offset", json!({"curves": ["l1"], "distance": distance}))["curves"])[0].clone()
}

/// The issue's case (#31484): a line and its offset 5 mm above it, copied and pasted 30 mm up, then
/// the lower line of each pair moved 5 mm down. The pasted pair stays 5 mm apart as the original
/// pair does. Each line is free to move and to change length at each end (4 freedoms), and an
/// offset line follows its source, so two pairs have 8.
#[test]
fn a_pasted_offset_stays_its_distance_from_its_pasted_source() {
    let mut s = crate::session();
    let offset = offset_line(&mut s, json!(5));
    let sid = s.active_sketch.unwrap();
    let copied = run(&mut s, "sketch.copy", json!({"entities": ["l1", offset]}));
    let out = run(&mut s, "sketch.paste", json!({"translate": [0, 30]}));
    let pasted = strs(&out["curves"]);
    assert_eq!(strs(&out["constraints"]).len() as u64, copied["constraints"].as_u64().unwrap());
    assert_eq!(out["sketch"]["dof"], 8, "{out}");
    let ys = |s: &Session, c: &str| pos(sketch(s, sid), c).iter().map(|p| p.y).collect::<Vec<_>>();
    let near = |ys: Vec<f64>, y: f64| ys.iter().all(|v| (v - y).abs() < 1e-9);
    assert!(near(ys(&s, &pasted[0]), 40.0) && near(ys(&s, &pasted[1]), 45.0));
    run(&mut s, "sketch.move", json!({"entities": ["l1"], "translate": [0, -5]}));
    run(&mut s, "sketch.move", json!({"entities": [pasted[0]], "translate": [0, -5]}));
    assert!(near(ys(&s, "l1"), 5.0) && near(ys(&s, &offset), 10.0));
    assert!(near(ys(&s, &pasted[0]), 35.0) && near(ys(&s, &pasted[1]), 40.0), "{:?}", ys(&s, &pasted[1]));
    // Its own dimension: changing it leaves the original alone.
    let (mine, theirs) = (offset_param(&s, sid, &pasted), offset_param(&s, sid, std::slice::from_ref(&offset)));
    assert_ne!(mine, theirs);
    run(&mut s, "parameters.change", json!({"name": mine, "expression": "8"}));
    assert!(near(ys(&s, &pasted[1]), 43.0) && near(ys(&s, &offset), 10.0));
}

/// A closed outline offset has one dimension for all its lines. The copy has one too, and every
/// side of it follows.
#[test]
fn a_pasted_closed_outline_offset_keeps_its_one_dimension() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let sid = s.active_sketch.unwrap();
    let corners: Vec<[f64; 2]> =
        (0..6).map(|k| (f64::from(k) * 60.0).to_radians()).map(|a| [20.0 * cad_geom::det::cos(a), 20.0 * cad_geom::det::sin(a)]).collect();
    let hexagon = strs(&run(&mut s, "sketch.line", json!({"points": corners, "closed": true}))["curves"]);
    assert_eq!(hexagon.len(), 6);
    let inner = strs(&run(&mut s, "sketch.offset", json!({"curves": [hexagon[0]], "distance": 3, "side": [0, 0]}))["curves"]);
    let all = [hexagon.clone(), inner.clone()].concat();
    run(&mut s, "sketch.copy", json!({"entities": all}));
    let pasted = strs(&run(&mut s, "sketch.paste", json!({"translate": [60, 0]}))["curves"]);
    let (outline, copy) = pasted.split_at(6);
    assert_moved_copies(sketch(&s, sid), &all, &pasted, Vec2::new(60.0, 0.0));
    let name = offset_param(&s, sid, copy);
    run(&mut s, "parameters.change", json!({"name": name, "expression": "4.5"}));
    let sk = sketch(&s, sid);
    for (sources, outputs, want) in [(&hexagon[..], &inner[..], 3.0), (outline, copy, 4.5)] {
        for (a, b) in sources.iter().zip(outputs) {
            assert!((left_of(sk, a, b) - want).abs() < 1e-9, "{a} {b}: {}", left_of(sk, a, b));
        }
    }
}

/// An offset drawn the other way (a negative distance) is pasted on that side, and stays there
/// when its distance changes.
#[test]
fn a_pasted_reversed_offset_stays_on_its_side() {
    let mut s = crate::session();
    let offset = offset_line(&mut s, json!(-5));
    let sid = s.active_sketch.unwrap();
    assert!((left_of(sketch(&s, sid), "l1", &offset) + 5.0).abs() < 1e-9);
    run(&mut s, "sketch.copy", json!({"entities": ["l1", offset]}));
    let pasted = strs(&run(&mut s, "sketch.paste", json!({"translate": [0, 30]}))["curves"]);
    assert!((left_of(sketch(&s, sid), &pasted[0], &pasted[1]) + 5.0).abs() < 1e-9);
    let (mine, theirs) = (offset_param(&s, sid, &pasted), offset_param(&s, sid, std::slice::from_ref(&offset)));
    for name in [mine, theirs] {
        let value = s.doc.param(&name).unwrap().expr.replace('5', "8");
        run(&mut s, "parameters.change", json!({"name": name, "expression": value}));
    }
    assert!((left_of(sketch(&s, sid), "l1", &offset) + 8.0).abs() < 1e-9);
    assert!((left_of(sketch(&s, sid), &pasted[0], &pasted[1]) + 8.0).abs() < 1e-9);
}

/// A distance that names a parameter names it in the copy too, so the parameter drives both. Into
/// another design it goes as a number, as every dimension does (#9258).
#[test]
fn a_pasted_offset_keeps_the_parameter_its_distance_names() {
    let mut s = crate::session();
    run(&mut s, "parameters.change", json!({"name": "gap", "expression": "5 mm"}));
    let offset = offset_line(&mut s, json!("gap + 1"));
    let first = s.active_sketch.unwrap();
    run(&mut s, "sketch.copy", json!({"entities": ["l1", offset]}));
    let clip = s.sketch_clipboard.clone().unwrap();
    let here = strs(&run(&mut s, "sketch.paste", json!({"translate": [0, 30]}))["curves"]);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XZ"}));
    let second = s.active_sketch.unwrap();
    let there = strs(&run(&mut s, "sketch.paste", json!({}))["curves"]);
    for (id, curves) in [(first, &here), (second, &there)] {
        let name = offset_param(&s, id, curves);
        assert_eq!(s.doc.param(&name).unwrap().expr, "gap + 1");
    }
    run(&mut s, "parameters.change", json!({"name": "gap", "expression": "7 mm"}));
    assert!((left_of(sketch(&s, first), "l1", &offset) - 8.0).abs() < 1e-9);
    assert!((left_of(sketch(&s, first), &here[0], &here[1]) - 8.0).abs() < 1e-9);
    assert!((left_of(sketch(&s, second), &there[0], &there[1]) - 8.0).abs() < 1e-9);

    let mut other = crate::session();
    run(&mut other, "parameters.change", json!({"name": "gap", "expression": "1 mm"}));
    run(&mut other, "sketch.create", json!({"plane": "XY"}));
    let id = other.active_sketch.unwrap();
    other.sketch_clipboard = Some(clip.for_another_design());
    let pasted = strs(&run(&mut other, "sketch.paste", json!({}))["curves"]);
    assert!((left_of(sketch(&other, id), &pasted[0], &pasted[1]) - 6.0).abs() < 1e-9);
    let name = offset_param(&other, id, &pasted);
    assert!(solidcraft_doc::expr::references(&other.doc.param(&name).unwrap().expr).is_empty());
    run(&mut other, "parameters.change", json!({"name": name, "expression": "9"}));
    assert!((left_of(sketch(&other, id), &pasted[0], &pasted[1]) - 9.0).abs() < 1e-9);
}

/// An offset of an offset: both come along when all three lines do. Without the first line, the
/// second offset still has its source and comes along; the middle line is then a plain line.
#[test]
fn a_pasted_offset_of_an_offset_follows_its_pasted_source() {
    let mut s = crate::session();
    let middle = offset_line(&mut s, json!(5));
    let sid = s.active_sketch.unwrap();
    let last = strs(&run(&mut s, "sketch.offset", json!({"curves": [middle], "distance": 2, "side": [20, 40], "chain": false}))["curves"])[0].clone();
    let gap = left_of(sketch(&s, sid), &middle, &last);
    assert!((gap.abs() - 2.0).abs() < 1e-9);
    run(&mut s, "sketch.copy", json!({"entities": ["l1", middle, last]}));
    let three = strs(&run(&mut s, "sketch.paste", json!({"translate": [0, 30]}))["curves"]);
    assert_eq!(offset_dims(sketch(&s, sid), &three).len(), 2);
    let name = offset_param(&s, sid, &three[1..2]);
    run(&mut s, "parameters.change", json!({"name": name, "expression": "6"}));
    assert!((left_of(sketch(&s, sid), &three[0], &three[1]) - 6.0).abs() < 1e-9);
    assert!((left_of(sketch(&s, sid), &three[1], &three[2]) - gap).abs() < 1e-9);

    run(&mut s, "sketch.copy", json!({"entities": [middle, last]}));
    let two = strs(&run(&mut s, "sketch.paste", json!({"translate": [0, 60]}))["curves"]);
    assert!(offset_dims(sketch(&s, sid), &two[..1]).is_empty(), "the middle line's own source was not copied");
    run(&mut s, "sketch.move", json!({"entities": [two[0]], "translate": [0, 5]}));
    let sk = sketch(&s, sid);
    assert!((pos(sk, &two[0])[0].y - 80.0).abs() < 1e-9 && (left_of(sk, &two[0], &two[1]) - gap).abs() < 1e-9);
}

/// Circles, arcs, an open spline (kept as a chain offset) and an ellipse (kept as a linked offset):
/// the copy is the original moved, and is so again once both distances have changed.
#[test]
fn pasted_offsets_of_round_and_spline_curves_follow_their_distance() {
    let draws = [
        ("sketch.circle.center", json!({"center": [0, 0], "radius": 10})),
        ("sketch.arc.three_point", json!({"start": [0, 0], "end": [20, 0], "through": [10, 6]})),
        ("sketch.spline.fit_point", json!({"points": [[0, 0], [10, 5], [20, -3], [30, 4], [40, 0]]})),
        ("sketch.ellipse", json!({"center": [0, 0], "major": [20, 0], "minor_radius": 10})),
    ];
    for (command, params) in draws {
        for distance in [2, -2] {
            let mut s = crate::session();
            run(&mut s, "sketch.create", json!({"plane": "XY"}));
            let sid = s.active_sketch.unwrap();
            let source = strs(&run(&mut s, command, params.clone())["curves"])[0].clone();
            let outputs = strs(&run(&mut s, "sketch.offset", json!({"curves": [source], "distance": distance}))["curves"]);
            let all = [vec![source], outputs.clone()].concat();
            run(&mut s, "sketch.copy", json!({"entities": all}));
            let t = Vec2::new(100.0, 50.0);
            let pasted = strs(&run(&mut s, "sketch.paste", json!({"translate": [100, 50]}))["curves"]);
            assert_moved_copies(sketch(&s, sid), &all, &pasted, t);
            let before = sketch(&s, sid).polyline(sketch(&s, sid).curve_index(&pasted[1]).unwrap());
            for name in [offset_param(&s, sid, &pasted), offset_param(&s, sid, &outputs)] {
                let expression = s.doc.param(&name).unwrap().expr.replace('2', "1.5");
                run(&mut s, "parameters.change", json!({"name": name, "expression": expression}));
            }
            assert_moved_copies(sketch(&s, sid), &all, &pasted, t);
            let after = sketch(&s, sid).polyline(sketch(&s, sid).curve_index(&pasted[1]).unwrap());
            assert!((before[0].dist(after[0]) - 0.5).abs() < 1e-6, "{command} {distance}: {}", before[0].dist(after[0]));
        }
    }
}

/// An inward offset larger than the outline's rounded corners has no corner arcs, but keeps an id
/// for each so it can bring them back. A copy keeps its own ids for them: the arcs come back in
/// each outline alone, when that outline's distance shrinks below the corner radius.
#[test]
fn a_pasted_outline_offset_brings_its_own_corner_arcs_back() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let sid = s.active_sketch.unwrap();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-20, -15], "p1": [20, 15]}));
    run(&mut s, "sketch.fillet", json!({"points": ["l1.start", "l1.end", "l2.end", "l3.end"], "radius": 2}));
    let outputs = strs(&run(&mut s, "sketch.offset", json!({"curves": ["l1"], "distance": 3, "side": [0, 0]}))["curves"]);
    assert_eq!(outputs.len(), 4, "no corner arcs");
    let all: Vec<String> = sketch(&s, sid).curves.iter().map(|c| c.id.clone()).collect();
    run(&mut s, "sketch.copy", json!({"entities": all}));
    let first = strs(&run(&mut s, "sketch.paste", json!({"translate": [100, 0]}))["curves"]);
    let second = strs(&run(&mut s, "sketch.paste", json!({"translate": [200, 0]}))["curves"]);
    assert_moved_copies(sketch(&s, sid), &all, &first, Vec2::new(100.0, 0.0));
    assert_moved_copies(sketch(&s, sid), &all, &second, Vec2::new(200.0, 0.0));
    // As evaluated: the stored sketch keeps the outline it had until the next sketch edit.
    let solved = |s: &Session| s.model.state().sketch(sid).unwrap().sketch.clone();
    let outline = |s: &Session, of: &[String]| {
        let sk = solved(s);
        let record = sk.offsets.iter().find(|o| of.contains(&o.outputs[0])).unwrap();
        (record.outputs.len(), record.topology.as_ref().unwrap().roles.iter().map(|r| r.output.clone()).collect::<Vec<_>>())
    };
    let reserved: std::collections::BTreeSet<String> = [&all, &first, &second].iter().flat_map(|of| outline(&s, of).1).collect();
    assert_eq!(reserved.len(), 24, "8 ids in each outline, none shared");
    let name = offset_param(&s, sid, &first);
    run(&mut s, "parameters.change", json!({"name": name, "expression": "1"}));
    assert_eq!([&all, &first, &second].map(|of| outline(&s, of).0), [4, 8, 4]);
    let name = offset_param(&s, sid, &all);
    run(&mut s, "parameters.change", json!({"name": name, "expression": "1"}));
    assert_moved_copies(&solved(&s), &outline(&s, &all).1, &outline(&s, &first).1, Vec2::new(100.0, 0.0));
}

/// A distance change can give a rounded outline's offset its corner arcs, or take them away, before
/// the stored sketch has them so. Copy and Cut take the curves the sketch shows: all of them keep
/// the offset, and without the arcs it is copied in part, so as plain geometry.
#[test]
fn an_outline_offset_is_copied_as_shown_after_its_distance_changes() {
    for (from, to, shown_outputs) in [(3, 1, 8), (1, 3, 4)] {
        let changed = || {
            let mut s = crate::session();
            run(&mut s, "sketch.create", json!({"plane": "XY"}));
            let sid = s.active_sketch.unwrap();
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-20, -15], "p1": [20, 15]}));
            run(&mut s, "sketch.fillet", json!({"points": ["l1.start", "l1.end", "l2.end", "l3.end"], "radius": 2}));
            let outputs = strs(&run(&mut s, "sketch.offset", json!({"curves": ["l1"], "distance": from, "side": [0, 0]}))["curves"]);
            let name = offset_param(&s, sid, &outputs);
            run(&mut s, "parameters.change", json!({"name": name, "expression": to.to_string()}));
            let sk = s.model.state().sketch(sid).unwrap().sketch.clone();
            let all: Vec<String> = sk.curves.iter().map(|c| c.id.clone()).collect();
            let made = sk.offsets[0].outputs.clone();
            assert_eq!(made.len(), shown_outputs);
            (s, sid, all, made)
        };
        for command in ["sketch.copy", "sketch.cut"] {
            let (mut s, sid, all, _) = changed();
            run(&mut s, command, json!({"entities": all}));
            assert_eq!(sketch(&s, sid).curves.is_empty(), command == "sketch.cut");
            let pasted = strs(&run(&mut s, "sketch.paste", json!({"translate": [100, 0]}))["curves"]);
            assert_eq!(pasted.len(), 8 + shown_outputs);
            let name = offset_param(&s, sid, &pasted);
            // Its own offset still gains and loses its arcs.
            run(&mut s, "parameters.change", json!({"name": name, "expression": from.to_string()}));
            let sk = s.model.state().sketch(sid).unwrap().sketch.clone();
            let record = sk.offsets.iter().find(|o| pasted.contains(&o.sources[0].0)).unwrap();
            assert_eq!(record.outputs.len(), 12 - shown_outputs, "{command} {from} to {to}");
        }
        if shown_outputs == 8 {
            let (mut s, sid, all, made) = changed();
            let part: Vec<String> = all.iter().filter(|c| !(made.contains(c) && c.starts_with('a'))).cloned().collect();
            assert_eq!(part.len(), 12);
            run(&mut s, "sketch.copy", json!({"entities": part}));
            let pasted = strs(&run(&mut s, "sketch.paste", json!({"translate": [100, 0]}))["curves"]);
            assert_eq!(pasted.len(), 12);
            assert!(offset_dims(sketch(&s, sid), &pasted).is_empty());
            assert_eq!(sketch(&s, sid).curves.len(), all.len() + 12, "no arcs that were not copied");
        }
    }
}

/// Part of an offset is copied as plain geometry, free to move: the output without its source, and
/// an outline that misses one line of its sources or of its offset.
#[test]
fn part_of_an_offset_pastes_as_plain_geometry() {
    let mut s = crate::session();
    let offset = offset_line(&mut s, json!(5));
    let sid = s.active_sketch.unwrap();
    let rect = strs(&run(&mut s, "sketch.rectangle.two_point", json!({"p0": [50, 0], "p1": [80, 20]}))["curves"]);
    let inner = strs(&run(&mut s, "sketch.offset", json!({"curves": [rect[0]], "distance": 3, "side": [65, 10]}))["curves"]);
    assert_eq!(inner.len(), 4);
    let parts = [vec![offset], [&rect[..], &inner[..3]].concat(), [&rect[1..], &inner[..]].concat()];
    for (i, part) in parts.iter().enumerate() {
        let before = sketch(&s, sid).offsets.len();
        run(&mut s, "sketch.copy", json!({"entities": part}));
        let pasted = strs(&run(&mut s, "sketch.paste", json!({"translate": [0, 100 * (i + 1)]}))["curves"]);
        let sk = sketch(&s, sid);
        assert_moved_copies(sk, part, &pasted, Vec2::new(0.0, 100.0 * (i + 1) as f64));
        assert_eq!(sk.offsets.len(), before);
        assert!(offset_dims(sk, &pasted).is_empty());
        let points = pasted.iter().flat_map(|c| sk.curves[sk.curve_index(c).unwrap()].kind.point_ids());
        assert!(points.into_iter().all(|p| !sk.points[p].fixed), "free to move");
    }
}

/// A reference (driven) distance stays one in the copy: it measures, and both lines move freely.
#[test]
fn a_pasted_offset_keeps_a_driven_distance_driven() {
    let mut s = crate::session();
    let offset = offset_line(&mut s, json!(5));
    let sid = s.active_sketch.unwrap();
    let dim = offset_dims(sketch(&s, sid), std::slice::from_ref(&offset))[0].id.clone();
    run(&mut s, "sketch.toggle_driven", json!({"constraint": dim, "driven": true}));
    run(&mut s, "sketch.copy", json!({"entities": ["l1", offset]}));
    let out = run(&mut s, "sketch.paste", json!({"translate": [0, 30]}));
    let pasted = strs(&out["curves"]);
    assert!(offset_dims(sketch(&s, sid), &pasted).iter().all(|d| d.driven));
    assert_eq!(offset_dims(sketch(&s, sid), &pasted).len(), 1);
    assert_eq!(out["sketch"]["dof"], 10, "a free distance in each pair: {out}");
}

/// Pasted twice, each copy has its own offset. Pasted after a cut, the copy still has its offset
/// though the original is gone.
#[test]
fn an_offset_pastes_again_and_after_a_cut() {
    let mut s = crate::session();
    let offset = offset_line(&mut s, json!(5));
    let sid = s.active_sketch.unwrap();
    run(&mut s, "sketch.cut", json!({"entities": ["l1", offset]}));
    let sk = sketch(&s, sid);
    assert!(sk.curves.is_empty() && sk.offsets.is_empty() && sk.constraints.is_empty());
    let copies: Vec<Vec<String>> = [0, 30, 60].iter().map(|y| strs(&run(&mut s, "sketch.paste", json!({"translate": [0, y]}))["curves"])).collect();
    let names: Vec<String> = copies.iter().map(|c| offset_param(&s, sid, c)).collect();
    for (i, name) in names.iter().enumerate() {
        run(&mut s, "parameters.change", json!({"name": name, "expression": format!("{}", 6 + i)}));
    }
    for (i, copy) in copies.iter().enumerate() {
        assert!((left_of(sketch(&s, sid), &copy[0], &copy[1]) - (6 + i) as f64).abs() < 1e-9);
    }
}

/// A pasted offset is one undo step, and works in the design saved and opened again.
#[test]
fn a_pasted_offset_is_undone_in_one_step_and_survives_reopening() {
    let mut s = crate::session();
    let offset = offset_line(&mut s, json!(5));
    let sid = s.active_sketch.unwrap();
    run(&mut s, "sketch.copy", json!({"entities": ["l1", offset]}));
    let before = s.doc.to_json();
    let pasted = strs(&run(&mut s, "sketch.paste", json!({"translate": [0, 30]}))["curves"]);
    let after = s.doc.to_json();
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc.to_json(), after);

    let mut reopened = crate::session_new(solidcraft_doc::Document::from_json(&after).unwrap());
    assert_eq!(reopened.doc.to_json(), after);
    let name = offset_param(&reopened, sid, &pasted);
    run(&mut reopened, "parameters.change", json!({"name": name, "expression": "8"}));
    let sk = sketch(&reopened, sid);
    assert!((left_of(sk, &pasted[0], &pasted[1]) - 8.0).abs() < 1e-9);
    assert!((left_of(sk, "l1", &offset) - 5.0).abs() < 1e-9);
}

/// Replace Sketch takes an offset as the geometry it made, as it did before offsets were pasted.
#[test]
fn replace_sketch_takes_an_offset_as_plain_geometry() {
    let mut s = crate::session();
    offset_line(&mut s, json!(5));
    let source = s.active_sketch.unwrap();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XZ"}));
    let target = s.active_sketch.unwrap();
    run(&mut s, "sketch.replace", json!({"sketch": target, "from": source}));
    let sk = sketch(&s, target);
    assert_eq!(sk.curves.len(), 2);
    assert!(sk.offsets.is_empty() && !sk.constraints.iter().any(|c| c.kind.is_dimension()));
}
