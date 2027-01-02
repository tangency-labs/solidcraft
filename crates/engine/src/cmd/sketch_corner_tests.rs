//! Sketch Fillet and Chamfer at corners (#46): line–line, line–arc and arc–arc corners, the
//! corners of a constrained rectangle, several corners at once, and radii too large for the
//! corner (a clear error that leaves the sketch as it was).

use cad_geom::det::DetMath;
use cad_values::Vec2;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;
use solidcraft_sketch::CurveKind;

use crate::Session;

fn new_sketch() -> Session {
    let mut s = Session::default();
    s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
    s
}

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn curves(r: &Value) -> Vec<String> {
    r["curves"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default()
}

fn sk(s: &Session) -> solidcraft_sketch::Sketch {
    s.model.state().sketch(s.active_sketch.unwrap()).unwrap().sketch.clone()
}

fn solved(s: &Session) -> bool {
    s.model.state().sketch(s.active_sketch.unwrap()).unwrap().report.ok()
}

fn area(s: &Session) -> f64 {
    s.model.state().sketch(s.active_sketch.unwrap()).unwrap().profiles.iter().map(|p| p.area).sum()
}

#[test]
fn fillet_and_chamfer_corners() {
    use std::f64::consts::PI;
    // A constrained 40 × 20 rectangle: a fillet r5 on one corner keeps it solved and closed,
    // with the area of the corner taken off.
    let mut s = new_sketch();
    let r = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]}));
    let c = curves(&r);
    let a0 = area(&s);
    run(&mut s, "sketch.fillet", json!({"a": c[0], "b": c[1], "radius": 5}));
    assert!(solved(&s));
    assert!((area(&s) - (a0 - (25.0 - PI * 25.0 / 4.0))).abs() < 1e-6, "{}", area(&s));
    // Several corners at once: the rest of the rectangle's corners.
    let pts: Vec<String> = {
        let k = sk(&s);
        let li = |id: &str| k.curve_index(id).unwrap();
        [(1, 2), (2, 3), (3, 0)]
            .iter()
            .map(|(x, y)| {
                let (cx, cy) = (&k.curves[li(&c[*x])].kind, &k.curves[li(&c[*y])].kind);
                let shared = cx.point_ids().into_iter().find(|p| cy.point_ids().contains(p)).unwrap();
                k.points[shared].id.clone()
            })
            .collect()
    };
    run(&mut s, "sketch.fillet", json!({"points": pts, "radius": 5}));
    assert!(solved(&s));
    assert!((area(&s) - (a0 - 4.0 * (25.0 - PI * 25.0 / 4.0))).abs() < 1e-6, "{}", area(&s));
    // Too large for a corner: a clear error, nothing changed.
    let mut s = new_sketch();
    let r = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]}));
    let c = curves(&r);
    let n = sk(&s).curves.len();
    let e = s.execute("sketch.fillet", &json!({"a": c[0], "b": c[1], "radius": 30})).unwrap_err().to_string();
    assert!(e.contains("too large") || e.contains("does not fit"), "{e}");
    assert_eq!(sk(&s).curves.len(), n);
    let e = s.execute("sketch.chamfer.equal_distance", &json!({"a": c[0], "b": c[1], "distance": 25})).unwrap_err().to_string();
    assert!(e.contains("too large") || e.contains("does not fit") || e.contains("longer"), "{e}");
    assert_eq!(sk(&s).curves.len(), n);
    // A line meeting an arc at a corner (down onto its top), and two arcs (a slot's end rounded
    // into a line).
    let mut s = new_sketch();
    let l = curves(&run(&mut s, "sketch.line", json!({"points": [[0, 20], [0, 10]]})))[0].clone();
    let a = curves(&run(&mut s, "sketch.arc.three_point", json!({"start": format!("{l}.end"), "end": [10, 0], "through": [7.0710678, 7.0710678]})))
        [0]
    .clone();
    run(&mut s, "sketch.fillet", json!({"a": l, "b": a, "radius": 2}));
    assert!(solved(&s));
    let mut s = new_sketch();
    let a1 = curves(&run(&mut s, "sketch.arc.three_point", json!({"start": [-10, 0], "end": [0, 0], "through": [-5, -5]})))[0].clone();
    let a2 = curves(&run(&mut s, "sketch.arc.three_point", json!({"start": format!("{a1}.end"), "end": [10, 0], "through": [5, 2]})))[0].clone();
    run(&mut s, "sketch.fillet", json!({"a": a1, "b": a2, "radius": 1}));
    assert!(solved(&s));
    // Chamfers keep a closed profile.
    let mut s = new_sketch();
    let r = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]}));
    let c = curves(&r);
    let a0 = area(&s);
    run(&mut s, "sketch.chamfer.equal_distance", json!({"a": c[0], "b": c[1], "distance": 4}));
    assert!(solved(&s));
    assert!((area(&s) - (a0 - 8.0)).abs() < 1e-6, "{}", area(&s));
}

/// Each chamfer cuts several corners at once (`points`), as a fillet rounds them: every corner
/// alike, in one edit, and a corner that can't be cut, or is named twice, refuses them all.
#[test]
fn chamfers_cut_several_corners() {
    let corners = json!(["l1.start", "l1.end", "l2.end", "l3.end"]);
    for (cmd, sizes, cut) in [
        ("sketch.chamfer.equal_distance", json!({"distance": 4}), 8.0),
        ("sketch.chamfer.two_distance", json!({"distance": 2, "distance2": 6}), 6.0),
        ("sketch.chamfer.distance_angle", json!({"distance": 3, "angle": 45}), 4.5),
    ] {
        let mut s = new_sketch();
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
        run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": 40}));
        run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": 30}));
        let mut p = sizes.clone();
        p["points"] = corners.clone();
        let out = run(&mut s, cmd, p);
        assert_eq!(curves(&out).len(), 4, "{cmd}: {out}");
        assert_eq!(sk(&s).curves.len(), 8, "{cmd}");
        assert_eq!(out["sketch"]["dof"], 0, "{cmd}: {out}");
        assert_eq!(out["created"]["dimensions"].as_array().unwrap().len(), 8, "{cmd}: {out}");
        assert!(solved(&s), "{cmd}");
        assert!((area(&s) - (1200.0 - 4.0 * cut)).abs() < 1e-6, "{cmd}: {}", area(&s));
        let k = sk(&s);
        let first = out["created"]["dimensions"][0].as_str().unwrap();
        let param = k.constraints.iter().find(|c| c.id == first).unwrap().param.as_ref().unwrap();
        run(&mut s, "parameters.change", json!({"name": param, "expression": "5 mm"}));
        let cut = if cmd.ends_with("two_distance") { 15.0 } else { 12.5 };
        assert!(solved(&s), "{cmd}");
        assert!((area(&s) - (1200.0 - 4.0 * cut)).abs() < 1e-6, "{cmd}: {}", area(&s));
    }
    // A corner named by its two lines, beside one named by its point.
    let mut s = new_sketch();
    let c = curves(&run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]})));
    run(&mut s, "sketch.chamfer.equal_distance", json!({"points": [{"a": c[0], "b": c[1]}, "l3.end"], "distance": 4}));
    assert!((area(&s) - (1200.0 - 2.0 * 8.0)).abs() < 1e-6, "{}", area(&s));
    // Two lines that share no end are brought to where they meet, beside a corner they already
    // make; named again by its point once they meet, that corner is listed twice.
    let mut s = new_sketch();
    let la = curves(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "connect": false})))[0].clone();
    let lb = curves(&run(&mut s, "sketch.line", json!({"points": [[20, 5], [20, 20]], "connect": false})))[0].clone();
    run(&mut s, "sketch.line", json!({"points": [format!("{lb}.end"), [0, 20]]}));
    let e = s.execute("sketch.chamfer.equal_distance", &json!({"points": [{"a": la, "b": lb}, format!("{la}.end")], "distance": 4}));
    assert!(e.unwrap_err().to_string().contains("listed twice"));
    assert_eq!(sk(&s).curves.len(), 3);
    let out = run(&mut s, "sketch.chamfer.equal_distance", json!({"points": [{"a": la, "b": lb}, format!("{lb}.end")], "distance": 4}));
    assert_eq!(curves(&out).len(), 2, "{out}");
    assert!(solved(&s));
    let refused = [
        // 20 mm back from both ends of a 30 mm side: the second corner doesn't fit.
        json!({"points": corners, "distance": 20}),
        // One corner by both of its lines' ends: cut once, the second name would be a new corner.
        json!({"points": ["l1.end", "l2.start"], "distance": 4}),
        json!({"points": [], "distance": 1}),
    ];
    for p in refused {
        let mut s = new_sketch();
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
        assert!(s.execute("sketch.chamfer.equal_distance", &p).is_err(), "{p}");
        assert_eq!(sk(&s).curves.len(), 4, "{p}");
        assert!((area(&s) - 1200.0).abs() < 1e-6, "{p}");
    }
}

/// #10865: the inputs remain driving dimensions, so cutting a corner adds no freedom.
#[test]
fn chamfers_keep_input_dimensions() {
    for fixed in [false, true] {
        for (cmd, sizes, second_value, second_edit, edited_cut) in [
            ("sketch.chamfer.equal_distance", json!({"distance": 3}), 3.0, "5 mm", 12.5),
            ("sketch.chamfer.two_distance", json!({"distance": 3, "distance2": 4}), 4.0, "6 mm", 15.0),
            ("sketch.chamfer.distance_angle", json!({"distance": 3, "angle": 30}), 30f64.to_radians(), "45 deg", 12.5),
        ] {
            let mut s = new_sketch();
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [30, 20]}));
            if fixed {
                run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": 30}));
                run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": 20}));
            }
            let before = s.doc.to_json();
            let mut p = sizes;
            p["a"] = json!("l1");
            p["b"] = json!("l2");
            let out = run(&mut s, cmd, p);
            assert_eq!(out["sketch"]["dof"], if fixed { 0 } else { 2 }, "{cmd}: {out}");
            let dimensions = out["created"]["dimensions"].as_array().unwrap();
            assert_eq!(dimensions.len(), 2, "{cmd}: {out}");
            let k = sk(&s);
            let dims: Vec<_> = dimensions.iter().map(|id| k.constraints.iter().find(|c| c.id == id.as_str().unwrap()).unwrap()).collect();
            assert!((dims[0].kind.value().unwrap() - 3.0).abs() < 1e-9);
            assert!((dims[1].kind.value().unwrap() - second_value).abs() < 1e-9);
            let params: Vec<_> = dims.iter().map(|c| c.param.clone().unwrap()).collect();
            let second_name = match cmd {
                "sketch.chamfer.equal_distance" => "chamfer_distance",
                "sketch.chamfer.two_distance" => "chamfer_second_distance",
                _ => "chamfer_angle",
            };
            assert_eq!(params, ["chamfer_distance", second_name], "{cmd}");
            assert_eq!(params[0] == params[1], cmd.ends_with("equal_distance"));
            assert_eq!(matches!(dims[1].kind, solidcraft_sketch::ConstraintKind::Angle { .. }), cmd.ends_with("distance_angle"));
            let after = s.doc.to_json();
            run(&mut s, "edit.undo", json!({}));
            assert_eq!(s.doc.to_json(), before);
            run(&mut s, "edit.redo", json!({}));
            assert_eq!(s.doc.to_json(), after);
            let doc = solidcraft_doc::Document::from_json(&after).unwrap();
            assert_eq!(doc.sketch(s.active_sketch.unwrap()).unwrap(), s.doc.sketch(s.active_sketch.unwrap()).unwrap());
            if fixed {
                run(&mut s, "parameters.change", json!({"name": params[0], "expression": "5 mm"}));
                run(&mut s, "parameters.change", json!({"name": params[1], "expression": second_edit}));
                let info = run(&mut s, "sketch.inspect", json!({}));
                assert_eq!(info["dof"], 0, "{cmd}: {info}");
                assert!(solved(&s), "{cmd}");
                assert!((area(&s) - (600.0 - edited_cut)).abs() < 1e-6, "{cmd}: {}", area(&s));
            }
        }
    }
}

#[test]
fn chamfer_parameter_names_preserve_existing_parameters() {
    let mut s = Session::default();
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 10}));
    let plane_param = s.doc.features[0].param_names[0].clone();
    run(&mut s, "parameters.rename", json!({"name": plane_param, "new_name": "chamfer_angle"}));
    run(&mut s, "parameters.add", json!({"name": "chamfer_distance", "expression": "7 mm"}));
    run(&mut s, "parameters.add", json!({"name": "chamfer_second_distance", "expression": "label", "unit": "text"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [30, 20]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": 30}));
    let width = sk(&s).constraints.iter().find_map(|c| c.param.clone()).unwrap();
    run(&mut s, "parameters.rename", json!({"name": width, "new_name": "chamfer_distance_2"}));
    for (cmd, corners, sizes, expected) in [
        ("sketch.chamfer.two_distance", ["l1", "l2"], json!({"distance": 3, "distance2": 4}), ["chamfer_distance_3", "chamfer_second_distance_2"]),
        ("sketch.chamfer.distance_angle", ["l2", "l3"], json!({"distance": 3, "angle": 30}), ["chamfer_distance_4", "chamfer_angle_2"]),
        ("sketch.chamfer.distance_angle", ["l3", "l4"], json!({"distance": 3, "angle": 30}), ["chamfer_distance_5", "chamfer_angle_3"]),
    ] {
        let mut p = sizes;
        p["a"] = json!(corners[0]);
        p["b"] = json!(corners[1]);
        let out = run(&mut s, cmd, p);
        let k = sk(&s);
        let names: Vec<_> = out["created"]["dimensions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|id| k.constraints.iter().find(|c| c.id == id.as_str().unwrap()).unwrap().param.as_deref().unwrap())
            .collect();
        assert_eq!(names, expected, "{cmd}");
        assert!(solved(&s));
    }
    assert_eq!(s.doc.param("chamfer_distance").unwrap().expr, "7 mm");
    assert_eq!(s.doc.eval("chamfer_distance_2", solidcraft_doc::expr::Kind::Length).unwrap(), 30.0);
    assert_eq!(s.doc.text_param("chamfer_second_distance").unwrap().text, "label");
    assert_eq!(s.doc.features[0].param_names, ["chamfer_angle"]);
    assert_eq!(s.doc.eval("chamfer_angle", solidcraft_doc::expr::Kind::Length).unwrap(), 10.0);
}

/// The entered angle is measured toward the sharp corner, regardless of line directions.
#[test]
fn chamfer_angle_dimensions_follow_line_directions() {
    use cad_values::Vec2;
    use solidcraft_sketch::ConstraintKind;
    for degrees in [-120f64, -90.0, -60.0, 60.0, 90.0, 120.0] {
        for reverse_a in [false, true] {
            for reverse_b in [false, true] {
                for swap in [false, true] {
                    let mut s = new_sketch();
                    let c = Vec2::new(10.0, 10.0);
                    let phi = degrees.to_radians();
                    let (u, v) = (Vec2::X, Vec2::new(phi.det_cos(), phi.det_sin()));
                    let corner = json!([c.x, c.y]);
                    let far_a = json!([40, 10]);
                    let far = c + v * 30.0;
                    let far_b = json!([far.x, far.y]);
                    let a = if reverse_a { json!([far_a, corner]) } else { json!([corner, far_a]) };
                    let b = if reverse_b { json!([far_b, corner]) } else { json!([corner, far_b]) };
                    run(&mut s, "sketch.line", json!({"points": a, "ids": ["a"], "infer": false}));
                    run(&mut s, "sketch.line", json!({"points": b, "ids": ["b"], "infer": false}));
                    run(&mut s, "sketch.constraint.fix", json!({"entities": ["a.start", "a.end", "b.start", "b.end"], "fixed": true}));
                    assert_eq!(run(&mut s, "sketch.inspect", json!({}))["dof"], 0);
                    let (a, b, u, v) = if swap { ("b", "a", v, u) } else { ("a", "b", u, v) };
                    let out = run(&mut s, "sketch.chamfer.distance_angle", json!({"a": a, "b": b, "distance": 3, "angle": 30}));
                    assert_eq!(out["sketch"]["dof"], 0, "{degrees} {reverse_a} {reverse_b} {swap}: {out}");
                    let k = sk(&s);
                    let distance = k.constraints.iter().find(|c| matches!(c.kind, ConstraintKind::Distance { .. })).unwrap().param.clone().unwrap();
                    let angle = k.constraints.iter().find(|c| matches!(c.kind, ConstraintKind::Angle { .. })).unwrap().param.clone().unwrap();
                    for (d, a) in [(3.0, 30f64), (5.0, 40f64)] {
                        let size = s.execute("parameters.change", &json!({"name": distance, "expression": format!("{d} mm")}));
                        assert!(size.is_ok(), "{degrees} {reverse_a} {reverse_b} {swap}: {size:?}");
                        let size = s.execute("parameters.change", &json!({"name": angle, "expression": format!("{a} deg")}));
                        assert!(size.is_ok(), "{degrees} {reverse_a} {reverse_b} {swap}: {size:?}");
                        let k = sk(&s);
                        let (pa, pb) = k.curves[k.curve_index(&curves(&out)[0]).unwrap()].kind.ends().unwrap();
                        let opposite = std::f64::consts::PI - phi.abs() - a.to_radians();
                        let second = d * a.to_radians().det_sin() / opposite.det_sin();
                        let expected = [c + u * d, c + v * second];
                        for (p, want) in [pa, pb].into_iter().zip(expected) {
                            assert!(k.point(p).unwrap().dist(want) < 1e-6, "{degrees} {reverse_a} {reverse_b} {swap}: {:?} vs {want:?}", k.point(p));
                        }
                        assert!(solved(&s));
                    }
                }
            }
        }
    }
}

#[test]
fn chamfer_dimensions_keep_the_exact_entered_distances() {
    for units in ["mm", "in"] {
        for distance in [1e-7, 1.23456789] {
            let mut s = new_sketch();
            run(&mut s, "document.units", json!({"units": units}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [30, 20]}));
            let out = run(&mut s, "sketch.chamfer.two_distance", json!({"a": "l1", "b": "l2", "distance": distance, "distance2": 2.0 * distance}));
            let k = sk(&s);
            for (id, expected) in out["created"]["dimensions"].as_array().unwrap().iter().zip([distance, 2.0 * distance]) {
                let dimension = k.constraints.iter().find(|c| c.id == id.as_str().unwrap()).unwrap();
                let value = s.doc.eval(dimension.param.as_ref().unwrap(), solidcraft_doc::expr::Kind::Length).unwrap();
                assert_eq!(value, expected, "{units}: {out}");
            }
        }
    }
}

/// A chamfer where the two lines have no corner is refused, as a fillet there is: two lines
/// lying on each other made a chamfer line of no length between their cut-back ends (found by a
/// local trim fuzzer), and two lines in line with each other have no corner either.
#[test]
fn a_chamfer_where_two_lines_lie_in_line_is_refused() {
    for far in [[0, 10], [0, 30]] {
        let mut s = new_sketch();
        let a = curves(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, 20]], "infer": false})))[0].clone();
        let b = curves(&run(&mut s, "sketch.line", json!({"points": [far, [0, 20]], "infer": false, "connect": false})))[0].clone();
        run(&mut s, "sketch.constraint.coincident", json!({"a": format!("{a}.end"), "b": format!("{b}.end")}));
        let n = sk(&s).curves.len();
        for cmd in ["sketch.chamfer.equal_distance", "sketch.fillet"] {
            let p = if cmd == "sketch.fillet" { json!({"a": a, "b": b, "radius": 2}) } else { json!({"a": a, "b": b, "distance": 2}) };
            let e = s.execute(cmd, &p).unwrap_err().to_string();
            assert!(e.contains("parallel"), "{cmd} at {far:?}: {e}");
            assert_eq!(sk(&s).curves.len(), n, "{cmd} at {far:?}");
        }
    }
}

/// A chamfer distance of zero or less is refused as a wrong size, not as "too large for these
/// lines" (which is what a corner too short for the distance says), for each of the three chamfers.
#[test]
fn a_chamfer_distance_of_zero_or_less_is_refused_as_not_positive() {
    let mut s = new_sketch();
    let c = curves(&run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]})));
    let n = sk(&s).curves.len();
    let cases = [
        ("sketch.chamfer.equal_distance", json!({"distance": 0}), "distance"),
        ("sketch.chamfer.equal_distance", json!({"distance": -1}), "distance"),
        ("sketch.chamfer.two_distance", json!({"distance": 0, "distance2": 2}), "distance"),
        ("sketch.chamfer.two_distance", json!({"distance": 2, "distance2": 0}), "distance2"),
        ("sketch.chamfer.two_distance", json!({"distance": 2, "distance2": -3}), "distance2"),
        ("sketch.chamfer.distance_angle", json!({"distance": 0, "angle": 45}), "distance"),
        ("sketch.chamfer.distance_angle", json!({"distance": -2, "angle": 45}), "distance"),
    ];
    for (cmd, mut p, name) in cases {
        p["a"] = json!(c[0]);
        p["b"] = json!(c[1]);
        let e = s.execute(cmd, &p).unwrap_err().to_string();
        assert!(e.contains(&format!("`{name}` must be positive")), "{cmd} {p}: {e}");
        assert_eq!(sk(&s).curves.len(), n, "{cmd} {p}");
        // The same distances on several corners at once are refused alike.
        let mut many = p.clone();
        many["points"] = json!([{"a": c[0], "b": c[1]}, {"a": c[1], "b": c[2]}]);
        if let Some(o) = many.as_object_mut() {
            o.remove("a");
            o.remove("b");
        }
        let e = s.execute(cmd, &many).unwrap_err().to_string();
        assert!(e.contains("must be positive"), "{cmd} {many}: {e}");
    }
    // A corner too short for a positive distance still says so.
    let e = s.execute("sketch.chamfer.equal_distance", &json!({"a": c[0], "b": c[1], "distance": 25})).unwrap_err().to_string();
    assert!(e.contains("too large"), "{e}");
}

/// A round that would use up a whole arc is refused, as one too large for two lines is: a
/// quarter arc of radius 5 running into a line along it, rounded with radius 5, was left as an
/// arc of no length (found by a local trim fuzzer).
#[test]
fn a_fillet_that_would_use_up_an_arc_is_refused() {
    let mut s = new_sketch();
    // Centre (15, 5): from (10, 5) down to (15, 0), where the line along y = 0 leaves it.
    let through = [15.0 - 2.5 * 2f64.sqrt(), 5.0 - 2.5 * 2f64.sqrt()];
    let a = curves(&run(&mut s, "sketch.arc.three_point", json!({"start": [10, 5], "end": [15, 0], "through": through})))[0].clone();
    let l = curves(&run(&mut s, "sketch.line", json!({"points": [format!("{a}.end"), [-35, 0]], "infer": false})))[0].clone();
    let n = sk(&s).curves.len();
    let e = s.execute("sketch.fillet", &json!({"a": a, "b": l, "radius": 5})).unwrap_err().to_string();
    assert!(e.contains("does not fit"), "{e}");
    assert_eq!(sk(&s).curves.len(), n);
}

/// A round where a line runs on along an arc's end, off only by rounding, is refused: there is no
/// corner, and the round came out as an arc about 1e-7 mm long (found by a local trim fuzzer,
/// after earlier rounds left the line a hair off the arc's tangent).
#[test]
fn a_fillet_where_a_line_runs_on_smoothly_from_an_arc_is_refused() {
    let mut s = new_sketch();
    let h = 0.5 * 2f64.sqrt();
    let a = curves(&run(&mut s, "sketch.arc.three_point", json!({"start": [1, 0], "end": [0, 1], "through": [h, h]})))[0].clone();
    // Off the arc's tangent at (0, 1) by 1e-7 rad.
    let l = curves(&run(&mut s, "sketch.line", json!({"points": [format!("{a}.end"), [-10, 1.000001]], "infer": false})))[0].clone();
    let n = sk(&s).curves.len();
    let e = s.execute("sketch.fillet", &json!({"a": a, "b": l, "radius": 5})).unwrap_err().to_string();
    assert!(e.contains("smoothly") || e.contains("does not fit"), "{e}");
    assert_eq!(sk(&s).curves.len(), n);
}

/// An ellipse's construction axes take no part in a corner: a line drawn from the major end
/// meets the major axis there, and Fillet or Chamfer at that point, or on that pair, is refused
/// instead of rounding the line into the axis.
#[test]
fn an_ellipse_s_axis_is_not_a_side_of_a_corner() {
    let mut s = new_sketch();
    let r = run(&mut s, "sketch.ellipse", json!({"center": [0, 0], "major": [20, 0], "minor_radius": 8}));
    let major = r["created"]["curves"][1].as_str().unwrap().to_string();
    let l = curves(&run(&mut s, "sketch.line", json!({"points": [format!("{major}.end"), [20, 15]], "infer": false, "connect": false})))[0].clone();
    let before = sk(&s);
    for (cmd, size) in [("sketch.fillet", "radius"), ("sketch.chamfer.equal_distance", "distance")] {
        for corner in [json!({"point": format!("{l}.start")}), json!({"a": l, "b": major})] {
            let mut p = corner;
            p[size] = json!(2);
            assert!(s.execute(cmd, &p).is_err(), "{cmd} {p}: {:?}", sk(&s).curves);
            assert_eq!(sk(&s), before, "{cmd} {p}");
        }
    }
}

/// The ids of the constraints driven by the model parameter `name`.
fn driven_by(s: &Session, name: &str) -> Vec<String> {
    sk(s).constraints.iter().filter(|c| c.param.as_deref() == Some(name)).map(|c| c.id.clone()).collect()
}

#[test]
fn fully_defined_rectangles_keep_their_size_when_all_corners_are_filleted() {
    for center in [false, true] {
        for square in [false, true] {
            let mut s = new_sketch();
            let height = if square { 40.0 } else { 20.0 };
            let r = if center {
                run(&mut s, "sketch.rectangle.center", json!({"center": [0, 0], "corner": [20, height / 2.0]}))
            } else {
                run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, height]}))
            };
            let anchor = if center { "p5" } else { "p1" };
            run(&mut s, "sketch.constraint.coincident", json!({"a": anchor, "b": "origin"}));
            let width = run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": 40}));
            if square {
                run(&mut s, "sketch.constraint.equal", json!({"a": "l1", "b": "l2"}));
            } else {
                run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": height}));
            }
            let info = run(&mut s, "sketch.inspect", json!({}));
            assert_eq!(info["dof"], 0, "{info}");
            let points: Vec<Value> = ["bottom_left", "bottom_right", "top_right", "top_left"].iter().map(|name| r["corners"][name].clone()).collect();
            for (i, point) in points.iter().enumerate() {
                let f = run(&mut s, "sketch.fillet", json!({"point": point, "radius": 3}));
                assert_eq!(f["sketch"]["solved"], true, "center={center}, square={square}: {f}");
                assert_eq!(f["sketch"]["dof"], 0, "center={center}, square={square}: {f}");
                let expected = 40.0 * height - (i + 1) as f64 * (9.0 - std::f64::consts::PI * 9.0 / 4.0);
                assert!((area(&s) - expected).abs() < 1e-5, "corner={i}, center={center}, square={square}: {} != {expected}", area(&s));
            }
            let expected = 40.0 * height - 4.0 * (9.0 - std::f64::consts::PI * 9.0 / 4.0);
            assert!((area(&s) - expected).abs() < 1e-5, "center={center}, square={square}: {} != {expected}", area(&s));
            run(&mut s, "parameters.change", json!({"name": width["param"], "expression": "50 mm"}));
            assert!(solved(&s));
            let expected = 50.0 * if square { 50.0 } else { height } - 4.0 * (9.0 - std::f64::consts::PI * 9.0 / 4.0);
            assert!((area(&s) - expected).abs() < 1e-5, "center={center}, square={square}: {} != {expected}", area(&s));
            let id = s.active_sketch.unwrap();
            let saved = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
            assert_eq!(saved.sketch(id).unwrap(), s.doc.sketch(id).unwrap());
            run(&mut s, "edit.undo", json!({}));
            run(&mut s, "edit.redo", json!({}));
            assert!((area(&s) - expected).abs() < 1e-5);
        }
    }
}

/// The area a curvature-continuous round of radius 1 leaves out of a square corner, worked out apart
/// from the program: by quadrature of the section's own formula to 50 digits.
const ROUND_LEAVES_OUT: f64 = 0.233_181_799_949_913_1;

/// The lead-in rounds of the active sketch: the radius each is the round of, and how far its ends
/// are from its corner.
fn lead_ins(s: &Session) -> Vec<(f64, [f64; 2])> {
    let k = sk(s);
    let at = |i: usize| k.points[i].pos;
    (0..k.curves.len())
        .filter_map(|i| {
            let points = k.curves[i].kind.lead_in()?;
            Some((k.lead_in_round(i)?.1, points.ends().map(|e| at(e).dist(at(points.corner)))))
        })
        .collect()
}

/// `type` curvature rounds the corners of a fully defined rectangle with one radius: each round
/// starts 1.91 radii from its corner, leaves out the area the section does and adds no freedom.
/// The radius' parameter resizes all four with the sides staying where they are, the width moves
/// them, and saving, undo and redo keep them.
#[test]
fn a_curvature_continuous_fillet_is_sized_by_its_radius() {
    let mut s = new_sketch();
    let r = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "p1", "b": "origin"}));
    let width = run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": 40}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": 20}));
    assert_eq!(run(&mut s, "sketch.inspect", json!({}))["dof"], 0);
    let points: Vec<Value> = ["bottom_left", "bottom_right", "top_right", "top_left"].iter().map(|name| r["corners"][name].clone()).collect();
    let before = s.doc.to_json();
    let f = run(&mut s, "sketch.fillet", json!({"points": points, "radius": 2, "type": "curvature"}));
    assert_eq!((&f["sketch"]["solved"], &f["sketch"]["dof"]), (&json!(true), &json!(0)), "{f}");
    let check = |s: &Session, radius: f64, width: f64| {
        assert!(solved(s));
        let rounds = lead_ins(s);
        assert_eq!(rounds.len(), 4);
        for (r, ends) in rounds {
            assert!((r - radius).abs() < 1e-7, "{r} for {radius}");
            assert!(ends.iter().all(|e| (e - 1.91 * radius).abs() < 1e-7), "{ends:?} for {radius}");
        }
        let expected = width * 20.0 - 4.0 * ROUND_LEAVES_OUT * radius * radius;
        assert!((area(s) - expected).abs() < 1e-5, "{} != {expected}", area(s));
        let (lo, hi) = sk(s).bounds().unwrap();
        assert!(lo.dist(Vec2::ZERO) < 1e-6 && hi.dist(Vec2::new(width, 20.0)) < 1e-6, "{lo:?} {hi:?}");
    };
    check(&s, 2.0, 40.0);
    let made = s.doc.to_json();
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before, "one step");
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc.to_json(), made);
    for radius in [4.5, 1.0, 5.0] {
        run(&mut s, "parameters.change", json!({"name": f["param"], "expression": format!("{radius} mm")}));
        check(&s, radius, 40.0);
    }
    run(&mut s, "parameters.change", json!({"name": width["param"], "expression": "60 mm"}));
    check(&s, 5.0, 60.0);
    let id = s.active_sketch.unwrap();
    let saved = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    assert_eq!(saved.sketch(id).unwrap(), s.doc.sketch(id).unwrap());
    // The profile extrudes to a solid of that area, each round one smooth wall.
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10}));
    let world = s.world_state().unwrap();
    let volume = solidcraft_kernel::measure(&world.bodies.last().unwrap().body).unwrap().volume;
    let expected = 10.0 * (60.0 * 20.0 - 4.0 * ROUND_LEAVES_OUT * 25.0);
    assert!((volume - expected).abs() < 1e-3, "{volume} != {expected}");
    assert_eq!(world.bodies.last().unwrap().body.face_count(), 2 + 4 + 4);
}

/// Its curvature comb is one bell: nothing where it leaves each line, one peak in the middle of
/// 1.178331274932518 / radius (from the section's own formula), the same from either side. Half as
/// long a lead-in climbs faster to a lower peak, 1.0777 / radius, and is one bell too.
#[test]
fn a_curvature_continuous_fillets_comb_is_one_bell() {
    comb_is_one_bell(json!(null), 1.178_331_274_932_518);
    comb_is_one_bell(json!(0.5), 1.0777);
    comb_is_one_bell(json!(0.3), 1.0515);
}

fn comb_is_one_bell(lead_in: Value, peak: f64) {
    let mut s = new_sketch();
    let c = curves(&run(&mut s, "sketch.line", json!({"points": [[30, 0], [0, 0], [0, 30]]})));
    let mut fillet = json!({"a": c[0], "b": c[1], "radius": 4, "type": "curvature"});
    if !lead_in.is_null() {
        fillet["lead_in"] = lead_in;
    }
    let round = curves(&run(&mut s, "sketch.fillet", fillet))[0].clone();
    let r = run(&mut s, "inspect.curvature_comb", json!({"curves": [round], "density": 101}));
    let comb = &r["combs"][0];
    let peak = peak / 4.0;
    assert!((comb["max_curvature"].as_f64().unwrap() - peak).abs() < 1e-3 * peak, "{comb}");
    let number = |v: &Value| v.as_f64().unwrap();
    let teeth: Vec<f64> = comb["teeth"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| (0..3).map(|k| (number(&t[1][k]) - number(&t[0][k])).det_powi(2)).sum::<f64>().sqrt())
        .collect();
    let top = teeth.iter().copied().fold(0.0, f64::max);
    let (first, last) = (teeth[0], teeth[teeth.len() - 1]);
    assert!(teeth.len() > 40 && first < 1e-6 * top && last < 1e-6 * top, "{first} {last} of {top}");
    let at = teeth.iter().position(|t| *t == top).unwrap();
    assert!(at.abs_diff(teeth.len() / 2) <= 1, "{at} of {}", teeth.len());
    // (two teeth stand on a joint of the pieces it is measured on)
    let same = 1e-9 * top;
    let climbs = teeth[..=at].windows(2).all(|w| w[0] < w[1] + same);
    assert!(climbs && teeth[at..].windows(2).all(|w| w[1] < w[0] + same), "one peak: {teeth:?}");
    assert!(teeth.iter().zip(teeth.iter().rev()).all(|(a, b)| (a - b).abs() < 1e-6 * top));
}

/// Dragging the curve itself sizes it, as dragging an arc does: pulled twice as far from its corner,
/// one of radius 4 becomes one of 8. While its radius dimension stands it keeps that radius.
#[test]
fn dragging_a_curvature_continuous_fillet_sizes_it() {
    let mut s = new_sketch();
    let c = curves(&run(&mut s, "sketch.line", json!({"points": [[50, 0], [0, 0], [0, 50]]})));
    run(&mut s, "sketch.constraint.horizontal", json!({"line": c[0]}));
    run(&mut s, "sketch.constraint.vertical", json!({"line": c[1]}));
    let f = run(&mut s, "sketch.fillet", json!({"a": c[0], "b": c[1], "radius": 4, "type": "curvature"}));
    let round = curves(&f)[0].clone();
    // its middle is that of the arc it touches, r (1 - 1 / sqrt 2) from either line
    let middle = |r: f64| r * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
    let drag = json!({"entity": round, "from": [middle(4.0), middle(4.0)], "to": [middle(8.0), middle(8.0)]});
    let _ = s.execute("sketch.drag", &drag);
    assert!(solved(&s) && (lead_ins(&s)[0].0 - 4.0).abs() < 1e-6, "{:?}", lead_ins(&s));
    let size = sk(&s).constraints.iter().find(|c| c.param.as_deref() == f["param"].as_str()).unwrap().id.clone();
    run(&mut s, "sketch.delete", json!({"entities": [size]}));
    let k = sk(&s);
    let corner = k.points[k.curves[k.curve_index(&round).unwrap()].kind.lead_in().unwrap().corner].pos;
    let from = [corner.x + middle(4.0), corner.y + middle(4.0)];
    run(&mut s, "sketch.drag", json!({"entity": round, "from": from, "to": [corner.x + middle(8.0), corner.y + middle(8.0)]}));
    assert!(solved(&s));
    let [(radius, ends)] = lead_ins(&s)[..] else { panic!("one round") };
    assert!((radius - 8.0).abs() < 1e-6 && ends.iter().all(|e| (e - 1.91 * 8.0).abs() < 1e-6), "{radius} {ends:?}");
}

/// An outline with such rounds offsets as a smooth one does: `d` further out it holds the area
/// `A + P d + pi d^2`, with `P` from the round's length, 3.376826377696118 radii by quadrature of
/// its formula. The offset of a spline is fitted within 0.002 mm, so the area is that sure along the
/// four rounds' offsets, each `pi d / 2` longer than its round.
#[test]
fn an_outline_with_curvature_continuous_fillets_offsets() {
    let mut s = new_sketch();
    let r = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [60, 40]}));
    let points: Vec<Value> = ["bottom_left", "bottom_right", "top_right", "top_left"].iter().map(|name| r["corners"][name].clone()).collect();
    run(&mut s, "sketch.fillet", json!({"points": points, "radius": 8, "type": "curvature"}));
    run(&mut s, "sketch.offset", json!({"curves": [curves(&r)[0]], "distance": 3, "side": [30, -10]}));
    assert!(solved(&s));
    let inside = 60.0 * 40.0 - 4.0 * ROUND_LEAVES_OUT * 64.0;
    let rounds = 4.0 * 3.376_826_377_696_118 * 8.0;
    let around = 200.0 - 8.0 * 1.91 * 8.0 + rounds;
    let expected = inside + 3.0 * around + 9.0 * std::f64::consts::PI;
    let sure = 0.002 * (rounds + 6.0 * std::f64::consts::PI);
    assert!((area(&s) - expected).abs() < sure, "{} != {expected}", area(&s));
}

/// The angle of the corner sets the curve: turning a side by its angle dimension keeps the round
/// one of its radius, starting 1.91 r / tan(half the angle) from the corner.
#[test]
fn a_curvature_continuous_fillet_follows_the_angle_of_its_corner() {
    let mut s = new_sketch();
    let c = curves(&run(&mut s, "sketch.line", json!({"points": [[50, 0], [0, 0], [0, 50]]})));
    run(&mut s, "sketch.constraint.horizontal", json!({"line": c[0]}));
    let angle = run(&mut s, "sketch.dimension", json!({"entities": [c[0], c[1]], "value": "90 deg"}));
    run(&mut s, "sketch.fillet", json!({"a": c[0], "b": c[1], "radius": 3, "type": "G2"}));
    for degrees in [90.0_f64, 60.0, 135.0, 100.0] {
        run(&mut s, "parameters.change", json!({"name": angle["param"], "expression": format!("{degrees} deg")}));
        assert!(solved(&s), "{degrees}");
        let [(radius, ends)] = lead_ins(&s)[..] else { panic!("one round") };
        let reach = 1.91 * 3.0 / (0.5 * degrees.to_radians()).det_tan();
        assert!((radius - 3.0).abs() < 1e-7 && ends.iter().all(|e| (e - reach).abs() < 1e-6), "{degrees}: {radius} {ends:?} for {reach}");
    }
}

/// Copies are such rounds too: a mirrored and a patterned one follow the radius of their source.
/// Equal and a radius dimension take one as they take an arc.
#[test]
fn copies_and_dimensions_take_a_curvature_continuous_fillet_as_a_round() {
    let mut s = new_sketch();
    let c = curves(&run(&mut s, "sketch.line", json!({"points": [[30, 5], [5, 5], [5, 30]]})));
    run(&mut s, "sketch.constraint.horizontal", json!({"line": c[0]}));
    run(&mut s, "sketch.constraint.vertical", json!({"line": c[1]}));
    let f = run(&mut s, "sketch.fillet", json!({"a": c[0], "b": c[1], "radius": 2, "type": "curvature"}));
    let round = curves(&f)[0].clone();
    let axis = curves(&run(&mut s, "sketch.line", json!({"points": [[0, -10], [0, 60]], "construction": true})))[0].clone();
    run(&mut s, "sketch.constraint.fix", json!({"entity": axis}));
    run(&mut s, "sketch.mirror", json!({"entities": [c[0], round, c[1]], "line": axis}));
    run(&mut s, "sketch.pattern.rectangular", json!({"entities": [c[0], round, c[1]], "dir": [0, 1], "count": 2, "spacing": 60}));
    assert!(solved(&s));
    assert_eq!(lead_ins(&s).len(), 3);
    run(&mut s, "parameters.change", json!({"name": f["param"], "expression": "3 mm"}));
    assert!(solved(&s));
    for (radius, ends) in lead_ins(&s) {
        assert!((radius - 3.0).abs() < 1e-6 && ends.iter().all(|e| (e - 5.73).abs() < 1e-6), "{radius} {ends:?}");
    }
    let circle = curves(&run(&mut s, "sketch.circle.center", json!({"center": [80, 80], "radius": 2.5})))[0].clone();
    run(&mut s, "sketch.constraint.equal", json!({"a": round, "b": circle}));
    assert!(solved(&s));
    let k = sk(&s);
    assert!((k.radius(k.curve_index(&circle).unwrap()).unwrap() - 3.0).abs() < 1e-6);
    // A radius dimension of its own, once its first is gone.
    let first = k.constraints.iter().find(|c| c.param.as_deref() == f["param"].as_str()).unwrap().id.clone();
    run(&mut s, "sketch.delete", json!({"entities": [first]}));
    let d = run(&mut s, "sketch.dimension", json!({"entities": [round], "value": 4}));
    assert!(solved(&s), "{d}");
    assert!((lead_ins(&s)[0].0 - 4.0).abs() < 1e-6);
    // Shown as a diameter and back, it keeps its size, and the diameter sizes it.
    let of = |s: &Session| {
        let k = sk(s);
        let c = k.curve_index(&round).unwrap();
        let sized = |x: &&solidcraft_sketch::Constraint| matches!(x.kind, solidcraft_sketch::ConstraintKind::Radius { c: on, .. } | solidcraft_sketch::ConstraintKind::Diameter { c: on, .. } if on == c);
        let found = k.constraints.iter().find(sized).unwrap();
        (
            found.id.clone(),
            found.param.clone().unwrap(),
            matches!(found.kind, solidcraft_sketch::ConstraintKind::Diameter { .. }),
            found.kind.value().unwrap(),
        )
    };
    let (id, param, ..) = of(&s);
    for (diameter, value) in [(true, 8.0), (false, 4.0), (true, 8.0)] {
        run(&mut s, "sketch.toggle_diameter", json!({"constraint": id}));
        assert_eq!(of(&s), (id.clone(), param.clone(), diameter, value));
        assert!(solved(&s) && (lead_ins(&s)[0].0 - 4.0).abs() < 1e-6, "{diameter}");
    }
    run(&mut s, "parameters.change", json!({"name": param, "expression": "6 mm"}));
    assert!(solved(&s) && (lead_ins(&s)[0].0 - 3.0).abs() < 1e-6, "{:?}", lead_ins(&s));
}

/// What it does not round is refused with the reason, and the sketch stays as it was.
#[test]
fn a_curvature_continuous_fillet_says_what_it_cannot_round() {
    let mut s = new_sketch();
    let l = curves(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0], [20, 10]]})));
    let far = curves(&run(&mut s, "sketch.line", json!({"points": [[0, 40], [20, 40]]})))[0].clone();
    let arc = curves(&run(&mut s, "sketch.arc.three_point", json!({"start": [20, 10], "through": [25, 20], "end": [20, 30]})));
    let before = s.doc.to_json();
    let refused = |s: &mut Session, p: Value| s.execute("sketch.fillet", &p).unwrap_err().to_string();
    // 1.91 r of each line: the 10 long one ends the radius at 10 / 1.91 = 5.235602...
    // 6 needs a lead-in under ((10 / 6) - 1) / 0.91 = 0.7326
    let e = refused(&mut s, json!({"a": l[0], "b": l[1], "radius": 6, "type": "curvature"}));
    assert!(e.contains("11.46") && e.contains("below 5.23") && e.contains("`lead_in` 0.73 or less"), "{e}");
    // 9.5 takes 9.5 (1 + 0.91 x 0.2) = 11.2 with the shortest there is
    let e = refused(&mut s, json!({"a": l[0], "b": l[1], "radius": 9.5, "type": "curvature"}));
    assert!(e.contains("below 5.23") && !e.contains("lead_in"), "{e}");
    for lead_in in [json!(0.19), json!(3.01), json!(-1), json!("2 mm"), json!("nope")] {
        let e = refused(&mut s, json!({"a": l[0], "b": l[1], "radius": 1, "type": "curvature", "lead_in": lead_in}));
        assert!(e.contains("lead_in"), "{lead_in}: {e}");
    }
    let e = refused(&mut s, json!({"a": l[0], "b": l[1], "radius": 1, "lead_in": 0.5}));
    assert!(e.contains("`lead_in` is for a curvature-continuous round"), "{e}");
    let e = refused(&mut s, json!({"a": l[1], "b": arc[0], "radius": 1, "type": "curvature"}));
    assert!(e.contains(&format!("`{}` is not a straight line", arc[0])), "{e}");
    let e = refused(&mut s, json!({"a": l[0], "b": far, "radius": 1, "type": "curvature"}));
    assert!(e.contains("parallel"), "{e}");
    let e = refused(&mut s, json!({"a": l[0], "b": l[1], "radius": 1, "type": "conic"}));
    assert!(e.contains("constant or curvature"), "{e}");
    assert_eq!(s.doc.to_json(), before);
    let mut s = new_sketch_3d();
    let c = curves(&run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 0], [100, 0, 0], [100, 0, 80]]})));
    let e = refused(&mut s, json!({"a": c[0], "b": c[1], "radius": 20, "type": "curvature"}));
    assert!(e.contains("3D lines"), "{e}");
}

/// `lead_in` sets how far out such a round starts, 1 + 0.91 `lead_in` radii along each side of a
/// square corner, and so what it leaves out (the section's area at that length, by quadrature of its
/// formula). It keeps it as its radius and the sketch change, in a saved design and extruded. Two
/// rounds whose usual lead-ins would run into each other both have room with short ones.
#[test]
fn a_short_lead_in_fits_where_a_long_one_does_not() {
    // sides of 40 and 11: two rounds of 3 take 2 x 3 x 1.91 = 11.46 of the short ones
    let drawn = |s: &mut Session| {
        let r = run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 11]}));
        json!(["bottom_left", "bottom_right", "top_right", "top_left"].map(|name| r["corners"][name].clone()))
    };
    let mut s = new_sketch();
    let points = drawn(&mut s);
    let e = s.execute("sketch.fillet", &json!({"points": points, "radius": 3, "type": "curvature"})).unwrap_err().to_string();
    assert!(e.contains("too large"), "{e}");
    for (lead_in, reach, leaves_out) in [("0.5", 1.455, 0.223_674_334_317), ("0.6 / 2", 1.273, 0.220_487_441_498)] {
        let mut s = new_sketch();
        let points = drawn(&mut s);
        let f = run(&mut s, "sketch.fillet", json!({"points": points, "radius": 3, "type": "curvature", "lead_in": lead_in}));
        let check = |s: &Session, radius: f64| {
            assert!(solved(s) && lead_ins(s).len() == 4);
            for (r, ends) in lead_ins(s) {
                assert!((r - radius).abs() < 1e-7 && ends.iter().all(|e| (e - reach * radius).abs() < 1e-7), "{lead_in}: {r} {ends:?}");
            }
            let expected = 440.0 - 4.0 * leaves_out * radius * radius;
            assert!((area(s) - expected).abs() < 1e-5, "{lead_in}: {} != {expected}", area(s));
        };
        check(&s, 3.0);
        for radius in [2.0, 3.5] {
            run(&mut s, "parameters.change", json!({"name": f["param"], "expression": format!("{radius} mm")}));
            check(&s, radius);
        }
        let id = s.active_sketch.unwrap();
        let saved = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
        assert_eq!(saved.sketch(id).unwrap(), s.doc.sketch(id).unwrap());
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 10}));
        let volume = solidcraft_kernel::measure(&s.world_state().unwrap().bodies.last().unwrap().body).unwrap().volume;
        let expected = 10.0 * (440.0 - 4.0 * leaves_out * 3.5 * 3.5);
        assert!((volume - expected).abs() < 1e-3, "{lead_in}: {volume} != {expected}");
    }
}

/// `sketch.fillet.edit` gives placed rounds another shape at their radius, one undo step each: the
/// same curves with the same radius parameter, and nothing over in the sketch once they are as they
/// were. The area says which shape they have.
#[test]
fn placed_fillets_change_between_an_arc_and_a_curvature_continuous_round() {
    let mut s = new_sketch();
    let r = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "p1", "b": "origin"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": 40}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": 20}));
    let points: Vec<Value> = ["bottom_left", "bottom_right", "top_right", "top_left"].iter().map(|name| r["corners"][name].clone()).collect();
    let f = run(&mut s, "sketch.fillet", json!({"points": points, "radius": 3}));
    let rounds = curves(&f);
    let arc_leaves_out = 1.0 - std::f64::consts::FRAC_PI_4;
    let half = 0.223_674_334_317;
    let count = |s: &Session| (sk(s).points.len(), sk(s).curves.len(), sk(s).constraints.len());
    let arcs = count(&s);
    let check = |s: &Session, leaves_out: f64, radius: f64, what: &str| {
        assert!(solved(s), "{what}");
        let expected = 800.0 - 4.0 * leaves_out * radius * radius;
        assert!((area(s) - expected).abs() < 1e-5, "{what}: {} != {expected}", area(s));
        assert!(rounds.iter().all(|id| sk(s).curve_index(id).is_some_and(|i| sk(s).round_shape(i).is_some())), "{what}");
    };
    for (change, leaves_out) in [
        (json!({"type": "curvature"}), ROUND_LEAVES_OUT),
        (json!({"lead_in": 0.5}), half),
        // the type they have already keeps their lead-in
        (json!({"type": "G2"}), half),
        (json!({"type": "constant"}), arc_leaves_out),
        (json!({"type": "curvature", "lead_in": "1 / 2"}), half),
    ] {
        let (undo, before) = (s.undo.len(), s.doc.to_json());
        let mut p = change.clone();
        p["curves"] = json!(rounds);
        let reply = run(&mut s, "sketch.fillet.edit", p);
        assert_eq!((&reply["curves"], &reply["sketch"]["dof"]), (&json!(rounds), &json!(0)), "{change}: {reply}");
        check(&s, leaves_out, 3.0, &change.to_string());
        let after = s.doc.to_json();
        if after != before {
            assert_eq!(s.undo.len(), undo + 1);
            run(&mut s, "edit.undo", json!({}));
            assert_eq!(s.doc.to_json(), before, "{change}");
            run(&mut s, "edit.redo", json!({}));
            assert_eq!(s.doc.to_json(), after, "{change}");
        }
    }
    // Their radius is still the one parameter's.
    run(&mut s, "parameters.change", json!({"name": f["param"], "expression": "4 mm"}));
    check(&s, half, 4.0, "resized");
    run(&mut s, "sketch.fillet.edit", json!({"curves": rounds, "type": "constant"}));
    check(&s, arc_leaves_out, 4.0, "an arc again");
    assert_eq!(count(&s), arcs, "nothing is left over");
}

/// Rounds that share a side change together whichever is named first, and what cannot change says
/// why and leaves the sketch as it was.
#[test]
fn changing_placed_fillets_says_what_stops_it() {
    let mut s = new_sketch();
    // a side of 10 with a short round of 4 at each end: 2 x 4 x 1.182 = 9.456
    let c = curves(&run(&mut s, "sketch.line", json!({"points": [[0, 40], [0, 0], [10, 0], [10, 40]]})));
    let mut round = |a: &str, b: &str, kind: Value| {
        let mut p = json!({"a": a, "b": b, "radius": 4});
        p.as_object_mut().unwrap().extend(kind.as_object().unwrap().clone());
        curves(&run(&mut s, "sketch.fillet", p))[0].clone()
    };
    let first = round(&c[0], &c[1], json!({"type": "curvature", "lead_in": 0.2}));
    let second = round(&c[1], &c[2], json!({}));
    let before = s.doc.to_json();
    let refused = |s: &mut Session, p: Value| {
        let e = s.execute("sketch.fillet.edit", &p).unwrap_err().to_string();
        assert_eq!(s.doc.to_json(), before, "{p}");
        e
    };
    // 6 is free up to the other round's end (4 from its corner): 1.91 x 4 = 7.64 is not, and
    // (6 / 4 - 1) / 0.91 = 0.549 is the longest that fits
    let e = refused(&mut s, json!({"curves": [first], "lead_in": 1}));
    assert!(e.contains("7.64") && e.contains("`lead_in` 0.54 or a smaller radius"), "{e}");
    for (p, says) in [
        (json!({"curves": [], "type": "curvature"}), "curves"),
        (json!({"curves": ["nope"], "type": "curvature"}), "unknown curve `nope`"),
        (json!({"curves": [c[0]], "type": "curvature"}), "does not round the corner"),
        (json!({"curves": [first]}), "say what to change"),
        (json!({"curves": [second], "lead_in": 0.5}), "is an arc"),
        (json!({"curves": [first], "type": "constant", "lead_in": 0.5}), "`lead_in` is for a curvature-continuous round"),
        (json!({"curves": [first], "lead_in": 9}), "between 0.2 and 3"),
    ] {
        let e = refused(&mut s, p.clone());
        assert!(e.contains(says), "{p}: {e}");
    }
    // On sides of 12 and 10 the shorter one says what fits: (10 / 4 - 1) / 0.91 = 1.648.
    for sides in [[[12, 0], [0, 0], [0, 10]], [[10, 0], [0, 0], [0, 12]]] {
        let mut s = new_sketch();
        let c = curves(&run(&mut s, "sketch.line", json!({"points": sides})));
        let round = curves(&run(&mut s, "sketch.fillet", json!({"a": c[0], "b": c[1], "radius": 4})))[0].clone();
        let e = s.execute("sketch.fillet.edit", &json!({"curves": round, "type": "curvature", "lead_in": 3})).unwrap_err().to_string();
        assert!(e.contains("10") && e.contains("`lead_in` 1.64 or a smaller radius"), "{e}");
        run(&mut s, "sketch.fillet.edit", json!({"curves": round, "type": "curvature", "lead_in": 1.64}));
    }
    // With the first at half a lead-in, 4 x 1.455 = 5.82, the second has 4.18 of the side. Both to a
    // quarter take 4 x 1.2275 = 4.91 each: the second has room once the first has changed.
    for order in [[&first, &second], [&second, &first]] {
        let mut s = Session::new(solidcraft_doc::Document::from_json(&before).unwrap());
        let sketch = s.doc.features.first().unwrap().id;
        run(&mut s, "sketch.edit", json!({"sketch": sketch}));
        run(&mut s, "sketch.fillet.edit", json!({"curves": first, "lead_in": 0.5}));
        assert!(s.execute("sketch.fillet.edit", &json!({"curves": second, "type": "curvature", "lead_in": 0.25})).is_err());
        run(&mut s, "sketch.fillet.edit", json!({"curves": order, "type": "curvature", "lead_in": 0.25}));
        assert!(solved(&s));
        for (r, ends) in lead_ins(&s) {
            assert!((r - 4.0).abs() < 1e-7 && ends.iter().all(|e| (e - 4.91).abs() < 1e-6), "{r} {ends:?}");
        }
        assert_eq!(lead_ins(&s).len(), 2);
    }
}

/// The ends of a copied curvature-continuous round, which no line or radius holds, can't be made one
/// point: that would leave a round without a size.
#[test]
fn a_copied_curvature_continuous_round_is_not_squeezed_to_a_point() {
    let mut s = new_sketch();
    let l = curves(&run(&mut s, "sketch.line", json!({"points": [[40, 0], [0, 0], [0, 40]]})));
    let round = curves(&run(&mut s, "sketch.fillet", json!({"a": l[0], "b": l[1], "radius": 5, "type": "curvature"})))[0].clone();
    run(&mut s, "sketch.copy", json!({"entities": [round]}));
    let copy = curves(&run(&mut s, "sketch.paste", json!({"at": [100, 100]})))[0].clone();
    let before = s.doc.to_json();
    let ends = json!({"a": format!("{copy}.start"), "b": format!("{copy}.end")});
    assert!(s.execute("sketch.constraint.coincident", &ends).is_err());
    assert_eq!(s.doc.to_json(), before);
}

/// A mirrored fillet, which only its symmetry holds, takes the shape its source gets, whichever is
/// named, and the lines beside both stay where they were drawn.
#[test]
fn a_mirrored_fillet_changes_with_its_source() {
    let mut s = new_sketch();
    let l = curves(&run(&mut s, "sketch.line", json!({"points": [[10, 0], [40, 0], [40, 20]]})));
    let round = curves(&run(&mut s, "sketch.fillet", json!({"a": l[0], "b": l[1], "radius": 5})))[0].clone();
    let axis = curves(&run(&mut s, "sketch.line", json!({"points": [[0, -20], [0, 20]], "construction": true})))[0].clone();
    let copies = curves(&run(&mut s, "sketch.mirror", json!({"entities": [l[0], round, l[1]], "line": axis})));
    let dof = sk_dof(&s);
    for (named, kind) in [(&round, "curvature"), (&copies[1], "constant"), (&copies[1], "curvature")] {
        let reply = run(&mut s, "sketch.fillet.edit", json!({"curves": named, "type": kind}));
        assert_eq!((&reply["released"], &reply["sketch"]["dof"]), (&Value::Null, &json!(dof)), "{reply}");
        let sk = sk(&s);
        for (curve, side) in [(&round, 1.0), (&copies[1], -1.0)] {
            let ci = sk.curve_index(curve).unwrap();
            assert!((sk.round_radius(ci).unwrap() - 5.0).abs() < 1e-6, "{kind}");
            assert_eq!(sk.curves[ci].kind.lead_in().is_some(), kind == "curvature");
            // the free ends of the lines beside it
            for at in [Vec2::new(10.0 * side, 0.0), Vec2::new(40.0 * side, 20.0)] {
                assert!(sk.points.iter().any(|p| p.pos.dist(at) < 1e-6), "{kind}: nothing at {at:?} any more");
            }
        }
    }
}

fn sk_dof(s: &Session) -> usize {
    s.model.state().sketch(s.active_sketch.unwrap()).unwrap().report.dof
}

/// What a slot's curvature-continuous ends add to the area between its arcs' centres, over the square
/// of half its width; `pi` for plain ends. The end is made of a square corner's round of radius 1,
/// scaled to a half width of 1: that leaves [`ROUND_LEAVES_OUT`] out of its corner and has the
/// curvature 1.178331274932518 in its middle, 1 - 1/√2 from either side, where the arc takes over.
fn curvature_ends_add() -> f64 {
    let [arc, side] = curvature_end();
    2.0 - 2.0 * ROUND_LEAVES_OUT / (side * side) + std::f64::consts::FRAC_PI_2 * arc * arc
}

/// The radius of that end's arc over half the width of the slot, and what the round is scaled by.
fn curvature_end() -> [f64; 2] {
    use std::f64::consts::FRAC_1_SQRT_2;
    let bend = 1.178_331_274_932_518;
    let side = 1.0 - FRAC_1_SQRT_2 + FRAC_1_SQRT_2 / bend;
    [1.0 / (bend * side), side]
}

/// `sketch.slot.edit` gives placed slots other ends, one undo step each: about the same centres, or
/// between the same outer ends for an Overall Slot, as wide, with the same curves, and nothing over once
/// they are as they were. The width stays the parameter's it was drawn with, and the area says what the
/// ends are.
#[test]
fn placed_slots_change_between_tangent_and_curvature_continuous_ends() {
    let mut s = new_sketch();
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "10 mm"}));
    let first = run(&mut s, "sketch.slot.center_to_center", json!({"p0": [0, 0], "p1": [40, 0], "width": "w"}));
    let second = run(&mut s, "sketch.slot.overall", json!({"p0": [0, 30], "p1": [50, 30], "width": 10}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["a1.center", "a2.center"]}));
    let names: Vec<Vec<String>> = [&first, &second].iter().map(|made| curves(made)).collect();
    let count = |s: &Session| (sk(s).points.len(), sk(s).curves.len(), sk(s).constraints.len());
    let (plain, dof) = (count(&s), sk_dof(&s));
    // What the ends add to the area, and the radius of their arcs over half the width.
    let (plain_ends, usual) = ([std::f64::consts::PI, 1.0], [curvature_ends_add(), curvature_end()[0]]);
    let half_lead_in = {
        // the same from a round of half a lead-in: its area and its arc, and what a slot drawn with it has
        let mut drawn = new_sketch();
        let made =
            run(&mut drawn, "sketch.slot.center_to_center", json!({"p0": [0, 0], "p1": [40, 0], "width": 10, "continuity": "g2", "lead_in": 0.5}));
        let sketch = sk(&drawn);
        [(area(&drawn) - 400.0) / 25.0, sketch.radius(sketch.curve_index(&curves(&made)[1]).unwrap()).unwrap() / 5.0]
    };
    for (k, of) in half_lead_in.iter().enumerate() {
        assert!(*of > usual[k] && *of < plain_ends[k], "{half_lead_in:?}");
    }
    // The first slot's centres are 40 apart, and the second is 50 long from end to end.
    let check = |s: &Session, [ends, arc]: [f64; 2], what: &str| {
        assert!(solved(s), "{what}");
        let expected = (40.0 + 50.0 - 2.0 * arc * 5.0) * 10.0 + 2.0 * ends * 25.0;
        assert!((area(s) - expected).abs() < 1e-4, "{what}: {} != {expected}", area(s));
        let (lo, hi) = sk(s).bounds().unwrap();
        assert!(lo.x.abs() <= 5.0 + 1e-6 && (hi.x - 50.0).abs() < 1e-6, "{what}: {lo:?} {hi:?}");
    };
    for (change, ends) in [
        (json!({"continuity": "g2"}), usual),
        (json!({"lead_in": "1 / 2"}), half_lead_in),
        // the continuity they have already keeps their lead-ins
        (json!({"continuity": "Curvature"}), half_lead_in),
        (json!({"continuity": "g1"}), plain_ends),
        (json!({"continuity": "g2", "lead_in": 0.5}), half_lead_in),
    ] {
        let (undo, before) = (s.undo.len(), s.doc.to_json());
        let mut p = change.clone();
        // a side, a lead-in or an arc, and the second slot twice
        let last = sk(&s).curves.iter().rposition(|c| c.kind.circle_lead_in().is_some()).map_or(names[1][1].clone(), |i| sk(&s).curves[i].id.clone());
        p["curves"] = json!([names[0][0], names[1][2], last]);
        let reply = run(&mut s, "sketch.slot.edit", p);
        assert_eq!((&reply["sketch"]["dof"], &reply["released"]), (&json!(dof), &Value::Null), "{change}: {reply}");
        let slots = reply["slots"].as_array().unwrap();
        assert_eq!(slots.len(), 2, "{reply}");
        for (slot, names) in slots.iter().zip(&names) {
            let (mut now, mut was) = (curves(slot)[..4].to_vec(), names[..4].to_vec());
            now.sort();
            was.sort();
            assert_eq!(now, was, "{change}");
            assert_eq!(slot["lead_ins"].as_array().map_or(0, Vec::len), if change["continuity"] == "g1" { 0 } else { 4 }, "{change}");
        }
        check(&s, ends, &change.to_string());
        let after = s.doc.to_json();
        if after != before {
            assert_eq!(s.undo.len(), undo + 1);
            run(&mut s, "edit.undo", json!({}));
            assert_eq!(s.doc.to_json(), before, "{change}");
            run(&mut s, "edit.redo", json!({}));
            assert_eq!(s.doc.to_json(), after, "{change}");
        }
    }
    run(&mut s, "sketch.slot.edit", json!({"curves": [names[0][0], names[1][0]], "continuity": "g1"}));
    assert_eq!(count(&s), plain, "nothing is left over");
    run(&mut s, "sketch.slot.edit", json!({"curves": names[0][0], "continuity": "g2"}));
    // The first slot is as wide as the parameter says still, and only that one is.
    run(&mut s, "parameters.change", json!({"name": "w", "expression": "16 mm"}));
    assert!(solved(&s));
    let expected = 40.0 * 16.0 + curvature_ends_add() * 64.0 + 400.0 + std::f64::consts::PI * 25.0;
    assert!((area(&s) - expected).abs() < 1e-4, "{} != {expected}", area(&s));
}

/// What is built from a slot follows its ends without a word: the slot itself extruded, a plate it is
/// a hole of, and a wall drawn along it. Each is as if the slot had been drawn that way.
#[test]
fn features_follow_a_slot_whose_ends_change() {
    let build = |drawn: &str| {
        let mut s = new_sketch();
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-20, -20], "p1": [60, 20]}));
        let slot = curves(&run(&mut s, "sketch.slot.center_to_center", json!({"p0": [0, 0], "p1": [40, 0], "width": 10, "continuity": drawn})));
        // A spline's hole beside it: a pick with a free curve anywhere in it is kept hole by hole.
        run(&mut s, "sketch.ellipse", json!({"center": [20, 13], "major": [26, 13], "minor_radius": 3}));
        run(&mut s, "sketch.finish", json!({}));
        let sketch = s.doc.features.first().unwrap().id;
        for (profile, body) in [(plate_or_slot(&s, sketch, true), "Plate"), (plate_or_slot(&s, sketch, false), "Slot")] {
            run(&mut s, "solid.extrude", json!({"sketch": sketch, "profiles": [profile], "distance": 5, "operation": "new", "body_name": body}));
        }
        let wall = json!({"sketch": sketch, "thin": true, "curves": slot, "thickness": 1, "distance": 5, "operation": "new", "body_name": "Wall"});
        run(&mut s, "solid.extrude", wall);
        (s, sketch, slot)
    };
    let volumes = |s: &Session, what: &str| {
        for r in &s.model.results {
            assert!(r.error.is_none() && r.warning.is_none(), "{what}: {:?} {:?}", r.error, r.warning);
        }
        ["Plate", "Slot", "Wall"].map(|name| {
            let state = s.model.state();
            let body = state.body(name).unwrap_or_else(|| panic!("{what}: no {name}"));
            solidcraft_kernel::measure(&body.body).unwrap().volume
        })
    };
    let same = |a: [f64; 3], b: [f64; 3], what: &str| assert!(a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-2), "{what}: {a:?} != {b:?}");
    let expected = |ends: f64| {
        let slot = 5.0 * (400.0 + 25.0 * ends);
        [5.0 * (80.0 * 40.0 - std::f64::consts::PI * 18.0) - slot, slot]
    };
    for (from, to) in [("g1", "g2"), ("g2", "g1")] {
        let (mut s, sketch, slot) = build(from);
        let (was, wanted) = (volumes(&s, from), volumes(&build(to).0, to));
        let [plate, own] = expected(if to == "g2" { curvature_ends_add() } else { std::f64::consts::PI });
        assert!((wanted[0] - plate).abs() < 1e-2 && (wanted[1] - own).abs() < 1e-2, "{to}: {wanted:?} is not {plate}, {own}");
        run(&mut s, "sketch.slot.edit", json!({"sketch": sketch, "curves": slot[0], "continuity": to}));
        same(volumes(&s, &format!("{from} to {to}")), wanted, to);
        run(&mut s, "sketch.slot.edit", json!({"sketch": sketch, "curves": slot[1], "continuity": from}));
        same(volumes(&s, &format!("{from} to {to} and back")), was, from);
    }
}

/// Where another curve crosses a slot just where its round end starts, the regions there are others
/// with lead-ins. A feature made from one of two that only the sides of the same curves tell apart
/// says it cannot find it, never takes another one, and has it back with the ends it was picked at.
#[test]
fn a_region_that_goes_with_a_slots_round_end_is_missed_not_mistaken() {
    let mut s = new_sketch();
    let slot = curves(&run(&mut s, "sketch.slot.center_to_center", json!({"p0": [0, 0], "p1": [40, 0], "width": 10})));
    run(&mut s, "sketch.circle.center", json!({"center": [40, 5], "radius": 3}));
    run(&mut s, "sketch.finish", json!({}));
    let sketch = s.doc.features.first().unwrap().id;
    let areas: Vec<f64> = s.model.state().sketch(sketch).unwrap().profiles.iter().map(|p| p.area).collect();
    let lens = areas.iter().enumerate().min_by(|a, b| a.1.total_cmp(b.1)).unwrap().0;
    let made = run(&mut s, "solid.extrude", json!({"sketch": sketch, "profiles": [lens], "distance": 5, "operation": "new"}));
    let feature = made["feature"].as_u64().unwrap();
    let error = |s: &Session| s.model.results.iter().find(|r| r.id == feature).unwrap().error.clone();
    assert_eq!(error(&s), None);
    run(&mut s, "sketch.slot.edit", json!({"sketch": sketch, "curves": slot[0], "continuity": "g2"}));
    let missed = error(&s).unwrap().to_string();
    assert!(missed.contains("profile") && missed.contains(&slot[1]), "{missed}");
    assert!(s.model.state().bodies.is_empty());
    run(&mut s, "sketch.slot.edit", json!({"sketch": sketch, "curves": slot[0], "continuity": "g1"}));
    assert_eq!(error(&s), None);
    let volume = solidcraft_kernel::measure(&s.model.state().bodies.first().unwrap().body).unwrap().volume;
    assert!((volume - 5.0 * areas[lens]).abs() < 1e-6, "{volume}");
}

/// The index of the profile that is the plate round the slot, or of the slot in it.
fn plate_or_slot(s: &Session, sketch: u64, plate: bool) -> usize {
    let state = s.model.state();
    let profiles = &state.sketch(sketch).unwrap().profiles;
    profiles.iter().position(|p| p.area > 1000.0 && plate || !plate && p.area > 400.0 && p.area < 1000.0).unwrap()
}

/// A mirrored slot changes with its source, whichever is named, and both stay where they are: about
/// their centres, or between the outer ends of an Overall Slot.
#[test]
fn a_mirrored_slot_changes_with_its_source() {
    mirrored_slots_change("sketch.slot.center_to_center", json!({"p0": [20, 0], "p1": [60, 0], "width": 10}), |_| [20.0, 60.0]);
    mirrored_slots_change("sketch.slot.overall", json!({"p0": [15, 0], "p1": [65, 0], "width": 10}), |arc| [15.0 + arc, 65.0 - arc]);
}

/// `centres`: where the centres of the slot's round ends are along it, by the radius of their arcs.
fn mirrored_slots_change(command: &str, size: Value, centres: fn(f64) -> [f64; 2]) {
    let mut s = new_sketch();
    let slot = curves(&run(&mut s, command, size));
    let axis = curves(&run(&mut s, "sketch.line", json!({"points": [[0, -20], [0, 20]], "construction": true})))[0].clone();
    let copy = curves(&run(&mut s, "sketch.mirror", json!({"entities": slot, "line": axis})));
    let dof = sk_dof(&s);
    let (tangent, curvature) = ((std::f64::consts::PI, 5.0), (curvature_ends_add(), 5.0 * curvature_end()[0]));
    for (named, continuity, (ends, arc)) in [(&slot, "g2", curvature), (&copy, "g1", tangent), (&copy, "g2", curvature)] {
        let reply = run(&mut s, "sketch.slot.edit", json!({"curves": [named[1]], "continuity": continuity}));
        assert_eq!((&reply["sketch"]["dof"], &reply["released"]), (&json!(dof), &Value::Null), "{reply}");
        let [from, to] = centres(arc);
        let expected = 2.0 * ((to - from) * 10.0 + 25.0 * ends);
        assert!((area(&s) - expected).abs() < 1e-4, "{command} {continuity}: {} != {expected}", area(&s));
        let (lo, hi) = sk(&s).bounds().unwrap();
        assert!((hi.x - to - arc).abs() < 1e-6 && (lo.x + hi.x).abs() < 1e-6 && (lo.y + hi.y).abs() < 1e-6, "{command} {continuity}: {lo:?} {hi:?}");
    }
}

/// What cannot change says why and leaves the sketch as it was.
#[test]
fn changing_a_placed_slot_says_what_stops_it() {
    let mut s = new_sketch();
    let slot = curves(&run(&mut s, "sketch.slot.center_to_center", json!({"p0": [0, 0], "p1": [8, 0], "width": 10})));
    let long = curves(&run(&mut s, "sketch.slot.center_to_center", json!({"p0": [0, 30], "p1": [40, 30], "width": 10})));
    let line = curves(&run(&mut s, "sketch.line", json!({"points": [[0, 60], [10, 60]]})))[0].clone();
    run(&mut s, "sketch.pattern.rectangular", json!({"entities": long, "dir": [0, 1], "count": 2, "spacing": 60}));
    let before = s.doc.to_json();
    // Of 8 between the centres, the usual lead-ins need 2 x 1.138894 x 5 = 11.38894.
    for (p, says) in [
        (json!({"curves": [], "continuity": "g2"}), "curves"),
        (json!({"curves": ["nope"], "continuity": "g2"}), "unknown curve `nope`"),
        (json!({"curves": [line], "continuity": "g2"}), "is not part of a straight slot"),
        (json!({"curves": [slot[0]]}), "say what to change"),
        (json!({"curves": [slot[0]], "continuity": "g3"}), "g1 (tangent) or g2 (curvature)"),
        (json!({"curves": [slot[0]], "lead_in": 0.5}), "has tangent ends"),
        (json!({"curves": [slot[0]], "continuity": "g1", "lead_in": 0.5}), "`lead_in` is for curvature-continuous ends"),
        (json!({"curves": [slot[0]], "continuity": "g2", "lead_in": 9}), "between 0.2 and 3"),
        (json!({"curves": [slot[0]], "continuity": "g2"}), "11.38894 mm"),
        (json!({"curves": [slot[0]], "continuity": "g2"}), "`lead_in` 0.73 or less"),
        (json!({"curves": [slot[0]], "continuity": "g2", "lead_in": 0.74}), "too short"),
        (json!({"curves": [long[0]], "continuity": "g2"}), "a pattern or an offset"),
    ] {
        let e = s.execute("sketch.slot.edit", &p).unwrap_err().to_string();
        assert!(e.contains(says), "{p}: {e}");
        assert_eq!(s.doc.to_json(), before, "{p}");
    }
    // The lead-in it names does fit.
    run(&mut s, "sketch.slot.edit", json!({"curves": [slot[0]], "continuity": "g2", "lead_in": 0.73}));
    assert!(solved(&s));
}

#[test]
fn filleting_a_side_keeps_its_original_midpoint() {
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-20, 0], "p1": [20, 30]}));
    run(&mut s, "sketch.constraint.midpoint", json!({"point": "origin", "line": "l1"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": 40}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": 30}));
    for point in ["p1", "p2"] {
        let f = run(&mut s, "sketch.fillet", json!({"point": point, "radius": 3}));
        assert_eq!(f["sketch"]["solved"], true, "{f}");
        assert_eq!(f["sketch"]["dof"], 0, "{f}");
        let (lo, hi) = sk(&s).bounds().unwrap();
        assert!((lo.x + 20.0).abs() < 1e-6 && (hi.x - 20.0).abs() < 1e-6, "{lo:?} {hi:?}");
    }
}

/// The spout of a basin: a vertical riser and a horizontal top, the top's length dimensioned
/// to the corner and the corner's height dimensioned from the origin. Filleting the corner used
/// to drop the height and leave the length on the shortened straight part, so the top came out
/// a fillet radius too long. The corner now stays as a virtual sharp corner (a point
/// on both lines' extensions) and the dimensions measure to it.
#[test]
fn a_fillet_keeps_the_dimensions_of_its_corner_on_a_virtual_sharp() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, 100], [-80, 100]], "ids": ["riser", "top"]}));
    run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": "riser", "mode": "vertical"}));
    run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": "top", "mode": "horizontal"}));
    let height = run(&mut s, "sketch.dimension", json!({"entities": ["origin", "riser.end"], "type": "vertical", "value": 100}));
    let height = height["param"].as_str().unwrap().to_string();
    let len = run(&mut s, "sketch.dimension", json!({"entities": ["top"], "value": 80}));
    let len = len["param"].as_str().unwrap().to_string();
    let (height_ids, len_ids) = (driven_by(&s, &height), driven_by(&s, &len));
    let f = run(&mut s, "sketch.fillet", json!({"point": "riser.end", "radius": 20}));
    assert!(solved(&s), "{f}");
    // Both dimensions are kept (same ids) and reported as moved to the virtual corner.
    assert_eq!(driven_by(&s, &height), height_ids);
    assert_eq!(driven_by(&s, &len), len_ids);
    let corner = f["virtual_corners"][0].as_str().unwrap_or_default().to_string();
    assert!(!corner.is_empty(), "{f}");
    let moved: Vec<String> = f["moved_to_virtual_corner"].as_array().unwrap().iter().filter_map(|v| v.as_str().map(str::to_string)).collect();
    for id in height_ids.iter().chain(&len_ids) {
        assert!(moved.contains(id), "{id}: {f}");
    }
    // The virtual corner sits where the corner was, and the part keeps its size.
    let k = sk(&s);
    let vc = k.point(k.point_index(&corner).unwrap()).unwrap();
    assert!(vc.dist(cad_values::Vec2::new(0.0, 100.0)) < 1e-6, "{vc:?}");
    let top_end = k.point(k.resolve_point("top.end").unwrap()).unwrap();
    assert!(top_end.dist(cad_values::Vec2::new(-80.0, 100.0)) < 1e-6, "{top_end:?}");
    let (lo, hi) = k.bounds().unwrap();
    assert!((hi.x - lo.x - 80.0).abs() < 1e-6 && (hi.y - lo.y - 100.0).abs() < 1e-6, "{lo:?} {hi:?}");
    // It is drawn with extension lines from both lines' ends to it.
    let vcs = k.virtual_corners();
    assert_eq!(vcs.len(), 1, "{vcs:?}");
    assert_eq!(vcs[0].1.len(), 2, "{vcs:?}");
    assert!(vcs[0].1.iter().all(|(a, b)| a.dist(vc) < 1e-9 && (b.dist(vc) - 20.0).abs() < 1e-6), "{vcs:?}");
    // The dimensions still drive the part, measured to the virtual corner.
    run(&mut s, "parameters.change", json!({"name": len, "expression": "90 mm"}));
    run(&mut s, "parameters.change", json!({"name": height, "expression": "120 mm"}));
    assert!(solved(&s));
    let (lo, hi) = sk(&s).bounds().unwrap();
    assert!((hi.x - lo.x - 90.0).abs() < 1e-6 && (hi.y - lo.y - 120.0).abs() < 1e-6, "{lo:?} {hi:?}");
    // It is kept in the design file, and undo and redo take it away and bring it back.
    let id = s.active_sketch.unwrap();
    let doc = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    assert_eq!(doc.sketch(id).unwrap(), s.doc.sketch(id).unwrap());
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert!(sk(&s).point_index(&corner).is_none());
    run(&mut s, "edit.redo", json!({}));
    assert!(sk(&s).point_index(&corner).is_some());
    // A fillet without anything measuring to its corner leaves no virtual corner behind.
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[10, 10], [10, 100], [-80, 100]], "ids": ["riser", "top"]}));
    let n = sk(&s).points.len();
    let f = run(&mut s, "sketch.fillet", json!({"point": "riser.end", "radius": 20}));
    assert_eq!(f["virtual_corners"], json!([]), "{f}");
    // Corner gone, two tangent points and the arc's centre added.
    assert_eq!(sk(&s).points.len(), n + 2);
}

/// Lines meeting almost straight or almost folded back: a fillet or chamfer with dimensions on
/// the corner either works or refuses with an error, never a panic.
#[test]
fn a_fillet_of_a_nearly_straight_or_folded_corner_with_dimensions_does_not_panic() {
    for (x, y) in [(100.0, 0.05), (100.0, -0.05), (100.0, 1e-9), (-100.0, 0.05), (-100.0, 1e-9)] {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [100, 0], [100.0 + x, y]], "ids": ["a", "b"]}));
        run(&mut s, "sketch.dimension", json!({"entities": ["a"], "value": 100}));
        for r in [0.01, 1.0, 50.0] {
            let _ = s.execute("sketch.fillet", &json!({"point": "a.end", "radius": r}));
            let _ = s.execute("sketch.chamfer.equal_distance", &json!({"point": "a.end", "distance": r}));
        }
        assert!(sk(&s).points.iter().all(|p| p.pos.is_finite()));
    }
}

/// Two lines that share no end are brought to where they meet before the corner is rounded or
/// cut (#6912, #7759, #7985). A line that stops short is extended, and one that runs past the
/// other is cut there, losing its shorter piece; the far ends stay. Parallel lines, an end held
/// by other geometry and a dimensioned length are refused, and change nothing.
#[test]
fn a_fillet_or_chamfer_brings_two_separate_lines_to_where_they_meet() {
    use solidcraft_sketch::CurveKind;
    let lines = |s: &mut Session, a: [[f64; 2]; 2], b: [[f64; 2]; 2]| {
        let la = curves(&run(s, "sketch.line", json!({"points": a, "connect": false})))[0].clone();
        let lb = curves(&run(s, "sketch.line", json!({"points": b, "connect": false})))[0].clone();
        (la, lb)
    };
    let ends = |s: &Session, id: &str| {
        let k = sk(s);
        let CurveKind::Line { a, b } = k.curves[k.curve_index(id).unwrap()].kind else { panic!("{id} is a line") };
        (k.point(a).unwrap(), k.point(b).unwrap())
    };
    let near = |q: Vec2, x: f64, y: f64| q.dist(Vec2::new(x, y)) < 1e-6;
    // Stopping short of each other (a gap), and crossing with a short piece past the corner.
    for (a, b) in [([[0.0, 0.0], [10.0, 0.0]], [[20.0, 5.0], [20.0, 20.0]]), ([[0.0, 0.0], [24.0, 0.0]], [[20.0, -4.0], [20.0, 20.0]])] {
        let mut s = new_sketch();
        let (la, lb) = lines(&mut s, a, b);
        let r = run(&mut s, "sketch.fillet", json!({"a": la, "b": lb, "radius": 3}));
        assert!(solved(&s), "{r}");
        let k = sk(&s);
        let arc = k.curve_index(&curves(&r)[0]).unwrap();
        let CurveKind::Arc { c, .. } = k.curves[arc].kind else { panic!("an arc") };
        assert!(near(k.point(c).unwrap(), 17.0, 3.0), "{:?}", k.point(c));
        let ((a0, a1), (b0, b1)) = (ends(&s, &la), ends(&s, &lb));
        assert!(near(a0, 0.0, 0.0) && near(a1, 17.0, 0.0), "{la}: {a0:?} {a1:?}");
        assert!(near(b0, 20.0, 3.0) && near(b1, 20.0, 20.0), "{lb}: {b0:?} {b1:?}");
        assert_eq!(k.curves.len(), 3, "the two lines and the arc, nothing left past the corner");
        assert!(k.points.iter().all(|q| !near(q.pos, 24.0, 0.0) && !near(q.pos, 20.0, -4.0) && !near(q.pos, 20.0, 0.0)), "{:?}", k.points);
    }
    // A chamfer the same way.
    let mut s = new_sketch();
    let (la, lb) = lines(&mut s, [[0.0, 0.0], [10.0, 0.0]], [[20.0, 5.0], [20.0, 20.0]]);
    run(&mut s, "sketch.chamfer.equal_distance", json!({"a": la, "b": lb, "distance": 4}));
    assert!(solved(&s));
    let ((_, a1), (b0, _)) = (ends(&s, &la), ends(&s, &lb));
    assert!(near(a1, 16.0, 0.0) && near(b0, 20.0, 4.0), "{a1:?} {b0:?}");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(sk(&s).curves.len(), 2, "undo brings back the two separate lines");

    // Refused: an end joined to a third line, a dimensioned length. (Two parallel lines are
    // joined by a half circle instead, #16238: see `a_fillet_of_two_parallel_lines_is_a_half_circle`.)
    let mut s = new_sketch();
    let (la, lb) = lines(&mut s, [[0.0, 20.0], [10.0, 20.0]], [[20.0, 25.0], [20.0, 40.0]]);
    run(&mut s, "sketch.line", json!({"points": [format!("{la}.end"), [10, 30]], "connect": false}));
    let (da, db) = lines(&mut s, [[0.0, 50.0], [10.0, 50.0]], [[20.0, 55.0], [20.0, 70.0]]);
    run(&mut s, "sketch.dimension", json!({"entities": [da], "value": 10}));
    let before = sk(&s);
    for (a, b, why) in [(&la, &lb, "held by other geometry"), (&da, &db, "length is held")] {
        let e = s.execute("sketch.fillet", &json!({"a": a, "b": b, "radius": 2})).unwrap_err().to_string();
        assert!(e.contains(why), "{a}, {b}: {e}");
    }
    assert_eq!(sk(&s), before, "refusals change nothing");
}

/// #24878: two offset lines that do not meet are brought together and rounded. Each offset is
/// released into a line held parallel to its source at the offset's distance, and that distance
/// sits on one end of the line. When that end is the one that has to move to the corner, the
/// fillet refused it as "held by other geometry", although sliding an end along a line parallel
/// to the source keeps its distance. Lines of the issue: a vertical and a horizontal construction
/// line crossing at the origin, offset by 10 mm (horizontal) and 30 mm (vertical).
#[test]
fn a_fillet_brings_two_offset_lines_that_do_not_meet_to_their_corner() {
    let mut s = new_sketch();
    let l1 = curves(&run(&mut s, "sketch.line", json!({"points": [[0, 30], [0, -30]], "connect": false})))[0].clone();
    let l2 = curves(&run(&mut s, "sketch.line", json!({"points": [[-50, 0], [50, 0]], "connect": false})))[0].clone();
    run(&mut s, "sketch.construction", json!({"curves": [l1, l2], "value": true}));
    let off =
        |s: &mut Session, c: &str, side: [f64; 2]| curves(&run(s, "sketch.offset", json!({"curves": [c], "distance": 10, "side": side})))[0].clone();
    let up = off(&mut s, &l2, [0.0, 5.0]);
    let _down = off(&mut s, &l2, [0.0, -5.0]);
    let left = curves(&run(&mut s, "sketch.offset", json!({"curves": [l1], "distance": 30, "side": [-5, 0]})))[0].clone();
    let _right = curves(&run(&mut s, "sketch.offset", json!({"curves": [l1], "distance": 30, "side": [5, 0]})))[0].clone();
    let line_at = |s: &Session, id: &str| {
        let k = sk(s);
        let CurveKind::Line { a, b } = k.curves[k.curve_index(id).unwrap()].kind else { panic!("{id} is a line") };
        (k.point(a).unwrap(), k.point(b).unwrap())
    };
    let (u0, u1) = line_at(&s, &up);
    let (v0, v1) = line_at(&s, &left);
    assert!((u0.y - 10.0).abs() < 1e-9 && (u1.y - 10.0).abs() < 1e-9, "{up} is the line y = 10: {u0:?} {u1:?}");
    assert!((v0.x + 30.0).abs() < 1e-9 && (v1.x + 30.0).abs() < 1e-9, "{left} is the line x = -30: {v0:?} {v1:?}");

    let r = run(&mut s, "sketch.fillet", json!({"a": up, "b": left, "radius": 3}));
    assert!(solved(&s), "{r}");
    let k = sk(&s);
    let arc = k.curve_index(&curves(&r)[0]).unwrap();
    let CurveKind::Arc { c, .. } = k.curves[arc].kind else { panic!("an arc") };
    assert!((k.radius(arc).unwrap() - 3.0).abs() < 1e-7);
    // The corner is at (-30, 10); the two lines keep their far ends, (50, 10) and (-30, -30), so
    // the round's centre lies 3 mm inside the corner, at (-27, 7).
    assert!(k.point(c).unwrap().dist(Vec2::new(-27.0, 7.0)) < 1e-6, "{:?}", k.point(c));
    // Both lines still stand at their offset distance from their sources.
    let (u0, u1) = line_at(&s, &up);
    let (v0, v1) = line_at(&s, &left);
    assert!((u0.y - 10.0).abs() < 1e-7 && (u1.y - 10.0).abs() < 1e-7, "{up}: {u0:?} {u1:?}");
    assert!((v0.x + 30.0).abs() < 1e-7 && (v1.x + 30.0).abs() < 1e-7, "{left}: {v0:?} {v1:?}");
    // One undo step brings the two separate offset lines back.
    run(&mut s, "edit.undo", json!({}));
    let (u0, u1) = line_at(&s, &up);
    assert!(u0.dist(Vec2::new(-50.0, 10.0)) < 1e-6 || u1.dist(Vec2::new(-50.0, 10.0)) < 1e-6, "undo: {u0:?} {u1:?}");
}

/// #34795: a square stands on a plate whose top edge runs past the square's corner on both sides.
/// A solved sketch leaves the square's corner a few millionths of a millimetre off the plate's
/// top edge (the solver accepts such a residual, and profiles count the end as touching), and
/// Sketch Fillet refused the corner as if the two lines did not meet: "doesn't reach the other
/// line, and its end that would move there is held by other geometry". It refused the same way
/// after Break split the plate's edge at the corner. The corner is rounded, the plate's edge is
/// split there and its far piece is kept.
#[test]
fn a_fillet_rounds_a_corner_standing_a_hair_off_an_edge_that_runs_past_it() {
    let off = 5e-6;
    let side = |r: &Value, k: &str| r["sides"][k].as_str().unwrap().to_string();
    for broken in [false, true] {
        let mut s = new_sketch();
        let sq = run(&mut s, "sketch.rectangle.center", json!({"center": [0, 0], "corner": [17, 17]}));
        let plate = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-45, -21], "p1": [35, -17.0 - off]}));
        let (left, top) = (side(&sq, "left"), side(&plate, "top"));
        if broken {
            run(&mut s, "sketch.break", json!({"curve": top, "points": [[-17.0, -17.0 - off]]}));
        }
        let r = s.execute("sketch.fillet", &json!({"a": top, "b": left, "end": "start", "radius": 2}));
        let r = r.unwrap_or_else(|e| panic!("broken {broken}: {e}"));
        assert!(solved(&s), "broken {broken}: {r}");
        let k = sk(&s);
        let arc = k.curve_index(&curves(&r)[0]).unwrap();
        let CurveKind::Arc { c, .. } = k.curves[arc].kind else { panic!("an arc") };
        assert!((k.radius(arc).unwrap() - 2.0).abs() < 1e-7, "broken {broken}");
        assert!(k.point(c).unwrap().dist(Vec2::new(-15.0, -15.0)) < 1e-4, "broken {broken}: centre {:?}", k.point(c));
        // The plate's edge still reaches its far corner (-45, -17): its piece past the corner is kept.
        let reaches = k.curves.iter().any(|cv| {
            matches!(cv.kind, CurveKind::Line { a, b } if [a, b].iter().any(|&e| k.point(e).is_some_and(|q| q.dist(Vec2::new(-45.0, -17.0)) < 1e-4))
                && [a, b].iter().any(|&e| k.point(e).is_some_and(|q| q.dist(Vec2::new(-17.0, -17.0)) < 1e-4)))
        });
        assert!(reaches, "broken {broken}: the plate's edge from the corner to (-45, -17) is kept");
    }
    // An end exactly on a line, 5e-6 mm from the line's held end (the origin): still a T-junction
    // split there, as before, though that end lies within `END_TOL` of the origin.
    let mut s = new_sketch();
    let line = |s: &mut Session, pts: Value| curves(&run(s, "sketch.line", json!({"points": pts, "connect": false, "infer": false})))[0].clone();
    let bar = line(&mut s, json!(["origin", [10, 0]]));
    let stem = line(&mut s, json!([[5e-6, 0], [5e-6, 10]]));
    let r = run(&mut s, "sketch.fillet", json!({"a": bar, "b": stem, "end": "end", "radius": 0.1}));
    assert!(solved(&s), "{r}");
}

/// Two parallel lines are joined by a half circle at the chosen end, tangent to both, and each
/// line is cut back to its ends (#16238). Lines that lie on each other, or that do not overlap,
/// are refused, and an ordinary corner fillet is as before.
#[test]
fn a_fillet_of_two_parallel_lines_is_a_half_circle() {
    use solidcraft_sketch::{ConstraintKind, Shape};
    use std::f64::consts::PI;
    let line = |s: &mut Session, a: [f64; 2], b: [f64; 2]| {
        curves(&run(s, "sketch.line", json!({"points": [a, b], "infer": false, "connect": false})))[0].clone()
    };
    let ends = |s: &Session, id: &str| {
        let k = sk(s);
        let CurveKind::Line { a, b } = k.curves[k.curve_index(id).unwrap()].kind else { panic!("a line") };
        (k.point(a).unwrap(), k.point(b).unwrap())
    };
    let at = |p: cad_values::Vec2, x: f64, y: f64| (p.x - x).abs() < 1e-6 && (p.y - y).abs() < 1e-6;
    // Ten apart, the second line starting 5 in: the start end joins where both exist, at x = 5.
    for (end, cx, bulge) in [("start", 5.0, -1.0), ("end", 20.0, 1.0)] {
        let mut s = new_sketch();
        let la = line(&mut s, [0.0, 0.0], [25.0, 0.0]);
        let lb = line(&mut s, [5.0, 10.0], [20.0, 10.0]);
        let r = run(&mut s, "sketch.fillet", json!({"a": la, "b": lb, "radius": 2, "end": end}));
        assert!(solved(&s), "{end}: {r}");
        let k = sk(&s);
        assert_eq!(k.curves.len(), 3, "{end}: two lines and the arc");
        let arc = k.curve_index(&curves(&r)[0]).unwrap();
        let CurveKind::Arc { c, a, b } = k.curves[arc].kind else { panic!("an arc") };
        let centre = k.point(c).unwrap();
        assert!(at(centre, cx, 5.0), "{end}: {centre:?}");
        for q in [a, b] {
            assert!((k.point(q).unwrap().dist(centre) - 5.0).abs() < 1e-6, "{end}: radius 5");
        }
        // The arc's middle lies on the outer side.
        let Some(Shape::Round { start, sweep, .. }) = k.shape(arc) else { panic!("a round") };
        assert!((sweep.abs() - PI).abs() < 1e-6, "{end}: a half circle, sweep {sweep}");
        let mid = start + sweep * 0.5;
        assert!((mid.det_cos() * bulge - 1.0).abs() < 1e-6, "{end}: bulges to {bulge}");
        let (a0, a1) = ends(&s, &la);
        let (b0, b1) = ends(&s, &lb);
        if end == "start" {
            assert!(at(a0, 5.0, 0.0) && at(a1, 25.0, 0.0) && at(b0, 5.0, 10.0) && at(b1, 20.0, 10.0), "{a0:?} {a1:?} {b0:?} {b1:?}");
        } else {
            assert!(at(a0, 0.0, 0.0) && at(a1, 20.0, 0.0) && at(b0, 5.0, 10.0) && at(b1, 20.0, 10.0), "{a0:?} {a1:?} {b0:?} {b1:?}");
        }
        let tangents = k.constraints.iter().filter(|c| matches!(c.kind, ConstraintKind::Tangent { .. })).count();
        assert_eq!(tangents, 2, "{end}: tangent to both lines");
    }
    // Lines lying on each other, lines that do not overlap, a bad `end`: refused, nothing changed.
    let mut s = new_sketch();
    let la = line(&mut s, [0.0, 0.0], [10.0, 0.0]);
    let on = line(&mut s, [20.0, 0.0], [30.0, 0.0]);
    let apart = line(&mut s, [20.0, 10.0], [30.0, 10.0]);
    let side = line(&mut s, [2.0, 10.0], [8.0, 10.0]);
    let before = sk(&s);
    for (b, end, why) in [(&on, "start", "parallel"), (&apart, "start", "do not overlap"), (&side, "bogus", "`end` must be")] {
        let e = s.execute("sketch.fillet", &json!({"a": la, "b": b, "radius": 2, "end": end})).unwrap_err().to_string();
        assert!(e.contains(why), "{b} {end}: {e}");
    }
    assert_eq!(sk(&s), before, "refusals change nothing");
    // An ordinary corner is rounded as before (the `end` key does not matter).
    let mut s = new_sketch();
    let la = line(&mut s, [0.0, 0.0], [10.0, 0.0]);
    let lb = line(&mut s, [20.0, 5.0], [20.0, 20.0]);
    let r = run(&mut s, "sketch.fillet", json!({"a": la, "b": lb, "radius": 3}));
    assert!(solved(&s) && sk(&s).curves.len() == 3 && curves(&r).len() == 1, "{r}");
}

// ---------------------------------------------------------------------------------------------
// Corners with a conic or a control point spline as a side (#9178)

/// Distance from `q` to the nearest of the exact pieces `segs`.
fn dist_to(segs: &[cad_values::Seg2], q: Vec2) -> f64 {
    segs.iter().map(|s| s.point_at(s.closest_param(q)).dist(q)).fold(f64::INFINITY, f64::min)
}

/// The unit tangent of curve `ci` where it starts or ends at point `p`, in its direction of
/// travel.
fn end_tangent(k: &solidcraft_sketch::Sketch, ci: usize, p: usize) -> Vec2 {
    let segs = k.exact_pieces(ci);
    let (a, _) = k.curves[ci].kind.ends().unwrap();
    let d = if a == p { segs.first().unwrap().derivative(0.0) } else { segs.last().unwrap().derivative(1.0) };
    d.normalized().unwrap()
}

/// The sketch's degrees of freedom.
fn dof(s: &Session) -> usize {
    s.model.state().sketch(s.active_sketch.unwrap()).unwrap().report.dof
}

/// The checks every round of such a corner passes: the arc has radius `r`, each side keeps its id
/// and ends where the arc does, tangent to it, and the whole kept side lies on the side's original
/// curve (`before`), so the side was cut back and not reshaped. The sketch solves.
fn check_round(s: &Session, before: &solidcraft_sketch::Sketch, arc_id: &str, sides: [&str; 2], r: f64) {
    assert!(solved(s), "the sketch solves after the round");
    let k = sk(s);
    let arc = k.curve_index(arc_id).unwrap();
    let solidcraft_sketch::CurveKind::Arc { c, a, b } = k.curves[arc].kind else { panic!("{arc_id} is an arc") };
    let centre = k.point(c).unwrap();
    for end in [a, b] {
        let q = k.point(end).unwrap();
        assert!((q.dist(centre) - r).abs() < 1e-9, "radius at {q:?}: {}", q.dist(centre));
    }
    for id in sides {
        let ci = k.curve_index(id).unwrap_or_else(|| panic!("`{id}` keeps its id"));
        let (s0, s1) = k.curves[ci].kind.ends().unwrap();
        let shared = [s0, s1].into_iter().find(|p| *p == a || *p == b).unwrap_or_else(|| panic!("`{id}` ends where the arc does"));
        let (u, v) = (end_tangent(&k, ci, shared), end_tangent(&k, arc, shared));
        assert!(u.cross(v).abs() < 1e-7, "`{id}` is tangent to the arc: {u:?} vs {v:?}");
        let orig = before.exact_pieces(before.curve_index(id).unwrap());
        for piece in k.exact_pieces(ci) {
            for i in 0..=16 {
                let q = piece.point_at(i as f64 / 16.0);
                let d = dist_to(&orig, q);
                assert!(d < 1e-9, "{q:?} on `{id}` is off its original curve by {d}");
            }
        }
    }
}

/// A line up to (0, 0) and a quarter circle of radius 10 about (0, 10) from there to (10, 10):
/// drawn as an arc, and as the conic that is exactly that arc (its apex where the end tangents
/// meet, weight cos(45°), `rho` = w / (1 + w)). The round of radius 2 lies outside the circle,
/// 12 from (0, 10) and 2 from the line: centre (2, 10 − √140), the tangent point on the line
/// straight left of it, and the one on the circle 10 from (0, 10) towards the centre. Both
/// rounds give that arc. The conic's kept part is still that circle, so its `rho` is
/// w / (1 + w) again, with w the cosine of half its sweep.
#[test]
fn a_conic_that_is_a_circular_arc_fillets_like_the_arc() {
    let w = std::f64::consts::FRAC_PI_4.det_cos();
    let rho = w / (1.0 + w);
    let want_c = Vec2::new(2.0, 10.0 - 140f64.sqrt());
    let want_line = Vec2::new(0.0, want_c.y);
    let want_round = Vec2::new(0.0, 10.0) + (want_c - Vec2::new(0.0, 10.0)) * (10.0 / 12.0);
    let mut got = Vec::new();
    for conic in [false, true] {
        let mut s = new_sketch();
        let l = curves(&run(&mut s, "sketch.line", json!({"points": [[0, -20], [0, 0]], "connect": false})))[0].clone();
        let c = if conic {
            curves(&run(&mut s, "sketch.conic", json!({"start": format!("{l}.end"), "apex": [10, 0], "end": [10, 10], "rho": rho})))[0].clone()
        } else {
            let h = 10.0 * std::f64::consts::FRAC_1_SQRT_2;
            curves(&run(&mut s, "sketch.arc.three_point", json!({"start": format!("{l}.end"), "end": [10, 10], "through": [h, 10.0 - h]})))[0].clone()
        };
        let before = sk(&s);
        let f = run(&mut s, "sketch.fillet", json!({"point": format!("{l}.end"), "radius": 2}));
        let arc = curves(&f)[0].clone();
        check_round(&s, &before, &arc, [&l, &c], 2.0);
        let k = sk(&s);
        let solidcraft_sketch::CurveKind::Arc { c: ci, a, b } = k.curves[k.curve_index(&arc).unwrap()].kind else { panic!("an arc") };
        let (centre, pa, pb) = (k.point(ci).unwrap(), k.point(a).unwrap(), k.point(b).unwrap());
        let (on_line, on_round) = if pa.x.abs() < pb.x.abs() { (pa, pb) } else { (pb, pa) };
        assert!(centre.dist(want_c) < 1e-9, "conic {conic}: centre {centre:?}");
        assert!(on_line.dist(want_line) < 1e-9, "conic {conic}: {on_line:?}");
        assert!(on_round.dist(want_round) < 1e-9, "conic {conic}: {on_round:?}");
        got.push((centre, on_line, on_round));
        if conic {
            let solidcraft_sketch::CurveKind::Conic { rho: kept, .. } = k.curves[k.curve_index(&c).unwrap()].kind else {
                panic!("`{c}` stays a conic")
            };
            let (to_end, to_cut) = (Vec2::new(10.0, 0.0), on_round - Vec2::new(0.0, 10.0));
            let half = 0.5 * to_end.cross(to_cut).det_atan2(to_end.dot(to_cut)).abs();
            let w = half.det_cos();
            assert!((kept - w / (1.0 + w)).abs() < 1e-12, "rho {kept} for a sweep of {}°", 2.0 * half.to_degrees());
        }
    }
    let (arc, conic) = (got[0], got[1]);
    assert!(arc.0.dist(conic.0) < 1e-9 && arc.1.dist(conic.1) < 1e-9 && arc.2.dist(conic.2) < 1e-9, "{arc:?} vs {conic:?}");
}

/// A drawing whose tip is two quadratic Béziers meeting at a right angle, imported as two conics.
const CURVED_TIP_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 30" width="20mm" height="30mm"><path d="M0,0 L20,0 L20,10 Q20,20 10,30 Q0,20 0,10 Z"/></svg>"#;

/// The tip of an imported drawing, where two conics meet, is rounded: an arc tangent to both,
/// each conic cut back exactly, keeping its id, one closed profile, and the sketch's degrees of
/// freedom as they were (the corner point gives way to the arc's two ends and centre, which the
/// tangencies and the radius hold).
#[test]
fn a_fillet_rounds_a_corner_of_two_conics() {
    let mut s = new_sketch();
    run(&mut s, "sketch.insert_svg", json!({"text": CURVED_TIP_SVG}));
    let before = sk(&s);
    let dof_before = dof(&s);
    assert!(matches!(before.curves[before.curve_index("n1").unwrap()].kind, solidcraft_sketch::CurveKind::Conic { .. }));
    let n = before.curves.len();
    let f = run(&mut s, "sketch.fillet", json!({"point": "n1.end", "radius": 1}));
    let arc = curves(&f)[0].clone();
    check_round(&s, &before, &arc, ["n1", "n2"], 1.0);
    let k = sk(&s);
    assert_eq!(k.curves.len(), n + 1, "the two conics and the arc, nothing else");
    assert_eq!(s.model.state().sketch(s.active_sketch.unwrap()).unwrap().profiles.len(), 1, "one closed profile");
    assert_eq!(f["virtual_corners"], json!([]), "{f}");
    assert_eq!(dof(&s), dof_before, "the fillet leaves the degrees of freedom as they were");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(sk(&s), before, "undo brings the sharp tip back");
}

/// A line meeting a conic at a real corner (the conic's apex off the line), a line meeting a
/// control point spline at its start, and a control point spline ending where a line starts: each
/// corner rounds and the side is cut back exactly. The conic leaves the degrees of freedom as they
/// were. The spline keeps its id, its degree and its far end. The control points away from the cut
/// keep their ids and places, and the degrees of freedom change by two for each control point the
/// spline gains or loses.
#[test]
fn a_fillet_rounds_a_corner_of_a_line_with_a_conic_or_a_control_spline() {
    let mut s = new_sketch();
    let l = curves(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "connect": false})))[0].clone();
    let c = curves(&run(&mut s, "sketch.conic", json!({"start": format!("{l}.end"), "apex": [20, 5], "end": [20, 10], "rho": 0.5})))[0].clone();
    let (before, dof_before) = (sk(&s), dof(&s));
    let f = run(&mut s, "sketch.fillet", json!({"point": format!("{l}.end"), "radius": 1}));
    check_round(&s, &before, &curves(&f)[0], [&l, &c], 1.0);
    let k = sk(&s);
    let end = k.point(k.resolve_point(&format!("{l}.end")).unwrap()).unwrap();
    assert!(end.x < 10.0 - 1e-6 && end.y.abs() < 1e-12, "the line is cut back along itself: {end:?}");
    assert_eq!(dof(&s), dof_before, "a conic side leaves the degrees of freedom as they were");

    for at_start in [true, false] {
        let mut s = new_sketch();
        let l = curves(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "connect": false})))[0].clone();
        let (corner, points) = if at_start {
            (format!("{l}.end"), json!([format!("{l}.end"), [15, 5], [20, 4], [25, 10], [30, 6]]))
        } else {
            (format!("{l}.start"), json!([[-30, 6], [-25, 10], [-20, 4], [-15, 5], format!("{l}.start")]))
        };
        let sp = curves(&run(&mut s, "sketch.spline.control_point", json!({"points": points})))[0].clone();
        let (before, dof_before) = (sk(&s), dof(&s));
        let bi = before.curve_index(&sp).unwrap();
        let solidcraft_sketch::CurveKind::Spline { pts: old, .. } = before.curves[bi].kind.clone() else { panic!("a spline") };
        // The two control points at the far end, by id.
        let far_ids: Vec<String> = if at_start { old[3..].iter() } else { old[..2].iter() }.map(|p| before.points[*p].id.clone()).collect();
        let f = run(&mut s, "sketch.fillet", json!({"point": corner, "radius": 1}));
        check_round(&s, &before, &curves(&f)[0], [&l, &sp], 1.0);
        let k = sk(&s);
        let si = k.curve_index(&sp).unwrap();
        let solidcraft_sketch::CurveKind::Spline { pts, control, periodic, degree, .. } = &k.curves[si].kind else { panic!("`{sp}` stays a spline") };
        assert!(*control && !*periodic && *degree == 3, "{:?}", k.curves[si].kind);
        for id in &far_ids {
            let p = k.point_index(id).unwrap_or_else(|| panic!("`{id}` stays"));
            assert!(pts.contains(&p), "`{id}` is still a control point of `{sp}`");
            assert_eq!(k.points[p].pos, before.points[before.point_index(id).unwrap()].pos, "`{id}` stays where it was");
        }
        let gained = pts.len() as isize - old.len() as isize;
        assert_eq!(dof(&s) as isize - dof_before as isize, 2 * gained, "at_start {at_start}: {} control points from {}", pts.len(), old.len());
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(sk(&s), before);
    }
}

/// A drawing whose side runs into a cubic Bézier at a right angle: the import makes the cubic a
/// control point spline, and the corner rounds.
#[test]
fn a_fillet_rounds_the_corner_of_an_imported_cubic() {
    let svg =
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 20" width="20mm" height="20mm"><path d="M0,0 L20,0 C20,10 10,20 0,20 Z"/></svg>"#;
    let mut s = new_sketch();
    run(&mut s, "sketch.insert_svg", json!({"text": svg}));
    let before = sk(&s);
    let cubic = before.curves.iter().find(|c| matches!(c.kind, solidcraft_sketch::CurveKind::Spline { .. })).expect("a spline").clone();
    assert!(matches!(cubic.kind, solidcraft_sketch::CurveKind::Spline { control: true, .. }), "{:?}", cubic.kind);
    let (a, _) = cubic.kind.ends().unwrap();
    let line = before.curves.iter().find(|c| matches!(c.kind, solidcraft_sketch::CurveKind::Line { .. }) && c.kind.uses(a)).unwrap().id.clone();
    let f = run(&mut s, "sketch.fillet", json!({"point": before.points[a].id, "radius": 1}));
    check_round(&s, &before, &curves(&f)[0], [&line, &cubic.id], 1.0);
}

/// An arc meeting a conic, given as `a` and `b`, and a conic between two lines whose two corners
/// are rounded together (`points`), each with its own arc tangent to the conic.
#[test]
fn a_fillet_rounds_an_arc_and_conic_corner_and_both_corners_of_one_conic() {
    let mut s = new_sketch();
    let arc = curves(&run(&mut s, "sketch.arc.three_point", json!({"start": [-10, 5], "end": [0, 5], "through": [-5, 1]})))[0].clone();
    let c = curves(&run(&mut s, "sketch.conic", json!({"start": format!("{arc}.end"), "apex": [10, 10], "end": [10, 15], "rho": 0.4})))[0].clone();
    let before = sk(&s);
    let f = run(&mut s, "sketch.fillet", json!({"a": arc, "b": c, "radius": 1}));
    check_round(&s, &before, &curves(&f)[0], [&arc, &c], 1.0);

    // Cutting back the arc would shorten a separate line held equal to it.
    run(&mut s, "edit.undo", json!({}));
    let line = curves(&run(&mut s, "sketch.line", json!({"points": [[0, 25], [14, 25]], "infer": false})))[0].clone();
    run(&mut s, "sketch.constraint.equal", json!({"a": arc, "b": line}));
    let before = sk(&s);
    let e = s.execute("sketch.fillet", &json!({"a": arc, "b": c, "radius": 1})).unwrap_err().to_string();
    assert!(e.contains("measures how far"), "{e}");
    assert_eq!(sk(&s), before);

    let mut s = new_sketch();
    let a = curves(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "connect": false})))[0].clone();
    let c = curves(&run(&mut s, "sketch.conic", json!({"start": format!("{a}.end"), "apex": [20, 5], "end": [20, 10], "rho": 0.5})))[0].clone();
    let b = curves(&run(&mut s, "sketch.line", json!({"points": [format!("{c}.end"), [30, 15]], "connect": false})))[0].clone();
    let before = sk(&s);
    let f = run(&mut s, "sketch.fillet", json!({"points": [format!("{a}.end"), format!("{c}.end")], "radius": 1}));
    let arcs = curves(&f);
    assert_eq!(arcs.len(), 2, "{f}");
    check_round(&s, &before, &arcs[0], [&a, &c], 1.0);
    check_round(&s, &before, &arcs[1], [&c, &b], 1.0);
}

/// Where a line runs on along a conic's end tangent there is no corner: the drawing's side meets
/// its first conic that way, as does a line towards a conic's apex. Both are refused as smooth.
#[test]
fn a_fillet_where_a_line_runs_on_smoothly_into_a_conic_is_refused() {
    let mut s = new_sketch();
    run(&mut s, "sketch.insert_svg", json!({"text": CURVED_TIP_SVG}));
    let before = sk(&s);
    let e = s.execute("sketch.fillet", &json!({"point": "l2.end", "radius": 1})).unwrap_err().to_string();
    assert!(e.contains("smoothly"), "{e}");
    assert_eq!(sk(&s), before);
    let mut s = new_sketch();
    let l = curves(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "connect": false})))[0].clone();
    run(&mut s, "sketch.conic", json!({"start": format!("{l}.end"), "apex": [20, 0], "end": [20, 10], "rho": 0.5}));
    let before = sk(&s);
    let e = s.execute("sketch.fillet", &json!({"point": format!("{l}.end"), "radius": 1})).unwrap_err().to_string();
    assert!(e.contains("smoothly"), "{e}");
    assert_eq!(sk(&s), before);
}

/// A chamfer cuts a corner with an arc, a conic or a spline side as a fillet rounds it: each side
/// is cut back exactly, in place, to its point at the chamfer distance from the corner (straight
/// distance), and a line joins the two cut ends. A spline side stays one spline, its kept part on
/// the spline as drawn; a conic stays a conic, an arc an arc on its circle; the corner goes. Two distances go to the sides in
/// the order the corner names them.
#[test]
fn a_chamfer_cuts_a_corner_with_a_curved_side_exactly() {
    let on = |q: Vec2, segs: &[solidcraft_kernel::api::record::Seg2]| {
        segs.iter().map(|g| g.point_at(g.closest_param(q)).dist(q)).fold(f64::INFINITY, f64::min)
    };
    // (how the curved side is drawn, its kind once cut, chamfer command and distances)
    let fit = |s: &mut Session| {
        curves(&run(s, "sketch.spline.fit_point", json!({"points": [[0, 0], [10, 5], [20, -3], [30, 4], [40, 0]], "connect": false})))[0].clone()
    };
    let control = |s: &mut Session| {
        curves(&run(s, "sketch.spline.control_point", json!({"points": [[0, 0], [10, 5], [20, -3], [30, 4], [40, 0]], "connect": false})))[0].clone()
    };
    let conic = |s: &mut Session| curves(&run(s, "sketch.conic", json!({"start": [0, 0], "apex": [20, 10], "end": [40, 0], "rho": 0.5})))[0].clone();
    // Drawn counter-clockwise (bulging down), so its end is at (40, 0) as the others' are.
    let arc = |s: &mut Session| curves(&run(s, "sketch.arc.three_point", json!({"start": [0, 0], "end": [40, 0], "through": [20, -10]})))[0].clone();
    let cases: [(&str, fn(&mut Session) -> String, (f64, f64)); 6] = [
        ("fit", fit, (3.0, 3.0)),
        ("control", control, (2.0, 2.0)),
        ("conic", conic, (3.0, 2.0)),
        ("fit two", fit, (4.0, 1.5)),
        ("arc", arc, (3.0, 3.0)),
        ("arc two", arc, (2.5, 4.0)),
    ];
    for (name, draw, (da, db)) in cases {
        let mut s = new_sketch();
        let curve = draw(&mut s);
        let l = curves(&run(&mut s, "sketch.line", json!({"points": [format!("{curve}.end"), [40, 30]], "connect": false})))[0].clone();
        let before = sk(&s);
        let ci = before.curve_index(&curve).unwrap();
        let drawn = before.exact_segs(ci).unwrap_or_else(|| before.exact_pieces(ci));
        let corner = before.point(before.curves[ci].kind.ends().unwrap().1).unwrap();
        let out = if da == db {
            run(&mut s, "sketch.chamfer.equal_distance", json!({"a": curve, "b": l, "distance": da}))
        } else {
            run(&mut s, "sketch.chamfer.two_distance", json!({"a": curve, "b": l, "distance": da, "distance2": db}))
        };
        let after = sk(&s);
        let made = curves(&out);
        assert_eq!(made.len(), 1, "{name}: {out}");
        let line = after.curve_index(&made[0]).unwrap();
        let CurveKind::Line { a, b } = after.curves[line].kind else { panic!("{name}: the chamfer is a line: {out}") };
        let (ta, tb) = (after.point(a).unwrap(), after.point(b).unwrap());
        assert!((ta.dist(corner) - da).abs() < 1e-9, "{name}: the curved side is cut {} from the corner, not {da}", ta.dist(corner));
        assert!((tb.dist(corner) - db).abs() < 1e-9, "{name}: the line is cut {} from the corner, not {db}", tb.dist(corner));
        let si = after.curve_index(&curve).unwrap();
        let kept = after.exact_segs(si).unwrap_or_else(|| after.exact_pieces(si));
        for g in &kept {
            for k in 0..=40 {
                let q = g.point_at(k as f64 / 40.0);
                assert!(on(q, &drawn) < 1e-9, "{name}: the rest of the side moved off it by {} at {q:?}", on(q, &drawn));
            }
        }
        assert!(on(ta, &kept) < 1e-9, "{name}: the chamfer starts where the side now ends");
        let kind = |c: &CurveKind| std::mem::discriminant(c);
        let was = &before.curves[ci].kind;
        let now = &after.curves[si].kind;
        assert!(kind(was) == kind(now), "{name}: the side keeps its kind: {was:?} -> {now:?}");
        assert!(after.points.iter().all(|p| p.pos.dist(corner) > 1e-6), "{name}: the corner goes");
        assert_eq!(after.curves.len(), before.curves.len() + 1, "{name}: one line is added, nothing else");
        assert!(solved(&s), "{name}");
    }
}

/// Two arcs meeting at a corner are chamfered as an arc and a line are: both stay arcs on their
/// own circles, cut back to the chamfer distance from the corner, and a line joins them. An arc
/// whose length is dimensioned is refused, with nothing changed: the chamfer would shorten what
/// the dimension measures.
#[test]
fn a_chamfer_cuts_a_corner_of_two_arcs_and_keeps_arc_dimensions_whole() {
    let mut s = new_sketch();
    // Away from the origin: a corner on it is held there, and could not go.
    let a1 = curves(&run(&mut s, "sketch.arc.three_point", json!({"start": [90, 0], "end": [100, 0], "through": [95, -5]})))[0].clone();
    let a2 = curves(&run(&mut s, "sketch.arc.three_point", json!({"start": format!("{a1}.end"), "end": [110, 0], "through": [105, 2]})))[0].clone();
    let before = sk(&s);
    let circle = |k: &solidcraft_sketch::Sketch, id: &str| {
        let CurveKind::Arc { c, a, .. } = k.curves[k.curve_index(id).unwrap()].kind else { panic!("{id} is an arc") };
        (k.point(c).unwrap(), k.point(c).unwrap().dist(k.point(a).unwrap()))
    };
    let corner = Vec2::new(100.0, 0.0);
    let out = run(&mut s, "sketch.chamfer.two_distance", json!({"a": a1, "b": a2, "distance": 2, "distance2": 3}));
    let after = sk(&s);
    let line = after.curve_index(&curves(&out)[0]).unwrap();
    let CurveKind::Line { a, b } = after.curves[line].kind else { panic!("the chamfer is a line: {out}") };
    let (ta, tb) = (after.point(a).unwrap(), after.point(b).unwrap());
    assert!((ta.dist(corner) - 2.0).abs() < 1e-9 && (tb.dist(corner) - 3.0).abs() < 1e-9, "{ta:?} {tb:?}");
    for (id, end) in [(&a1, ta), (&a2, tb)] {
        let ((c0, r0), (c1, r1)) = (circle(&before, id), circle(&after, id));
        assert!(c0.dist(c1) < 1e-9 && (r0 - r1).abs() < 1e-9, "{id} stays on its circle");
        assert!((c1.dist(end) - r1).abs() < 1e-9, "{id}: the chamfer starts on its circle");
    }
    assert!(after.points.iter().all(|p| p.pos.dist(corner) > 1e-6), "the corner goes");
    assert!(solved(&s));
    let mut s = new_sketch();
    let l = curves(&run(&mut s, "sketch.line", json!({"points": [[0, 20], [0, 10]]})))[0].clone();
    let a = curves(&run(&mut s, "sketch.arc.three_point", json!({"start": format!("{l}.end"), "end": [10, 0], "through": [7.0710678, 7.0710678]})))
        [0]
    .clone();
    let r = run(&mut s, "sketch.dimension", json!({"entities": [a.clone(), format!("{a}.end")], "value": std::f64::consts::FRAC_PI_2 * 10.0}));
    assert_eq!(r["type"], "ArcLengthDimension", "{r}");
    let before = sk(&s);
    let e = s.execute("sketch.chamfer.equal_distance", &json!({"a": l, "b": a, "distance": 2})).unwrap_err().to_string();
    assert!(e.contains("measures how far"), "{e}");
    assert_eq!(sk(&s), before);
}

/// A fit point spline side is rounded like a control point spline: it becomes the control point
/// spline it is, exactly, and is cut back at the tangent point. What is left of it lies on the
/// spline as drawn, the arc is tangent to both sides, and the fit points it keeps stay where they
/// were.
#[test]
fn a_fit_point_spline_side_is_rounded_exactly() {
    let mut s = new_sketch();
    let sp = curves(&run(&mut s, "sketch.spline.fit_point", json!({"points": [[0, 0], [10, 5], [20, -3], [30, 4], [40, 0]], "connect": false})))[0]
        .clone();
    let l = curves(&run(&mut s, "sketch.line", json!({"points": [format!("{sp}.end"), [40, 30]], "connect": false})))[0].clone();
    let before = sk(&s);
    let ci = before.curve_index(&sp).unwrap();
    let drawn = before.exact_segs(ci).unwrap();
    let solidcraft_sketch::CurveKind::Spline { pts, .. } = &before.curves[ci].kind else { panic!("a fit point spline") };
    let fit: Vec<Vec2> = pts.iter().map(|p| before.point(*p).unwrap()).collect();
    let out = run(&mut s, "sketch.fillet", json!({"a": sp, "b": l, "radius": 3}));
    let after = sk(&s);
    let arc = after.curve_index(curves(&out)[0].as_str()).unwrap();
    let solidcraft_sketch::CurveKind::Arc { c, a, b } = after.curves[arc].kind else { panic!("{out}") };
    let (centre, ta, tb) = (after.point(c).unwrap(), after.point(a).unwrap(), after.point(b).unwrap());
    assert!((centre.dist(ta) - 3.0).abs() < 1e-7 && (centre.dist(tb) - 3.0).abs() < 1e-7, "{out}");
    let si = after.curve_index(&sp).unwrap();
    assert!(matches!(after.curves[si].kind, solidcraft_sketch::CurveKind::Spline { control: true, .. }), "{:?}", after.curves[si].kind);
    let kept = after.exact_segs(si).unwrap();
    let on = |q: Vec2, segs: &[solidcraft_kernel::api::record::Seg2]| {
        segs.iter().map(|g| g.point_at(g.closest_param(q)).dist(q)).fold(f64::INFINITY, f64::min)
    };
    for g in &kept {
        for k in 0..=40 {
            let q = g.point_at(k as f64 / 40.0);
            assert!(on(q, &drawn) < 1e-9, "the rest of the spline moved off it by {} at {q:?}", on(q, &drawn));
        }
    }
    // The fit points short of the round are still points of the kept spline, on it.
    for q in &fit[..fit.len() - 1] {
        assert!(on(*q, &kept) < 1e-9, "fit point {q:?} is off the kept spline");
    }
    // The arc meets the spline and the line where it leaves them, tangent to both.
    assert!(on(ta, &kept) < 1e-7 || on(tb, &kept) < 1e-7, "{out}");
}

/// What a round with a conic or spline side refuses, each with a message naming the cause, and
/// changing nothing: a radius too large, a chamfer by a distance and an angle there, a side of a kind fillets do not take
/// (an ellipse, a closed spline through the corner), a fit point spline with tangent handles, a corner that would have to stay as a virtual sharp corner (a dimension measures to
/// it, or a construction line or curve ends there too, which is never taken as a side), a point
/// held on the cut conic, a conic whose apex point is held, a spline control point that the cut
/// moves and that another curve holds, and a spline that starts and ends at the corner.
#[test]
fn rounds_with_a_conic_or_spline_side_refuse_with_the_cause_named() {
    let line_conic = || {
        let mut s = new_sketch();
        let l = curves(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "connect": false})))[0].clone();
        let c = curves(&run(&mut s, "sketch.conic", json!({"start": format!("{l}.end"), "apex": [20, 5], "end": [20, 10], "rho": 0.5})))[0].clone();
        (s, l, c)
    };
    let refused = |s: &mut Session, cmd: &str, p: Value, why: &str| {
        let before = sk(s);
        let e = match s.execute(cmd, &p) {
            Ok(v) => panic!("{cmd} {p} is not refused: {v}"),
            Err(e) => e.to_string(),
        };
        assert!(e.contains(why), "{cmd} {p}: {e}");
        assert_eq!(sk(s), before, "{cmd} {p} changes nothing");
    };
    let (mut s, l, c) = line_conic();
    refused(&mut s, "sketch.fillet", json!({"point": format!("{l}.end"), "radius": 50}), "does not fit");
    refused(
        &mut s,
        "sketch.chamfer.distance_angle",
        json!({"point": format!("{l}.end"), "distance": 1, "angle": 45}),
        "not supported yet: a chamfer by a distance and an angle",
    );
    let e = curves(&run(&mut s, "sketch.ellipse", json!({"center": [50, 50], "major": [70, 50], "minor_radius": 8})))[0].clone();
    refused(
        &mut s,
        "sketch.fillet",
        json!({"a": l, "b": e, "radius": 1}),
        &format!("fillets work on lines, arcs, conics and open splines: `{e}` is an ellipse"),
    );
    let arc = curves(&run(&mut s, "sketch.arc.three_point", json!({"start": [40, 0], "end": [50, 10], "through": [47, 3]})))[0].clone();
    refused(&mut s, "sketch.fillet", json!({"a": arc, "b": e, "radius": 1}), &format!("`{e}` is an ellipse"));
    refused(&mut s, "sketch.fillet", json!({"a": arc, "b": c, "radius": 1}), "the curves must share a corner point");
    let mut s = new_sketch();
    let l = curves(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "connect": false})))[0].clone();
    let closed =
        curves(&run(&mut s, "sketch.spline.fit_point", json!({"points": [format!("{l}.end"), [5, -5], [0, -8]], "periodic": true})))[0].clone();
    refused(&mut s, "sketch.fillet", json!({"point": format!("{l}.end"), "radius": 1}), &format!("`{closed}` is a closed spline"));
    // A fit point spline with tangent handles (their lines end at the corner too).
    let mut s = new_sketch();
    let l = curves(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "connect": false})))[0].clone();
    let sp = curves(&run(&mut s, "sketch.spline.fit_point", json!({"points": [format!("{l}.end"), [15, 5], [20, 4], [25, 10]]})))[0].clone();
    run(&mut s, "sketch.spline.handles", json!({"curve": sp}));
    refused(&mut s, "sketch.fillet", json!({"point": format!("{l}.end"), "radius": 1}), &format!("`{sp}` has tangent handles"));
    // A dimension to the corner.
    let (mut s, l, _) = line_conic();
    run(&mut s, "sketch.dimension", json!({"entities": ["origin", format!("{l}.end")], "type": "horizontal", "value": 10}));
    refused(&mut s, "sketch.fillet", json!({"point": format!("{l}.end"), "radius": 1}), "virtual sharp corner");
    // A construction line or curve ending at the corner too: the line and the conic are the
    // sides, and the corner has to stay for the construction curve.
    for guide in ["sketch.line", "sketch.conic"] {
        let (mut s, l, _) = line_conic();
        let p = if guide == "sketch.line" {
            json!({"points": [format!("{l}.end"), [10, -5]], "connect": false})
        } else {
            json!({"start": format!("{l}.end"), "apex": [10, -5], "end": [5, -8], "rho": 0.5})
        };
        let g = curves(&run(&mut s, guide, p))[0].clone();
        run(&mut s, "sketch.construction", json!({"curves": [g], "value": true}));
        refused(
            &mut s,
            "sketch.fillet",
            json!({"point": format!("{l}.end"), "radius": 1}),
            &format!("virtual sharp corner, and this one would have to: `{g}` uses it too"),
        );
    }
    // A point held on the conic, which the cut shortens.
    let (mut s, l, c) = line_conic();
    let pin = curves(&run(&mut s, "sketch.line", json!({"points": [[19, 4], [25, 0]], "connect": false})))[0].clone();
    run(&mut s, "sketch.constraint.coincident", json!({"a": format!("{pin}.start"), "b": c}));
    let k = {
        let k = sk(&s);
        let ci = k.curve_index(&c).unwrap();
        k.constraints
            .iter()
            .find(|x| matches!(x.kind, solidcraft_sketch::ConstraintKind::PointOnCurve { c, .. } if c == ci))
            .expect("a point on the conic")
            .id
            .clone()
    };
    refused(&mut s, "sketch.fillet", json!({"point": format!("{l}.end"), "radius": 1}), &format!("`{k}` holds something on `{c}`"));
    // The conic's apex point held by another curve.
    let (mut s, l, c) = line_conic();
    run(&mut s, "sketch.line", json!({"points": [format!("{c}.apex"), [30, 30]], "connect": false}));
    refused(&mut s, "sketch.fillet", json!({"point": format!("{l}.end"), "radius": 1}), "apex");
    // A control point that the cut moves, held by another curve.
    let mut s = new_sketch();
    let l = curves(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "connect": false})))[0].clone();
    let h = curves(&run(&mut s, "sketch.line", json!({"points": [[15, 5], [15, 20]], "connect": false})))[0].clone();
    let sp = curves(&run(
        &mut s,
        "sketch.spline.control_point",
        json!({"points": [format!("{l}.end"), format!("{h}.start"), [20, 4], [25, 10], [30, 6]]}),
    ))[0]
        .clone();
    refused(&mut s, "sketch.fillet", json!({"point": format!("{l}.end"), "radius": 1}), &format!("`{sp}`'s control point"));
    // A spline that starts and ends at the corner.
    let mut s = new_sketch();
    let l = curves(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "connect": false})))[0].clone();
    let sp = curves(&run(&mut s, "sketch.spline.control_point", json!({"points": [format!("{l}.end"), [15, 5], [20, -5], format!("{l}.end")]})))[0]
        .clone();
    refused(&mut s, "sketch.fillet", json!({"a": l, "b": sp, "radius": 1}), &format!("`{sp}` starts and ends at the corner"));
}

#[test]
fn a_freeform_corner_keeps_what_its_line_side_and_its_partner_point_hold() {
    let line_conic = |s: &mut Session| {
        let l = curves(&run(s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "connect": false})))[0].clone();
        let c = curves(&run(s, "sketch.conic", json!({"start": format!("{l}.end"), "apex": [20, 5], "end": [20, 10], "rho": 0.5})))[0].clone();
        (l, c)
    };
    // An equal length on the line side would measure the shortened line.
    let mut s = new_sketch();
    let (l, _) = line_conic(&mut s);
    let other = curves(&run(&mut s, "sketch.line", json!({"points": [[0, 20], [10, 20]], "connect": false})))[0].clone();
    run(&mut s, "sketch.constraint.equal", json!({"a": l, "b": other}));
    let before = sk(&s);
    let e = s.execute("sketch.fillet", &json!({"point": format!("{l}.end"), "radius": 1})).unwrap_err().to_string();
    assert!(e.contains(&format!("measures the length or midpoint of `{l}`")), "{e}");
    assert_eq!(sk(&s), before);
    // A rational spline whose weights differ: its conic pieces run on their own parameter.
    let mut s = new_sketch();
    let l = curves(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "connect": false})))[0].clone();
    let sp = curves(&run(&mut s, "sketch.spline.control_point", json!({"points": [format!("{l}.end"), [15, 5], [20, 10]]})))[0].clone();
    let mut k = sk(&s);
    let ci = k.curve_index(&sp).unwrap();
    if let Some(solidcraft_sketch::CurveKind::Spline { degree, nurbs, .. }) = k.curves.get_mut(ci).map(|c| &mut c.kind) {
        *degree = 2;
        *nurbs = Some(solidcraft_sketch::Nurbs { knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], weights: vec![1.0, 2.0, 3.0] });
    }
    let e = crate::cmd::sketch_corner_freeform::round_freeform_corner(&mut k, &json!({"point": format!("{l}.end")}), 1.0, "sketch.fillet")
        .unwrap_err()
        .to_string();
    assert!(e.contains(&format!("`{sp}`, a rational spline whose weights differ")), "{e}");
    // A corner drawn as two points held coincident is welded only where the partner has no place
    // of its own: a fixed partner keeps its point.
    let mut s = new_sketch();
    let l = curves(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "connect": false})))[0].clone();
    let c =
        curves(&run(&mut s, "sketch.conic", json!({"start": [10, 0], "apex": [20, 5], "end": [20, 10], "rho": 0.5, "connect": false})))[0].clone();
    let mut k = sk(&s);
    let end = k.resolve_point(&format!("{l}.end")).unwrap();
    let partner = k.resolve_point(&format!("{c}.start")).unwrap();
    let id = k.points[partner].id.clone();
    k.points[partner].fixed = true;
    k.add_constraint(solidcraft_sketch::ConstraintKind::Coincident { p: end, q: partner }, None).unwrap();
    super::weld_corner(&mut k, &json!({"a": l, "b": c}));
    let kept = k.point_index(&id).expect("the fixed partner stays");
    assert!(k.points[kept].fixed);
    assert_ne!(k.resolve_point(&format!("{l}.end")), k.resolve_point(&format!("{c}.start")));
}

/// A 3D sketch with drawing off the plane turned on.
fn new_sketch_3d() -> Session {
    let mut s = new_sketch();
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    s
}

/// The fit points of drawn 3D curve `id`.
fn fit(s: &Session, id: &str) -> Vec<cad_values::Vec3> {
    sk(s).wires.iter().find(|w| w.id == id).unwrap_or_else(|| panic!("no 3D curve {id}")).fit.clone()
}

/// The exact arc of drawn 3D curve `id`.
fn arc3(s: &Session, id: &str) -> solidcraft_sketch::WireArc {
    sk(s).wires.iter().find(|w| w.id == id).and_then(|w| w.arc).unwrap_or_else(|| panic!("{id} is not a 3D arc"))
}

fn wires_solved(s: &Session) -> bool {
    s.model.state().sketch(s.active_sketch.unwrap()).unwrap().report.wires_ok()
}

fn near3(a: cad_values::Vec3, b: [f64; 3]) -> bool {
    a.dist(cad_values::Vec3::new(b[0], b[1], b[2])) < 1e-6
}

/// #21319: Fillet on two drawn 3D lines that share an end point, for a tube bend. A line from
/// (0,0,0) to (100,0,0) and one on to (100,0,80), rounded with radius 20: each line loses
/// 20 / tan(45°) = 20 mm, and the arc is the quarter circle about (80,0,20). The path is then
/// 80 + 10π + 60 = 171.416 mm long, and a pipe of 8 mm diameter with a 1 mm wall along it has
/// π(4² − 3²) × 171.416 = 3769.63 mm³. One undo takes the fillet back.
#[test]
fn a_fillet_rounds_the_corner_of_two_3d_lines_with_a_tangent_arc() {
    use std::f64::consts::PI;
    let mut s = new_sketch_3d();
    let c = curves(&run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 0], [100, 0, 0], [100, 0, 80]]})));
    let before = s.doc.to_json();
    let r = run(&mut s, "sketch.fillet", json!({"a": c[0], "b": c[1], "radius": 20}));
    let arc = curves(&r)[0].clone();
    assert_eq!(curves(&r).len(), 1);
    assert!(wires_solved(&s), "{r}");
    assert!(near3(fit(&s, &c[0])[0], [0.0, 0.0, 0.0]) && near3(fit(&s, &c[0])[1], [80.0, 0.0, 0.0]), "{:?}", fit(&s, &c[0]));
    assert!(near3(fit(&s, &c[1])[0], [100.0, 0.0, 20.0]) && near3(fit(&s, &c[1])[1], [100.0, 0.0, 80.0]), "{:?}", fit(&s, &c[1]));
    let a = arc3(&s, &arc);
    assert!(near3(a.center, [80.0, 0.0, 20.0]) && (a.radius - 20.0).abs() < 1e-9, "{a:?}");
    assert!((solidcraft_sketch::arc_sweep(&a) - PI / 2.0).abs() < 1e-9, "{}", solidcraft_sketch::arc_sweep(&a));
    assert!(near3(a.start, [80.0, 0.0, 0.0]) && near3(a.end, [100.0, 0.0, 20.0]), "{a:?}");
    // Tangent to each line, and a radius dimension with a parameter of its own.
    let k = sk(&s);
    let tangents =
        k.wire_constraints.iter().filter(|x| matches!(&x.kind, solidcraft_sketch::WireConstraintKind::Tangent { arc: on, .. } if *on == arc));
    assert_eq!(tangents.count(), 2, "{:?}", k.wire_constraints);
    let param = r["param"].as_str().expect("a radius parameter").to_string();
    let radius = k.wire_constraints.iter().find(|x| matches!(&x.kind, solidcraft_sketch::WireConstraintKind::Radius { arc: on, .. } if *on == arc));
    assert_eq!(radius.and_then(|x| x.param.clone()), Some(param), "{:?}", k.wire_constraints);
    // The lines no longer meet at the corner: their joint is gone.
    assert!(
        !k.wire_constraints.iter().any(|x| matches!(x.kind, solidcraft_sketch::WireConstraintKind::Coincident { .. })),
        "{:?}",
        k.wire_constraints
    );
    // One undo takes the whole fillet back, and one redo brings it again.
    let after = s.doc.to_json();
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc.to_json(), after);
    // The pipe along the bent path.
    run(&mut s, "sketch.finish", json!({}));
    let sketch = s.doc.features.last().unwrap().id;
    run(&mut s, "solid.pipe", json!({"path_sketch": sketch, "path": [c[0], arc, c[1]], "diameter": 8, "wall": 1}));
    let world = s.world_state().unwrap();
    let volume = solidcraft_kernel::measure(&world.bodies.last().unwrap().body).unwrap().volume;
    let expected = 7.0 * PI * (80.0 + 10.0 * PI + 60.0);
    assert!((volume - expected).abs() < 0.5, "{volume} against {expected}");
}

/// #21319: the corner need not lie on the sketch plane, nor be square. Lines from (0,0,0) to
/// (60,0,0) and on to (90,40,30) meet at θ with cos θ = −30 / √3400. Radius 10 takes
/// d = 10 / tan(θ/2) off each line; the arc lies in the plane of the two lines, its centre
/// 10 / sin(θ/2) from the corner along the bisector, and its ends square to the lines.
#[test]
fn a_fillet_on_3d_lines_lies_in_the_plane_of_the_two_lines() {
    use cad_values::Vec3;
    let mut s = new_sketch_3d();
    let c = curves(&run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 0], [60, 0, 0], [90, 40, 30]]})));
    let r = run(&mut s, "sketch.fillet", json!({"a": c[1], "b": c[0], "radius": 10}));
    assert!(wires_solved(&s), "{r}");
    let corner = Vec3::new(60.0, 0.0, 0.0);
    let (u, v) = (Vec3::new(-1.0, 0.0, 0.0), Vec3::new(30.0, 40.0, 30.0) * (1.0 / 3400f64.sqrt()));
    let half = 0.5 * (-30.0 / 3400f64.sqrt()).det_acos();
    let d = 10.0 / half.det_tan();
    let (ta, tb) = (corner + u * d, corner + v * d);
    assert!(fit(&s, &c[0])[1].dist(ta) < 1e-6 && fit(&s, &c[1])[0].dist(tb) < 1e-6, "{:?} {:?}", fit(&s, &c[0]), fit(&s, &c[1]));
    let a = arc3(&s, &curves(&r)[0]);
    let bisector = (u + v).normalized().unwrap();
    assert!(a.center.dist(corner + bisector * (10.0 / half.det_sin())) < 1e-6, "{a:?}");
    assert!((a.radius - 10.0).abs() < 1e-9, "{a:?}");
    assert!(a.normal.cross(u.cross(v).normalized().unwrap()).len() < 1e-9, "the arc's plane is the lines' plane: {a:?}");
    // The arc starts on the first line named (`c[1]`) and ends on the second, square to each.
    assert!(a.start.dist(tb) < 1e-6 && a.end.dist(ta) < 1e-6, "{a:?}");
    assert!((a.start - a.center).dot(v).abs() < 1e-6 && (a.end - a.center).dot(u).abs() < 1e-6, "{a:?}");
    // The arc turns by the angle the path turns: π − θ.
    assert!((solidcraft_sketch::arc_sweep(&a) - (std::f64::consts::PI - 2.0 * half)).abs() < 1e-9, "{}", solidcraft_sketch::arc_sweep(&a));
}

/// #21319: the radius stays editable. A path placed by fixed points keeps its sharp corner as a
/// 3D point on both lines, which takes the corner's Fix; changing the radius parameter to 30 then
/// moves the tangent points to 30 mm from the corner, and the far ends stay.
#[test]
fn a_3d_fillet_radius_can_be_edited_and_a_fixed_corner_stays_as_a_point() {
    let mut s = new_sketch_3d();
    let c = curves(&run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 0], [100, 0, 0], [100, 0, 80]]})));
    run(
        &mut s,
        "sketch.constraint.fix",
        json!({"entities": [format!("{}.start", c[0]), format!("{}.end", c[0]), format!("{}.end", c[1])], "fixed": true}),
    );
    let r = run(&mut s, "sketch.fillet", json!({"a": c[0], "b": c[1], "radius": 20}));
    assert!(wires_solved(&s), "{r}");
    let corner = r["virtual_corners"][0].as_str().expect("the corner is kept").to_string();
    assert!(near3(fit(&s, &corner)[0], [100.0, 0.0, 0.0]));
    assert_eq!(r["moved_to_virtual_corner"].as_array().map(Vec::len), Some(1), "{r}");
    let k = sk(&s);
    let fixed = |wire: &str, index: usize| {
        k.wire_constraints
            .iter()
            .any(|x| matches!(&x.kind, solidcraft_sketch::WireConstraintKind::Fix { p, .. } if p.wire == wire && p.index == index))
    };
    assert!(fixed(&corner, 0) && !fixed(&c[0], 1), "the Fix moved to the corner point: {:?}", k.wire_constraints);
    run(&mut s, "parameters.change", json!({"name": r["param"], "expression": "30 mm"}));
    assert!(wires_solved(&s));
    assert!(near3(fit(&s, &c[0])[0], [0.0, 0.0, 0.0]) && near3(fit(&s, &c[0])[1], [70.0, 0.0, 0.0]), "{:?}", fit(&s, &c[0]));
    assert!(near3(fit(&s, &c[1])[0], [100.0, 0.0, 30.0]) && near3(fit(&s, &c[1])[1], [100.0, 0.0, 80.0]), "{:?}", fit(&s, &c[1]));
    let a = arc3(&s, &curves(&r)[0]);
    assert!(near3(a.center, [70.0, 0.0, 30.0]) && (a.radius - 30.0).abs() < 1e-6, "{a:?}");
}

/// #21319: several 3D corners in one call share one radius, as planar corners do: the first arc
/// carries the dimension and the others are equal to it.
#[test]
fn a_fillet_rounds_several_3d_corners_with_one_radius() {
    let mut s = new_sketch_3d();
    let c = curves(&run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 0], [100, 0, 0], [100, 0, 80], [100, 60, 80]]})));
    // The length of the middle line holds both corners.
    run(&mut s, "sketch.dimension", json!({"entities": [c[1]], "value": 80}));
    let r = run(&mut s, "sketch.fillet", json!({"points": [{"a": c[0], "b": c[1]}, {"a": c[1], "b": c[2]}], "radius": 15}));
    assert!(wires_solved(&s), "{r}");
    // It now measures between the two kept corner points, and the reply names it once.
    let length = sk(&s)
        .wire_constraints
        .iter()
        .find(|x| matches!(x.kind, solidcraft_sketch::WireConstraintKind::Distance { .. }))
        .map(|x| x.id.clone())
        .expect("the length dimension is kept");
    assert_eq!(r["moved_to_virtual_corner"], json!([length]), "{r}");
    assert_eq!(r["virtual_corners"].as_array().map(Vec::len), Some(2), "{r}");
    let arcs = curves(&r);
    assert_eq!(arcs.len(), 2);
    assert!(near3(arc3(&s, &arcs[0]).center, [85.0, 0.0, 15.0]) && near3(arc3(&s, &arcs[1]).center, [100.0, 15.0, 65.0]));
    assert!(near3(fit(&s, &c[1])[0], [100.0, 0.0, 15.0]) && near3(fit(&s, &c[1])[1], [100.0, 0.0, 65.0]), "{:?}", fit(&s, &c[1]));
    let k = sk(&s);
    let radii = k.wire_constraints.iter().filter(|x| matches!(x.kind, solidcraft_sketch::WireConstraintKind::Radius { .. })).count();
    let equal = k
        .wire_constraints
        .iter()
        .any(|x| matches!(&x.kind, solidcraft_sketch::WireConstraintKind::Equal { a, b, arcs: true } if *a == arcs[0] && *b == arcs[1]));
    assert!(radii == 1 && equal, "{:?}", k.wire_constraints);
}

/// #21319: what Fillet does not round in 3D is refused with its reason, and the design stays as
/// it was: lines that share no end point, lines in one straight line, a radius that needs more
/// of a line than there is, a 3D arc or spline, and 3D corners mixed with planar ones. Chamfer
/// still takes no 3D lines.
#[test]
fn a_fillet_on_3d_lines_refuses_what_has_no_corner_to_round() {
    let mut s = new_sketch_3d();
    let c = curves(&run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 0], [100, 0, 0], [100, 0, 80]]})));
    let apart = curves(&run(&mut s, "sketch.line3d", json!({"points": [[0, 50, 0], [0, 50, 40]]})))[0].clone();
    let straight = curves(&run(&mut s, "sketch.line3d", json!({"points": [[0, 90, 0], [10, 90, 5], [20, 90, 10]]})));
    let arc = curves(&run(&mut s, "sketch.arc3d", json!({"start": [100, 0, 80], "through": [110, 0, 90], "end": [100, 0, 100]})))[0].clone();
    let spline = curves(&run(&mut s, "sketch.spline3d", json!({"points": [[0, 0, 0], [-10, 5, 10], [-20, 0, 20]]})))[0].clone();
    let flat = curves(&run(&mut s, "sketch.line", json!({"points": [[0, -50], [20, -50], [20, -30]]})));
    let before = s.doc.to_json();
    let mut refused = |cmd: &str, p: Value, why: &str| {
        let e = s.execute(cmd, &p).unwrap_err().to_string();
        assert!(e.contains(why), "{cmd} {p}: {e}");
        assert_eq!(s.doc.to_json(), before, "{cmd} {p}");
    };
    refused("sketch.fillet", json!({"a": c[0], "b": apart, "radius": 5}), "share an end point");
    refused("sketch.fillet", json!({"a": c[0], "b": c[0], "radius": 5}), "two different 3D lines");
    refused("sketch.fillet", json!({"a": straight[0], "b": straight[1], "radius": 5}), "one straight line");
    // Radius 90 needs 90 mm of each line, and the second is 80 mm long.
    refused("sketch.fillet", json!({"a": c[0], "b": c[1], "radius": 90}), "too large for that corner (it needs 90.000 mm of each line");
    for other in [&arc, &spline] {
        refused("sketch.fillet", json!({"a": c[1], "b": other, "radius": 5}), "not supported yet: filleting 3D or linked sketch curves");
    }
    refused(
        "sketch.fillet",
        json!({"points": [{"a": c[0], "b": c[1]}, {"a": flat[0], "b": flat[1]}], "radius": 5}),
        "3D corners and corners on the sketch plane in separate steps",
    );
    // A list whose other corner has a 3D arc says so, not that the corner is on the plane.
    refused(
        "sketch.fillet",
        json!({"points": [{"a": c[0], "b": c[1]}, {"a": c[1], "b": arc}], "radius": 5}),
        "not supported yet: filleting 3D or linked sketch curves",
    );
    refused("sketch.fillet", json!({"point": format!("{}.end", c[0]), "radius": 5}), "a 3D corner is given as its two 3D lines");
    refused(
        "sketch.chamfer.equal_distance",
        json!({"a": c[0], "b": c[1], "distance": 5}),
        "not supported yet: chamfering 3D or linked sketch curves",
    );
}

/// Two whole circles that cross (#2379): each loses its shorter piece between the crossings, as
/// two lines that run past each other do, and both crossings are rounded alike, tangent outside
/// both circles. Circles that don't cross or only touch, a circle and a line, and another curve
/// across the piece that would go are refused and change nothing.
#[test]
fn a_fillet_of_two_crossing_circles_rounds_both_crossings() {
    use std::f64::consts::PI;
    let mut s = new_sketch();
    let a = curves(&run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 30})))[0].clone();
    let b = curves(&run(&mut s, "sketch.circle.center", json!({"center": [40, 0], "radius": 30})))[0].clone();
    let dof = run(&mut s, "sketch.inspect", json!({}))["dof"].clone();
    let r = run(&mut s, "sketch.fillet", json!({"a": a, "b": b, "radius": "10 mm"}));
    assert_eq!(r["sketch"]["dof"], dof, "{r}");
    assert!(solved(&s));
    let k = sk(&s);
    assert_eq!(k.curves.len(), 4, "two arcs of the circles and two rounds");
    // A round 10 mm outside both: its centre 40 mm from both centres, at (20, ±√1200).
    let h = 1200f64.sqrt();
    let arcs = curves(&r);
    let mut tops = Vec::new();
    for id in &arcs {
        let i = k.curve_index(id).unwrap();
        let CurveKind::Arc { c, .. } = k.curves[i].kind else { panic!("{id} is an arc") };
        let p = k.point(c).unwrap();
        assert!((p.x - 20.0).abs() < 1e-7 && (p.y.abs() - h).abs() < 1e-7, "{id} centre {p:?}");
        assert!((k.radius(i).unwrap() - 10.0).abs() < 1e-7);
        tops.push(p.y > 0.0);
    }
    assert_eq!(tops.len(), 2);
    assert_ne!(tops[0], tops[1], "one round at each crossing");
    for id in [&a, &b] {
        let i = k.curve_index(id).unwrap();
        assert!(matches!(k.curves[i].kind, CurveKind::Arc { .. }), "{id} is cut to an arc");
    }
    // The outline: both discs, less their lens, and the two webs the rounds fill (a triangle of
    // the three centres, each side 40 mm, less the circles' and the round's 60° sectors in it).
    let lens = 2.0 * 900.0 * (2.0f64 / 3.0).det_acos() - 20.0 * 2000f64.sqrt();
    let web = 0.5 * 40.0 * h - (900.0 * PI / 3.0 - lens / 2.0) - 100.0 * PI / 6.0;
    let want = 2.0 * PI * 900.0 - lens + 2.0 * web;
    assert!((area(&s) - want).abs() < 1e-6 * want, "area {} against {want}", area(&s));

    // Nothing to round, or a piece that the cut would leave in pieces: refused, nothing changes.
    let cases = [
        (json!([[[0, 0], 10], [[40, 0], 10]]), None, "the circles don't cross"),
        (json!([[[0, 0], 30], [[5, 0], 10]]), None, "the circles don't cross"),
        (json!([[[0, 0], 10], [[20, 0], 10]]), None, "the circles only touch"),
        (json!([[[0, 0], 30], [[40, 0], 30]]), Some(json!([[25, -40], [25, 40]])), "another curve crosses the piece of"),
    ];
    for (circles, line, why) in cases {
        let mut s = new_sketch();
        let ids: Vec<String> = circles
            .as_array()
            .unwrap()
            .iter()
            .map(|c| curves(&run(&mut s, "sketch.circle.center", json!({"center": c[0], "radius": c[1]})))[0].clone())
            .collect();
        if let Some(points) = line {
            run(&mut s, "sketch.line", json!({"points": points, "connect": false}));
        }
        let before = s.doc.to_json();
        let e = s.execute("sketch.fillet", &json!({"a": ids[0], "b": ids[1], "radius": 5})).unwrap_err().to_string();
        assert!(e.contains(why), "{circles}: {e}");
        assert_eq!(s.doc.to_json(), before, "{circles}");
    }
    // A crossing circle and line now form a supported corner; the circle opens into an arc.
    let mut s = new_sketch();
    let c = curves(&run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 30})))[0].clone();
    let l = curves(&run(&mut s, "sketch.line", json!({"points": [[-40, 10], [40, 10]], "connect": false})))[0].clone();
    let before = s.doc.to_json();
    let f = run(&mut s, "sketch.fillet", json!({"a": l, "b": c, "radius": 5}));
    assert_eq!(curves(&f).len(), 1);
    assert!(solved(&s));
    let k = sk(&s);
    let ci = k.curve_index(&c).unwrap();
    assert!(matches!(k.curves[ci].kind, CurveKind::Arc { .. }));
    assert!((k.radius(ci).unwrap() - 30.0).abs() < 1e-7);
    let fi = k.curve_index(&curves(&f)[0]).unwrap();
    assert!((k.radius(fi).unwrap() - 5.0).abs() < 1e-7);
    // Tangency to y=10 places the round's centre exactly 5 mm from that line.
    let centre = k.center(fi).unwrap();
    assert!(((centre.y - 10.0).abs() - 5.0).abs() < 1e-7);
    // Tangency to R30 requires an internal R25 or external R35 centre distance.
    let distance = centre.dist(k.center(ci).unwrap());
    assert!((distance - 25.0).abs().min((distance - 35.0).abs()) < 1e-7);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
}

/// A small circle that lies mostly inside a large one keeps its inner piece, its longer one
/// (#2379): the large circle comes out notched by the small one, and the rounds sit inside the
/// large circle and outside the small one, 27 mm from (0, 0) and 13 mm from (25, 0).
#[test]
fn a_fillet_of_a_circle_mostly_inside_another_notches_the_large_one() {
    use std::f64::consts::PI;
    let mut s = new_sketch();
    let a = curves(&run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 30})))[0].clone();
    let b = curves(&run(&mut s, "sketch.circle.center", json!({"center": [25, 0], "radius": 10})))[0].clone();
    let dof = run(&mut s, "sketch.inspect", json!({}))["dof"].clone();
    let r = run(&mut s, "sketch.fillet", json!({"a": a, "b": b, "radius": 3}));
    assert_eq!(r["sketch"]["dof"], dof, "{r}");
    assert!(solved(&s));
    let k = sk(&s);
    // 27² - x² = 13² - (x - 25)²: x = 23.7.
    let h = (27.0f64 * 27.0 - 23.7 * 23.7).sqrt();
    for id in curves(&r) {
        let i = k.curve_index(&id).unwrap();
        let CurveKind::Arc { c, .. } = k.curves[i].kind else { panic!("{id} is an arc") };
        let p = k.point(c).unwrap();
        assert!((p.x - 23.7).abs() < 1e-7 && (p.y.abs() - h).abs() < 1e-7, "{id} centre {p:?}");
    }
    // The area by Green's theorem round the outline, counter-clockwise: the large circle from its
    // upper tangent point the long way round, the lower round, the small circle's inner piece
    // (clockwise about its centre), the upper round. Angles from the centres found above.
    let arc = |(cx, cy): (f64, f64), r: f64, a0: f64, a1: f64| {
        0.5 * (r * r * (a1 - a0) + r * (cx * (a1.det_sin() - a0.det_sin()) - cy * (a1.det_cos() - a0.det_cos())))
    };
    let (t1, t2) = (h.det_atan2(23.7), h.det_atan2(23.7 - 25.0));
    let on1 = (30.0 * t1.det_cos(), 30.0 * t1.det_sin());
    let on2 = (25.0 + 10.0 * t2.det_cos(), 10.0 * t2.det_sin());
    let (f1, f2) = ((on1.1 - h).det_atan2(on1.0 - 23.7), (on2.1 - h).det_atan2(on2.0 - 23.7));
    let round = (f1 - f2).rem_euclid(2.0 * PI);
    let want = arc((0.0, 0.0), 30.0, t1, 2.0 * PI - t1)
        + arc((23.7, -h), 3.0, -f1, -f1 + round)
        + arc((25.0, 0.0), 10.0, 2.0 * PI - t2, t2)
        + arc((23.7, h), 3.0, f2, f2 + round);
    assert!((area(&s) - want).abs() < 1e-6 * want, "area {} against {want}", area(&s));
    // A round of 50 mm needs more of the small circle's piece than is left: refused, nothing
    // changes.
    let mut s = new_sketch();
    let a = curves(&run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 30})))[0].clone();
    let b = curves(&run(&mut s, "sketch.circle.center", json!({"center": [25, 0], "radius": 10})))[0].clone();
    let before = s.doc.to_json();
    let e = s.execute("sketch.fillet", &json!({"a": a, "b": b, "radius": 50})).unwrap_err().to_string();
    assert!(e.contains("that radius does not fit the corner"), "{e}");
    assert_eq!(s.doc.to_json(), before);
}

/// A circle projected from the model is the model's edge (#2379): Fillet refuses to cut it until
/// Break Link, as Trim does, and changes nothing; after Break Link the crossing is rounded.
#[test]
fn a_fillet_refuses_a_projected_circle_until_break_link() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 10}));
    let link = run(&mut s, "sketch.create", json!({"plane": {"face": [0, 0, 10]}}))["projected"].as_str().unwrap().to_string();
    let k = sk(&s);
    let (a, c) = k
        .curves
        .iter()
        .enumerate()
        .find_map(|(i, cv)| match cv.kind {
            CurveKind::Circle { c, .. } if k.is_linked_curve(i) => Some((cv.id.clone(), c)),
            _ => None,
        })
        .expect("the top edge is projected as a circle");
    let p = k.point(c).unwrap();
    let (x, y) = (p.x + 15.0, p.y);
    let b = curves(&run(&mut s, "sketch.circle.center", json!({"center": [x, y], "radius": 10})))[0].clone();
    let before = sk(&s).curves.len();
    let err = s.execute("sketch.fillet", &json!({"a": a, "b": b, "radius": "3 mm"})).unwrap_err().to_string();
    assert!(err.contains("projected") && err.contains("Break Link"), "{err}");
    assert_eq!(sk(&s).curves.len(), before, "nothing was cut");
    run(&mut s, "sketch.break_link", json!({"link": link}));
    let r = run(&mut s, "sketch.fillet", json!({"a": a, "b": b, "radius": "3 mm"}));
    assert_eq!(curves(&r).len(), 2, "a round at each crossing: {r}");
}

/// #28556: Sketch Fillet accepts an arc that ends on another arc's middle (such as a T-junction
/// left by `sketch.trim`), by curve pair (with `end: "start"` or `"end"`) or by the meeting point,
/// as well as crossing arcs / lines-and-arcs and connected line T-junctions.
#[test]
fn fillet_rounds_arcs_and_lines_meeting_at_a_t_junction_or_crossing() {
    // 1. Exact #28556 geometry: rounded 157 x 135 plate with R10 bottom-right corner arc `a3`
    //    centred at (68.5, -57.5) from (68.5, -67.5) to (78.5, -57.5), intersected by a large
    //    circle centred at (188.90, 0) and trimmed so the large arc ends at p ≈ (76.298, -63.760)
    //    partway along `a3`.
    let build_28556 = || -> (Session, String, String, String) {
        let mut s = new_sketch();
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-78.5, -67.5], "p1": [78.5, 67.5]}));
        // Fillet bottom-right and top-right corners to R10 arcs.
        let br = curves(&run(&mut s, "sketch.fillet", json!({"a": "l1", "b": "l2", "radius": "10 mm"})))[0].clone();
        let _tr = curves(&run(&mut s, "sketch.fillet", json!({"a": "l2", "b": "l3", "radius": "10 mm"})))[0].clone();
        // Large circle centred at (188.90, 0) passing through the point on `br` at (76.298, -63.760).
        let r_big = Vec2::new(76.29814021182153, -63.76011255783569).dist(Vec2::new(188.90, 0.0));
        let big = curves(&run(&mut s, "sketch.circle.center", json!({"center": [188.90, 0.0], "radius": r_big})))[0].clone();
        // Trim the outer right half of the large circle so it becomes an arc ending on `br` and `tr`.
        run(&mut s, "sketch.trim", json!({"curve": big, "at": [188.90 + r_big, 0.0]}));
        let k = sk(&s);
        let big_idx = k.curve_index(&big).unwrap();
        let (e0, e1) = k.curves[big_idx].kind.ends().unwrap();
        let p_bot = if k.point(e0).unwrap().y < 0.0 { e0 } else { e1 };
        let p_bot_id = k.points[p_bot].id.clone();
        (s, big, br, p_bot_id)
    };

    // By curve pair (`end: "start"`), by flipped curve pair (`end: "end"`), and by meeting point.
    for (params_kind, expected_centre) in
        [("pair_start", Vec2::new(73.8384, -63.4583)), ("point", Vec2::new(73.8384, -63.4583)), ("pair_end", Vec2::new(76.2463, -59.4986))]
    {
        let (mut s, big, br, p_bot) = build_28556();
        let before = s.doc.to_json();
        let params = match params_kind {
            "pair_start" => json!({"a": big, "b": br, "end": "start", "radius": "2 mm"}),
            "point" => json!({"point": p_bot, "radius": "2 mm"}),
            _ => json!({"a": big, "b": br, "end": "end", "radius": "2 mm"}),
        };
        let r = run(&mut s, "sketch.fillet", params);
        assert!(solved(&s), "{params_kind}: {r}");
        let k = sk(&s);
        let arc_id = curves(&r)[0].clone();
        let ai = k.curve_index(&arc_id).unwrap();
        assert!((k.radius(ai).unwrap() - 2.0).abs() < 1e-6, "{params_kind}: radius {:?}", k.radius(ai));
        let cen = k.center(ai).unwrap();
        assert!(cen.dist(expected_centre) < 1e-3, "{params_kind}: centre {cen:?} vs {expected_centre:?}");
        // One undo restores the sketch exactly.
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.to_json(), before, "{params_kind}: undo");
    }

    // 2. Free-overhang T-junction: an arc ending on another arc whose far end is unconnected trims
    //    the free stub cleanly (leaving only the two arcs and the fillet).
    {
        let mut s = new_sketch();
        let bar = curves(&run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [10, 0], "end": [-10, 0], "connect": false})))[0]
            .clone();
        let stem = curves(&run(&mut s, "sketch.line", json!({"points": [[0, 10], [0, 25]], "connect": false})))[0].clone();
        let r = run(&mut s, "sketch.fillet", json!({"a": stem, "b": bar, "radius": 2}));
        assert!(solved(&s), "{r}");
        let k = sk(&s);
        assert_eq!(k.curves.len(), 3, "free overhang is trimmed: only line, arc, and fillet remain");
        let ai = k.curve_index(&curves(&r)[0]).unwrap();
        assert!((k.radius(ai).unwrap() - 2.0).abs() < 1e-6);
    }

    // 3. Crossing line-and-arc and crossing arcs: trimmed to their crossing and rounded cleanly.
    {
        let mut s = new_sketch();
        let arc =
            curves(&run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [10, 0], "end": [0, 10], "connect": false})))[0].clone();
        let line = curves(&run(&mut s, "sketch.line", json!({"points": [[-5, 6], [15, 6]], "connect": false})))[0].clone();
        let r = run(&mut s, "sketch.fillet", json!({"a": line, "b": arc, "radius": 1.5}));
        assert!(solved(&s), "{r}");
        let k = sk(&s);
        assert_eq!(k.curves.len(), 3, "both free overhangs are trimmed at the crossing");
        let ai = k.curve_index(&curves(&r)[0]).unwrap();
        assert!((k.radius(ai).unwrap() - 1.5).abs() < 1e-6);
    }
    {
        let mut s = new_sketch();
        let a1 =
            curves(&run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [10, 0], "end": [0, 10], "connect": false})))[0].clone();
        let a2 = curves(&run(&mut s, "sketch.arc.center_point", json!({"center": [12, 0], "start": [12, 10], "end": [2, 0], "connect": false})))[0]
            .clone();
        let r = run(&mut s, "sketch.fillet", json!({"a": a1, "b": a2, "radius": 2}));
        assert!(solved(&s), "{r}");
        let k = sk(&s);
        assert_eq!(k.curves.len(), 3, "both crossing arc overhangs are trimmed");
        let ai = k.curve_index(&curves(&r)[0]).unwrap();
        assert!((k.radius(ai).unwrap() - 2.0).abs() < 1e-6);
    }

    // 4. Connected line T-junction: vertical stem ending on a rectangle's horizontal side rounds
    //    while keeping the rest of the horizontal side intact and collinear.
    {
        let mut s = new_sketch();
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]}));
        let stem = curves(&run(&mut s, "sketch.line", json!({"points": [[25, 0], [25, 15]], "connect": false})))[0].clone();
        let r = run(&mut s, "sketch.fillet", json!({"a": stem, "b": "l1", "radius": 3}));
        assert!(solved(&s), "{r}");
        let k = sk(&s);
        let ai = k.curve_index(&curves(&r)[0]).unwrap();
        assert!((k.radius(ai).unwrap() - 3.0).abs() < 1e-6);
        // Longer side of `l1` is 0..25 (left), so the R3 fillet centre sits at (22, 3).
        assert!(k.center(ai).unwrap().dist(Vec2::new(22.0, 3.0)) < 1e-6, "{:?}", k.center(ai));
    }

    // 4b. T-junction on a side carrying `Midpoint` and `Equal` constraints preserves both on a
    //     construction support line spanning the original full side.
    {
        let mut s = new_sketch();
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-20, 0], "p1": [20, 30]}));
        run(&mut s, "sketch.constraint.midpoint", json!({"point": "origin", "line": "l1"}));
        run(&mut s, "sketch.constraint.equal", json!({"a": "l1", "b": "l3"}));
        let stem = curves(&run(&mut s, "sketch.line", json!({"points": [[5, 0], [5, 15]], "connect": false})))[0].clone();
        let r = run(&mut s, "sketch.fillet", json!({"a": stem, "b": "l1", "radius": 2}));
        assert!(solved(&s), "{r}");
        let k = sk(&s);
        let mid_line = k
            .constraints
            .iter()
            .find_map(|c| match c.kind {
                solidcraft_sketch::ConstraintKind::Midpoint { p: 0, l } => Some(l),
                _ => None,
            })
            .expect("origin midpoint constraint must stay a Midpoint on the full side");
        assert!(k.curves[mid_line].construction, "support line must be construction");
        let (ma, mb) = k.curves[mid_line].kind.ends().unwrap();
        let (pa, pb) = (k.point(ma).unwrap(), k.point(mb).unwrap());
        assert!((pa.dist(pb) - 40.0).abs() < 1e-6, "support line must span the original 40 mm side: {pa:?}..{pb:?}");
        assert!(
            k.constraints.iter().any(|c| matches!(c.kind, solidcraft_sketch::ConstraintKind::Equal { a, b } if a == mid_line || b == mid_line)),
            "Equal constraint must stay on the full-side support line"
        );
    }

    // 5. Disjoint arcs that neither touch nor cross are still refused and change nothing.
    {
        let mut s = new_sketch();
        let a =
            curves(&run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [10, 0], "end": [0, 10], "connect": false})))[0].clone();
        let b = curves(&run(&mut s, "sketch.arc.center_point", json!({"center": [50, 0], "start": [60, 0], "end": [50, 10], "connect": false})))[0]
            .clone();
        let before = s.doc.to_json();
        let err = s.execute("sketch.fillet", &json!({"a": a, "b": b, "radius": 2})).unwrap_err().to_string();
        assert!(err.contains("share a corner point"), "{err}");
        assert_eq!(s.doc.to_json(), before);
    }
}

/// #27442: A 3D filleted route tied to included points from a moving component solves with 0 DOF
/// across large hinge rotations and rebuilds the swept pipe cleanly instead of leaving stale
/// curves behind.
#[test]
fn a_3d_filleted_route_tied_to_moving_parts_solves_and_sweeps_across_hinge_angles() {
    use std::f64::consts::PI;

    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 20, "height": 10, "corner": [-30, -30, -40], "operation": "new", "body_name": "BaseBox"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [-5, -25, -5], "operation": "new", "body_name": "ArmBox"}));
    run(&mut s, "component.create", json!({"name": "Base", "grounded": true, "activate": false}));
    run(&mut s, "component.move_bodies", json!({"bodies": ["BaseBox"], "component": "Base"}));
    run(&mut s, "component.create", json!({"name": "Arm", "activate": false}));
    run(&mut s, "component.move_bodies", json!({"bodies": ["ArmBox"], "component": "Arm"}));
    run(
        &mut s,
        "joint.create",
        json!({
            "type": "revolute",
            "name": "Hinge",
            "flip": true,
            "limits": [[-10, 100]],
            "a": {"occurrence": "Base:1", "point": [0, 0, 0], "z": [0, 1, 0]},
            "b": {"occurrence": "Arm:1", "point": [0, 0, 0], "z": [0, 1, 0]}
        }),
    );
    run(&mut s, "component.activate", json!({"component": "Arm"}));
    run(&mut s, "sketch.create3d", json!({"name": "Mk_arm"}));
    run(&mut s, "sketch.point3d", json!({"point": [0, 0, -10]}));
    run(&mut s, "sketch.point3d", json!({"point": [0, 0, -20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "component.activate", json!({"component": "Base"}));
    run(&mut s, "sketch.create3d", json!({"name": "Mk_base"}));
    run(&mut s, "sketch.point3d", json!({"point": [20, 0, -10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "component.activate", json!({"component": "root"}));

    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 50, "name": "B_plane"}));
    let route = run(&mut s, "sketch.create", json!({"plane": "B_plane", "name": "B_route"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    let included = run(
        &mut s,
        "sketch.include_3d",
        json!({"refs": [{"point": "q2", "sketch": "Mk_arm"}, {"point": "q1", "sketch": "Mk_arm"}, {"point": "q1", "sketch": "Mk_base"}]}),
    );
    let links: Vec<String> = included["links"].as_array().unwrap().iter().map(|l| l["link"].as_str().unwrap().to_string()).collect();
    let q_wires: Vec<String> = {
        let k = sk(&s);
        links.iter().map(|link| k.wires[k.link_wires(link)[0]].id.clone()).collect()
    };
    let lines = curves(&run(&mut s, "sketch.line3d", json!({"points": [[0, 0, -20], [0, 0, -10], [20, 0, -10]]})));
    run(&mut s, "sketch.constraint.coincident", json!({"a": format!("{}.start", lines[0]), "b": &q_wires[0]}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": format!("{}.end", lines[0]), "b": &q_wires[1]}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": format!("{}.end", lines[1]), "b": &q_wires[2]}));
    let arc = curves(&run(&mut s, "sketch.fillet", json!({"a": &lines[0], "b": &lines[1], "radius": 3})))[0].clone();
    run(&mut s, "sketch.finish", json!({}));

    run(&mut s, "construct.plane.along_path", json!({"path": {"curve": &lines[0], "sketch": "B_route"}, "t": 0, "name": "B_start"}));
    run(&mut s, "sketch.create", json!({"plane": "B_start", "name": "B_section"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 1}));
    run(&mut s, "sketch.finish", json!({}));
    let sweep = run(
        &mut s,
        "solid.sweep",
        json!({"name": "B_sweep", "sketch": "B_section", "path_sketch": "B_route", "path": [&lines[0], &arc, &lines[1]], "operation": "new", "body_name": "B_pipe"}),
    )["feature"]
        .as_u64()
        .unwrap();

    for deg in [0.0_f64, 5.0, 10.0, 20.0, 40.0, 60.0, 0.0] {
        run(&mut s, "joint.drive", json!({"joint": "Hinge", "value": deg}));
        let route_res = s.model.result(route).unwrap();
        assert!(route_res.error.is_none() && route_res.warning.is_none(), "deg={deg}: route={route_res:?}");
        let sweep_res = s.model.result(sweep).unwrap();
        assert!(sweep_res.error.is_none() && sweep_res.warning.is_none(), "deg={deg}: sweep={sweep_res:?}");

        let st = s.model.state();
        let ss = st.sketch(route).unwrap();
        let wires_rep = ss.report.wires.as_ref().expect("wire solve report");
        assert!(wires_rep.ok && wires_rep.dof == 0, "deg={deg}: {wires_rep:?}");

        let pt = |id: &str| ss.sketch.wires.iter().find(|w| w.id == id).unwrap().pts[0];
        let (p0, p1, p2) = (pt(&q_wires[0]), pt(&q_wires[1]), pt(&q_wires[2]));
        // Independently derive expected world positions from the hinge angle (rotation by
        // `deg` about +Y at the origin) rather than trusting sketch anchors alone.
        let (s_rad, c_rad) = deg.to_radians().det_sin_cos();
        let expected_p0 = cad_values::Vec3::new(-20.0 * s_rad, 0.0, -20.0 * c_rad);
        let expected_p1 = cad_values::Vec3::new(-10.0 * s_rad, 0.0, -10.0 * c_rad);
        let expected_p2 = cad_values::Vec3::new(20.0, 0.0, -10.0);
        assert!(p0.dist(expected_p0) < 1e-6, "deg={deg}: p0={p0:?} expected={expected_p0:?}");
        assert!(p1.dist(expected_p1) < 1e-6, "deg={deg}: p1={p1:?} expected={expected_p1:?}");
        assert!(p2.dist(expected_p2) < 1e-6, "deg={deg}: p2={p2:?} expected={expected_p2:?}");
        let (u, v) = ((expected_p0 - expected_p1).normalized().unwrap(), (expected_p2 - expected_p1).normalized().unwrap());
        let alpha = u.cross(v).len().det_atan2(u.dot(v));
        let setback = 3.0 / (0.5 * alpha).det_tan();
        let expected_len = (expected_p0.dist(expected_p1) - setback) + 3.0 * (PI - alpha) + (expected_p2.dist(expected_p1) - setback);
        let expected_vol = PI * expected_len;

        let body = &st.body("B_pipe").expect("B_pipe built").body;
        assert_eq!(body.topology().face_count(), 5, "deg={deg}: expected 5 faces");
        let measured = solidcraft_kernel::measure(body).unwrap();
        assert!((measured.volume - expected_vol).abs() < 0.05, "deg={deg}: measured={} vs expected={expected_vol}", measured.volume);
    }
}

/// #31467: a fillet by corner point leaves out a projected line. The refusal names it and says to
/// use Break Link, and nothing changes. After Break Link the corner rounds.
#[test]
fn a_fillet_by_point_names_the_projected_line_it_left_out() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "10 mm", "operation": "new"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": "10 mm"}));
    let link = run(&mut s, "sketch.project", json!({"refs": [{"edge": [20, 0, 10]}]}))["links"][0]["link"].as_str().unwrap().to_string();
    let k = sk(&s);
    let edge = k.curves.iter().enumerate().find(|(i, _)| k.is_linked_curve(*i)).map(|(_, c)| c.id.clone()).expect("the edge is projected");
    let corner = k.points.iter().find(|p| p.link.is_some() && p.pos.dist(Vec2::new(40.0, 0.0)) < 1e-6).map(|p| p.id.clone()).expect("its end");
    run(&mut s, "sketch.line", json!({"points": [corner, [40, -20]]}));
    let before = s.doc.to_json();
    let e = s.execute("sketch.fillet", &json!({"points": [corner], "radius": "3 mm"})).unwrap_err().to_string();
    assert!(e.contains(&format!("`{edge}` is projected")) && e.contains("Break Link"), "{e}");
    assert_eq!(s.doc.to_json(), before, "nothing changed");
    run(&mut s, "sketch.break_link", json!({"link": link}));
    let f = run(&mut s, "sketch.fillet", json!({"points": [corner], "radius": "3 mm"}));
    assert_eq!(curves(&f).len(), 1, "{f}");
}

/// A text is made again from its words at every solve: a fillet or a chamfer of two of its lines
/// reported success, the sharp corner came back and the new arc or line lay beside it.
#[test]
fn a_fillet_or_chamfer_of_text_lines_is_refused_until_break_link() {
    let mut s = new_sketch();
    run(&mut s, "sketch.text", json!({"text": "L", "at": [6, 11], "height": 10}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [30, 5]], "ids": ["drawn"]}));
    let before = sk(&s);
    let text: Vec<String> = before.curves.iter().filter(|c| c.link.is_some()).map(|c| c.id.clone()).collect();
    for (cmd, p) in [
        ("sketch.fillet", json!({"a": text[0], "b": text[1], "radius": 0.3})),
        ("sketch.fillet", json!({"a": "drawn", "b": text[0], "radius": 0.3})),
        ("sketch.chamfer.equal_distance", json!({"a": text[0], "b": text[1], "distance": 0.3})),
    ] {
        let e = s.execute(cmd, &p).unwrap_err().to_string();
        assert!(e.contains("is text from a link: use Break Link on it first"), "{cmd}: {e}");
        assert_eq!(sk(&s).curves.len(), before.curves.len(), "{cmd}");
    }
    let link = before.links[0].id.clone();
    run(&mut s, "sketch.break_link", json!({"link": link}));
    run(&mut s, "sketch.fillet", json!({"a": text[0], "b": text[1], "radius": 0.3}));
    assert_eq!(sk(&s).curves.len(), before.curves.len() + 1, "six text lines, the drawn line and the arc");
}

#[test]
fn a_corner_given_by_a_missing_or_repeated_curve_says_so() {
    let mut s = new_sketch();
    let c = curves(&run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]})));
    let before = s.doc.to_json();
    // A curve that is not in the sketch is named; it used to be reported as "must be a line".
    // The same curve twice used to be reported as "the lines are parallel".
    for command in ["sketch.fillet", "sketch.chamfer.equal_distance"] {
        let size = if command == "sketch.fillet" { json!({"radius": 2}) } else { json!({"distance": 2}) };
        let mut ask = |a: &str, b: &str| {
            let mut p = size.clone();
            p["a"] = json!(a);
            p["b"] = json!(b);
            s.execute(command, &p).unwrap_err().to_string()
        };
        let e = ask(&c[0], "l99");
        assert!(e.contains("unknown curve `l99`"), "{command}: {e}");
        let e = ask("l99", &c[1]);
        assert!(e.contains("unknown curve `l99`"), "{command}: {e}");
        let e = ask(&c[0], &c[0]);
        assert!(e.contains("two different curves") && !e.contains("parallel"), "{command}: {e}");
        // A side left out is still asked for.
        let mut p = size.clone();
        p["a"] = json!(c[0]);
        let e = s.execute(command, &p).unwrap_err().to_string();
        assert!(e.contains("`b` must be a line"), "{command}: {e}");
        assert_eq!(s.doc.to_json(), before, "{command}: a refusal changes nothing");
        // A later corner of the same call is named the same way, and nothing is cut.
        let mut p = size.clone();
        p["points"] = json!([{"a": c[0], "b": c[1]}, {"a": c[2], "b": "l99"}]);
        let e = s.execute(command, &p).unwrap_err().to_string();
        assert!(e.contains("unknown curve `l99`"), "{command}: {e}");
        assert_eq!(s.doc.to_json(), before, "{command}: a refusal changes nothing");
    }
    run(&mut s, "sketch.fillet", json!({"a": c[0], "b": c[1], "radius": 2}));
}

/// The refusal for a curve that is not there does not depend on which side it is given as, nor on
/// the other side being a curve of a group (a group's corner refusal came first for a chamfer).
#[test]
fn an_unknown_curve_is_named_on_either_side_and_before_a_groups_refusal() {
    let mut s = new_sketch();
    run(
        &mut s,
        "sketch.insert_svg",
        json!({"text": r#"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="40mm" viewBox="0 0 40 40"><path d="M5 5 H35 V35 H5 Z"/></svg>"#, "group": true}),
    );
    let ids: Vec<String> = sk(&s).curves.iter().map(|c| c.id.clone()).collect();
    assert!(ids.len() >= 2, "{ids:?}");
    let before = s.doc.to_json();
    for command in ["sketch.fillet", "sketch.chamfer.equal_distance"] {
        let size = if command == "sketch.fillet" { json!({"radius": 2}) } else { json!({"distance": 2}) };
        for (a, b) in [(ids[0].as_str(), "l99"), ("l99", ids[1].as_str())] {
            let mut p = size.clone();
            p["a"] = json!(a);
            p["b"] = json!(b);
            let e = s.execute(command, &p).unwrap_err().to_string();
            assert!(e.contains("unknown curve `l99`"), "{command} {a} {b}: {e}");
        }
        assert_eq!(s.doc.to_json(), before, "{command}: a refusal changes nothing");
    }
}

/// #35322: a fillet by corner point rounds a line and an arc when a construction line ends at the
/// corner too, as the `a`, `b` form does.
#[test]
fn a_fillet_by_point_rounds_a_line_and_an_arc_beside_a_construction_line() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, -10]]}));
    run(&mut s, "sketch.line", json!({"points": ["l1.end", [0, -20]]}));
    run(&mut s, "sketch.arc.three_point", json!({"start": "l1.end", "end": "l1.start", "through": [-5, -5]}));
    run(&mut s, "sketch.construction", json!({"value": true, "curves": ["l1"]}));
    let f = run(&mut s, "sketch.fillet", json!({"points": ["l1.end"], "radius": "1 mm"}));
    assert_eq!(curves(&f).len(), 1, "{f}");
}

/// Construction lines and centerlines are never part of a profile, so the round or chamfer added
/// between two of them is construction too. A corner with a solid side gets a solid curve.
#[test]
fn a_fillet_or_chamfer_between_guide_curves_is_construction() {
    let flags = |s: &Session, reply: &Value| {
        let sk = sk(s);
        curves(reply).iter().map(|id| sk.curves[sk.curve_index(id).unwrap()].construction).collect::<Vec<_>>()
    };
    let corner = |line_type: &str, sides: [bool; 2]| {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points": [[0, 20], [0, 0], [20, 0]], "ids": ["a", "b"]}));
        let picked: Vec<_> = ["a", "b"].into_iter().zip(sides).filter_map(|(id, on)| on.then_some(id)).collect();
        if !picked.is_empty() {
            run(&mut s, line_type, json!({"value": true, "curves": picked}));
        }
        s
    };
    for (command, size) in [
        ("sketch.fillet", json!({"radius": 2})),
        ("sketch.fillet", json!({"radius": 2, "type": "curvature"})),
        ("sketch.chamfer.equal_distance", json!({"distance": 2})),
        ("sketch.chamfer.two_distance", json!({"distance": 2, "distance2": 3})),
        ("sketch.chamfer.distance_angle", json!({"distance": 2, "angle": 30})),
    ] {
        let mut p = size;
        p["a"] = json!("a");
        p["b"] = json!("b");
        for line_type in ["sketch.construction", "sketch.centerline"] {
            for (sides, want) in [([true, true], true), ([true, false], false), ([false, true], false)] {
                let mut s = corner(line_type, sides);
                let r = run(&mut s, command, p.clone());
                assert_eq!(flags(&s, &r), [want], "{command} {line_type} {sides:?}");
            }
        }
    }

    // Two parallel construction lines joined by a half circle.
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0]], "construction": true, "ids": ["a"]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 10], [20, 10]], "construction": true, "ids": ["b"]}));
    let r = run(&mut s, "sketch.fillet", json!({"a": "a", "b": "b", "radius": 5}));
    assert_eq!(flags(&s, &r), [true], "parallel lines");

    // A line meeting an arc, and a line meeting a conic.
    for conic in [false, true] {
        for command in ["sketch.fillet", "sketch.chamfer.equal_distance"] {
            // A chamfer of a line and an arc goes the same way as one with a conic.
            let mut s = new_sketch();
            run(&mut s, "sketch.line", json!({"points": [[-20, 2], [0, 5]], "construction": true, "ids": ["a"]}));
            let side = if conic {
                run(&mut s, "sketch.conic", json!({"start": "a.end", "apex": [0, 15], "end": [10, 15], "rho": 0.5}))
            } else {
                run(&mut s, "sketch.arc.three_point", json!({"start": "a.end", "end": [10, 15], "through": [2.9289322, 12.0710678]}))
            };
            let side = curves(&side)[0].clone();
            run(&mut s, "sketch.construction", json!({"value": true, "curves": [side]}));
            let r = run(&mut s, command, json!({"a": "a", "b": side, "radius": 2, "distance": 2}));
            assert_eq!(flags(&s, &r), [true], "{command} conic: {conic}");
        }
    }

    // A radius that uses up the middle line joins the first round, construction or not: no
    // extra construction line is left in its place.
    let u = |construction: bool| {
        let mut s = new_sketch();
        let points = [[0, 10], [0, 0], [10, 0], [10, 10]];
        run(&mut s, "sketch.line", json!({"points": points, "construction": construction, "ids": ["a", "b", "c"]}));
        run(&mut s, "sketch.fillet", json!({"a": "a", "b": "b", "radius": 5}));
        run(&mut s, "sketch.fillet", json!({"a": "b", "b": "c", "radius": 5}));
        sk(&s)
    };
    let (solid, guide) = (u(false), u(true));
    assert_eq!(guide.curves.len(), solid.curves.len());
    assert!(guide.curves.iter().all(|c| c.construction), "{:?}", guide.curves);
}

/// A fillet or chamfer keeps a pattern copy's corner, or the original's, as a virtual sharp
/// corner under a new name (the pattern relation still places it). The pattern must follow the
/// new name: it named the old one, so a pattern whose Quantity is an expression was refused
/// with "invalid sketch pattern instance" at the next evaluation, and one without lost its
/// association silently (#34813).
#[test]
fn fillet_and_chamfer_at_a_circular_pattern_corner_keep_the_pattern() {
    let mut s = new_sketch();
    run(&mut s, "parameters.add", json!({"name":"N","expression":"4","unit":""}));
    run(&mut s, "sketch.line", json!({"points":[[0,173.5],[26.5,173.5],[26.5,200]],"ids":["la","lb"]}));
    run(&mut s, "sketch.pattern.circular", json!({"entities":["la","lb"],"center":[100,100],"count":"N"}));
    let at = |s: &Session, x: f64, y: f64| {
        let sk = sk(s);
        let found: Vec<_> = sk.points.iter().filter(|p| p.pos.dist(Vec2::new(x, y)) < 1e-6).map(|p| p.id.clone()).collect();
        assert_eq!(found.len(), 1, "one point at ({x}, {y}): {found:?}");
        found[0].clone()
    };
    // The copy turned half a turn about (100, 100) has its corner at (173.5, 26.5).
    let copy_corner = at(&s, 173.5, 26.5);
    let fillet = run(&mut s, "sketch.fillet", json!({"points":[copy_corner],"radius":"4"}));
    // The original's corner, chamfered.
    let original_corner = at(&s, 26.5, 173.5);
    run(&mut s, "sketch.chamfer.equal_distance", json!({"points":[original_corner],"distance":3}));
    let check = |sketch: &solidcraft_sketch::Sketch, copies: usize| {
        assert_eq!(sketch.patterns.len(), 1, "the pattern is kept");
        assert_eq!(sketch.patterns[0].instances.len(), copies - 1);
        sketch.validate_patterns().unwrap();
        for instance in &sketch.patterns[0].instances {
            for (seed, copy) in &instance.points {
                assert!(sketch.resolve_point(seed).is_some() && sketch.resolve_point(copy).is_some(), "{seed} {copy}");
            }
        }
    };
    check(&sk(&s), 4);
    assert!(solved(&s));
    let arc = sk(&s).curve_index(fillet["curves"][0].as_str().unwrap()).unwrap();
    assert!((sk(&s).radius(arc).unwrap() - 4.0).abs() < 1e-6);
    // The Quantity still follows its parameter, and the filleted copy keeps its round.
    run(&mut s, "parameters.change", json!({"name":"N","expression":"5"}));
    check(&sk(&s), 5);
    assert!(solved(&s));
    assert!(sk(&s).curve_index(fillet["curves"][0].as_str().unwrap()).is_some());
    let reopened = solidcraft_doc::format::read(&s.doc.to_json()).unwrap();
    check(reopened.sketch(s.active_sketch.unwrap()).unwrap(), 5);
}

/// A fillet at a pattern copy's line-arc corner trims the copied arc to the fillet's tangent
/// point. The pattern keeps the copy (#34813), and its upkeep before each solve must not move
/// the copied arc's end back to the virtual sharp corner the seed's arc end maps to.
#[test]
fn fillet_at_a_pattern_copy_line_arc_corner_keeps_the_trimmed_arc() {
    let mut s = new_sketch();
    let l = curves(&run(&mut s, "sketch.line", json!({"points": [[0, 20], [0, 10]]})))[0].clone();
    let a = curves(&run(&mut s, "sketch.arc.three_point", json!({"start": format!("{l}.end"), "end": [10, 0], "through": [7.0710678, 7.0710678]})))
        [0]
    .clone();
    run(&mut s, "sketch.pattern.circular", json!({"entities": [l, a], "center": [100, 100], "count": 4}));
    // The copy turned half a turn about (100, 100) has its corner at (200, 190).
    let corner: Vec<_> = sk(&s).points.iter().filter(|p| p.pos.dist(Vec2::new(200.0, 190.0)) < 1e-6).map(|p| p.id.clone()).collect();
    assert_eq!(corner.len(), 1, "{corner:?}");
    let fillet = run(&mut s, "sketch.fillet", json!({"points": [corner[0]], "radius": 2}));
    let fillet = sk(&s).curve_index(fillet["curves"][0].as_str().unwrap()).unwrap();
    assert!(solved(&s));
    let sketch = sk(&s);
    assert_eq!(sketch.patterns.len(), 1, "the pattern is kept");
    let Some(CurveKind::Arc { a: fa, b: fb, .. }) = sketch.curves.get(fillet).map(|c| c.kind.clone()) else { panic!("fillet arc") };
    // Each fillet end is shared with exactly one other curve: the trimmed line and the trimmed arc.
    for end in [fa, fb] {
        let users = sketch.curves.iter().enumerate().filter(|(i, c)| *i != fillet && c.kind.point_ids().contains(&end)).count();
        assert_eq!(users, 1, "fillet end {end} is joined to one curve");
    }
    assert!((sketch.radius(fillet).unwrap() - 2.0).abs() < 1e-6);
}

/// A pattern copy whose corner was filleted, retired by a smaller Quantity, takes its fillet arc
/// with it: the arc's ends are its own, not the copy's recorded points, and must not be left
/// behind as loose geometry (#34813).
#[test]
fn a_retired_pattern_copy_takes_its_fillet_with_it() {
    let mut s = new_sketch();
    run(&mut s, "parameters.add", json!({"name":"N","expression":"4","unit":""}));
    run(&mut s, "sketch.line", json!({"points":[[0,173.5],[26.5,173.5],[26.5,200]],"ids":["la","lb"]}));
    run(&mut s, "sketch.pattern.circular", json!({"entities":["la","lb"],"center":[100,100],"count":"N"}));
    let corner: Vec<_> = sk(&s).points.iter().filter(|p| p.pos.dist(Vec2::new(173.5, 26.5)) < 1e-6).map(|p| p.id.clone()).collect();
    assert_eq!(corner.len(), 1, "{corner:?}");
    let fillet = run(&mut s, "sketch.fillet", json!({"points":[corner[0]],"radius":"4"}));
    let fillet = fillet["curves"][0].as_str().unwrap().to_string();
    // With two copies the half-turn slot is the first copy's; the filleted third slot retires.
    run(&mut s, "parameters.change", json!({"name":"N","expression":"2"}));
    let sketch = sk(&s);
    assert_eq!(sketch.patterns.len(), 1, "the pattern is kept");
    assert_eq!(sketch.patterns[0].instances.len(), 1);
    assert!(sketch.curve_index(&fillet).is_none(), "the retired copy's fillet is removed");
    assert_eq!(sketch.curves.len(), 4, "the original and one copy, two lines each");
    assert!(solved(&s));
}

/// Every line and arc end in the sketch meets exactly one other: each outline is closed.
fn closed_outlines(sketch: &solidcraft_sketch::Sketch) {
    let mut ends = Vec::new();
    for c in sketch.curves.iter().filter(|c| !c.construction) {
        if let CurveKind::Line { a, b } | CurveKind::Arc { a, b, .. } = c.kind {
            ends.extend([sketch.point(a).unwrap(), sketch.point(b).unwrap()]);
        }
    }
    for at in &ends {
        let meet = ends.iter().filter(|p| p.dist(*at) < 1e-6).count();
        assert_eq!(meet, 2, "the outline is open at ({}, {})", at.x, at.y);
    }
}

/// When the original and every copy have a round, no copy is left as the pattern made it. A
/// new copy must still get the sharp corner: its lines end at the copy of the original's kept
/// corner, not at two shortened ends with nothing between them. The same holds when the
/// Quantity goes down to 2 and up again with only the original and the first copy rounded.
#[test]
fn a_new_pattern_copy_is_sharp_when_every_copy_was_rounded() {
    let corner_at = |s: &Session, x: f64, y: f64| {
        let found: Vec<_> = sk(s).points.iter().filter(|p| p.pos.dist(Vec2::new(x, y)) < 1e-6).map(|p| p.id.clone()).collect();
        assert_eq!(found.len(), 1, "one point at ({x}, {y}): {found:?}");
        found[0].clone()
    };
    let triangles = |n: &str| {
        let mut s = new_sketch();
        run(&mut s, "parameters.add", json!({"name":"N","expression":n,"unit":""}));
        run(&mut s, "sketch.line", json!({"points":[[60,-8],[90,0],[60,8],[60,-8]],"ids":["al0","al1","al2"]}));
        run(&mut s, "sketch.pattern.rectangular", json!({"entities":["al0","al1","al2"],"count":"N","spacing":"100 mm","dir":[1,0]}));
        s
    };
    let check = |s: &Session, copies: usize| {
        let sketch = sk(s);
        assert_eq!(sketch.patterns.len(), 1, "the pattern is kept");
        assert_eq!(sketch.patterns[0].instances.len(), copies - 1);
        closed_outlines(&sketch);
        assert!(solved(s));
    };
    let mut s = triangles("3");
    for x in [90.0, 190.0, 290.0] {
        let corner = corner_at(&s, x, 0.0);
        run(&mut s, "sketch.fillet", json!({"points":[corner],"radius":2.5}));
    }
    run(&mut s, "parameters.change", json!({"name":"N","expression":"5"}));
    check(&s, 5);
    // The new copies' tips are sharp, where the original's kept corner maps.
    corner_at(&s, 390.0, 0.0);
    corner_at(&s, 490.0, 0.0);

    let mut s = triangles("3");
    for x in [90.0, 190.0] {
        let corner = corner_at(&s, x, 0.0);
        run(&mut s, "sketch.fillet", json!({"points":[corner],"radius":2.5}));
    }
    run(&mut s, "parameters.change", json!({"name":"N","expression":"2"}));
    run(&mut s, "parameters.change", json!({"name":"N","expression":"3"}));
    check(&s, 3);
    corner_at(&s, 290.0, 0.0);
    // Down to the original alone, which leaves no copy to tell its corner by.
    run(&mut s, "parameters.change", json!({"name":"N","expression":"1"}));
    run(&mut s, "parameters.change", json!({"name":"N","expression":"3"}));
    check(&s, 3);
    corner_at(&s, 190.0, 0.0);
    corner_at(&s, 290.0, 0.0);
}

/// The copies of a rounded original follow its sharp corner, which none of its curves ends at.
/// Moving the original with its round takes that corner along, so neither it nor its copies bend.
#[test]
fn moving_a_rounded_original_keeps_its_copies_in_shape() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points":[[0,173.5],[26.5,173.5],[26.5,200]],"ids":["la","lb"]}));
    run(&mut s, "sketch.pattern.circular", json!({"entities":["la","lb"],"center":[100,100],"count":4}));
    let fillet = run(&mut s, "sketch.fillet", json!({"points":["la.end"],"radius":"4"}));
    run(&mut s, "sketch.move", json!({"entities":["la","lb",curves(&fillet)[0]],"translate":[3,2]}));
    assert!(solved(&s));
    let sketch = sk(&s);
    // The original's far ends and tangent points, and the half-turn copy's three points.
    for (x, y) in [(3.0, 175.5), (25.5, 175.5), (29.5, 179.5), (29.5, 202.0), (197.0, 24.5), (170.5, 24.5), (170.5, -2.0)] {
        let near = sketch.points.iter().any(|p| p.pos.dist(Vec2::new(x, y)) < 1e-6);
        assert!(near, "no point at ({x}, {y})");
    }
}

/// Moving the original moves its copies with it before the solve. A copy's round has ends of
/// its own, not recorded copies of the original's points; they must move with the copy too, or
/// the solver settles the difference by bending the original.
#[test]
fn moving_the_original_keeps_its_shape_when_a_copy_is_rounded() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points":[[0,173.5],[26.5,173.5],[26.5,200]],"ids":["la","lb"]}));
    run(&mut s, "sketch.pattern.circular", json!({"entities":["la","lb"],"center":[100,100],"count":4}));
    let corner: Vec<_> = sk(&s).points.iter().filter(|p| p.pos.dist(Vec2::new(173.5, 26.5)) < 1e-6).map(|p| p.id.clone()).collect();
    assert_eq!(corner.len(), 1, "{corner:?}");
    let fillet = run(&mut s, "sketch.fillet", json!({"points":[corner[0]],"radius":"4"}));
    let fillet = fillet["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.move", json!({"entities":["la","lb"],"translate":[3,2]}));
    assert!(solved(&s));
    let sketch = sk(&s);
    let ends = |id: &str| {
        let Some((a, b)) = sketch.curve_index(id).and_then(|i| sketch.curves.get(i)).and_then(|c| match c.kind {
            CurveKind::Line { a, b } => Some((a, b)),
            _ => None,
        }) else {
            panic!("{id}")
        };
        (sketch.point(a).unwrap(), sketch.point(b).unwrap())
    };
    let near = |p: Vec2, x: f64, y: f64| assert!(p.dist(Vec2::new(x, y)) < 1e-6, "({}, {}) is not ({x}, {y})", p.x, p.y);
    let (a0, a1) = ends("la");
    let (b0, b1) = ends("lb");
    near(a0, 3.0, 175.5);
    near(a1, 29.5, 175.5);
    near(b0, 29.5, 175.5);
    near(b1, 29.5, 202.0);
    let arc = sketch.curve_index(&fillet).unwrap();
    assert!((sketch.radius(arc).unwrap() - 4.0).abs() < 1e-6);
}

/// The point of line `id` at each end.
fn line_ends(sketch: &solidcraft_sketch::Sketch, id: &str) -> [Vec2; 2] {
    let Some(CurveKind::Line { a, b }) = sketch.curve_index(id).and_then(|i| sketch.curves.get(i)).map(|c| c.kind.clone()) else { panic!("{id}") };
    [sketch.point(a).unwrap(), sketch.point(b).unwrap()]
}

/// Scaling a pattern's original gives it exactly the size asked for while a copy has a fillet
/// or chamfer, and the copies follow. The round keeps its own size, as the dimension it has. A
/// scale the round has no room for is refused and changes nothing.
#[test]
fn scaling_the_original_is_exact_when_a_copy_is_rounded() {
    let (tip, half) = (24.866f64, 11.159f64);
    // Half the angle at the tip, and what a cut takes off there.
    let angle = (half / tip).det_atan();
    let fillet = 1.94f64.det_powi(2) * (1.0 / angle.det_tan() - (std::f64::consts::FRAC_PI_2 - angle));
    let chamfer = 1.94f64.det_powi(2) * (2.0 * angle).det_sin() / 2.0;
    let cuts = [
        ("sketch.fillet", json!({"points":["p2"],"radius":1.94}), fillet),
        ("sketch.chamfer.equal_distance", json!({"points":["p2"],"distance":1.94}), chamfer),
    ];
    for (cmd, params, cut) in cuts {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points":[[60,-half],[60.0 + tip,0],[60,half],[60,-half]],"ids":["al0","al1","al2"]}));
        run(&mut s, "sketch.pattern.rectangular", json!({"entities":["al0","al1","al2"],"count":3,"spacing":"100 mm","dir":[1,0]}));
        run(&mut s, cmd, params);
        let scale = |k: f64| json!({"entities":["al0","al1","al2"],"base":[60,0],"factor":k});
        let before = sk(&s);
        assert!(s.execute("sketch.scale", &scale(0.05)).is_err(), "{cmd}: no room for the cut");
        assert!(sk(&s) == before, "{cmd}: a refused scale changes nothing");
        run(&mut s, "sketch.scale", scale(0.8));
        assert!(solved(&s));
        let sketch = sk(&s);
        assert_eq!(sketch.patterns.len(), 1, "the pattern is kept");
        closed_outlines(&sketch);
        let (a, b, c) = (Vec2::new(60.0, -0.8 * half), Vec2::new(60.0 + 0.8 * tip, 0.0), Vec2::new(60.0, 0.8 * half));
        for (id, ends) in [("al0", [a, b]), ("al1", [b, c]), ("al2", [c, a])] {
            for (p, q) in line_ends(&sketch, id).into_iter().zip(ends) {
                assert!(p.dist(q) < 1e-6, "{cmd}: {id} ends at ({}, {}), not ({}, {})", p.x, p.y, q.x, q.y);
            }
        }
        let expected = 3.0 * half * tip * 0.64 - cut;
        assert!((area(&s) - expected).abs() < 1e-5, "{cmd}: {} is not {expected}", area(&s));
    }
}

/// A different width and height keep the size of the original's round, as a copy's: its corner
/// goes with the lines, and the round is fitted there, with closed outlines on every copy.
#[test]
fn stretching_only_the_lines_of_a_rounded_original_keeps_the_size_of_its_round() {
    let (tip, half) = (24.866f64, 11.159f64);
    for (cmd, params, fillet) in [
        ("sketch.fillet", json!({"points":["al0.end"],"radius":1.94}), true),
        ("sketch.chamfer.equal_distance", json!({"points":["al0.end"],"distance":1.94}), false),
    ] {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points":[[60,-half],[60.0 + tip,0],[60,half],[60,-half]],"ids":["al0","al1","al2"]}));
        run(&mut s, "sketch.pattern.rectangular", json!({"entities":["al0","al1","al2"],"count":3,"spacing":"100 mm","dir":[1,0]}));
        run(&mut s, cmd, params);
        run(&mut s, "sketch.transform", json!({"entities":["al0","al1","al2"],"center":[60,0],"scale_x":0.8,"scale_y":1.1}));
        assert!(solved(&s));
        let sketch = sk(&s);
        assert_eq!(sketch.patterns.len(), 1, "the pattern is kept");
        closed_outlines(&sketch);
        let angle = (1.1 * half / (0.8 * tip)).det_atan();
        let cut =
            1.94f64.det_powi(2) * if fillet { 1.0 / angle.det_tan() - (std::f64::consts::FRAC_PI_2 - angle) } else { (2.0 * angle).det_sin() / 2.0 };
        let expected = 3.0 * half * tip * 0.88 - cut;
        assert!((area(&s) - expected).abs() < 1e-5, "{cmd}: {} is not {expected}", area(&s));
    }
    // A length up to the cut corner can't be kept, as without the round.
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points":[[60,-half],[60.0 + tip,0],[60,half],[60,-half]],"ids":["al0","al1","al2"]}));
    run(&mut s, "sketch.dimension", json!({"entities":["al0"],"value":tip.det_hypot(half)}));
    run(&mut s, "sketch.pattern.rectangular", json!({"entities":["al0","al1","al2"],"count":3,"spacing":"100 mm","dir":[1,0]}));
    run(&mut s, "sketch.fillet", json!({"points":["al0.end"],"radius":1.94}));
    let before = sk(&s);
    let stretch = json!({"entities":["al0","al1","al2"],"center":[60,0],"scale_x":0.8,"scale_y":1.1});
    let refused = s.execute("sketch.transform", &stretch).unwrap_err().to_string();
    assert!(refused.contains("cannot keep the dimension"), "{refused}");
    assert!(sk(&s) == before, "a refused stretch changes nothing");
}

/// Moving only the lines of a rounded original takes its round along: the original and every
/// copy keep their shape, with closed outlines. Left behind, the round would bend them all.
#[test]
fn moving_only_the_lines_of_a_rounded_original_takes_its_round_along() {
    for (cmd, params) in [
        ("sketch.fillet", json!({"points":["al0.end"],"radius":2.423})),
        ("sketch.chamfer.equal_distance", json!({"points":["al0.end"],"distance":2.423})),
    ] {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points":[[60,-6.697],[91.139,0],[60,6.697],[60,-6.697]],"ids":["al0","al1","al2"]}));
        run(&mut s, "sketch.pattern.rectangular", json!({"entities":["al0","al1","al2"],"count":5,"spacing":"100 mm","dir":[1,0]}));
        run(&mut s, cmd, params);
        let (before, was) = (sk(&s), area(&s));
        run(&mut s, "sketch.move", json!({"entities":["al0","al1","al2"],"translate":[-2.091,0.799]}));
        assert!(solved(&s));
        let sketch = sk(&s);
        closed_outlines(&sketch);
        assert!((area(&s) - was).abs() < 1e-6, "{cmd}: {} is not {was}", area(&s));
        let by = Vec2::new(-2.091, 0.799);
        for c in &before.curves {
            let CurveKind::Line { .. } = c.kind else { continue };
            for (p, q) in line_ends(&sketch, &c.id).into_iter().zip(line_ends(&before, &c.id)) {
                assert!(p.dist(q + by) < 1e-6, "{cmd}: {} ends at ({}, {})", c.id, p.x, p.y);
            }
        }
    }
}

/// A changed seed list makes every copy anew: a rounded copy goes with its round, which must not
/// be left behind as loose geometry, and the new copies are sharp (#34813).
#[test]
fn a_changed_seed_list_takes_a_copys_round_with_the_old_copy() {
    for (cmd, params) in
        [("sketch.fillet", json!({"points":["p2"],"radius":2})), ("sketch.chamfer.equal_distance", json!({"points":["p2"],"distance":2}))]
    {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points":[[60,-8],[90,0],[60,8],[60,-8]],"ids":["al0","al1","al2"]}));
        let pattern = json!({"entities":["al0","al1","al2"],"count":3,"spacing":"100 mm","dir":[1,0]});
        let made = run(&mut s, "sketch.pattern.rectangular", pattern.clone());
        let corner: Vec<_> = sk(&s).points.iter().filter(|p| p.pos.dist(Vec2::new(190.0, 0.0)) < 1e-6).map(|p| p.id.clone()).collect();
        assert_eq!(corner.len(), 1, "{corner:?}");
        let mut params = params;
        params["points"] = json!([corner[0]]);
        let cut = curves(&run(&mut s, cmd, params))[0].clone();
        run(&mut s, "sketch.circle.center", json!({"center":[68,0],"radius":2,"id":"hole"}));
        let mut changed = pattern;
        changed["pattern"] = made["pattern"].clone();
        changed["entities"] = json!(["al0", "al1", "al2", "hole"]);
        run(&mut s, "sketch.pattern.rectangular", changed);
        assert!(solved(&s));
        let sketch = sk(&s);
        assert!(sketch.curve_index(&cut).is_none(), "{cmd}: the old copy's round is removed");
        assert_eq!(sketch.curves.len(), 12, "{cmd}: three triangles, each with its hole");
        closed_outlines(&sketch);
    }
}

/// A closed group keeps the shape of a pattern in it, the round of a copy included: it moves and
/// scales with everything else in the group, and the pattern stays.
#[test]
fn a_group_with_a_rounded_pattern_copy_moves_and_scales_as_one() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points":[[60,-8],[90,0],[60,8],[60,-8]],"ids":["al0","al1","al2"]}));
    run(&mut s, "sketch.pattern.rectangular", json!({"entities":["al0","al1","al2"],"count":3,"spacing":"100 mm","dir":[1,0]}));
    let corner: Vec<_> = sk(&s).points.iter().filter(|p| p.pos.dist(Vec2::new(190.0, 0.0)) < 1e-6).map(|p| p.id.clone()).collect();
    assert_eq!(corner.len(), 1, "{corner:?}");
    run(&mut s, "sketch.fillet", json!({"points":[corner[0]],"radius":2}));
    let (was, all) = (area(&s), sk(&s).curves.iter().map(|c| c.id.clone()).collect::<Vec<_>>());
    run(&mut s, "sketch.group.make", json!({"curves":all,"scale":"free"}));
    let check = |s: &Session, expected: f64, step: &str| {
        assert!(solved(s), "{step}");
        let sketch = sk(s);
        assert_eq!(sketch.patterns.len(), 1, "{step}: the pattern is kept");
        closed_outlines(&sketch);
        assert!((area(s) - expected).abs() < 1e-5, "{step}: {} is not {expected}", area(s));
    };
    check(&s, was, "grouped");
    run(&mut s, "sketch.move", json!({"entities":["al0"],"translate":[3,2]}));
    check(&s, was, "moved");
    run(&mut s, "sketch.scale", json!({"entities":["al0"],"base":[60,0],"factor":0.8}));
    check(&s, was * 0.64, "scaled");
}

/// The lead-in a refusal names leaves the lines the length they have to keep: a corner whose round of
/// 0.8 would leave less than that is told a shorter one, which it takes.
#[test]
fn the_lead_in_a_refusal_names_leaves_a_length_that_is_one() {
    let mut s = new_sketch();
    // 5 (1 + 0.91 x 0.8) = 8.64 of each line at a square corner
    let long = 5.0 * cad_geom::lead_in::reach_of(0.8) + 0.5 * solidcraft_sketch::ENDPOINT_JOIN_TOL;
    let lines = run(&mut s, "sketch.line", json!({"points": [[0, 0], [long, 0], [long, 40]]}));
    let fillet = |lead_in: Value| json!({"a": lines["curves"][0], "b": lines["curves"][1], "radius": 5, "type": "curvature", "lead_in": lead_in});
    let error = s.execute("sketch.fillet", &fillet(json!(1))).unwrap_err().to_string();
    let fits = error.split("`lead_in` ").nth(1).and_then(|rest| rest.split([' ', ')']).next()).unwrap().to_string();
    assert_eq!(fits, "0.79");
    run(&mut s, "sketch.fillet", fillet(json!(fits)));
}
