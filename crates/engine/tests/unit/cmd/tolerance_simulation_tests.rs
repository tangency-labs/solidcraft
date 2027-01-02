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

/// 30 ±0.3 less 29.6 ±0.4, both normal by default: 0.4 with a sigma of 0.166667.
fn gap(requirement: Value) -> Value {
    json!({"definition": {
        "name": "Insert in housing",
        "variables": [
            {"id": "housing", "nominal": {"expression": "30 mm"}, "limits": {"deviations": {"lower": "-0.3 mm", "upper": "0.3 mm"}}},
            {"id": "insert", "name": "Insert", "nominal": {"expression": "29.6 mm"}, "limits": {"deviations": {"lower": "-0.4 mm", "upper": "0.4 mm"}}}
        ],
        "measures": [{
            "id": "gap",
            "equation": {"linear": [{"variable": "housing", "factor": 1}, {"variable": "insert", "factor": -1}]},
            "requirement": requirement
        }]
    }})
}

/// 8,198 ppm below 0 and 159 above 1: 82 ±9 and 1.6 ±1.3 of 10,000, each within five standard
/// errors. The same request gives the same reply, another seed another.
#[test]
fn a_run_counts_failures_and_repeats() {
    let mut p = gap(json!({"lower": "0 mm", "upper": "1 mm"}));
    let r = run(&p);
    assert_eq!((&r["trials"], &r["completed"], &r["seed"], &r["confidence"]), (&json!(10_000), &json!(10_000), &json!(42), &json!(0.95)));
    let d = &r["measures"][0];
    let (below, above) = (d["below"].as_u64().unwrap(), d["above"].as_u64().unwrap());
    assert!(below.abs_diff(82) < 45 && above < 9, "{below} and {above}");
    let counts = &r["assembly"];
    assert_eq!(counts, &d["counts"]);
    assert_eq!(counts["attempts"], r["completed"]);
    assert_eq!(counts["solved"], r["completed"]);
    assert_eq!(d["value_count"], r["completed"]);
    assert_eq!(counts["confidence"], r["confidence"]);
    assert_eq!(counts["outside"], json!(below + above));
    assert_eq!(counts["good"].as_u64().unwrap() + below + above, 10_000);
    assert_eq!((&counts["not_assembled"], &counts["unsolved"]), (&json!(0), &json!(0)));
    let ppm = |key: &str| counts[key].as_f64().unwrap();
    assert!(ppm("failed_ppm_at_least") < ppm("failed_ppm_min") && ppm("failed_ppm_max") < ppm("failed_ppm_at_most"));
    assert!((d["values"]["mean"].as_f64().unwrap() - 0.4).abs() < 5.0 / 600.0, "{d}");
    assert!((d["values"]["p50"].as_f64().unwrap() - 0.4).abs() < 0.02, "{d}");
    assert_eq!(counts["one_sided"], false);
    assert_eq!(r["processes"].as_array().unwrap().len(), 2);

    assert_eq!(run(&p), r);
    // The other order of the variables draws the same parts.
    p["definition"]["variables"].as_array_mut().unwrap().reverse();
    assert_eq!(run(&p)["measures"], r["measures"]);
    p["seed"] = json!(43);
    assert_ne!(run(&p)["measures"], r["measures"]);
}

/// No failure in 10,000: `1 - 0.05^(1/10000)` = 299.53 ppm stand beside the zero.
#[test]
fn no_failure_shows_what_it_does_not_prove() {
    let r = run(&gap(json!({"lower": "-10 mm"})));
    for counts in [&r["assembly"], &r["measures"][0]["counts"]] {
        assert_eq!(counts["attempts"], 10_000);
        assert_eq!(counts["failed"], 0);
        // 1 - 0.05^(1/n) one-sided and 1 - 0.025^(1/n) with equal tails.
        assert!((counts["upper_one_sided_ppm"].as_f64().unwrap() - 299.52836).abs() < 0.00001);
        assert!((counts["two_sided_upper_ppm"].as_f64().unwrap() - 368.81991).abs() < 0.00001);
        assert_eq!(counts["two_sided_lower_ppm"], json!(0.0));
        assert_eq!(counts["confidence"], json!(0.95));
        assert_eq!((&counts["outside"], &counts["failed_ppm_max"], &counts["one_sided"]), (&json!(0), &json!(0.0), &json!(true)));
        assert!((counts["failed_ppm_at_most"].as_f64().unwrap() - 299.53).abs() < 0.01, "{r}");
    }
}

/// Two misses on the same part count once for the assembly. Both measures still have a value.
#[test]
fn two_misses_use_one_attempt_and_give_two_measurements() {
    let r = run(&json!({
        "trials": 7,
        "confidence": 0.99,
        "definition": {
            "variables": [{"id": "size", "nominal": {"expression": "1 mm"}, "limits": "exact"}],
            "measures": [
                {"id": "a", "equation": {"linear": [{"variable": "size", "factor": 1}]}, "requirement": {"lower": "2 mm"}},
                {"id": "b", "equation": {"linear": [{"variable": "size", "factor": 1}]}, "requirement": {"upper": "0 mm"}}
            ]
        }
    }));
    assert_eq!(r["assembly"]["outside"], 7);
    assert_eq!(r["assembly"]["one_sided"], json!(true));
    // All seven failed: the lower bound p solves p^7 = 0.01 at 99% confidence.
    assert!((r["assembly"]["failed_ppm_at_least"].as_f64().unwrap() - 517_947.47).abs() < 0.01, "{r}");
    assert_eq!(r["measures"][0]["below"], 7);
    assert_eq!(r["measures"][1]["above"], 7);
    for measure in r["measures"].as_array().unwrap() {
        assert_eq!(measure["counts"], r["assembly"]);
        assert_eq!(measure["counts"]["attempts"], 7);
        assert_eq!(measure["counts"]["solved"], 7);
        assert_eq!(measure["counts"]["confidence"], json!(0.99));
        assert_eq!(measure["value_count"], 7);
        assert_eq!(measure["values"]["mean"], json!(1.0));
    }
}

/// The run stops at the watch that every long command heeds, and has no reply that could be taken
/// for a pass.
#[test]
fn a_cancelled_run_has_no_reply() {
    let mut p = gap(json!({"lower": "-10 mm"}));
    p["trials"] = json!(500_000);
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
        let mut p = gap(json!({"lower": "0 mm"}));
        p[key] = value;
        p
    };
    assert_eq!(refusal(&with("trials", json!(0))), "`trials` must be 1 to 500000");
    assert_eq!(refusal(&with("trials", json!(500_001))), "`trials` must be 1 to 500000");
    assert_eq!(refusal(&with("confidence", json!(1))), "`confidence` must be at least 0.8 and at most 0.999999");
    assert_eq!(refusal(&with("confidence", json!(0.79))), "`confidence` must be at least 0.8 and at most 0.999999");

    let mut p = gap(json!({"lower": "0 mm"}));
    p["definition"]["variables"][1]["process"] = json!("limits_only");
    assert_eq!(refusal(&p), "row 2 `Insert`: only its limits are known, so no parts can be drawn: give it another `process`");
    p["definition"]["variables"][1]["process"] = json!({"from_limits": {}});
    p["definition"]["variables"][1]["draw_number"] = json!(5);
    p["definition"]["variables"][0]["draw_number"] = json!(5);
    assert!(refusal(&p).starts_with("row 2 `Insert`: draws the same random values as row 1"));
    p["definition"]["variables"][1]["nominal"] = json!({"expression": "1 deg"});
    assert!(refusal(&p).starts_with("row 2 `Insert`: `nominal`: "));
    p = gap(json!({"lower": "2 mm", "upper": "1 mm"}));
    let mut huge = gap(json!(null));
    huge["definition"]["variables"][0]["nominal"] = json!({"expression": "1e305 mm"});
    assert_eq!(refusal(&huge), "measure `gap`: the values overflowed finite double precision");
    assert_eq!(refusal(&p), "measure `gap`: `requirement`: the lower limit (2) must be <= the upper limit (1)");
}

/// Two spreads of 0.1 that share all of it leave a gap of 0.4 every time.
#[test]
fn shared_effects_are_drawn_once_an_attempt() {
    let mut p = gap(json!({"lower": "0.399 mm", "upper": "0.401 mm"}));
    p["definition"]["variables"][1]["limits"] = p["definition"]["variables"][0]["limits"].clone();
    assert!(run(&p)["assembly"]["outside"].as_u64().unwrap() > 9_000);
    let acts_on = ["housing", "insert"].map(|id| json!({"variable": id, "factor": 1}));
    p["definition"]["shared_effects"] = json!([{"name": "Setup", "std_dev": "0.1 mm", "acts_on": acts_on}]);
    let shared = run(&p);
    assert_eq!(shared["assembly"]["good"], 10_000);
    assert_eq!(shared["shared_effects"][0]["name"], "Setup");
    assert_eq!(shared["shared_effects"][0]["acts_on"], json!([["housing", 1.0], ["insert", 1.0]]));
    assert!(shared["shared_effects"][0]["draw_number"].is_u64());
    p["definition"]["shared_effects"][0]["std_dev"] = json!("-1 mm");
    let e = crate::session().execute(CMD, &p).unwrap_err().to_string();
    assert!(e.ends_with("`tolerance.study.simulate`: shared effect `Setup`: `std_dev` must be finite and >= 0"), "{e}");
}

#[test]
fn a_drifting_mean_is_refused_with_its_row() {
    let mut p = gap(json!({"lower": "0 mm"}));
    p["definition"]["variables"][1]["process"] = json!({"from_limits": {"drift": "0.1 mm"}});
    let e = crate::session().execute(CMD, &p).unwrap_err().to_string();
    assert!(e.contains("`tolerance.study.simulate`: row 2 `Insert`: nobody knows how often its mean is where"), "{e}");
}

#[test]
fn the_same_run_can_pause_between_any_two_batches() {
    let mut p = gap(json!({"lower": "0 mm", "upper": "1 mm"}));
    p["trials"] = json!(2101);
    let whole = run(&p);
    assert_eq!(whole["status"], "complete");
    assert_eq!(whole["attempted"], 2101);
    assert_eq!(whole["cancelled"], 0);
    assert_eq!(whole["unit"], "mm");
    assert_eq!(whole["draw_numbers"].as_array().unwrap().len(), 2);
    assert_eq!(whole["convergence"].as_array().unwrap().last().unwrap()["attempts"], 2101);
    let mut s = crate::session();
    let mut completed = 0;
    for batch in [1, 23, 1000].into_iter().cycle().take(20) {
        p["batch"] = json!(batch);
        let r = s.execute(CMD, &p).unwrap();
        if r["status"] == "complete" {
            assert_eq!(completed, 2101);
            assert_eq!(r, whole);
            return;
        }
        assert_eq!(r["status"], "running");
        assert!(r.get("assembly").is_none() && r.get("measures").is_none());
        assert_eq!(r["batch"]["attempts"], (2101_u64 - completed).min(batch));
        completed += r["batch"]["attempts"].as_u64().unwrap();
        assert_eq!(r["cumulative"]["attempts"], completed);
        assert_eq!(r["completed"], completed);
        assert!(r["resume"].is_u64());
        p["resume"] = r["resume"].clone();
    }
    panic!("study never finished");
}

#[test]
fn cancelling_releases_the_run_and_cannot_report_a_pass() {
    let mut p = gap(json!({"lower": "-10 mm"}));
    p["batch"] = json!(7);
    let mut s = crate::session();
    let r = s.execute(CMD, &p).unwrap();
    p["resume"] = r["resume"].clone();
    let next = s.execute(CMD, &p).unwrap();
    assert!(s.execute(CMD, &p).is_err(), "a replayed token must not consume another batch");
    p["resume"] = next["resume"].clone();
    p["cancel"] = json!(true);
    assert!(s.execute(CMD, &p).is_err(), "cancel cannot also request another batch");
    p.as_object_mut().unwrap().remove("batch");
    let cancelled = s.execute(CMD, &p).unwrap();
    assert_eq!(cancelled["status"], "cancelled");
    assert_eq!(cancelled["completed"], 14);
    assert_eq!(cancelled["cancelled"], 9986);
    for field in ["assembly", "measures", "confidence", "resume"] {
        assert!(cancelled.get(field).is_none());
    }
    assert!(s.execute(CMD, &p).is_err());
    assert_eq!(s.execute(CMD, &gap(json!(null))).unwrap()["status"], "complete");
}

#[test]
fn a_lost_reply_can_be_cancelled_without_advancing_or_replacing_the_run() {
    let mut s = crate::session();
    let mut p = gap(json!(null));
    p["trials"] = json!(10);
    p["batch"] = json!(2);
    let first = s.execute(CMD, &p).unwrap();
    let blocked = s.execute(CMD, &p).unwrap_err().to_string();
    assert!(blocked.contains("cancel") && blocked.contains("without resume"), "{blocked}");
    p["resume"] = first["resume"].clone();
    s.execute(CMD, &p).unwrap(); // The second reply never reached the client.
    p.as_object_mut().unwrap().remove("batch");
    p["cancel"] = json!(true);
    assert!(s.execute(CMD, &p).is_err(), "a stale token cannot cancel");
    p.as_object_mut().unwrap().remove("resume");
    let mut other = p.clone();
    other["trials"] = json!(11);
    assert!(s.execute(CMD, &other).is_err(), "a different study cannot take the run");
    let end = s.execute(CMD, &p).unwrap();
    assert_eq!(end["status"], "cancelled");
    assert_eq!(end["completed"], 4);
    assert_eq!(end["cancelled"], 6);
    assert!(end.get("assembly").is_none() && end.get("resume").is_none());
    assert!(s.execute(CMD, &p).is_err(), "nothing left to cancel");
    p["cancel"] = json!(false);
    assert_eq!(s.execute(CMD, &p).unwrap()["status"], "complete");
}

#[test]
fn a_changed_input_discards_the_partial_sample() {
    let mut s = crate::session();
    for (field, replacement) in [
        ("seed", json!(5)),
        ("confidence", json!(0.90)),
        ("trials", json!(99)),
        ("definition", gap(json!({"lower": "0.1 mm"}))["definition"].clone()),
    ] {
        let mut p = gap(json!({"lower": "0 mm"}));
        p["batch"] = json!(1);
        p["resume"] = s.execute(CMD, &p).unwrap()["resume"].clone();
        let mut changed = p.clone();
        changed[field] = replacement;
        let error = s.execute(CMD, &changed).unwrap_err().to_string();
        assert!(error.contains("input changed"), "{error}");
        assert!(s.execute(CMD, &p).is_err());
    }
    for batch in [0, 1025] {
        let mut p = gap(json!(null));
        p["batch"] = json!(batch);
        assert!(s.execute(CMD, &p).is_err());
    }
}

#[test]
fn a_numerically_unsolved_measure_supplies_no_value_or_conditional_yield() {
    let mut p = gap(json!({"lower": "0 mm"}));
    p["trials"] = json!(13);
    p["definition"]["variables"][0]["process"] = json!({"normal": {"mean_offset": "1e305 mm", "std_dev": "0 mm"}});
    p["definition"]["measures"][0]["equation"]["linear"][0]["factor"] = json!(10_000);
    let r = run(&p);
    let measure = &r["measures"][0];
    assert_eq!(measure["value_count"], 0);
    assert!(measure.get("values").is_none());
    for c in [&r["assembly"], &measure["counts"]] {
        assert_eq!(c["unsolved"], 13);
        assert_eq!(c["not_assembled"], 0);
        assert_eq!(c["failed"], 0);
        assert_eq!(c["solved"], 0);
        assert!(c.get("good_percent_of_solved").is_none());
        assert_eq!(c["good_percent_min"], json!(0.0));
        assert_eq!(c["good_percent_max"], json!(100.0));
        assert_eq!(c["upper_one_sided_ppm"], json!(1_000_000.0));
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn the_window_keeps_the_one_call_report_and_host_cancellation() {
    let p = gap(json!({"lower": "0 mm", "upper": "1 mm"}));
    let expected = run(&p);
    std::thread::spawn(move || {
        solidcraft_engine::mark_window_thread();
        let mut s = crate::session();
        let result = s.execute(CMD, &p).unwrap();
        assert_eq!(result["status"], "complete");
        assert_eq!(result["completed"], 10_000);
        assert!(result.get("resume").is_none());
        assert_eq!(result, expected);

        let stop = Arc::new(Progress::default());
        stop.cancel();
        assert!(matches!(watch(stop, || s.execute(CMD, &p)), Err(EngineError::Cancelled(_))));
    })
    .join()
    .unwrap();
}

#[test]
fn conflicting_start_options_do_not_create_a_run() {
    let mut s = crate::session();
    let mut p = gap(json!(null));
    p["progress"] = json!(true);
    p["batch"] = json!(1);
    assert!(s.execute(CMD, &p).is_err());
    p.as_object_mut().unwrap().remove("batch");
    p["cancel"] = json!(true);
    assert!(s.execute(CMD, &p).is_err());
    p["progress"] = json!(false);
    assert!(s.execute(CMD, &p).is_err());
    p["cancel"] = json!(false);
    assert_eq!(s.execute(CMD, &p).unwrap()["status"], "complete");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn the_window_can_cancel_a_background_run_even_if_sampling_has_finished() {
    std::thread::spawn(|| {
        solidcraft_engine::mark_window_thread();
        let mut s = crate::session();
        let mut p = gap(json!({"lower": "-10 mm"}));
        p["trials"] = json!(1);
        p["progress"] = json!(true);
        let r = s.execute(CMD, &p).unwrap();
        assert_eq!(r["status"], "running");
        assert!(r.get("assembly").is_none());
        p["resume"] = r["resume"].clone();
        assert!(s.execute(CMD, &p).is_err(), "progress is a start option");
        p.as_object_mut().unwrap().remove("progress");
        assert!(crate::session().execute(CMD, &p).is_err());
        p["batch"] = json!(1);
        assert!(s.execute(CMD, &p).is_err(), "a worker cannot switch to cooperative mode");
        p.as_object_mut().unwrap().remove("batch");
        p["cancel"] = json!(true);
        let end = s.execute(CMD, &p).unwrap();
        assert_eq!(end["status"], "cancelled");
        assert!(end.get("assembly").is_none());
        assert_eq!(end["completed"].as_u64().unwrap() + end["cancelled"].as_u64().unwrap(), 1);
    })
    .join()
    .unwrap();
}
