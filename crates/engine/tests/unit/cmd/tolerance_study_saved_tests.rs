//! The saved tolerance studies (#36587): the commands, the links to parameters and drawing dimensions,
//! undo, and a saved design read again.

use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn exec(s: &mut Session, command: &str, p: Value) -> Value {
    s.execute(command, &p).unwrap_or_else(|e| panic!("{command} {p}: {e}"))
}

fn refused(s: &mut Session, command: &str, p: Value) -> String {
    let before = s.doc.clone();
    let e = s.execute(command, &p).unwrap_err().to_string();
    assert_eq!(*s.doc, *before, "a refused {command} changed the design");
    e
}

/// `s`'s design as a file gives it back.
fn reopened(s: &Session) -> Session {
    let doc = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    assert!(doc.newer_file.is_none() && doc.load_warnings.is_empty());
    let mut back = Session::new(doc);
    back.refresh();
    back
}

/// A box `span` (30 mm) long whose front view has its length dimensioned, and a saved study of the gap
/// between a housing of that dimension, or of the parameter, and an insert of 29.5 mm.
fn linked_design() -> (Session, Value) {
    let mut s = crate::session();
    exec(&mut s, "parameters.add", json!({"name": "span", "expression": "30 mm"}));
    exec(&mut s, "solid.box", json!({"length": "span", "width": 40, "height": 20, "body_name": "Box"}));
    exec(&mut s, "drawing.create", json!({}));
    let drawing = solidcraft_doc::ids::encode(s.drawing("test").unwrap().id);
    let view = exec(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "view": "front", "scale": "1:1", "position_mm": [200, 150]}));
    let dimension = exec(&mut s, "drawing.dimension.add", json!({"view": view["view"], "kind": {"length": {"edge": [15, 0, 20]}}}));
    assert_eq!(dimension["value"], 30.0);
    exec(&mut s, "drawing.close", json!({}));
    (s, json!({"drawing": drawing, "dimension": dimension["dimension"]}))
}

fn linked_study(housing: Value) -> Value {
    let mut row = json!({"name": "Housing", "tolerance": 0.25});
    row.as_object_mut().unwrap().extend(housing.as_object().unwrap().clone());
    json!({
        "name": "Fit",
        "variables": [row, {"name": "Insert", "nominal": 29.5, "tolerance": 0.125}],
        "closing_dimensions": [{
            "name": "Gap",
            "equation": {"kind": "linear", "terms": [{"variable": "Housing"}, {"variable": "Insert", "coefficient": -1}]},
            "requirement": {"min": 0}
        }]
    })
}

/// 30 - 29.5 = 0.5, at least 0.5 - 0.25 - 0.125; the parameter then drives 31 mm.
#[test]
fn a_saved_study_follows_its_parameter_after_saving_and_reopening() {
    let mut s = crate::session();
    exec(&mut s, "parameters.add", json!({"name": "span", "expression": "30 mm"}));
    let made = exec(&mut s, "tolerance.study.create", linked_study(json!({"parameter": "span"})));
    let mut s = reopened(&s);
    let by_id = json!({"study": made["study"]});
    let r = exec(&mut s, "tolerance.study.evaluate", by_id.clone());
    assert_eq!((&r["study"], &r["name"], &r["satisfied"]), (&made["study"], &json!("Fit"), &json!(true)));
    assert_eq!(r["linked_values"], json!([{"variable": "Housing", "nominal": 30.0, "parameter": "span"}]));
    let gap = |r: &Value| (r["closing_dimensions"][0]["nominal"].clone(), r["closing_dimensions"][0]["min"].clone());
    assert_eq!(gap(&r), (json!(0.5), json!(0.125)));
    exec(&mut s, "parameters.change", json!({"name": "span", "expression": "29 mm"}));
    let r = exec(&mut s, "tolerance.study.evaluate", json!({"study": "Fit"}));
    assert_eq!((gap(&r), &r["satisfied"]), ((json!(-0.5), json!(-0.875)), &json!(false)));
    // A rename is followed, and a parameter in use is not deleted.
    exec(&mut s, "parameters.rename", json!({"name": "span", "new_name": "width"}));
    assert_eq!(exec(&mut s, "tolerance.study.evaluate", by_id)["linked_values"][0]["parameter"], "width");
    let e = refused(&mut s, "parameters.delete", json!({"name": "width"}));
    assert!(e.contains("tolerance study Fit (Housing)"), "{e}");
}

#[test]
fn a_saved_study_reads_a_drawing_dimension_and_names_the_row_when_it_is_lost() {
    let (mut s, dimension) = linked_design();
    exec(&mut s, "tolerance.study.create", linked_study(json!({"drawing_dimension": dimension})));
    exec(&mut s, "parameters.change", json!({"name": "span", "expression": "31 mm"}));
    let r = exec(&mut s, "tolerance.study.evaluate", json!({"study": "Fit"}));
    assert_eq!(r["closing_dimensions"][0]["nominal"], 1.5);
    let shown = exec(&mut s, "tolerance.study.inspect", json!({"study": "Fit"}));
    assert_eq!((&shown["variables"][0]["state"], &shown["variables"][0]["nominal"]), (&json!("linked"), &json!(31.0)));
    assert_eq!(shown["variables"][0]["drawing_dimension"], dimension);
    assert_eq!((&shown["variables"][1]["state"], &shown["variables"][1]["minus"]), (&json!("fixed"), &json!(-0.125)));

    // The body goes: the dimension stays, and what it measured is lost.
    let feature = s.doc.features.last().unwrap().id;
    exec(&mut s, "timeline.delete", json!({"feature": feature}));
    let shown = exec(&mut s, "tolerance.study.inspect", json!({"study": "Fit"}));
    assert_eq!(shown["variables"][0]["state"], "lost", "{shown:#}");
    assert!(shown["variables"][0].get("nominal").is_none(), "no earlier value: {shown:#}");
    let e = refused(&mut s, "tolerance.study.evaluate", json!({"study": "Fit"}));
    assert!(e.contains("variables[0] (`Housing`): drawing `") && e.contains("drawing.dimension.repair"), "{e}");

    // The drawing goes: the list says so without measuring, here and after reopening.
    exec(&mut s, "drawing.delete", json!({"drawing": dimension["drawing"]}));
    for s in [&mut reopened(&s), &mut s] {
        assert_eq!(exec(s, "tolerance.study.list", json!({}))["studies"][0]["lost"], json!(["Housing"]));
        let e = refused(s, "tolerance.study.evaluate", json!({"study": "Fit"}));
        assert!(e.contains("variables[0] (`Housing`)") && e.contains("drawing not found; restore it or relink this variable"), "{e}");
    }
    // A lost row does not hold up another change, and can be linked again.
    exec(&mut s, "tolerance.study.edit", json!({"study": "Fit", "name": "Old fit"}));
    let rows = json!([{"name": "Housing", "parameter": "span", "tolerance": 0.25}, {"name": "Insert", "nominal": 29.5}]);
    exec(&mut s, "tolerance.study.edit", json!({"study": "Old fit", "variables": rows}));
    assert_eq!(exec(&mut s, "tolerance.study.evaluate", json!({"study": "Old fit"}))["satisfied"], true);
}

#[test]
fn one_undo_takes_back_one_edit_of_a_study() {
    let mut s = crate::session();
    let made = exec(&mut s, "tolerance.study.create", linked_study(json!({"nominal": 30})));
    let key = json!({"study": made["study"]});
    let model = s.model.state();
    exec(&mut s, "tolerance.study.edit", json!({"study": made["study"], "name": "Loose fit"}));
    let tight = json!([{"name": "Housing", "nominal": 30}, {"name": "Insert", "nominal": 30}]);
    exec(&mut s, "tolerance.study.edit", json!({"study": "Loose fit", "variables": tight}));
    let nominal = |s: &mut Session| exec(s, "tolerance.study.evaluate", key.clone())["closing_dimensions"][0]["nominal"].clone();
    assert_eq!(nominal(&mut s), 0.0);
    // An edit that changes nothing is no step of its own.
    exec(&mut s, "tolerance.study.edit", json!({"study": "Loose fit", "name": " Loose fit "}));
    exec(&mut s, "edit.undo", json!({}));
    assert_eq!((nominal(&mut s), &s.doc.tolerance_studies[0].name), (json!(0.5), &"Loose fit".to_string()));
    exec(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.tolerance_studies[0].name, "Fit");
    exec(&mut s, "tolerance.study.remove", json!({"study": "Fit"}));
    assert!(s.doc.tolerance_studies.is_empty());
    exec(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.tolerance_studies.len(), 1);
    exec(&mut s, "edit.undo", json!({}));
    assert!(s.doc.tolerance_studies.is_empty());
    assert!(std::sync::Arc::ptr_eq(&model, &s.model.state()), "a study evaluates nothing in the model");
}

#[test]
fn saving_a_study_refuses_what_it_could_not_evaluate() {
    let mut s = crate::session();
    exec(&mut s, "parameters.add", json!({"name": "tilt", "expression": "30 deg"}));
    let named = exec(&mut s, "tolerance.study.create", linked_study(json!({"nominal": 30})));
    let mut unnamed = linked_study(json!({"nominal": 30}));
    unnamed.as_object_mut().unwrap().remove("name");
    assert_eq!(exec(&mut s, "tolerance.study.create", unnamed.clone())["name"], "Tolerance Study 1");
    let with = |pointer: &str, value: Value| {
        let mut p = unnamed.clone();
        *p.pointer_mut(pointer).unwrap() = value;
        p
    };
    let mut taken = unnamed.clone();
    taken["name"] = json!("Fit ");
    for (p, why) in [
        (taken, "there is already a tolerance study `Fit`"),
        (linked_study(json!({"parameter": "gone"})), "there is already"),
        (with("/variables/0", json!({"name": "Housing", "parameter": "gone"})), "variables[0] (`Housing`): parameter `gone` not found"),
        (with("/variables/0", json!({"name": "Housing", "parameter": "tilt"})), "variables[0] (`Housing`): parameter `tilt` must be a length"),
        (with("/variables/0", json!({"name": "Housing"})), "variables[0] (`Housing`): give exactly one of `nominal`"),
        (with("/variables/0", json!({"name": "Housing", "nominal": 1, "parameter": "tilt"})), "give exactly one of `nominal`"),
        (with("/variables/0/nominal", json!(1e9)), "variables[0] (`Housing`): `nominal` must be finite and below 1e9"),
        (with("/variables", json!(vec![json!({"name": "a", "nominal": 1}); 257])), "`variables` accepts at most 256 items"),
        (
            with("/closing_dimensions/0/equation/terms/1/variable", json!("Insrt")),
            "closing_dimensions[0] (`Gap`): terms[1]: the study has no variable `Insrt`",
        ),
    ] {
        let e = refused(&mut s, "tolerance.study.create", p);
        assert!(e.contains(why), "{e}");
    }
    let id = &named["study"];
    for (command, p, why) in [
        (
            "tolerance.study.edit",
            json!({"study": id, "variables": [{"name": "Housing", "nominal": 1}]}),
            "terms[1]: the study has no variable `Insert`",
        ),
        ("tolerance.study.edit", json!({"study": id, "name": "Tolerance Study 1"}), "there is already"),
        ("tolerance.study.inspect", json!({"study": "Gone"}), "no tolerance study `Gone`"),
        ("tolerance.study.remove", json!({"study": 999_999}), "no tolerance study `999999`"),
        ("tolerance.study.evaluate", json!({"study": id, "variables": []}), "give a saved `study`, or"),
        ("tolerance.study.evaluate", json!({}), "give a saved `study`, or"),
    ] {
        let e = refused(&mut s, command, p);
        assert!(e.contains(why), "{e}");
    }
    let full = s.doc.tolerance_studies[0].clone();
    let doc = std::sync::Arc::make_mut(&mut s.doc);
    doc.tolerance_studies = vec![full; solidcraft_doc::tolerance_study::MAX_STUDIES];
    let e = refused(&mut s, "tolerance.study.create", unnamed);
    assert!(e.contains("at most 200 tolerance studies"), "{e}");
}

/// Row Long of the configuration table sets `span` to 40 mm, and the box with it.
fn configured(s: &mut Session) {
    exec(s, "config.configure", json!({"params": ["span"]}));
    exec(s, "config.row", json!({"name": "Long", "values": {"span": "40 mm"}}));
}

/// As designed the gap is 30 - 29.5 = 0.5; in row Long it is 40 - 29.5 = 10.5, past its maximum of 1.
#[test]
fn a_case_reads_parameters_and_drawing_dimensions_in_its_configuration() {
    let (mut s, dimension) = linked_design();
    configured(&mut s);
    for housing in [json!({"parameter": "span"}), json!({"drawing_dimension": dimension})] {
        let mut study = linked_study(housing);
        study["closing_dimensions"][0]["requirement"] = json!({"min": 0, "max": 1});
        study["cases"] = json!([{"name": "Long box", "configuration": "Long"}]);
        let before = s.doc.clone();
        let mut inline = study.clone();
        inline.as_object_mut().unwrap().remove("name");
        let given = exec(&mut s, "tolerance.study.evaluate", inline);
        assert!(std::sync::Arc::ptr_eq(&before, &s.doc), "the design stays as it is");
        let made = exec(&mut s, "tolerance.study.create", study);
        let mut again = reopened(&s);
        let r = exec(&mut again, "tolerance.study.evaluate", json!({"study": made["study"]}));
        for r in [&given, &r] {
            assert_eq!((&r["closing_dimensions"][0]["nominal"], &r["closing_dimensions"][0]["satisfied"]), (&json!(0.5), &json!(true)));
            let case = &r["cases"][0];
            assert_eq!((&case["name"], &case["configuration"]["name"]), (&json!("Long box"), &json!("Long")));
            near(&case["closing_dimensions"][0]["nominal"], 10.5);
            near(&case["linked_values"][0]["nominal"], 40.0);
            assert_eq!((&case["satisfied"], &r["satisfied"]), (&json!(false), &json!(false)), "one case fails the study");
        }
        // A renamed row is followed; a removed one is named with its case.
        exec(&mut s, "config.row", json!({"name": "Long", "rename": "XL"}));
        assert_eq!(exec(&mut s, "tolerance.study.evaluate", json!({"study": "Fit"}))["cases"][0]["configuration"]["name"], "XL");
        exec(&mut s, "config.row", json!({"name": "XL", "delete": true}));
        let e = refused(&mut s, "tolerance.study.evaluate", json!({"study": "Fit"}));
        assert!(e.contains("cases[0] (`Long box`): configuration") && e.contains("no longer in the design"), "{e}");
        assert_eq!(exec(&mut s, "tolerance.study.list", json!({}))["studies"][0]["lost_cases"], json!(["Long box"]));
        assert_eq!(exec(&mut s, "tolerance.study.inspect", json!({"study": "Fit"}))["cases"][0]["state"], "lost");
        exec(&mut s, "tolerance.study.edit", json!({"study": "Fit", "cases": []}));
        assert!(exec(&mut s, "tolerance.study.evaluate", json!({"study": "Fit"})).get("cases").is_none());
        exec(&mut s, "tolerance.study.remove", json!({"study": "Fit"}));
        exec(&mut s, "config.row", json!({"name": "Long", "values": {"span": "40 mm"}}));
    }
}

/// A plate 20 deep and 2 thick with a leaf the same size hinged on its far edge (y 20, z 0). From the
/// plate's near top corner to the leaf's free one is 40 flat. Turned up 90°, the leaf's corner
/// (y 40, z 2) goes to (20 - 2, 0 + 20), so it is 18.
#[test]
fn a_case_reads_a_drawing_dimension_in_its_pose() {
    let mut s = crate::session();
    let plate = |y: f64, name: &str| json!({"length": 40, "width": 20, "height": 2, "corner": [0, y, 0], "body_name": name, "operation": "new"});
    exec(&mut s, "solid.box", plate(0.0, "Plate"));
    exec(&mut s, "component.create", json!({"name": "Leaf", "grounded": false}));
    exec(&mut s, "solid.box", plate(20.0, "Leaf"));
    exec(&mut s, "component.activate", json!({"component": "root"}));
    let at = json!({"occurrence": 0, "point": [0, 20, 0], "z": [1, 0, 0]});
    exec(&mut s, "joint.as_built", json!({"type": "revolute", "name": "Hinge", "a": 0, "b": "Leaf", "at": at}));
    let leaf = s.doc.occurrences.iter().find(|o| o.name.starts_with("Leaf")).unwrap().id;
    exec(&mut s, "drawing.create", json!({}));
    let drawing = solidcraft_doc::ids::encode(s.drawing("test").unwrap().id);
    let view = exec(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "view": "top", "scale": "1:1", "position_mm": [150, 150]}));
    let kind = json!({"linear": {"a": [0, 0, 2], "b": {"point": [0, 40, 2], "path": [leaf]}, "direction": "vertical"}});
    let dimension = exec(&mut s, "drawing.dimension.add", json!({"view": view["view"], "kind": kind}));
    exec(&mut s, "drawing.close", json!({}));
    let study = json!({
        "name": "Reach",
        "variables": [{"name": "Reach", "drawing_dimension": {"drawing": drawing, "dimension": dimension["dimension"]}, "tolerance": 0.5}],
        "closing_dimensions": [{"name": "Reach", "equation": {"kind": "linear", "terms": [{"variable": "Reach"}]}}],
        "cases": [{"name": "Open", "pose": [{"joint": "Hinge", "values": [90]}]}, {"name": "Half", "pose": [{"joint": "Hinge", "values": [45]}]}]
    });
    exec(&mut s, "tolerance.study.create", study);
    let placed = s.doc.occurrences.clone();
    let mut s = reopened(&s);
    let r = exec(&mut s, "tolerance.study.evaluate", json!({"study": "Reach"}));
    let nominal = |r: &Value| r["closing_dimensions"][0]["nominal"].as_f64().unwrap();
    // The joint solve places parts to within a nanometre or so.
    assert!((nominal(&r) - 40.0).abs() < 1e-6, "{r:#}");
    assert!((nominal(&r["cases"][0]) - 18.0).abs() < 1e-6, "{r:#}");
    // 20 + 20 cos 45° - 2 sin 45° = 20 + 18 / √2.
    assert!((nominal(&r["cases"][1]) - (20.0 + 18.0 / 2f64.sqrt())).abs() < 1e-6, "{r:#}");
    let turned = r["cases"][0]["joints"][0]["values"][0].as_f64().unwrap();
    assert!((turned - 90.0).abs() < 1e-9 && s.doc.occurrences == placed, "{turned}");

    exec(&mut s, "joint.delete", json!({"joint": "Hinge"}));
    let e = refused(&mut s, "tolerance.study.evaluate", json!({"study": "Reach"}));
    assert!(e.contains("cases[0] (`Open`): the design no longer has joint"), "{e}");
}

#[test]
fn a_refused_case_is_named() {
    let (mut s, _) = linked_design();
    configured(&mut s);
    let mut study = linked_study(json!({"parameter": "span"}));
    for (cases, why) in [
        (json!([{"name": "Short", "configuration": "Shrt"}]), "cases[0] (`Short`): no configuration `Shrt`"),
        (json!([{"name": "Open", "pose": [{"joint": "Hinge", "values": [90]}]}]), "cases[0] (`Open`): "),
        (json!([{"name": "Same"}]), "cases[0] (`Same`): give `configuration`"),
        (json!([{"name": "Same", "configuration": "active", "pose": "designed"}]), "cases[0] (`Same`): give `configuration`"),
        (json!([{"name": "A", "configuration": "Long"}, {"name": "A ", "configuration": "Long"}]), "cases[1] (`A`): cases[0] has the same name"),
        (json!(vec![json!({"name": "A", "configuration": "Long"}); 33]), "`cases` accepts at most 32 items"),
    ] {
        study["cases"] = cases;
        let e = refused(&mut s, "tolerance.study.create", study.clone());
        assert!(e.contains(why), "{e}");
    }
    // A row whose own source fails in a case is named with the case.
    exec(&mut s, "config.row", json!({"name": "Bad", "values": {"span": "-1 mm"}}));
    study["cases"] = json!([{"name": "Negative", "configuration": "Bad"}]);
    let r = s.execute("tolerance.study.create", &study).and_then(|_| s.execute("tolerance.study.evaluate", &json!({"study": "Fit"})));
    match r {
        Ok(r) => assert!(r["cases"][0]["errors"].as_array().is_some_and(|e| !e.is_empty()), "{r:#}"),
        Err(e) => assert!(e.to_string().contains("cases[0] (`Negative`)"), "{e}"),
    }
}

fn near(v: &Value, want: f64) {
    assert!((v.as_f64().unwrap() - want).abs() < 1e-12, "{v} is not {want}");
}
