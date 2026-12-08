use serde_json::json;

use super::{DamperParam, EndStopsParam, ImpactElement, ImpactReport, LimitBound};
use crate::schema::motion_simulate::SimulateParams;
use crate::schema::tests::{assert_keys, conforms};
use crate::schema::{input_schema_for, output_schema_for};

fn reads(p: serde_json::Value) -> bool {
    serde_json::from_value::<SimulateParams>(p).is_ok()
}

#[test]
fn the_end_stop_and_damper_keys_are_the_ones_the_handler_reads() {
    assert_keys(input_schema_for::<EndStopsParam>(), &["damping", "limits", "stiffness"]);
    assert_keys(
        input_schema_for::<DamperParam>(),
        &["bound", "c", "index", "joint", "max_energy_per_hour_j", "max_energy_per_impact_j", "model", "return_spring", "stroke", "table"],
    );
}

#[test]
fn end_stops_and_dampers_read_what_the_handler_takes() {
    // A call without them is what it was.
    assert!(reads(json!({"duration": 1})));
    assert!(reads(json!({"duration": 1, "end_stops": {}})));
    assert!(reads(json!({"duration": 1, "end_stops": {"stiffness": 1e3, "damping": 2}})));
    assert!(reads(
        json!({"duration": 1, "end_stops": {"limits": [{"joint": "J", "bound": "max", "stiffness": 1}, {"joint": 3, "index": 1, "stiffness": 5}]}})
    ));
    assert!(!reads(json!({"duration": 1, "end_stops": {"bounce": 1}})));
    // A rigid stop has no bounce, so no restitution either.
    assert!(!reads(json!({"duration": 1, "end_stops": {"restitution": 0.4}})));
    assert!(!reads(json!({"duration": 1, "end_stops": {"limits": [{"bound": "min"}]}})));
    assert!(!reads(json!({"duration": 1, "end_stops": {"limits": [{"joint": "J", "bound": "both"}]}})));
    assert!(!reads(json!({"duration": 1, "end_stops": 0.5})));
    for damper in [
        json!({"joint": "J", "bound": "max", "stroke": 20, "c": 3}),
        json!({"joint": "J", "index": 1, "bound": "min", "stroke": 20, "model": "quadratic", "c": 3, "return_spring": {"stiffness": 4, "preload": 1}}),
        json!({"joint": 2, "bound": "max", "stroke": 5, "model": "table", "table": [[0, 1], [5, 9]], "max_energy_per_impact_j": 12, "max_energy_per_hour_j": 4e4}),
    ] {
        assert!(reads(json!({"duration": 1, "dampers": [damper]})), "{damper}");
    }
    for damper in [
        json!({"joint": "J", "stroke": 20, "c": 3}),
        json!({"joint": "J", "bound": "max", "c": 3}),
        json!({"joint": "J", "bound": "max", "stroke": 20, "model": "cubic"}),
        json!({"joint": "J", "bound": "max", "stroke": 20, "return_spring": {"preload": 1}}),
        json!({"joint": "J", "bound": "max", "stroke": 20, "force": 3}),
    ] {
        assert!(!reads(json!({"duration": 1, "dampers": [damper]})), "{damper}");
    }
}

#[test]
fn an_impact_report_fits_its_output_schema() {
    let schema = output_schema_for::<ImpactReport>();
    let rigid = ImpactReport {
        time: 0.42,
        joint: 7,
        index: 0,
        bound: LimitBound::Max,
        element: ImpactElement::EndStop,
        arrival_speed: 100.0,
        peak_force: None,
        impulse: Some(0.3),
        absorbed_energy_j: 0.0075,
        stroke_used: None,
        bottomed_out: None,
    };
    let damper = ImpactReport {
        element: ImpactElement::Damper,
        bound: LimitBound::Min,
        impulse: None,
        peak_force: Some(4.0),
        stroke_used: Some(2.7),
        bottomed_out: Some(false),
        ..rigid.clone()
    };
    for report in [&rigid, &damper] {
        let v = serde_json::to_value(report).unwrap_or_default();
        assert!(conforms(schema.as_value(), schema.as_value(), &v), "{v}");
        // And reads back as it was.
        assert_eq!(serde_json::from_value::<ImpactReport>(v).ok().as_ref(), Some(report));
    }
    // Fields that do not apply are left out, not null.
    let v = serde_json::to_value(&rigid).unwrap_or_default();
    assert!(v.get("peak_force").is_none() && v.get("stroke_used").is_none() && v.get("bottomed_out").is_none(), "{v}");
    assert_eq!(v["bound"], "max");
    assert_eq!(v["element"], "end_stop");
    assert_eq!(serde_json::to_value(ImpactElement::CompliantStop).unwrap_or_default(), "compliant_stop");
}
