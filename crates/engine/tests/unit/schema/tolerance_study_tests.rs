use serde_json::Value;
use solidcraft_derive::json;

use super::{ToleranceStudyParams, ToleranceStudyReply};
use crate::schema::tests::{assert_keys, conforms, session_at};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

fn request(limits: &Value, requirement: &Value) -> Value {
    json!({"definition": {
        "name": "Pin in bore",
        "variables": [
            {"id": "bore", "name": "Bore", "nominal": {"expression": "10 mm"}, "limits": {"deviations": {"lower": "0 mm", "upper": "0.03 mm"}}},
            {"id": "pin", "nominal": {"expression": "10 mm"}, "limits": limits}
        ],
        "measures": [{
            "id": "play",
            "equation": {"linear": [{"variable": "bore", "factor": 1}, {"variable": "pin", "factor": -1}], "constant": "0 mm"},
            "requirement": requirement,
            "reading": "diametral"
        }]
    }})
}

#[test]
fn schema_and_the_key_check_agree() {
    assert_keys(input_schema_for::<ToleranceStudyParams>(), &["case", "definition", "study"]);
}

#[test]
fn tolerance_study_replies_with_its_schema() {
    let (input, output) = (input_schema_for::<ToleranceStudyParams>(), output_schema_for::<ToleranceStudyReply>());
    let (input, output) = (input.as_value(), output.as_value());
    for limits in [json!("exact"), json!({"sizes": {"lower": "9.98 mm", "upper": "10.01 mm"}})] {
        for requirement in [json!({"lower": "0 mm", "upper": "0.03 mm", "target": "0.01 mm"}), json!({"lower": "-1 mm"}), json!(null)] {
            let p = request(&limits, &requirement);
            assert!(conforms(input, input, &p), "{p} doesn't match {input}");
            let r = session_at(ParamCheck::Warn).execute("tolerance.study.evaluate", &p).unwrap();
            assert!(conforms(output, output, &r), "{r} doesn't match {output}");
            assert!(r.get("param_warnings").is_none(), "{r}");
            session_at(ParamCheck::Strict).execute("tolerance.study.evaluate", &p).unwrap();
        }
    }
}

/// `inspect.tolerance_stack` ignores a field it does not know unless keys are checked strictly. Here
/// that would leave a limit unchecked, so it is refused in every mode, at every level.
#[test]
fn an_unknown_field_is_refused_in_every_mode() {
    let base = request(&json!("exact"), &json!({"lower": "0 mm"}));
    for level in ParamCheck::ALL {
        for pointer in ["", "/definition", "/definition/variables/0", "/definition/measures/0", "/definition/measures/0/requirement"] {
            let mut p = base.clone();
            p.pointer_mut(pointer).unwrap()["max_clearance"] = json!("1 mm");
            let e = session_at(level).execute("tolerance.study.evaluate", &p).unwrap_err().to_string();
            assert!(e.contains("max_clearance"), "{pointer}: {e}");
        }
    }
}

/// What cannot be read is named with its place in every mode. A missing field is reworded for every
/// command; a field or a kind of limits that is not known has only what this one says.
#[test]
fn what_cannot_be_read_is_named_with_its_place_in_every_mode() {
    let base = request(&json!("exact"), &json!({"lower": "0 mm"}));
    let no_limits = json!({"id": "pin", "nominal": {"expression": "10 mm"}});
    for (pointer, value, place) in [
        ("/definition/variables/1", no_limits, "`definition.variables[1].limits` is required"),
        ("/definition/variables/1/limits", json!({"tolerance": "0.1 mm"}), "`definition.variables[1].limits"),
        ("/definition/measures/0/requirement", json!({"lower": "0 mm", "maximum": "1 mm"}), "`definition.measures[0].requirement"),
    ] {
        let mut p = base.clone();
        *p.pointer_mut(pointer).unwrap() = value;
        for level in ParamCheck::ALL {
            let e = session_at(level).execute("tolerance.study.evaluate", &p).unwrap_err().to_string();
            assert!(e.contains(place), "{level:?}, {pointer}: {e}");
        }
    }
}

/// Each saved-study command's reply matches its schema, and what `inspect` shows can be saved again.
#[test]
fn the_saved_study_commands_reply_with_their_schemas() {
    use crate::schema::tolerance_study_saved as saved;
    assert_keys(input_schema_for::<saved::ToleranceStudyCreateParams>(), &["cases", "copy_of", "definition", "name"]);
    assert_keys(input_schema_for::<saved::ToleranceStudyEditParams>(), &["changes", "study"]);
    assert_keys(input_schema_for::<saved::ToleranceStudyKeyParams>(), &["study"]);
    assert_keys(input_schema_for::<saved::ToleranceStudyInspectParams>(), &["case", "study"]);
    let mut s = session_at(ParamCheck::Strict);
    s.execute("parameters.add", &json!({"name": "bore", "expression": "10 mm"})).unwrap();
    let mut study = request(&json!({"sizes": {"lower": "9.98 mm", "upper": "10.01 mm"}}), &json!({"lower": "-1 mm", "target": "0.01 mm"}));
    study["definition"]["variables"][0]["nominal"] = json!({"expression": "bore"});
    study["cases"] = json!([{"id": "wide", "configuration": "Wide", "changes": [{"variable": "pin", "nominal": {"expression": "9.99 mm"}}]}]);
    s.execute("config.configure", &json!({"params": ["bore"]})).unwrap();
    s.execute("config.row", &json!({"name": "Wide", "values": {"bore": "11 mm"}})).unwrap();
    let mut run = |command: &str, p: Value, schema: schemars::Schema| {
        let r = s.execute(command, &p).unwrap_or_else(|e| panic!("{command}: {e}"));
        assert!(conforms(schema.as_value(), schema.as_value(), &r), "{command}: {r}");
        r
    };
    let id = run("tolerance.study.create", study, output_schema_for::<saved::ToleranceStudyNamed>())["study"].clone();
    let changes = json!([{"op": "rename", "name": "Fit"}, {"op": "edit_measure", "measure": "play", "set": {"reading": null}}]);
    run("tolerance.study.edit", json!({"study": id, "changes": changes}), output_schema_for::<saved::ToleranceStudyEdited>());
    run("tolerance.study.list", json!({}), output_schema_for::<saved::ToleranceStudyListed>());
    let mut shown = run("tolerance.study.inspect", json!({"study": "Fit"}), output_schema_for::<saved::ToleranceStudyInspected>());
    run("tolerance.study.evaluate", json!({"study": "Fit"}), output_schema_for::<ToleranceStudyReply>());
    for (command, schema) in [
        ("tolerance.study.inspect", output_schema_for::<saved::ToleranceStudyInspected>()),
        ("tolerance.study.evaluate", output_schema_for::<ToleranceStudyReply>()),
    ] {
        run(command, json!({"study": "Fit", "case": "wide"}), schema);
    }
    run("tolerance.study.remove", json!({"study": id}), output_schema_for::<saved::ToleranceStudyNamed>());
    let definition = shown["definition"].take();
    run("tolerance.study.create", json!({"definition": definition}), output_schema_for::<saved::ToleranceStudyNamed>());
    assert_eq!(
        run("tolerance.study.inspect", json!({"study": "Fit"}), output_schema_for::<saved::ToleranceStudyInspected>())["definition"],
        definition
    );
}

/// An id is written as a number while it is numbered, as the studies of today's designs are, and as text
/// otherwise. Every reply that names a study takes both.
#[test]
fn a_study_id_that_is_text_matches_the_reply_schemas() {
    use crate::schema::parameters::ParamUsersResult;
    use crate::schema::tolerance_study_saved as saved;
    let mut s = session_at(ParamCheck::Strict);
    s.execute("parameters.add", &json!({"name": "bore", "expression": "10 mm"})).unwrap();
    let mut study = request(&json!("exact"), &json!({"lower": "0 mm"}));
    study["definition"]["variables"][0]["nominal"] = json!({"expression": "bore"});
    assert!(s.execute("tolerance.study.create", &study).unwrap()["study"].is_u64());
    let id = solidcraft_doc::ids::ObjectId::from_random_bits(7);
    std::sync::Arc::make_mut(&mut s.doc).tolerance_studies[0].id = id;
    let text = json!(id.encode());
    let changes = json!([{"op": "rename", "name": "Fit"}]);
    for (command, p, at, schema) in [
        ("tolerance.study.list", json!({}), "/studies/0/study", output_schema_for::<saved::ToleranceStudyListed>()),
        ("tolerance.study.inspect", json!({"study": text}), "/study", output_schema_for::<saved::ToleranceStudyInspected>()),
        ("tolerance.study.evaluate", json!({"study": text}), "/study", output_schema_for::<ToleranceStudyReply>()),
        ("tolerance.study.edit", json!({"study": text, "changes": changes}), "/study", output_schema_for::<saved::ToleranceStudyEdited>()),
        ("parameters.users", json!({"name": "bore"}), "/users/0/study", output_schema_for::<ParamUsersResult>()),
        ("tolerance.study.remove", json!({"study": text}), "/study", output_schema_for::<saved::ToleranceStudyNamed>()),
    ] {
        let r = s.execute(command, &p).unwrap_or_else(|e| panic!("{command}: {e}"));
        assert_eq!(r.pointer(at), Some(&text), "{command}: {r}");
        assert!(conforms(schema.as_value(), schema.as_value(), &r), "{command}: {r}");
    }
}
