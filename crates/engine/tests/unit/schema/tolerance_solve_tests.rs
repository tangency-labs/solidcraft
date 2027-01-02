use serde_json::Value;
use solidcraft_derive::json;

use super::{ToleranceSolveParams, ToleranceSolveReply};
use crate::schema::tests::{assert_keys, conforms, session_at};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

fn request(pin: &str, adjust: &Value, find: &str) -> Value {
    json!({
        "definition": {
            "variables": [
                {"id": "bore", "nominal": {"expression": "10 mm"}, "limits": {"deviations": {"lower": "0 mm", "upper": "0.03 mm"}}},
                {
                    "id": "pin",
                    "nominal": {"expression": "10 mm"},
                    "limits": {"deviations": {"lower": format!("-{pin}"), "upper": pin}},
                    "adjust": adjust
                }
            ],
            "measures": [{
                "id": "play",
                "equation": {"linear": [{"variable": "bore", "factor": 1}, {"variable": "pin", "factor": -1}]},
                "requirement": {"lower": "0 mm", "upper": "0.04 mm"}
            }]
        },
        "find": find,
        "variable": "pin",
        "measure": "play"
    })
}

#[test]
fn schema_and_the_key_check_agree() {
    assert_keys(input_schema_for::<ToleranceSolveParams>(), &["definition", "find", "measure", "variable"]);
}

#[test]
fn tolerance_solve_replies_with_its_schema() {
    let (input, output) = (input_schema_for::<ToleranceSolveParams>(), output_schema_for::<ToleranceSolveReply>());
    let (input, output) = (input.as_value(), output.as_value());
    let adjusts = [
        json!(null),
        json!({"choices": ["9.98 mm", "9.99 mm"]}),
        json!({"from": "9.9 mm", "to": "10 mm"}),
        json!({"from": "9.9 mm", "to": "10 mm", "step": "0.01 mm"}),
    ];
    // Possible, possible only by adjusting, and not at all.
    for pin in ["0 mm", "0.01 mm", "1 mm"] {
        for (adjust, find) in adjusts.iter().flat_map(|a| ["setting", "travel", "tolerance"].map(|f| (a, f))) {
            let p = request(pin, adjust, find);
            assert!(conforms(input, input, &p), "{p} doesn't match {input}");
            let r = session_at(ParamCheck::Strict).execute("tolerance.study.solve", &p).unwrap();
            assert!(conforms(output, output, &r), "{r} doesn't match {output}");
            assert_eq!(r["answer"]["find"], find);
        }
    }
    for level in ParamCheck::ALL {
        for pointer in ["", "/definition/variables/1"] {
            let mut p = request("0 mm", &adjusts[0], "setting");
            p.pointer_mut(pointer).unwrap()["ajust"] = json!("1 mm");
            let e = session_at(level).execute("tolerance.study.solve", &p).unwrap_err().to_string();
            assert!(e.contains("ajust"), "{pointer}: {e}");
        }
    }
}
