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
