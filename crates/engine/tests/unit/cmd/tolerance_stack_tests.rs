//! Analytical verification and hostile-input tests for `inspect.tolerance_stack` (#24699).

use cad_geom::det::DetMath;
use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

/// Pin-in-bore clearance with unilateral/bilateral ISO-style tolerances and hardcoat anodize on
/// both mating diameters: verifies exact closed-form worst-case, RSS (3σ), normal-sum bind CDF,
/// variance share percentages, and Monte Carlo convergence + determinism.
#[test]
fn pin_in_bore_with_hardcoat_anodize_matches_closed_form() {
    let mut s = crate::session();
    // Bore: 10.050 (+0.030 / -0.000), sign +1, 2 coated surfaces × 0.0125 mm (±0.0025)
    //   dim midpoint = 10.065, dim half = 0.015, dim sigma = 0.005
    //   coat shift = -2 * 0.0125 = -0.025, coat half = 0.005, coat sigma = 0.005 / 3
    // Pin:  10.000 (+0.000 / -0.024), sign -1, 2 coated surfaces × 0.0125 mm (±0.0025)
    //   dim midpoint = 9.988, dim half = 0.012, dim sigma = 0.004
    //   coat shift = -2 * 0.0125 = -0.025, coat half = 0.005, coat sigma = 0.005 / 3
    let params = json!({
        "contributors": [
            {
                "name": "Bore",
                "nominal": 10.050,
                "plus": 0.030,
                "minus": 0.0,
                "sign": 1.0,
                "coating_thickness": 0.0125,
                "coating_tolerance": 0.0025,
                "coating_surfaces": 2
            },
            {
                "name": "Pin",
                "nominal": 10.000,
                "plus": 0.0,
                "minus": -0.024,
                "sign": -1.0,
                "coating_thickness": 0.0125,
                "coating_tolerance": 0.0025,
                "coating_surfaces": 2
            }
        ],
        "trials": 50000,
        "seed": 12345
    });
    let r1 = run(&mut s, "inspect.tolerance_stack", params.clone());
    let r2 = run(&mut s, "inspect.tolerance_stack", params);
    // Bit-identical determinism for the same seed.
    assert_eq!(r1, r2);

    // Nominal: uncoated 10.050 - 10.000 = 0.050; coating shift = -0.050; coated nominal = 0.000.
    assert!((r1["nominal_uncoated"].as_f64().unwrap() - 0.050).abs() < 1e-12, "{r1}");
    assert!((r1["coating_shift_total"].as_f64().unwrap() - (-0.050)).abs() < 1e-12, "{r1}");
    assert!(r1["nominal"].as_f64().unwrap().abs() < 1e-12, "{r1}");

    // Mean gap = 10.065 - 9.988 - 0.050 = 0.027 mm.
    let mean_want = 0.027;
    // Worst-case half-band = (0.015 + 0.005) + (0.012 + 0.005) = 0.037 mm.
    let wc_half_want = 0.037;
    assert!((r1["worst_case"]["min"].as_f64().unwrap() - (mean_want - wc_half_want)).abs() < 1e-12);
    assert!((r1["worst_case"]["max"].as_f64().unwrap() - (mean_want + wc_half_want)).abs() < 1e-12);
    assert_eq!(r1["worst_case"]["binds"], true); // -0.010 < 0

    // Exact combined variance:
    // var_bore = 0.005^2 + (0.005/3)^2 = 25e-6 + 2.777777...e-6 = 27.777777...e-6
    // var_pin  = 0.004^2 + (0.005/3)^2 = 16e-6 + 2.777777...e-6 = 18.777777...e-6
    // var_tot  = 46.555555...e-6 => std_dev = 0.00682316316348624
    let var_bore = 0.005_f64.det_powi(2) + (0.005_f64 / 3.0).det_powi(2);
    let var_pin = 0.004_f64.det_powi(2) + (0.005_f64 / 3.0).det_powi(2);
    let std_want = (var_bore + var_pin).sqrt();
    assert!((r1["rss"]["mean"].as_f64().unwrap() - mean_want).abs() < 1e-12);
    assert!((r1["rss"]["std_dev"].as_f64().unwrap() - std_want).abs() < 1e-12);
    assert!((r1["rss"]["min"].as_f64().unwrap() - (mean_want - 3.0 * std_want)).abs() < 1e-12);
    assert!((r1["rss"]["max"].as_f64().unwrap() - (mean_want + 3.0 * std_want)).abs() < 1e-12);
    assert_eq!(r1["rss"]["binds"], false); // 0.027 - 3*0.006823 = +0.00653 > 0

    // Variance shares sum to 100%.
    let share0 = r1["contributors"][0]["variance_share_pct"].as_f64().unwrap();
    let share1 = r1["contributors"][1]["variance_share_pct"].as_f64().unwrap();
    assert!((share0 + share1 - 100.0).abs() < 1e-9);
    assert!((share0 - 100.0 * var_bore / (var_bore + var_pin)).abs() < 1e-9);

    // Monte Carlo agrees closely with exact analytical mean and std_dev.
    let mc_mean = r1["monte_carlo"]["mean"].as_f64().unwrap();
    let mc_std = r1["monte_carlo"]["std_dev"].as_f64().unwrap();
    assert!((mc_mean - mean_want).abs() < 0.0005, "mc_mean={mc_mean} vs {mean_want}");
    assert!((mc_std - std_want).abs() < 0.0005, "mc_std={mc_std} vs {std_want}");
}

/// Exact normal-sum bind CDF test: two independent normal contributors with known z = -1.0
/// (`P(G < 0) = Φ(-1) = 0.15865525...`) verified for both analytical CDF and Monte Carlo.
#[test]
fn normal_sum_bind_probability_matches_exact_cdf() {
    let mut s = crate::session();
    // Mean gap = 0.050 mm, two symmetric contributors with ±0.090 mm at 3σ (σ_i = 0.030 mm)
    // plus one with ±0.120 mm at 3σ (σ_i = 0.040 mm) => σ_total = sqrt(0.03² + 0.04²) = 0.050 mm.
    // Therefore z = (0 - 0.050) / 0.050 = -1.0 exactly, Φ(-1) = 0.15865525393145707.
    let r = run(
        &mut s,
        "inspect.tolerance_stack",
        json!({
            "contributors": [
                {"name": "Slot", "nominal": 20.05, "tolerance": 0.09, "sign": 1.0, "sigma_level": 3.0},
                {"name": "Tab", "nominal": 20.00, "tolerance": 0.12, "sign": -1.0, "sigma_level": 3.0}
            ],
            "trials": 100000,
            "seed": 99
        }),
    );
    let phi_minus_1 = 0.158_655_253_931_457_07;
    let p_ana = r["rss"]["p_bind_analytical"].as_f64().unwrap();
    let p_mc = r["monte_carlo"]["p_bind"].as_f64().unwrap();
    assert!((p_ana - phi_minus_1).abs() < 1e-6, "analytical {p_ana} vs exact {phi_minus_1}");
    assert!((p_mc - phi_minus_1).abs() < 0.005, "MC {p_mc} vs exact {phi_minus_1}");
}

/// Uniform and triangular distributions report exact analytical standard deviations (`T/sqrt(3)`
/// and `T/sqrt(6)`) and resolve linked user parameters from the open design.
#[test]
fn linked_design_parameters_and_non_normal_distributions() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "housing_id", "expression": "25.2 mm"}));
    run(&mut s, "parameters.add", json!({"name": "bearing_od", "expression": "25.0 mm"}));

    let r = run(
        &mut s,
        "inspect.tolerance_stack",
        json!({
            "contributors": [
                {"name": "Housing", "parameter": "housing_id", "tolerance": 0.06, "sign": 1.0, "distribution": "uniform"},
                {"name": "Bearing", "parameter": "bearing_od", "tolerance": 0.06, "sign": -1.0, "distribution": "triangular"}
            ],
            "min_clearance": 0.05,
            "trials": 40000,
            "seed": 11
        }),
    );
    assert!((r["nominal"].as_f64().unwrap() - 0.2).abs() < 1e-12);
    assert_eq!(r["contributors"][0]["parameter"], "housing_id");
    assert_eq!(r["contributors"][1]["parameter"], "bearing_od");

    let s_unif = 0.06 / 3.0_f64.sqrt();
    let s_tri = 0.06 / 6.0_f64.sqrt();
    let s_tot = (s_unif * s_unif + s_tri * s_tri).sqrt();
    assert!((r["contributors"][0]["std_dev"].as_f64().unwrap() - s_unif).abs() < 1e-12);
    assert!((r["contributors"][1]["std_dev"].as_f64().unwrap() - s_tri).abs() < 1e-12);
    assert!((r["rss"]["std_dev"].as_f64().unwrap() - s_tot).abs() < 1e-12);
    assert!((r["monte_carlo"]["std_dev"].as_f64().unwrap() - s_tot).abs() < 0.002);
}

/// Coating with `add_to_dimension` increases a spacer's dimension before multiplying by `sign`.
#[test]
fn coating_add_to_dimension_opens_gap_on_positive_spacer() {
    let mut s = crate::session();
    let r = run(
        &mut s,
        "inspect.tolerance_stack",
        json!({
            "contributors": [
                {
                    "name": "Shim",
                    "nominal": 1.0,
                    "sign": 1.0,
                    "coating_thickness": 0.05,
                    "coating_surfaces": 2,
                    "coating_effect": "add_to_dimension"
                }
            ],
            "trials": 100
        }),
    );
    assert!((r["coating_shift_total"].as_f64().unwrap() - 0.10).abs() < 1e-12);
    assert!((r["nominal"].as_f64().unwrap() - 1.10).abs() < 1e-12);
    assert_eq!(r["rss"]["p_bind_analytical"], 0.0);
}

/// Every number in `v` that is a negative zero, with its path.
fn negative_zeros(v: &Value, at: &str, out: &mut Vec<String>) {
    match v {
        Value::Number(n) => {
            if n.as_f64().is_some_and(|x| x == 0.0 && x.is_sign_negative()) {
                out.push(at.to_string());
            }
        }
        Value::Array(a) => a.iter().enumerate().for_each(|(i, x)| negative_zeros(x, &format!("{at}[{i}]"), out)),
        Value::Object(o) => o.iter().for_each(|(k, x)| negative_zeros(x, &format!("{at}.{k}"), out)),
        _ => {}
    }
}

/// A part with no coating and no tolerance has nothing to shift or widen, so the reply says `0.0`
/// for those, never `-0.0`: a pin of nominal 0 against a plain 2 mm slot, and a flush stack.
#[test]
fn a_stack_without_coating_or_tolerance_reports_plain_zeros() {
    let mut s = crate::session();
    for contributors in [
        json!([{"name": "Slot", "nominal": 2.0, "tolerance": 0.0}, {"name": "Pin", "nominal": 0.0, "sign": -1.0, "tolerance": 0.0}]),
        json!([{"name": "Slot", "nominal": 2.0}, {"name": "Pin", "nominal": 2.0, "sign": -1.0}]),
    ] {
        let r = run(&mut s, "inspect.tolerance_stack", json!({"contributors": contributors, "trials": 10}));
        let mut found = Vec::new();
        negative_zeros(&r, "reply", &mut found);
        assert!(found.is_empty(), "negative zero at {found:?} in {r}");
    }
}

/// Hostile inputs are cleanly refused with `BadParams` and never panic.
#[test]
fn hostile_tolerance_stack_params_never_panic() {
    let mut s = crate::session();
    let too_many: Vec<Value> = (0..257).map(|_| json!({"nominal": 1.0})).collect();
    for bad in [
        json!({}),
        json!({"contributors": []}),
        json!({"contributors": too_many}),
        json!({"contributors": [{"name": "   ", "nominal": 1.0}]}),
        json!({"contributors": [{}]}),
        json!({"contributors": [{"nominal": 1.0, "parameter": "p"}]}),
        json!({"contributors": [{"parameter": "missing_param"}]}),
        json!({"contributors": [{"nominal": 1.0, "tolerance": -0.1}]}),
        json!({"contributors": [{"nominal": 1.0, "tolerance": 0.1, "plus": 0.1}]}),
        json!({"contributors": [{"nominal": 1.0, "plus": -0.05, "minus": 0.05}]}),
        json!({"contributors": [{"nominal": 1.0, "sign": 0.0}]}),
        json!({"contributors": [{"nominal": 1.0, "coating_thickness": -0.01}]}),
        json!({"contributors": [{"nominal": 1.0, "coating_thickness": 0.01, "coating_tolerance": 0.02}]}),
        json!({"contributors": [{"nominal": 1.0, "coating_surfaces": 17}]}),
        json!({"contributors": [{"nominal": 1.0, "sigma_level": 0.0}]}),
        json!({"contributors": [{"nominal": 1.0, "sigma_level": 13.0}]}),
        json!({"contributors": [{"nominal": 1.0}], "rss_sigma": 0.0}),
        json!({"contributors": [{"nominal": 1.0}], "rss_sigma": -3.0}),
        json!({"contributors": [{"nominal": 1.0}], "trials": 0}),
        json!({"contributors": [{"nominal": 1.0}], "trials": 500_001}),
    ] {
        assert!(s.execute("inspect.tolerance_stack", &bad).is_err(), "accepted hostile params: {bad}");
    }
}

/// A reusable chain tied to a drawing dimension, rather than its displayed number.
fn drawing_stack() -> (Session, Value) {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "span", "expression": "80 mm"}));
    run(&mut s, "solid.box", json!({"length": "span", "width": 40, "height": 30, "body_name": "Box"}));
    run(&mut s, "drawing.create", json!({}));
    let drawing = solidcraft_doc::ids::encode(s.drawing("test").unwrap().id);
    let view = run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "view": "front", "scale": "1:1", "position_mm": [200, 150]}));
    let dimension = run(&mut s, "drawing.dimension.add", json!({"view": view["view"], "kind": {"length": {"edge": [40, 0, 30]}}}));
    assert_eq!(dimension["value"], 80.0);
    run(&mut s, "drawing.close", json!({}));
    let request = json!({
        "contributors": [
            {"name": "Housing span", "drawing_dimension": {"drawing": drawing, "dimension": dimension["dimension"]}, "tolerance": 0.1},
            {"name": "Insert", "nominal": 79, "tolerance": 0.2, "sign": -1}
        ],
        "trials": 16
    });
    (s, request)
}

#[test]
fn a_drawing_dimension_stack_follows_the_model_without_replacing_its_link() {
    let (mut s, request) = drawing_stack();
    let before = run(&mut s, "inspect.tolerance_stack", request.clone());
    assert!((before["nominal"].as_f64().unwrap() - 1.0).abs() < 1e-12);
    run(&mut s, "parameters.change", json!({"name": "span", "expression": "82 mm"}));
    let after = run(&mut s, "inspect.tolerance_stack", request.clone());
    assert!((after["nominal"].as_f64().unwrap() - 3.0).abs() < 1e-12);
    assert!((after["worst_case"]["min"].as_f64().unwrap() - 2.7).abs() < 1e-12);
    assert!((after["worst_case"]["max"].as_f64().unwrap() - 3.3).abs() < 1e-12);
    assert_eq!(after["contributors"][0]["drawing_dimension"], request["contributors"][0]["drawing_dimension"]);
    let schema = crate::schema::output_schema_for::<crate::schema::tolerance_stack::ToleranceStackReply>();
    assert!(crate::schema::tests::conforms(schema.as_value(), schema.as_value(), &after));
}

#[test]
fn a_lost_drawing_stack_link_names_the_contributor_and_never_uses_last_good() {
    let (mut s, request) = drawing_stack();
    run(&mut s, "inspect.tolerance_stack", request.clone());
    let feature = s.doc.features.last().unwrap().id;
    run(&mut s, "timeline.delete", json!({"feature": feature}));
    let error = s.execute("inspect.tolerance_stack", &request).unwrap_err().to_string();
    assert!(error.contains("contributors[0]") && error.contains("Housing span"), "{error}");
    assert!(error.contains(request["contributors"][0]["drawing_dimension"]["dimension"].as_str().unwrap()), "{error}");
    assert!(error.contains("lost") && error.contains("drawing.dimension.repair"), "{error}");
}

#[test]
fn linked_parameters_follow_edits_and_report_the_deleted_link() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "clearance", "expression": "0.123456789012345 mm"}));
    let request = json!({"contributors": [{"name": "Fit", "parameter": "clearance"}], "trials": 1});
    let before = run(&mut s, "inspect.tolerance_stack", request.clone());
    assert!((before["nominal"].as_f64().unwrap() - 0.123456789012345).abs() < 1e-16);
    run(&mut s, "parameters.change", json!({"name": "clearance", "expression": "0.5 mm"}));
    assert_eq!(run(&mut s, "inspect.tolerance_stack", request.clone())["nominal"], 0.5);
    run(&mut s, "parameters.delete", json!({"name": "clearance"}));
    let error = s.execute("inspect.tolerance_stack", &request).unwrap_err().to_string();
    assert!(error.contains("contributors[0]") && error.contains("Fit") && error.contains("clearance"), "{error}");
}

#[test]
fn a_parameter_with_angle_units_is_not_a_length_in_a_stack() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "tilt", "expression": "30 deg"}));
    let request = json!({"contributors": [{"name": "Wrong unit", "parameter": "tilt"}], "trials": 1});
    let error = s.execute("inspect.tolerance_stack", &request).unwrap_err().to_string();
    assert!(error.contains("tilt") && error.contains("length"), "{error}");
}

#[test]
fn a_drawing_stack_requires_one_source_and_valid_dimension_ids() {
    let (mut s, request) = drawing_stack();
    let source = request["contributors"][0]["drawing_dimension"].clone();
    for contributor in [
        json!({"nominal": 1, "drawing_dimension": source}),
        json!({"parameter": "span", "drawing_dimension": source}),
        json!({"drawing_dimension": {"drawing": "invalid", "dimension": source["dimension"]}}),
        json!({"drawing_dimension": {"drawing": source["drawing"], "dimension": "invalid"}}),
        json!({"drawing_dimension": {"drawing": source["drawing"], "dimension": source["dimension"], "member": 9999}}),
    ] {
        assert!(s.execute("inspect.tolerance_stack", &json!({"contributors": [contributor], "trials": 1})).is_err());
    }
}

#[test]
fn overridden_drawing_text_does_not_replace_the_geometric_nominal() {
    let (mut s, request) = drawing_stack();
    let source = &request["contributors"][0]["drawing_dimension"];
    run(&mut s, "drawing.open", json!({"drawing": source["drawing"]}));
    run(&mut s, "drawing.dimension.edit", json!({"dimension": source["dimension"], "set": {"override_text": "999.99"}}));
    run(&mut s, "drawing.close", json!({}));
    let reply = run(&mut s, "inspect.tolerance_stack", request);
    assert_eq!(reply["contributors"][0]["nominal"], 80.0);
    assert_eq!(reply["nominal"], 1.0);
}

#[test]
fn a_drawing_chain_requires_and_reads_the_selected_member() {
    let (mut s, request) = drawing_stack();
    let source = &request["contributors"][0]["drawing_dimension"];
    let drawing = solidcraft_doc::ids::decode(source["drawing"].as_str().unwrap()).unwrap();
    let dimension = solidcraft_doc::ids::decode(source["dimension"].as_str().unwrap()).unwrap();
    let view = s.doc.drawing(drawing).unwrap().dimension(dimension).unwrap().view;
    run(&mut s, "drawing.open", json!({"drawing": source["drawing"]}));
    let chain = run(
        &mut s,
        "drawing.dimension.add",
        json!({"view": solidcraft_doc::ids::encode(view), "kind": {"chain": {"points": [[0, 0, 0], [80, 0, 0], [80, 0, 30]]}}}),
    );
    let angle = run(
        &mut s,
        "drawing.dimension.add",
        json!({"view": solidcraft_doc::ids::encode(view), "kind": {"angle": {"a": [40, 0, 30], "b": [0, 0, 15]}}}),
    );
    run(&mut s, "drawing.close", json!({}));
    let mut linked = json!({"contributors": [{"drawing_dimension": {"drawing": source["drawing"], "dimension": chain["dimension"]}}], "trials": 1});
    let error = s.execute("inspect.tolerance_stack", &linked).unwrap_err().to_string();
    assert!(error.contains("member"), "{error}");
    linked["contributors"][0]["drawing_dimension"]["member"] = json!(0);
    let reply = run(&mut s, "inspect.tolerance_stack", linked.clone());
    // Along the first-to-last diagonal (80, 30), the 80 mm horizontal member projects to 80² / sqrt(80² + 30²).
    let expected = 74.906_334_205_523_56;
    assert!((reply["nominal"].as_f64().unwrap() - expected).abs() < 1e-10);
    linked["contributors"][0]["drawing_dimension"] = json!({"drawing": source["drawing"], "dimension": angle["dimension"]});
    let error = s.execute("inspect.tolerance_stack", &linked).unwrap_err().to_string();
    assert!(error.contains("angular") && error.contains("length"), "{error}");
}

#[test]
fn a_stack_reads_the_views_row_and_refuses_a_partially_rebuilt_row() {
    let (mut s, request) = drawing_stack();
    let source = &request["contributors"][0]["drawing_dimension"];
    let drawing = solidcraft_doc::ids::decode(source["drawing"].as_str().unwrap()).unwrap();
    let dimension = solidcraft_doc::ids::decode(source["dimension"].as_str().unwrap()).unwrap();
    let view = solidcraft_doc::ids::encode(s.doc.drawing(drawing).unwrap().dimension(dimension).unwrap().view);
    run(&mut s, "parameters.add", json!({"name": "R", "expression": "5 mm"}));
    run(&mut s, "solid.sphere", json!({"radius": "R"}));
    run(&mut s, "config.configure", json!({"params": ["span", "R"]}));
    run(&mut s, "config.row", json!({"name": "Long", "values": {"span": "82 mm", "R": "5 mm"}}));
    run(&mut s, "config.row", json!({"name": "Broken", "values": {"span": "82 mm", "R": "-1 mm"}}));
    run(&mut s, "drawing.open", json!({"drawing": source["drawing"]}));
    run(&mut s, "drawing.view.edit", json!({"view": view, "set": {"configuration": "Long"}}));
    assert_eq!(run(&mut s, "inspect.tolerance_stack", request.clone())["nominal"], 3.0);
    // The box still measures 82 mm, but the other feature in this row fails.
    run(&mut s, "drawing.view.edit", json!({"view": view, "set": {"configuration": "Broken"}}));
    let error = s.execute("inspect.tolerance_stack", &request).unwrap_err().to_string();
    assert!(error.contains("Housing span") && error.contains("Broken") && error.contains("failing feature"), "{error}");

    // The active row uses the placed model. No new errors are added by a view copy.
    let activated = run(&mut s, "config.activate", json!({"row": "Broken"}));
    assert_eq!(activated["errors"].as_array().unwrap().len(), 1, "{activated}");
    let error = s.execute("inspect.tolerance_stack", &request).unwrap_err().to_string();
    assert!(error.contains("Housing span") && error.contains("Broken") && error.contains("failing feature"), "{error}");
    // A healthy saved row can still be measured while the placed model is broken.
    run(&mut s, "drawing.view.edit", json!({"view": view, "set": {"configuration": "Long"}}));
    assert_eq!(run(&mut s, "inspect.tolerance_stack", request)["nominal"], 3.0);
}

#[test]
fn a_linked_drawing_source_cannot_measure_the_hosts_similarly_named_body() {
    let (mut s, request) = drawing_stack();
    let source = &request["contributors"][0]["drawing_dimension"];
    let id = solidcraft_doc::ids::decode(source["drawing"].as_str().unwrap()).unwrap();
    let mut drawing = (**s.doc.drawing(id).unwrap()).clone();
    drawing.sources[0].path = Some("another-design.sc".into());
    drawing.validate().unwrap();
    s.doc_mut().put_drawing(std::sync::Arc::new(drawing));
    let error = s.execute("inspect.tolerance_stack", &request).unwrap_err().to_string();
    assert!(error.contains("Housing span") && error.contains("linked design"), "{error}");
}
