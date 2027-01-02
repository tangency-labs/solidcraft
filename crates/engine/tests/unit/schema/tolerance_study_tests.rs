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
    assert_keys(input_schema_for::<ToleranceStudyParams>(), &["definition", "mating_preview", "measurement_preview"]);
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

/// Every kind of process, and a prediction with and without expected failures.
#[test]
fn every_process_keeps_to_the_schemas() {
    let (input, output) = (input_schema_for::<ToleranceStudyParams>(), output_schema_for::<ToleranceStudyReply>());
    let (input, output) = (input.as_value(), output.as_value());
    for (requirement, process) in [
        (json!({"lower": "0 mm"}), json!({"normal": {"std_dev": "0.003 mm", "mean_offset": "1 um"}})),
        (json!(null), json!({"bounded": {"shape": "uniform", "lower": "9.99 mm", "upper": "10.01 mm"}})),
        (json!({"upper": "1 mm"}), json!("limits_only")),
        (json!(null), json!({"from_limits": {"shape": "triangular"}})),
    ] {
        let mut p = request(&json!({"deviations": {"lower": "0", "upper": "0.01"}}), &requirement);
        p["definition"]["variables"][0]["process"] = process;
        p["definition"]["default_process"] = json!({"normal": {"cp": 1.33}});
        assert!(conforms(input, input, &p), "{p} doesn't match {input}");
        let r = session_at(ParamCheck::Strict).execute("tolerance.study.evaluate", &p).unwrap();
        assert!(r["measures"][0]["prediction"].is_object(), "{r}");
        assert!(conforms(output, output, &r), "{r} doesn't match {output}");
    }
}

#[test]
fn shared_effects_drift_and_a_planning_factor_keep_to_the_schemas() {
    let (input, output) = (input_schema_for::<ToleranceStudyParams>(), output_schema_for::<ToleranceStudyReply>());
    let (input, output) = (input.as_value(), output.as_value());
    let mut p = request(&json!({"deviations": {"lower": "0", "upper": "0.03"}}), &json!({"lower": "0 mm"}));
    let acts_on = json!([{"variable": "bore", "factor": 1}, {"variable": "pin", "factor": -0.5}]);
    p["definition"]["shared_effects"] = json!([{"name": "Setup", "std_dev": "0.002 mm", "acts_on": acts_on}]);
    p["definition"]["variables"][0]["process"] = json!({"normal": {"std_dev": "0.005 mm", "drift": "1 um"}});
    p["definition"]["variables"][1]["process"] = json!({"from_limits": {"shift_share": 0.25}});
    p["definition"]["planning_factor"] = json!(1.5);
    assert!(conforms(input, input, &p), "{p} doesn't match {input}");
    let r = session_at(ParamCheck::Strict).execute("tolerance.study.evaluate", &p).unwrap();
    assert_eq!(r["measures"][0]["prediction"]["variance_shares"][2]["shared_effect"], "Setup");
    assert!(r["measures"][0]["planning"].is_object(), "{r}");
    assert!(conforms(output, output, &r), "{r} doesn't match {output}");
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

#[test]
fn measurement_preview_keeps_to_both_schemas() {
    let (input, output) = (input_schema_for::<ToleranceStudyParams>(), output_schema_for::<ToleranceStudyReply>());
    let (input, output) = (input.as_value(), output.as_value());
    let mut p = request(&json!("exact"), &json!(null));
    for csv in ["d\n10", "d\n9\nbad\n11"] {
        p["measurement_preview"] = json!({"variable": "bore", "column": "d", "unit": "mm", "kind": "size", "csv": csv});
        assert!(conforms(input, input, &p), "{p}");
        let r = session_at(ParamCheck::Strict).execute("tolerance.study.evaluate", &p).unwrap();
        assert!(r["measurement_preview"].is_object(), "{r}");
        assert!(conforms(output, output, &r), "{r}");
    }
    p["measurement_preview"]["fit"] = json!(true);
    for level in ParamCheck::ALL {
        assert!(session_at(level).execute("tolerance.study.evaluate", &p).is_err());
    }
}

#[test]
fn explicit_laws_have_strict_input_and_output_contracts() {
    let (input, output) = (input_schema_for::<ToleranceStudyParams>(), output_schema_for::<ToleranceStudyReply>());
    for model in [
        json!({"triangle":{"lower":"9","mode":"9.5","upper":"11"}}),
        json!({"empirical":{"variable":"bore","csv":"x\n9\n10\n11","column":"x","kind":"size","unit":"mm"}}),
        json!({"fit_normal":{"variable":"bore","csv":"x\n9\n10\n11","column":"x","kind":"size","unit":"mm"}}),
        json!({"histogram":{"breaks":["9","10","11"],"weights":[1,2]}}),
    ] {
        let mut p = request(&json!({"sizes":{"lower":"9.7","upper":"10.3"}}), &json!(null));
        p["definition"]["variables"][0]["process"] = json!({"production":model});
        assert!(conforms(input.as_value(), input.as_value(), &p), "{p}");
        let r = session_at(ParamCheck::Strict).execute("tolerance.study.evaluate", &p).unwrap();
        assert!(conforms(output.as_value(), output.as_value(), &r), "{r}");
    }
}
