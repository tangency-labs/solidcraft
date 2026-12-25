//! `tolerance.study.simulate` (#36593): counts against hand-derived rates, and what it refuses.

use std::sync::Arc;

use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_doc::progress::{Progress, watch};

use crate::EngineError;

const CMD: &str = "tolerance.study.simulate";

fn run(p: &Value) -> Value {
    crate::session().execute(CMD, p).unwrap_or_else(|e| panic!("{p}: {e}"))
}

/// 30 ±0.3 less 29.6 ±0.4, both normal: 0.4 with a sigma of 0.166667.
fn gap(requirement: Value) -> Value {
    json!({
        "variables": [
            {"name": "Housing", "nominal": 30, "tolerance": 0.3, "process": {"kind": "normal"}},
            {"name": "Insert", "nominal": 29.6, "tolerance": 0.4, "process": {"kind": "normal"}}
        ],
        "closing_dimensions": [{
            "name": "Gap",
            "equation": {"kind": "linear", "terms": [{"variable": "Housing"}, {"variable": "Insert", "coefficient": -1}]},
            "requirement": requirement
        }]
    })
}

/// 8,198 ppm below 0 and 159 above 1: 82 ±9 and 1.6 ±1.3 of 10,000, each within five standard
/// errors. The same request gives the same reply, another seed another.
#[test]
fn a_run_counts_failures_and_repeats() {
    let mut p = gap(json!({"min": 0, "max": 1}));
    let r = run(&p);
    assert_eq!((&r["trials"], &r["seed"], &r["confidence"]), (&json!(10_000), &json!(42), &json!(0.95)));
    let d = &r["closing_dimensions"][0];
    let (below, above) = (d["below"].as_u64().unwrap(), d["above"].as_u64().unwrap());
    assert!(below.abs_diff(82) < 45 && above < 9, "{below} and {above}");
    let counts = &r["assembly"];
    assert_eq!(counts, &d["counts"]);
    assert_eq!(counts["outside"], json!(below + above));
    assert_eq!(counts["good"].as_u64().unwrap() + below + above, 10_000);
    assert_eq!((&counts["not_assembled"], &counts["unsolved"]), (&json!(0), &json!(0)));
    let ppm = |key: &str| counts[key].as_f64().unwrap();
    assert!(ppm("failed_ppm_at_least") < ppm("failed_ppm_min") && ppm("failed_ppm_max") < ppm("failed_ppm_at_most"));
    assert!((d["values"]["mean"].as_f64().unwrap() - 0.4).abs() < 5.0 / 600.0, "{d}");
    assert!(r.get("verdict").is_none(), "{r}");
    assert_eq!(r["processes"].as_array().unwrap().len(), 2);

    assert_eq!(run(&p), r);
    p["seed"] = json!(43);
    assert_ne!(run(&p)["closing_dimensions"], r["closing_dimensions"]);
}

/// No failure in 10,000: `1 - 0.05^(1/10000)` = 299.53 ppm stand beside the zero.
#[test]
fn no_failure_shows_what_it_does_not_prove() {
    let mut p = gap(json!({"min": -10}));
    for (accepted, verdict) in [(300, "pass"), (299, "undecided")] {
        p["max_failure_ppm"] = json!(accepted);
        let r = run(&p);
        assert_eq!((&r["assembly"]["failed_ppm_max"], &r["verdict"]), (&json!(0.0), &json!(verdict)));
        assert!((r["assembly"]["failed_ppm_at_most"].as_f64().unwrap() - 299.53).abs() < 0.01, "{r}");
    }
    let mut hopeless = gap(json!({"min": 10}));
    hopeless["max_failure_ppm"] = json!(100);
    assert_eq!(run(&hopeless)["verdict"], "fail");
}

/// The run stops at the watch that every long command heeds, and has no reply that could be taken
/// for a pass.
#[test]
fn a_cancelled_run_has_no_verdict() {
    let mut p = gap(json!({"min": -10}));
    p["max_failure_ppm"] = json!(500_000);
    p["trials"] = json!(1_000_000);
    let progress = Arc::new(Progress::default());
    progress.cancel();
    let r = watch(progress, || crate::session().execute(CMD, &p));
    assert!(matches!(r, Err(EngineError::Cancelled(_))), "{r:?}");
}

#[test]
fn a_refused_run_names_the_command_and_the_row() {
    let refusal = |p: &Value| {
        let e = crate::session().execute(CMD, p).unwrap_err().to_string();
        e.strip_prefix("invalid parameters for `tolerance.study.simulate`: ").unwrap_or_else(|| panic!("{e}")).to_string()
    };
    let with = |key: &str, value: Value| {
        let mut p = gap(json!({"min": 0}));
        p[key] = value;
        p
    };
    assert_eq!(refusal(&with("trials", json!(0))), "`trials` must be 1 to 1000000");
    assert_eq!(refusal(&with("trials", json!(1_000_001))), "`trials` must be 1 to 1000000");
    assert_eq!(refusal(&with("confidence", json!(1))), "`confidence` must be at least 0.5 and at most 0.999999");
    assert_eq!(refusal(&with("max_failure_ppm", json!(0))), "`max_failure_ppm` must be above 0 and below 1000000");
    let mut p = gap(json!(null));
    p["max_failure_ppm"] = json!(100);
    assert_eq!(refusal(&p), "`max_failure_ppm` needs a closing dimension with a `requirement`");

    let mut p = gap(json!({"min": 0}));
    p["variables"][1].as_object_mut().unwrap().remove("process");
    assert_eq!(refusal(&p), "variables[1] (`Insert`): only its limits are known, so no parts can be drawn: give it a `process`");
    p["variables"][1]["tolerance"] = json!(-1);
    assert_eq!(refusal(&p), "variables[1] (`Insert`): `tolerance` must be finite and >= 0");
    p = gap(json!({"min": 2, "max": 1}));
    assert_eq!(refusal(&p), "closing_dimensions[0] (`Gap`): `requirement`: `min` (2) must be <= `max` (1)");
}

/// Two spreads of 0.1 that share all of it leave a gap of 0.4 every time.
#[test]
fn shared_effects_are_drawn_once_an_attempt() {
    let mut p = gap(json!({"min": 0.399, "max": 0.401}));
    p["variables"][1]["tolerance"] = json!(0.3);
    assert!(run(&p)["assembly"]["outside"].as_u64().unwrap() > 9_000);
    p["shared_effects"] = json!([{"name": "Setup", "sigma": 0.1, "acts_on": [{"variable": "Housing"}, {"variable": "Insert"}]}]);
    assert_eq!(run(&p)["assembly"]["good"], 10_000);
    p["shared_effects"][0]["sigma"] = json!(-1);
    let e = crate::session().execute(CMD, &p).unwrap_err().to_string();
    assert!(e.ends_with("`tolerance.study.simulate`: shared_effects[0] (`Setup`): `sigma` must be finite and >= 0"), "{e}");
}

#[test]
fn a_drifting_mean_is_refused_with_its_row() {
    let mut p = gap(json!({"min": 0}));
    p["variables"][1]["process"]["drift"] = json!(0.1);
    let e = crate::session().execute(CMD, &p).unwrap_err().to_string();
    assert!(e.contains("`tolerance.study.simulate`: variables[1] (`Insert`): nobody knows how often its mean is where"), "{e}");
}
