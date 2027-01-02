//! Equation curves (#8352): a fit point spline from formulas over the design's parameters.

use cad_geom::det::DetMath;
use cad_values::Vec2;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;
use solidcraft_sketch::{CurveKind, VariableUnit};

use crate::{Session, Vec3};

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap_or(f64::NAN)
}

fn no_trouble(s: &Session) {
    for r in &s.model.results {
        assert!(r.error.is_none() && r.warning.is_none(), "{}: {:?} {:?}", r.name, r.error, r.warning);
    }
}

fn near(got: f64, want: f64, rel: f64) {
    assert!((got - want).abs() <= want.abs() * rel, "got {got}, want {want}");
}

/// The evaluated sketch `S`.
fn solved(s: &Session) -> solidcraft_sketch::Sketch {
    let f = s.doc.find_feature("S").unwrap().id;
    s.model.state().sketch(f).unwrap().sketch.clone()
}

/// The positions of curve `id`'s points in the evaluated sketch `S`.
fn curve_points(s: &Session, id: &str) -> Vec<Vec2> {
    let sk = solved(s);
    let c = sk.curves.iter().find(|c| c.id == id).unwrap();
    c.kind.point_ids().iter().map(|i| sk.points[*i].pos).collect()
}

/// A wave over a strip: y = h + 5 sin(360 deg x / 100) over x from 0 to 100, closed by three
/// lines down to the x axis. Its area is 100 h (the sine adds as much as it takes away).
fn wave(s: &mut Session) -> String {
    run(s, "parameters.add", json!({"name": "h", "expression": "10 mm"}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    let r = run(s, "sketch.equation_curve", json!({"explicit": true, "y": "h + 5 * sin(360 * x / 100)", "start": 0, "end": "100 mm"}));
    let id = r["curve"].as_str().unwrap().to_string();
    assert_eq!(r["closed"], false, "{r}");
    assert!(r["deviation"].as_f64().unwrap() <= 0.01, "{r}");
    run(s, "sketch.line", json!({"points": [format!("{id}.end"), [100, 0], [0, 0], format!("{id}.start")]}));
    run(s, "sketch.finish", json!({}));
    id
}

#[test]
fn a_wave_from_a_formula_extrudes_and_follows_its_parameter() {
    let mut s = Session::default();
    let id = wave(&mut s);
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 10}));
    no_trouble(&s);
    near(volume(&mut s), 100.0 * 10.0 * 10.0, 1e-4);
    let before = curve_points(&s, &id);
    assert!(before.iter().all(|p| (p.y - (10.0 + 5.0 * (2.0 * std::f64::consts::PI * p.x / 100.0).det_sin())).abs() < 1e-9), "{before:?}");
    // The curve follows the parameter: the strip is twice as tall.
    run(&mut s, "parameters.change", json!({"name": "h", "expression": "20 mm"}));
    no_trouble(&s);
    near(volume(&mut s), 100.0 * 20.0 * 10.0, 1e-4);
    let after = curve_points(&s, &id);
    assert_eq!(before.len(), after.len());
    assert!(before.iter().zip(&after).all(|(a, b)| (b.y - a.y - 10.0).abs() < 1e-9 && (a.x - b.x).abs() < 1e-9));
    // The parameter knows the curve uses it, and a rename reaches the formula.
    let users = run(&mut s, "parameters.users", json!({"name": "h"}));
    assert!(users.to_string().contains("Curve Y"), "{users}");
    run(&mut s, "parameters.rename", json!({"name": "h", "new_name": "height"}));
    let f = s.doc.find_feature("S").unwrap().id;
    assert_eq!(s.doc.sketch(f).unwrap().equation_of(&id).unwrap().y, "height + 5 * sin(360 * x / 100)");
    no_trouble(&s);
    near(volume(&mut s), 100.0 * 20.0 * 10.0, 1e-4);
    // The design file keeps the formulas, and a reopened design follows them.
    assert!(s.doc.to_json().contains("\"equations\""));
    let mut r = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    no_trouble(&r);
    near(volume(&mut r), 100.0 * 20.0 * 10.0, 1e-4);
}

#[test]
fn the_variable_hides_a_parameter_of_its_name_and_a_rename_leaves_it_alone() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "t", "expression": "1000 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    let r = run(&mut s, "sketch.equation_curve", json!({"x": "t", "y": "t * t", "start": -2, "end": 2}));
    let id = r["curve"].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    no_trouble(&s);
    let pts = curve_points(&s, &id);
    assert!(pts.iter().all(|p| (p.y - p.x * p.x).abs() < 1e-9 && p.x.abs() <= 2.0 + 1e-9), "{pts:?}");
    run(&mut s, "parameters.rename", json!({"name": "t", "new_name": "u"}));
    let f = s.doc.find_feature("S").unwrap().id;
    let eq = s.doc.sketch(f).unwrap().equation_of(&id).unwrap().clone();
    assert_eq!((eq.x.as_deref(), eq.y.as_str()), (Some("t"), "t * t"));
}

#[test]
fn a_range_end_reads_a_parameter_named_as_the_variable_and_a_rename_follows_it() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "t", "expression": "2"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    let r = run(&mut s, "sketch.equation_curve", json!({"x": "t", "y": "t * t", "start": 0, "end": "t"}));
    let id = r["curve"].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    let users = run(&mut s, "parameters.users", json!({"name": "t"})).to_string();
    assert!(users.contains("Curve End") && !users.contains("Curve X") && !users.contains("Curve Y"), "{users}");
    run(&mut s, "parameters.rename", json!({"name": "t", "new_name": "span"}));
    let f = s.doc.find_feature("S").unwrap().id;
    let eq = s.doc.sketch(f).unwrap().equation_of(&id).unwrap().clone();
    assert_eq!((eq.x.as_deref(), eq.y.as_str(), eq.start.as_str(), eq.end.as_str()), (Some("t"), "t * t", "0", "span"));
    no_trouble(&s);
    run(&mut s, "parameters.change", json!({"name": "span", "expression": "3"}));
    no_trouble(&s);
    let end = *curve_points(&s, &id).last().unwrap();
    assert!((end - Vec2::new(3.0, 9.0)).len() < 1e-9, "{end:?}");
}

#[test]
fn a_parameter_only_the_variable_is_named_after_can_be_deleted() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "x", "expression": "1000 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.equation_curve", json!({"explicit": true, "y": "x * x", "start": 0, "end": 2}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "parameters.delete", json!({"name": "x"}));
    assert!(s.doc.param("x").is_none());
    no_trouble(&s);
}

#[test]
fn a_full_turn_closes_smoothly_and_extrudes_as_a_disc() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    let r = run(&mut s, "sketch.equation_curve", json!({"x": "20 * cos(t rad)", "y": "20 * sin(t rad)", "start": 0, "end": "360 deg"}));
    assert_eq!(r["closed"], true, "{r}");
    let id = r["curve"].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    let f = s.doc.find_feature("S").unwrap().id;
    let sk = s.doc.sketch(f).unwrap();
    let Some(CurveKind::Spline { pts, periodic: true, control: false, .. }) = sk.curves.iter().find(|c| c.id == id).map(|c| &c.kind) else {
        panic!("not a closed fit spline: {:?}", sk.curves)
    };
    assert_eq!(pts.first(), pts.last());
    assert!(pts.iter().all(|p| sk.points[*p].fixed));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 5}));
    no_trouble(&s);
    near(volume(&mut s), std::f64::consts::PI * 400.0 * 5.0, 1e-3);
}

#[test]
fn a_profile_under_a_curve_revolves() {
    // y = 5 + 2 sin(x / 5) over x from 0 to 30, revolved about the x axis:
    // V = pi * integral of (5 + 2 sin(x/5))^2 = pi * (25 * 30 + 20 * 5 (1 - cos 6) + 4 (15 - 5/4 sin 12)).
    let want = std::f64::consts::PI * (750.0 + 100.0 * (1.0 - 6f64.det_cos()) + 4.0 * (15.0 - 1.25 * 12f64.det_sin()));
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    let r = run(&mut s, "sketch.equation_curve", json!({"explicit": true, "y": "5 + 2 * sin((x / 5) rad)", "start": 0, "end": 30}));
    let id = r["curve"].as_str().unwrap().to_string();
    run(&mut s, "sketch.line", json!({"points": [format!("{id}.end"), [30, 0], [0, 0], format!("{id}.start")]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "S", "axis": "x"}));
    no_trouble(&s);
    near(volume(&mut s), want, 2e-3);
}

#[test]
fn an_edit_changes_the_formulas_and_keeps_the_joined_ends() {
    let mut s = Session::default();
    let id = wave(&mut s);
    run(&mut s, "sketch.edit", json!({"sketch": "S"}));
    let f = s.doc.find_feature("S").unwrap().id;
    let before = s.doc.sketch(f).unwrap().clone();
    let ends = |sk: &solidcraft_sketch::Sketch| {
        let c = sk.curves.iter().find(|c| c.id == id).unwrap();
        let (a, b) = c.kind.ends().unwrap();
        (sk.points[a].id.clone(), sk.points[b].id.clone())
    };
    // A tighter tolerance and a bigger wave: more points, the same ends.
    let r = run(&mut s, "sketch.equation_curve.edit", json!({"curve": id, "y": "h + 8 * sin(360 * x / 100)", "tolerance": 0.002}));
    assert!(r["deviation"].as_f64().unwrap() <= 0.002, "{r}");
    let after = s.doc.sketch(f).unwrap().clone();
    assert_eq!(ends(&before), ends(&after));
    let count = |sk: &solidcraft_sketch::Sketch| sk.curves.iter().find(|c| c.id == id).unwrap().kind.point_ids().len();
    assert!(count(&after) > count(&before), "{} vs {}", count(&after), count(&before));
    assert_eq!(r["points"].as_u64(), Some(count(&after) as u64));
    let eq = after.equation_of(&id).unwrap();
    assert_eq!((eq.y.as_str(), eq.start.as_str(), eq.tolerance), ("h + 8 * sin(360 * x / 100)", "0", 0.002));
    // No points left behind: the old in-between points went.
    assert_eq!(after.points.len(), before.points.len() - count(&before) + count(&after));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 10}));
    no_trouble(&s);
    near(volume(&mut s), 100.0 * 10.0 * 10.0, 1e-4);
    // Undo puts the old formulas back.
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.sketch(f).unwrap().equation_of(&id).unwrap().y, "h + 5 * sin(360 * x / 100)");
}

#[test]
fn an_edit_can_switch_between_the_two_forms() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    let r = run(&mut s, "sketch.equation_curve", json!({"explicit": true, "y": "x / 2", "start": 0, "end": 10}));
    let id = r["curve"].as_str().unwrap().to_string();
    // To a closed parametric curve: the old end point goes, the start stays.
    let r = run(&mut s, "sketch.equation_curve.edit", json!({"curve": id, "x": "10 * cos(t)", "y": "10 * sin(t)", "start": 0, "end": 360}));
    assert_eq!(r["closed"], true, "{r}");
    let f = s.doc.find_feature("S").unwrap().id;
    let sk = s.doc.sketch(f).unwrap();
    assert_eq!(sk.points.len(), 1 + r["points"].as_u64().unwrap() as usize, "the origin and the curve's own points");
    // Back to the explicit form, open again.
    let r = run(&mut s, "sketch.equation_curve.edit", json!({"curve": id, "explicit": true, "y": "x * x / 10", "start": -10, "end": 10}));
    assert_eq!(r["closed"], false, "{r}");
    let sk = s.doc.sketch(f).unwrap();
    assert!(sk.equation_of(&id).unwrap().x.is_none());
    let (a, b) = sk.curves.iter().find(|c| c.id == id).unwrap().kind.ends().unwrap();
    assert_eq!((sk.points[a].pos, sk.points[b].pos), (Vec2::new(-10.0, 10.0), Vec2::new(10.0, 10.0)));
}

#[test]
fn deleting_the_curve_forgets_its_formulas() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    let r = run(&mut s, "sketch.equation_curve", json!({"x": "t", "y": "sin(t)", "start": 0, "end": 6}));
    let id = r["curve"].as_str().unwrap().to_string();
    run(&mut s, "sketch.delete", json!({"entities": [id]}));
    let f = s.doc.find_feature("S").unwrap().id;
    let sk = s.doc.sketch(f).unwrap();
    assert!(sk.equations.is_empty() && sk.curves.is_empty() && sk.points.len() == 1, "{sk:?}");
}

#[test]
fn bad_formulas_ranges_and_values_are_refused_and_change_nothing() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    let before = s.doc.to_json();
    for p in [
        json!({}),
        json!({"y": "t", "start": 0, "end": 1}),
        json!({"x": "t", "y": "t", "start": 0}),
        json!({"x": "t", "explicit": true, "y": "x", "start": 0, "end": 1}),
        json!({"x": "t", "y": "sqrt(t)", "start": -1, "end": 1}),
        json!({"x": "t", "y": "1 / t", "start": -1, "end": 1}),
        json!({"x": "t", "y": "t", "start": 1, "end": 1}),
        json!({"x": "t", "y": "t", "start": 0, "end": "1e12"}),
        json!({"x": "t * 1 deg", "y": "t", "start": 0, "end": 1}),
        json!({"x": "nope", "y": "t", "start": 0, "end": 1}),
        json!({"x": "t", "y": "t", "start": 0, "end": 1, "tolerance": 0}),
        json!({"x": "t", "y": "t", "start": 0, "end": 1, "tolerance": "big"}),
        json!({"x": 5, "y": 5, "start": 0, "end": 1}),
        json!({"x": ["t"], "y": "t", "start": 0, "end": 1}),
        json!({"x": "t", "y": "sin(1e5 * t)", "start": 0, "end": 1000, "tolerance": 0.0001}),
        json!({"x": "1e300 * t", "y": "t", "start": 0, "end": 1}),
    ] {
        assert!(s.execute("sketch.equation_curve", &p).is_err(), "{p} should be refused");
        assert_eq!(s.doc.to_json(), before, "{p} changed the design");
    }
    for p in [json!({"curve": "nope", "y": "t"}), json!({"y": "t"}), json!({"curve": 7})] {
        assert!(s.execute("sketch.equation_curve.edit", &p).is_err(), "{p} should be refused");
    }
    let line = run(&mut s, "sketch.line", json!({"points": [[0, 0], [5, 5]]}))["curves"][0].as_str().unwrap().to_string();
    assert!(s.execute("sketch.equation_curve.edit", &json!({"curve": line, "y": "t"})).is_err());
}

#[test]
fn a_curve_its_parameters_break_is_an_error_not_a_crash() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "k", "expression": "1 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.equation_curve", json!({"x": "t", "y": "sqrt(k / 1 mm - t)", "start": 0, "end": 0.5}));
    run(&mut s, "sketch.finish", json!({}));
    no_trouble(&s);
    // The square root goes negative inside the range: typed as a parameter, the value is refused
    // (#23248); a configuration row still opens on it, and the sketch reports it.
    let e = s.execute("parameters.change", &json!({"name": "k", "expression": "0.25 mm"})).unwrap_err().to_string();
    assert!(e.contains("equation curve") && e.contains("the values were not changed"), "{e}");
    no_trouble(&s);
    run(&mut s, "config.configure", json!({"params": ["k"]}));
    run(&mut s, "config.row", json!({"name": "Low", "values": {"param:k": "0.25 mm"}}));
    run(&mut s, "config.activate", json!({"row": "Low"}));
    let r = s.model.results.iter().find(|r| r.name == "S").unwrap();
    assert!(r.error.as_deref().is_some_and(|e| e.contains("equation curve")), "{:?}", r.error);
    run(&mut s, "parameters.change", json!({"name": "k", "expression": "1 mm"}));
    no_trouble(&s);
}

#[test]
fn an_angle_parameter_bound_matches_explicit_radian_division_after_an_edit() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "limit", "unit": "deg", "expression": "29"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    let r = run(&mut s, "sketch.equation_curve", json!({"x": "t", "y": "sqrt(limit / (1 rad) - t)^2", "start": 0, "end": "limit"}));
    let id = r["curve"].as_str().unwrap();
    run(&mut s, "sketch.finish", json!({}));
    no_trouble(&s);
    run(&mut s, "parameters.change", json!({"name": "limit", "expression": "30"}));
    no_trouble(&s);
    let end = *curve_points(&s, id).last().unwrap();
    assert!((end.x - std::f64::consts::FRAC_PI_6).abs() < 1e-12 && end.y == 0.0, "{end:?}");
}

/// The issue's curve (#9333): `a = 10 mm`, y = a^2 / (4 t) over t from a to 3a. Each point is on
/// y = a^2 / (4 x), from (a, a / 4) to (3a, a / 12).
fn assert_parabola(s: &Session, id: &str, a: f64) {
    let pts = curve_points(s, id);
    let (first, last) = (pts[0], *pts.last().unwrap());
    assert!((first - Vec2::new(a, a / 4.0)).len() < 1e-9, "{first:?}");
    assert!((last - Vec2::new(3.0 * a, a / 12.0)).len() < 1e-9, "{last:?}");
    assert!(pts.iter().all(|p| (p.y - a * a / (4.0 * p.x)).abs() < 1e-9), "{pts:?}");
}

fn range_unit_curve(s: &mut Session) -> String {
    run(s, "parameters.add", json!({"name": "a", "expression": "10 mm"}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    let r = run(s, "sketch.equation_curve", json!({"x": "t", "y": "a ^ 2 / (4 * t)", "start": "a", "end": "3 * a", "variable_unit": "range"}));
    assert_eq!(r["closed"], false, "{r}");
    let id = r["curve"].as_str().unwrap().to_string();
    run(s, "sketch.finish", json!({}));
    no_trouble(s);
    id
}

#[test]
fn a_variable_in_its_ranges_unit_follows_the_parameter_and_the_design_unit() {
    let mut s = Session::default();
    // Without the flag this very formula is refused, as it always was.
    run(&mut s, "parameters.add", json!({"name": "b", "expression": "10 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Off"}));
    let why = s.execute("sketch.equation_curve", &json!({"x": "t", "y": "b ^ 2 / (4 * t)", "start": "b", "end": "3 * b"})).unwrap_err().to_string();
    assert!(why.contains("an area"), "{why}");
    run(&mut s, "sketch.finish", json!({}));

    let id = range_unit_curve(&mut s);
    assert_parabola(&s, &id, 10.0);
    run(&mut s, "parameters.change", json!({"name": "a", "expression": "20 mm"}));
    no_trouble(&s);
    assert_parabola(&s, &id, 20.0);
    // In millimetres the parameter's length does not depend on the design's unit, nor the curve.
    run(&mut s, "document.units", json!({"units": "in"}));
    no_trouble(&s);
    assert_parabola(&s, &id, 20.0);
    // A parameter given in inches, in an inch design.
    run(&mut s, "parameters.change", json!({"name": "a", "expression": "2 in"}));
    no_trouble(&s);
    assert_parabola(&s, &id, 50.8);
}

/// A plain end is in the design's unit, so it moves when the unit changes (#9333).
#[test]
fn a_plain_end_of_the_range_takes_the_design_unit() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "a", "expression": "100 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    let r = run(&mut s, "sketch.equation_curve", json!({"x": "t", "y": "t / 2", "start": 1, "end": "a", "variable_unit": "range"}));
    let id = r["curve"].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    assert!((curve_points(&s, &id)[0] - Vec2::new(1.0, 0.5)).len() < 1e-9);
    run(&mut s, "document.units", json!({"units": "in"}));
    no_trouble(&s);
    let pts = curve_points(&s, &id);
    assert!((pts[0] - Vec2::new(25.4, 12.7)).len() < 1e-9, "{:?}", pts[0]);
    assert!((*pts.last().unwrap() - Vec2::new(100.0, 50.0)).len() < 1e-9);
}

#[test]
fn the_refused_range_says_why_and_changes_nothing() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "a", "expression": "10 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    let before = s.doc.to_json();
    for (start, end) in [("a", "90 deg"), ("90 deg", "a"), ("0", "1")] {
        let p = json!({"x": "t", "y": "t", "start": start, "end": end, "variable_unit": "range"});
        let why = s.execute("sketch.equation_curve", &p).unwrap_err().to_string();
        assert!(
            why.contains("with the variable in its range's unit, start and end must both be lengths, or one a length and the other a plain number"),
            "{p}: {why}"
        );
        assert_eq!(s.doc.to_json(), before, "{p} changed the design");
    }
    for bad in [json!("mm"), json!(1), json!(true), json!({}), json!("Range")] {
        assert!(s.execute("sketch.equation_curve", &json!({"x": "t", "y": "t", "start": 0, "end": "a", "variable_unit": bad})).is_err(), "{bad}");
    }
}

/// A design file is hostile (#9333): a range the rule refuses is reported on the sketch, and a
/// value that means nothing refuses the file. Neither crashes.
#[test]
fn a_hostile_saved_flag_or_range_is_an_error_not_a_crash() {
    let mut s = Session::default();
    range_unit_curve(&mut s);
    let saved = s.doc.to_json();
    assert!(saved.contains("3 * a") && saved.contains("\"range\""), "{saved}");
    let angle = saved.replace("3 * a", "90 deg");
    let r = Session::new(solidcraft_doc::Document::from_json(&angle).unwrap());
    let res = r.model.results.iter().find(|r| r.name == "S").unwrap();
    assert!(res.error.as_deref().is_some_and(|e| e.contains("equation curve") && e.contains("must both be lengths")), "{:?}", res.error);
    assert!(solidcraft_doc::Document::from_json(&saved.replace("\"range\"", "\"furlong\"")).is_err());
}

#[test]
fn an_edit_keeps_the_flag_until_told_and_a_saved_design_keeps_it() {
    let mut s = Session::default();
    let id = range_unit_curve(&mut s);
    let f = s.doc.find_feature("S").unwrap().id;
    // The file says it, and reopening follows it.
    let saved = s.doc.to_json();
    assert!(saved.contains("variable_unit"), "not saved");
    let mut r = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap());
    no_trouble(&r);
    assert_eq!(r.doc.sketch(f).unwrap().equation_of(&id).unwrap().variable_unit, VariableUnit::Range);
    assert_parabola(&r, &id, 10.0);
    run(&mut r, "parameters.change", json!({"name": "a", "expression": "20 mm"}));
    assert_parabola(&r, &id, 20.0);
    // An edit that leaves it out keeps it.
    run(&mut s, "sketch.edit", json!({"sketch": "S"}));
    run(&mut s, "sketch.equation_curve.edit", json!({"curve": id, "tolerance": 0.005}));
    assert_eq!(s.doc.sketch(f).unwrap().equation_of(&id).unwrap().variable_unit, VariableUnit::Range);
    // Off again, that formula is refused and the curve stays as it was.
    assert!(s.execute("sketch.equation_curve.edit", &json!({"curve": id, "variable_unit": "number"})).is_err());
    assert_eq!(s.doc.sketch(f).unwrap().equation_of(&id).unwrap().variable_unit, VariableUnit::Range);
    run(&mut s, "sketch.equation_curve.edit", json!({"curve": id, "y": "t / 2", "start": 0, "end": 10, "variable_unit": "number"}));
    assert_eq!(s.doc.sketch(f).unwrap().equation_of(&id).unwrap().variable_unit, VariableUnit::Number);
    assert!(!s.doc.to_json().contains("variable_unit"));
}

/// A design written without the flag (#9333): nothing in the file changes, and its curve is what
/// it was, with the variable a plain number over a range in length.
#[test]
fn a_design_saved_without_the_flag_reopens_the_same() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    let r = run(&mut s, "sketch.equation_curve", json!({"x": "t", "y": "t * t / 20", "start": "0 mm", "end": "40 mm"}));
    let id = r["curve"].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    let saved = s.doc.to_json();
    assert!(!saved.contains("variable_unit"), "a curve without the flag writes no new key");
    let want = curve_points(&s, &id);
    assert!((*want.last().unwrap() - Vec2::new(40.0, 80.0)).len() < 1e-9);
    // An old file used a flat equation record without a variable-unit flag.
    let mut old: Value = serde_json::from_str(&saved).unwrap();
    old["format"] = json!("solidcraft/66");
    old.as_object_mut().unwrap().remove("format_pending");
    let record = &mut old["features"][0]["sketch"]["equations"][0];
    *record = record.as_object_mut().unwrap().remove("degrees").unwrap();
    let r = Session::new(solidcraft_doc::Document::from_json(&old.to_string()).unwrap());
    no_trouble(&r);
    let eq = r.doc.sketch(1).unwrap().equation_of(&id).unwrap();
    assert_eq!(eq.variable_unit, VariableUnit::Number);
    assert!(eq.radians_trig);
    assert_eq!(curve_points(&r, &id), want);
}

/// The fit points of the 3D curve `id` in the evaluated sketch `S`.
fn wire_points(s: &Session, id: &str) -> Vec<Vec3> {
    let sk = solved(s);
    sk.wires.iter().find(|w| w.id == id).unwrap_or_else(|| panic!("no 3D curve {id}")).fit.clone()
}

/// A 3D equation curve (#12662): x = t, y = 0, z = h + t^2 / 10 over t from 0 to 10, in a 3D
/// sketch `S`, through the parameter `h`.
fn lift(s: &mut Session) -> String {
    run(s, "parameters.add", json!({"name": "h", "expression": "5 mm"}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(s, "sketch.options", json!({"sketch_3d": true}));
    let r = run(s, "sketch.equation_curve", json!({"x": "t", "y": "0", "z": "h + t * t / 10", "start": 0, "end": 10}));
    assert_eq!(r["closed"], false, "{r}");
    assert!(r["deviation"].as_f64().unwrap() <= 0.01, "{r}");
    let id = r["curve"].as_str().unwrap().to_string();
    run(s, "sketch.finish", json!({}));
    no_trouble(s);
    id
}

#[test]
fn a_3d_curve_from_a_formula_is_a_wire_that_follows_its_parameter() {
    let mut s = Session::default();
    let id = lift(&mut s);
    let f = s.doc.find_feature("S").unwrap().id;
    let sk = s.doc.sketch(f).unwrap();
    assert!(sk.wire_index(&id).is_some() && sk.curve_index(&id).is_none(), "a drawn 3D curve: {id}");
    let eq = sk.equation_of(&id).unwrap().clone();
    assert_eq!((eq.x.as_deref(), eq.y.as_str(), eq.z.as_deref()), (Some("t"), "0", Some("h + t * t / 10")));
    let before = wire_points(&s, &id);
    assert!(before.len() >= 9, "{}", before.len());
    assert!(
        before.iter().all(|p| p.y.abs() < 1e-9 && (p.z - (5.0 + p.x * p.x / 10.0)).abs() < 1e-9 && (-1e-9..=10.0 + 1e-9).contains(&p.x)),
        "{before:?}"
    );
    // The curve follows the parameter: it rises as one, keeping every point.
    run(&mut s, "parameters.change", json!({"name": "h", "expression": "15 mm"}));
    no_trouble(&s);
    let after = wire_points(&s, &id);
    assert_eq!(before.len(), after.len());
    assert!(before.iter().zip(&after).all(|(a, b)| (b.z - a.z - 10.0).abs() < 1e-9 && (a.x - b.x).abs() < 1e-9), "{after:?}");
    // The parameter knows the curve uses it, and a rename reaches z(t).
    let users = run(&mut s, "parameters.users", json!({"name": "h"}));
    assert!(users.to_string().contains("Curve Z"), "{users}");
    run(&mut s, "parameters.rename", json!({"name": "h", "new_name": "height"}));
    assert_eq!(s.doc.sketch(f).unwrap().equation_of(&id).unwrap().z.as_deref(), Some("height + t * t / 10"));
    no_trouble(&s);
    // The design saves the formula, and a reopened design follows it.
    assert!(s.doc.to_json().contains("\"z\": \"height + t * t / 10\""));
    let r = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    no_trouble(&r);
    let reopened = wire_points(&r, &id);
    assert!(reopened.iter().all(|p| (p.z - (15.0 + p.x * p.x / 10.0)).abs() < 1e-9), "{reopened:?}");
}

/// A helix of radius `r`, two turns, in a 3D sketch `S`.
fn helix(s: &mut Session, r: &str) -> String {
    run(s, "parameters.add", json!({"name": "r", "expression": r}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(s, "sketch.options", json!({"sketch_3d": true}));
    let made = run(s, "sketch.equation_curve", json!({"x": "r * cos(360 * t)", "y": "r * sin(360 * t)", "z": "4 * t", "start": 0, "end": 2}));
    run(s, "sketch.finish", json!({}));
    made["curve"].as_str().unwrap().to_string()
}

/// A curve in spherical coordinates (#35574): its points are on the ball its formulas describe,
/// it follows a parameter, and a saved design keeps it under a tag an older build leaves unread.
#[test]
fn a_curve_in_spherical_coordinates_follows_its_parameter_and_is_saved_apart() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "a", "expression": "20 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    let spherical = json!({"coordinates": "spherical", "x": "a", "y": "t / 2", "z": "4 * t", "start": 0, "end": 360});
    let id = run(&mut s, "sketch.equation_curve", spherical)["curve"].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    no_trouble(&s);
    let on_ball = |s: &Session, r: f64| {
        let points = wire_points(s, &id);
        assert!(points.iter().all(|p| (p.dist(Vec3::ZERO) - r).abs() < 1e-9), "{points:?}");
        let (first, last) = (points.first().unwrap(), points.last().unwrap());
        assert!((first.z - r).abs() < 1e-9 && (last.z + r).abs() < 1e-9, "from the top to the bottom: {first:?} {last:?}");
    };
    on_ball(&s, 20.0);
    run(&mut s, "parameters.change", json!({"name": "a", "expression": "30 mm"}));
    no_trouble(&s);
    on_ball(&s, 30.0);
    let saved: serde_json::Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    fn records<'a>(v: &'a serde_json::Value, out: &mut Vec<&'a serde_json::Value>) {
        match v {
            serde_json::Value::Object(m) => {
                out.extend(m.get("equations").and_then(|e| e.as_array()).into_iter().flatten());
                m.values().for_each(|v| records(v, out));
            }
            serde_json::Value::Array(a) => a.iter().for_each(|v| records(v, out)),
            _ => {}
        }
    }
    let mut found = Vec::new();
    records(&saved, &mut found);
    assert!(!found.is_empty() && found.iter().all(|r| r["polar"]["coordinates"] == "spherical" && r.get("x").is_none()), "{found:?}");
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    no_trouble(&reopened);
    on_ball(&reopened, 30.0);
}

/// An edit keeps the coordinates it doesn't name; the explicit form, y = f(x), has none of its own.
#[test]
fn an_edit_keeps_an_equation_curves_coordinates() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    let id = run(&mut s, "sketch.equation_curve", json!({"coordinates": "cylindrical", "x": 10, "y": "t", "start": 0, "end": 360}))["curve"]
        .as_str()
        .unwrap()
        .to_string();
    let end =
        |s: &Session| (*curve_points(s, &id).last().unwrap(), s.doc.sketch(s.active_sketch.unwrap()).unwrap().equation_of(&id).unwrap().clone());
    run(&mut s, "sketch.equation_curve.edit", json!({"curve": id, "x": 20, "end": 90}));
    let (at, eq) = end(&s);
    assert!((at - Vec2::new(0.0, 20.0)).len() < 1e-9 && eq.coordinates == solidcraft_sketch::Coordinates::Cylindrical, "{at:?} {eq:?}");
    run(&mut s, "sketch.equation_curve.edit", json!({"curve": id, "coordinates": "cartesian"}));
    let (at, eq) = end(&s);
    assert!((at - Vec2::new(20.0, 90.0)).len() < 1e-9 && eq.coordinates.is_cartesian(), "{at:?} {eq:?}");
    run(&mut s, "sketch.equation_curve.edit", json!({"curve": id, "coordinates": "cylindrical"}));
    run(&mut s, "sketch.equation_curve.edit", json!({"curve": id, "explicit": true, "y": "x"}));
    let (at, eq) = end(&s);
    assert!((at - Vec2::new(90.0, 90.0)).len() < 1e-9 && eq.coordinates.is_cartesian(), "{at:?} {eq:?}");
    for params in [
        json!({"curve": id, "coordinates": "cylindrical"}),
        json!({"curve": id, "coordinates": "spherical", "explicit": false, "x": 1, "y": "x"}),
        json!({"curve": id, "coordinates": "polar"}),
    ] {
        assert!(s.execute("sketch.equation_curve.edit", &params).is_err(), "{params}");
    }
    assert_eq!(end(&s).1, eq, "a refused edit changes nothing");
}

/// A radius changed by its parameter so far that the curve's points no longer keep it within
/// its tolerance: the curve is fitted again, to the curve a new design of that radius has
/// (#29376).
#[test]
fn a_3d_curve_its_parameter_takes_out_of_tolerance_is_the_curve_a_new_design_has() {
    let mut changed = Session::default();
    let id = helix(&mut changed, "10 mm");
    let small = wire_points(&changed, &id).len();
    run(&mut changed, "parameters.change", json!({"name": "r", "expression": "200 mm"}));
    no_trouble(&changed);
    let mut fresh = Session::default();
    let new_id = helix(&mut fresh, "200 mm");
    let (got, want) = (wire_points(&changed, &id), wire_points(&fresh, &new_id));
    assert!(want.len() > small, "{} {small}", want.len());
    assert_eq!(got.len(), want.len());
    assert!(got.iter().zip(&want).all(|(a, b)| a.dist(*b) < 1e-9), "{got:?}");
}

/// A change its points still follow within the tolerance keeps them, so a fit point named by
/// its index stays the same point.
#[test]
fn a_3d_curve_its_points_still_follow_keeps_them() {
    let mut s = Session::default();
    let id = helix(&mut s, "10 mm");
    let before = wire_points(&s, &id);
    run(&mut s, "parameters.change", json!({"name": "r", "expression": "5 mm"}));
    no_trouble(&s);
    let after = wire_points(&s, &id);
    assert_eq!(before.len(), after.len());
    // Each point keeps its turn and height, at half the radius.
    assert!(
        before.iter().zip(&after).all(|(a, b)| (b.x - a.x / 2.0).abs() < 1e-9 && (b.y - a.y / 2.0).abs() < 1e-9 && (b.z - a.z).abs() < 1e-9),
        "{after:?}"
    );
}

/// A 3D constraint names a fit point by its index, so a curve one names keeps its points even
/// out of its tolerance.
#[test]
fn a_3d_curve_a_constraint_names_keeps_its_points() {
    let mut s = Session::default();
    let id = helix(&mut s, "10 mm");
    let before = wire_points(&s, &id);
    run(&mut s, "sketch.edit", json!({"sketch": "S"}));
    // A line from the curve's end (two turns up: (10, 0, 8)), held to it by a 3D constraint.
    let line = run(&mut s, "sketch.line3d", json!({"points": [[10, 0, 8], [0, 0, 20]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.coincident", json!({"a": format!("{id}.end"), "b": format!("{line}.start")}));
    run(&mut s, "sketch.finish", json!({}));
    assert!(solved(&s).wire_constraints.iter().any(|c| c.kind.wires().contains(&id.as_str())), "the line is held to the curve's end");
    run(&mut s, "parameters.change", json!({"name": "r", "expression": "200 mm"}));
    // The same points, by index, still on the formulas: x and y 20 times as far out, z as it was.
    let after = wire_points(&s, &id);
    assert_eq!(after.len(), before.len());
    assert!(
        before.iter().zip(&after).all(|(a, b)| (b.x - a.x * 20.0).abs() < 1e-6 && (b.y - a.y * 20.0).abs() < 1e-6 && (b.z - a.z).abs() < 1e-6),
        "{after:?}"
    );
}

/// The formulas define a 3D equation curve completely, so a sketch that holds only it is fully
/// constrained, as one that holds only a plane equation curve is (#45530).
#[test]
fn a_3d_curve_from_a_formula_is_fully_constrained_as_a_plane_one_is() {
    for z in [None, Some("t")] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(&mut s, "sketch.options", json!({"sketch_3d": true}));
        let mut curve = json!({"x": "10*cos(t*1 rad)", "y": "10*sin(t*1 rad)", "start": 0, "end": 3});
        if let Some(z) = z {
            curve["z"] = json!(z);
        }
        run(&mut s, "sketch.equation_curve", curve);
        let state = run(&mut s, "sketch.inspect", json!({}));
        assert_eq!((&state["dof"], &state["fully_constrained"]), (&json!(0), &json!(true)), "z = {z:?}: {state}");
    }
}

/// A line drawn before a 3D equation curve and joined to its start goes to where the formulas put
/// it, and follows them; the curve was pulled to the line (#45530). The curve does not move by
/// hand: the refusals name its equation.
#[test]
fn a_3d_curve_a_line_is_joined_to_stays_on_its_formulas() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "r", "expression": "10 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    let line = run(&mut s, "sketch.line3d", json!({"points": [[20, 0, 0], [35, 0, 0]]}))["curves"][0].as_str().unwrap().to_string();
    let made = run(&mut s, "sketch.equation_curve", json!({"x": "r * cos(360 * t)", "y": "r * sin(360 * t)", "z": "4 * t", "start": 0, "end": 2}));
    let id = made["curve"].as_str().unwrap().to_string();
    let drawn = wire_points(&s, &id);
    run(&mut s, "sketch.constraint.coincident", json!({"a": format!("{line}.start"), "b": format!("{id}.start")}));
    let joined = |s: &Session, r: f64| {
        let (curve, line) = (wire_points(s, &id), wire_points(s, &line));
        assert!(curve[0].dist(Vec3::new(r, 0.0, 0.0)) < 1e-9 && line[0].dist(curve[0]) < 1e-9, "{:?} {line:?}", curve[0]);
        assert!(line[1].dist(Vec3::new(35.0, 0.0, 0.0)) < 1e-9, "{line:?}");
    };
    joined(&s, 10.0);
    assert_eq!(wire_points(&s, &id), drawn);
    let state = run(&mut s, "sketch.inspect", json!({}));
    assert_eq!(state["dof"], 3, "the line's free end: {state}");
    for (cmd, params) in [
        ("sketch.move3d", json!({"wire": id, "index": 0, "to": [15, 0, 0]})),
        ("sketch.move", json!({"entities": [id], "translate": [5, 0]})),
        ("sketch.move", json!({"entities": [id], "angle": 90})),
    ] {
        let why = s.execute(cmd, &params).unwrap_err().to_string();
        assert!(why.contains(&id) && why.contains("placed by its equation"), "{cmd}: {why}");
    }
    run(&mut s, "sketch.finish", json!({}));
    no_trouble(&s);
    run(&mut s, "parameters.change", json!({"name": "r", "expression": "12 mm"}));
    no_trouble(&s);
    joined(&s, 12.0);
}

/// A 3D equation curve's points are fixed by its formulas, so Fix adds nothing to them and Unfix is
/// refused, as on a plane equation curve (#45530). A line's end joined to the curve is fixed there,
/// and the refusal to move it says how to free it: with the coincident constraint gone it moves.
#[test]
fn fix_adds_nothing_to_a_3d_equation_curve_and_a_joined_end_says_how_to_free_it() {
    let mut s = Session::default();
    let id = helix(&mut s, "10 mm");
    run(&mut s, "sketch.edit", json!({"sketch": "S"}));
    let r = run(&mut s, "sketch.constraint.fix", json!({"entity": id, "fixed": true}));
    assert_eq!((&r["result"]["fixed"], &r["result"]["changed"]), (&json!(true), &json!(0)), "{r}");
    assert!(solved(&s).wire_constraints.is_empty());
    // Without `fixed` the command turns over what is there: all fixed, so it would release them.
    for params in [json!({"entity": id, "fixed": false}), json!({"entity": format!("{id}.start")})] {
        let why = s.execute("sketch.constraint.fix", &params).unwrap_err().to_string();
        assert!(why.contains("placed by its equation") && why.contains("cannot be released"), "{why}");
    }
    let line = run(&mut s, "sketch.line3d", json!({"points": [[30, 0, 0], [40, 0, 0]]}))["curves"][0].as_str().unwrap().to_string();
    let joint = run(&mut s, "sketch.constraint.coincident", json!({"a": format!("{id}.start"), "b": format!("{line}.start")}));
    let away = json!({"wire": line, "index": 0, "to": [30, 5, 0]});
    let why = s.execute("sketch.move3d", &away).unwrap_err().to_string();
    assert!(why.contains("equation curve") && why.contains("delete its coincident constraint"), "{why}");
    run(&mut s, "sketch.delete", json!({"entities": [joint["constraint"]]}));
    run(&mut s, "sketch.move3d", away);
    assert!(wire_points(&s, &line)[0].dist(Vec3::new(30.0, 5.0, 0.0)) < 1e-9);
    assert!(wire_points(&s, &id)[0].dist(Vec3::new(10.0, 0.0, 0.0)) < 1e-9);
}

/// A construction point on a 3D equation curve's fit point, named by its index (`curve:index`),
/// stays at the same place along the curve when a parameter change takes the curve out of its
/// tolerance (#29376): the curve keeps its points, so the index is still the same value of `t`.
#[test]
fn a_3d_curve_a_feature_names_a_fit_point_of_keeps_its_points() {
    let mut s = Session::default();
    let id = helix(&mut s, "10 mm");
    let before = wire_points(&s, &id);
    let index = before.len() / 2;
    let point = run(&mut s, "construct.point.vertex", json!({"point": {"sketch": "S", "point": format!("{id}:{index}")}, "name": "Mid"}))["feature"]
        .as_u64()
        .unwrap();
    let at = |s: &Session| {
        let st = s.model.state();
        match st.construct.iter().find(|c| c.feature == point).map(|c| &c.geom) {
            Some(solidcraft_doc::construct::ConstructGeom::Point(p)) => *p,
            other => panic!("{other:?}"),
        }
    };
    let was = at(&s);
    assert!((was.x - before[index].x).abs() < 1e-9 && (was.z - before[index].z).abs() < 1e-9, "{was:?}");
    run(&mut s, "parameters.change", json!({"name": "r", "expression": "200 mm"}));
    no_trouble(&s);
    let after = wire_points(&s, &id);
    assert_eq!(after.len(), before.len(), "a refit would put index {index} at another t");
    // The same t: x and y 20 times as far out, z (4 * t) as it was.
    let now = at(&s);
    assert!((now.x - was.x * 20.0).abs() < 1e-6 && (now.y - was.y * 20.0).abs() < 1e-6 && (now.z - was.z).abs() < 1e-9, "{was:?} -> {now:?}");
}

/// A design saved by a build that kept a 3D equation curve's count after a parameter change
/// (0.69.0) holds the coarse curve, outside its tolerance, under the sketch number before this
/// one (#29376). Opening it keeps results only up to that sketch, solves it again and gets the
/// curve a new design has. Saved under this build's number, the stored sketch is kept as it is.
#[test]
fn a_design_saved_with_a_3d_curve_kept_out_of_tolerance_is_fitted_again_on_open() {
    let mut s = Session::default();
    // A feature before the sketch, whose saved result the open keeps.
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"}));
    let id = helix(&mut s, "10 mm");
    let small = wire_points(&s, &id);
    run(&mut s, "parameters.change", json!({"name": "r", "expression": "200 mm"}));
    let fitted = wire_points(&s, &id);
    assert!(fitted.len() > small.len());
    let sketch = s.doc.find_feature("S").unwrap().id;
    let saved = s.model.saved(&s.doc).expect("the model saves");
    let sketch_now = solidcraft_kernel::result_versions::version(solidcraft_kernel::result_versions::Family::Sketch);
    // What the older build stored: the 10 mm curve's count, placed again at 200 mm.
    let coarse: Vec<Vec3> = small.iter().map(|p| Vec3::new(p.x * 20.0, p.y * 20.0, p.z)).collect();
    let stale = |number| {
        let mut model = solidcraft_doc::SavedModel { records: saved.records.clone(), bodies: saved.bodies.clone() };
        let features = model.records["features"].as_array_mut().unwrap();
        let at = features.iter().position(|f| f["id"] == json!(sketch)).expect("the helix sketch");
        assert_eq!(features[at]["results"]["sketch"], json!(sketch_now));
        features[at]["results"]["sketch"] = json!(number);
        for record in model.records["sketches"].as_array_mut().unwrap() {
            if record["feature"] != json!(sketch) {
                continue;
            }
            let mut held: solidcraft_sketch::Sketch = serde_json::from_value(record["sketch"].clone()).unwrap();
            let wi = held.wire_index(&id).unwrap();
            held.refit_equation_wire(wi, &coarse).unwrap();
            record["sketch"] = serde_json::to_value(&held).unwrap();
        }
        (model, at)
    };
    let doc = (*s.doc).clone();
    let (older, at) = stale(sketch_now - 1);
    let kept = older.up_to_first_changed(&doc).expect("kept up to the helix sketch");
    assert!(kept.records["features"][at].get("state").is_none(), "the older sketch number is solved again");
    assert!(kept.records["features"][at - 1].get("state").is_some(), "the block before the sketch stays as saved");
    let opened = Session::opened(doc.clone(), Some(&kept));
    assert!(opened.model.last_recomputed >= 1, "the older sketch number solves the sketch again");
    let now = wire_points(&opened, &id);
    assert_eq!(now.len(), fitted.len(), "the curve a new design has");
    assert!(now.iter().zip(&fitted).all(|(a, b)| a.dist(*b) < 1e-9));
    // This build's own number keeps the stored sketch, coarse curve and all.
    let (current, _) = stale(sketch_now);
    let kept_now = current.up_to_first_changed(&doc).expect("this build's number keeps every feature");
    assert!(kept_now.records["features"][at].get("state").is_some(), "this build's number keeps the sketch");
    let kept = Session::opened(doc, Some(&kept_now));
    assert_eq!(kept.model.last_recomputed, 0, "this build's number keeps the stored sketch");
    assert_eq!(wire_points(&kept, &id).len(), small.len());
}

/// `equation-curve-sweep-0.69.0.sc` was saved by the SolidCraft 0.69.0 release CLI: a circle of
/// radius 1 mm swept along [`helix`] made at 10 mm, then `r` changed to 200 mm, so the coil
/// follows the 10 mm curve's 123 points (#29376). Opened now, the rebuild says the coil came out
/// differently and keeps it as saved; Undo shows it rebuilt, the coil a new design at 200 mm has.
#[test]
fn a_sweep_along_a_3d_curve_saved_by_0_69_0_out_of_tolerance_says_it_came_out_differently() {
    let mut new = Session::default();
    let id = helix(&mut new, "200 mm");
    run(&mut new, "sketch.create", json!({"plane": "XZ", "name": "Prof"}));
    run(&mut new, "sketch.circle.center", json!({"center": ["r", "0"], "radius": 1}));
    run(&mut new, "sketch.finish", json!({}));
    run(&mut new, "solid.sweep", json!({"sketch": "Prof", "path_sketch": "S", "path": [id], "operation": "new", "body_name": "Coil"}));
    no_trouble(&new);
    let want = volume(&mut new);

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/equation-curve-sweep-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let saved = volume(&mut opened);
    near(saved, 7_885.167_336, 1e-6);
    assert!(want - saved > 5.0, "the saved coil is not the new one: {saved}, new {want}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Coil came out differently") && said.contains("Undo shows the rebuilt one"), "{said}");
    near(volume(&mut opened), saved, 1e-9);
    run(&mut opened, "edit.undo", json!({}));
    no_trouble(&opened);
    assert_eq!(wire_points(&opened, &id).len(), wire_points(&new, &id).len());
    near(volume(&mut opened), want, 1e-9);
}

/// A circle swept up a 3D curve from a formula: the path is a line straight up, so the sweep is a
/// tube 30 long.
#[test]
fn a_3d_equation_curve_sweeps_a_circle_into_a_tube() {
    let mut s = Session::default();
    let path = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    let r = run(&mut s, "sketch.equation_curve", json!({"x": "0", "y": "0", "z": "30 * t", "start": 0, "end": 1}));
    let wire = r["curve"].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    let prof = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Prof"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 2}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.sweep", json!({"sketch": prof, "path_sketch": path, "path": [wire], "operation": "new"}));
    no_trouble(&s);
    near(volume(&mut s), std::f64::consts::PI * 4.0 * 30.0, 2e-3);
    // The path follows its formulas: twice the height, twice the tube.
    run(&mut s, "sketch.edit", json!({"sketch": path, "restore_marker": false}));
    run(&mut s, "sketch.equation_curve.edit", json!({"curve": wire, "z": "60 * t"}));
    run(&mut s, "sketch.finish", json!({}));
    no_trouble(&s);
    near(volume(&mut s), std::f64::consts::PI * 4.0 * 60.0, 2e-3);
}

/// A line joined to the end of a helix stays on its end when the range is edited, longer or
/// shorter (#45626). The end is the formulas' at that `t`: (10 cos t, 10 sin t, t). A dimension on
/// a point in between goes with the point, and its parameter with it.
#[test]
fn a_line_joined_to_a_3d_curves_end_stays_there_when_the_range_is_edited() {
    for range_end in [24.0f64, 3.0] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(&mut s, "sketch.options", json!({"sketch_3d": true}));
        let helix = json!({"x": "10*cos(t*1 rad)", "y": "10*sin(t*1 rad)", "z": "t", "start": 0, "end": 12});
        let id = run(&mut s, "sketch.equation_curve", helix)["curve"].as_str().unwrap().to_string();
        let line = run(&mut s, "sketch.line3d", json!({"points": [[30, 0, 12], [40, 0, 12]]}))["curves"][0].as_str().unwrap().to_string();
        run(&mut s, "sketch.constraint.coincident", json!({"a": format!("{id}.end"), "b": format!("{line}.start")}));
        let size = run(&mut s, "sketch.dimension", json!({"entities": [format!("{id}.50"), format!("{line}.end")]}));
        let param = size["param"].as_str().unwrap().to_string();
        assert!(s.doc.param(&param).is_some());
        run(&mut s, "sketch.equation_curve.edit", json!({"curve": id, "end": range_end}));
        run(&mut s, "sketch.finish", json!({}));
        no_trouble(&s);
        let (sin, cos) = range_end.det_sin_cos();
        let end = Vec3::new(10.0 * cos, 10.0 * sin, range_end);
        let (curve, joined) = (wire_points(&s, &id), wire_points(&s, &line));
        assert!(curve.last().unwrap().dist(end) < 1e-9, "t to {range_end}: {:?}", curve.last());
        assert!(joined[0].dist(end) < 1e-9 && joined[1].dist(Vec3::new(40.0, 0.0, 12.0)) < 1e-6, "t to {range_end}: {joined:?}");
        assert_eq!(solved(&s).wire_constraints.len(), 1, "the joint is left, the dimension is gone");
        assert!(s.doc.param(&param).is_none(), "{param} is left over");
    }
}

/// Where construction point `feature` is in the evaluated design.
fn construction_point(s: &Session, feature: u64) -> Vec3 {
    match s.model.state().construct.iter().find(|c| c.feature == feature).map(|c| &c.geom) {
        Some(solidcraft_doc::construct::ConstructGeom::Point(p)) => *p,
        other => panic!("{other:?}"),
    }
}

/// A construction point on the end of a helix, and a 10 x 10 mm post extruded up to it, follow the
/// end when the range is edited, longer or shorter (#46406): the end is the formulas' at that `t`,
/// (10 cos t, 10 sin t, t), so the post's volume is 100 t. One undo puts all of it back.
#[test]
fn what_is_built_on_a_3d_curves_end_stays_there_when_the_range_is_edited() {
    let at = |t: f64| {
        let (sin, cos) = t.det_sin_cos();
        Vec3::new(10.0 * cos, 10.0 * sin, t)
    };
    for range_end in [24.0f64, 3.0] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(&mut s, "sketch.options", json!({"sketch_3d": true}));
        let helix = json!({"x": "10*cos(t*1 rad)", "y": "10*sin(t*1 rad)", "z": "t", "start": 0, "end": 12});
        let made = run(&mut s, "sketch.equation_curve", helix);
        let (id, points) = (made["curve"].as_str().unwrap().to_string(), made["points"].as_u64().unwrap());
        run(&mut s, "sketch.finish", json!({}));
        let pick = json!({"point": {"sketch": "S", "point": format!("{id}:{}", points - 1)}, "name": "End"});
        let end = run(&mut s, "construct.point.vertex", pick)["feature"].as_u64().unwrap();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [20, 0], "p1": [30, 10]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Base", "to": {"construct_point": "End"}, "body_name": "Post"}));
        near(volume(&mut s), 1200.0, 1e-9);
        let edited = run(&mut s, "sketch.equation_curve.edit", json!({"sketch": "S", "curve": id, "end": range_end}));
        assert_ne!(edited["points"].as_u64(), Some(points), "another number of points");
        no_trouble(&s);
        let now = construction_point(&s, end);
        assert!(now.dist(at(range_end)) < 1e-9, "t to {range_end}: {now:?}");
        near(volume(&mut s), 100.0 * range_end, 1e-9);
        run(&mut s, "edit.undo", json!({}));
        no_trouble(&s);
        let back = construction_point(&s, end);
        assert!(back.dist(at(12.0)) < 1e-9, "undone from {range_end}: {back:?}");
        near(volume(&mut s), 1200.0, 1e-9);
    }
}

/// The end of a closed 3D curve is its start: a construction point there stays at the start when an
/// edit opens the curve, as a line joined there does, and the new end is free (#46406).
#[test]
fn a_point_on_a_closed_3d_curves_end_stays_at_its_start_when_it_opens() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    let ring = json!({"x": "10*cos(t)", "y": "10*sin(t)", "z": "2*sin(t)", "start": 0, "end": 360});
    let made = run(&mut s, "sketch.equation_curve", ring);
    assert_eq!(made["closed"], true, "{made}");
    let id = made["curve"].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    // The reply counts a closed curve's first point once; the curve has it again as its last.
    let last = wire_points(&s, &id).len() - 1;
    let pick = json!({"point": {"sketch": "S", "point": format!("{id}:{last}")}, "name": "Seam"});
    let seam = run(&mut s, "construct.point.vertex", pick)["feature"].as_u64().unwrap();
    let opened = run(&mut s, "sketch.equation_curve.edit", json!({"sketch": "S", "curve": id, "end": 180}));
    assert_eq!(opened["closed"], false, "{opened}");
    no_trouble(&s);
    let (start, at) = (Vec3::new(10.0, 0.0, 0.0), construction_point(&s, seam));
    assert!(at.dist(start) < 1e-9, "{at:?}");
    assert!(wire_points(&s, &id).last().unwrap().dist(Vec3::new(-10.0, 0.0, 0.0)) < 1e-9);
}

#[test]
fn a_curve_with_z_needs_the_3d_sketch_option() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    let before = s.doc.to_json();
    let why = s.execute("sketch.equation_curve", &json!({"x": "t", "y": "t", "z": "t", "start": 0, "end": 1})).unwrap_err().to_string();
    assert!(why.contains("3D Sketch"), "{why}");
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn giving_z_makes_a_3d_curve_and_the_explicit_form_turns_it_back() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    let r = run(&mut s, "sketch.equation_curve", json!({"x": "10 * cos(360 * t)", "y": "10 * sin(360 * t)", "start": 0, "end": 1}));
    assert_eq!(r["closed"], true, "{r}");
    let plane = r["curve"].as_str().unwrap().to_string();
    // Giving z makes a 3D curve: a new id, and the plane curve and its points go.
    let r = run(
        &mut s,
        "sketch.equation_curve.edit",
        json!({"curve": plane, "x": "10 * cos(360 * t)", "y": "10 * sin(360 * t)", "z": "5", "start": 0, "end": 1}),
    );
    let wire = r["curve"].as_str().unwrap().to_string();
    assert_ne!(wire, plane, "{r}");
    assert_eq!(r["closed"], true, "{r}");
    let f = s.doc.find_feature("S").unwrap().id;
    let sk = s.doc.sketch(f).unwrap();
    assert!(sk.wire_index(&wire).is_some() && sk.curve_index(&plane).is_none(), "{sk:?}");
    assert_eq!(sk.points.len(), 1, "the origin alone is left");
    assert_eq!(sk.equations.len(), 1, "one curve, one equation");
    assert!(wire_points(&s, &wire).iter().all(|p| (Vec2::new(p.x, p.y).len() - 10.0).abs() < 1e-9));
    // The explicit form is a plane curve again: another new curve, the 3D one gone.
    let r = run(&mut s, "sketch.equation_curve.edit", json!({"curve": wire, "explicit": true, "y": "x / 2", "start": 0, "end": 10}));
    let back = r["curve"].as_str().unwrap().to_string();
    assert_ne!(back, wire, "{r}");
    let sk = s.doc.sketch(f).unwrap();
    assert!(sk.curve_index(&back).is_some() && sk.wire_index(&wire).is_none(), "{sk:?}");
    assert!(sk.equation_of(&back).unwrap().z.is_none());
    assert_eq!(sk.equations.len(), 1);
}

/// The window's empty z(t) row on an edit sends `z: null`: the formula goes and the curve is a
/// plane curve again (#12662), while leaving `z` out still keeps it.
#[test]
fn clearing_z_in_the_window_makes_the_curve_a_plane_one_again() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    let r = run(&mut s, "sketch.equation_curve", json!({"x": "10 * cos(360 * t)", "y": "10 * sin(360 * t)", "z": "5", "start": 0, "end": 1}));
    let wire = r["curve"].as_str().unwrap().to_string();
    let f = s.doc.find_feature("S").unwrap().id;
    // Leaving z out keeps it: the same curve, still a 3D one.
    let r = run(&mut s, "sketch.equation_curve.edit", json!({"curve": wire, "end": 1}));
    assert_eq!(r["curve"].as_str(), Some(wire.as_str()), "{r}");
    assert!(s.doc.sketch(f).unwrap().wire_index(&wire).is_some());
    // An empty z row removes it: a new plane curve, and the 3D one is gone.
    let r = run(&mut s, "sketch.equation_curve.edit", json!({"curve": wire, "z": null}));
    let back = r["curve"].as_str().unwrap().to_string();
    assert_ne!(back, wire, "{r}");
    let sk = s.doc.sketch(f).unwrap();
    assert!(sk.curve_index(&back).is_some() && sk.wire_index(&wire).is_none(), "{sk:?}");
    assert!(sk.equation_of(&back).unwrap().z.is_none());
    assert_eq!(sk.equations.len(), 1, "one curve, one equation");
    run(&mut s, "sketch.finish", json!({}));
    no_trouble(&s);
}

#[test]
fn deleting_a_3d_curve_forgets_its_formulas() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    let r = run(&mut s, "sketch.equation_curve", json!({"x": "t", "y": "sin(t)", "z": "t", "start": 0, "end": 6}));
    let id = r["curve"].as_str().unwrap().to_string();
    run(&mut s, "sketch.delete", json!({"entities": [id]}));
    let f = s.doc.find_feature("S").unwrap().id;
    let sk = s.doc.sketch(f).unwrap();
    assert!(sk.equations.is_empty() && sk.wires.is_empty() && sk.curves.is_empty(), "{sk:?}");
}

#[test]
fn bad_3d_formulas_are_refused_and_change_nothing() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    let before = s.doc.to_json();
    for p in [
        json!({"x": "t", "y": "t", "z": "sqrt(t)", "start": -1, "end": 1}),
        json!({"x": "t", "y": "t", "z": "1 / t", "start": -1, "end": 1}),
        json!({"x": "t", "y": "t", "z": "t", "start": 1, "end": 1}),
        json!({"x": "t", "y": "t", "z": "t", "start": 0, "end": "1e12"}),
        json!({"x": "t", "y": "t", "z": "nope", "start": 0, "end": 1}),
        json!({"x": "t", "y": "t", "z": "1e300 * t", "start": 0, "end": 1}),
        json!({"explicit": true, "y": "x", "z": "x", "start": 0, "end": 1}),
        json!({"y": "t", "z": "t", "start": 0, "end": 1}),
        json!({"x": "5", "y": "5", "z": "5", "start": 0, "end": 1}),
    ] {
        assert!(s.execute("sketch.equation_curve", &p).is_err(), "{p} should be refused");
        assert_eq!(s.doc.to_json(), before, "{p} changed the design");
    }
    // An empty z row on a new curve is a plane curve, not a refusal (#12662).
    let r = run(&mut s, "sketch.equation_curve", json!({"x": "t", "y": "0", "z": "", "start": 0, "end": 1}));
    let plane = r["curve"].as_str().unwrap().to_string();
    let f = s.doc.find_feature("S").unwrap().id;
    let sk = s.doc.sketch(f).unwrap();
    assert!(sk.curve_index(&plane).is_some() && sk.wire_index(&plane).is_none(), "a plane curve: {sk:?}");
    assert!(sk.equation_of(&plane).unwrap().z.is_none());
    let r = run(&mut s, "sketch.equation_curve", json!({"x": "t", "y": "t", "z": "t", "start": 0, "end": 1, "tolerance": 0.02}));
    let id = r["curve"].as_str().unwrap().to_string();
    let ok = s.doc.to_json();
    for p in [json!({"curve": id, "z": "sqrt(t - 2)"}), json!({"curve": id, "z": "t", "start": 5, "end": 5})] {
        assert!(s.execute("sketch.equation_curve.edit", &p).is_err(), "{p} should be refused");
        assert_eq!(s.doc.to_json(), ok, "{p} changed the design");
    }
}

#[test]
fn a_3d_curve_its_parameters_break_is_an_error_not_a_crash() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "k", "expression": "1 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    run(&mut s, "sketch.equation_curve", json!({"x": "t", "y": "0", "z": "sqrt(k / 1 mm - t)", "start": 0, "end": 0.5}));
    run(&mut s, "sketch.finish", json!({}));
    no_trouble(&s);
    // The square root goes negative inside the range: typed as a parameter, the value is refused
    // (#23248); a configuration row still opens on it, and the sketch reports it.
    let e = s.execute("parameters.change", &json!({"name": "k", "expression": "0.25 mm"})).unwrap_err().to_string();
    assert!(e.contains("equation curve") && e.contains("the values were not changed"), "{e}");
    no_trouble(&s);
    run(&mut s, "config.configure", json!({"params": ["k"]}));
    run(&mut s, "config.row", json!({"name": "Low", "values": {"param:k": "0.25 mm"}}));
    run(&mut s, "config.activate", json!({"row": "Low"}));
    let r = s.model.results.iter().find(|r| r.name == "S").unwrap();
    assert!(r.error.as_deref().is_some_and(|e| e.contains("equation curve")), "{:?}", r.error);
    run(&mut s, "parameters.change", json!({"name": "k", "expression": "1 mm"}));
    no_trouble(&s);
}

/// Exercise the design reader and a cold timeline rebuild, not just the saved spline points.
/// Before the change `sin(90)` is sin(90 radians), the same geometry as `sin(90 rad)` today.
#[test]
fn new_and_migrated_equation_curves_keep_their_own_angle_convention() {
    let mut before = Session::default();
    run(&mut before, "sketch.create", json!({"plane": "XY", "name": "S"}));
    let legacy = run(&mut before, "sketch.equation_curve", json!({"x": "t", "y": "sin(90 rad)", "start": 0, "end": 10}));
    let legacy = legacy["curve"].as_str().unwrap();
    run(&mut before, "sketch.finish", json!({}));
    let original = curve_points(&before, legacy);
    let mut saved: Value = serde_json::from_str(&before.doc.to_json()).unwrap();
    // Format 66 predates the change, including after pending changes are folded.
    saved["format"] = json!("solidcraft/66");
    saved.as_object_mut().unwrap().remove("format_pending");
    let sketch = &mut saved["features"][0]["sketch"];
    let mut flat = sketch["equations"][0].as_object_mut().unwrap().remove("degrees").expect("new curves have a degrees record");
    flat["y"] = json!("sin(90)");
    sketch["equations"][0] = flat;
    // Leave stale cached positions in the file: a proper rebuild must restore the geometry.
    for point in sketch["points"].as_array_mut().unwrap().iter_mut().skip(1) {
        point["pos"][1] = json!(0.0);
    }
    let open = |file: &Value| {
        let session = Session::new(solidcraft_doc::Document::from_json(&file.to_string()).unwrap());
        no_trouble(&session);
        assert!(session.doc.sketch(1).unwrap().equation_of(legacy).unwrap().radians_trig);
        assert_eq!(curve_points(&session, legacy), original);
        session
    };
    let mut opened = open(&saved);
    // Nightlies already used 67, but had not applied the degree convention.
    saved["format"] = json!("solidcraft/67");
    saved["format_pending"] = json!([
        "body-collision-shape",
        "component-pattern-history",
        "component-physical-override",
        "frame-continuous-paths",
        "frame-gussets",
        "frame-trims",
        "joint-dynamics",
        "joint-origin-frame",
        "linked-bodies-left-out",
        "point-at-average-of-points",
        "sketch-point-construction",
        "step-source-links"
    ]);
    open(&saved);
    run(&mut opened, "sketch.edit", json!({"sketch": "S"}));
    run(&mut opened, "sketch.equation_curve.edit", json!({"curve": legacy, "y": "1 + sin(90)"}));
    let new = run(&mut opened, "sketch.equation_curve", json!({"x": "t", "y": "sin(90)", "start": 0, "end": 10}));
    let new = new["curve"].as_str().unwrap();
    run(&mut opened, "sketch.finish", json!({}));
    let saved: Value = serde_json::from_str(&opened.doc.to_json()).unwrap();
    let records = saved["features"][0]["sketch"]["equations"].as_array().unwrap();
    assert_eq!(records[0]["radians_trig"], true);
    assert_eq!(records[0]["curve"], legacy);
    assert_eq!(records[1]["degrees"]["curve"], new);
    assert!(records[1].get("curve").is_none(), "an old reader must not interpret this as its flat record");
    let reopened = Session::new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
    no_trouble(&reopened);
    assert!(curve_points(&reopened, legacy).iter().all(|p| (p.y - (1.0 + 90.0_f64.det_sin())).abs() < 1e-12));
    assert!(curve_points(&reopened, new).iter().all(|p| (p.y - 1.0).abs() < 1e-12));
}

/// Replaying a radian script creates different geometry under the degrees default.
#[test]
fn involute_tooth_profiles_follow_the_explicit_angle_unit() {
    for radians in [false, true] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        let arg = if radians { "t rad" } else { "t" };
        let x = format!("(18.793852 * (cos({arg}) + t * sin({arg}))) * 0.995637267 + (18.793852 * (sin({arg}) - t * cos({arg}))) * 0.09330827");
        let y = format!("-(18.793852 * (cos({arg}) + t * sin({arg}))) * 0.09330827 + (18.793852 * (sin({arg}) - t * cos({arg}))) * 0.995637267");
        let mut ids = Vec::new();
        for y in [y.clone(), format!("-({y})")] {
            let r = run(&mut s, "sketch.equation_curve", json!({"x": x, "y": y, "start": 0, "end": 0.648518158}));
            ids.push(r["curve"].as_str().unwrap().to_string());
        }
        run(&mut s, "sketch.line", json!({"points": [format!("{}.end", ids[0]), format!("{}.end", ids[1])]}));
        run(
            &mut s,
            "sketch.line",
            json!({"points": [format!("{}.start", ids[1]), [16.925834, 1.586241], [16.925834, -1.586241], format!("{}.start", ids[0])]}),
        );
        run(&mut s, "sketch.finish", json!({}));
        let count = if radians { 1 } else { 3 };
        assert_eq!(solidcraft_sketch::find_profiles(&solved(&s)).len(), count);
        run(&mut s, "solid.extrude", json!({"distance": 10}));
        no_trouble(&s);
        assert_eq!(s.model.state().bodies.len(), count);
        let measured = run(&mut s, "inspect.measure", json!({}));
        assert!(measured["bodies"].as_array().unwrap().iter().all(|b| b["closed"] == true));
        if radians {
            // Green's theorem: both flanks contribute 2 (a²+b²) r² T³/3;
            // add the four closing line cross products and halve. A = 15.4265456912.
            // L = 15.5719583341 mm. The default 0.01 mm fit allowance gives
            // depth * (L * epsilon + pi * epsilon²) < 1.561 mm³.
            let got = volume(&mut s);
            assert!((got - 154.2654569115712).abs() < 1.561, "{got}");
        }
    }
}

/// An inch design's curves read its plain numbers as inches. Copied into a millimetre design they
/// keep their size, as sizes typed without a unit do.
#[test]
fn curves_copied_from_an_inch_design_keep_their_size() {
    let mut source = Session::default();
    run(&mut source, "document.units", json!({"units": "in"}));
    run(&mut source, "parameters.add", json!({"name": "h", "expression": "1 in"}));
    run(&mut source, "sketch.create", json!({"plane": "XY", "name": "S"}));
    // Each form, with plain numbers, a length added to one, and each way a range takes a unit.
    let curves = [
        json!({"x": "t", "y": "h + 2", "start": 0, "end": 3}),
        json!({"explicit": true, "y": "x / 2 + 1", "start": 0, "end": 3}),
        json!({"explicit": true, "y": "h + x", "start": "1 in", "end": "h + 2"}),
        json!({"x": "t / 4", "y": "t", "start": "0 mm", "end": "h + 2"}),
        json!({"x": "t", "y": "t * t / h", "start": 2, "end": "h", "variable_unit": "range"}),
    ];
    let ids: Vec<String> =
        curves.iter().map(|c| run(&mut source, "sketch.equation_curve", c.clone())["curve"].as_str().unwrap().to_string()).collect();
    run(&mut source, "sketch.finish", json!({}));
    run(&mut source, "timeline.copy", json!({"features": ["S"]}));
    let mut target = Session { foreign_copy: source.foreign_copy.clone(), ..Default::default() };
    let pasted = run(&mut target, "timeline.paste", json!({"from_design": true}))["pasted"][0]["id"].as_u64().unwrap();
    let pasted_into_target = pasted;
    no_trouble(&target);
    let state = target.model.state();
    let got = &state.sketch(pasted).unwrap().sketch;
    let was = solved(&source);
    let positions = |sk: &solidcraft_sketch::Sketch, i: usize| {
        let c = &sk.curves[sk.curves.iter().position(|c| c.id == sk.equations[i].curve).unwrap()];
        c.kind.point_ids().iter().map(|p| sk.points[*p].pos).collect::<Vec<_>>()
    };
    assert_eq!(got.equations.len(), ids.len());
    for (i, curve) in curves.iter().enumerate() {
        let (a, b) = (positions(&was, i), positions(got, i));
        assert!(a.len() == b.len() && a.iter().zip(&b).all(|(p, q)| (*p - *q).len() < 1e-9), "{}: {a:?} {b:?}", curve);
    }
    // A part copied with its sketch keeps them too.
    let mut part = Session::default();
    run(&mut part, "document.units", json!({"units": "in"}));
    let made = run(&mut part, "component.create", json!({"name": "Knob"}));
    run(&mut part, "sketch.create", json!({"plane": "XY", "name": "S"}));
    let id = run(&mut part, "sketch.equation_curve", json!({"x": "t", "y": "2", "start": 0, "end": 3}))["curve"].as_str().unwrap().to_string();
    run(&mut part, "sketch.finish", json!({}));
    let occurrence = part.doc.occurrence_of(made["component"].as_u64().unwrap()).unwrap().id;
    let mut into = Session {
        foreign_copy: Some(std::sync::Arc::new(crate::ForeignCopy::of(&part, Vec::new(), vec![vec![occurrence]]).unwrap())),
        ..Session::default()
    };
    run(&mut into, "component.paste_from_design", json!({}));
    let state = into.model.state();
    let brought = &state.sketches.iter().find(|k| k.sketch.equation_of(&id).is_some()).unwrap().sketch;
    assert_eq!(brought.equations[0].units.as_deref(), Some("in"));
    let c = &brought.curves[brought.curves.iter().position(|c| c.id == id).unwrap()];
    let end = brought.points[*c.kind.point_ids().last().unwrap()].pos;
    assert!((end - Vec2::new(76.2, 50.8)).len() < 1e-9, "{end:?}");
    // Pasted into a second inch design, the formulas come as they were typed.
    let mut inches = Session { foreign_copy: source.foreign_copy.clone(), ..Default::default() };
    run(&mut inches, "document.units", json!({"units": "in"}));
    let pasted = run(&mut inches, "timeline.paste", json!({"from_design": true}))["pasted"][0]["id"].as_u64().unwrap();
    assert_eq!(inches.model.state().sketch(pasted).unwrap().sketch.equations[0].units, None);
    // The mark is saved, an edit keeps it, and a number typed then is still read as inches.
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&target.doc.to_json()).unwrap());
    no_trouble(&reopened);
    let name = reopened.doc.feature(pasted_into_target).unwrap().name.clone();
    run(&mut reopened, "sketch.edit", json!({"sketch": name}));
    run(&mut reopened, "sketch.equation_curve.edit", json!({"curve": ids[0], "y": "h + 3"}));
    let edited = &reopened.doc.sketch(pasted_into_target).unwrap();
    assert_eq!(edited.equations[0].units.as_deref(), Some("in"));
    let c = &edited.curves[edited.curves.iter().position(|c| c.id == ids[0]).unwrap()];
    let end = edited.points[*c.kind.point_ids().last().unwrap()].pos;
    assert!((end - Vec2::new(76.2, 101.6)).len() < 1e-9, "{end:?}");
}
