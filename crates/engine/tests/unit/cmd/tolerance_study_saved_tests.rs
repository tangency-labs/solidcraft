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

fn inspect(s: &mut Session, study: &str) -> Value {
    exec(s, "tolerance.study.inspect", json!({"study": study}))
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

/// The box's length, dimensioned in a new drawing on a front view with the settings `view`: a nominal
/// size.
fn dimensioned(s: &mut Session, view: Value) -> Value {
    exec(s, "drawing.create", json!({}));
    let drawing = json!(solidcraft_doc::ids::encode(s.drawing("test").unwrap().id));
    let mut base = json!({"sheet": "Sheet 1", "view": "front", "scale": "1:1", "position_mm": [200, 150]});
    base.as_object_mut().unwrap().extend(view.as_object().unwrap().clone());
    let view = exec(s, "drawing.view.base", base);
    let dimension = exec(s, "drawing.dimension.add", json!({"view": view["view"], "kind": {"length": {"edge": [15, 0, 20]}}}));
    exec(s, "drawing.close", json!({}));
    json!({"drawing_dimension": {"drawing": drawing, "dimension": dimension["dimension"]}})
}

fn length(text: &str) -> Value {
    json!({"expression": text})
}

fn within(text: &str) -> Value {
    json!({"deviations": {"lower": format!("-{text}"), "upper": text}})
}

/// Study Fit: the gap between a housing of nominal size `housing` ±0.25 mm and an insert of 29.5 ±0.125 mm,
/// at least 0.
fn fit(housing: Value) -> Value {
    json!({"definition": {
        "name": "Fit",
        "variables": [
            {"id": "housing", "name": "Housing span", "nominal": housing, "limits": within("0.25 mm")},
            {"id": "insert", "name": "Insert", "nominal": length("29.5 mm"), "limits": within("0.125 mm")}
        ],
        "measures": [{
            "id": "gap",
            "name": "Assembly gap",
            "equation": {"linear": [{"variable": "housing", "factor": 1}, {"variable": "insert", "factor": -1}]},
            "requirement": {"lower": "0 mm"}
        }]
    }})
}

/// The gap's nominal size and its lowest value.
fn gap(r: &Value) -> (f64, f64) {
    let m = &r["measures"][0];
    (m["nominal"].as_f64().unwrap(), m["worst_case"]["lower"].as_f64().unwrap())
}

/// 30 - 29.5 = 0.5, at least 0.5 - 0.25 - 0.125; the parameter then drives 29 mm.
#[test]
fn a_saved_study_follows_its_parameter_after_saving_and_reopening() {
    let mut s = crate::session();
    exec(&mut s, "parameters.add", json!({"name": "span", "expression": "30 mm"}));
    let made = exec(&mut s, "tolerance.study.create", fit(length("span")));
    assert_eq!((&made["variables"], &made["measures"]), (&json!(["housing", "insert"]), &json!(["gap"])));
    let mut s = reopened(&s);
    let r = exec(&mut s, "tolerance.study.evaluate", json!({"study": made["study"]}));
    assert_eq!((&r["study"], &r["name"], &r["satisfied"]), (&made["study"], &json!("Fit"), &json!(true)));
    assert_eq!(r["inputs"][0], json!({"variable": "housing", "name": "Housing span", "nominal": 30.0, "lower": -0.25, "upper": 0.25}));
    assert_eq!(gap(&r), (0.5, 0.125));
    // The same numbers have the same checksum, saved or not.
    let checksum = |r: &Value| r["input_checksum"].as_str().unwrap().to_string();
    let once = exec(&mut s, "tolerance.study.evaluate", fit(length("30 mm")));
    assert!(checksum(&r).len() == 64 && checksum(&r) == checksum(&once) && once.get("study").is_none(), "{once:#}");

    exec(&mut s, "parameters.change", json!({"name": "span", "expression": "29 mm"}));
    let now = evaluate(&mut s, "Fit");
    assert_eq!((gap(&now), &now["satisfied"]), ((-0.5, -0.875), &json!(false)));
    assert_ne!(checksum(&now), checksum(&r));
    // A rename is followed, and a parameter in use is not deleted.
    exec(&mut s, "parameters.rename", json!({"name": "span", "new_name": "width"}));
    assert_eq!(inspect(&mut s, "Fit")["definition"]["variables"][0]["nominal"], length("width"));
    let e = refused(&mut s, "parameters.delete", json!({"name": "width"}));
    assert!(e.contains("tolerance study Fit (Housing span)"), "{e}");
}

/// A typed value means the same when the design's unit changes, with its unit or without, and a formula
/// is worked out each time.
#[test]
fn expressions_keep_their_meaning_in_other_units() {
    let mut s = crate::session();
    exec(&mut s, "parameters.add", json!({"name": "span", "expression": "58 mm"}));
    let mut study = fit(length("span / 2 + 1"));
    study["definition"]["variables"][1]["limits"] = json!({"sizes": {"lower": "29.25", "upper": "29.75 mm"}});
    exec(&mut s, "tolerance.study.create", study);
    assert_eq!(gap(&evaluate(&mut s, "Fit")), (0.5, 0.0));
    let before = evaluate(&mut s, "Fit");
    exec(&mut s, "document.units", json!({"units": "in"}));
    assert_eq!(evaluate(&mut s, "Fit"), before);
}

/// The issue's own example: 80 mm less 79 mm is 1 mm, and 3 mm once the span is 82 mm.
#[test]
fn a_saved_study_reads_a_drawing_dimension_and_names_the_row_when_it_is_lost() {
    let (mut s, dimension) = linked_design();
    exec(&mut s, "parameters.change", json!({"name": "span", "expression": "80 mm"}));
    let mut study = fit(dimension.clone());
    study["definition"]["variables"][1]["nominal"] = length("79 mm");
    exec(&mut s, "tolerance.study.create", study);
    assert_eq!(gap(&evaluate(&mut s, "Fit")).0, 1.0);
    exec(&mut s, "parameters.change", json!({"name": "span", "expression": "82 mm"}));
    assert_eq!(gap(&evaluate(&mut s, "Fit")).0, 3.0);
    let shown = inspect(&mut s, "Fit");
    assert_eq!(shown["definition"]["variables"][0]["nominal"], dimension);
    assert_eq!(
        (&shown["variables"], &shown["measures"]),
        (
            &json!([{"id": "housing", "state": "linked", "nominal": 82.0}, {"id": "insert", "state": "fixed", "nominal": 79.0}]),
            &json!([{"id": "gap", "state": "fixed"}])
        )
    );

    // The body goes: the dimension stays, and what it measured is lost.
    let feature = s.doc.features.last().unwrap().id;
    exec(&mut s, "timeline.delete", json!({"feature": feature}));
    let row = inspect(&mut s, "Fit")["variables"][0].clone();
    assert!(row["state"] == "lost" && row.get("nominal").is_none(), "no earlier value: {row:#}");
    let e = refused(&mut s, "tolerance.study.evaluate", json!({"study": "Fit"}));
    assert!(e.contains("study `Fit`, row 1 `Housing span`: `nominal`: drawing `") && e.contains("drawing.dimension.repair"), "{e}");
    exec(&mut s, "edit.undo", json!({}));
    assert_eq!(gap(&evaluate(&mut s, "Fit")).0, 3.0, "undo brings the link back");

    // The drawing goes: the study stays, here and after reopening.
    exec(&mut s, "drawing.delete", json!({"drawing": dimension["drawing_dimension"]["drawing"]}));
    for s in [&mut reopened(&s), &mut s] {
        assert_eq!(exec(s, "tolerance.study.list", json!({}))["studies"][0]["lost_rows"], 1);
        let e = refused(s, "tolerance.study.evaluate", json!({"study": "Fit"}));
        assert!(e.contains("row 1 `Housing span`") && e.contains("drawing not found; choose another source or enter a value"), "{e}");
    }
    // A lost row does not hold up another change, and is repaired by choosing another source.
    edit(&mut s, "Fit", json!([{"op": "rename", "name": "Old fit"}, {"op": "edit_variable", "variable": "insert", "set": {"limits": "exact"}}]));
    let e = refused(
        &mut s,
        "tolerance.study.edit",
        json!({"study": "Old fit", "changes": [
            {"op": "edit_variable", "variable": "insert", "set": {"nominal": length("gone")}}
        ]}),
    );
    assert!(e.contains("row 2 `Insert`: `nominal`: unknown parameter `gone`"), "{e}");
    edit(&mut s, "Old fit", json!([{"op": "edit_variable", "variable": "housing", "set": {"nominal": length("span")}}]));
    assert_eq!(gap(&evaluate(&mut s, "Old fit")), (3.0, 2.75));
}

/// A suppressed feature and a view fixed to another configuration are no lost links, and no values.
#[test]
fn a_source_that_cannot_be_read_as_the_design_is_says_how_it_stands() {
    let (mut s, dimension) = linked_design();
    exec(&mut s, "tolerance.study.create", fit(dimension));
    let feature = s.doc.features.last().unwrap().id;
    exec(&mut s, "timeline.suppress", json!({"feature": feature}));
    let row = inspect(&mut s, "Fit")["variables"][0].clone();
    assert_eq!(row["state"], "suppressed", "{row:#}");
    exec(&mut s, "edit.undo", json!({}));

    exec(&mut s, "config.configure", json!({"params": ["span"]}));
    exec(&mut s, "config.row", json!({"name": "Long", "values": {"span": "40 mm"}}));
    let fixed = dimensioned(&mut s, json!({"configuration": "Long"}));
    let mut study = fit(fixed.clone());
    study["definition"]["name"] = json!("Long fit");
    let e = refused(&mut s, "tolerance.study.create", study.clone());
    assert!(e.contains("row 1 `Housing span`") && e.contains("its view keeps a configuration, position or exploded view of its own"), "{e}");
    // The other command keeps reading each view as the view shows it.
    let stack = json!({"contributors": [fixed], "trials": 1});
    assert_eq!(exec(&mut s, "inspect.tolerance_stack", stack)["nominal"], 40.0);
    // In the row the view shows, the design and the view are in one state.
    exec(&mut s, "config.activate", json!({"row": "Long"}));
    exec(&mut s, "tolerance.study.create", study);
    let r = evaluate(&mut s, "Long fit");
    assert_eq!((gap(&r).0, &r["configuration"]["name"]), (10.5, &json!("Long")));
}

/// A linked parameter slides limits past each other, and nothing of the study was touched: it can still be
/// renamed, extended and repaired. A row whose limits cross by the edit itself is refused.
#[test]
fn a_study_whose_limits_slid_past_each_other_can_still_be_edited() {
    let mut s = crate::session();
    exec(&mut s, "parameters.add", json!({"name": "play", "expression": "0.2 mm"}));
    let mut study = fit(length("30 mm"));
    study["definition"]["variables"][1]["limits"] = json!({"deviations": {"lower": "0.1 mm", "upper": "play"}});
    study["definition"]["measures"][0]["requirement"] = json!({"lower": "0 mm", "upper": "play"});
    exec(&mut s, "tolerance.study.create", study);
    exec(&mut s, "parameters.change", json!({"name": "play", "expression": "-0.2 mm"}));
    let e = refused(&mut s, "tolerance.study.evaluate", json!({"study": "Fit"}));
    assert!(e.contains("row 2 `Insert`: the lower limit (0.1)"), "{e}");

    let shim = |limits: Value| json!([{"op": "add_variable", "variable": {"id": "shim", "nominal": length("1 mm"), "limits": limits}}]);
    let crossed = json!({"deviations": {"lower": "1 mm", "upper": "0 mm"}});
    let limits =
        |lower: &str| json!([{"op": "edit_variable", "variable": "insert", "set": {"limits": {"deviations": {"lower": lower, "upper": "play"}}}}]);
    for (changes, why) in [
        (shim(crossed.clone()), "row 3 `shim`: the lower limit (1)"),
        (limits("0.3 mm"), "row 2 `Insert`: the lower limit (0.3)"),
        (
            json!([{"op": "edit_measure", "measure": "gap", "set": {"requirement": {"lower": "1 mm", "upper": "play"}}}]),
            "measure `Assembly gap`: `requirement`",
        ),
    ] {
        let e = refused(&mut s, "tolerance.study.edit", json!({"study": "Fit", "changes": changes}));
        assert!(e.contains(why), "{why}: {e}");
    }
    edit(&mut s, "Fit", json!([{"op": "rename", "name": "Slid"}, {"op": "edit_variable", "variable": "insert", "set": {"name": "Pin"}}]));
    edit(&mut s, "Slid", shim(json!("exact")));
    // Row by row: the insert first, then the requirement.
    edit(&mut s, "Slid", limits("-0.3 mm"));
    let e = refused(&mut s, "tolerance.study.evaluate", json!({"study": "Slid"}));
    assert!(e.contains("measure `Assembly gap`: `requirement`"), "{e}");
    edit(&mut s, "Slid", json!([{"op": "edit_measure", "measure": "gap", "set": {"requirement": {"lower": "play"}}}]));
    assert_eq!(evaluate(&mut s, "Slid")["satisfied"], true);
}

/// The limits of a requirement slid past each other, and only its target is changed: that is no new
/// mistake, and the new target is checked all the same. 0.5 - 0.1 = 0.4 from the target.
#[test]
fn a_new_target_is_checked_beside_limits_that_slid_past_each_other() {
    let mut s = crate::session();
    exec(&mut s, "parameters.add", json!({"name": "most", "expression": "1 mm"}));
    let mut study = fit(length("30 mm"));
    study["definition"]["measures"][0]["requirement"] = json!({"lower": "0 mm", "upper": "most"});
    exec(&mut s, "tolerance.study.create", study);
    exec(&mut s, "parameters.change", json!({"name": "most", "expression": "-1 mm"}));
    let set = |lower: &str, target: &str| {
        let requirement = json!({"lower": lower, "upper": "most", "target": target});
        json!([{"op": "edit_measure", "measure": "gap", "set": {"requirement": requirement}}])
    };
    for (changes, why) in [
        (set("0 mm", "gone"), "measure `Assembly gap`: `requirement.target`: unknown parameter `gone`"),
        (set("0.2 mm", "0.1 mm"), "measure `Assembly gap`: `requirement`: the lower limit (0.2) must be <= the upper limit (-1)"),
    ] {
        let e = refused(&mut s, "tolerance.study.edit", json!({"study": "Fit", "changes": changes}));
        assert!(e.contains(why), "{why}: {e}");
    }
    edit(&mut s, "Fit", set("0 mm", "0.1 mm"));
    exec(&mut s, "parameters.change", json!({"name": "most", "expression": "1 mm"}));
    let r = evaluate(&mut s, "Fit");
    assert_eq!((&r["satisfied"], &r["measures"][0]["target"]), (&json!(true), &json!({"value": 0.1, "distance": 0.4})));
}

/// A parameter drives a nominal size so far that its sizes are lost beside it (1e20 mm, where doubles
/// are 16384 apart). The study can still be edited, and no new row like that gets in.
#[test]
fn a_study_whose_sizes_were_lost_beside_the_nominal_can_still_be_edited() {
    let mut s = crate::session();
    exec(&mut s, "parameters.add", json!({"name": "span", "expression": "30 mm"}));
    let sizes = json!({"sizes": {"lower": "29 mm", "upper": "31 mm"}});
    let mut study = fit(length("span"));
    study["definition"]["variables"][0]["limits"] = sizes.clone();
    exec(&mut s, "tolerance.study.create", study);
    exec(&mut s, "parameters.change", json!({"name": "span", "expression": "1e20 mm"}));
    let e = refused(&mut s, "tolerance.study.evaluate", json!({"study": "Fit"}));
    assert!(e.contains("study `Fit`, row 1 `Housing span`: the nominal size (1e20) is too far from the size 29.0"), "{e}");
    edit(&mut s, "Fit", json!([{"op": "rename", "name": "Far"}, {"op": "edit_variable", "variable": "insert", "set": {"limits": "exact"}}]));
    let shim = json!([{"op": "add_variable", "variable": {"id": "shim", "nominal": length("span"), "limits": sizes}}]);
    let e = refused(&mut s, "tolerance.study.edit", json!({"study": "Far", "changes": shim}));
    assert!(e.contains("row 3 `shim`: the nominal size (1e20)"), "{e}");
    // 30 - 29.5, and at least 29 - 29.5.
    edit(&mut s, "Far", json!([{"op": "edit_variable", "variable": "housing", "set": {"nominal": length("30 mm")}}]));
    assert_eq!(gap(&evaluate(&mut s, "Far")), (0.5, -0.5));
}

/// The study has to be complete after the last change, not after each: a variable goes first and the
/// equation that named it after that. 30 - 29 = 1, at least 1 - 0.25.
#[test]
fn a_variable_can_be_removed_before_the_equation_that_names_it() {
    let mut s = crate::session();
    exec(&mut s, "tolerance.study.create", fit(length("30 mm")));
    let before = s.doc.clone();
    let remove = json!({"op": "remove_variable", "variable": "insert"});
    let name = json!({"op": "edit_measure", "measure": "gap", "set": {"name": "Play"}});
    let e = refused(&mut s, "tolerance.study.edit", json!({"study": "Fit", "changes": [remove, name]}));
    assert!(e.contains("variable `insert` is removed and still in the equation of measure `Play`: change the equation too"), "{e}");
    assert!(std::sync::Arc::ptr_eq(&before, &s.doc), "all changes or none");

    let equation = json!({"linear": [{"variable": "housing", "factor": 1}], "constant": "-29 mm"});
    let changed = edit(&mut s, "Fit", json!([remove, {"op": "edit_measure", "measure": "gap", "set": {"equation": equation}}]));
    assert_eq!(changed["changed"], json!(["insert", "gap"]));
    assert_eq!(gap(&evaluate(&mut s, "Fit")), (1.0, 0.75));
    exec(&mut s, "edit.undo", json!({}));
    // Another variable may take the place of the one removed, under its id.
    let again = json!({"op": "add_variable", "variable": {"id": "insert", "nominal": length("29 mm"), "limits": "exact"}});
    edit(&mut s, "Fit", json!([remove, again]));
    assert_eq!(gap(&evaluate(&mut s, "Fit")), (1.0, 0.75));
}

/// The other way round: a source that is lost already does not let a new mistake in, on its own row or
/// another, and is not taken up by a new row.
#[test]
fn a_lost_source_lets_no_new_mistake_in() {
    let (mut s, dimension) = linked_design();
    exec(&mut s, "tolerance.study.create", fit(dimension.clone()));
    exec(&mut s, "drawing.delete", json!({"drawing": dimension["drawing_dimension"]["drawing"]}));
    let crossed = json!({"deviations": {"lower": "1 mm", "upper": "0 mm"}});
    let add = |nominal: &Value, limits: &Value| json!([{"op": "add_variable", "variable": {"id": "shim", "nominal": nominal, "limits": limits}}]);
    let set = |variable: &str, set: Value| json!([{"op": "edit_variable", "variable": variable, "set": set}]);
    let required = json!([{"op": "edit_measure", "measure": "gap", "set": {"requirement": {"lower": "1 mm", "upper": "0 mm"}}}]);
    for (changes, why) in [
        (add(&length("1 mm"), &crossed), "row 3 `shim`: the lower limit (1)"),
        (add(&dimension, &json!("exact")), "row 3 `shim`: `nominal`: drawing"),
        (set("housing", json!({"limits": crossed})), "row 1 `Housing span`: the lower limit (1)"),
        (set("insert", json!({"limits": {"sizes": {"lower": "2 mm", "upper": "1 mm"}}})), "row 2 `Insert`: the smallest size (2)"),
        (set("insert", json!({"nominal": length("gone")})), "row 2 `Insert`: `nominal`: unknown parameter `gone`"),
        (required, "measure `Assembly gap`: `requirement`"),
    ] {
        let e = refused(&mut s, "tolerance.study.edit", json!({"study": "Fit", "changes": changes}));
        assert!(e.contains(why), "{why}: {e}");
    }
    edit(&mut s, "Fit", add(&length("1 mm"), &json!("exact")));
    edit(&mut s, "Fit", set("housing", json!({"limits": within("0.1 mm")})));
    assert_eq!(inspect(&mut s, "Fit")["variables"][0]["state"], "lost");
}

/// A feature's own parameter goes with the feature. A new dimension does not take the name a study
/// still reads.
#[test]
fn a_lost_model_parameter_is_not_taken_by_another_dimension() {
    let mut s = crate::session();
    exec(&mut s, "solid.box", json!({"length": 30, "width": 40, "height": 20, "body_name": "Box"}));
    let feature = s.doc.features.last().unwrap();
    let (id, name) = (feature.id, feature.param_names[0].clone());
    exec(&mut s, "tolerance.study.create", fit(length(&name)));
    exec(&mut s, "timeline.delete", json!({"feature": id}));
    exec(&mut s, "solid.box", json!({"length": 31, "width": 41, "height": 21, "body_name": "Other"}));
    assert!(s.doc.features.iter().all(|f| !f.param_names.contains(&name)), "{name} is taken again");
    let e = refused(&mut s, "tolerance.study.evaluate", json!({"study": "Fit"}));
    assert!(e.contains(&format!("row 1 `Housing span`: `nominal`: unknown parameter `{name}`")), "{e}");
}

#[test]
fn one_undo_takes_back_one_edit_of_a_study() {
    let mut s = crate::session();
    exec(&mut s, "tolerance.study.create", fit(length("30 mm")));
    let model = s.model.state();
    // One edit of several changes is one step.
    let shim = json!({"id": "shim", "nominal": length("0.25 mm"), "limits": "exact"});
    let equation = json!({"linear": [
        {"variable": "housing", "factor": 1}, {"variable": "insert", "factor": -1}, {"variable": "shim", "factor": -1}
    ]});
    let changed = edit(
        &mut s,
        "Fit",
        json!([
            {"op": "rename", "name": "Loose fit"},
            {"op": "add_variable", "variable": shim, "at": 0},
            {"op": "edit_measure", "measure": "gap", "set": {"equation": equation, "requirement": null}},
            {"op": "edit_variable", "variable": "housing", "set": {"name": "Case"}},
            {"op": "move_variable", "variable": "housing", "to": 9}
        ]),
    );
    assert_eq!(changed["changed"], json!(["shim", "gap", "housing"]));
    let r = evaluate(&mut s, "Loose fit");
    assert_eq!((gap(&r), &r["measures"][0]["status"]), ((0.25, -0.125), &json!("open")));
    // The id outlives the new name and the new place.
    assert_eq!((&r["inputs"][2]["variable"], &r["inputs"][2]["name"]), (&json!("housing"), &json!("Case")));
    // An edit that changes nothing is no step of its own.
    edit(&mut s, "Loose fit", json!([{"op": "move_variable", "variable": "shim", "to": 0}]));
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
    let made = exec(&mut s, "tolerance.study.create", fit(length("30 mm")));
    let copy = exec(&mut s, "tolerance.study.create", json!({"copy_of": "Fit"}));
    assert_eq!((&copy["name"], &copy["variables"]), (&json!("Fit (2)"), &made["variables"]));
    assert_ne!(copy["study"], made["study"]);
    edit(&mut s, "Fit (2)", json!([{"op": "edit_variable", "variable": "housing", "set": {"nominal": length("31 mm")}}]));
    assert_eq!((gap(&evaluate(&mut s, "Fit")).0, gap(&evaluate(&mut s, "Fit (2)")).0), (0.5, 1.5));
    let listed = exec(&mut s, "tolerance.study.list", json!({}));
    let names: Vec<_> = listed["studies"].as_array().unwrap().iter().map(|t| t["name"].clone()).collect();
    assert_eq!(names, ["Fit", "Fit (2)"]);
}

#[test]
fn saving_a_study_refuses_what_it_could_not_evaluate() {
    let mut s = crate::session();
    exec(&mut s, "parameters.add", json!({"name": "tilt", "expression": "30 deg"}));
    exec(&mut s, "tolerance.study.create", fit(length("30 mm")));
    let mut unnamed = fit(length("30 mm"));
    unnamed["definition"].as_object_mut().unwrap().remove("name");
    assert_eq!(exec(&mut s, "tolerance.study.create", unnamed.clone())["name"], "Tolerance Study 1");
    let with = |pointer: &str, value: Value| {
        let mut p = unnamed.clone();
        *p.pointer_mut(&format!("/definition{pointer}")).unwrap() = value;
        p
    };
    let mut taken = unnamed.clone();
    taken["definition"]["name"] = json!("Fit ");
    let mut both = unnamed.clone();
    both["copy_of"] = json!("Fit");
    let many: Vec<Value> = (0..257).map(|i| json!({"id": format!("v{i}"), "nominal": length("1 mm"), "limits": "exact"})).collect();
    for (p, why) in [
        (taken, "there is already a tolerance study `Fit`"),
        (json!({}), "give a `definition`, or `copy_of`"),
        (both, "give a `definition`, or `copy_of`"),
        (json!({"copy_of": "Gone"}), "no tolerance study `Gone`"),
        (with("/variables/0/nominal", length("tilt")), "row 1 `Housing span`: `nominal`: "),
        (with("/variables/0/nominal", length("gone")), "row 1 `Housing span`: `nominal`: unknown parameter `gone`"),
        (with("/variables/1/limits", json!({"deviations": {"lower": "1 mm", "upper": "0 mm"}})), "row 2 `Insert`: the lower limit (1)"),
        (with("/variables/1/id", json!("housing")), "row 2 `Insert`: another one has the id `housing`"),
        (with("/variables", json!(many)), "`variables` accepts at most 256 items"),
        (with("/measures/0/equation/linear/1/variable", json!("insrt")), "measure `Assembly gap`: row 2: variable `insrt` is not defined"),
        (with("/measures/0/requirement", json!({"lower": "1 mm", "upper": "0 mm"})), "measure `Assembly gap`: `requirement`"),
    ] {
        let e = refused(&mut s, "tolerance.study.create", p);
        assert!(e.contains(why), "{why}: {e}");
    }
    let many: Vec<Value> = (0..1001).map(|_| json!({"op": "rename", "name": "x"})).collect();
    for (changes, why) in [
        (json!([]), "`changes` must contain 1 to 1000"),
        (json!(many), "`changes` must contain 1 to 1000"),
        (json!([{"op": "rename", "name": "Tolerance Study 1"}]), "change 1, there is already"),
        (
            json!([{"op": "rename", "name": "New"}, {"op": "remove_variable", "variable": "insert"}]),
            "variable `insert` is removed and still in the equation of measure `Assembly gap`",
        ),
        (json!([{"op": "remove_measure", "measure": "gap"}]), "`measures` must contain at least 1"),
        (json!([{"op": "edit_variable", "variable": "gone", "set": {}}]), "change 1, the study has no variable with the id `gone`"),
        (
            json!([{"op": "edit_variable", "variable": "insert", "set": {"limits": {"deviations": {"lower": "1 mm", "upper": "0 mm"}}}}]),
            "row 2 `Insert`: the lower limit (1)",
        ),
        (
            json!([{"op": "edit_variable", "variable": "insert", "set": {"name": "Housing span"}}]),
            "row 2 `Housing span`: another one has the same name",
        ),
        (json!([{"op": "edit_variable", "variable": "insert", "set": {"nominel": 1}}]), "nominel"),
    ] {
        let e = refused(&mut s, "tolerance.study.edit", json!({"study": "Fit", "changes": changes}));
        assert!(e.contains(why), "{why}: {e}");
    }
    let mut both = unnamed.clone();
    both["study"] = json!("Fit");
    for (command, p, why) in [
        ("tolerance.study.inspect", json!({"study": "Gone"}), "no tolerance study `Gone`"),
        ("tolerance.study.remove", json!({"study": 999_999}), "no tolerance study `999999`"),
        ("tolerance.study.evaluate", both, "give a `definition` or a saved `study`"),
        ("tolerance.study.evaluate", json!({}), "give a `definition` or a saved `study`"),
    ] {
        let e = refused(&mut s, command, p);
        assert!(e.contains(why), "{e}");
    }
    let full = s.doc.tolerance_studies[0].clone();
    std::sync::Arc::make_mut(&mut s.doc).tolerance_studies = vec![full; solidcraft_doc::tolerance_study::MAX_STUDIES];
    let e = refused(&mut s, "tolerance.study.create", unnamed);
    assert!(e.contains("at most 200 tolerance studies"), "{e}");
}
