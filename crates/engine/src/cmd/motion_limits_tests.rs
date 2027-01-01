//! The impacts on joint limits, compliant end-stops and end-of-stroke dampers in `motion.simulate`
//! (#24243, on the rigid stops of #9719), against closed forms: a bar swinging into a stop
//! (energy, impulse), a block pushed by a constant acceleration into rigid, compliant and damper
//! stops, the warnings about energy capacities, equal limits, driven values, ball joints, and what
//! the command refuses; then the warnings `joint.drive` and `motion.study` give for values beyond
//! limits.

use cad_geom::det::DetMath;
use serde_json::{Value, json};

use crate::Session;

const G: f64 = 9806.65;

fn run(s: &mut Session, cmd: &str, params: Value) -> Value {
    s.execute(cmd, &params).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

fn refused(s: &mut Session, params: Value) -> String {
    match s.execute("motion.simulate", &params) {
        Err(e) => e.to_string(),
        Ok(r) => panic!("{params} was accepted: {r}"),
    }
}

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or_else(|| panic!("not a number: {v}"))
}

fn near(got: f64, want: f64, rel: f64, what: &str) {
    assert!((got - want).abs() <= rel * want.abs().max(1e-12), "{what}: {got} vs {want} (relative tolerance {rel})");
}

fn part(s: &mut Session, name: &str, grounded: bool, size: [f64; 3], corner: [f64; 3]) {
    run(s, "component.activate", json!({"component": "root"}));
    run(s, "component.create", json!({"name": name, "grounded": grounded}));
    run(s, "solid.box", json!({"length": size[0], "width": size[1], "height": size[2], "corner": corner}));
}

fn frame(s: &mut Session) {
    part(s, "Frame", true, [200.0, 20.0, 20.0], [-50.0, 10.0, 0.0]);
}

/// A bar 10 × 10 × 100 mm hanging from a hinge about Y at the origin, its top face's centre.
fn bar(s: &mut Session) {
    frame(s);
    part(s, "Bar", false, [10.0, 10.0, 100.0], [-5.0, -5.0, -100.0]);
    run(
        s,
        "joint.create",
        json!({"type": "revolute", "name": "Bar hinge", "flip": true,
               "a": {"occurrence": "Frame", "point": [0, 0, 0], "z": [0, 1, 0]},
               "b": {"occurrence": "Bar", "point": [0, 0, 0], "z": [0, 1, 0]}}),
    );
}

/// A 10 mm cube that slides along X (the joint `Slide`, its value the distance in mm).
fn slide(s: &mut Session) -> u64 {
    frame(s);
    part(s, "Block", false, [10.0; 3], [-5.0; 3]);
    let joint = run(
        s,
        "joint.create",
        json!({"type": "slider", "name": "Slide", "flip": true,
               "a": {"occurrence": "Frame", "point": [0, 0, 0], "z": [1, 0, 0], "x": [0, 1, 0]},
               "b": {"occurrence": "Block", "point": [0, 0, 0], "z": [1, 0, 0], "x": [0, 1, 0]}}),
    );
    joint["joint"].as_u64().unwrap_or_else(|| panic!("{joint}"))
}

fn mass(s: &mut Session) -> f64 {
    num(&run(s, "motion.simulate", json!({"duration": 0.01}))["groups"][0]["mass_kg"])
}

fn value(sample: &Value) -> f64 {
    num(&sample["joints"][0]["values"][0])
}

fn impacts(r: &Value) -> &Vec<Value> {
    r["impacts"].as_array().unwrap_or_else(|| panic!("no impacts: {r}"))
}

fn warned(r: &Value, what: &str) -> bool {
    r["warnings"].as_array().is_some_and(|w| w.iter().any(|x| x.as_str().is_some_and(|x| x.contains(what))))
}

/// The bar's moment of inertia about its hinge per kg, m²: a box 0.01 × 0.1 about its axis, 0.05 m off it.
const BAR_INERTIA: f64 = (0.01 * 0.01 + 0.1 * 0.1) / 12.0 + 0.05 * 0.05;

/// The speed (rad/s) of the bar, let go at 30°, when it reaches `degrees` on the other side of
/// vertical: ½ I ω² = m g d (cos θ − cos 30°).
fn bar_speed(degrees: f64) -> f64 {
    (2.0 * G * 50.0 * (degrees.to_radians().det_cos() - 30f64.to_radians().det_cos()) / (BAR_INERTIA * 1e6)).sqrt()
}

fn swinging_bar(limits: Value) -> Session {
    let mut s = Session::default();
    bar(&mut s);
    run(&mut s, "joint.limits", json!({"joint": "Bar hinge", "min": limits[0], "max": limits[1]}));
    run(&mut s, "joint.drive", json!({"joint": "Bar hinge", "value": 30}));
    s
}

fn swing(s: &mut Session, extra: Value) -> Value {
    let mut p = json!({"duration": 1.0, "step": 0.001, "output_interval": 0.05});
    for (k, v) in extra.as_object().unwrap_or_else(|| panic!("{extra}")) {
        p[k] = v.clone();
    }
    run(s, "motion.simulate", p)
}

#[test]
fn a_swinging_bar_meets_its_lower_limit_and_the_impact_is_reported_with_its_energy() {
    let mut s = swinging_bar(json!([-10, 90]));
    let before = s.doc.occurrences.clone();
    let r = swing(&mut s, json!({}));
    assert_eq!(s.doc.occurrences, before, "read-only");
    let m = num(&r["groups"][0]["mass_kg"]);
    let first = &impacts(&r)[0];
    let omega = bar_speed(-10.0);
    assert_eq!(first["joint"], r["joints"][0]);
    assert_eq!((first["index"].as_u64(), first["bound"].as_str(), first["element"].as_str()), (Some(0), Some("min"), Some("end_stop")));
    near(num(&first["arrival_speed"]), omega.to_degrees(), 1e-3, "arrival speed, deg/s");
    // A rigid stop takes all the kinetic energy: ½ I ω², and the impulse is I ω.
    near(num(&first["absorbed_energy_j"]), 0.5 * m * BAR_INERTIA * omega * omega, 1e-3, "absorbed energy, J");
    near(num(&first["impulse"]), m * BAR_INERTIA * omega, 1e-3, "impulse, N·m·s");
    assert!(first.get("rebound_speed").is_none() && first.get("peak_force").is_none() && first.get("stroke_used").is_none(), "{first}");
    // The value never goes below the stop.
    let samples = r["samples"].as_array().unwrap_or_else(|| panic!("{r}"));
    assert!(samples.iter().all(|x| value(x) > -10.0 - 1e-6), "went through the stop");
    let schema = crate::schema::output_schema_for::<super::SimulateResult>();
    assert!(crate::schema::tests::conforms(schema.as_value(), schema.as_value(), &r), "{r}");
}

#[test]
fn an_entry_of_end_stops_makes_the_limits_of_one_joint_value_compliant() {
    let mut s = swinging_bar(json!([-10, 90]));
    let r = swing(&mut s, json!({"end_stops": {"limits": [{"joint": "Bar hinge", "stiffness": 50, "damping": 0.01}]}}));
    let first = &impacts(&r)[0];
    assert_eq!((first["element"].as_str(), first["bound"].as_str()), (Some("compliant_stop"), Some("min")), "{first}");
    near(num(&first["arrival_speed"]), bar_speed(-10.0).to_degrees(), 1e-3, "arrival speed, deg/s");
    assert!(num(&first["stroke_used"]) > 0.0 && num(&first["peak_force"]) > 0.0 && first.get("impulse").is_none(), "{first}");
    // Their energies are reported like a spring's.
    assert!(r["samples"][0]["energy"].get("dissipated").is_some(), "{}", r["samples"][0]["energy"]);
    // The rigid stops of a run without the entry say nothing of springs.
    let r = swing(&mut s, json!({}));
    assert_eq!(impacts(&r)[0]["element"], "end_stop");
}

/// A block of mass m pushed along X by 1 m/s²: from rest it reaches 50 mm at t = 0.316 s with
/// √(2·1000·50) = 316.2 mm/s; a rigid stop takes m·a·d = 0.05·m J of it.
#[test]
fn a_block_pushed_into_a_rigid_stop_arrives_with_the_speed_of_a_uniform_acceleration() {
    let mut s = Session::default();
    let joint = slide(&mut s);
    run(&mut s, "joint.limits", json!({"joint": "Slide", "min": -100, "max": 50}));
    let m = mass(&mut s);
    let r = run(&mut s, "motion.simulate", json!({"duration": 1.0, "step": 0.0005, "output_interval": 0.1, "gravity": [1000, 0, 0]}));
    let hits = impacts(&r);
    assert_eq!(hits.len(), 1, "a rigid stop holds it: {hits:?}");
    let first = &hits[0];
    assert_eq!((first["joint"].as_u64(), first["bound"].as_str()), (Some(joint), Some("max")));
    near(num(&first["time"]), (2.0 * 50.0 / 1000.0_f64).sqrt(), 1e-5, "time");
    near(num(&first["arrival_speed"]), (2.0 * 1000.0 * 50.0_f64).sqrt(), 1e-5, "arrival speed, mm/s");
    near(num(&first["absorbed_energy_j"]), 0.05 * m, 1e-4, "absorbed energy, J");
    near(num(&first["impulse"]), m * (2.0 * 1000.0 * 50.0_f64).sqrt() * 1e-3, 1e-5, "impulse, N·s");
    let end = &r["samples"][10];
    assert!((value(end) - 50.0).abs() < 1e-6, "it rests on the stop: {}", end["joints"]);
    assert!(num(&end["joints"][0]["values"][0]) <= 50.0 + 1e-6);
}

/// A compliant stop of 50 N/mm: m·p̈ = m·a − k·p from the arrival speed v, so it is pressed to
/// p = p₀ + √(p₀² + (v/ω)²), p₀ = m·a/k and ω² = k/m, with a force of k·p at most.
#[test]
fn a_compliant_stop_is_pressed_in_by_the_energy_it_stops() {
    let mut s = Session::default();
    slide(&mut s);
    run(&mut s, "joint.limits", json!({"joint": "Slide", "min": -100, "max": 50}));
    let m = mass(&mut s);
    let r = run(
        &mut s,
        "motion.simulate",
        json!({"duration": 0.35, "step": 2e-5, "output_interval": 0.05, "gravity": [1000, 0, 0], "end_stops": {"stiffness": 50}}),
    );
    let first = &impacts(&r)[0];
    assert_eq!(first["element"], "compliant_stop");
    let (k, a, v) = (50.0 * 1e3, 1.0, (2.0 * 1000.0 * 50.0_f64).sqrt() * 1e-3);
    let omega = (k / m).sqrt();
    let p0 = m * a / k;
    let pressed = (p0 + (p0 * p0 + (v / omega).det_powi(2)).sqrt()) * 1e3;
    near(num(&first["stroke_used"]), pressed, 2e-2, "penetration, mm");
    near(num(&first["peak_force"]), 50.0 * pressed, 2e-2, "peak force, N");
    near(num(&first["arrival_speed"]), v * 1e3, 1e-4, "arrival speed");
    assert!(num(&first["absorbed_energy_j"]).abs() < 1e-9, "an undamped spring takes nothing: {first}");
    assert!(first.get("impulse").is_none() && first.get("bottomed_out").is_none(), "{first}");
}

/// A damper whose force is 8 m newtons whatever the stroke or speed, 20 mm before a stop at
/// 100 mm: it is entered at 400 mm/s (a·80 mm) and the net deceleration is 7000 mm/s², so the
/// stroke it takes is v²/2·7000 = 11.43 mm, and it absorbs F·x = 8·m·0.01143 J.
#[test]
fn a_damper_takes_the_stroke_and_energy_its_force_curve_implies() {
    let mut s = Session::default();
    slide(&mut s);
    run(&mut s, "joint.limits", json!({"joint": "Slide", "min": -100, "max": 100}));
    let m = mass(&mut s);
    let f0 = 8.0 * m;
    let damper = json!({"joint": "Slide", "bound": "max", "stroke": 20, "model": "table", "table": [[0, f0], [20, f0]]});
    let params = json!({"duration": 0.5, "step": 1e-4, "output_interval": 0.05, "gravity": [1000, 0, 0], "dampers": [damper]});
    let r = run(&mut s, "motion.simulate", params);
    let hits = impacts(&r);
    assert_eq!(hits.len(), 1, "{hits:?}");
    let hit = &hits[0];
    assert_eq!((hit["element"].as_str(), hit["bound"].as_str(), hit["bottomed_out"].as_bool()), (Some("damper"), Some("max"), Some(false)));
    near(num(&hit["time"]), 0.4, 1e-4, "time");
    near(num(&hit["arrival_speed"]), 400.0, 1e-4, "arrival speed");
    let stroke = 400.0_f64.det_powi(2) / (2.0 * 7000.0);
    near(num(&hit["stroke_used"]), stroke, 1e-2, "stroke used, mm");
    near(num(&hit["peak_force"]), f0, 1e-6, "peak force, N");
    near(num(&hit["absorbed_energy_j"]), f0 * stroke * 1e-3, 2e-2, "absorbed energy, J");
    assert!(!warned(&r, "capacity") && !warned(&r, "bottomed"), "{}", r["warnings"]);
    // The value stopped in the stroke, 11 mm in.
    let end = &r["samples"][10];
    assert!((value(end) - (80.0 + stroke)).abs() < 0.1, "{}", end["joints"]);
}

#[test]
fn a_damper_that_bottoms_out_says_so_and_the_stop_behind_it_takes_the_rest() {
    let mut s = Session::default();
    slide(&mut s);
    run(&mut s, "joint.limits", json!({"joint": "Slide", "min": -100, "max": 100}));
    let m = mass(&mut s);
    // 1.5·m newtons is a net deceleration of 500 mm/s²: 160 mm²/s² ÷ 1000 = 160 mm to stop in 20.
    let damper = json!({"joint": "Slide", "bound": "max", "stroke": 20, "model": "table", "table": [[0, 1.5 * m], [20, 1.5 * m]]});
    let r =
        run(&mut s, "motion.simulate", json!({"duration": 0.6, "step": 2e-4, "output_interval": 0.05, "gravity": [1000, 0, 0], "dampers": [damper]}));
    let hits = impacts(&r);
    assert_eq!(hits.len(), 2, "{hits:?}");
    assert_eq!((hits[0]["element"].as_str(), hits[0]["bottomed_out"].as_bool()), (Some("damper"), Some(true)));
    near(num(&hits[0]["stroke_used"]), 20.0, 1e-6, "stroke used");
    assert_eq!(hits[1]["element"], "end_stop");
    // It leaves the damper at v² = 400² − 2·500·20 → 374.2 mm/s and meets the stop with that.
    near(num(&hits[1]["arrival_speed"]), (400.0_f64.det_powi(2) - 2.0 * 500.0 * 20.0).sqrt(), 1e-3, "speed at the stop");
    assert!(warned(&r, "bottomed out"), "{}", r["warnings"]);
}

#[test]
fn damper_capacities_warn_per_impact_and_per_hour() {
    let mut s = Session::default();
    slide(&mut s);
    run(&mut s, "joint.limits", json!({"joint": "Slide", "min": -100, "max": 100}));
    let m = mass(&mut s);
    let absorbed = 8.0 * m * (400.0_f64.det_powi(2) / 14000.0) * 1e-3;
    let with = |caps: Value| {
        let mut damper = json!({"joint": "Slide", "bound": "max", "stroke": 20, "model": "table", "table": [[0, 8.0 * m], [20, 8.0 * m]]});
        for (k, v) in caps.as_object().unwrap_or_else(|| panic!("{caps}")) {
            damper[k] = v.clone();
        }
        json!({"duration": 0.5, "step": 1e-4, "output_interval": 0.05, "gravity": [1000, 0, 0], "dampers": [damper]})
    };
    // Room to spare in one impact, and in an hour of impacts like it.
    let r = run(&mut s, "motion.simulate", with(json!({"max_energy_per_impact_j": 2.0 * absorbed, "max_energy_per_hour_j": 1e6 * absorbed})));
    assert!(!warned(&r, "capacity"), "{}", r["warnings"]);
    // Too little for one impact.
    let r = run(&mut s, "motion.simulate", with(json!({"max_energy_per_impact_j": 0.5 * absorbed})));
    assert!(warned(&r, "per impact") && warned(&r, "the damper at the max limit of value 0 of joint `Slide`"), "{}", r["warnings"]);
    assert!(!warned(&r, "per hour"));
    // One impact in half a second, extrapolated: 7200 of them an hour.
    let r = run(&mut s, "motion.simulate", with(json!({"max_energy_per_hour_j": 5000.0 * absorbed})));
    assert!(warned(&r, "per hour") && warned(&r, "if it goes on like that"), "{}", r["warnings"]);
    assert!(!warned(&r, "per impact"));
}

#[test]
fn equal_limits_hold_the_joint_where_it_is() {
    let mut s = swinging_bar(json!([30, 30]));
    let r = swing(&mut s, json!({"duration": 0.3}));
    let samples = r["samples"].as_array().unwrap_or_else(|| panic!("{r}"));
    assert!(samples.iter().all(|x| (value(x) - 30.0).abs() < 1e-6), "{}", r["samples"][3]["joints"]);
    assert!(r.get("impacts").is_none(), "{r}");
    assert!(num(&samples[samples.len() - 1]["energy"]["kinetic"]).abs() < 1e-9);
}

#[test]
fn a_driven_value_keeps_its_rigid_stops_and_says_so() {
    let mut s = swinging_bar(json!([-10, 90]));
    let drive = json!([{"joint": "Bar hinge", "profile": {"type": "constant", "value": 30}}]);
    // Held inside its limits by its drive, the bar meets no stop.
    let r = swing(&mut s, json!({"drives": drive}));
    assert!(r.get("impacts").is_none(), "{r}");
    assert!(r["samples"].as_array().is_some_and(|x| x.iter().all(|x| (value(x) - 30.0).abs() < 1e-6)), "{r}");
    // A force element cannot act on a driven value: compliant end-stops and dampers asked for on it
    // are left out, and the run says so (its rigid stops still hold the drive at a limit).
    let damper = json!([{"joint": "Bar hinge", "bound": "min", "stroke": 5, "c": 0.1}]);
    let r = swing(&mut s, json!({"drives": drive, "end_stops": {"stiffness": 50}, "dampers": damper}));
    assert!(warned(&r, "stay rigid stops: it is driven"), "{}", r["warnings"]);
    assert!(warned(&r, "is not applied: it is driven"), "{}", r["warnings"]);
}

#[test]
fn a_ball_joint_with_limits_runs_with_its_limits_left_out() {
    let mut s = Session::default();
    frame(&mut s);
    part(&mut s, "Ball", false, [10.0; 3], [-5.0; 3]);
    run(
        &mut s,
        "joint.create",
        json!({"type": "ball", "name": "Socket", "flip": true,
               "a": {"occurrence": "Frame", "point": [0, 0, 0], "z": [0, 0, 1], "x": [1, 0, 0]},
               "b": {"occurrence": "Ball", "point": [0, 0, 0], "z": [0, 0, 1], "x": [1, 0, 0]}}),
    );
    run(&mut s, "joint.limits", json!({"joint": "Socket", "index": 0, "min": -10, "max": 10}));
    // As the stops of #9719 have it: the run goes on and says the limits are left out.
    let r = run(&mut s, "motion.simulate", json!({"duration": 0.1}));
    assert!(warned(&r, "ball joint `Socket`: its limits are not simulated"), "{}", r["warnings"]);
    assert!(r.get("impacts").is_none(), "{r}");
    // Nor can an end-stop or a damper be put on them.
    let e = refused(&mut s, json!({"duration": 0.1, "end_stops": {"limits": [{"joint": "Socket", "stiffness": 5}]}}));
    assert!(e.contains("no motion limit"), "{e}");
    let e = refused(&mut s, json!({"duration": 0.1, "dampers": [{"joint": "Socket", "bound": "min", "stroke": 5, "c": 1}]}));
    assert!(e.contains("no value a damper can act on"), "{e}");
}

#[test]
fn bad_end_stops_and_dampers_are_refused_with_the_field_named() {
    let mut s = swinging_bar(json!([-10, 90]));
    let damper = |extra: Value| {
        let mut d = json!({"joint": "Bar hinge", "bound": "min", "stroke": 5, "c": 0.1});
        for (k, v) in extra.as_object().unwrap_or_else(|| panic!("{extra}")) {
            d[k] = v.clone();
        }
        d
    };
    for (extra, what) in [
        // A rigid stop has no bounce: there is no restitution to give.
        (json!({"end_stops": {"restitution": 0.5}}), "restitution"),
        (json!({"end_stops": {"damping": 1}}), "stiffness"),
        (json!({"end_stops": {"stiffness": 0}}), "stiffness"),
        (json!({"end_stops": {"stiffness": 5, "damping": -1}}), "damping"),
        (json!({"end_stops": {"limits": [{"joint": "Nowhere"}]}}), "Nowhere"),
        (json!({"end_stops": {"limits": [{"joint": "Bar hinge", "index": 3}]}}), "no value 3"),
        (json!({"end_stops": {"limits": [{"joint": "Bar hinge", "bound": "min", "stiffness": 5}]}}), "both rigid or both compliant"),
        (json!({"end_stops": {"limits": [{"joint": "Bar hinge"}, {"joint": "Bar hinge", "bound": "min"}]}}), "already has an entry"),
        (json!({"dampers": [damper(json!({"joint": "Nowhere"}))]}), "Nowhere"),
        (json!({"dampers": [damper(json!({"stroke": 0}))]}), "stroke"),
        (json!({"dampers": [damper(json!({"stroke": -1}))]}), "stroke"),
        (json!({"dampers": [damper(json!({"stroke": 150}))]}), "longer than the travel"),
        (json!({"dampers": [damper(json!({"c": -1}))]}), "`c`"),
        (json!({"dampers": [damper(json!({"c": null}))]}), "coefficient"),
        (json!({"dampers": [damper(json!({"table": [[0, 1], [1, 2]]}))]}), "table"),
        (json!({"dampers": [damper(json!({"model": "table", "table": [[0, 1], [1, 2]]}))]}), "`c`"),
        (json!({"dampers": [damper(json!({"c": null, "model": "table"}))]}), "needs `table`"),
        (json!({"dampers": [damper(json!({"c": null, "model": "table", "table": [[2, 1], [1, 2]]}))]}), "table"),
        (json!({"dampers": [damper(json!({"c": null, "model": "table", "table": []}))]}), "1 to"),
        (json!({"dampers": [damper(json!({"c": null, "model": "table", "table": [[0, -1]]}))]}), "forces of 0 or more"),
        (json!({"dampers": [damper(json!({"return_spring": {"stiffness": -1}}))]}), "return_spring"),
        (json!({"dampers": [damper(json!({"max_energy_per_impact_j": 0}))]}), "max_energy_per_impact_j"),
        (json!({"dampers": [damper(json!({"max_energy_per_hour_j": -5}))]}), "max_energy_per_hour_j"),
        (json!({"dampers": [damper(json!({})), damper(json!({}))]}), "already has a damper"),
        (json!({"dampers": [damper(json!({"stroke": 60, "bound": "min"})), damper(json!({"stroke": 60, "bound": "max"}))]}), "overlap"),
        (json!({"dampers": [damper(json!({"index": 2}))]}), "no value 2"),
        // Past 1e12 as given, the message names that limit and not only the lower one.
        (json!({"end_stops": {"stiffness": 1e12}}), "above 0 and below 1e12"),
        (json!({"end_stops": {"stiffness": 5, "damping": 1e12}}), "0 or more and below 1e12"),
        (json!({"dampers": [damper(json!({"c": 1e12}))]}), "`c` must be 0 or more and below 1e12"),
        (json!({"dampers": [damper(json!({"return_spring": {"stiffness": 1e12}}))]}), "each be 0 or more and below 1e12"),
        (json!({"dampers": [damper(json!({"return_spring": {"stiffness": 1, "preload": 1e12}}))]}), "each be 0 or more and below 1e12"),
        (json!({"dampers": [damper(json!({"c": null, "model": "table", "table": [[0, 1e12], [1, 1e12]]}))]}), "and below 1e12"),
        // Past 1e12 once in the solver's units (mN·mm per rad): refused, not turned into infinity.
        (json!({"end_stops": {"stiffness": 1e7}}), "too large"),
        (json!({"dampers": [damper(json!({"c": 1e7}))]}), "too large"),
        (json!({"dampers": [damper(json!({"c": null, "model": "table", "table": [[0, 1e7], [1, 1e7]]}))]}), "too large"),
    ] {
        let mut p = json!({"duration": 0.1});
        for (k, v) in extra.as_object().unwrap_or_else(|| panic!("{extra}")) {
            p[k] = v.clone();
        }
        let e = refused(&mut s, p);
        assert!(e.contains(what), "{extra}: {e}");
    }
    // No limits on the value: nothing to stop at, nothing for a damper to end its stroke on.
    let mut s = Session::default();
    bar(&mut s);
    let e = refused(&mut s, json!({"duration": 0.1, "dampers": [{"joint": "Bar hinge", "bound": "min", "stroke": 5, "c": 1}]}));
    assert!(e.contains("no motion limits") && e.contains("joint.limits"), "{e}");
    let e = refused(&mut s, json!({"duration": 0.1, "end_stops": {"limits": [{"joint": "Bar hinge"}]}}));
    assert!(e.contains("no motion limit"), "{e}");
    // A run with no limits and no stops replies as it did: no impacts.
    let r = run(&mut s, "motion.simulate", json!({"duration": 0.05}));
    assert!(r.get("impacts").is_none(), "{r}");
}

// ---- joint.drive and motion.study ----

#[test]
fn joint_drive_warns_of_a_value_beyond_its_limits_instead_of_holding_it_silently() {
    let mut s = Session::default();
    bar(&mut s);
    run(&mut s, "joint.limits", json!({"joint": "Bar hinge", "min": -10, "max": 90}));
    let r = run(&mut s, "joint.drive", json!({"joint": "Bar hinge", "value": 120}));
    let warnings = r["warnings"].as_array().unwrap_or_else(|| panic!("no warnings: {r}"));
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    let text = warnings[0].as_str().unwrap_or_default();
    assert!(text.contains("Bar hinge") && text.contains("120 deg, above its max limit of 90 deg") && text.contains("held at the limit"), "{text}");
    // It is held, as before.
    assert_eq!(r["held"][0]["value"], 90.0, "{r}");
    let r = run(&mut s, "joint.drive", json!({"joint": "Bar hinge", "value": -45}));
    assert!(r["warnings"][0].as_str().unwrap_or_default().contains("-45 deg, below its min limit of -10 deg"), "{r}");
    // Inside, on a limit, or with no limits at all: no warning, and no `warnings` key.
    for v in [0, 90, -10] {
        let r = run(&mut s, "joint.drive", json!({"joint": "Bar hinge", "value": v}));
        assert!(r.get("warnings").is_none(), "{v}: {r}");
    }
    let mut free = Session::default();
    bar(&mut free);
    let r = run(&mut free, "joint.drive", json!({"joint": "Bar hinge", "value": 500}));
    assert!(r.get("warnings").is_none(), "{r}");
}

#[test]
fn motion_study_warns_of_keys_beyond_their_joint_limits() {
    let mut s = Session::default();
    bar(&mut s);
    run(&mut s, "joint.limits", json!({"joint": "Bar hinge", "min": -10, "max": 90}));
    let r = run(
        &mut s,
        "motion.study",
        json!({"name": "Swing", "steps": 100, "keys": [{"joint": "Bar hinge", "points": [[0, 0], [50, 120], [100, 150]]}]}),
    );
    let warnings = r["warnings"].as_array().unwrap_or_else(|| panic!("no warnings: {r}"));
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    let text = warnings[0].as_str().unwrap_or_default();
    assert!(
        text.contains("Bar hinge")
            && text.contains("2 of its 3 points")
            && text.contains("step 100")
            && text.contains("150 deg, above its max limit of 90 deg"),
        "{text}"
    );
    // The study is saved as asked.
    assert_eq!(r["keys"], 1);
    // Keys within the limits, or on joints with none, bring no warnings.
    let r = run(&mut s, "motion.study", json!({"study": "Swing", "keys": [{"joint": "Bar hinge", "points": [[0, 0], [100, 90]]}]}));
    assert!(r.get("warnings").is_none(), "{r}");
    let mut free = Session::default();
    bar(&mut free);
    let r = run(&mut free, "motion.study", json!({"keys": [{"joint": "Bar hinge", "points": [[0, 0], [100, 500]]}]}));
    assert!(r.get("warnings").is_none(), "{r}");
}

/// #29578: a joint that a motion link moves stops at its limit while its driver goes on; the
/// drive's reply says so instead of answering as for any other drive.
#[test]
fn joint_drive_warns_when_a_linked_joint_is_held_at_its_limit() {
    let mut s = Session::default();
    bar(&mut s);
    part(&mut s, "Block", false, [10.0; 3], [95.0, -5.0, -5.0]);
    run(
        &mut s,
        "joint.create",
        json!({"type": "slider", "name": "Slide", "flip": true,
               "a": {"occurrence": "Frame", "point": [100, 0, 0], "z": [1, 0, 0], "x": [0, 1, 0]},
               "b": {"occurrence": "Block", "point": [100, 0, 0], "z": [1, 0, 0], "x": [0, 1, 0]}}),
    );
    run(&mut s, "joint.limits", json!({"joint": "Slide", "min": -20, "max": 20}));
    run(&mut s, "joint.motion_link", json!({"a": "Bar hinge", "b": "Slide", "ratio": 0.5}));
    // Within the slide's travel: nothing to say.
    let r = run(&mut s, "joint.drive", json!({"joint": "Bar hinge", "value": 10}));
    assert!(r.get("warnings").is_none(), "{r}");
    // Past it: the hinge turns on, the slide stays at 20 mm, and the reply says which and why.
    let r = run(&mut s, "joint.drive", json!({"joint": "Bar hinge", "value": 90}));
    assert!(warned(&r, "joint `Slide`: its motion link from `Bar hinge` asks for"), "{r}");
    assert!(warned(&r, "above its max limit of 20 mm"), "{r}");
    // Back within it, the warning goes.
    let r = run(&mut s, "joint.drive", json!({"joint": "Bar hinge", "value": -10}));
    assert!(r.get("warnings").is_none(), "{r}");
}
