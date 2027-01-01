use serde_json::Value;
use solidcraft_derive::json;

use super::{ToleranceSimulationParams, ToleranceSimulationReply};
use crate::schema::tests::{assert_keys, conforms, session_at};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

fn request() -> Value {
    json!({
        "definition": {
            "variables": [{
                "id": "bore",
                "nominal": {"expression": "10 mm"},
                "limits": {"sizes": {"lower": "9.97 mm", "upper": "10.03 mm"}},
                "process": {"bounded": {"lower": "9.97 mm", "upper": "10.02 mm"}}
            }],
            "measures": [{"id": "size", "equation": {"linear": [{"variable": "bore", "factor": 1}]}}]
        },
        "trials": 100
    })
}

#[test]
fn schema_and_the_key_check_agree() {
    assert_keys(
        input_schema_for::<ToleranceSimulationParams>(),
        &["batch", "cancel", "confidence", "definition", "progress", "resume", "seed", "trials"],
    );
}

#[test]
fn tolerance_simulation_replies_with_its_schema() {
    let schema = output_schema_for::<ToleranceSimulationReply>();
    let schema = schema.as_value();
    let mut judged = request();
    judged["definition"]["measures"][0]["requirement"] = json!({"lower": "9.98 mm"});
    judged["definition"]["default_process"] = json!({"from_limits": {"shape": "triangular"}});
    judged["definition"]["variables"][0]["draw_number"] = json!(7);
    judged["seed"] = json!(0);
    judged["confidence"] = json!(0.99);
    for p in [request(), judged] {
        let r = session_at(ParamCheck::Strict).execute("tolerance.study.simulate", &p).unwrap();
        assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
        assert_eq!(r["status"], "complete");
        assert!(r.get("resume").is_none());
        for counts in [&r["assembly"], &r["measures"][0]["counts"]] {
            assert_eq!(counts["attempts"], 100);
            assert_eq!(counts["solved"], 100);
            assert_eq!(counts["confidence"], r["confidence"]);
        }
        assert_eq!(r["measures"][0]["value_count"], 100);
    }
    // As in `tolerance.study.evaluate`, a field nobody reads is refused at every level.
    let mut misspelt = request();
    misspelt["trails"] = json!(5);
    for level in ParamCheck::ALL {
        assert!(session_at(level).execute("tolerance.study.simulate", &misspelt).unwrap_err().to_string().contains("trails"));
    }
}

#[test]
fn running_and_cancelled_replies_also_match_the_contract() {
    let schema = output_schema_for::<ToleranceSimulationReply>();
    let root = schema.as_value();
    for (option, value) in [("batch", json!(5)), ("progress", json!(true))] {
        let mut p = request();
        p[option] = value;
        let mut s = session_at(ParamCheck::Strict);
        let running = s.execute("tolerance.study.simulate", &p).unwrap();
        assert!(conforms(root, root, &running), "{running}");
        assert_eq!(running["status"], "running");
        assert!(running["resume"].is_u64());
        p.as_object_mut().unwrap().remove(option);
        p["resume"] = running["resume"].clone();
        p["cancel"] = json!(true);
        let cancelled = s.execute("tolerance.study.simulate", &p).unwrap();
        assert!(conforms(root, root, &cancelled), "{cancelled}");
        assert_eq!(cancelled["status"], "cancelled");
        if option == "batch" {
            assert_eq!(cancelled["cancelled"], 95);
        }
        assert_eq!(cancelled["completed"].as_u64().unwrap() + cancelled["cancelled"].as_u64().unwrap(), 100);
        assert!(cancelled.get("assembly").is_none());
    }
}
