use serde_json::json;

use super::{Machinability, MachinabilityParams};
use crate::schema::tests::{assert_keys, conforms};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(
        input_schema_for::<MachinabilityParams>(),
        &["bodies", "body", "machine", "max_ld_ratio", "min_internal_radius_mm", "min_wall_mm", "setups", "tool_diameters_mm"],
    );
}

/// The contract takes what the input schema allows: each call's check finds no issue exactly
/// when the call matches the schema. The handler refuses limits out of range and zero setups.
#[test]
fn the_check_takes_what_the_schema_allows() {
    let schema = input_schema_for::<MachinabilityParams>();
    let schema = schema.as_value();
    for (p, takes) in [
        (json!({}), true),
        (json!({"body": "Plate"}), true),
        (json!({"bodies": "Plate"}), true),
        (json!({"bodies": ["Plate", "Block"], "machine": "3plus2"}), true),
        (json!({"machine": "3axis", "setups": [[0, 0, 1], [1, 0, 0]], "tool_diameters_mm": [4, 6, 10]}), true),
        (json!({"min_internal_radius_mm": 1.5, "max_ld_ratio": 5, "min_wall_mm": 1.5}), true),
        (json!({"machine": "4axis"}), false),
        (json!({"setups": [[0, 0]]}), false),
        (json!({"setups": "Z"}), false),
        (json!({"tool_diameters_mm": "4"}), false),
        (json!({"min_wall_mm": "thin"}), false),
        (json!({"body": 5}), false),
        (json!({"colour": "red"}), false),
    ] {
        let issues = crate::schema::issues("inspect.machinability", &p);
        assert_eq!(issues.is_empty(), takes, "{p}: {issues:?}");
        assert_eq!(conforms(schema, schema, &p), takes, "{p}");
    }
}

/// `inspect.machinability` replies with `Machinability`, its contract taking each call: findings
/// of each kind, radii matched to cutters with an orphan, and a clean part. In Warn, without
/// warnings.
#[test]
fn machinability_replies_match_its_output_schema() {
    let schema = output_schema_for::<Machinability>();
    let schema = schema.as_value();
    let calls = [
        json!({}),
        json!({"machine": "3plus2", "tool_diameters_mm": [4, 6, 10]}),
        json!({"setups": [[0, 0, 1], [1, 0, 0]], "min_internal_radius_mm": 3, "max_ld_ratio": 0.5, "min_wall_mm": 40, "tool_diameters_mm": [20]}),
        json!({"bodies": ["Plate"], "machine": "5axis"}),
    ];
    for p in calls {
        let mut s = crate::schema::tests::session_at(ParamCheck::Warn);
        s.execute("solid.box", &json!({"length": 40, "width": 30, "height": 20, "body_name": "Plate"})).unwrap_or_else(|e| panic!("{e}"));
        s.execute("solid.box", &json!({"length": 20, "width": 14, "height": 100, "corner": [10, 8, 5], "operation": "cut"}))
            .unwrap_or_else(|e| panic!("{e}"));
        s.execute("solid.box", &json!({"length": 10, "width": 40, "height": 4, "corner": [35, -5, 8], "operation": "cut"}))
            .unwrap_or_else(|e| panic!("{e}"));
        s.execute("solid.fillet", &json!({"edges": [[10, 8, 12]], "radius": 2})).unwrap_or_else(|e| panic!("{e}"));
        // A drill point 3.899 mm over the plate's underside, by the pocket.
        s.execute("solid.hole", &json!({"position": [4, 4, 20], "diameter": 2, "depth": 15.5, "type": "drilled", "tip_angle": "118 deg"}))
            .unwrap_or_else(|e| panic!("{e}"));
        let r = s.execute("inspect.machinability", &p).unwrap_or_else(|e| panic!("{p}: {e}"));
        assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
        assert!(r.get("param_warnings").is_none(), "{p}: {r}");
        assert!(r["issues"].as_array().is_some_and(|a| !a.is_empty()), "{p}: {r}");
    }
}
