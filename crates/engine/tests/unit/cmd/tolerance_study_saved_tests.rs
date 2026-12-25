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

/// One edit of study `study`.
fn edit(s: &mut Session, study: &str, changes: Value) -> Value {
    exec(s, "tolerance.study.edit", json!({"study": study, "changes": changes}))
}

fn evaluate(s: &mut Session, study: &str) -> Value {
    exec(s, "tolerance.study.evaluate", json!({"study": study}))
}

/// `s`'s design as a file gives it back.
fn reopened(s: &Session) -> Session {
    let doc = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    assert!(doc.newer_file.is_none() && doc.load_warnings.is_empty());
    let mut back = Session::new(doc);
    back.refresh();
    back
}

/// A box `span` (30 mm) long whose front view has its length dimensioned: the session and the dimension.
fn linked_design() -> (Session, Value) {
    let mut s = crate::session();
    exec(&mut s, "parameters.add", json!({"name": "span", "expression": "30 mm"}));
    exec(&mut s, "solid.box", json!({"length": "span", "width": 40, "height": 20, "body_name": "Box"}));
    let dimension = dimensioned(&mut s, json!({}));
    (s, dimension)
}

/// The box's length, dimensioned in a new drawing on a front view with the settings `view`.
fn dimensioned(s: &mut Session, view: Value) -> Value {
    exec(s, "drawing.create", json!({}));
    let drawing = solidcraft_doc::ids::encode(s.drawing("test").unwrap().id);
    let mut base = json!({"sheet": "Sheet 1", "view": "front", "scale": "1:1", "position_mm": [200, 150]});
    base.as_object_mut().unwrap().extend(view.as_object().unwrap().clone());
    let view = exec(s, "drawing.view.base", base);
    let dimension = exec(s, "drawing.dimension.add", json!({"view": view["view"], "kind": {"length": {"edge": [15, 0, 20]}}}));
    exec(s, "drawing.close", json!({}));
    json!({"drawing": drawing, "dimension": dimension["dimension"]})
}

/// Study Fit: the gap between a housing, its nominal size given by `housing`, and an insert of 29.5 mm.
fn fit(housing: Value) -> Value {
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

/// The gap's nominal size and its minimum.
fn gap(r: &Value) -> (f64, f64) {
    let d = &r["closing_dimensions"][0];
    (d["nominal"].as_f64().unwrap(), d["min"].as_f64().unwrap())
}

/// 30 - 29.5 = 0.5, at least 0.5 - 0.25 - 0.125; the parameter then drives 29 mm.
#[test]
fn a_saved_study_follows_its_parameter_after_saving_and_reopening() {
    let mut s = crate::session();
    exec(&mut s, "parameters.add", json!({"name": "span", "expression": "30 mm"}));
    let made = exec(&mut s, "tolerance.study.create", fit(json!({"expression": "span"})));
    assert_eq!(made["variables"], json!([{"id": "housing", "name": "Housing"}, {"id": "insert", "name": "Insert"}]));
    let mut s = reopened(&s);
    let r = exec(&mut s, "tolerance.study.evaluate", json!({"study": made["study"]}));
    assert_eq!((&r["study"], &r["name"], &r["satisfied"]), (&made["study"], &json!("Fit"), &json!(true)));
    assert_eq!(r["inputs"][0], json!({"id": "housing", "variable": "Housing", "nominal": 30.0, "plus": 0.25, "minus": -0.25, "expression": "span"}));
    assert_eq!(gap(&r), (0.5, 0.125));
    let checksum = |r: &Value| r["input_checksum"].as_str().unwrap().to_string();
    assert!(checksum(&r).len() == 64 && checksum(&r) == checksum(&evaluate(&mut s, "Fit")), "the same inputs");

    exec(&mut s, "parameters.change", json!({"name": "span", "expression": "29 mm"}));
    let now = evaluate(&mut s, "Fit");
    assert_eq!((gap(&now), &now["satisfied"]), ((-0.5, -0.875), &json!(false)));
    assert_ne!(checksum(&now), checksum(&r));
    // A rename is followed, and a parameter in use is not deleted.
    exec(&mut s, "parameters.rename", json!({"name": "span", "new_name": "width"}));
    assert_eq!(evaluate(&mut s, "Fit")["inputs"][0]["expression"], "width");
    let e = refused(&mut s, "parameters.delete", json!({"name": "width"}));
    assert!(e.contains("tolerance study Fit (Housing)"), "{e}");
}

/// Typed values keep their unit when the design's changes, and a formula is worked out each time.
#[test]
fn expressions_have_units_and_may_be_formulas() {
    let mut s = crate::session();
    exec(&mut s, "parameters.add", json!({"name": "span", "expression": "58 mm"}));
    exec(&mut s, "tolerance.study.create", fit(json!({"expression": "span / 2 + 1 mm"})));
    assert_eq!(gap(&evaluate(&mut s, "Fit")).0, 0.5);
    exec(&mut s, "document.units", json!({"units": "in"}));
    assert_eq!(gap(&evaluate(&mut s, "Fit")).0, 0.5);
    for (expression, why) in [
        ("span / 2 + 1", "with a unit on every length"),
        ("30", "with a unit on every length"),
        ("30 deg", "`30 deg` must be a length"),
        ("gone + 1 mm", "parameter `gone` not found"),
        ("span +", "cannot be evaluated"),
        (" ", "`expression` must not be empty"),
    ] {
        let mut study = fit(json!({"expression": expression}));
        study["name"] = json!("Other");
        let e = refused(&mut s, "tolerance.study.create", study);
        assert!(e.contains("variables[0] (`Housing`): ") && e.contains(why), "{expression}: {e}");
    }
}

/// The issue's own example: 80 mm less 79 mm is 1 mm, and 3 mm once the span is 82 mm.
#[test]
fn a_saved_study_reads_a_drawing_dimension_and_names_the_row_when_it_is_lost() {
    let (mut s, dimension) = linked_design();
    exec(&mut s, "parameters.change", json!({"name": "span", "expression": "80 mm"}));
    let mut study = fit(json!({"drawing_dimension": dimension}));
    study["variables"][1]["nominal"] = json!(79);
    exec(&mut s, "tolerance.study.create", study);
    assert_eq!(gap(&evaluate(&mut s, "Fit")).0, 1.0);
    exec(&mut s, "parameters.change", json!({"name": "span", "expression": "82 mm"}));
    assert_eq!(gap(&evaluate(&mut s, "Fit")).0, 3.0);
    let shown = exec(&mut s, "tolerance.study.inspect", json!({"study": "Fit"}));
    assert_eq!((&shown["variables"][0]["state"], &shown["variables"][0]["nominal"]), (&json!("linked"), &json!(82.0)));
    assert_eq!(shown["variables"][0]["drawing_dimension"], dimension);
    assert_eq!((&shown["variables"][1]["state"], &shown["variables"][1]["expression"]), (&json!("fixed"), &json!("79 mm")));

    // The body goes: the dimension stays, and what it measured is lost.
    let feature = s.doc.features.last().unwrap().id;
    exec(&mut s, "timeline.delete", json!({"feature": feature}));
    let shown = exec(&mut s, "tolerance.study.inspect", json!({"study": "Fit"}));
    assert_eq!(shown["variables"][0]["state"], "lost", "{shown:#}");
    assert!(shown["variables"][0].get("nominal").is_none(), "no earlier value: {shown:#}");
    let e = refused(&mut s, "tolerance.study.evaluate", json!({"study": "Fit"}));
    assert!(e.contains("study `Fit`: variables[0] (`Housing`): drawing `") && e.contains("drawing.dimension.repair"), "{e}");
    exec(&mut s, "edit.undo", json!({}));
    assert_eq!(gap(&evaluate(&mut s, "Fit")).0, 3.0, "undo brings the link back");

    // The drawing goes: the study stays, here and after reopening.
    exec(&mut s, "drawing.delete", json!({"drawing": dimension["drawing"]}));
    for s in [&mut reopened(&s), &mut s] {
        assert_eq!(exec(s, "tolerance.study.list", json!({}))["studies"][0]["lost_rows"], 1);
        let e = refused(s, "tolerance.study.evaluate", json!({"study": "Fit"}));
        assert!(e.contains("variables[0] (`Housing`)") && e.contains("drawing not found; choose another source or enter a value"), "{e}");
    }
    // A lost row does not hold up another change, and is repaired by choosing another source.
    edit(&mut s, "Fit", json!([{"op": "rename", "name": "Old fit"}, {"op": "edit_variable", "variable": "insert", "set": {"tolerance": 0}}]));
    edit(&mut s, "Old fit", json!([{"op": "edit_variable", "variable": "Housing", "set": {"expression": "span"}}]));
    assert_eq!(gap(&evaluate(&mut s, "Old fit")), (3.0, 2.75));
}

/// A suppressed feature and a view fixed to another configuration are no lost links, and no values.
#[test]
fn a_source_that_cannot_be_read_as_the_design_is_says_how_it_stands() {
    let (mut s, dimension) = linked_design();
    exec(&mut s, "tolerance.study.create", fit(json!({"drawing_dimension": dimension})));
    let feature = s.doc.features.last().unwrap().id;
    exec(&mut s, "timeline.suppress", json!({"feature": feature}));
    let state = |s: &mut Session| exec(s, "tolerance.study.inspect", json!({"study": "Fit"}))["variables"][0].clone();
    assert_eq!(state(&mut s)["state"], "suppressed", "{:#}", state(&mut s));
    exec(&mut s, "edit.undo", json!({}));

    exec(&mut s, "config.configure", json!({"params": ["span"]}));
    exec(&mut s, "config.row", json!({"name": "Long", "values": {"span": "40 mm"}}));
    let fixed = dimensioned(&mut s, json!({"configuration": "Long"}));
    let mut study = fit(json!({"drawing_dimension": fixed}));
    study["name"] = json!("Mixed");
    let e = refused(&mut s, "tolerance.study.create", study);
    assert!(e.contains("variables[0] (`Housing`)") && e.contains("fixed to another configuration"), "{e}");
    // The other command keeps reading each view as the view shows it.
    let stack = json!({"contributors": [{"drawing_dimension": fixed}], "trials": 1});
    assert_eq!(exec(&mut s, "inspect.tolerance_stack", stack)["nominal"], 40.0);
    // In the row the view shows, the design and the view are in one state.
    exec(&mut s, "config.activate", json!({"row": "Long"}));
    let mut study = fit(json!({"drawing_dimension": fixed}));
    study["name"] = json!("Long fit");
    exec(&mut s, "tolerance.study.create", study);
    let r = evaluate(&mut s, "Long fit");
    assert_eq!((gap(&r).0, &r["configuration"]["name"]), (10.5, &json!("Long")));
}

/// A feature's own parameter goes with the feature. A new dimension does not take the name a study
/// still reads.
#[test]
fn a_lost_model_parameter_is_not_taken_by_another_dimension() {
    let mut s = crate::session();
    exec(&mut s, "solid.box", json!({"length": 30, "width": 40, "height": 20, "body_name": "Box"}));
    let feature = s.doc.features.last().unwrap();
    let (id, name) = (feature.id, feature.param_names[0].clone());
    exec(&mut s, "tolerance.study.create", fit(json!({"expression": name})));
    exec(&mut s, "timeline.delete", json!({"feature": id}));
    exec(&mut s, "solid.box", json!({"length": 31, "width": 41, "height": 21, "body_name": "Other"}));
    assert!(s.doc.features.iter().all(|f| !f.param_names.contains(&name)), "{name} is taken again");
    let e = refused(&mut s, "tolerance.study.evaluate", json!({"study": "Fit"}));
    assert!(e.contains(&format!("variables[0] (`Housing`): parameter `{name}` not found")), "{e}");
}

#[test]
fn one_undo_takes_back_one_edit_of_a_study() {
    let mut s = crate::session();
    exec(&mut s, "tolerance.study.create", fit(json!({"nominal": 30})));
    let model = s.model.state();
    // One edit of several changes is one step.
    let changed = edit(
        &mut s,
        "Fit",
        json!([
            {"op": "rename", "name": "Loose fit"},
            {"op": "add_variable", "variable": {"name": "Shim", "nominal": 0.25, "tolerance": 0}, "at": 0},
            {"op": "edit_closing_dimension", "closing_dimension": "gap", "set": {
                "equation": {"kind": "linear", "terms": [{"variable": "housing"}, {"variable": "Insert", "coefficient": -1}, {"variable": "Shim", "coefficient": -1}]},
                "requirement": null
            }},
            {"op": "edit_variable", "variable": "housing", "set": {"name": "Case", "plus": 0.5}}
        ]),
    );
    assert_eq!(changed["changed"], json!(["shim", "gap", "housing"]));
    let r = evaluate(&mut s, "Loose fit");
    assert_eq!((gap(&r), r["closing_dimensions"][0].get("requirement")), ((0.25, -0.125), None));
    // The id outlives the new name and the new place, and the deviation that was not given stays.
    assert_eq!((&r["inputs"][1]["id"], &r["inputs"][1]["variable"]), (&json!("housing"), &json!("Case")));
    assert_eq!((&r["inputs"][1]["plus"], &r["inputs"][1]["minus"]), (&json!(0.5), &json!(-0.25)));
    // An edit that changes nothing is no step of its own.
    edit(&mut s, "Loose fit", json!([{"op": "move", "row": "shim", "to": 0}]));
    exec(&mut s, "edit.undo", json!({}));
    assert_eq!(gap(&evaluate(&mut s, "Fit")).0, 0.5);
    exec(&mut s, "edit.redo", json!({}));
    assert_eq!(gap(&evaluate(&mut s, "Loose fit")).0, 0.25);
    exec(&mut s, "tolerance.study.remove", json!({"study": "Loose fit"}));
    assert!(s.doc.tolerance_studies.is_empty());
    for left in [1, 1, 0] {
        exec(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.tolerance_studies.len(), left);
    }
    assert!(std::sync::Arc::ptr_eq(&model, &s.model.state()), "a study evaluates nothing in the model");
}

#[test]
fn a_copy_is_a_study_of_its_own() {
    let mut s = crate::session();
    let made = exec(&mut s, "tolerance.study.create", fit(json!({"nominal": 30})));
    let copy = exec(&mut s, "tolerance.study.create", json!({"copy_of": "Fit"}));
    assert_eq!((&copy["name"], &copy["variables"]), (&json!("Fit (2)"), &made["variables"]));
    assert_ne!(copy["study"], made["study"]);
    edit(&mut s, "Fit (2)", json!([{"op": "edit_variable", "variable": "housing", "set": {"nominal": 31}}]));
    assert_eq!((gap(&evaluate(&mut s, "Fit")).0, gap(&evaluate(&mut s, "Fit (2)")).0), (0.5, 1.5));
    let names: Vec<_> = exec(&mut s, "tolerance.study.list", json!({}))["studies"].as_array().unwrap().iter().map(|t| t["name"].clone()).collect();
    assert_eq!(names, ["Fit", "Fit (2)"]);
}

#[test]
fn saving_a_study_refuses_what_it_could_not_evaluate() {
    let mut s = crate::session();
    exec(&mut s, "parameters.add", json!({"name": "tilt", "expression": "30 deg"}));
    exec(&mut s, "tolerance.study.create", fit(json!({"nominal": 30})));
    let mut unnamed = fit(json!({"nominal": 30}));
    unnamed.as_object_mut().unwrap().remove("name");
    assert_eq!(exec(&mut s, "tolerance.study.create", unnamed.clone())["name"], "Tolerance Study 1");
    let with = |pointer: &str, value: Value| {
        let mut p = unnamed.clone();
        *p.pointer_mut(pointer).unwrap() = value;
        p
    };
    let row = |value: Value| with("/variables/0", value);
    let mut taken = unnamed.clone();
    taken["name"] = json!("Fit ");
    for (p, why) in [
        (taken, "there is already a tolerance study `Fit`"),
        (json!({}), "give `variables` and `closing_dimensions`, or `copy_of`"),
        (json!({"copy_of": "Gone"}), "no tolerance study `Gone`"),
        (row(json!({"name": "Housing", "expression": "tilt", "tolerance": 0})), "variables[0] (`Housing`): parameter `tilt` must be a length"),
        (row(json!({"name": "Housing", "tolerance": 0})), "variables[0] (`Housing`): give exactly one of `nominal`"),
        (row(json!({"name": "Housing", "nominal": 1, "expression": "1 mm", "tolerance": 0})), "give exactly one of `nominal`"),
        // A forgotten tolerance would look like a perfect part.
        (row(json!({"name": "Housing", "nominal": 1})), "variables[0] (`Housing`): give `tolerance`, or `plus` and `minus`"),
        (row(json!({"name": "Housing", "id": "a b", "nominal": 1, "tolerance": 0})), "variables[0] (`Housing`): `id` must have"),
        (row(json!({"name": "Housing", "id": "insert", "nominal": 1, "tolerance": 0})), "`insert`"),
        (with("/variables/0/nominal", json!(1e9)), "variables[0] (`Housing`): `nominal` must be finite and below 1e9"),
        (with("/variables/0/tolerance", json!(1e9)), "variables[0] (`Housing`): `-1000000000 mm` must be finite and below 1e9"),
        (with("/variables", json!(vec![json!({"name": "a", "nominal": 1, "tolerance": 0}); 257])), "`variables` accepts at most 256 items"),
        (
            with("/closing_dimensions/0/equation/terms/1/variable", json!("Insrt")),
            "closing_dimensions[0] (`Gap`): terms[1]: the study has no variable `Insrt`",
        ),
        (with("/closing_dimensions/0/requirement", json!({"min": 1, "max": 0})), "closing_dimensions[0] (`Gap`): `requirement`"),
    ] {
        let e = refused(&mut s, "tolerance.study.create", p);
        assert!(e.contains(why), "{why}: {e}");
    }
    let many: Vec<Value> = (0..1001).map(|_| json!({"op": "rename", "name": "x"})).collect();
    for (changes, why) in [
        (json!([]), "`changes` must contain 1 to 1000"),
        (json!(many), "`changes` must contain 1 to 1000"),
        (json!([{"op": "rename", "name": "Tolerance Study 1"}]), "changes[0]: there is already"),
        (
            json!([{"op": "rename", "name": "New"}, {"op": "remove_variable", "variable": "insert"}]),
            "changes[1]: `Insert` is in the equation of closing dimension `Gap`",
        ),
        (json!([{"op": "remove_closing_dimension", "closing_dimension": "gap"}]), "`closing_dimensions` must contain at least 1"),
        (json!([{"op": "edit_variable", "variable": "Gone", "set": {}}]), "changes[0]: the study has no variable `Gone`"),
        (json!([{"op": "edit_variable", "variable": "insert", "set": {"tolerance": 1, "plus": 1}}]), "variables[1] (`Insert`): give `tolerance` or"),
        (
            json!([{"op": "edit_variable", "variable": "insert", "set": {"name": "Housing"}}]),
            "variables[1] (`Housing`): variables[0] has the same name",
        ),
        (json!([{"op": "edit_variable", "variable": "insert", "set": {"nominel": 1}}]), "nominel"),
    ] {
        let e = refused(&mut s, "tolerance.study.edit", json!({"study": "Fit", "changes": changes}));
        assert!(e.contains(why), "{why}: {e}");
    }
    for (command, p, why) in [
        ("tolerance.study.inspect", json!({"study": "Gone"}), "no tolerance study `Gone`"),
        ("tolerance.study.remove", json!({"study": 999_999}), "no tolerance study `999999`"),
        ("tolerance.study.evaluate", json!({"study": "Fit", "variables": []}), "give a saved `study`, or"),
        ("tolerance.study.evaluate", json!({}), "give a saved `study`, or"),
    ] {
        let e = refused(&mut s, command, p);
        assert!(e.contains(why), "{e}");
    }
    let full = s.doc.tolerance_studies[0].clone();
    std::sync::Arc::make_mut(&mut s.doc).tolerance_studies = vec![full; solidcraft_doc::tolerance_study::MAX_STUDIES];
    let e = refused(&mut s, "tolerance.study.create", unnamed);
    assert!(e.contains("at most 200 tolerance studies"), "{e}");
}

/// Study Fit with cases `cases`.
fn fit_with(housing: Value, cases: Value) -> Value {
    let mut study = fit(housing);
    study["cases"] = cases;
    study
}

fn in_case(s: &mut Session, study: &str, case: &str) -> Value {
    exec(s, "tolerance.study.evaluate", json!({"study": study, "case": case}))
}

/// The concept's example: 30 ±0.3 less 29.6 ±0.4 mm is -0.3 to 1.1 mm. With an insert of ±0.2 mm it is
/// -0.1 to 0.9 mm: the maximum of 1 is met, the minimum of 0 is missed by 0.1. A longer housing then
/// moves both.
#[test]
fn a_case_changes_what_it_names_and_follows_the_study_in_the_rest() {
    let mut s = crate::session();
    let made = exec(
        &mut s,
        "tolerance.study.create",
        json!({
            "name": "Insert in housing",
            "variables": [
                {"id": "housing", "name": "Housing span", "nominal": 30, "tolerance": 0.3},
                {"id": "insert", "name": "Insert", "nominal": 29.6, "tolerance": 0.4}
            ],
            "closing_dimensions": [{
                "id": "gap",
                "name": "Assembly gap",
                "equation": {"kind": "linear", "terms": [{"variable": "housing"}, {"variable": "insert", "coefficient": -1}]},
                "requirement": {"min": 0, "max": 1}
            }],
            "cases": [{"name": "Tighter insert", "changes": [{"variable": "insert", "tolerance": 0.2}]}]
        }),
    );
    assert_eq!(made["cases"], json!([{"id": "tighter_insert", "name": "Tighter insert"}]));
    let mut s = reopened(&s);
    let range = |r: &Value| {
        let d = &r["closing_dimensions"][0];
        let limits: Vec<_> = d["violations"].as_array().unwrap().iter().map(|v| v["limit"].as_str().unwrap().to_string()).collect();
        (d["min"].as_f64().unwrap(), d["max"].as_f64().unwrap(), limits)
    };
    let is = |r: &Value, min: f64, max: f64, limits: &[&str]| {
        let (a, b, found) = range(r);
        assert!((a - min).abs() < 1e-12 && (b - max).abs() < 1e-12 && found == limits, "{r:#}");
    };
    is(&evaluate(&mut s, "Insert in housing"), -0.3, 1.1, &["min", "max"]);
    let r = in_case(&mut s, "Insert in housing", "Tighter insert");
    is(&r, -0.1, 0.9, &["min"]);
    assert_eq!((&r["case"]["id"], &r["inputs"][1]["plus"]), (&json!("tighter_insert"), &json!(0.2)));
    assert_ne!(r["input_checksum"], evaluate(&mut s, "Insert in housing")["input_checksum"]);
    edit(&mut s, "Insert in housing", json!([{"op": "edit_variable", "variable": "housing", "set": {"nominal": 30.1}}]));
    is(&evaluate(&mut s, "Insert in housing"), -0.2, 1.2, &["min", "max"]);
    is(&in_case(&mut s, "Insert in housing", "tighter_insert"), 0.0, 1.0, &[]);

    // Two cases share the study; an edit of one stays in it, and undo and redo take it back and forth.
    let second = json!({"name": "Rough", "changes": [{"variable": "Insert", "nominal": 29, "tolerance": 0.5}]});
    edit(&mut s, "Insert in housing", json!([{"op": "add_case", "case": second, "at": 0}]));
    let before = in_case(&mut s, "Insert in housing", "tighter_insert");
    edit(
        &mut s,
        "Insert in housing",
        json!([{"op": "edit_case", "case": "Rough", "set": {"changes": [{"variable": "insert", "expression": "29.1 mm"}]}}]),
    );
    let rough = |s: &mut Session| gap(&in_case(s, "Insert in housing", "rough")).0;
    assert!((rough(&mut s) - 1.0).abs() < 1e-12);
    assert_eq!(in_case(&mut s, "Insert in housing", "tighter_insert"), before);
    exec(&mut s, "edit.undo", json!({}));
    assert!((rough(&mut s) - 1.1).abs() < 1e-12);
    exec(&mut s, "edit.redo", json!({}));
    assert!((rough(&mut s) - 1.0).abs() < 1e-12);
    // A copy has the cases too, with their ids.
    let copy = exec(&mut s, "tolerance.study.create", json!({"copy_of": "Insert in housing", "name": "Copy"}));
    assert_eq!(copy["cases"], json!([{"id": "rough", "name": "Rough"}, {"id": "tighter_insert", "name": "Tighter insert"}]));
    let e = refused(
        &mut s,
        "tolerance.study.edit",
        json!({"study": "Copy", "changes": [
            {"op": "edit_closing_dimension", "closing_dimension": "gap", "set": {"equation": {"kind": "linear", "terms": [{"variable": "housing"}]}}},
            {"op": "remove_variable", "variable": "insert"}
        ]}),
    );
    assert!(e.contains("changes[1]: case `Rough` changes `Insert`"), "{e}");
}

/// As designed the gap is 30 - 29.5 = 0.5; in row Long it is 40 - 29.5 = 10.5.
#[test]
fn a_case_reads_parameters_and_drawing_dimensions_in_its_configuration() {
    let (mut s, dimension) = linked_design();
    exec(&mut s, "config.configure", json!({"params": ["span"]}));
    exec(&mut s, "config.row", json!({"name": "Long", "values": {"span": "40 mm"}}));
    for housing in [json!({"expression": "span"}), json!({"drawing_dimension": dimension})] {
        exec(&mut s, "tolerance.study.create", fit_with(housing, json!([{"name": "Long box", "configuration": "Long"}])));
        let before = s.doc.clone();
        let mut again = reopened(&s);
        for s in [&mut s, &mut again] {
            assert_eq!(gap(&evaluate(s, "Fit")).0, 0.5);
            let r = in_case(s, "Fit", "Long box");
            assert_eq!((gap(&r).0, &r["configuration"]["name"], &r["inputs"][0]["nominal"]), (10.5, &json!("Long"), &json!(40.0)));
            let shown = exec(s, "tolerance.study.inspect", json!({"study": "Fit", "case": "long_box"}));
            assert_eq!((&shown["variables"][0]["nominal"], &shown["cases"][0]["state"]), (&json!(40.0), &json!("linked")));
        }
        assert!(std::sync::Arc::ptr_eq(&before, &s.doc), "the design stays as it is");
        // A renamed row is followed; a removed one is named with its case, and the study itself goes on.
        exec(&mut s, "config.row", json!({"name": "Long", "rename": "XL"}));
        assert_eq!(in_case(&mut s, "Fit", "Long box")["configuration"]["name"], "XL");
        exec(&mut s, "config.row", json!({"name": "XL", "delete": true}));
        let e = refused(&mut s, "tolerance.study.evaluate", json!({"study": "Fit", "case": "Long box"}));
        assert!(e.contains("study `Fit`, case `Long box`: configuration") && e.contains("no longer in the design"), "{e}");
        assert_eq!(exec(&mut s, "tolerance.study.list", json!({}))["studies"][0]["lost_cases"], 1);
        assert_eq!(exec(&mut s, "tolerance.study.inspect", json!({"study": "Fit"}))["cases"][0]["state"], "lost");
        assert_eq!(gap(&evaluate(&mut s, "Fit")).0, 0.5);
        exec(&mut s, "tolerance.study.remove", json!({"study": "Fit"}));
        exec(&mut s, "config.row", json!({"name": "Long", "values": {"span": "40 mm"}}));
    }
    // A view fixed to the case's own row shows the state the case is read in.
    let fixed = dimensioned(&mut s, json!({"configuration": "Long"}));
    let case = json!([{"name": "Long box", "configuration": "Long", "changes": [{"variable": "housing", "drawing_dimension": fixed}]}]);
    exec(&mut s, "tolerance.study.create", fit_with(json!({"nominal": 30}), case));
    assert_eq!(gap(&in_case(&mut s, "Fit", "Long box")).0, 10.5);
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
    let mut dimension = |pose: Value| {
        let view = json!({"sheet": "Sheet 1", "view": "top", "scale": "1:1", "position_mm": [150, 150], "pose": pose});
        let view = exec(&mut s, "drawing.view.base", view);
        let kind = json!({"linear": {"a": [0, 0, 2], "b": {"point": [0, 40, 2], "path": [leaf]}, "direction": "vertical"}});
        let made = exec(&mut s, "drawing.dimension.add", json!({"view": view["view"], "kind": kind}));
        json!({"drawing": drawing, "dimension": made["dimension"]})
    };
    let turned = |degrees: f64| json!([{"joint": "Hinge", "values": [degrees]}]);
    let (free, fixed) = (dimension(json!("designed")), dimension(turned(90.0)));
    exec(&mut s, "drawing.close", json!({}));
    let study = |from: &Value| {
        json!({
            "name": "Reach",
            "variables": [{"name": "Reach", "drawing_dimension": from, "tolerance": 0.5}],
            "closing_dimensions": [{"name": "Total", "equation": {"kind": "linear", "terms": [{"variable": "Reach"}]}}],
            "cases": [
                {"name": "Open", "pose": turned(90.0), "changes": [{"variable": "Reach", "drawing_dimension": fixed}]},
                {"name": "Half", "pose": turned(45.0)},
                {"name": "Mixed", "pose": turned(45.0), "changes": [{"variable": "Reach", "drawing_dimension": fixed}]}
            ]
        })
    };
    let e = refused(&mut s, "tolerance.study.create", study(&fixed));
    assert!(e.contains("variables[0] (`Reach`)") && e.contains("fixed to another configuration, position"), "{e}");
    exec(&mut s, "tolerance.study.create", study(&free));
    let placed = s.doc.occurrences.clone();
    let mut s = reopened(&s);
    // The joint solve places parts to within a nanometre or so.
    let about = |r: &Value, want: f64| assert!((gap(r).0 - want).abs() < 1e-6, "{want}: {r:#}");
    about(&evaluate(&mut s, "Reach"), 40.0);
    // 20 + 20 cos 45° - 2 sin 45° = 20 + 18 / √2.
    about(&in_case(&mut s, "Reach", "Half"), 20.0 + 18.0 / 2f64.sqrt());
    let open = in_case(&mut s, "Reach", "Open");
    about(&open, 18.0);
    let angle = open["joints"][0]["values"][0].as_f64().unwrap();
    assert!((angle - 90.0).abs() < 1e-9 && s.doc.occurrences == placed, "{angle}");
    let e = refused(&mut s, "tolerance.study.evaluate", json!({"study": "Reach", "case": "Mixed"}));
    assert!(e.contains("study `Reach`, case `Mixed`: variables[0] (`Reach`)") && e.contains("fixed to another"), "{e}");

    exec(&mut s, "joint.delete", json!({"joint": "Hinge"}));
    let e = refused(&mut s, "tolerance.study.evaluate", json!({"study": "Reach", "case": "Half"}));
    assert!(e.contains("case `Half`: the design no longer has joint"), "{e}");
    about(&evaluate(&mut s, "Reach"), 40.0);
}

#[test]
fn a_refused_case_is_named() {
    let (mut s, _) = linked_design();
    let housing = json!({"expression": "span"});
    for (cases, why) in [
        (json!([{"name": "Short", "configuration": "Shrt"}]), "cases[0] (`Short`): no configuration `Shrt`"),
        (json!([{"name": "Open", "pose": [{"joint": "Hinge", "values": [90]}]}]), "cases[0] (`Open`): "),
        (json!([{"name": "A", "changes": [{"variable": "Gone", "tolerance": 0}]}]), "cases[0] (`A`): changes[0]: the study has no variable `Gone`"),
        (json!([{"name": "A", "changes": [{"variable": "insert"}]}]), "cases[0] (`A`): changes[0]: give variable `insert`"),
        (json!([{"name": "A", "changes": [{"variable": "insert", "expression": "gone"}]}]), "cases[0] (`A`): changes[0]: parameter `gone` not found"),
        (json!([{"name": "A"}, {"name": "A "}]), "cases[1] (`A`): cases[0] has the same name"),
        (json!((0..65).map(|i| json!({"name": format!("{i}")})).collect::<Vec<_>>()), "`cases` accepts at most 64 items"),
    ] {
        let e = refused(&mut s, "tolerance.study.create", fit_with(housing.clone(), cases));
        assert!(e.contains(why), "{why}: {e}");
    }
    exec(&mut s, "tolerance.study.create", fit_with(housing, json!([{"name": "Same"}])));
    for (command, p, why) in [
        ("tolerance.study.evaluate", json!({"study": "Fit", "case": "Gone"}), "the study has no case `Gone`"),
        ("tolerance.study.inspect", json!({"study": "Fit", "case": "Gone"}), "the study has no case `Gone`"),
        ("tolerance.study.evaluate", json!({"case": "Same"}), "give a saved `study`"),
    ] {
        let e = refused(&mut s, command, p);
        assert!(e.contains(why), "{e}");
    }
}
