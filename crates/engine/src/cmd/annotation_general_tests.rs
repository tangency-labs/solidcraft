//! The general tolerance of a component (#36553): what a dimension and a face take from it, on the model,
//! in the list, the query and the check, and on a sheet.

use solidcraft_derive::json;

use super::*;
use crate::drawing_scene::tests::in_the_model;
use crate::schema::tests::conforms;

thread_local! {
    /// The components whose dimensions were read on this thread, in the order they were.
    pub(super) static READ: std::cell::RefCell<Vec<u64>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn run(s: &mut Session, command: &str, params: Value) -> Value {
    s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"))
}

/// A general tolerance command's reply, held to its schema.
fn general(s: &mut Session, command: &str, params: Value) -> Value {
    let reply = run(s, command, params);
    let schema = if command == INSPECT { output_schema_for::<GeneralResult>() } else { output_schema_for::<GeneralChange>() };
    assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{command}: {reply}");
    reply
}

fn refused(s: &mut Session, command: &str, params: Value) -> String {
    let (doc, steps) = (s.doc.clone(), s.undo.len());
    let said = match s.execute(command, &params) {
        Ok(reply) => panic!("{command} should refuse {params}: {reply}"),
        Err(e) => e.to_string(),
    };
    assert_eq!((&s.doc, s.undo.len()), (&doc, steps), "a refusal changes nothing");
    said
}

/// The proposal's table: up to 6 ±0.1, up to 30 ±0.2, over 30 ±0.3, angles ±1°.
fn company_table() -> Value {
    json!({"unit": "mm", "ranges": [{"up_to": 6, "deviation": 0.1}, {"up_to": 30, "deviation": 0.2}, {"deviation": 0.3}], "angle_deg": 1})
}

/// A front annotation plane on the design.
fn front(s: &mut Session) -> u64 {
    run(s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap()
}

/// A new dimension on annotation plane `plane`: its constraint id.
fn dimension(s: &mut Session, plane: u64, entities: Value, kind: &str, tolerance: Option<f64>) -> String {
    let mut params = json!({"sketch": plane, "entities": entities, "type": kind, "text_at": [-20, 15]});
    if let Some(by) = tolerance {
        params["tolerance"] = json!({"plus": by, "minus": by});
    }
    run(s, "sketch.dimension", params);
    let on = s.doc.annotations.plane(plane).unwrap();
    on.sketch.constraints.iter().rev().find(|c| c.kind.is_dimension()).unwrap().id.clone()
}

/// The box corner at `at` of the body `Box`.
fn corner(at: [f64; 3]) -> Value {
    json!({"vertex": at, "body": "Box"})
}

/// What `annotation.list` says holds for dimension `id`, which `annotation.query` and inspect say too.
fn holds(s: &mut Session, id: &str) -> Value {
    let constraint = id.rsplit('/').next().unwrap();
    let list = run(s, "annotation.list", json!({"kind": "dimension"}));
    let schema = output_schema_for::<crate::schema::annotation::ListResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &list), "{list}");
    let on: u64 = id.split('/').nth(1).unwrap().parse().unwrap();
    let of = |item: &&Value| item["id"] == constraint && (item["plane"] == on || item["sketch"] == on);
    let listed = list["items"].as_array().unwrap().iter().find(of).unwrap_or_else(|| panic!("{id}: {list}"))["effective"].clone();
    let query = run(s, "annotation.query", json!({"include_general": true, "kind": "dimension"}));
    let schema = output_schema_for::<crate::schema::annotation_query::QueryResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &query), "{query}");
    // The query has an annotation plane's dimensions. An ordinary sketch's is in the list and inspect alone.
    let found = query["items"].as_array().unwrap().iter().find(|item| item["id"] == id).map(|item| &item["effective"]);
    let asked = s.doc.annotations.plane(on).map(|_| &listed);
    assert_eq!(found, asked, "the query says the same of {id}");
    let inspected = general(s, INSPECT, json!({}));
    let item = inspected["dimensions"].as_array().unwrap().iter().find(|item| item["id"] == id).unwrap_or_else(|| panic!("{id}: {inspected}"));
    assert_eq!(item["effective"], listed, "inspect says the same of {id}");
    listed
}

/// Where a tolerance is from, its ± and its limits.
fn values(effective: &Value) -> Value {
    json!([effective["from"], effective["deviation"], effective["lower"], effective["upper"]])
}

/// A box `size` x 20 x `size` whose length and height are the parameter `size`, 30 to begin with.
fn cube() -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "size", "expression": "30", "unit": "mm"}));
    run(&mut s, "solid.box", json!({"length": "size", "width": 20, "height": "size", "body_name": "Box"}));
    s
}

/// The proposal's first and second points: a 30 mm length shows ±0.2, and ±0.3 at 31 mm. One with its own
/// ±0.05 keeps that. Taking it off shows the general one, and undo shows its own again.
#[test]
fn a_length_takes_the_range_it_is_in_and_its_own_tolerance_goes_first() {
    let mut s = cube();
    let plane = front(&mut s);
    let height = dimension(&mut s, plane, json!([corner([0.0, 0.0, 0.0]), corner([0.0, 0.0, 30.0])]), "vertical", None);
    let length = dimension(&mut s, plane, json!([{"edge": [15, 0, 0], "body": "Box"}]), "horizontal", Some(0.05));
    let [height, own] = [height, length.clone()].map(|id| format!("dimension/{plane}/{id}"));
    let made = general(&mut s, SET, json!({"sizes": company_table(), "text": "company standard 4711"}));
    assert_eq!(made["covered"], json!({"general": 1, "own": 1, "needs_none": 0, "none": 0, "unchecked": 0}), "{made}");
    assert_eq!((&made["gains"]["count"], &made["gains"]["first"][0]["id"]), (&json!(1), &json!(height)), "{made}");
    let id = made["id"].as_str().unwrap().to_owned();

    assert_eq!(values(&holds(&mut s, &height)), json!(["general", 0.2, 29.8, 30.2]));
    let said = holds(&mut s, &height);
    assert_eq!((&said["id"], &said["reason"], &said["counts_as"]), (&json!(id), &json!("range"), &json!("sizes")), "{said}");
    assert!(said["why"].as_str().unwrap().contains("up to 30 mm"), "{said}");
    let said = holds(&mut s, &own);
    assert_eq!((values(&said), &said["id"]), (json!(["own", null, 29.95, 30.05]), &json!(own)), "{said}");

    // The length changes: nothing is saved but the rule, so nothing has to follow.
    let record = s.doc.annotations.general.clone();
    run(&mut s, "parameters.change", json!({"name": "size", "expression": "31"}));
    assert_eq!(values(&holds(&mut s, &height)), json!(["general", 0.3, 30.7, 31.3]));
    assert_eq!(values(&holds(&mut s, &own)), json!(["own", null, 30.95, 31.05]));
    assert_eq!(s.doc.annotations.general, record);
    run(&mut s, "edit.undo", json!({}));

    run(&mut s, "sketch.dimension_tolerance", json!({"sketch": plane, "dimension": length, "tolerance": null}));
    assert_eq!(values(&holds(&mut s, &own)), json!(["general", 0.2, 29.8, 30.2]));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(values(&holds(&mut s, &own)), json!(["own", null, 29.95, 30.05]));

    // Exact and auxiliary ones take none.
    for role in ["exact", "auxiliary"] {
        run(&mut s, "sketch.dimension_tolerance", json!({"sketch": plane, "dimension": length, "tolerance": null, "role": role}));
        assert_eq!(values(&holds(&mut s, &own)), json!([role, null, null, null]));
    }
}

/// The issue's second point: a width and the distance of a hole's centre from the side are both 30 mm. The
/// table is for sizes, so only the width takes it. Another range changes what the width takes and nothing
/// else.
#[test]
fn a_width_takes_the_size_rule_and_a_centre_distance_of_the_same_number_does_not() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"}));
    run(&mut s, "solid.cylinder", json!({"radius": 6, "height": 42, "base": [30, -1, 15], "axis": "Y", "operation": "cut", "targets": ["Box"]}));
    let plane = front(&mut s);
    let width = dimension(&mut s, plane, json!([corner([0.0, 0.0, 0.0]), corner([0.0, 0.0, 30.0])]), "vertical", None);
    let bore = dimension(&mut s, plane, json!([{"edge": [36, 0, 15], "body": "Box"}]), "diameter", Some(0.01));
    let sketch = &s.doc.annotations.planes[0].sketch;
    let centre = sketch.curves.iter().find_map(|c| match c.kind {
        solidcraft_sketch::CurveKind::Circle { c, .. } => sketch.points.get(c).map(|p| p.id.clone()),
        _ => None,
    });
    let location = dimension(&mut s, plane, json!([centre.unwrap(), corner([0.0, 0.0, 0.0])]), "horizontal", None);
    general(&mut s, SET, json!({"sizes": company_table()}));
    let [width, bore, location] = [width, bore, location].map(|id| format!("dimension/{plane}/{id}"));
    assert_eq!(values(&holds(&mut s, &width)), json!(["general", 0.2, 29.8, 30.2]));
    let said = holds(&mut s, &location);
    assert_eq!((values(&said), &said["reason"], &said["counts_as"]), (json!(["none", null, null, null]), &json!("not_chosen"), &json!("distances")));

    // The check says so, and of nothing else.
    let checked = run(&mut s, "annotation.check", json!({"coverage": true}));
    let schema = output_schema_for::<crate::schema::annotation::CheckResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &checked), "{checked}");
    assert_eq!(checked["counts"], json!([{"kind": "no_tolerance", "count": 1}]), "{checked}");
    assert_eq!(checked["findings"][0]["object"]["id"], location.rsplit('/').next().unwrap(), "{checked}");
    let asked = run(&mut s, "annotation.query", json!({"needs_attention": true}));
    assert_eq!((&asked["total"], &asked["items"][0]["id"]), (&json!(1), &json!(location)), "{asked}");

    let changed = general(&mut s, SET, json!({"sizes": {"ranges": [{"up_to": 20, "deviation": 0.1}, {"deviation": 0.5}], "angle_deg": 1}}));
    assert_eq!(changed["changed"], json!(["sizes"]), "{changed}");
    assert_eq!(values(&holds(&mut s, &width)), json!(["general", 0.5, 29.5, 30.5]));
    assert_eq!(values(&holds(&mut s, &bore)), json!(["own", null, 11.99, 12.01]));
    assert_eq!(holds(&mut s, &location)["from"], "none");

    // Distances only when they are chosen.
    let changed = general(&mut s, SET, json!({"applies_to": ["distances", "sizes"]}));
    assert_eq!((&changed["gains"]["count"], &changed["gains"]["first"][0]["id"]), (&json!(1), &json!(location)), "{changed}");
    assert_eq!(values(&holds(&mut s, &location)), json!(["general", 0.5, 29.5, 30.5]));
    assert_eq!(run(&mut s, "annotation.check", json!({}))["findings"], json!([]));
}

/// The comment of 25 December: ISO 2768:2026 and ISO 22081:2021 are not for distances, those of 1989 are. The
/// move to a newer one takes the tolerance from the distances, and the preview names them.
#[test]
fn a_newer_edition_takes_distances_out_and_the_preview_names_them() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"}));
    // A notch from the top right: its floor and the top face the same way, 10 apart.
    run(&mut s, "solid.box", json!({"corner": [60, -1, 20], "length": 21, "width": 42, "height": 11, "operation": "cut"}));
    let plane = front(&mut s);
    let height = dimension(&mut s, plane, json!([corner([0.0, 0.0, 0.0]), corner([0.0, 0.0, 30.0])]), "vertical", None);
    let step = dimension(&mut s, plane, json!([corner([0.0, 0.0, 30.0]), corner([80.0, 0.0, 20.0])]), "vertical", None);
    let [height, step] = [height, step].map(|id| format!("dimension/{plane}/{id}"));
    let old = json!({"standard": "iso2768_1_1989", "sizes": {"ranges": [{"deviation": 0.2}]}, "applies_to": ["sizes", "distances"]});
    general(&mut s, SET, old);
    assert_eq!(holds(&mut s, &step)["from"], "general");
    for newer in ["iso2768_2026", "iso22081_2021"] {
        let (doc, steps) = (s.doc.clone(), s.undo.len());
        let preview = general(&mut s, SET, json!({"standard": newer, "dry_run": true}));
        assert_eq!((&s.doc, s.undo.len()), (&doc, steps), "a preview changes nothing");
        assert_eq!(preview["changed"], json!(["standard", "applies_to"]), "{preview}");
        assert_eq!((&preview["loses"]["count"], &preview["loses"]["first"][0]["id"]), (&json!(1), &json!(step)), "{preview}");
        assert!(preview["notes"][0].as_str().unwrap().contains("distances"), "{preview}");
        let said = refused(&mut s, SET, json!({"standard": newer, "applies_to": ["distances"]}));
        assert!(said.contains("distances"), "{said}");
    }
    general(&mut s, SET, json!({"standard": "iso2768_2026"}));
    assert_eq!(holds(&mut s, &height)["from"], "general");
    let said = holds(&mut s, &step);
    assert!(said["reason"] == "not_chosen" && said["why"].as_str().unwrap().contains("ISO 2768:2026"), "{said}");
    assert!(refused(&mut s, SET, json!({"applies_to": ["sizes", "distances"]})).contains("ISO 2768:2026"));
}

/// The third point for a table in inches: a length of 1 in is still in the range up to 1 in, whether the
/// design is in inches or in millimetres, and a table in millimetres serves a design in inches.
#[test]
fn a_length_at_the_end_of_a_range_is_in_it_in_every_unit() {
    let inches = json!({"unit": "in", "ranges": [{"up_to": 1, "deviation": 0.005}, {"up_to": 2, "deviation": 0.01}]});
    let metric = json!({"unit": "mm", "ranges": [{"up_to": 25.4, "deviation": 0.1}, {"deviation": 0.2}]});
    // (design units, table, side of the box in mm, reason, ±)
    let rows = [
        ("in", &inches, 25.4, "range", json!(0.127)),
        ("mm", &inches, 25.4, "range", json!(0.127)),
        ("mm", &inches, 25.5, "range", json!(0.254)),
        ("mm", &inches, 60.0, "no_range", json!(null)),
        ("in", &metric, 25.4, "range", json!(0.1)),
        ("in", &metric, 25.5, "range", json!(0.2)),
    ];
    for (units, table, side, reason, by) in rows {
        let row = format!("{units}, {table}, {side} mm");
        let mut s = Session::default();
        run(&mut s, "document.units", json!({"units": units}));
        run(&mut s, "solid.box", json!({"length": "80 mm", "width": "40 mm", "height": format!("{side} mm"), "body_name": "Box"}));
        let plane = front(&mut s);
        let height = dimension(&mut s, plane, json!([corner([0.0, 0.0, 0.0]), corner([0.0, 0.0, side])]), "vertical", None);
        general(&mut s, SET, json!({"sizes": table}));
        let said = holds(&mut s, &format!("dimension/{plane}/{height}"));
        assert_eq!((&said["reason"], &said["deviation"]), (&json!(reason), &by), "{row}: {said}");
    }
}

/// A block with datums A, B and C on its bottom, left side and back, a hole through it with a surface profile
/// of its own, and its top parallel to A: seven faces and the hole's wall.
fn block() -> (Session, u64) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"}));
    run(&mut s, "solid.cylinder", json!({"radius": 6, "height": 42, "base": [40, -1, 15], "axis": "Y", "operation": "cut", "targets": ["Box"]}));
    let plane = front(&mut s);
    for at in [[60, 20, 0], [0, 20, 15], [60, 40, 25]] {
        run(&mut s, "annotation.datum.add", json!({"plane": plane, "controls": {"face": at}, "at": [0, -10]}));
    }
    for (at, characteristic, tolerance_mm) in [([46, 20, 15], "surface_profile", 0.1), ([60, 20, 30], "parallelism", 0.05)] {
        let frame = json!({"plane": plane, "controls": {"face": at}, "at": [90, 10], "characteristic": characteristic, "tolerance_mm": tolerance_mm,
                           "datums": [{"letters": "A"}]});
        run(&mut s, "annotation.frame.add", frame);
    }
    (s, plane)
}

/// The issue's first point: a face takes the general profile, the one with its own profile says that, and a
/// tolerance of another kind stays beside it. A missing datum names the general tolerance and the faces.
#[test]
fn a_face_takes_the_general_profile_unless_it_has_one_or_is_left_out() {
    let (mut s, plane) = block();
    let faces = s.model.state().body("Box").unwrap().body.face_count();
    let [a, b, c, bore, top] = [1, 2, 3, 4, 5].map(|n| plane + n);
    let surface = json!({"tolerance_mm": 0.3, "datums": [{"letters": "A"}, {"letters": "B"}, {"letters": "C"}], "except": [[80, 20, 15]]});
    let made = general(&mut s, SET, json!({"surface": surface}));
    // All but the hole's wall and the right side.
    assert_eq!(made["faces"], faces - 2, "{made}");
    let id = made["id"].clone();
    let ask = |s: &mut Session, on: Value| {
        let reply = run(s, "annotation.query", json!({"on": on, "include_general": true}));
        let schema = output_schema_for::<crate::schema::annotation_query::QueryResult>();
        assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{reply}");
        reply
    };

    let front_face = ask(&mut s, json!({"face": [10, 0, 10]}));
    let said = &front_face["general"][0];
    assert_eq!((&said["from"], &said["reason"], &said["id"]), (&json!("general"), &json!("surface"), &id), "{front_face}");
    assert_eq!((&said["characteristic"], &said["tolerance_mm"]), (&json!("surface_profile"), &json!(0.3)), "{said}");
    let letters: Vec<&str> = said["datums"].as_array().unwrap().iter().map(|d| d["letters"].as_str().unwrap()).collect();
    assert_eq!(letters, ["A", "B", "C"], "{said}");
    // Its datums come with it, and say what brought them.
    let items: Vec<(&Value, &Value)> = front_face["items"].as_array().unwrap().iter().map(|i| (&i["id"], &i["through"])).collect();
    let [ids_a, ids_b, ids_c] = [a, b, c].map(|datum| json!(format!("datum/{datum}")));
    let by = json!([id]);
    assert_eq!(items, [(&ids_a, &by), (&ids_b, &by), (&ids_c, &by)], "{front_face}");
    // Without asking for it the reply is as it was.
    let plain = run(&mut s, "annotation.query", json!({"on": {"face": [10, 0, 10]}}));
    assert!(plain.get("general").is_none() && plain["total"] == 0, "{plain}");

    let wall = ask(&mut s, json!({"face": [46, 20, 15]}))["general"][0].clone();
    let own = json!(format!("frame/{bore}"));
    assert_eq!((&wall["from"], &wall["id"], &wall["replaced_by"]), (&json!("own"), &own, &json!([own])), "{wall}");
    assert!(wall.get("tolerance_mm").is_none(), "{wall}");
    let beside = ask(&mut s, json!({"face": [60, 20, 30]}))["general"][0].clone();
    assert_eq!((&beside["from"], &beside["beside"]), (&json!("general"), &json!([format!("frame/{top}")])), "{beside}");
    let side = ask(&mut s, json!({"face": [80, 20, 15]}))["general"][0].clone();
    assert_eq!((&side["from"], &side["reason"]), (&json!("left_out"), &json!("left_out")), "{side}");
    let bottom = ask(&mut s, json!({"face": [60, 20, 0]}))["general"][0].clone();
    assert!(bottom["from"] == "general" && bottom["unchecked"][0].as_str().unwrap().contains("datum feature A"), "{bottom}");
    // With no face it says how many it is for.
    let all = run(&mut s, "annotation.query", json!({"include_general": true}));
    assert_eq!((&all["general"][0]["faces"], &all["general"][0]["from"]), (&json!(faces - 2), &json!("general")), "{all}");

    let gone = run(&mut s, "annotation.datum.delete", json!({"datum": c}));
    assert_eq!(gone["needs_attention"], json!([s.doc.annotations.general[0].id]), "{gone}");
    let checked = run(&mut s, "annotation.check", json!({"coverage": true}));
    let finding = &checked["findings"][0];
    assert_eq!((&finding["kind"], &finding["object"]["kind"], finding.get("plane")), (&json!("missing_datum"), &json!("general"), None), "{checked}");
    assert_eq!(finding["affects"]["count"], faces - 2, "{checked}");
    assert!(finding["affects"]["first"][0]["name"].is_string() && finding["why"].as_str().unwrap().contains('C'), "{checked}");
    let missing = ask(&mut s, json!({"face": [10, 0, 10]}))["general"][0].clone();
    assert!(missing["attention"][0].as_str().unwrap().contains('C'), "{missing}");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(run(&mut s, "annotation.check", json!({}))["findings"], json!([]));
}

/// Two profiles of its own on a face to the same datums, with other values, contradict each other. So do two
/// tolerances of one diameter, and a diameter without one beside one that has.
#[test]
fn tolerances_that_say_different_things_of_one_feature_are_named() {
    let (mut s, plane) = block();
    let second = json!({"plane": plane, "controls": {"face": [46, 20, 15]}, "at": [90, 30], "characteristic": "surface_profile", "tolerance_mm": 0.2,
                        "datums": [{"letters": "A"}]});
    run(&mut s, "annotation.frame.add", second);
    let wall = run(&mut s, "annotation.query", json!({"on": {"face": [46, 20, 15]}, "include_general": true}))["general"][0].clone();
    assert!(wall["from"] == "own" && wall["conflicts"].as_array().unwrap().len() == 1, "{wall}");

    let front = dimension(&mut s, plane, json!([{"edge": [46, 0, 15], "body": "Box"}]), "diameter", Some(0.05));
    let back = dimension(&mut s, plane, json!([{"edge": [46, 40, 15], "body": "Box"}]), "diameter", None);
    general(&mut s, SET, json!({"sizes": company_table()}));
    let [front, back] = [front, back].map(|id| format!("dimension/{plane}/{id}"));
    let said = holds(&mut s, &back);
    assert!(said["from"] == "general" && said["conflicts"][0].as_str().unwrap().contains(&front), "{said}");
    assert!(holds(&mut s, &front).get("conflicts").is_none(), "the one with the tolerance is contradicted by none");
    let checked = run(&mut s, "annotation.check", json!({"coverage": true}));
    assert_eq!(checked["counts"], json!([{"kind": "tolerance_conflict", "count": 1}]), "{checked}");
}

/// Two dimensions of one hole agree when they allow the same: ±0.2 of its own beside the general ±0.2, and a
/// radius ±0.1 beside a diameter ±0.2, on a sheet too. A radius ±0.2 allows twice what the diameter does.
#[test]
fn two_dimensions_of_one_hole_that_allow_the_same_do_not_contradict() {
    let (mut s, plane) = block();
    general(&mut s, SET, json!({"sizes": company_table()}));
    let rim = |y: i32| json!([{"edge": [46, y, 15], "body": "Box"}]);
    let front = format!("dimension/{plane}/{}", dimension(&mut s, plane, rim(0), "diameter", Some(0.2)));
    let back = dimension(&mut s, plane, rim(40), "diameter", None);
    let said = holds(&mut s, &format!("dimension/{plane}/{back}"));
    assert_eq!((&said["from"], &said["deviation"], said.get("conflicts")), (&json!("general"), &json!(0.2), None), "{said}");

    let back = dimension(&mut s, plane, rim(40), "radius", Some(0.1));
    let radius = format!("dimension/{plane}/{back}");
    for id in [&front, &radius] {
        let said = holds(&mut s, id);
        assert!(said["from"] == "own" && said.get("conflicts").is_none(), "{id}: {said}");
    }
    run(&mut s, "drawing.create", json!({}));
    let view = json!({"sheet": "Sheet 1", "view": "front", "scale": "1:1", "position_mm": [150, 150]});
    let view = run(&mut s, "drawing.view.base", view)["view"].clone();
    let drawn = run(&mut s, "drawing.dimension.add", json!({"view": view, "kind": {"radial": {"edge": [46, 0, 15], "diameter": false}}}));
    let said = run(&mut s, "drawing.dimension.inspect", json!({"dimension": drawn["dimension"]}))["effective"].clone();
    assert_eq!((&said["from"], &said["deviation"], said.get("conflicts")), (&json!("general"), &json!(0.1), None), "{said}");

    let wider = json!({"sketch": plane, "dimension": back, "tolerance": {"plus": 0.2, "minus": 0.2}});
    in_the_model(&mut s, "sketch.dimension_tolerance", wider);
    let said = holds(&mut s, &radius);
    assert!(said["conflicts"].to_string().contains(&format!("{front} ")), "{said}");
}

/// Each profile of a face is held against those to the same datums in the same order, the first or not.
#[test]
fn surface_profiles_are_held_against_those_to_the_same_datums() {
    let (mut s, plane) = block();
    let mut add = |tolerance_mm: f64, datums: &[&str]| {
        let datums: Vec<Value> = datums.iter().map(|letters| json!({"letters": letters})).collect();
        let frame = json!({"plane": plane, "controls": {"face": [46, 20, 15]}, "at": [90, 30], "characteristic": "surface_profile",
                           "tolerance_mm": tolerance_mm, "datums": datums});
        format!("frame/{}", run(&mut s, "annotation.frame.add", frame)["id"])
    };
    let [second, _, fourth] = [(0.2, &["A", "B"][..]), (0.25, &["B", "A"]), (0.3, &["A", "B"])].map(|(by, datums)| add(by, datums));
    let wall = run(&mut s, "annotation.query", json!({"on": {"face": [46, 20, 15]}, "include_general": true}))["general"][0].clone();
    let conflicts = wall["conflicts"].as_array().cloned().unwrap_or_default();
    assert!(conflicts.len() == 1 && [second, fourth].iter().all(|id| conflicts[0].as_str().unwrap().contains(id)), "{wall}");
}

/// A surface profile that an assembly gives one placement of a part is for that placement: the part's general one
/// stays, and the reply names the frame and says why.
#[test]
fn a_profile_on_one_placement_says_why_the_parts_general_profile_stays() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name": "Plate", "grounded": true}))["component"].clone();
    run(&mut s, "solid.box", json!({"length": 30, "width": 20, "height": 10, "body_name": "Plate"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let second = run(&mut s, "occurrence.copy", json!({"component": part, "translate": [50, 0, 0]}))["occurrence"].clone();
    general(&mut s, SET, json!({"component": part, "surface": {"tolerance_mm": 0.3}}));
    let plane = front(&mut s);
    let top = json!({"point": [60, 10, 10], "path": [second]});
    let frame = json!({"plane": plane, "controls": {"face": top}, "at": [90, 30], "characteristic": "surface_profile", "tolerance_mm": 0.1});
    let frame = format!("frame/{}", run(&mut s, "annotation.frame.add", frame)["id"]);
    let said = run(&mut s, "annotation.query", json!({"on": {"face": top}, "include_general": true}))["general"][0].clone();
    assert_eq!((&said["from"], &said["on_one_placement"]), (&json!("general"), &json!([frame])), "{said}");
    let why = said["why"].as_str().unwrap();
    assert!(why.contains(&frame) && why.contains(&format!("a plane of component {part}")), "{said}");
}

/// A face left out that the model doesn't have while its feature is suppressed, and one that was cut in two since,
/// stay on the list when they are given by the names they were saved with.
#[test]
fn a_face_left_out_stays_on_the_list_by_the_names_it_was_saved_with() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"}));
    let boss = json!({"radius": 5, "height": 10, "base": [40, 20, 30], "axis": "Z", "operation": "join", "targets": ["Box"]});
    let boss = run(&mut s, "solid.cylinder", boss)["feature"].clone();
    general(&mut s, SET, json!({"surface": {"tolerance_mm": 0.3, "except": [[45, 20, 35], [0, 20, 15]]}}));
    let except = |s: &Session| s.doc.annotations.general[0].surface.as_ref().unwrap().except.clone();
    let saved = except(&s);
    let names: Vec<Value> = saved.iter().map(|face| json!({"body": face.body, "name": face.name})).collect();
    run(&mut s, "timeline.suppress", json!({"features": [boss], "suppressed": true}));
    run(&mut s, "solid.box", json!({"corner": [-1, 15, -1], "length": 5, "width": 10, "height": 40, "operation": "cut", "targets": ["Box"]}));
    let changed = general(&mut s, SET, json!({"surface": {"tolerance_mm": 0.2, "except": names}}));
    assert_eq!((&changed["changed"], except(&s)), (&json!(["surface"]), saved), "{changed}");
    run(&mut s, "timeline.suppress", json!({"features": [boss], "suppressed": false}));
    for at in [[45, 20, 35], [0, 5, 15], [0, 35, 15]] {
        let said = run(&mut s, "annotation.query", json!({"on": {"face": at}, "include_general": true}))["general"][0].clone();
        assert_eq!(said["from"], "left_out", "{at:?}: {said}");
    }
    let refused = refused(&mut s, SET, json!({"surface": {"tolerance_mm": 0.2, "except": [{"body": "Box", "name": "another"}]}}));
    assert!(refused.contains("`another`"), "{refused}");
}

/// What is wrong on one component's planes is told from that component's dimensions, and no other's are read for it.
#[test]
fn a_query_of_one_component_reads_no_others_dimensions() {
    let mut s = cube();
    let plane = front(&mut s);
    dimension(&mut s, plane, json!([corner([0.0, 0.0, 0.0]), corner([0.0, 0.0, 30.0])]), "vertical", None);
    let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": true}))["component"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"corner": [100, 0, 0], "length": 10, "width": 20, "height": 30, "body_name": "Part"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let plane = run(&mut s, "annotation.plane.add", json!({"component": part, "on": {"view": "front"}}))["plane"].as_u64().unwrap();
    let ends = json!([{"vertex": [100, 0, 0], "body": "Part"}, {"vertex": [100, 0, 30], "body": "Part"}]);
    dimension(&mut s, plane, ends, "vertical", None);
    for component in [0, part] {
        general(&mut s, SET, json!({"component": component, "sizes": {"ranges": [{"up_to": 6, "deviation": 0.1}]}}));
    }
    READ.take();
    let reply = run(&mut s, "annotation.query", json!({"component": part, "needs_attention": true}));
    assert!(reply["total"] == 1 && reply["items"][0]["findings"][0]["kind"] == "no_tolerance", "{reply}");
    assert_eq!(READ.take(), [part]);
}

/// What `drawing.dimension.inspect` says holds for a new dimension `kind` in `view`.
fn drawn(s: &mut Session, view: &Value, kind: Value) -> Value {
    let dimension = run(s, "drawing.dimension.add", json!({"view": view, "kind": kind}))["dimension"].clone();
    run(s, "drawing.dimension.inspect", json!({"dimension": dimension}))["effective"].clone()
}

/// On a sheet a ball end's radius and the round of a round part's edge are sizes, and a reader learns that they are
/// radii. The way between two cylinders' outlines is a distance.
#[test]
fn a_sheets_radii_are_sizes_and_the_way_between_outlines_is_a_distance() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 8, "height": 30, "base": [-60, 20, 15], "axis": "X", "body_name": "Rod"}));
    run(&mut s, "solid.sphere", json!({"radius": 10, "center": [-60, 20, 15], "operation": "join", "targets": ["Rod"]}));
    run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 10, "base": [60, 20, 0], "axis": "Z", "operation": "new", "body_name": "Disc"}));
    run(&mut s, "solid.fillet", json!({"edges": [[80, 20, 10]], "radius": 2.5}));
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10, "base": [120, 20, 0], "axis": "Z", "operation": "new", "body_name": "Pin"}));
    let all = json!({"standard": "iso2768_1_1989", "sizes": company_table(), "applies_to": ["sizes", "distances"]});
    general(&mut s, SET, all);
    run(&mut s, "drawing.create", json!({}));
    let view = json!({"sheet": "Sheet 1", "view": "front", "scale": "1:1", "position_mm": [150, 150]});
    let view = run(&mut s, "drawing.view.base", view)["view"].clone();
    // Off every pole and seam: the ball along (-1, -1, 1), the round half way round its quarter at 45° about the axis.
    let (ball, round) = (10.0 / 3f64.sqrt(), 2.5 * 0.5f64.sqrt());
    let out = (17.5 + round) * 0.5f64.sqrt();
    for (kind, deviation) in [
        (json!({"sphere": {"face": [-60.0 - ball, 20.0 - ball, 15.0 + ball]}}), 0.2),
        (json!({"torus": {"face": [60.0 + out, 20.0 - out, 7.5 + round]}}), 0.1),
    ] {
        let said = drawn(&mut s, &view, kind);
        assert_eq!((&said["counts_as"], &said["deviation"]), (&json!("sizes"), &json!(deviation)), "{said}");
        assert!(said["unchecked"].to_string().contains("for a radius"), "{said}");
    }
    let side = |at: [f64; 3], side: &str| json!({"face": at, "side": side});
    let between = json!({"silhouettes": {"a": side([40.0, 20.0, 3.0], "near"), "b": side([115.0, 20.0, 3.0], "near")}});
    let said = drawn(&mut s, &view, between);
    assert_eq!((&said["counts_as"], &said["from"]), (&json!("distances"), &json!("general")), "{said}");
}

/// A distance between two centre marks or the ends of a centre line, and a pitch circle measure the part that the
/// holes are in, and take its general tolerance, on a sheet that documents the assembly.
#[test]
fn a_distance_between_centre_marks_takes_the_general_tolerance_of_the_holes_part() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 10, "corner": [0, 100, 0], "body_name": "Base"}));
    let made = run(&mut s, "component.create", json!({"name": "Plate", "grounded": true}));
    let (part, placed) = (made["component"].clone(), made["occurrence"].clone());
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 10, "body_name": "Plate"}));
    for at in [[20, 10, -1], [60, 10, -1], [40, 30, -1]] {
        run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 12, "base": at, "axis": "Z", "operation": "cut", "targets": ["Plate"]}));
    }
    run(&mut s, "component.activate", json!({"component": 0}));
    let given = json!({"component": part, "sizes": company_table(), "applies_to": ["sizes", "distances"]});
    let id = general(&mut s, SET, given)["id"].clone();
    run(&mut s, "drawing.create", json!({}));
    let view = json!({"sheet": "Sheet 1", "view": "top", "scale": "1:1", "position_mm": [150, 150]});
    let view = run(&mut s, "drawing.view.base", view)["view"].clone();
    let rims = [[23, 10, 10], [63, 10, 10], [43, 30, 10]].map(|at| json!({"point": at, "path": [placed]}));
    let marks = [0, 1].map(|i| run(&mut s, "drawing.center_mark.add", json!({"view": view, "edge": rims[i], "overshoot_mm": 2}))["mark"].clone());
    let between = json!({"centres": {"a": {"mark": marks[0]}, "b": {"mark": marks[1]}}});
    let circle = run(&mut s, "drawing.center_circle.add", json!({"view": view, "holes": rims, "overshoot_mm": 2}))["circle"].clone();
    let centre = |i: usize| json!({"centre": rims[i]["point"], "path": [placed]});
    let line = json!({"view": view, "a": centre(0), "b": centre(2), "overshoot_mm": 2});
    let line = run(&mut s, "drawing.center_line.add", line)["line"].clone();
    let end = |end: &str| json!({"line_end": {"line": line, "end": end}});
    let along_line = json!({"centres": {"a": end("a"), "b": end("b")}});
    for kind in [between, along_line, json!({"pitch": {"circle": circle}})] {
        let said = drawn(&mut s, &view, kind.clone());
        assert_eq!((&said["from"], &said["id"], &said["counts_as"]), (&json!("general"), &id, &json!("distances")), "{kind}: {said}");
    }
}

/// The issue's third point: a sketch's 80 ±0.1 comes to a sheet with its tolerance. Taken off, the sheet says
/// the general one holds, and undo brings its own back. The sheet's title block shows the general tolerance.
#[test]
fn a_linked_sheet_says_which_tolerance_holds_after_an_override_goes_and_comes_back() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Plate"}));
    run(
        &mut s,
        "sketch.line",
        json!({"points": [[0, 0], [80, 0], [80, 50], [0, 50]], "closed": true, "infer": false, "ids": ["bottom", "right", "top", "left"]}),
    );
    run(&mut s, "sketch.dimension", json!({"entities": ["bottom"], "value": 80, "tolerance": {"plus": 0.1, "minus": 0.1}}));
    run(&mut s, "sketch.dimension", json!({"entities": ["right"], "value": 50}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Plate", "distance": 12, "body_name": "Plate"}));
    general(&mut s, SET, json!({"sizes": company_table()}));
    let sketch = s.doc.find_feature("Plate").unwrap();
    let on = sketch.id;
    let solidcraft_doc::FeatureKind::Sketch { sketch, .. } = &sketch.kind else { panic!("a sketch") };
    let constraint = sketch.constraints.iter().find(|c| c.tolerance.is_some()).unwrap().id.clone();
    let own = format!("dimension/{on}/{constraint}");
    assert_eq!(holds(&mut s, &own)["from"], "own");

    run(&mut s, "drawing.create", json!({}));
    let view =
        run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "view": "top", "scale": "1:1", "position_mm": [150, 150]}))["view"].clone();
    let brought = run(&mut s, "drawing.dimension.from_model", json!({"view": view}));
    let drawn: Vec<Value> = brought["added"].as_array().unwrap().iter().map(|a| a["dimension"].clone()).collect();
    let said = |s: &mut Session, dimension: &Value| {
        let reply = run(s, "drawing.dimension.inspect", json!({"dimension": dimension}));
        (reply["text"].clone(), reply["effective"].clone())
    };
    let (text, effective) = said(&mut s, &drawn[0]);
    assert_eq!((&text, &effective["from"], &effective["id"]), (&json!("80.00 ±0.10"), &json!("own"), &json!(own)), "{effective}");
    // The other one has none: the sheet writes no ± beside it, and says where it is from.
    let (text, effective) = said(&mut s, &drawn[1]);
    assert_eq!((&text, values(&effective)), (&json!("50.00"), json!(["general", 0.3, 49.7, 50.3])), "{effective}");
    assert_eq!(effective["counts_as"], "sizes", "{effective}");

    in_the_model(&mut s, "sketch.dimension_tolerance", json!({"sketch": "Plate", "dimension": constraint, "tolerance": null}));
    let (text, effective) = said(&mut s, &drawn[0]);
    assert_eq!((&text, values(&effective)), (&json!("80.00"), json!(["general", 0.3, 79.7, 80.3])), "{effective}");
    in_the_model(&mut s, "edit.undo", json!({}));
    let (text, effective) = said(&mut s, &drawn[0]);
    assert_eq!((&text, &effective["from"]), (&json!("80.00 ±0.10"), &json!("own")), "{effective}");
}

/// A table comes from a CSV file, with a comma or a semicolon between its cells. What the file has wrong is
/// said with its row, and changes nothing.
#[test]
fn a_table_comes_from_a_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("table.csv");
    let path = path.to_str().unwrap();
    let mut s = cube();
    for text in
        ["up_to_mm,deviation_mm\n6,0.1\n30,0.2\n,0.3\nangle_deg,1\n", "\u{feff}up_to_mm;deviation_mm\r\n6;0,1\r\n30;0,2\r\n;0,3\r\nangle_deg;1\r\n"]
    {
        std::fs::write(path, text).unwrap();
        let made = general(&mut s, SET, json!({"path": path, "dry_run": true}));
        assert_eq!(made["text"], "Sizes: ≤ 6 ±0.1; ≤ 30 ±0.2; > 30 ±0.3 mm; Angles: ±1°", "{made}");
    }
    let bad = [
        ("", "empty"),
        ("up_to,deviation\n6,0.1\n", "first row"),
        ("up_to_mm,deviation_in\n6,0.1\n", "first row"),
        ("up_to_mm,deviation_mm\n6\n", "row 2"),
        ("up_to_mm,deviation_mm\n6,0.1\nten,0.2\n", "row 3"),
        ("up_to_mm,deviation_mm\n6,NaN\n", "row 2"),
        ("up_to_mm,deviation_mm\n,0.1\nangle_deg,1\nangle_deg,2\n", "row 4"),
        ("up_to_mm,deviation_mm\n30,0.2\n6,0.1\n", "range"),
        ("up_to_kg,deviation_kg\n6,0.1\n", "kg"),
    ];
    for (text, why) in bad {
        std::fs::write(path, text).unwrap();
        let said = refused(&mut s, SET, json!({"path": path}));
        assert!(said.contains(why), "{text:?}: {said}");
    }
    assert!(refused(&mut s, SET, json!({"path": path, "sizes": company_table()})).contains("one of them"));
}

/// Set and clear are one undo step each. A field left out stays, `null` takes it away, and what can't be a
/// general tolerance is refused.
#[test]
fn set_changes_what_is_given_and_clear_takes_all_of_it() {
    let (mut s, plane) = block();
    let height = dimension(&mut s, plane, json!([corner([0.0, 0.0, 0.0]), corner([0.0, 0.0, 30.0])]), "vertical", None);
    let steps = s.undo.len();
    let made = general(&mut s, SET, json!({"sizes": company_table(), "text": "ISO 2768-mK"}));
    assert_eq!((s.undo.len(), &made["changed"]), (steps + 1, &json!(["sizes", "applies_to", "text"])), "{made}");
    // A class in words is a text: no values come from it.
    assert_eq!(general(&mut s, INSPECT, json!({}))["unchecked"].as_array().unwrap().len(), 1);
    let again = general(&mut s, SET, json!({"text": "ISO 2768-mK"}));
    assert_eq!((s.undo.len(), &again["changed"]), (steps + 1, &json!([])), "nothing changed, so no step");
    general(&mut s, SET, json!({"surface": {"tolerance_mm": 0.3, "datums": [{"letters": "A"}]}, "text": null}));
    let record = s.doc.annotations.general[0].clone();
    assert!(record.sizes.is_some() && record.surface.is_some() && record.text.is_empty(), "{record:?}");
    // One id for as long as it is there.
    assert_eq!(made["id"], format!("general/{}", record.id));

    let saved = serde_json::to_string(&*s.doc).unwrap();
    let reopened: solidcraft_doc::Document = serde_json::from_str(&saved).unwrap();
    assert_eq!(reopened.annotations.general, s.doc.annotations.general);

    let cleared = general(&mut s, CLEAR, json!({"dry_run": true}));
    let height = format!("dimension/{plane}/{height}");
    assert_eq!((&cleared["loses"]["count"], &cleared["loses"]["first"][0]["id"]), (&json!(1), &json!(height)), "{cleared}");
    assert_eq!(s.doc.annotations.general.len(), 1);
    general(&mut s, CLEAR, json!({}));
    assert!(s.doc.annotations.general.is_empty());
    let inspected = general(&mut s, INSPECT, json!({}));
    assert!(inspected.get("id").is_none() && inspected["dimensions"][0]["effective"]["reason"] == "no_general", "{inspected}");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.annotations.general, [record]);

    let ranges = |ranges: Value| json!({"sizes": {"ranges": ranges}});
    for (params, why) in [
        (json!({"component": 99, "text": "x"}), "component 99"),
        (json!({"sizes": null, "surface": null}), "nothing is left"),
        (ranges(json!([])), "rows"),
        (ranges(json!([{"up_to": 6, "deviation": -0.1}])), "deviation"),
        (ranges(json!([{"up_to": 30, "deviation": 0.1}, {"up_to": 6, "deviation": 0.1}])), "range"),
        (json!({"sizes": {"unit": "deg", "ranges": [{"deviation": 0.1}]}}), "length unit"),
        (json!({"applies_to": []}), "applies"),
        (json!({"surface": {"tolerance_mm": 0}}), "tolerance"),
        (json!({"surface": {"tolerance_mm": 0.1, "datums": [{"letters": "Z"}]}}), "lettered Z"),
        (json!({"surface": {"tolerance_mm": 0.1, "except": [[500, 500, 500]]}}), "face"),
        (json!({"text": "x".repeat(1000)}), "text"),
    ] {
        let said = refused(&mut s, SET, params.clone());
        assert!(said.contains(why), "{params}: {said}");
    }
    assert!(refused(&mut s, CLEAR, json!({"component": 3})).contains("no general tolerance"));
}

/// A design from before general tolerances has none, and every reply about its annotations is as it was.
#[test]
fn a_design_without_a_general_tolerance_reads_as_before() {
    let text = include_str!("../tests/fixtures/asme-tables-0.69.0.sc");
    let doc = solidcraft_doc::Document::from_json(text).unwrap();
    assert!(doc.annotations.general.is_empty());
    let (mut s, _) = block();
    let list = run(&mut s, "annotation.list", json!({}));
    assert!(list.get("general").is_none() && list["items"].as_array().unwrap().iter().all(|i| i.get("effective").is_none()), "{list}");
    assert_eq!(run(&mut s, "annotation.check", json!({}))["findings"], json!([]));
    assert!(!serde_json::to_string(&*s.doc).unwrap().contains("\"general\""));
    let report = run(&mut s, "annotation.check", json!({"coverage": true}))["coverage"].to_string();
    assert!(!report.contains("no_tolerance") && !report.contains("\"general\""), "{report}");
}

/// STEP has no general tolerance yet, and the export says so, with the rest of the PMI or without it.
#[test]
fn a_step_export_names_the_general_tolerance_it_leaves_out() {
    let (mut s, _) = block();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("block.step");
    let path = path.to_str().unwrap();
    let without = run(&mut s, "file.export_step", json!({"path": path}));
    assert!(!without.to_string().contains("general tolerance"), "{without}");
    general(&mut s, SET, json!({"sizes": company_table()}));
    for (command, params) in [
        ("file.export_step", json!({"path": path})),
        ("file.export", json!({"path": path})),
        ("file.export", json!({"path": path, "writer": "cadmpeg"})),
    ] {
        let plain = run(&mut s, command, params.clone());
        assert!(plain["warnings"].to_string().contains("the general tolerance general/"), "{command} {params}: {plain}");
    }
    for params in [json!({"path": path, "pmi": true}), json!({"pmi": true, "dry_run": true})] {
        let reply = run(&mut s, "file.export_step", params);
        assert!(reply["pmi"]["not_written"].to_string().contains("the general tolerance general/"), "{reply}");
        assert!(!reply["warnings"].to_string().contains("general tolerance"), "said once: {reply}");
    }
}
