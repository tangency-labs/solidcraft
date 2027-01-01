use solidcraft_derive::json;

use super::*;
use crate::drawing_scene::tests::{in_the_model, reopened, with_the_model};
use crate::schema::tests::conforms;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn refused(s: &mut Session, p: Value) -> String {
    s.execute(FROM_MODEL, &p).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("accepted: {p}"))
}

/// `drawing.dimension.from_model` on `view`, with `more` params, its reply held to its schema.
fn brought(s: &mut Session, view: &Value, more: Value) -> Value {
    let mut p = json!({"view": view});
    if let (Some(p), Some(more)) = (p.as_object_mut(), more.as_object()) {
        p.extend(more.clone());
    }
    let reply = run(s, FROM_MODEL, p);
    let schema = output_schema_for::<FromModelResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{reply}");
    reply
}

/// What a model dimension is called in a reply: its constraint's id, or its parameter's label.
fn name(from: &Value) -> String {
    from["constraint"].as_str().or(from["param"].as_str()).unwrap().to_string()
}

/// What a reply added: each model dimension's name and what its new dimension reads now (model mm,
/// or degrees for an angle).
fn added(s: &mut Session, reply: &Value) -> Vec<(String, f64)> {
    let list = reply["added"].as_array().unwrap().clone();
    let read = |s: &mut Session, d: &Value| run(s, "drawing.dimension.inspect", json!({"dimension": d}))["value"].as_f64().unwrap();
    list.iter().map(|a| (name(&a["from"]), read(s, &a["dimension"]))).collect()
}

/// What a reply skipped, as (name, reason).
fn skipped(reply: &Value) -> Vec<(String, String)> {
    let one = |k: &Value| (name(&k["from"]), k["reason"].as_str().unwrap().to_string());
    reply["skipped"].as_array().unwrap().iter().map(one).collect()
}

/// What a reply skipped for `reason`, by name.
fn skipped_for(reply: &Value, reason: &str) -> Vec<String> {
    skipped(reply).into_iter().filter(|(_, r)| r == reason).map(|(n, _)| n).collect()
}

/// The ids of sketch `sketch`'s dimensions, in its own order.
fn dimensions_of(s: &Session, sketch: &str) -> Vec<String> {
    let f = s.doc.find_feature(sketch).unwrap();
    let FeatureKind::Sketch { sketch, .. } = &f.kind else { panic!("{} is not a sketch", f.name) };
    sketch.constraints.iter().filter(|c| c.kind.is_dimension()).map(|c| c.id.clone()).collect()
}

/// A new view of the open drawing's first sheet (a drawing is made first if none is open), at 1:1
/// and `at` on the sheet: its id.
fn view(s: &mut Session, direction: Value, at: [f64; 2]) -> Value {
    if s.open_drawing.is_none() {
        run(s, "drawing.create", json!({}));
    }
    run(s, "drawing.view.base", json!({"sheet": "Sheet 1", "view": direction, "scale": "1:1", "position_mm": at}))["view"].clone()
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

/// The issue's plate: a sketch `Plate` on XY, a 100 x 60 rectangle from the origin with its bottom
/// dimensioned 100 and its right side 60, extruded 10 into the body `Plate`: the session and the
/// extrude's id.
fn plate() -> (Session, u64) {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Plate"}));
    let sides = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}))["sides"].clone();
    run(&mut s, "sketch.dimension", json!({"entities": [sides["bottom"]], "value": 100}));
    run(&mut s, "sketch.dimension", json!({"entities": [sides["right"]], "value": 60}));
    run(&mut s, "sketch.finish", json!({}));
    let extrude = run(&mut s, "solid.extrude", json!({"sketch": "Plate", "distance": 10, "body_name": "Plate"}))["feature"].as_u64().unwrap();
    (s, extrude)
}

/// The issue's case. In the top view the sketch's two dimensions come in, reading 100 and 60, and
/// the extrude's distance, between two faces the top view sees face on, can't be measured there. In
/// a front view only the distance comes in, reading 10: the sketch's two are already shown, each
/// by its dimension. Again in the top view, and in a second top view, nothing comes in.
#[test]
fn each_model_dimension_shows_in_one_view_only() {
    let (mut s, extrude) = plate();
    let [width, height]: [String; 2] = dimensions_of(&s, "Plate").try_into().unwrap();
    let top = view(&mut s, json!("top"), [120.0, 180.0]);
    let first = brought(&mut s, &top, json!({}));
    assert_eq!(added(&mut s, &first).len(), 2, "{first}");
    let read = added(&mut s, &first);
    assert!(read[0].0 == width && near(read[0].1, 100.0) && read[1].0 == height && near(read[1].1, 60.0), "{read:?}");
    assert_eq!(first["added"][0]["from"], json!({"kind": "sketch", "sketch": s.doc.find_feature("Plate").unwrap().id, "constraint": width}));
    assert_eq!(skipped_for(&first, "unmeasurable"), ["Distance"], "{first}");
    assert!(skipped(&first).iter().all(|(n, r)| r == "unmeasurable" || (r == "not_supported" && n != "Distance")), "{first}");

    let front = view(&mut s, json!("front"), [300.0, 180.0]);
    let second = brought(&mut s, &front, json!({}));
    let read = added(&mut s, &second);
    assert!(read.len() == 1 && read[0].0 == "Distance" && near(read[0].1, 10.0), "{second}");
    assert_eq!(second["added"][0]["from"], json!({"kind": "feature", "feature": extrude, "param": "Distance"}));
    assert_eq!(skipped_for(&second, "already_shown"), [width.clone(), height.clone()], "{second}");
    let shown_as: Vec<&Value> =
        second["skipped"].as_array().unwrap().iter().filter(|k| k["reason"] == "already_shown").map(|k| &k["shown_as"]).collect();
    assert_eq!(shown_as, [&first["added"][0]["dimension"], &first["added"][1]["dimension"]]);

    let again = view(&mut s, json!("top"), [120.0, 80.0]);
    for v in [&top, &again] {
        let reply = brought(&mut s, v, json!({}));
        assert_eq!(reply["added"], json!([]), "{reply}");
        assert_eq!(skipped_for(&reply, "already_shown"), [width.clone(), height.clone(), "Distance".into()], "{reply}");
    }
    assert_eq!(s.drawing("test").unwrap().dimensions.len(), 3);
}

/// Each kind brought in, worked out by hand on one sketch seen from the top: a quadrilateral from
/// (0, 0) through (100, 0) and (80, 40) to (0, 40), and a circle 20 across at (150, 20), extruded 10.
/// The lines are drawn with nothing inferred, so each dimension drives. The top's length 80; the
/// distances 80 across and 40 up from the origin corner, horizontal and vertical on paper; the
/// diagonal to (80, 40), sqrt(80² + 40²) = 89.4427191 aligned; the angle between the bottom and the
/// slanted side, as the sketch has it; the circle's diameter 20; and the radius 10 of a half circle
/// round (150, -40) from (160, -40) to (140, -40), closed by a line, picked at its sweep's middle,
/// (150, -30): its ends are corners the line shares.
#[test]
fn each_kind_of_sketch_dimension_comes_in_as_its_drawing_dimension() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Quad"}));
    let quad = run(
        &mut s,
        "sketch.line",
        json!({"points": [[0, 0], [100, 0], [80, 40], [0, 40]], "closed": true, "infer": false, "ids": ["bottom", "slant", "top", "left"]}),
    );
    let points = quad["created"]["points"].clone();
    let p = |i: usize| points[i].clone();
    run(&mut s, "sketch.dimension", json!({"entities": ["top"], "value": 80}));
    run(&mut s, "sketch.dimension", json!({"entities": [p(0), p(2)], "type": "horizontal", "value": 80}));
    run(&mut s, "sketch.dimension", json!({"entities": [p(0), p(3)], "type": "vertical", "value": 40}));
    run(&mut s, "sketch.dimension", json!({"entities": [p(0), p(2)], "type": "distance"}));
    // The obtuse one of the two angles between the lines, given as it is, so nothing moves.
    let angle =
        run(&mut s, "sketch.dimension", json!({"entities": ["bottom", "slant"], "value": "116.56505117707799 deg"}))["measured"].as_f64().unwrap();
    let circle = run(&mut s, "sketch.circle.center", json!({"center": [150, 20], "radius": 10}))["created"]["curves"][0].clone();
    run(&mut s, "sketch.dimension", json!({"entities": [circle], "type": "diameter", "value": 20}));
    let arc =
        run(&mut s, "sketch.arc.center_point", json!({"center": [150, -40], "start": [160, -40], "end": [140, -40]}))["created"]["curves"][0].clone();
    run(&mut s, "sketch.line", json!({"points": [[140, -40], [160, -40]]}));
    run(&mut s, "sketch.dimension", json!({"entities": [arc], "type": "radius", "value": 10}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Quad", "distance": 10}));
    assert!(near(angle, 116.56505117707799), "{angle}");
    let top = view(&mut s, json!("top"), [150.0, 150.0]);
    let reply = brought(&mut s, &top, json!({"sketch": "Quad"}));
    let read: Vec<f64> = added(&mut s, &reply).into_iter().map(|(_, v)| v).collect();
    assert_eq!((read.len(), reply["skipped"].clone()), (7, json!([])), "{reply}");
    let expected = [80.0, 80.0, 40.0, 89.44271909999159, angle, 20.0, 10.0];
    assert!(read.iter().zip(expected).all(|(r, e)| near(*r, e)), "{read:?} {reply}");
    let kind = |s: &mut Session, i: usize| {
        run(s, "drawing.dimension.inspect", json!({"dimension": reply["added"][i]["dimension"]}))["record"]["kind"].clone()
    };
    assert_eq!(kind(&mut s, 3)["linear"]["direction"], json!("aligned"));
    assert!(kind(&mut s, 4).get("angle").is_some());
    let record =
        |s: &mut Session, i: usize| run(s, "drawing.dimension.inspect", json!({"dimension": reply["added"][i]["dimension"]}))["record"].clone();
    assert_eq!(record(&mut s, 1)["kind"]["linear"]["direction"], json!("horizontal"));
    assert_eq!(record(&mut s, 2)["kind"]["linear"]["direction"], json!("vertical"));
    assert_eq!(record(&mut s, 5)["kind"]["radial"]["diameter"], json!(true));
    assert_eq!(record(&mut s, 6)["kind"]["radial"].get("diameter"), None, "a radius");
    assert_eq!(record(&mut s, 4)["kind"]["angle"]["other_side"], json!(true), "the obtuse side");

    // An acute angle reads on the usual side: a wedge from (200, 0) through (260, 0) to (200, 40),
    // its bottom and its long side atan(40 / 60) = 33.690068° apart. The model changes only with the
    // drawing closed.
    let open = json!({"drawing": ids::encode(s.open_drawing.unwrap())});
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Wedge"}));
    run(
        &mut s,
        "sketch.line",
        json!({"points": [[200, 0], [260, 0], [200, 40]], "closed": true, "infer": false, "ids": ["w_bottom", "w_long", "w_side"]}),
    );
    run(&mut s, "sketch.dimension", json!({"entities": ["w_bottom", "w_long"], "value": "33.690067525979785 deg"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Wedge", "distance": 10}));
    run(&mut s, "drawing.open", open);
    let wedge = brought(&mut s, &top, json!({"sketch": "Wedge"}));
    let read = added(&mut s, &wedge);
    assert!(read.len() == 1 && near(read[0].1, 33.690067525979785), "{wedge}");
    let acute = run(&mut s, "drawing.dimension.inspect", json!({"dimension": wedge["added"][0]["dimension"]}))["record"].clone();
    assert_eq!(acute["kind"]["angle"].get("other_side"), None, "the usual side: {acute}");
}

/// A view turned 45° about its direction still sees the sketch face on: a sketch's distance across
/// comes in along the sketch's x as the view shows it, not horizontal, and reads 80. The bottom's
/// length, which the rectangle and that distance already fix, is a driven dimension: it measures the
/// sketch and doesn't define the part, so it is skipped. A front view doesn't look along the
/// sketch's normal, so the distance is skipped there.
#[test]
fn a_turned_view_measures_along_the_sketchs_axis_and_a_side_view_skips_it() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Block"}));
    let made = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [80, 30]}));
    let corners = made["corners"].clone();
    run(&mut s, "sketch.dimension", json!({"entities": [corners["bottom_left"], corners["top_right"]], "type": "horizontal", "value": 80}));
    let driven = run(&mut s, "sketch.dimension", json!({"entities": [made["sides"]["bottom"]], "if_redundant": "driven"}));
    assert_eq!(driven["driven"], json!(true), "{driven}");
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Block", "distance": 5}));
    let front = view(&mut s, json!("front"), [100.0, 200.0]);
    let side = brought(&mut s, &front, json!({"sketch": "Block"}));
    assert_eq!((side["added"].clone(), skipped_for(&side, "not_face_on").len(), skipped_for(&side, "driven").len()), (json!([]), 1, 1), "{side}");
    let turned = view(&mut s, json!({"direction": [0, 0, -1], "up": [1, 1, 0]}), [250.0, 150.0]);
    let reply = brought(&mut s, &turned, json!({"sketch": "Block"}));
    let read = added(&mut s, &reply);
    assert!(read.len() == 1 && near(read[0].1, 80.0) && skipped_for(&reply, "driven").len() == 1, "{reply}");
    let record = run(&mut s, "drawing.dimension.inspect", json!({"dimension": reply["added"][0]["dimension"]}))["record"].clone();
    assert!(record["kind"]["linear"]["direction"].get("along").is_some(), "{record}");
}

/// A sketch line on a longer edge of an older box: its middle finds the box's 100 mm edge, which
/// reads another value than the sketch's 40, so it is skipped with both values, never shown as 40.
#[test]
fn a_dimension_that_reads_another_value_is_skipped() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 10, "body_name": "Box"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Short"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0]], "ids": ["short"]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["short"], "value": 40}));
    run(&mut s, "sketch.finish", json!({}));
    let top = view(&mut s, json!("top"), [150.0, 150.0]);
    let reply = brought(&mut s, &top, json!({"sketch": "Short"}));
    assert_eq!(reply["added"], json!([]), "{reply}");
    assert_eq!(skipped_for(&reply, "value_differs").len(), 1, "{reply}");
    let why = reply["skipped"][0]["why"].as_str().unwrap();
    assert!(why.contains("100.00 mm") && why.contains("40.00 mm"), "{why}");
    assert!(s.drawing("test").unwrap().dimensions.is_empty());
}

/// The filters narrow together: a sketch's own dimensions; a feature's own and its sketch's; a
/// body's, which leave out a sketch no feature of it uses; and a sketch with a body it doesn't
/// make, nothing. A sketch filter naming another feature, and names the design hasn't, are refused.
#[test]
fn the_filters_narrow_together() {
    let (mut s, extrude) = plate();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Other"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 100], [30, 100]], "ids": ["other"]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["other"], "value": 30}));
    run(&mut s, "sketch.finish", json!({}));
    let front = view(&mut s, json!("front"), [150.0, 150.0]);
    let names = |s: &mut Session, more: Value| -> Vec<String> {
        let reply = brought(s, &front, more);
        let all = reply["added"].as_array().unwrap().iter().chain(reply["skipped"].as_array().unwrap()).map(|x| x["from"].clone());
        let mut names: Vec<String> = all.map(|f| format!("{}:{}", f["sketch"].as_u64().or(f["feature"].as_u64()).unwrap(), name(&f))).collect();
        names.sort();
        names.dedup();
        names
    };
    let plate_sketch = s.doc.find_feature("Plate").unwrap().id;
    let other = s.doc.find_feature("Other").unwrap().id;
    let of = |feature: u64, names: Vec<String>| names.into_iter().filter(|n| n.starts_with(&format!("{feature}:"))).count();
    // Seen from the front, nothing is added: the sketches are skipped, and the distance is added
    // only on the first call; so each call lists the same model dimensions.
    let only_plate = names(&mut s, json!({"sketch": "Plate"}));
    assert_eq!((only_plate.len(), of(plate_sketch, only_plate.clone())), (2, 2), "{only_plate:?}");
    let by_feature = names(&mut s, json!({"feature": extrude.to_string()}));
    assert_eq!((of(plate_sketch, by_feature.clone()), of(other, by_feature.clone())), (2, 0), "{by_feature:?}");
    assert!(of(extrude, by_feature.clone()) >= 1, "{by_feature:?}");
    let by_body = names(&mut s, json!({"body": "Plate"}));
    assert_eq!(by_body, by_feature, "the body's are the extrude's and its sketch's");
    assert_eq!(of(other, names(&mut s, json!({}))), 1, "with no filter the other sketch is there");
    assert_eq!(names(&mut s, json!({"sketch": "Other", "body": "Plate"})), Vec::<String>::new());
    assert_eq!(names(&mut s, json!({"feature": "Plate"})), only_plate, "a sketch as the feature is its own dimensions");
    assert!(refused(&mut s, json!({"view": front, "sketch": extrude.to_string()})).contains("is not a sketch"));
    assert!(refused(&mut s, json!({"view": front, "feature": "Nothing"})).contains("has no feature `Nothing`"));
    assert!(refused(&mut s, json!({"view": front, "body": "Nothing"})).contains("has no body `Nothing`"));
}

/// The record: a brought-in dimension saves which model dimension it shows, edit keeps it, add
/// never sets it, a copy of its view doesn't carry it (or it would show twice), and deleting the
/// dimension frees its model dimension to come in again. It follows the model: the sketch's 100
/// set to 120 reads 120, and still shows that model dimension.
#[test]
fn the_record_says_which_model_dimension_a_dimension_shows() {
    let (mut s, _) = plate();
    let width = dimensions_of(&s, "Plate")[0].clone();
    let top = view(&mut s, json!("top"), [120.0, 180.0]);
    let reply = brought(&mut s, &top, json!({"sketch": "Plate"}));
    let dimension = reply["added"][0]["dimension"].clone();
    let record = |s: &mut Session, d: &Value| run(s, "drawing.dimension.inspect", json!({"dimension": d}))["record"].clone();
    let sketch = s.doc.find_feature("Plate").unwrap().id;
    assert_eq!(record(&mut s, &dimension)["from_model"], json!({"sketch": {"sketch": sketch, "constraint": width}}));
    run(&mut s, "drawing.dimension.edit", json!({"dimension": dimension, "set": {"offset_mm": 15}}));
    assert_eq!(record(&mut s, &dimension)["from_model"], json!({"sketch": {"sketch": sketch, "constraint": width}}));
    let by_hand = run(&mut s, "drawing.dimension.add", json!({"view": top, "kind": {"length": {"edge": [50, 60, 10]}}}))["dimension"].clone();
    assert_eq!(record(&mut s, &by_hand).get("from_model"), None);

    let sheet = run(&mut s, "drawing.sheet.add", json!({"name": "Sheet 2"}))["sheet"].clone();
    let copy = run(&mut s, "drawing.view.copy_to_sheet", json!({"view": top, "sheet": sheet, "position_mm": [150, 150]}))["view"].clone();
    let copied: Vec<Arc<Dimension>> = s.drawing("test").unwrap().dimensions.iter().filter(|d| json!(ids::encode(d.view)) == copy).cloned().collect();
    assert_eq!(copied.len(), 3, "the copy has the three dimensions");
    assert!(copied.iter().all(|d| d.from_model.is_none()), "{copied:?}");
    assert_eq!(skipped_for(&brought(&mut s, &copy, json!({"sketch": "Plate"})), "already_shown").len(), 2);

    let drawing = ids::encode(s.open_drawing.unwrap());
    run(&mut s, "selection.delete", json!({"items": [{"type": "drawing", "drawing": drawing, "object": dimension}]}));
    let again = brought(&mut s, &top, json!({"sketch": "Plate"}));
    assert_eq!(added(&mut s, &again).iter().map(|(n, _)| n.clone()).collect::<Vec<_>>(), std::slice::from_ref(&width), "{again}");

    let back = again["added"][0]["dimension"].clone();
    let open = json!({"drawing": drawing});
    run(&mut s, "drawing.close", json!({}));
    let param = s.doc.find_feature("Plate").and_then(|f| match &f.kind {
        FeatureKind::Sketch { sketch, .. } => sketch.constraints.iter().find(|c| c.id == width).and_then(|c| c.param.clone()),
        _ => None,
    });
    run(&mut s, "parameters.change", json!({"name": param.unwrap(), "expression": "120 mm"}));
    run(&mut s, "drawing.open", open);
    let now = run(&mut s, "drawing.dimension.inspect", json!({"dimension": back}));
    assert!(near(now["value"].as_f64().unwrap(), 120.0), "{now}");
    assert_eq!(brought(&mut s, &top, json!({"sketch": "Plate"}))["added"], json!([]));
}

/// Everything one call brings in is one undo step, and a call that brings in nothing makes none: one
/// undo after both takes the drawing back to before the first.
#[test]
fn a_call_is_one_undo_step_or_none() {
    let (mut s, _) = plate();
    let top = view(&mut s, json!("top"), [120.0, 180.0]);
    let before = s.drawing("test").unwrap().to_json().unwrap();
    assert_eq!(brought(&mut s, &top, json!({}))["added"].as_array().map(Vec::len), Some(2));
    let after = s.drawing("test").unwrap().to_json().unwrap();
    assert_eq!(brought(&mut s, &top, json!({}))["added"], json!([]));
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), after);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);
}

/// Hostile input in every parameter is refused, never a panic, and changes nothing.
#[test]
fn hostile_input_is_refused() {
    let (mut s, _) = plate();
    let top = view(&mut s, json!("top"), [120.0, 180.0]);
    let before = s.drawing("test").unwrap().to_json().unwrap();
    let long = "x".repeat(100_000);
    let cases = [
        json!({}),
        json!({"view": ""}),
        json!({"view": 1e308}),
        json!({"view": -1}),
        json!({"view": [top]}),
        json!({"view": "zzzzzz"}),
        json!({"view": top, "sketch": ""}),
        json!({"view": top, "sketch": long}),
        json!({"view": top, "sketch": 5}),
        json!({"view": top, "sketch": null}),
        json!({"view": top, "feature": {"id": 1}}),
        json!({"view": top, "feature": "\u{0}"}),
        json!({"view": top, "body": long}),
        json!({"view": top, "body": []}),
        json!({"view": top, "layout": true}),
    ];
    for p in cases {
        refused(&mut s, p);
    }
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);
}

/// A sketch or feature of a placed component is skipped, not supported yet: the component may be
/// placed more than once, and its sketch's plane is in the component's frame. A box and a sketch
/// made in the component Bolt each list their dimensions as in a component, and nothing comes in.
#[test]
fn a_components_sketches_and_features_are_skipped() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Bolt"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 40, "body_name": "Shank"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Mark"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "ids": ["mark"]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["mark"], "value": 10}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let top = view(&mut s, json!("top"), [150.0, 150.0]);
    let reply = brought(&mut s, &top, json!({}));
    assert_eq!(reply["added"], json!([]), "{reply}");
    let kinds: Vec<&str> = reply["skipped"].as_array().unwrap().iter().map(|k| k["from"]["kind"].as_str().unwrap()).collect();
    assert!(kinds.contains(&"sketch") && kinds.contains(&"feature"), "{reply}");
    assert!(skipped(&reply).iter().all(|(_, r)| r == "in_component"), "{reply}");
}

/// A sketch's name belongs to the component that holds it (#11258): the component Bolt holds a
/// sketch `Plate`, made first, and the design itself the plate's. The filter `Plate` takes the
/// design's own sketch, whose two dimensions come in, not Bolt's, which would only be skipped.
#[test]
fn a_sketch_name_a_component_shares_takes_the_designs_own_sketch() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Bolt"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Plate"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "ids": ["mark"]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["mark"], "value": 10}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Plate"}));
    let sides = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}))["sides"].clone();
    run(&mut s, "sketch.dimension", json!({"entities": [sides["bottom"]], "value": 100}));
    run(&mut s, "sketch.dimension", json!({"entities": [sides["right"]], "value": 60}));
    run(&mut s, "sketch.finish", json!({}));
    let own = s.doc.features.iter().rfind(|f| f.name == "Plate").unwrap().id;
    run(&mut s, "solid.extrude", json!({"sketch": own.to_string(), "distance": 10, "body_name": "Plate"}));
    let top = view(&mut s, json!("top"), [150.0, 150.0]);
    for filter in [json!({"sketch": "Plate"}), json!({"feature": "Plate"})] {
        let reply = brought(&mut s, &top, filter.clone());
        let from: Vec<&Value> = reply["added"].as_array().unwrap().iter().chain(reply["skipped"].as_array().unwrap()).map(|x| &x["from"]).collect();
        assert!(from.len() == 2 && from.iter().all(|f| f["sketch"] == json!(own)), "{filter}: {reply}");
    }
}

/// A view that doesn't draw the body a model dimension measures skips it as not drawn, with why
/// `drawing.dimension.add` would give. The front view draws only the component Bolt, not the plate.
#[test]
fn a_body_the_view_leaves_out_is_skipped_as_not_drawn() {
    let (mut s, _) = plate();
    run(&mut s, "component.create", json!({"name": "Bolt"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 40, "body_name": "Shank"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let bolt = s.doc.occurrences.first().unwrap().id;
    let front = view(&mut s, json!("front"), [150.0, 150.0]);
    run(&mut s, "drawing.view.edit", json!({"view": front, "set": {"source": {"occurrences": [[bolt]]}}}));
    let reply = brought(&mut s, &front, json!({}));
    assert_eq!(reply["added"], json!([]), "{reply}");
    assert_eq!(skipped_for(&reply, "not_drawn"), ["Distance"], "{reply}");
    let why = reply["skipped"].as_array().unwrap().iter().find(|k| k["reason"] == "not_drawn").unwrap()["why"].as_str().unwrap().to_string();
    assert!(why.contains("doesn't draw that part: its source draws only the occurrences it chose"), "{why}");
}

/// A part whose occurrence the view hides brings in none of its sizes (#44553): the features of both
/// boxes are the design's own, so nothing but the view tells them apart. A view that chooses the
/// visible part instead of hiding the other brings in the same two.
#[test]
fn a_part_hidden_in_the_view_brings_in_no_dimensions() {
    let path = |s: &Session, body: &str| s.doc.first_path(s.doc.model_body_component(s.model.state().body(body).unwrap()));
    for hides in [true, false] {
        // Its own drawing each time: a dimension it already shows isn't brought in again.
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 100, "width": 50, "height": 80, "body_name": "Visible"}));
        run(&mut s, "solid.box", json!({"length": 90, "width": 20, "height": 70, "corner": [5, -25, 5], "operation": "new", "body_name": "Hidden"}));
        run(&mut s, "component.from_bodies", json!({"bodies": ["Visible", "Hidden"]}));
        let (visible, hidden) = (path(&s, "Visible"), path(&s, "Hidden"));
        let set = if hides { json!({"hide": [hidden]}) } else { json!({"source": {"occurrences": [visible]}}) };
        let front = view(&mut s, json!("front"), [150.0, 150.0]);
        run(&mut s, "drawing.view.edit", json!({"view": front, "set": set}));
        let reply = brought(&mut s, &front, json!({}));
        let mut read = added(&mut s, &reply);
        read.sort_by(|a, b| a.0.cmp(&b.0));
        assert!(
            matches!(read.as_slice(), [(h, high), (l, long)] if h == "Height" && l == "Length" && near(*high, 80.0) && near(*long, 100.0)),
            "{set}: {reply}"
        );
        let mut left = skipped_for(&reply, "not_drawn");
        left.sort();
        assert_eq!(left, ["Height", "Length", "Width"], "{set}: {reply}");
    }
}

/// Whether `reply` brought in the plate's sketch's two dimensions, `width` reading 100 and `height` 60,
/// as a top view of the plate reads them.
fn brought_the_plates_two(s: &mut Session, reply: &Value, [width, height]: &[String; 2]) -> bool {
    let read = added(s, reply);
    read.len() == 2 && read[0].0 == *width && near(read[0].1, 100.0) && read[1].0 == *height && near(read[1].1, 60.0)
}

/// A view that draws an exploded view takes its model dimensions, as `drawing.dimension.add` takes
/// dimensions there (#13048): read where the view draws its parts. Apart moves only the bolt, so the
/// plate's sketch's 100 and 60 come in reading as on any top view of the plate.
#[test]
fn an_exploded_view_takes_its_model_dimensions() {
    let (mut s, _) = plate();
    let two: [String; 2] = dimensions_of(&s, "Plate").try_into().unwrap();
    run(&mut s, "component.create", json!({"name": "Bolt"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 40, "corner": [0, 0, 20], "body_name": "Shank"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    // An exploded view pulls components apart, so the design needs two.
    run(&mut s, "component.create", json!({"name": "Nut"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [30, 0, 20], "body_name": "Nut"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let bolt = s.doc.occurrences.first().unwrap().id;
    run(&mut s, "explode.create", json!({"name": "Apart", "moves": [{"occurrence": bolt, "translate": [0, 0, 50]}]}));
    let top = view(&mut s, json!("top"), [150.0, 150.0]);
    run(&mut s, "drawing.view.edit", json!({"view": top, "set": {"exploded": "Apart"}}));
    let reply = brought(&mut s, &top, json!({}));
    assert!(brought_the_plates_two(&mut s, &reply, &two), "{reply}");
}

/// A view in a position of its own takes its model dimensions too, by the same rule. The plate, with
/// its sketch's two dimensions to bring in, and a bolt on revolute joint Turn turned 30°, which leaves
/// the plate where it is: the 100 and 60 come in as on any top view of the plate.
#[test]
fn a_posed_view_takes_its_model_dimensions() {
    let (mut s, _) = plate();
    let two: [String; 2] = dimensions_of(&s, "Plate").try_into().unwrap();
    run(&mut s, "component.create", json!({"name": "Bolt", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 40, "corner": [0, 0, 20], "body_name": "Shank"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let at = json!({"occurrence": 0, "point": [0, 0, 20], "z": [0, 0, 1]});
    run(&mut s, "joint.as_built", json!({"type": "revolute", "name": "Turn", "a": 0, "b": "Bolt", "at": at}));
    let view = view(&mut s, json!("top"), [150.0, 150.0]);
    run(&mut s, "drawing.view.edit", json!({"view": view, "set": {"pose": [{"joint": "Turn", "values": [30]}]}}));
    let reply = brought(&mut s, &view, json!({}));
    assert!(brought_the_plates_two(&mut s, &reply, &two), "{reply}");
}

/// The issue's primitives (#19885): a box, a fillet and a hole bring in their own dimensions, found
/// on the exact body. Its 100 x 60 x 10 plate has its corners rounded 5 and a hole 10 across: on the
/// top view the length and the width come in (100 and 60), the height can't be measured there, and
/// on the front view the height does (10); the fillet's radius and the hole's diameter read 5 and 10.
#[test]
fn a_boxs_fillets_and_holes_sizes_come_in() {
    let mut s = Session::default();
    for (name, value) in [("L", "100 mm"), ("W", "60 mm"), ("T", "10 mm"), ("D", "10 mm")] {
        run(&mut s, "parameters.change", json!({"name": name, "expression": value}));
    }
    run(&mut s, "solid.box", json!({"length": "L", "width": "W", "height": "T", "name": "Plaque", "body_name": "Plaque"}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 5], [100, 0, 5], [0, 60, 5], [100, 60, 5]], "radius": 5}));
    run(&mut s, "solid.hole", json!({"position": ["25 mm", "W/2", "T"], "diameter": "D"}));
    let top = view(&mut s, json!("top"), [120.0, 180.0]);
    let reply = brought(&mut s, &top, json!({}));
    let read = added(&mut s, &reply);
    let names: Vec<&str> = read.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["Length", "Width", "Radius", "Diameter"], "{reply}");
    assert!(read.iter().zip([100.0, 60.0, 5.0, 10.0]).all(|((_, r), e)| near(*r, e)), "{read:?} {reply}");
    assert_eq!(skipped_for(&reply, "unmeasurable"), ["Height"], "{reply}");
    let front = view(&mut s, json!("front"), [300.0, 180.0]);
    let second = brought(&mut s, &front, json!({}));
    let read = added(&mut s, &second);
    assert!(read.len() == 1 && read[0].0 == "Height" && near(read[0].1, 10.0), "{second}");
}

/// The shaft of #29388: a cylinder 40 across and 100 tall with a hole 20 across in its top.
fn shaft() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"diameter": 40, "height": 100, "operation": "new_body", "name": "Shaft"}));
    run(&mut s, "solid.hole", json!({"position": [0, 0, 100], "diameter": 20, "name": "Bore"}));
    s
}

/// #29388: a turned part of primitives brings in its own dimensions. On the shaft's front view its
/// radius comes in as the diameter between its silhouettes (40), its height between its caps (100)
/// and the hole's diameter between its wall's silhouettes (20); on its top view the radius and the
/// hole's diameter come in as radial dimensions of their circles (20 and 20), and the height can't
/// be measured there.
#[test]
fn a_cylinders_and_its_holes_sizes_come_in() {
    let mut s = shaft();
    let front = view(&mut s, json!("front"), [120.0, 150.0]);
    let reply = brought(&mut s, &front, json!({}));
    let read = added(&mut s, &reply);
    let names: Vec<&str> = read.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["Radius", "Height", "Diameter"], "{reply}");
    assert!(read.iter().zip([40.0, 100.0, 20.0]).all(|((_, r), e)| near(*r, e)), "{read:?} {reply}");

    let mut s = shaft();
    let top = view(&mut s, json!("top"), [120.0, 150.0]);
    let reply = brought(&mut s, &top, json!({}));
    let read = added(&mut s, &reply);
    let names: Vec<&str> = read.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["Radius", "Diameter"], "{reply}");
    assert!(read.iter().zip([20.0, 20.0]).all(|((_, r), e)| near(*r, e)), "{read:?} {reply}");
    assert_eq!(skipped_for(&reply, "unmeasurable"), ["Height"], "{reply}");
}

/// #36051: a hole's diameter comes in as it is drilled. The shaft's bore 20 across with a print
/// allowance of 0.2 mm is drilled 20.2 across, and its top view reads 20.2; a bore that follows a
/// bolt given as a text parameter (M8, ISO 273 normal fit: 9 mm) reads 9 there, whatever diameter
/// it was saved with.
#[test]
fn a_holes_diameter_comes_in_as_it_is_drilled() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"diameter": 40, "height": 100, "operation": "new_body", "name": "Shaft"}));
    run(&mut s, "solid.hole", json!({"position": [0, 0, 100], "diameter": 20, "allowance": "0.2 mm", "name": "Bore"}));
    let top = view(&mut s, json!("top"), [120.0, 150.0]);
    let reply = brought(&mut s, &top, json!({}));
    let read = added(&mut s, &reply);
    let names: Vec<&str> = read.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["Radius", "Diameter"], "{reply}");
    assert!(read.iter().zip([20.0, 20.2]).all(|((_, r), e)| near(*r, e)), "{read:?} {reply}");

    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "screw", "expression": "M6", "unit": "text"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 40, "height": 100, "operation": "new_body", "name": "Shaft"}));
    run(&mut s, "solid.hole", json!({"position": [0, 0, 100], "clearance": "screw", "name": "Bore"}));
    run(&mut s, "parameters.change", json!({"name": "screw", "expression": "M8"}));
    let top = view(&mut s, json!("top"), [120.0, 150.0]);
    let reply = brought(&mut s, &top, json!({}));
    let read = added(&mut s, &reply);
    assert!(read.iter().any(|(n, r)| n == "Diameter" && near(*r, 9.0)), "{read:?} {reply}");
}

/// #36051: in an inch design a bare number in a hole's diameter is inches, as the hole is drilled:
/// `base + 0.1` with base 5 mm is 5 + 2.54 = 7.54 mm across, and its top view reads that.
#[test]
fn a_holes_diameter_in_an_inch_design_comes_in_as_it_is_drilled() {
    let mut s = Session::default();
    run(&mut s, "document.units", json!({"units": "in"}));
    run(&mut s, "parameters.add", json!({"name": "base", "expression": "5 mm"}));
    run(&mut s, "solid.cylinder", json!({"diameter": "40 mm", "height": "100 mm", "operation": "new_body", "name": "Shaft"}));
    run(&mut s, "solid.hole", json!({"position": ["0 mm", "0 mm", "100 mm"], "diameter": "base + 0.1", "name": "Bore"}));
    let top = view(&mut s, json!("top"), [120.0, 150.0]);
    let reply = brought(&mut s, &top, json!({}));
    let read = added(&mut s, &reply);
    assert!(read.iter().any(|(n, r)| n == "Diameter" && near(*r, 7.54)), "{read:?} {reply}");
}

/// #29581: a sketch's distance from a point to a line, and between two circles. A plate from (0, 0)
/// through (100, 0) and (80, 40) to (0, 40) with holes 10 across at (20, 20), 16 across at (50, 20)
/// and 8 across at (70, 20), extruded 10. The top-left corner is 160 / sqrt(5) = 71.5541753 from the
/// slanted side; the first two holes' edges are 30 - 5 - 8 = 17 apart, and the far edges of the
/// first and the third 50 + 5 + 4 = 59. On the top view the point's distance comes in along the
/// slanted side's square, and the circles' are skipped: that view sees them face on, where a
/// drawing has no dimension between two circles' edges. On the front view the circles' come in
/// between their walls' silhouettes, near and far as the sketch takes their edges. A ring beside
/// it, 30 across at (200, 20) with a hole 10 across at (205, 20), has the narrowest wall between
/// them dimensioned, 15 - 5 - 5 = 5: on the front view it comes in between the inner circle's far
/// silhouette and the outer's near one, whichever the sketch names first.
#[test]
fn a_point_to_line_and_a_circle_to_circle_distance_come_in() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Plate"}));
    let lines = json!({"points": [[0, 0], [100, 0], [80, 40], [0, 40]], "closed": true, "infer": false, "ids": ["bottom", "slant", "top", "left"]});
    run(&mut s, "sketch.line", lines);
    run(&mut s, "sketch.dimension", json!({"entities": ["left.start", "slant"], "type": "distance"}));
    for (id, center, radius) in [("near_hole", [20, 20], 5), ("next_hole", [50, 20], 8), ("far_hole", [70, 20], 4)] {
        run(&mut s, "sketch.circle.center", json!({"center": center, "radius": radius, "id": id}));
    }
    run(&mut s, "sketch.dimension", json!({"entities": ["near_hole", "next_hole"]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["near_hole", "far_hole"], "far": ["near_hole", "far_hole"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Plate", "distance": 10, "body_name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Ring"}));
    run(&mut s, "sketch.circle.center", json!({"center": [200, 20], "radius": 15, "id": "ring_outside"}));
    run(&mut s, "sketch.circle.center", json!({"center": [205, 20], "radius": 5, "id": "ring_inside"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["ring_inside", "ring_outside"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Ring", "distance": 10, "body_name": "Ring"}));
    let [to_line, gap, overall]: [String; 3] = dimensions_of(&s, "Plate").try_into().unwrap();
    let record = |s: &mut Session, reply: &Value, i: usize| {
        run(s, "drawing.dimension.inspect", json!({"dimension": reply["added"][i]["dimension"]}))["record"]["kind"].clone()
    };

    let top = view(&mut s, json!("top"), [120.0, 180.0]);
    let reply = brought(&mut s, &top, json!({"sketch": "Plate"}));
    let read = added(&mut s, &reply);
    assert!(read.len() == 1 && read[0].0 == to_line && near(read[0].1, 160.0 / 5f64.sqrt()), "{reply}");
    assert!(record(&mut s, &reply, 0)["linear"]["direction"].get("along").is_some(), "{reply}");
    assert_eq!(skipped_for(&reply, "not_supported"), [gap.clone(), overall.clone()], "{reply}");
    let why = reply["skipped"].as_array().unwrap().iter().find(|k| k["reason"] == "not_supported").unwrap()["why"].as_str().unwrap().to_string();
    assert!(why.contains("face on"), "{why}");

    let front = view(&mut s, json!("front"), [120.0, 80.0]);
    let reply = brought(&mut s, &front, json!({"sketch": "Plate"}));
    let read = added(&mut s, &reply);
    assert!(read.len() == 2 && read[0].0 == gap && near(read[0].1, 17.0) && read[1].0 == overall && near(read[1].1, 59.0), "{read:?} {reply}");
    let sides = |kind: &Value| [kind["silhouettes"]["a"]["side"].clone(), kind["silhouettes"]["b"]["side"].clone()];
    assert_eq!(sides(&record(&mut s, &reply, 0)), [json!("near"), json!("near")]);
    assert_eq!(sides(&record(&mut s, &reply, 1)), [json!("far"), json!("far")]);
    assert_eq!(skipped_for(&reply, "already_shown"), [to_line], "{reply}");

    let ring = brought(&mut s, &front, json!({"sketch": "Ring"}));
    let read = added(&mut s, &ring);
    assert!(read.len() == 1 && near(read[0].1, 5.0), "{read:?} {ring}");
    let mut sides = sides(&record(&mut s, &ring, 0)).map(|side| side.as_str().unwrap_or_default().to_string());
    sides.sort();
    assert_eq!(sides, ["far", "near"], "{ring}");
}

/// A sketch's dimension between two circles along x is skipped with its reason: the drawing has no
/// dimension between two walls along an axis yet, so it does not bring in the aligned gap instead.
/// A plate 100 by 40 with holes 10 across at (20, 15) and 8 across at (50, 25), extruded 10: the
/// holes' edges are 30 - 5 - 4 = 21 apart along x.
#[test]
fn a_circle_to_circle_distance_along_x_is_skipped() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Plate"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 40]}));
    run(&mut s, "sketch.circle.center", json!({"center": [20, 15], "radius": 5, "id": "left_hole"}));
    run(&mut s, "sketch.circle.center", json!({"center": [50, 25], "radius": 4, "id": "right_hole"}));
    let r = run(&mut s, "sketch.dimension", json!({"entities": ["left_hole", "right_hole"], "type": "horizontal"}));
    assert!(near(r["measured"].as_f64().unwrap(), 21.0), "{r}");
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Plate", "distance": 10, "body_name": "Plate"}));
    let [gap]: [String; 1] = dimensions_of(&s, "Plate").try_into().unwrap();
    let front = view(&mut s, json!("front"), [120.0, 80.0]);
    let reply = brought(&mut s, &front, json!({"sketch": "Plate"}));
    assert_eq!(skipped_for(&reply, "not_supported"), [gap], "{reply}");
    let why = reply["skipped"].as_array().unwrap().iter().find(|k| k["reason"] == "not_supported").unwrap()["why"].as_str().unwrap().to_string();
    assert!(why.contains("along x or y"), "{why}");
}

/// #33303: a sketch's circle that a feature built off the sketch's plane has no edge where the
/// sketch drew it, and its diameter was skipped ("no edge at ..."), as was a distance between two
/// circles' centres ("no corner at ..."). One sketch on XY makes a flange: a plate 10 thick with a
/// Ø15 hole, a boss ring from Ø35 to Ø60 standing to 30 (its circles' edges lie at z = 10 and 30,
/// none at z = 0) and a Ø20 hole through the plate. In the top view all four diameters come in,
/// the boss's two from its own edges, and the 50 between the centres of the boss and the Ø15
/// hole. A diameter no edge of the model has is still skipped.
#[test]
fn a_circle_built_off_its_sketchs_plane_and_a_centre_distance_come_in() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Flange"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-40, -40], "p1": [80, 40]}));
    let mut centres = Vec::new();
    for (center, diameter) in [([0, 0], 60.0), ([0, 0], 35.0), ([0, 0], 20.0), ([50, 0], 15.0), ([-30, -30], 6.0)] {
        let made = run(&mut s, "sketch.circle.center", json!({"center": center, "radius": diameter / 2.0}))["created"].clone();
        run(&mut s, "sketch.dimension", json!({"entities": [made["curves"][0]], "type": "diameter", "value": diameter}));
        centres.push(made["points"][0].clone());
    }
    run(&mut s, "sketch.dimension", json!({"entities": [centres[0], centres[3]], "type": "distance"}));
    run(&mut s, "sketch.finish", json!({}));
    // The plate: everything but the Ø15 hole (the Ø6 circle is left a part of the plate, unbuilt).
    let plate = json!({"sketch": "Flange", "profiles": [{"point": [-35, 35]}, {"point": [-30, -30]}, {"point": [25, 0]}, {"point": [14, 0]}, {"point": [0, 0]}], "exact_regions": true, "distance": 10, "body_name": "Flange"});
    run(&mut s, "solid.extrude", plate);
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "Flange", "profiles": [{"point": [25, 0]}], "exact_regions": true, "distance": 30, "operation": "join", "targets": ["Flange"]}),
    );
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "Flange", "profiles": [{"point": [0, 0]}], "exact_regions": true, "distance": 10, "operation": "cut", "targets": ["Flange"]}),
    );
    let [boss, counterbore, bore, hole, unbuilt, apart]: [String; 6] = dimensions_of(&s, "Flange").try_into().unwrap();

    let top = view(&mut s, json!("top"), [150.0, 150.0]);
    let reply = brought(&mut s, &top, json!({"sketch": "Flange"}));
    let read = added(&mut s, &reply);
    let want = [(boss, 60.0), (counterbore, 35.0), (bore, 20.0), (hole, 15.0), (apart, 50.0)];
    assert_eq!(read.len(), want.len(), "{read:?} {reply}");
    for (name, value) in &want {
        assert!(read.iter().any(|(n, v)| n == name && near(*v, *value)), "{name} should read {value}: {read:?} {reply}");
    }
    assert_eq!(skipped_for(&reply, "not_found"), [unbuilt], "{reply}");
    // The boss's diameter is of one of the boss's own edges: a circle of radius 30 off the plane.
    let added_list = reply["added"].as_array().unwrap().clone();
    let of_boss = added_list.iter().find(|a| name(&a["from"]) == want[0].0).unwrap();
    let record = run(&mut s, "drawing.dimension.inspect", json!({"dimension": of_boss["dimension"]}))["record"]["kind"].clone();
    assert_eq!(record["radial"]["diameter"], json!(true), "{record}");
    // Again: each is shown already, so nothing comes in twice.
    let again = brought(&mut s, &top, json!({"sketch": "Flange"}));
    assert!(added(&mut s, &again).is_empty() && skipped_for(&again, "already_shown").len() == want.len(), "{again}");
}

/// A slot's overall length and width dimensioned on sketch `name` at height `z`, `length` over all
/// and `width` across, about the origin: the ids of the two dimensions.
fn dimensioned_slot(s: &mut Session, name: &str, z: f64, length: f64, width: f64) -> [String; 2] {
    run(s, "sketch.create", json!({"plane": "XY", "offset": z, "name": name}));
    let slot = run(s, "sketch.slot.overall", json!({"p0": [-length / 2.0, 0], "p1": [length / 2.0, 0], "width": width}))["curves"].clone();
    let (sides, ends) = ([slot[0].clone(), slot[2].clone()], [slot[1].clone(), slot[3].clone()]);
    run(s, "sketch.dimension", json!({"entities": ends, "far": ends}));
    run(s, "sketch.dimension", json!({"entities": sides}));
    run(s, "sketch.finish", json!({}));
    dimensions_of(s, name).try_into().unwrap()
}

/// #39050: a sleeve lofted from a slot 51 by 44 to one 66 by 10 at 103, with a bore lofted from 45
/// by 38 to 60 by 4. In the top view each of the four slots shows as it is printed: its overall
/// length, between the outermost points of its two round ends, and its width. The front view, which
/// sees the slots edge-on, takes none of them.
#[test]
fn a_lofted_slots_overall_length_and_width_come_in() {
    let mut s = Session::default();
    let mut want = Vec::new();
    for (names, sizes, operation) in
        [(["OuterBottom", "OuterTop"], [(51.0, 44.0), (66.0, 10.0)], "new"), (["InnerBottom", "InnerTop"], [(45.0, 38.0), (60.0, 4.0)], "cut")]
    {
        for ((name, (length, width)), z) in names.into_iter().zip(sizes).zip([0.0, 103.0]) {
            let [overall, across] = dimensioned_slot(&mut s, name, z, length, width);
            want.extend([(overall, length), (across, width)]);
        }
        run(&mut s, "solid.loft", json!({"sections": names.map(|name| json!({"sketch": name})), "operation": operation}));
    }
    let front = view(&mut s, json!("front"), [300.0, 180.0]);
    let reply = brought(&mut s, &front, json!({}));
    assert_eq!((reply["added"].clone(), skipped_for(&reply, "not_face_on").len()), (json!([]), want.len()), "{reply}");

    let top = view(&mut s, json!("top"), [120.0, 180.0]);
    let reply = brought(&mut s, &top, json!({}));
    // In timeline order, then each sketch's own, as the slots were made.
    let read = added(&mut s, &reply);
    assert_eq!(read.len(), want.len(), "{read:?} {reply}");
    assert!(read.iter().zip(&want).all(|(got, want)| got.0 == want.0 && near(got.1, want.1)), "{read:?} {want:?}");
}

/// A slanted slot's overall length comes in along the slot, from edges a feature made off the
/// sketch's plane: a slot from (20, 20) to (50, 60), 50 over all along (0.6, 0.8), drawn on the
/// underside of a plate 10 thick and joined to it as a boss 20 tall, has its round ends' edges at 10
/// and 20 only.
#[test]
fn a_slanted_slot_built_off_its_sketchs_plane_brings_in_its_overall_length() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 80, "height": 10, "body_name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Slot"}));
    let slot = run(&mut s, "sketch.slot.overall", json!({"p0": [20, 20], "p1": [50, 60], "width": 10}))["curves"].clone();
    let ends = [slot[1].clone(), slot[3].clone()];
    run(&mut s, "sketch.dimension", json!({"entities": ends, "far": ends}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Slot", "distance": 20, "operation": "join", "targets": ["Plate"]}));
    let [overall]: [String; 1] = dimensions_of(&s, "Slot").try_into().unwrap();
    let top = view(&mut s, json!("top"), [150.0, 150.0]);
    let reply = brought(&mut s, &top, json!({"sketch": "Slot"}));
    let read = added(&mut s, &reply);
    assert!(read.len() == 1 && read[0].0 == overall && near(read[0].1, 50.0), "{read:?} {reply}");
}

/// A slot's overall length is read on the slot's own edges only: a body made from another sketch, with
/// round ends of the same size in line with the slot's, gives none, so the dimension is skipped, and
/// comes in once the slot itself is built.
#[test]
fn a_slot_does_not_take_its_overall_length_from_another_sketchs_body() {
    let mut s = Session::default();
    let [overall, across] = dimensioned_slot(&mut s, "Slot", 0.0, 50.0, 10.0);
    dimensioned_slot(&mut s, "Other", 30.0, 50.0, 10.0);
    run(&mut s, "solid.extrude", json!({"sketch": "Other", "distance": 5, "body_name": "Other"}));
    let top = view(&mut s, json!("top"), [150.0, 150.0]);
    let reply = brought(&mut s, &top, json!({"sketch": "Slot"}));
    assert_eq!((reply["added"].clone(), skipped_for(&reply, "not_found")), (json!([]), vec![overall.clone(), across.clone()]), "{reply}");

    run(&mut s, "solid.extrude", json!({"sketch": "Slot", "distance": 5, "body_name": "Slot"}));
    let reply = brought(&mut s, &top, json!({"sketch": "Slot"}));
    let read = added(&mut s, &reply);
    assert!(read.len() == 2 && read[0].0 == overall && near(read[0].1, 50.0) && read[1].0 == across && near(read[1].1, 10.0), "{read:?} {reply}");
    let kind = run(&mut s, "drawing.dimension.inspect", json!({"dimension": reply["added"][0]["dimension"]}))["record"]["kind"].clone();
    assert_eq!([&kind["linear"]["a"]["body"], &kind["linear"]["b"]["body"]], [&json!("Slot"), &json!("Slot")], "{kind}");
}

/// The edges of a body the view leaves out don't stand in the way of the slot it draws: a slot built
/// twice, 5 tall and from 0 to 20 with its foot in a plate 10 thick, so its drawn edges are at 10 and
/// 20 and the left-out body's, at 0 and 5, are nearer the sketch. With both left out it is not drawn.
/// A block away from the slot stays in the view, which can't leave out everything.
#[test]
fn a_slots_overall_length_comes_in_beside_a_body_the_view_leaves_out() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 200, "width": 200, "height": 10, "center": [0, 0, 5], "body_name": "Plate"}));
    let [overall, _] = dimensioned_slot(&mut s, "Slot", 0.0, 50.0, 10.0);
    run(&mut s, "solid.extrude", json!({"sketch": "Slot", "distance": 20, "operation": "join", "targets": ["Plate"]}));
    run(&mut s, "solid.extrude", json!({"sketch": "Slot", "distance": 5, "operation": "new", "body_name": "Low"}));
    let block = json!({"length": 10, "width": 10, "height": 10, "center": [90, 90, 25], "operation": "new", "body_name": "Block"});
    run(&mut s, "solid.box", block);
    let top = view(&mut s, json!("top"), [150.0, 150.0]);
    let hide = |s: &mut Session, bodies: &[&str]| {
        let bodies: Vec<Value> = bodies.iter().map(|body| json!({"path": [], "body": body})).collect();
        run(s, "drawing.view.edit", json!({"view": top, "set": {"hide_bodies": bodies}}));
    };
    hide(&mut s, &["Low", "Plate"]);
    let reply = brought(&mut s, &top, json!({"sketch": "Slot"}));
    assert!(skipped_for(&reply, "not_drawn").contains(&overall), "{reply}");
    hide(&mut s, &["Low"]);
    let reply = brought(&mut s, &top, json!({"sketch": "Slot"}));
    let read = added(&mut s, &reply);
    assert!(read.iter().any(|(name, value)| *name == overall && near(*value, 50.0)), "{read:?} {reply}");
}

/// A section view takes no outermost point of a round end, so a slot's overall length is skipped there
/// with that reason, though the section sees the sketch face on.
#[test]
fn a_section_view_skips_a_slots_overall_length() {
    let mut s = Session::default();
    let [overall, _] = dimensioned_slot(&mut s, "Slot", 0.0, 50.0, 10.0);
    run(&mut s, "solid.extrude", json!({"sketch": "Slot", "distance": 20, "body_name": "Slot"}));
    let front = view(&mut s, json!("front"), [100.0, 100.0]);
    let line = json!({"kind": "full", "points": [[-40, 10], [40, 10]], "arrows": "right"});
    let section = run(&mut s, "drawing.view.section", json!({"parent": front, "line": line, "place": {"at": [100, 180]}}))["view"].clone();
    let reply = brought(&mut s, &section, json!({"sketch": "Slot"}));
    assert_eq!(skipped_for(&reply, "not_supported"), [overall], "{reply}");
    let why = reply["skipped"].as_array().unwrap().iter().find(|k| k["reason"] == "not_supported").unwrap()["why"].as_str().unwrap().to_string();
    assert!(why.contains("section view"), "{why}");
}

/// The plate of #39134: 80 x 50 x 12 from the sketch `Plate` on XY with a ⌀20 hole at (40, 25), and a
/// drawing of it, open, with a top view its four sketch dimensions are brought into. In the sketch the
/// bottom is 80 ±0.1, the hole ⌀20 H7, the right side 50 exact, and the hole 40 from the left corner
/// with no tolerance. The session, the sketch's dimensions and the drawing's, both in that order.
fn toleranced_plate() -> (Session, [String; 4], [Value; 4]) {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Plate"}));
    let outline = json!({"points": [[0, 0], [80, 0], [80, 50], [0, 50]], "closed": true, "infer": false, "ids": ["bottom", "right", "top", "left"]});
    let corner = run(&mut s, "sketch.line", outline)["created"]["points"][0].clone();
    let hole = run(&mut s, "sketch.circle.center", json!({"center": [40, 25], "radius": 10}))["created"].clone();
    run(&mut s, "sketch.dimension", json!({"entities": ["bottom"], "value": 80, "tolerance": {"plus": 0.1, "minus": 0.1}}));
    run(&mut s, "sketch.dimension", json!({"entities": [hole["curves"][0]], "type": "diameter", "value": 20, "tolerance": {"fit": "H7"}}));
    run(&mut s, "sketch.dimension", json!({"entities": ["right"], "value": 50}));
    run(&mut s, "sketch.dimension", json!({"entities": [corner, hole["points"][0]], "type": "horizontal", "value": 40}));
    let sketched: [String; 4] = dimensions_of(&s, "Plate").try_into().unwrap();
    run(&mut s, "sketch.dimension_tolerance", json!({"dimension": sketched[2], "role": "exact"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Plate", "distance": 12, "body_name": "Plate"}));
    let top = view(&mut s, json!("top"), [150.0, 150.0]);
    let reply = brought(&mut s, &top, json!({"sketch": "Plate"}));
    let made: Vec<(String, Value)> = reply["added"].as_array().unwrap().iter().map(|a| (name(&a["from"]), a["dimension"].clone())).collect();
    assert_eq!(made.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>(), sketched, "{reply}");
    let drawn: Vec<Value> = made.into_iter().map(|(_, d)| d).collect();
    (s, sketched, drawn.try_into().unwrap())
}

/// `sketch.dimension_tolerance` on a dimension of the sketch `Plate`, with the drawing closed as the
/// model changes only then.
fn tolerance_in_the_sketch(s: &mut Session, dimension: &str, set: Value) {
    let mut p = json!({"sketch": "Plate", "dimension": dimension});
    p.as_object_mut().unwrap().extend(set.as_object().unwrap().clone());
    in_the_model(s, "sketch.dimension_tolerance", p);
}

/// `text` with the diameter sign ⌀ (U+2300), whichever of it and Ø (U+00D8) the program writes.
fn diameter_sign(text: &str) -> String {
    text.replace('\u{d8}', "⌀")
}

/// What each of `dimensions` says it shows, and the same from its group on the sheet: its text, and
/// whether a box is drawn round it.
fn shown<const N: usize>(s: &mut Session, dimensions: &[Value; N]) -> [(String, bool); N] {
    let scene = run(s, "drawing.scene", json!({"sheet": "Sheet 1"}));
    dimensions.each_ref().map(|d| {
        let id = ids::decode(d.as_str().unwrap()).unwrap();
        let group = scene["scene"]["groups"].as_array().unwrap().iter().find(|g| g["object"] == json!(id)).unwrap();
        let items = group["items"].as_array().unwrap();
        let on_paper: String = items.iter().filter(|i| i["kind"] == "text").map(|i| i["text"].as_str().unwrap()).collect();
        let text = run(s, "drawing.dimension.inspect", json!({"dimension": d}))["text"].as_str().unwrap().to_string();
        assert_eq!(on_paper, text, "the sheet and inspect say the same");
        (diameter_sign(&text), items.iter().any(|i| i["kind"] == "stroke" && i["closed"] == json!(true)))
    })
}

/// #39134: a sketch dimension's tolerance, fit or exact mark was left off the dimension that shows it
/// on the sheet, which read `80.00`, `⌀20.00` and an unboxed `50.00`. It shows them, one with none
/// reads as before, and a change in the sketch shows with the drawing itself left as it was, as does
/// undoing it.
#[test]
fn a_sketch_dimensions_tolerance_shows_on_the_sheet_and_follows_the_sketch() {
    let (mut s, [width, bore, height, across], drawn) = toleranced_plate();
    let as_set = [("80.00 ±0.10", false), ("⌀20.00 H7", false), ("50.00", true), ("40.00", false)].map(|(t, b)| (t.to_string(), b));
    assert_eq!(shown(&mut s, &drawn), as_set);

    let before = s.drawing("test").unwrap().to_json().unwrap();
    tolerance_in_the_sketch(&mut s, &bore, json!({"tolerance": {"fit": "H8"}}));
    let mut changed = as_set.clone();
    changed[1].0 = "⌀20.00 H8".into();
    assert_eq!(shown(&mut s, &drawn), changed);
    tolerance_in_the_sketch(&mut s, &width, json!({"tolerance": null}));
    tolerance_in_the_sketch(&mut s, &height, json!({"role": "auxiliary"}));
    tolerance_in_the_sketch(&mut s, &across, json!({"tolerance": {"plus": 0.05, "minus": 0.05}}));
    let all = [("80.00", false), ("⌀20.00 H8", false), ("(50.00)", false), ("40.00 ±0.05", false)].map(|(t, b)| (t.to_string(), b));
    assert_eq!(shown(&mut s, &drawn), all);
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before, "the drawing isn't changed");

    with_the_model(&mut s, |s| (0..3).for_each(|_| drop(run(s, "edit.undo", json!({})))));
    assert_eq!(shown(&mut s, &drawn), changed);
    in_the_model(&mut s, "edit.undo", json!({}));
    assert_eq!(shown(&mut s, &drawn), as_set);
    in_the_model(&mut s, "edit.redo", json!({}));
    assert_eq!(shown(&mut s, &drawn), changed);

    let drawing = s.open_drawing.unwrap();
    let mut opened = reopened(&mut s, drawing, "sketch-tolerance.solidcraft");
    assert_eq!(shown(&mut opened, &drawn), changed);
    tolerance_in_the_sketch(&mut opened, &bore, json!({"tolerance": {"fit": "G7"}}));
    assert_eq!(shown(&mut opened, &drawn)[1].0, "⌀20.00 G7");
}

/// What `drawing.dimension.inspect` says of `dimension`: its text, and its warnings as one string.
fn said(s: &mut Session, dimension: &Value) -> (String, String) {
    let reply = run(s, "drawing.dimension.inspect", json!({"dimension": dimension}));
    let warnings: Vec<&str> = reply["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    (diameter_sign(reply["text"].as_str().unwrap()), warnings.join(" "))
}

/// The sketch's tolerance is the one there is: an edit on the sheet that would put another over it, or
/// take it off, is refused with where to change it, and changes nothing; the rest of the dimension is
/// edited as before. While the sketch dimension has none, the sheet's takes one of its own, which
/// stays when the sketch dimension is given one, with a warning; taken off, the sketch's shows.
#[test]
fn the_sheet_sets_no_tolerance_over_the_sketchs() {
    let (mut s, [_, _, _, across], [_, bore, height, by_hand]) = toleranced_plate();
    let before = s.drawing("test").unwrap().to_json().unwrap();
    let steps = s.undo.len();
    let deviations = json!({"plus": 0.2, "minus": 0.2});
    let over = [
        (&bore, json!({"tolerance": {"fit": "H8"}})),
        (&bore, json!({"tolerance": null})),
        (&bore, json!({"tolerance": null, "role": "exact"})),
        (&bore, json!({"role": "auxiliary", "offset_mm": 20})),
        (&height, json!({"role": "normal"})),
        (&height, json!({"tolerance": deviations, "role": "normal"})),
    ];
    for (dimension, set) in over {
        let e = s.execute("drawing.dimension.edit", &json!({"dimension": dimension, "set": set})).err().map(|e| e.to_string());
        let e = e.unwrap_or_else(|| panic!("accepted: {set}"));
        assert!(e.contains("sketch `Plate`") && e.contains("sketch.dimension_tolerance"), "{set}: {e}");
    }
    assert_eq!((s.drawing("test").unwrap().to_json().unwrap(), s.undo.len()), (before, steps));

    let edit = |s: &mut Session, dimension: &Value, set: Value| {
        run(s, "drawing.dimension.edit", json!({"dimension": dimension, "set": set}))["changed"].clone()
    };
    assert_eq!(edit(&mut s, &bore, json!({"decimals": 1, "role": "normal"})), json!(["decimals"]));
    assert_eq!(said(&mut s, &bore), ("⌀20.0 H7".into(), String::new()));

    assert_eq!(edit(&mut s, &by_hand, json!({"tolerance": deviations})), json!(["tolerance"]));
    assert_eq!(said(&mut s, &by_hand), ("40.00 ±0.20".into(), String::new()));
    tolerance_in_the_sketch(&mut s, &across, json!({"tolerance": {"plus": 0.05, "minus": 0.05}}));
    let (text, warned) = said(&mut s, &by_hand);
    assert_eq!(text, "40.00 ±0.20", "its own isn't lost");
    assert!(warned.contains("of its own") && warned.contains(&across), "{warned}");
    let followed = run(&mut s, "drawing.dimension.inspect", json!({"dimension": by_hand}))["followed"].clone();
    assert_eq!(followed, json!({"tolerance": {"plus": 0.05, "minus": 0.05}, "role": "normal"}));
    assert_eq!(edit(&mut s, &by_hand, json!({"tolerance": null})), json!(["tolerance"]));
    assert_eq!(said(&mut s, &by_hand), ("40.00 ±0.05".into(), String::new()));
}

/// A drawing saved before #39134 names no sketch dimension whose tolerance to show, so it reads as it
/// did and takes tolerances of its own; a copy of a view shows the sketch's as the view does.
#[test]
fn an_older_drawing_reads_as_it_did_and_a_copied_view_follows_the_sketch() {
    let (mut s, [_, bore, ..], drawn) = toleranced_plate();
    let top = ids::encode(s.drawing("test").unwrap().views[0].id);
    let sheet = run(&mut s, "drawing.sheet.add", json!({"name": "Sheet 2"}))["sheet"].clone();
    let copy = run(&mut s, "drawing.view.copy_to_sheet", json!({"view": top, "sheet": sheet, "position_mm": [150, 150]}))["view"].clone();
    let copied: Vec<Value> =
        s.drawing("test").unwrap().dimensions.iter().filter(|d| json!(ids::encode(d.view)) == copy).map(|d| json!(ids::encode(d.id))).collect();
    // The copies are in the order of their new IDs, which is another one each time.
    let texts = |s: &mut Session, of: &[Value]| of.iter().map(|d| said(s, d).0).collect::<std::collections::BTreeSet<_>>();
    let expected = |diameter: &str| ["80.00 ±0.10", diameter, "50.00", "40.00"].map(str::to_string).into();
    assert_eq!(texts(&mut s, &copied), expected("⌀20.00 H7"));
    tolerance_in_the_sketch(&mut s, &bore, json!({"tolerance": {"fit": "H8"}}));
    assert_eq!(texts(&mut s, &copied), expected("⌀20.00 H8"));

    s.edit_drawing("test", |d| {
        d.dimensions.iter_mut().for_each(|dimension| Arc::make_mut(dimension).tolerance_from = None);
        Ok(())
    })
    .unwrap();
    let drawing = s.open_drawing.unwrap();
    let mut older = reopened(&mut s, drawing, "older-drawing.solidcraft");
    assert_eq!(shown(&mut older, &drawn), ["80.00", "⌀20.00", "50.00", "40.00"].map(|t| (t.to_string(), false)));
    run(&mut older, "drawing.dimension.edit", json!({"dimension": drawn[1], "set": {"tolerance": {"fit": "G6"}}}));
    assert_eq!(said(&mut older, &drawn[1]), ("⌀20.00 G6".into(), String::new()));
}

/// A tolerance is its sketch dimension's alone. Once the sketch has lost that dimension, or the one on
/// the sheet reads another value or is attached to something else, it isn't shown, and why is said;
/// the sheet's then takes one of its own.
#[test]
fn a_tolerance_isnt_shown_on_what_its_sketch_dimension_doesnt_measure() {
    let (mut s, [_, bore, ..], [width, hole, ..]) = toleranced_plate();
    in_the_model(&mut s, "sketch.delete", json!({"sketch": "Plate", "entities": [bore]}));
    let (text, warned) = said(&mut s, &hole);
    assert_eq!(text, "⌀20.00");
    assert!(warned.contains(&bore) && warned.contains("no longer in the design"), "{warned}");
    in_the_model(&mut s, "edit.undo", json!({}));
    assert_eq!(said(&mut s, &hole), ("⌀20.00 H7".into(), String::new()));

    run(&mut s, "drawing.dimension.edit", json!({"dimension": hole, "set": {"diameter": false}}));
    let (text, warned) = said(&mut s, &hole);
    assert_eq!(text, "R10.00", "H7 is the diameter's");
    assert!(warned.contains("no longer reads the value"), "{warned}");
    run(&mut s, "drawing.dimension.edit", json!({"dimension": hole, "set": {"tolerance": {"plus": 0.1, "minus": 0.1}}}));
    assert_eq!(said(&mut s, &hole).0, "R10.00 ±0.10");

    let onto = json!({"dimension": width, "slot": "edge", "pick": {"edge": [40, 50, 12]}});
    let attached = run(&mut s, "drawing.dimension.attach", onto);
    assert_eq!(attached["text"], json!("80.00"), "the far side reads the same, but isn't the side the sketch dimensions");
    assert!(attached["warnings"].to_string().contains("no longer shows the tolerance"), "{attached}");
}

/// The plate's ⌀20 H7 hole loses its rim to a round. Repaired to either rim it has now, the one the round
/// left or the one on top, the dimension measures the same hole and still shows H7. On another ⌀20 hole
/// of the plate, or one on the same axis in a lid above, it reads ⌀20 too, but H7 isn't that hole's: the
/// repair says it no longer shows it, and undone, the dimension follows the sketch's again.
#[test]
fn a_repair_onto_another_hole_of_the_size_leaves_the_sketchs_tolerance() {
    let (mut s, _, [_, hole, ..]) = toleranced_plate();
    with_the_model(&mut s, |s| {
        run(s, "solid.fillet", json!({"body": "Plate", "radius": 1, "edges": [[46, 33, 0]]}));
        let bore = |at: [i32; 3], body: &str| json!({"position": at, "direction": [0, 0, -1], "diameter": 20, "targets": [body]});
        run(s, "solid.hole", bore([65, 25, 12], "Plate"));
        run(s, "solid.box", json!({"length": 80, "width": 50, "height": 10, "corner": [0, 0, 20], "body_name": "Lid", "operation": "new"}));
        run(s, "solid.hole", bore([40, 25, 30], "Lid"));
    });
    let inspect = |s: &mut Session| run(s, "drawing.dimension.inspect", json!({"dimension": hole}));
    let lost = inspect(&mut s);
    assert_eq!(lost["status"], "lost", "{lost}");
    let follows = lost["record"]["tolerance_from"].clone();
    assert!(follows.is_object(), "{lost}");
    for (rim, same_hole) in [([46, 33, 1], true), ([46, 33, 12], true), ([71, 33, 12], false), ([46, 33, 30], false)] {
        let steps = s.undo.len();
        let repaired = run(&mut s, "drawing.dimension.repair", json!({"dimension": hole, "slot": "edge", "pick": {"edge": rim}}));
        assert_eq!((&repaired["status"], s.undo.len()), (&json!("ok"), steps + 1), "{rim:?}: {repaired}");
        let text = diameter_sign(repaired["text"].as_str().unwrap());
        assert_eq!(text, if same_hole { "⌀20.00 H7" } else { "⌀20.00" }, "{rim:?}: {repaired}");
        assert_eq!(repaired["record"].get("tolerance_from"), same_hole.then_some(&follows), "{rim:?}: {repaired}");
        assert_eq!(repaired["warnings"].to_string().contains("no longer shows the tolerance"), !same_hole, "{rim:?}: {repaired}");
        run(&mut s, "edit.undo", json!({}));
        let undone = inspect(&mut s);
        assert_eq!((&undone["status"], &undone["record"]), (&lost["status"], &lost["record"]), "{rim:?}: undone, it follows the sketch's again");
    }
}

/// The plate extruded anew from its sketch is another feature's body, so every dimension is lost. Each
/// reference repaired to where the sketch's dimension measures still follows that one: a side, the hole,
/// a corner and the hole's centre. The far side reads the same 80, but isn't the side the sketch dimensions.
#[test]
fn a_repair_to_what_the_sketch_dimensions_keeps_its_tolerance() {
    let (mut s, _, drawn) = toleranced_plate();
    let extrude = s.doc.features.iter().find(|f| matches!(f.kind, FeatureKind::Extrude { .. })).unwrap().id;
    with_the_model(&mut s, |s| {
        run(s, "timeline.delete", json!({"feature": extrude}));
        run(s, "solid.extrude", json!({"sketch": "Plate", "distance": 12, "body_name": "Plate"}));
    });
    let repair = |s: &mut Session, dimension: &Value, slot: &str, pick: Value| {
        let reply = run(s, "drawing.dimension.repair", json!({"dimension": dimension, "slot": slot, "pick": pick}));
        let left = reply["warnings"].to_string().contains("no longer shows the tolerance");
        assert_eq!(reply["record"].get("tolerance_from").is_none(), left, "{reply}");
        (reply["text"].as_str().map(diameter_sign), left)
    };
    let [width, hole, height, across] = &drawn;
    assert_eq!(repair(&mut s, width, "edge", json!({"edge": [40, 50, 0]})), (Some("80.00".into()), true));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(repair(&mut s, width, "edge", json!({"edge": [40, 0, 0]})), (Some("80.00 ±0.10".into()), false));
    assert_eq!(repair(&mut s, hole, "edge", json!({"edge": [46, 33, 0]})), (Some("⌀20.00 H7".into()), false));
    assert_eq!(repair(&mut s, height, "edge", json!({"edge": [80, 25, 0]})), (Some("50.00".into()), false));
    let centre_first =
        run(&mut s, "drawing.dimension.inspect", json!({"dimension": across}))["record"]["kind"]["linear"]["a"]["centre"] == json!(true);
    let [corner, centre] = if centre_first { ["b", "a"] } else { ["a", "b"] };
    assert_eq!(repair(&mut s, across, corner, json!({"corner": [0, 0, 0]})), (None, false), "its other end is still lost");
    assert_eq!(repair(&mut s, across, centre, json!({"corner": {"centre": [46, 33, 0]}})), (Some("40.00".into()), false));
}

/// Another direction measures another size, even where it reads the same: the 60 across a square
/// plate from corner to corner is 60 up it too, and the sketch's tolerance is only of the one across.
/// The edit says it no longer shows it, and may give the dimension one of its own at once.
#[test]
fn a_dimension_turned_another_way_leaves_the_sketchs_tolerance() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Square"}));
    let outline = json!({"points": [[0, 0], [60, 0], [60, 60], [0, 60]], "closed": true, "infer": false});
    let points = run(&mut s, "sketch.line", outline)["created"]["points"].clone();
    let across = json!({"entities": [points[0], points[2]], "type": "horizontal", "value": 60, "tolerance": {"plus": 0.1, "minus": 0.1}});
    run(&mut s, "sketch.dimension", across);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Square", "distance": 10}));
    let top = view(&mut s, json!("top"), [150.0, 150.0]);
    let drawn = brought(&mut s, &top, json!({"sketch": "Square"}))["added"][0]["dimension"].clone();
    assert_eq!(said(&mut s, &drawn), ("60.00 ±0.10".into(), String::new()));

    let edit = |s: &mut Session, set: Value| run(s, "drawing.dimension.edit", json!({"dimension": drawn, "set": set}));
    let same = edit(&mut s, json!({"direction": "horizontal", "decimals": 1}));
    assert_eq!((&same["changed"], same.get("warnings")), (&json!(["decimals"]), None));
    assert_eq!(said(&mut s, &drawn).0, "60.0 ±0.1");
    let turned = edit(&mut s, json!({"direction": "vertical"}));
    assert_eq!(turned["changed"], json!(["direction"]));
    assert!(turned["warnings"].to_string().contains("no longer shows the tolerance"), "{turned}");
    assert_eq!(said(&mut s, &drawn), ("60.0".into(), String::new()));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(said(&mut s, &drawn).0, "60.0 ±0.1");
    edit(&mut s, json!({"direction": "vertical", "tolerance": {"plus": 0.2, "minus": 0.2}}));
    assert_eq!(said(&mut s, &drawn), ("60.0 ±0.2".into(), String::new()));
}

/// The sheet reads the 30° between a wedge's lines where the sketch has it as -30° or as 210°. The
/// tolerance allows the same angles there: +1°/-2° of -30° is +2°/-1° of 30°, and within 211° and 209°
/// is within 31° and 29°.
#[test]
fn a_sketch_angles_tolerance_is_told_beside_the_angle_the_sheet_reads() {
    for (value, tolerance, text) in [
        ("30 deg", json!({"plus": 1, "minus": 2}), "30.00° +1.00°/−2.00°"),
        ("-30 deg", json!({"plus": 1, "minus": 2}), "30.00° +2.00°/−1.00°"),
        ("-30 deg", json!({"upper": -29, "lower": -32}), "32.00°/29.00°"),
        ("210 deg", json!({"plus": 1, "minus": 2}), "30.00° +1.00°/−2.00°"),
        ("210 deg", json!({"upper": 211, "lower": 209}), "31.00°/29.00°"),
    ] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Wedge"}));
        let outline = json!({"points": [[0, 0], [60, 0], [60, 34.64101615137754]], "closed": true, "infer": false, "ids": ["base", "rise", "slope"]});
        run(&mut s, "sketch.line", outline);
        run(&mut s, "sketch.dimension", json!({"entities": ["base", "slope"], "type": "angle", "value": value, "tolerance": tolerance}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Wedge", "distance": 10}));
        let top = view(&mut s, json!("top"), [150.0, 150.0]);
        let reply = brought(&mut s, &top, json!({"sketch": "Wedge"}));
        assert_eq!(said(&mut s, &reply["added"][0]["dimension"]), (text.into(), String::new()), "{value} {tolerance}");
    }
}

/// A suppressed sketch says nothing about the model as it is, so its tolerance isn't followed, and why
/// is said, until it is back.
#[test]
fn a_suppressed_sketchs_tolerance_isnt_followed() {
    let (mut s, [_, bore, ..], [_, hole, ..]) = toleranced_plate();
    let inspect = |s: &mut Session| run(s, "drawing.dimension.inspect", json!({"dimension": hole}));
    assert_eq!(inspect(&mut s)["followed"], json!({"tolerance": {"fit": "H7"}, "role": "normal"}));
    let sketch = s.doc.find_feature("Plate").unwrap().id;
    in_the_model(&mut s, "timeline.suppress", json!({"feature": sketch, "suppressed": true}));
    let without = inspect(&mut s);
    assert_eq!(without.get("followed"), None, "{without}");
    let warned = without["warnings"].to_string();
    assert!(warned.contains(&bore) && warned.contains("isn't in the model now"), "{warned}");
    in_the_model(&mut s, "timeline.suppress", json!({"feature": sketch, "suppressed": false}));
    assert_eq!(said(&mut s, &hole), ("⌀20.00 H7".into(), String::new()));
}

/// The dimensions `reply` added, in its order.
fn drawn_by(reply: &Value) -> Vec<Value> {
    reply["added"].as_array().unwrap().iter().map(|a| a["dimension"].clone()).collect()
}

/// A lid of its own, a box of the plate's 80 x 50 and 10 high at `z`, with a ⌀20 hole on the axis of the
/// plate's.
fn add_lid(s: &mut Session, z: i32) {
    run(s, "solid.box", json!({"length": 80, "width": 50, "height": 10, "corner": [0, 0, z], "body_name": "Lid", "operation": "new"}));
    run(s, "solid.hole", json!({"position": [40, 25, z + 10], "direction": [0, 0, -1], "diameter": 20, "targets": ["Lid"]}));
}

/// A tolerance is only of what its sketch made, never of what reads the same. With the plate's extrude
/// suppressed, the lid's hole is the only ⌀20 on the axis of the sketch's; where the lid lies on the
/// sketch's plane, its sides and its corner are where the sketch's are too. Each comes in, as it did
/// without tolerances, but with none and no box, and one that names the sketch's all the same (a drawing
/// saved so) says why it doesn't show it. With the extrude back, a new drawing takes the plate's with theirs.
#[test]
fn another_features_geometry_of_the_same_size_shows_no_tolerance_of_the_sketch() {
    for (z, texts) in [(20, vec!["⌀20.00"]), (0, vec!["80.00", "⌀20.00", "50.00", "40.00"])] {
        let (mut s, [_, bore, ..], _) = toleranced_plate();
        let extrude = s.doc.features.iter().find(|f| matches!(f.kind, FeatureKind::Extrude { .. })).unwrap().id;
        run(&mut s, "drawing.close", json!({}));
        run(&mut s, "timeline.suppress", json!({"feature": extrude, "suppressed": true}));
        add_lid(&mut s, z);
        let top = view(&mut s, json!("top"), [150.0, 150.0]);
        let reply = brought(&mut s, &top, json!({"sketch": "Plate"}));
        let drawn = drawn_by(&reply);
        assert_eq!(drawn.len(), texts.len(), "at {z}: {reply}");
        for (dimension, text) in drawn.iter().zip(&texts) {
            let [(shows, boxed)] = shown(&mut s, std::array::from_ref(dimension));
            assert_eq!((shows.as_str(), boxed), (*text, false), "at {z}: {reply}");
            assert_eq!(said(&mut s, dimension).1, "", "at {z}: {text}");
            let record = run(&mut s, "drawing.dimension.inspect", json!({"dimension": dimension}))["record"].clone();
            assert!(record["from_model"].is_object() && record.get("tolerance_from").is_none(), "at {z}: {record}");
        }

        s.edit_drawing("test", |d| {
            for dimension in d.dimensions.iter_mut().map(Arc::make_mut) {
                dimension.tolerance_from = dimension.from_model.clone();
            }
            Ok(())
        })
        .unwrap();
        let hole = &drawn[texts.iter().position(|text| *text == "⌀20.00").unwrap()];
        let (text, warned) = said(&mut s, hole);
        assert_eq!(text, "⌀20.00", "at {z}");
        assert!(warned.contains("doesn't measure what") && warned.contains(&bore), "at {z}: {warned}");

        if z == 20 {
            run(&mut s, "drawing.close", json!({}));
            run(&mut s, "timeline.suppress", json!({"feature": extrude, "suppressed": false}));
            let top = view(&mut s, json!("top"), [150.0, 150.0]);
            let reply = brought(&mut s, &top, json!({"sketch": "Plate"}));
            let drawn: [Value; 4] = drawn_by(&reply).try_into().unwrap();
            let with_theirs = [("80.00 ±0.10", false), ("⌀20.00 H7", false), ("50.00", true), ("40.00", false)];
            assert_eq!(shown(&mut s, &drawn), with_theirs.map(|(t, b)| (t.to_string(), b)));
        }
    }
}

/// The sketch's own hole shows its fit from any body the sketch makes, and before a nearer one: with the
/// plate's extrude suppressed, a cover extruded from the same sketch 20 above its plane has the ⌀20 H7
/// hole, and the lid that lies on the plane one of the size on the same axis.
#[test]
fn a_hole_of_the_sketchs_own_comes_before_a_nearer_one_of_another_feature() {
    let (mut s, _, _) = toleranced_plate();
    let extrude = s.doc.features.iter().find(|f| matches!(f.kind, FeatureKind::Extrude { .. })).unwrap().id;
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "timeline.suppress", json!({"feature": extrude, "suppressed": true}));
    run(&mut s, "solid.extrude", json!({"sketch": "Plate", "distance": 12, "start_offset": 20, "operation": "new", "body_name": "Cover"}));
    for lid in [false, true] {
        if lid {
            run(&mut s, "drawing.close", json!({}));
            add_lid(&mut s, 0);
        }
        let top = view(&mut s, json!("top"), [150.0, 150.0]);
        let reply = brought(&mut s, &top, json!({"sketch": "Plate"}));
        let texts: Vec<String> = drawn_by(&reply).iter().map(|d| said(&mut s, d).0).collect();
        let want = if lid { vec!["80.00", "⌀20.00 H7", "50.00", "40.00"] } else { vec!["⌀20.00 H7"] };
        assert_eq!(texts, want, "with the lid: {lid}: {reply}");
        let hole = &drawn_by(&reply)[usize::from(lid)];
        let record = run(&mut s, "drawing.dimension.inspect", json!({"dimension": hole}))["record"].clone();
        assert_eq!(record["kind"]["radial"]["edge"]["body"], "Cover", "with the lid: {lid}: {record}");
    }
}

/// A sketch that only cuts a hole into an older box places it from its own origin, which is the box's
/// corner: that corner is the box's, but the hole is the sketch's, so the 40 ±0.05 between them shows, as
/// the hole's H7 does. Both still do in a new drawing once the hole's rim on the sketch's plane is rounded.
#[test]
fn a_hole_cut_into_an_older_body_keeps_the_tolerance_of_its_place() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 50, "height": 12, "corner": [0, 0, 0], "body_name": "Block", "operation": "new"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Hole"}));
    let hole = run(&mut s, "sketch.circle.center", json!({"center": [40, 25], "radius": 10}))["created"].clone();
    let fit = json!({"entities": [hole["curves"][0]], "type": "diameter", "value": 20, "tolerance": {"fit": "H7"}});
    run(&mut s, "sketch.dimension", fit);
    let place = json!({"entities": ["origin", hole["points"][0]], "type": "horizontal", "value": 40, "tolerance": {"plus": 0.05, "minus": 0.05}});
    run(&mut s, "sketch.dimension", place);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Hole", "distance": 12, "operation": "cut", "targets": ["Block"]}));
    for rounded in [false, true] {
        if rounded {
            run(&mut s, "drawing.close", json!({}));
            run(&mut s, "solid.fillet", json!({"body": "Block", "radius": 1, "edges": [[46, 33, 0]]}));
        }
        let top = view(&mut s, json!("top"), [150.0, 150.0]);
        let reply = brought(&mut s, &top, json!({"sketch": "Hole"}));
        let texts: Vec<(String, String)> = drawn_by(&reply).iter().map(|d| said(&mut s, d)).collect();
        assert_eq!(texts, ["⌀20.00 H7", "40.00 ±0.05"].map(|t| (t.to_string(), String::new())), "rounded: {rounded}: {reply}");
    }
}

/// A cone lofted between a ⌀30 and a ⌀20 circle, each with a fit, and made anew, so both dimensions are
/// lost. Each repaired onto its own circle, the very edge its sketch dimensions, keeps its fit, though a
/// cone has no cylinder for the two rims to share. Onto the other circle it doesn't.
#[test]
fn a_circle_of_a_cone_repaired_onto_itself_keeps_the_sketchs_tolerance() {
    let mut s = Session::default();
    for (name, z, radius, fit) in [("Low", 0, 15, "H7"), ("High", 20, 10, "H8")] {
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": z, "name": name}));
        let circle = run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": radius}))["created"]["curves"][0].clone();
        let dimension = json!({"entities": [circle], "type": "diameter", "value": 2 * radius, "tolerance": {"fit": fit}});
        run(&mut s, "sketch.dimension", dimension);
        run(&mut s, "sketch.finish", json!({}));
    }
    let cone = json!({"sections": [{"sketch": "Low"}, {"sketch": "High"}], "operation": "new", "body_name": "Cone"});
    run(&mut s, "solid.loft", cone.clone());
    let loft = s.doc.features.iter().find(|f| matches!(f.kind, FeatureKind::Loft { .. })).unwrap().id;
    let top = view(&mut s, json!("top"), [150.0, 150.0]);
    let reply = brought(&mut s, &top, json!({}));
    let [low, high]: [Value; 2] = drawn_by(&reply).try_into().unwrap();
    assert_eq!([&low, &high].map(|d| said(&mut s, d)), ["⌀30.00 H7", "⌀20.00 H8"].map(|t| (t.to_string(), String::new())), "{reply}");
    with_the_model(&mut s, |s| {
        run(s, "timeline.delete", json!({"feature": loft}));
        run(s, "solid.loft", cone);
    });
    // Points of the two circles off their quarter turns: 9² + 12² = 15² and 6² + 8² = 10².
    let (on_low, on_high) = (json!([9, 12, 0]), json!([6, 8, 20]));
    for (dimension, rim, text, own) in [
        (&low, &on_low, "⌀30.00 H7", true),
        (&high, &on_high, "⌀20.00 H8", true),
        (&low, &on_high, "⌀20.00", false),
        (&high, &on_low, "⌀30.00", false),
    ] {
        let lost = run(&mut s, "drawing.dimension.inspect", json!({"dimension": dimension}));
        assert_eq!(lost["status"], "lost", "{lost}");
        let repaired = run(&mut s, "drawing.dimension.repair", json!({"dimension": dimension, "slot": "edge", "pick": {"edge": rim}}));
        assert_eq!(repaired["text"].as_str().map(diameter_sign).as_deref(), Some(text), "{repaired}");
        assert_eq!(repaired["record"].get("tolerance_from").is_some(), own, "{repaired}");
        assert_eq!(repaired["warnings"].to_string().contains("no longer shows the tolerance"), !own, "{repaired}");
        run(&mut s, "edit.undo", json!({}));
    }
}
