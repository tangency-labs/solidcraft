//! `motion.fit_linkage` and `motion.set_linkage` (#44942) on the issue's linkage, whose marker is
//! at (30 − r sin θ, r cos θ) for arms of length r, and on linkages worked out by hand.

use cad_geom::det::DetMath;
use cad_values::Vec3;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;

use super::{four_bar, meet, near, occ, part, pin, place, run};
use crate::Session;
use crate::cmd::motion::fit;
use crate::schema::motion_fit::LinkageVerdict;

/// Ground pivots at (0, 0) and (`ground`, 0), the crank pin at `p`, the rocker pin at `q`.
fn linkage(ground: f64, p: Vec3, q: Vec3) -> Session {
    let mut s = Session::default();
    let (o2, o4) = (Vec3::ZERO, Vec3::new(ground, 0.0, 0.0));
    for (name, c) in [("Ground", o2), ("Crank", p), ("Coupler", (p + q) * 0.5), ("Rocker", q)] {
        part(&mut s, name, [c.x, c.y, -5.0]);
    }
    let g = occ(&s, "Ground");
    run(&mut s, "occurrence.ground", json!({"occurrence": g, "grounded": true}));
    pin(&mut s, "revolute", "Crank", "Ground", "Crank", o2, Vec3::Z);
    // One joint the other way round: its value then turns the other way too.
    pin(&mut s, "revolute", "Crank pin", "Coupler", "Crank", p, Vec3::Z);
    pin(&mut s, "revolute", "Rocker pin", "Coupler", "Rocker", q, Vec3::Z);
    pin(&mut s, "revolute", "Rocker", "Ground", "Rocker", o4, Vec3::Z);
    s
}

/// The issue's linkage with upright arms of length `r`.
fn arms(r: f64) -> Session {
    linkage(60.0, Vec3::new(0.0, r, 0.0), Vec3::new(60.0, r, 0.0))
}

/// The same with the arms' length a parameter that places the holes the joints sit in, and one for
/// how thick the coupler is, on the crank's top at 2.
fn arms_by_parameter(r: f64) -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "arm", "expression": format!("{r} mm")}));
    run(&mut s, "parameters.add", json!({"name": "half", "expression": "arm / 2"}));
    run(&mut s, "parameters.add", json!({"name": "thick", "expression": "2 mm"}));
    for (name, pins) in [
        ("Ground", [json!([0, 0, -2]), json!([60, 0, -2])]),
        ("Crank", [json!([0, 0, 0]), json!([0, "arm", 0])]),
        ("Coupler", [json!([0, "arm", 3]), json!([60, "arm", 3])]),
        ("Rocker", [json!([60, 0, 0]), json!([60, "arm", 0])]),
    ] {
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": name, "grounded": name == "Ground"}));
        for base in pins {
            run(&mut s, "solid.cylinder", json!({"base": base, "radius": 3, "height": if name == "Coupler" { "thick" } else { "2 mm" }}));
        }
    }
    for (name, a, b, x, y, za, zb) in [
        ("Crank", "Ground", "Crank", 0.0, 0.0, 0.0, 0.0),
        ("Crank pin", "Crank", "Coupler", 0.0, r, 2.0, 3.0),
        ("Rocker pin", "Coupler", "Rocker", 60.0, r, 3.0, 2.0),
        ("Rocker", "Ground", "Rocker", 60.0, 0.0, 0.0, 0.0),
    ] {
        let at = |o: &str, z: f64| json!({"occurrence": o, "face": [x, y, z], "x": [1, 0, 0]});
        let j = run(&mut s, "joint.create", json!({"type": "revolute", "a": at(a, za), "b": at(b, zb), "name": name}));
        assert_eq!(j["conflicts"].as_array().map(Vec::len), Some(0), "{j}");
    }
    s
}

/// The issue's targets, for arms of 20 mm: (30 − 20 sin θ, 20 cos θ).
fn targets() -> Value {
    json!([{"point": [30, 20], "angle": 0}, {"point": [20, 17.320508], "angle": 30}, {"point": [12.679492, 10], "angle": 60}])
}

fn tied(min: f64, max: f64) -> Value {
    json!([{"dimensions": ["crank", "rocker"], "min": min, "max": max}])
}

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or(f64::NAN)
}

fn refused(s: &mut Session, id: &str, p: Value, why: &str) {
    let (before, steps) = (s.doc.to_json(), s.undo.len());
    let e = s.execute(id, &p).expect_err("refused").to_string();
    assert!(e.contains(why), "{e} should say {why}");
    assert!(s.doc.to_json() == before && s.undo.len() == steps, "a refused call changes nothing");
}

fn kinds(c: &Value) -> Vec<&str> {
    c["problems"].as_array().into_iter().flatten().filter_map(|p| p["kind"].as_str()).collect()
}

/// The marker with arms of 20 mm at `deg`.
fn formula(deg: f64) -> Vec3 {
    let t = deg.to_radians();
    Vec3::new(30.0 - 20.0 * t.det_sin(), 20.0 * t.det_cos(), 0.0)
}

#[test]
fn the_arms_of_the_reference_linkage_come_out_at_20() {
    for turned in [0.0, 40.0] {
        let mut s = arms(17.0);
        run(&mut s, "joint.drive", json!({"joint": "Crank", "value": turned}));
        let at = place(&s, "Coupler", Vec3::new(30.0, 17.0, 0.0));
        let before = s.doc.to_json();
        let r = run(
            &mut s,
            "motion.fit_linkage",
            json!({"joint": "Crank", "occurrence": "Coupler", "point": [at.x, at.y, at.z], "targets": targets(), "vary": tied(15.0, 25.0), "from": 0}),
        );
        assert_eq!(s.doc.to_json(), before, "the search changes nothing");
        assert_eq!(r["linkage"]["joints"], json!(["Crank", "Crank pin", "Rocker pin", "Rocker"]));
        assert!(
            (num(&r["linkage"]["angle"]) - turned).abs() < 1e-6 && (num(&r["linkage"]["lengths"]["crank"]) - 17.0).abs() < 1e-6,
            "{}",
            r["linkage"]
        );
        let c = &r["candidates"][0];
        assert_eq!(c["verdict"], "fits", "{r}");
        assert!((num(&c["set"][0]["value"]) - 20.0).abs() < 2e-3 && num(&c["worst_error"]) < 2e-3, "{}", c["set"]);
        assert!(
            c["problems"] == json!([]) && num(&c["replay"]["poses"]) >= 13.0 && num(&c["replay"]["largest_difference"]) < 1e-4,
            "{}",
            c["replay"]
        );
        // The transmission angle of a parallelogram is the arm's angle to the coupler: 30° at 60°.
        assert!(
            (num(&c["least_transmission"][0]) - 30.0).abs() < 1e-3 && (num(&c["least_transmission"][1]) - 60.0).abs() < 1e-6,
            "{}",
            c["least_transmission"]
        );
        assert!(r["search"]["complete"] == true && r["search"]["starts_done"] == r["search"]["starts"], "{}", r["search"]);
        assert!(c["path"].as_array().is_some_and(|p| p.len() > 10), "{}", c["path"]);
        for p in c["path"].as_array().into_iter().flatten() {
            let (x, y) = (num(&p[0]) - 30.0, num(&p[1]));
            assert!((x.det_hypot(y) - 20.0).abs() < 2e-3, "{p}");
        }
    }
}

#[test]
fn arms_too_short_for_the_targets_are_no_fit() {
    let mut s = arms(17.0);
    let r = run(
        &mut s,
        "motion.fit_linkage",
        json!({"joint": "Crank", "occurrence": "Coupler", "point": [30, 17, 0], "targets": targets(), "vary": tied(15.0, 18.0)}),
    );
    let list = r["candidates"].as_array().cloned().unwrap_or_default();
    assert!(!list.is_empty() && list.iter().all(|c| c["verdict"] == "misses" && num(&c["worst_error"]) >= 2.0 - 1e-6), "{r}");
    // An arm of 18 is 2 mm short of 20 at each pose.
    let c = &list[0];
    assert!((num(&c["set"][0]["value"]) - 18.0).abs() < 1e-3 && (num(&c["hits"][0]["error"]) - 2.0).abs() < 1e-3, "{c}");
}

#[test]
fn a_result_is_set_in_one_step_and_the_study_stays() {
    let mut s = arms(17.0);
    run(&mut s, "motion.study", json!({"name": "Swing", "steps": 6, "keys": [{"joint": "Crank", "points": [[0, 0], [6, 60]]}]}));
    let studies = s.doc.assembly.studies.clone();
    let (before, steps) = (s.doc.to_json(), s.undo.len());
    let r = run(&mut s, "motion.set_linkage", json!({"joint": "Crank", "set": [{"dimensions": ["crank", "rocker"], "value": 20}]}));
    assert_eq!(r["joints"], json!(["Crank pin", "Rocker pin"]), "{r}");
    assert!((num(&r["lengths"]["crank"]) - 20.0).abs() < 1e-6 && (num(&r["lengths"]["coupler"]) - 60.0).abs() < 1e-6, "{r}");
    assert!(s.doc.assembly.studies == studies && s.undo.len() == steps + 1);
    for deg in [0.0, 15.0, 30.0, 60.0] {
        let j = run(&mut s, "joint.drive", json!({"joint": "Crank", "value": deg}));
        assert_eq!(j["conflicts"], json!([]), "{j}");
        // The point 30 along the coupler from the crank pin, picked with the arms at 17.
        assert!(
            near(place(&s, "Coupler", Vec3::new(30.0, 17.0, 0.0)), formula(deg)),
            "{deg}: {:?}",
            place(&s, "Coupler", Vec3::new(30.0, 17.0, 0.0))
        );
    }
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).expect("opens"));
    let again = run(&mut reopened, "motion.fit_linkage", json!({"joint": "Crank", "occurrence": "Coupler", "point": [0, 0, 0]}));
    assert!((num(&again["linkage"]["lengths"]["rocker"]) - 20.0).abs() < 1e-6, "saved and opened again: {again}");
    while s.undo.len() > steps {
        run(&mut s, "edit.undo", json!({}));
    }
    assert_eq!(s.doc.to_json(), before, "one undo takes all of it back");
}

#[test]
fn a_parameter_that_builds_the_arms_is_fitted_and_set() {
    let mut s = arms_by_parameter(17.0);
    // The coupler, 2 thick, sits on the crank's top at 2.
    let marker = json!({"joint": "Crank", "occurrence": "Coupler", "point": [0, 17, 4], "point_ref": {"occurrence": "Coupler", "face": [0, 17, 4]}});
    let ask = |more: Value| {
        let mut p = marker.clone();
        for (k, v) in more.as_object().into_iter().flatten() {
            p[k] = v.clone();
        }
        p
    };
    // The crank pin itself, 30 left of the coupler's middle.
    let points = json!([{"point": [0, 20], "angle": 0}, {"point": [-10, 17.320508], "angle": 30}, {"point": [-17.320508, 10], "angle": 60}]);
    let r = run(&mut s, "motion.fit_linkage", ask(json!({"targets": points, "vary": [{"parameter": "arm", "min": 15, "max": 25}]})));
    let c = &r["candidates"][0];
    assert!(c["verdict"] == "fits" && (num(&c["set"][0]["value"]) - 20.0).abs() < 2e-3, "{r}");
    assert!(num(&r["search"]["rebuilt"]) <= 6.0, "a length that places holes is worked out from a few builds: {}", r["search"]);
    // The joints sit on the parts' faces, which only the parameter moves.
    let crank = r["linkage"]["dimensions"].as_array().into_iter().flatten().find(|d| d["dimension"] == "crank").cloned().unwrap_or_default();
    assert!(crank["fixed"].as_str().is_some_and(|w| w.contains("'Crank pin'")), "{crank}");
    refused(&mut s, "motion.fit_linkage", ask(json!({"targets": points, "vary": tied(15.0, 25.0)})), "sits on geometry");
    refused(
        &mut s,
        "motion.fit_linkage",
        ask(json!({"targets": points, "vary": [{"parameter": "half", "min": 5, "max": 9}]})),
        "worked out from 'arm'",
    );
    refused(
        &mut s,
        "motion.fit_linkage",
        ask(json!({"targets": points, "vary": [{"parameter": "none", "min": 5, "max": 9}]})),
        "no parameter 'none'",
    );
    let steps = s.undo.len();
    let set = run(&mut s, "motion.set_linkage", json!({"joint": "Crank", "set": [{"parameter": "arm", "value": 20}]}));
    assert!(set["parameters"] == json!({"arm": 20.0}) && s.undo.len() == steps + 1, "{set}");
    assert_eq!(s.doc.param("arm").map(|p| p.expr.as_str()), Some("20 mm"));
    let all = run(&mut s, "motion.fit_linkage", json!({"joint": "Crank", "occurrence": "Coupler", "point": [0, 20, 4]}));
    assert!((num(&all["linkage"]["lengths"]["rocker"]) - 20.0).abs() < 1e-6 && all["candidates"] == json!([]), "{all}");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.param("arm").map(|p| p.expr.as_str()), Some("17 mm"));
}

/// Crank 40, coupler 45, rocker 15 on 60: the loop is open where the crank pin is nearer than
/// 45 − 15 to the far pivot, 900 = 5200 − 4800 cos φ, |φ| < 26.38°.
#[test]
fn a_gap_between_two_targets_is_found() {
    let at = |deg: f64| {
        let t = deg.to_radians();
        Vec3::new(40.0 * t.det_cos(), 40.0 * t.det_sin(), 0.0)
    };
    // The rocker pin on the side with the larger x, seen from below and from above.
    let pin_at = |p: Vec3, left: bool| {
        let [m, n] = meet(p, 45.0, Vec3::new(60.0, 0.0, 0.0), 15.0);
        let is_left = |q: Vec3| (Vec3::new(60.0, 0.0, 0.0) - p).cross(q - p).z > 0.0;
        if is_left(m) == left { m } else { n }
    };
    let (p, q) = (at(-50.0), pin_at(at(-50.0), true));
    let mut s = linkage(60.0, p, q);
    let (m0, p1) = ((p + q) * 0.5, at(50.0));
    let m1 = (p1 + pin_at(p1, true)) * 0.5;
    let r = run(
        &mut s,
        "motion.fit_linkage",
        json!({"joint": "Crank", "occurrence": "Coupler", "point": [m0.x, m0.y, 0], "vary": [{"dimensions": ["coupler"], "min": 44.99, "max": 45.01}],
               "targets": [{"point": [m0.x, m0.y], "angle": 0}, {"point": [m1.x, m1.y], "angle": 100}]}),
    );
    let c = &r["candidates"][0];
    assert!(c["verdict"] == "breaks" && num(&c["worst_error"]) < 0.01, "{r}");
    let open = c["problems"].as_array().into_iter().flatten().find(|p| p["kind"] == "open").cloned().unwrap_or_default();
    let edge = (4300.0f64 / 4800.0).det_acos().to_degrees();
    assert!(
        open["target"] == 2 && (num(&open["from"]) - (50.0 - edge)).abs() < 0.1 && (num(&open["to"]) - (50.0 + edge)).abs() < 0.1,
        "{open} {edge}"
    );
    assert!(kinds(c).contains(&"not_reached") && r["candidates"].as_array().into_iter().flatten().all(|c| c["verdict"] != "fits"), "{c}");
}

#[test]
fn a_target_on_the_other_way_of_assembling_it_is_a_jump() {
    let (mut s, p0, q0) = four_bar();
    let m0 = (p0 + q0) * 0.5;
    // At 40° the rocker pin's other place, below the coupler's line.
    let t = 130f64.to_radians();
    let p = Vec3::new(20.0 * t.det_cos(), 20.0 * t.det_sin(), 0.0);
    let [a, b] = meet(p, 50.0, Vec3::new(45.0, 0.0, 0.0), 40.0);
    let m = (p + if a.y < b.y { a } else { b }) * 0.5;
    let r = run(
        &mut s,
        "motion.fit_linkage",
        json!({"joint": "Crank", "occurrence": "Coupler", "point": [m0.x, m0.y, 0], "vary": [{"dimensions": ["coupler"], "min": 49.99, "max": 50.01}],
               "targets": [{"point": [m0.x, m0.y], "angle": 0}, {"point": [m.x, m.y], "angle": 40}]}),
    );
    let c = &r["candidates"][0];
    assert_eq!(c["verdict"], "jumps", "{r}");
    assert!(num(&c["hits"][1]["error"]) > 10.0 && num(&c["hits"][1]["error_other_way"]) < 0.02, "{c}");
}

#[test]
fn a_joint_past_its_limits_on_the_way_is_no_fit() {
    let mut s = arms(17.0);
    run(&mut s, "joint.limits", json!({"joint": "Rocker", "min": -5, "max": 45}));
    let p = json!({"joint": "Crank", "occurrence": "Coupler", "point": [30, 17, 0], "targets": targets(), "vary": tied(15.0, 25.0)});
    let r = run(&mut s, "motion.fit_linkage", p.clone());
    let c = &r["candidates"][0];
    assert_eq!(c["verdict"], "breaks", "{r}");
    let limit = c["problems"].as_array().into_iter().flatten().find(|p| p["kind"] == "limit").cloned().unwrap_or_default();
    assert!(
        limit["joint"] == "Rocker" && limit["target"] == 3 && (num(&limit["from"]) - 45.0).abs() < 1e-3 && (num(&limit["to"]) - 60.0).abs() < 1e-6,
        "{limit}"
    );
    // Within them it is one, and a transmission angle asked for that 60° does not have is none.
    run(&mut s, "joint.limits", json!({"joint": "Rocker", "min": -5, "max": 60}));
    assert_eq!(run(&mut s, "motion.fit_linkage", p.clone())["candidates"][0]["verdict"], "fits");
    let mut p = p;
    p["min_transmission"] = json!(40);
    let c = run(&mut s, "motion.fit_linkage", p)["candidates"][0].clone();
    let low = c["problems"].as_array().into_iter().flatten().find(|p| p["kind"] == "transmission").cloned().unwrap_or_default();
    assert!(c["verdict"] == "breaks" && (num(&low["from"]) - 50.0).abs() < 1e-3, "{c}");
}

#[test]
fn free_targets_keep_their_order_and_pivots_can_vary() {
    let mut s = arms(20.0);
    let ask = |points: Value, vary: Value| json!({"joint": "Crank", "occurrence": "Coupler", "point": [30, 20, 0], "targets": points, "vary": vary, "to": 70});
    let forward = json!([{"point": [30, 20]}, {"point": [20, 17.320508]}, {"point": [12.679492, 10]}]);
    let r = run(&mut s, "motion.fit_linkage", ask(forward, json!([{"dimensions": ["rocker_pivot_x"], "min": 55, "max": 66}])));
    let c = &r["candidates"][0];
    assert!(c["verdict"] == "fits" && (num(&c["set"][0]["value"]) - 60.0).abs() < 0.02, "{r}");
    assert_eq!(c["hits"].as_array().map(Vec::len), Some(3), "{c}");
    for (hit, want) in c["hits"].as_array().into_iter().flatten().zip([0.0, 30.0, 60.0]) {
        assert!((num(&hit["angle"]) - want).abs() < 0.1, "{hit}");
    }
    let back = json!([{"point": [12.679492, 10]}, {"point": [20, 17.320508]}, {"point": [30, 20]}]);
    let r = run(&mut s, "motion.fit_linkage", ask(back, tied(19.0, 21.0)));
    assert!(r["candidates"].as_array().into_iter().flatten().all(|c| c["verdict"] != "fits"), "the other way round is no fit from 0° to 70°: {r}");
}

#[test]
fn what_can_not_be_asked_is_refused() {
    let mut s = arms(17.0);
    let ask = |set: Value| {
        let mut p = json!({"joint": "Crank", "occurrence": "Coupler", "point": [30, 17, 0], "targets": targets(), "vary": tied(15.0, 25.0)});
        for (k, v) in set.as_object().into_iter().flatten() {
            p[k] = v.clone();
        }
        p
    };
    let fit = "motion.fit_linkage";
    refused(&mut s, fit, ask(json!({"joint": "Crank pin"})), "neither part of 'Crank pin' is fixed");
    refused(&mut s, fit, ask(json!({"occurrence": "Crank"})), "must be on the coupler");
    refused(&mut s, fit, ask(json!({"frame": "Crank"})), "`frame` must be a part that stands still");
    refused(&mut s, fit, ask(json!({"targets": [{"point": [30, 20]}]})), "give `to`");
    refused(&mut s, fit, ask(json!({"targets": [{"point": [30, 20, 5], "angle": 0}]})), "5.0000 mm off the plane");
    refused(&mut s, fit, ask(json!({"targets": []})), "1 to 32 target points");
    refused(&mut s, fit, ask(json!({"vary": []})), "1 to 8");
    let far = json!([{"point": [30, 20], "angle": 3600}, {"point": [20, 17.320508], "angle": -3240}]);
    refused(&mut s, fit, ask(json!({"targets": far})), "at most 10 turns apart");
    refused(&mut s, fit, ask(json!({"vary": tied(25.0, 15.0)})), "no larger than");
    refused(&mut s, fit, ask(json!({"vary": tied(0.0, 15.0)})), "above 0");
    refused(&mut s, fit, ask(json!({"vary": [{"dimensions": ["crank_pivot_z"], "min": 0, "max": 5}]})), "not in the plane");
    let twice = json!([{"dimensions": ["ground"], "min": 50, "max": 65}, {"dimensions": ["rocker_pivot_x"], "min": 50, "max": 65}]);
    refused(&mut s, fit, ask(json!({"vary": twice})), "place the same joint");
    refused(&mut s, fit, ask(json!({"budget_s": 0})), "budget_s");
    // 5 + 60 + 5 does not span a ground of 80: nothing is set, and the design stays.
    let far = json!({"joint": "Crank", "set": [{"dimensions": ["ground"], "value": 80}, {"dimensions": ["crank", "rocker"], "value": 5}]});
    refused(&mut s, "motion.set_linkage", far, "does not close where 'Crank' stands");
    run(&mut s, "joint.edit", json!({"joint": "Rocker", "suppressed": true}));
    refused(&mut s, fit, ask(json!({})), "drives no four-bar");
}

#[test]
fn a_search_stopped_early_says_so() {
    let mut s = arms(17.0);
    let dimensions = ["crank", "rocker", "coupler", "ground"].map(|d| json!({"dimensions": [d], "min": 5, "max": 100}));
    let p = json!({"joint": "Crank", "occurrence": "Coupler", "point": [30, 17, 0], "targets": targets(), "vary": dimensions, "starts": 500, "budget_s": 0.05});
    let r = run(&mut s, "motion.fit_linkage", p.clone());
    assert!(r["search"]["complete"] == false && num(&r["search"]["starts_done"]) < 500.0, "{}", r["search"]);
    for c in r["candidates"].as_array().into_iter().flatten() {
        assert!(c["verdict"] != "fits" || c["replay"].is_object(), "a fit is one the joints followed: {c}");
    }
    s.stop.stop();
    let e = s.execute("motion.fit_linkage", &p).expect_err("stopped");
    assert!(matches!(e, crate::EngineError::Cancelled(_)), "{e}");
}

#[test]
fn a_result_can_be_drawn_at_any_pose() {
    let s = arms(17.0);
    let p = json!({"joint": "Crank", "occurrence": "Coupler", "point": [30, 17, 0], "targets": targets(), "vary": tied(15.0, 25.0)});
    let (_, drawn) = fit::fit(&s, &p).expect("fits");
    let pose = drawn.pose(Some(0), 30.0).expect("a pose");
    assert!(pose.closes && pose.marker.dist(formula(30.0)) < 2e-3 && (pose.transmission - 60.0).abs() < 1e-3, "{pose:?}");
    let want = [Vec3::ZERO, Vec3::new(-10.0, 17.320508, 0.0), Vec3::new(50.0, 17.320508, 0.0), Vec3::new(60.0, 0.0, 0.0)];
    assert!(pose.pins.iter().zip(want).all(|(a, b)| a.dist(b) < 2e-3), "{pose:?}");
    let now = drawn.pose(None, 0.0).expect("a pose");
    assert!(near(now.marker, Vec3::new(30.0, 17.0, 0.0)) && drawn.pose(Some(99), 0.0).is_none());
}

/// A fixture at (100, 50), turned a quarter about Z: a point p of the design is (y − 50, 100 − x)
/// in it. The issue's targets given there are the same places.
#[test]
fn targets_can_be_given_in_a_fixed_parts_coordinates() {
    let mut s = arms(17.0);
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Fixture", "grounded": true}));
    let turned = json!([[0, -1, 0, 100], [1, 0, 0, 50], [0, 0, 1, 0], [0, 0, 0, 1]]);
    run(&mut s, "occurrence.move", json!({"occurrence": "Fixture", "matrix": turned, "capture": true, "move_grounded": true}));
    let there = json!([{"point": [-30, 70], "angle": 0}, {"point": [-32.679492, 80], "angle": 30}, {"point": [-40, 87.320508], "angle": 60}]);
    let p = json!({"joint": "Crank", "occurrence": "Coupler", "point": [30, 17, 0], "frame": "Fixture", "targets": there, "vary": tied(15.0, 25.0)});
    let (r, drawn) = fit::fit(&s, &p).expect("fits");
    let c = &r.candidates[0];
    assert!(c.verdict == LinkageVerdict::Fits && (c.set[0].value - 20.0).abs() < 2e-3, "{c:?}");
    assert!(drawn.is_flat());
    assert!(near(drawn.target(Vec3::new(-30.0, 70.0, 0.0)), Vec3::new(30.0, 20.0, 0.0)));
    // A point above the plane of motion is brought into it.
    assert!(drawn.in_frame(Vec3::new(20.0, 10.0, 7.0)).is_some_and(|q| near(q, Vec3::new(-40.0, 80.0, 0.0))));
}

/// The marker is on the coupler's top, `2 + thick`: the points at 5 need 3 of it, and 2.5 leaves
/// each of them 0.5 above the marker, however well the arms fit.
#[test]
fn a_parameter_that_lifts_the_marker_counts_for_the_error() {
    let mut s = arms_by_parameter(17.0);
    let points = json!([{"point": [0, 20, 5], "angle": 0}, {"point": [-10, 17.320508, 5], "angle": 30}, {"point": [-17.320508, 10, 5], "angle": 60}]);
    let mut ask = |most: f64| {
        let vary = json!([{"parameter": "arm", "min": 15, "max": 25}, {"parameter": "thick", "min": 1, "max": most}]);
        let marker = json!({"occurrence": "Coupler", "face": [0, 17, 4]});
        let p = json!({"joint": "Crank", "occurrence": "Coupler", "point": [0, 17, 4], "point_ref": marker, "targets": points, "vary": vary});
        run(&mut s, "motion.fit_linkage", p)["candidates"][0].clone()
    };
    let c = ask(4.0);
    assert!(c["verdict"] == "fits" && (num(&c["set"][1]["value"]) - 3.0).abs() < 2e-3 && num(&c["hits"][2]["at"][2]) > 4.99, "{c}");
    let c = ask(2.5);
    assert!(c["verdict"] == "misses" && (num(&c["worst_error"]) - 0.5).abs() < 1e-3, "{c}");
}

#[test]
fn without_targets_it_is_the_linkage_as_it_is() {
    let mut s = arms(17.0);
    let p = json!({"joint": "Crank", "occurrence": "Coupler", "point": [30, 17, 0], "vary": tied(15.0, 25.0)});
    let r = run(&mut s, "motion.fit_linkage", p);
    assert!((num(&r["linkage"]["lengths"]["crank"]) - 17.0).abs() < 1e-6 && r["candidates"] == json!([]) && r["search"].is_null(), "{r}");
}

/// In steps, as where there is no thread: the same, after more than one.
#[test]
fn a_search_in_steps_is_the_same() {
    let s = arms(17.0);
    let p = json!({"joint": "Crank", "occurrence": "Coupler", "point": [30, 17, 0], "targets": targets(), "vary": tied(15.0, 25.0), "starts": 2});
    let (whole, _) = fit::fit(&s, &p).expect("fits");
    let mut work = fit::fit_steps(s.scratch(), p);
    let mut steps = 1;
    let found = loop {
        match work.go_on(&|| false) {
            Some(found) => break found.expect("fits").0,
            None => steps += 1,
        }
    };
    assert_eq!(serde_json::to_value(&found).ok(), serde_json::to_value(&whole).ok());
    let tried = whole.search.as_ref().map_or(0, |x| x.tried);
    assert!(steps > tried && tried > 0, "{steps} steps for {tried} linkages and the poses driven");
}

/// Only what was driven through may be set, whether it fits or is the nearest there is.
#[test]
fn a_result_nothing_confirmed_can_not_be_set() {
    let s = arms(17.0);
    for (most, verdict) in [(25.0, LinkageVerdict::Fits), (18.0, LinkageVerdict::Misses)] {
        let p = json!({"joint": "Crank", "occurrence": "Coupler", "point": [30, 17, 0], "targets": targets(), "vary": tied(15.0, most)});
        let (r, _) = fit::fit(&s, &p).expect("answers");
        let mut c = r.candidates[0].clone();
        assert!(c.verdict == verdict && c.can_be_set(), "{c:?}");
        c.replay = None;
        assert!(!c.can_be_set());
    }
}

#[test]
fn the_search_and_the_driving_share_the_time() {
    let budget = std::time::Duration::from_secs(20);
    let [search, all] = fit::shares(budget);
    assert!(search < all && all == budget);
}
