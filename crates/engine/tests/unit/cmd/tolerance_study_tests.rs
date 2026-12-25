//! `tolerance.study.evaluate` (#36586): the reply against hand-derived values, and what it refuses.

use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn run(p: &Value) -> Value {
    crate::session().execute("tolerance.study.evaluate", p).unwrap_or_else(|e| panic!("{p}: {e}"))
}

fn refusal(p: &Value) -> String {
    let e = crate::session().execute("tolerance.study.evaluate", p).unwrap_err().to_string();
    e.strip_prefix("invalid parameters for `tolerance.study.evaluate`: ").unwrap_or_else(|| panic!("{e}")).to_string()
}

fn near(v: &Value, want: f64) {
    assert!((v.as_f64().unwrap() - want).abs() < 1e-12, "{v} is not {want}");
}

/// Housing 30 ±`housing` less insert 29.6 ±`insert`, checked against `requirement`.
fn gap(housing: f64, insert: f64, requirement: Value) -> Value {
    json!({
        "variables": [{"name": "Housing", "nominal": 30, "tolerance": housing}, {"name": "Insert", "nominal": 29.6, "tolerance": insert}],
        "closing_dimensions": [{
            "name": "Gap",
            "equation": {"kind": "linear", "terms": [{"variable": "Housing"}, {"variable": "Insert", "coefficient": -1}]},
            "requirement": requirement
        }]
    })
}

/// The example of #36586: 30 - 29.6 = 0.4, from 29.7 - 30 = -0.3 to 30.3 - 29.2 = 1.1.
#[test]
fn the_housing_and_insert_example_names_both_violated_limits() {
    let r = run(&gap(0.3, 0.4, json!({"min": 0, "max": 1})));
    assert_eq!(r["satisfied"], false);
    let d = &r["closing_dimensions"][0];
    assert_eq!((&d["name"], &d["satisfied"]), (&json!("Gap"), &json!(false)));
    near(&d["nominal"], 0.4);
    near(&d["min"], -0.3);
    near(&d["max"], 1.1);
    let violations = d["violations"].as_array().unwrap();
    assert_eq!(violations.len(), 2, "{r:#}");
    // (limit, required, actual, by, [(variable, at, size, shift)])
    for (v, limit, required, actual, by, causes) in [
        (&violations[0], "min", 0.0, -0.3, 0.3, [("Insert", "upper", 30.0, -0.4), ("Housing", "lower", 29.7, -0.3)]),
        (&violations[1], "max", 1.0, 1.1, 0.1, [("Insert", "lower", 29.2, 0.4), ("Housing", "upper", 30.3, 0.3)]),
    ] {
        assert_eq!((&v["limit"], &v["nominal_outside"]), (&json!(limit), &json!(false)));
        near(&v["required"], required);
        near(&v["actual"], actual);
        near(&v["by"], by);
        assert_eq!(v["causes"].as_array().unwrap().len(), 2, "{v:#}");
        for (cause, (variable, at, size, shift)) in v["causes"].as_array().unwrap().iter().zip(causes) {
            assert_eq!((&cause["variable"], &cause["at"]), (&json!(variable), &json!(at)));
            near(&cause["size"], size);
            near(&cause["shift"], shift);
        }
    }
}

/// 30 ±0.2 less 29.6 ±0.2 leaves 0 to 0.8. The parts can just touch, which meets a minimum of 0
/// here; `inspect.tolerance_stack` calls the same parts binding and keeps doing so.
#[test]
fn parts_that_just_touch_meet_the_requirement() {
    let r = run(&gap(0.2, 0.2, json!({"min": 0, "max": 0.8})));
    assert_eq!(r["satisfied"], true, "{r:#}");
    assert_eq!(r["closing_dimensions"][0]["violations"], json!([]));
    assert_eq!(run(&gap(0.2, 0.2, json!({"min": 0.001})))["satisfied"], false);
}

/// One housing carries two gaps, one of them unchecked; a variable in both terms of a chain cancels.
#[test]
fn a_study_holds_several_closing_dimensions() {
    let terms = |list: Value| json!({"kind": "linear", "terms": list});
    let r = run(&json!({
        "variables": [
            {"name": "Housing", "nominal": 30, "plus": 0.5, "minus": 0},
            {"name": "Lid", "nominal": 2, "plus": -0.125, "minus": -0.25}
        ],
        "closing_dimensions": [
            {"name": "Depth", "equation": terms(json!([{"variable": "Housing"}, {"variable": "Lid", "coefficient": -2}]))},
            {
                "name": "Lid alone",
                "equation": terms(json!([{"variable": "Housing"}, {"variable": "Lid"}, {"variable": "Housing", "coefficient": -1}])),
                "requirement": {"max": 1.875}
            }
        ]
    }));
    assert_eq!(r["satisfied"], true);
    let [depth, lid] = r["closing_dimensions"].as_array().unwrap().as_slice() else { panic!("{r:#}") };
    // 30 - 4 = 26; from +0.25 (the lid's -0.125 twice) to 0.5 + 0.5.
    assert_eq!((&depth["nominal"], &depth["min"], &depth["max"]), (&json!(26.0), &json!(26.25), &json!(27.0)));
    assert!(depth.get("satisfied").is_none() && depth.get("requirement").is_none(), "{depth:#}");
    assert_eq!((&lid["nominal"], &lid["min"], &lid["max"]), (&json!(2.0), &json!(1.75), &json!(1.875)));
    assert_eq!(lid["satisfied"], true);
    assert_eq!(lid["contributions"][0], json!({"variable": "Housing", "sensitivity": 0.0, "to_min": 0.0, "to_max": 0.0}));
}

#[test]
fn a_refused_study_names_the_row_and_the_reason() {
    let base = gap(0.3, 0.4, json!({"min": 0}));
    let with = |pointer: &str, value: Value| {
        let mut p = base.clone();
        *p.pointer_mut(pointer).unwrap() = value;
        p
    };
    let term = |v: Value| with("/closing_dimensions/0/equation/terms/1", v);
    for (p, why) in [
        (
            with("/variables/1", json!({"name": "Insert", "nominal": 1, "tolerance": -0.1})),
            "variables[1] (`Insert`): `tolerance` must be finite and >= 0",
        ),
        (
            with("/variables/1", json!({"name": "Insert", "nominal": 1, "tolerance": 0.1, "plus": 0.1})),
            "variables[1] (`Insert`): give `tolerance` or `plus`/`minus`, not both",
        ),
        (
            with("/variables/1", json!({"name": "Insert", "nominal": 1, "plus": -0.05, "minus": 0.05})),
            "variables[1] (`Insert`): the lower limit (0.05) must be <= the upper limit (-0.05)",
        ),
        (with("/variables/1/name", json!(" Housing ")), "variables[1] (`Housing`): variables[0] has the same name"),
        (with("/variables", json!([])), "`variables` must contain at least 1 variable"),
        (with("/variables", json!(vec![json!({"name": "a", "nominal": 1}); 257])), "`variables` accepts at most 256 items"),
        (with("/closing_dimensions", json!([])), "`closing_dimensions` must contain at least 1 closing dimension"),
        (term(json!({"variable": "Insrt"})), "closing_dimensions[0] (`Gap`): terms[1]: the study has no variable `Insrt`"),
        (term(json!({"variable": "Insert", "coefficient": 0})), "closing_dimensions[0] (`Gap`): terms[1]: `coefficient` must be finite and non-zero"),
        (
            with("/closing_dimensions/0/equation/terms", json!(vec![json!({"variable": "Insert"}); 257])),
            "closing_dimensions[0] (`Gap`): `terms` accepts at most 256 items",
        ),
        (
            with("/closing_dimensions/0/requirement", json!({"min": 1, "max": 0})),
            "closing_dimensions[0] (`Gap`): `requirement`: `min` (1) must be <= `max` (0)",
        ),
        (with("/closing_dimensions/0/requirement", json!({})), "closing_dimensions[0] (`Gap`): `requirement`: give `min`, `max` or both"),
        (with("/variables/0/nominal", json!(1e308)), ""),
    ] {
        if why.is_empty() {
            // Large but finite: evaluated, not refused.
            assert!(run(&p)["satisfied"].is_boolean());
        } else {
            assert_eq!(refusal(&p), why, "{p}");
        }
    }
    // A misspelt limit is refused in every check mode: ignored, it would pass for a met requirement.
    let e = refusal(&with("/closing_dimensions/0/requirement", json!({"min": 0, "maximum": 1})));
    assert!(e.contains("maximum"), "{e}");
}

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
