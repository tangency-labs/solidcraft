use solidcraft_derive::json;

use super::SimulateParams;
use crate::schema::input_schema_for;
use crate::schema::tests::assert_keys;

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(
        input_schema_for::<SimulateParams>(),
        &[
            "dampers",
            "drives",
            "duration",
            "end_stops",
            "forces",
            "gravity",
            "include_reactions",
            "integrator",
            "output_interval",
            "output_path",
            "require_closure",
            "step",
            "study",
            "summary_only",
            "use_joint_dynamics",
        ],
    );
}

fn reads(p: serde_json::Value) -> bool {
    serde_json::from_value::<SimulateParams>(p).is_ok()
}

#[test]
fn the_new_parameters_read_what_the_handler_takes() {
    // A minimal call is what it was.
    assert!(reads(json!({"duration": 0.1})));
    assert!(reads(json!({"duration": 1, "integrator": "rk4"})));
    assert!(reads(json!({"duration": 1, "integrator": {"type": "adaptive"}})));
    assert!(reads(json!({"duration": 1, "integrator": {"type": "adaptive", "rel_tol": 1e-9, "abs_tol": 1e-9, "min_step": 1e-8, "max_step": 0.01}})));
    assert!(!reads(json!({"duration": 1, "integrator": "euler"})));
    assert!(!reads(json!({"duration": 1, "integrator": {"type": "adaptive", "tolerance": 1}})));
    for profile in [
        json!({"type": "constant", "value": 3}),
        json!({"type": "linear", "rate": 3}),
        json!({"type": "linear", "value": 1, "rate": 3}),
        json!({"type": "ramp", "from": 0, "to": 90, "duration": 2}),
        json!({"type": "ramp", "from": 0, "to": 90, "start": 1, "duration": 2}),
        json!({"type": "harmonic", "amplitude": 5, "frequency": 2}),
        json!({"type": "table", "points": [[0, 0], [1, 5]]}),
    ] {
        assert!(reads(json!({"duration": 1, "drives": [{"joint": "J", "index": 0, "profile": profile}]})), "{profile}");
    }
    assert!(reads(json!({"duration": 1, "drives": [{"joint": 3, "profile": {"type": "constant", "value": 1}}, {"study": "S", "duration": 2}]})));
    assert!(reads(json!({"duration": 1, "study": 4})));
    assert!(!reads(json!({"duration": 1, "drives": [{"joint": "J"}]})));
    assert!(!reads(json!({"duration": 1, "drives": [{"joint": "J", "profile": {"type": "constant", "value": 1}, "study": "S"}]})));
    assert!(!reads(json!({"duration": 1, "drives": [{"joint": "J", "profile": {"type": "wobble"}}]})));
    assert!(!reads(json!({"duration": 1, "drives": [{"joint": "J", "profile": {"type": "ramp", "from": 0, "to": 1}}]})));
    for force in [
        json!({"type": "motor", "joint": "J", "effort": {"type": "constant", "value": 1}}),
        json!({"type": "joint_spring", "joint": "J", "stiffness": 2}),
        json!({"type": "joint_spring", "joint": "J", "index": 1, "stiffness": 2, "damping": 0.1, "rest": 5}),
        json!({"type": "spring", "a": {"occurrence": 0, "point": [0, 0, 0]}, "b": {"occurrence": "B"}, "stiffness": 1, "free_length": 10}),
        json!({"type": "load", "occurrence": "B", "force": [0, 0, 1]}),
        json!({"type": "load", "occurrence": "B", "point": [1, 2, 3], "torque": [0, 1, 0]}),
    ] {
        assert!(reads(json!({"duration": 1, "forces": [force]})), "{force}");
    }
    assert!(!reads(json!({"duration": 1, "forces": [{"type": "joint_spring", "joint": "J"}]})));
    assert!(!reads(json!({"duration": 1, "forces": [{"type": "magnet"}]})));
    assert!(!reads(json!({"duration": 1, "forces": [{"type": "load", "occurrence": "B", "newtons": 1}]})));
    assert!(reads(json!({"duration": 1, "use_joint_dynamics": true, "include_reactions": true, "summary_only": false, "output_path": "run.json"})));
    assert!(reads(json!({"duration": 1, "require_closure": true})));
    assert!(reads(json!({"duration": 1, "require_closure": false})));
    assert!(!reads(json!({"duration": 1, "require_closure": "yes"})));
    assert!(!reads(json!({"duration": 1, "summary_only": "yes"})));
}
