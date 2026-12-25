use serde_json::Value;
use solidcraft_derive::json;

use super::{ToleranceStudyParams, ToleranceStudyReply};
use crate::schema::tests::{assert_keys, conforms, session_at};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

fn request(requirement: &Value) -> Value {
    json!({
        "variables": [{"name": "Bore", "nominal": 10, "plus": 0.03, "minus": 0}, {"name": "Pin", "nominal": 10, "tolerance": 0.01}],
        "closing_dimensions": [{
            "name": "Play",
            "equation": {"kind": "linear", "terms": [{"variable": "Bore"}, {"variable": "Pin", "coefficient": -1}]},
            "requirement": requirement
        }]
    })
}

#[test]
fn schema_and_the_key_check_agree() {
    assert_keys(input_schema_for::<ToleranceStudyParams>(), &["case", "closing_dimensions", "study", "variables"]);
}

#[test]
fn tolerance_study_replies_with_its_schema() {
    let schema = output_schema_for::<ToleranceStudyReply>();
    let schema = schema.as_value();
    for requirement in [json!({"min": 0, "max": 0.03}), json!({"min": -1}), json!(null)] {
        let r = session_at(ParamCheck::Warn).execute("tolerance.study.evaluate", &request(&requirement)).unwrap();
        assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
        assert!(r.get("param_warnings").is_none(), "{r}");
        session_at(ParamCheck::Strict).execute("tolerance.study.evaluate", &request(&requirement)).unwrap();
    }
    let mut misspelt = request(&json!({"min": 0}));
    misspelt["unit"] = json!("mm");
    let r = session_at(ParamCheck::Warn).execute("tolerance.study.evaluate", &misspelt).unwrap();
    assert!(r["param_warnings"][0].as_str().unwrap().contains("unit"), "{r}");
    assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
    assert!(session_at(ParamCheck::Strict).execute("tolerance.study.evaluate", &misspelt).is_err());
}

/// Each saved-study command's reply matches its schema.
#[test]
fn the_saved_study_commands_reply_with_their_schemas() {
    use crate::schema::tolerance_study_saved as saved;
    assert_keys(input_schema_for::<saved::ToleranceStudyCreateParams>(), &["cases", "closing_dimensions", "copy_of", "name", "variables"]);
    assert_keys(input_schema_for::<saved::ToleranceStudyEditParams>(), &["changes", "study"]);
    assert_keys(input_schema_for::<saved::ToleranceStudyKeyParams>(), &["study"]);
    assert_keys(input_schema_for::<saved::ToleranceStudyInspectParams>(), &["case", "study"]);
    let mut s = session_at(ParamCheck::Strict);
    s.execute("parameters.add", &json!({"name": "bore", "expression": "10 mm"})).unwrap();
    let mut study = request(&json!({"min": 0}));
    study["variables"][0] = json!({"name": "Bore", "expression": "bore", "plus": 0.03});
    study["cases"] = json!([{"name": "Wide", "configuration": "Wide", "changes": [{"variable": "Pin", "expression": "9.9 mm", "tolerance": 0}]}]);
    s.execute("config.configure", &json!({"params": ["bore"]})).unwrap();
    s.execute("config.row", &json!({"name": "Wide", "values": {"bore": "11 mm"}})).unwrap();
    let mut run = |command: &str, p: Value, schema: schemars::Schema| {
        let r = s.execute(command, &p).unwrap_or_else(|e| panic!("{command}: {e}"));
        assert!(conforms(schema.as_value(), schema.as_value(), &r), "{command}: {r}");
        r
    };
    let id = run("tolerance.study.create", study, output_schema_for::<saved::ToleranceStudyCreated>())["study"].clone();
    let changes =
        json!([{"op": "rename", "name": "Fit"}, {"op": "edit_closing_dimension", "closing_dimension": "play", "set": {"requirement": null}}]);
    run("tolerance.study.edit", json!({"study": id, "changes": changes}), output_schema_for::<saved::ToleranceStudyEdited>());
    run("tolerance.study.list", json!({}), output_schema_for::<saved::ToleranceStudyListed>());
    run("tolerance.study.inspect", json!({"study": "Fit"}), output_schema_for::<saved::ToleranceStudyInspected>());
    run("tolerance.study.evaluate", json!({"study": "Fit"}), output_schema_for::<ToleranceStudyReply>());
    run("tolerance.study.inspect", json!({"study": "Fit", "case": "wide"}), output_schema_for::<saved::ToleranceStudyInspected>());
    run("tolerance.study.evaluate", json!({"study": "Fit", "case": "wide"}), output_schema_for::<ToleranceStudyReply>());
    run("tolerance.study.remove", json!({"study": id}), output_schema_for::<saved::ToleranceStudyRemoved>());
}
