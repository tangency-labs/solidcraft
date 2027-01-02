use cad_geom::det::DetMath;
use cad_values::Vec2;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;
use solidcraft_sketch::{ConstraintKind, CurveKind};

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn ids(v: &Value) -> Vec<String> {
    v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default()
}

fn new_sketch() -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    s
}

fn sketch(s: &Session) -> solidcraft_sketch::Sketch {
    s.model.state().sketch(s.active_sketch.unwrap()).unwrap().sketch.clone()
}

#[test]
fn concentric_centres_a_circle_or_arc_on_a_point_in_either_order() {
    for arc in [false, true] {
        for origin in [false, true] {
            for reverse in [false, true] {
                let mut s = new_sketch();
                let made = if arc {
                    run(&mut s, "sketch.arc.center_point", json!({"center": [20, 10], "start": [25, 10], "end": [20, 15]}))
                } else {
                    run(&mut s, "sketch.circle.center", json!({"center": [20, 10], "radius": 5}))
                };
                let curve = ids(&made["curves"])[0].clone();
                let (point, expected) = if origin {
                    ("origin", Vec2::new(0.0, 0.0))
                } else {
                    run(&mut s, "sketch.point", json!({"point": [-7, 4], "id": "target"}));
                    run(&mut s, "sketch.constraint.fix", json!({"entity": "target"}));
                    ("target", Vec2::new(-7.0, 4.0))
                };
                let before = s.doc.to_json();
                let undo = s.undo.len();
                let params = if reverse { json!({"a": point, "b": curve}) } else { json!({"a": curve, "b": point}) };
                let result = run(&mut s, "sketch.constraint.concentric", params);
                let sk = sketch(&s);
                let index = sk.curve_index(&curve).unwrap();
                assert!(sk.center(index).unwrap().dist(expected) < 1e-6, "arc={arc}, origin={origin}, reverse={reverse}");
                assert!((sk.radius(index).unwrap() - 5.0).abs() < 1e-6);
                assert!(matches!(
                    sk.constraints.iter().find(|c| c.id == result["constraint"].as_str().unwrap()).unwrap().kind,
                    ConstraintKind::Coincident { .. }
                ));
                assert_eq!(s.undo.len(), undo + 1);
                run(&mut s, "edit.undo", json!({}));
                assert_eq!(s.doc.to_json(), before);
            }
        }
    }
}

/// #29416: Perpendicular between a line and a circle or arc, in either order, holds the line
/// normal to the curve: its line runs through the centre, one undo step. Two circles still need a
/// line.
#[test]
fn perpendicular_holds_a_line_normal_to_a_circle_or_arc_in_either_order() {
    for arc in [false, true] {
        for reverse in [false, true] {
            let mut s = new_sketch();
            let made = if arc {
                run(&mut s, "sketch.arc.center_point", json!({"center": [20, 10], "start": [28, 10], "end": [20, 18]}))
            } else {
                run(&mut s, "sketch.circle.center", json!({"center": [20, 10], "radius": 8}))
            };
            let curve = ids(&made["curves"])[0].clone();
            run(&mut s, "sketch.line", json!({"points": [[27, 14], [40, 30]], "ids": ["spoke"]}));
            let before = s.doc.to_json();
            let undo = s.undo.len();
            let params = if reverse { json!({"a": "spoke", "b": curve}) } else { json!({"a": curve, "b": "spoke"}) };
            let result = run(&mut s, "sketch.constraint.perpendicular", params);
            let sk = sketch(&s);
            let centre = sk.center(sk.curve_index(&curve).unwrap()).unwrap();
            let (a, b) = line_ends(&sk, "spoke");
            let off = (b - a).cross(centre - a) / (b - a).len();
            assert!(off.abs() < 1e-6, "arc={arc}, reverse={reverse}: the line misses the centre by {off}");
            assert!(matches!(
                sk.constraints.iter().find(|c| c.id == result["constraint"].as_str().unwrap()).unwrap().kind,
                ConstraintKind::Perpendicular { .. }
            ));
            assert_eq!(s.undo.len(), undo + 1);
            run(&mut s, "edit.undo", json!({}));
            assert_eq!(s.doc.to_json(), before);
        }
    }
    let mut s = new_sketch();
    let a = ids(&run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5}))["curves"])[0].clone();
    let b = ids(&run(&mut s, "sketch.circle.center", json!({"center": [20, 0], "radius": 5}))["curves"])[0].clone();
    let e = s.execute("sketch.constraint.perpendicular", &json!({"a": a, "b": b})).unwrap_err().to_string();
    assert!(e.contains("needs a line"), "{e}");
}

#[test]
fn concentric_rejects_invalid_point_pairs_without_changing_the_sketch() {
    let mut s = new_sketch();
    run(&mut s, "sketch.circle.center", json!({"center": [20, 10], "radius": 5, "id": "circle"}));
    run(&mut s, "sketch.line", json!({"points": [[10, 10], [20, 20]], "ids": ["line"]}));
    let before = s.doc.to_json();
    let undo = s.undo.len();
    for (a, b) in [("line", "origin"), ("origin", "line"), ("origin", "circle.center"), ("circle", "circle.center"), ("circle", "missing")] {
        assert!(s.execute("sketch.constraint.concentric", &json!({"a": a, "b": b})).is_err(), "{a}, {b}");
        assert_eq!(s.doc.to_json(), before);
        assert_eq!(s.undo.len(), undo);
    }
}

#[test]
fn redundant_dimensions_are_refused_driven_ones_measure() {
    let mut s = new_sketch();
    let l = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "infer": true}))["curves"])[0].clone();
    // Already horizontal (inferred): kept as redundant, unless asked to refuse it.
    let e = s.execute("sketch.constraint.horizontal_vertical", &json!({"line": l, "if_redundant": "refuse"})).unwrap_err().to_string();
    assert!(e.contains("over-constrain") && e.contains("already determined by"), "{e}");
    run(&mut s, "sketch.constraint.coincident", json!({"a": format!("{l}.start"), "b": "origin"}));
    run(&mut s, "sketch.dimension", json!({"entities": [l], "value": 10}));
    let si = run(&mut s, "sketch.inspect", json!({}));
    assert_eq!(si["dof"], 0, "{si}");
    // A second length on it is already determined: refused, unless driven.
    assert!(s.execute("sketch.dimension", &json!({"entities": [format!("{l}.start"), format!("{l}.end")]})).is_err());
    let d = run(&mut s, "sketch.dimension", json!({"entities": [format!("{l}.start"), format!("{l}.end")], "driven": true}));
    assert_eq!(d["driven"], true);
    // The driven dimension follows the driving one.
    let pname = si["constraints"].as_array().unwrap().iter().find_map(|c| c["param"].as_str().map(str::to_string)).unwrap();
    run(&mut s, "parameters.change", json!({"name": pname, "expression": "25 mm"}));
    let g = run(&mut s, "sketch.glyphs", json!({}));
    let driven = g["glyphs"].as_array().unwrap().iter().find(|x| x["driven"] == true).unwrap().clone();
    assert!((driven["value"].as_f64().unwrap() - 25.0).abs() < 1e-7, "{driven}");
    assert_eq!(g["fully_constrained"], true);
}

/// The same constraint between the same two lines, picked again (in either order), adds nothing:
/// the one already there is reported back as redundant, and the sketch keeps one glyph (#5224).
#[test]
fn the_same_constraint_twice_adds_nothing() {
    let mut s = new_sketch();
    let a = ids(&run(&mut s, "sketch.line", json!({"points": [[1, 1], [10, 1]]}))["curves"])[0].clone();
    let b = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 5], [10, 7]]}))["curves"])[0].clone();
    let first = run(&mut s, "sketch.constraint.parallel", json!({"a": a, "b": b}));
    for (x, y) in [(&a, &b), (&b, &a), (&a, &b)] {
        let r = run(&mut s, "sketch.constraint.parallel", json!({"a": x, "b": y}));
        assert_eq!(r["redundant"], true, "{r}");
        assert_eq!(r["constraint"], first["constraint"], "the one already there: {r}");
    }
    let e = s.execute("sketch.constraint.parallel", &json!({"a": a, "b": b, "if_redundant": "refuse"})).unwrap_err().to_string();
    assert!(e.contains("already determined"), "{e}");
    let parallels = sketch(&s).constraints.iter().filter(|c| matches!(c.kind, ConstraintKind::Parallel { .. })).count();
    assert_eq!(parallels, 1);
    let g = run(&mut s, "sketch.glyphs", json!({}));
    assert_eq!(g["glyphs"].as_array().map(Vec::len), Some(1), "{g}");
    // The sketch model itself hands back the one already there.
    let mut sk = sketch(&s);
    let n = sk.constraints.len();
    let k = sk.constraints.iter().find(|c| matches!(c.kind, ConstraintKind::Parallel { .. })).unwrap().clone();
    let (ia, ib) = match k.kind {
        ConstraintKind::Parallel { a, b } => (a, b),
        _ => (0, 0),
    };
    assert_eq!(sk.add_constraint(ConstraintKind::Parallel { a: ib, b: ia }, None).unwrap(), k.id);
    assert_eq!(sk.constraints.len(), n);
}

/// #39496: Tangent on two straight lines, sketch axes included, names the tools that make a circle
/// touching both or a rounded corner, and changes nothing; with a circle it still holds.
#[test]
fn tangent_on_two_lines_points_to_the_tools_that_round_them() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0]], "ids": ["l1"]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, 40]], "ids": ["l2"]}));
    run(&mut s, "sketch.circle.center", json!({"center": [60, 20], "radius": 5, "id": "c1"}));
    let before = s.doc.to_json();
    let cmd = "sketch.constraint.tangent";
    for (a, b) in [("l1", "l2"), ("l2", "l1"), ("l1", "y")] {
        let refused = s.execute(cmd, &json!({"a": a, "b": b})).unwrap_err().to_string();
        assert_eq!(refused, format!("invalid parameters for `{cmd}`: {}", crate::cmd::TANGENT_TWO_LINES), "{a}, {b}");
        assert_eq!(s.doc.to_json(), before, "{a}, {b}");
    }
    run(&mut s, cmd, json!({"a": "l1", "b": "c1"}));
}

/// Tangent between the same line and circle, picked three times, leaves one Tangent constraint
/// (#1174: each pick added another). The second and third picks create nothing and hand back
/// the first as redundant, and the degrees of freedom stay where the first tangent left them.
#[test]
fn the_same_tangent_three_times_keeps_one() {
    let mut s = new_sketch();
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}));
    run(&mut s, "sketch.line", json!({"points": [[-20, 10], [20, 12]]}));
    let first = run(&mut s, "sketch.constraint.tangent", json!({"a": "l1", "b": "c1"}));
    assert_eq!(ids(&first["created"]["constraints"]).len(), 1, "{first}");
    let dof = s.model.state().sketch(s.active_sketch.unwrap()).unwrap().report.dof;
    for _ in 0..2 {
        let again = run(&mut s, "sketch.constraint.tangent", json!({"a": "l1", "b": "c1"}));
        assert_eq!(again["redundant"], true, "{again}");
        assert_eq!(again["constraint"], first["constraint"], "the one already there: {again}");
        assert!(ids(&again["created"]["constraints"]).is_empty(), "{again}");
        assert_eq!(s.model.state().sketch(s.active_sketch.unwrap()).unwrap().report.dof, dof);
    }
    let tangents = sketch(&s).constraints.iter().filter(|c| matches!(c.kind, ConstraintKind::Tangent { .. })).count();
    assert_eq!(tangents, 1);
}

/// `measured` is the dimension on the solved sketch: a trough drawn 99.84 long and dimensioned
/// 100 reports 100, not the length it had before solving.
#[test]
fn a_dimension_reports_the_solved_value() {
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [99.84, 40.2]}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "p1", "b": "origin"}));
    let d = run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": 100}));
    assert!((d["measured"].as_f64().unwrap() - 100.0).abs() < 1e-6, "{d}");
    let d = run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": "40 mm"}));
    assert!((d["measured"].as_f64().unwrap() - 40.0).abs() < 1e-6, "{d}");
    // A driven dimension measures the solved geometry too.
    let d = run(&mut s, "sketch.dimension", json!({"entities": ["p1", "p3"], "driven": true}));
    assert!((d["measured"].as_f64().unwrap() - 100.0_f64.det_hypot(40.0)).abs() < 1e-6, "{d}");
    let c = run(&mut s, "sketch.circle.center", json!({"center": [50, 20], "radius": 7.3}));
    let c = ids(&c["curves"])[0].clone();
    let d = run(&mut s, "sketch.dimension", json!({"entities": [c], "value": 15}));
    assert!((d["measured"].as_f64().unwrap() - 15.0).abs() < 1e-6, "{d}");
}

#[test]
fn curvature_polygon_arc_length_linear_diameter() {
    let mut s = new_sketch();
    // A horizontal line ending where a control-point spline starts: G2 keeps the spline's
    // start straight (zero curvature) and tangent.
    let l = ids(&run(&mut s, "sketch.line", json!({"points": [[-10, 0], [0, 0]], "infer": true}))["curves"])[0].clone();
    let sp =
        ids(&run(&mut s, "sketch.spline.control_point", json!({"points": [format!("{l}.end"), [5, 2], [10, 6], [15, 15]]}))["curves"])[0].clone();
    run(&mut s, "sketch.constraint.curvature", json!({"a": l, "b": sp}));
    let sk = sketch(&s);
    let pts: Vec<Vec2> = sk.curves[sk.curve_index(&sp).unwrap()].kind.point_ids().iter().map(|i| sk.point(*i).unwrap()).collect();
    // Tangent: first leg along +x; zero curvature: the second leg too (collinear first three).
    assert!((pts[1] - pts[0]).y.abs() < 1e-5, "{pts:?}");
    assert!((pts[2] - pts[1]).cross(pts[1] - pts[0]).abs() < 1e-3, "{pts:?}");

    // Polygon constraint on a rough quadrilateral: becomes a square-ish regular polygon.
    let q = run(&mut s, "sketch.line", json!({"points": [[100, 0], [111, 1], [110, 9], [99, 10]], "closed": true}));
    let ql = ids(&q["curves"]);
    run(&mut s, "sketch.constraint.polygon", json!({"lines": ql}));
    let sk = sketch(&s);
    let lens: Vec<f64> = ql.iter().map(|i| sk.polyline(sk.curve_index(i).unwrap())).map(|p| p[0].dist(p[p.len() - 1])).collect();
    assert!(lens.iter().all(|x| (x - lens[0]).abs() < 1e-6), "{lens:?}");

    // Arc length.
    let a = ids(&run(&mut s, "sketch.arc.center_point", json!({"center": [0, 50], "start": [10, 50], "end": [0, 60]}))["curves"])[0].clone();
    run(&mut s, "sketch.dimension", json!({"entities": [a], "type": "arc_length", "value": 20}));
    let sk = sketch(&s);
    let ai = sk.curve_index(&a).unwrap();
    let len = match sk.segs(ai)[0] {
        cad_values::Seg2::Arc { radius, sweep, .. } => radius * sweep,
        _ => 0.0,
    };
    assert!((len - 20.0).abs() < 1e-6, "{len}");

    // Linear diameter about a centerline.
    let cl = ids(&run(&mut s, "sketch.line", json!({"points": [[200, 0], [200, 50]]}))["curves"])[0].clone();
    run(&mut s, "sketch.centerline", json!({"curves": [cl]}));
    run(&mut s, "sketch.point", json!({"point": [207, 10], "id": "rim"}));
    let d = run(&mut s, "sketch.dimension", json!({"entities": ["rim", cl], "value": 30}));
    assert_eq!(d["type"], "LinearDiameterDimension", "{d}");
    let sk = sketch(&s);
    let rim = sk.point(sk.point_index("rim").unwrap()).unwrap();
    let line = sk.polyline(sk.curve_index(&cl).unwrap());
    let (a, b) = (line[0], line[line.len() - 1]);
    let dist = (b - a).normalized().unwrap().cross(rim - a).abs();
    assert!((dist - 15.0).abs() < 1e-6, "{rim:?} {dist}");
}

/// #20660: a distance from a point to a construction line switches to a diameter (twice the
/// distance, the point staying put), types as a diameter, and goes back; a distance between two
/// ordinary lines has no diameter.
#[test]
fn a_distance_from_a_construction_line_toggles_to_a_diameter() {
    use solidcraft_sketch::ConstraintKind;
    let mut s = new_sketch();
    let axis = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, 40]], "construction": true}))["curves"])[0].clone();
    run(&mut s, "sketch.point", json!({"point": [5, 10], "id": "rim"}));
    let d = run(&mut s, "sketch.dimension", json!({"entities": ["rim", axis], "type": "distance"}));
    let param = d["param"].as_str().unwrap().to_string();
    let find = |s: &Session| sketch(s).constraints.iter().find(|c| c.param.as_deref() == Some(param.as_str())).unwrap().clone();
    let cid = find(&s).id;
    assert!(matches!(find(&s).kind, ConstraintKind::PointLineDistance { value, .. } if (value - 5.0).abs() < 1e-9));
    let r = run(&mut s, "sketch.toggle_diameter", json!({"constraint": cid}));
    assert_eq!(r["diameter"], true, "{r}");
    assert!(matches!(find(&s).kind, ConstraintKind::LinearDiameter { value, .. } if (value - 10.0).abs() < 1e-9), "{:?}", find(&s).kind);
    assert_eq!(s.doc.param(&param).unwrap().expr, "10 mm", "the parameter holds the shown (diameter) value");
    // The point's distance from the (infinite) axis line. The axis is free, so the solver may tilt
    // or move it; only the perpendicular distance is fixed, not the x difference.
    let x = |s: &Session| {
        let sk = sketch(s);
        let p = sk.point(sk.point_index("rim").unwrap()).unwrap();
        let solidcraft_sketch::CurveKind::Line { a, b } = sk.curves[sk.curve_index(&axis).unwrap()].kind else { panic!("the axis is a line") };
        let (a, b) = (sk.point(a).unwrap(), sk.point(b).unwrap());
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        ((p.x - a.x) * dy - (p.y - a.y) * dx).abs() / dx.det_hypot(dy)
    };
    assert!((x(&s) - 5.0).abs() < 1e-6, "the point stays put");
    // Saved and reopened, it is still a diameter.
    // The reopened session edits no sketch: it is read by its feature id.
    let sid = s.active_sketch.unwrap();
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!(
        reopened
            .model
            .state()
            .sketch(sid)
            .unwrap()
            .sketch
            .constraints
            .iter()
            .any(|c| matches!(c.kind, ConstraintKind::LinearDiameter { value, .. } if (value - 10.0).abs() < 1e-9)),
        "the diameter survives save and reopen"
    );
    // Typing 12 moves the point to 6 mm.
    run(&mut s, "parameters.change", json!({"name": param, "expression": "12 mm"}));
    assert!((x(&s).abs() - 6.0).abs() < 1e-6, "{}", x(&s));
    // And back to the distance, the point still 6 mm out.
    run(&mut s, "sketch.toggle_diameter", json!({"constraint": cid, "diameter": false}));
    assert!(matches!(find(&s).kind, ConstraintKind::PointLineDistance { value, .. } if (value - 6.0).abs() < 1e-9));

    // Two ordinary lines have no diameter to switch to.
    let l1 = ids(&run(&mut s, "sketch.line", json!({"points": [[30, 0], [30, 40]]}))["curves"])[0].clone();
    let l2 = ids(&run(&mut s, "sketch.line", json!({"points": [[40, 0], [40, 40]]}))["curves"])[0].clone();
    let d2 = run(&mut s, "sketch.dimension", json!({"entities": [l1, l2], "type": "distance"}));
    let p2 = d2["param"].as_str().unwrap().to_string();
    let id2 = sketch(&s).constraints.iter().find(|c| c.param.as_deref() == Some(p2.as_str())).unwrap().id.clone();
    assert!(s.execute("sketch.toggle_diameter", &json!({"constraint": id2})).is_err());
}

#[test]
fn glyphs_and_snaps() {
    let mut s = new_sketch();
    let r = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10], "connect": false}));
    let l = ids(&r["curves"]);
    let g = run(&mut s, "sketch.glyphs", json!({}));
    assert_eq!(g["glyphs"].as_array().unwrap().len(), 4);
    assert!(g["glyphs"][0]["at"].is_array());
    let sn = run(&mut s, "sketch.snap", json!({"at": [20.3, 0.2], "radius": 1}));
    assert_eq!(sn["snaps"][0]["type"], "coincident", "{sn}");
    let sn = run(&mut s, "sketch.snap", json!({"at": [10.2, 0.3], "radius": 1}));
    assert_eq!(sn["snaps"][0]["type"], "midpoint", "{sn}");
    assert_eq!(sn["snaps"][0]["curve"], json!(l[0]));
    let sn = run(&mut s, "sketch.snap", json!({"at": [40, 10.4], "from": [30, 10], "radius": 1}));
    assert!(sn["snaps"].as_array().unwrap().iter().any(|x| x["type"] == "horizontal"), "{sn}");
}

#[test]
fn auto_constrain_refuses_parameter_exhaustion_without_changing_the_design() {
    let mut s = new_sketch();
    run(&mut s, "sketch.circle.center", json!({"center": [20, 15], "radius": 5}));
    s.doc_mut().params = (0..solidcraft_doc::MAX_PARAMS - 1)
        .map(|i| solidcraft_doc::Param { name: format!("p{i}"), expr: "1 mm".into(), unit: "mm".into(), comment: String::new(), model: false })
        .collect();
    let before = s.doc.clone();
    let undo = s.undo.len();
    let error = s.execute("sketch.auto_constrain", &json!({})).unwrap_err();
    assert!(error.to_string().contains("too many parameters"), "{error}");
    assert_eq!(s.doc, before);
    assert_eq!(s.undo.len(), undo);
    let result = run(&mut s, "sketch.auto_constrain", json!({"dimensions": false}));
    assert_eq!(result["dof"], 3);
    assert_eq!(s.doc.params.len(), solidcraft_doc::MAX_PARAMS - 1);
}

/// Three loose lines, 12 degrees of freedom: out of solves, Auto Constrain says it stopped, and
/// run again it goes on from there (#40053).
#[test]
fn auto_constrain_says_when_it_stops_early_and_goes_on_when_run_again() {
    let mut s = new_sketch();
    for (a, b) in [([5, 5], [30, 5]), ([40, 8], [40, 25]), ([10, 30], [25, 42])] {
        run(&mut s, "sketch.line", json!({"points": [a, b]}));
    }
    let id = s.active_sketch.unwrap();
    let mut sk = crate::cmd::sketch_store::read(&s.doc, id).unwrap().clone();
    let mut doc = (*s.doc).clone();
    // The first solve is for the horizontal line, the next run's for the vertical one.
    for left in [11, 10] {
        let solved = solidcraft_sketch::solve(&mut sk.clone());
        let r = super::run_auto(&mut sk, &mut doc, &json!({}), 0, &solved, 1).unwrap();
        assert_eq!((r.dof, r.stopped, r.added.len()), (left, true, 1));
    }
    // Three lengths in one solve, then seven more freedoms among the points' positions.
    let solved = solidcraft_sketch::solve(&mut sk.clone());
    let r = super::run_auto(&mut sk, &mut doc, &json!({}), 0, &solved, 100).unwrap();
    assert_eq!((r.dof, r.stopped, r.added.len()), (0, false, 10));
    // Relations alone leave freedom, but nothing untried.
    let r = run(&mut s, "sketch.auto_constrain", json!({"dimensions": false}));
    assert_eq!(r["dof"], 10);
    assert!(r.get("stopped").is_none(), "{r}");
}

#[test]
fn auto_constrain_fully_constrains_a_rough_sketch() {
    let mut s = new_sketch();
    // A slightly crooked closed rectangle and a circle inside.
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0.004], [40.003, 30], [0, 30.002]], "closed": true}));
    run(&mut s, "sketch.circle.center", json!({"center": [20, 15], "radius": 5}));
    let r = run(&mut s, "sketch.auto_constrain", json!({}));
    assert_eq!(r["dof"], 0, "{r}");
    let si = run(&mut s, "sketch.inspect", json!({}));
    assert_eq!(si["fully_constrained"], true, "{si}");
    let names: Vec<String> = si["constraints"].as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap().to_string()).collect();
    assert!(names.iter().filter(|n| *n == "Horizontal").count() >= 2, "{names:?}");
    assert!(names.iter().any(|n| n == "DiameterDimension"), "{names:?}");
    // From a datum, and finishing.
    let mut s = new_sketch();
    run(&mut s, "sketch.point", json!({"point": [5, 5], "id": "d"}));
    run(&mut s, "sketch.line", json!({"points": [[10, 10], [20, 10]]}));
    let r = run(&mut s, "sketch.finish_auto_constrain", json!({"datum": "d"}));
    assert!(s.active_sketch.is_none());
    assert!(r["added"].as_array().unwrap().len() >= 3, "{r}");
}

/// #43692: a line that ends on an arc it touches, both the same size from the centre, is held
/// there only by the touch. Auto Constrain still makes the two tangent, so the corner stays on
/// the axis when the size changes; it adds nothing once they are.
#[test]
fn auto_constrain_makes_a_line_tangent_to_the_arc_it_only_touches() {
    let mut s = new_sketch();
    run(&mut s, "parameters.add", json!({"name": "D", "expression": "0 mm"}));
    run(&mut s, "sketch.line", json!({"points": [[25.8, 8], [26.101532522, 8]], "infer": false}));
    run(&mut s, "sketch.arc.center_point", json!({"center": "origin", "start": "l1.end", "end": [19.304015126, 19.304015126]}));
    run(&mut s, "sketch.line", json!({"points": ["a1.end", [18.243354955, 18.243354955]], "infer": false}));
    run(&mut s, "sketch.arc.center_point", json!({"center": "origin", "start": "l2.end", "end": [25.8, 0], "clockwise": true}));
    run(&mut s, "sketch.line", json!({"points": ["a2.end", "l1.start"], "infer": false}));
    for (entities, kind, value) in [
        (json!(["a1"]), "radius", "27.3 mm - D"),
        (json!(["a2"]), "radius", "25.8 mm - D"),
        (json!(["origin", "l3"]), "distance", "25.8 mm - D"),
        (json!(["origin", "l1"]), "distance", "8 mm"),
        (json!(["l2", "x"]), "angle", "45 deg"),
    ] {
        run(&mut s, "sketch.dimension", json!({"entities": entities, "type": kind, "value": value, "if_redundant": "driven", "scale_sketch": false}));
    }
    let r = run(&mut s, "sketch.auto_constrain_from_datum", json!({}));
    assert_eq!(r["dof"], 0, "{r}");
    let sk = sketch(&s);
    let (arc, line) = (sk.curve_index("a2").unwrap(), sk.curve_index("l3").unwrap());
    let tangent = |k: &ConstraintKind| matches!(k, ConstraintKind::Tangent { a, b } if [*a, *b] == [arc, line] || [*a, *b] == [line, arc]);
    assert_eq!(sk.constraints.iter().filter(|c| tangent(&c.kind)).count(), 1, "{:?}", sk.constraints);
    run(&mut s, "parameters.change", json!({"name": "D", "expression": "0.1 mm"}));
    let sk = sketch(&s);
    let Some(CurveKind::Line { a, .. }) = sk.curves.get(line).map(|c| &c.kind) else { panic!("a line") };
    let corner = sk.point(*a).unwrap();
    assert!((corner.x - 25.7).abs() < 1e-7 && corner.y.abs() < 1e-7, "{corner:?}");
    let before = sk.constraints.len();
    run(&mut s, "sketch.auto_constrain_from_datum", json!({}));
    assert_eq!(sketch(&s).constraints.len(), before);
}

/// A tangent added by hand where a line's end only touches a circle is worth its place, so it is
/// not called redundant, and a caller that refuses redundant constraints gets it too. A constraint
/// that adds nothing firm is still redundant (#43751).
#[test]
fn a_tangent_by_hand_where_a_line_only_touches_a_circle_is_not_redundant() {
    for refuse in [false, true] {
        let mut s = new_sketch();
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5, "id": "c1"}));
        run(&mut s, "sketch.constraint.fix", json!({"entities": ["c1"]}));
        run(&mut s, "sketch.line", json!({"points": [[5, 0], [5, 10]], "infer": false}));
        run(&mut s, "sketch.constraint.coincident", json!({"a": "l1.start", "b": "c1"}));
        run(&mut s, "sketch.constraint.vertical", json!({"line": "l1"}));
        run(&mut s, "sketch.dimension", json!({"entities": ["origin", "l1.start"], "type": "distance_x", "value": 5}));
        let r = run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "type": "length", "value": 10}));
        assert_eq!(r["sketch"]["dof"], 0, "{r}");
        let mut p = json!({"a": "l1", "b": "c1"});
        if refuse {
            p["if_redundant"] = json!("refuse");
        }
        let r = run(&mut s, "sketch.constraint.tangent", p);
        assert!(r["redundant"].is_null() || r["redundant"] == false, "{r}");
        assert_eq!(r["sketch"]["dof"], 0, "{r}");
        let r =
            run(&mut s, "sketch.dimension", json!({"entities": ["origin", "l1.start"], "type": "distance_y", "value": 0, "if_redundant": "driven"}));
        assert_eq!(r["driven"], true, "the tangent holds the end, so its height says nothing more: {r}");
    }
}

/// #43966: a circle centre that a distance holds on an axis of the origin gets the size across
/// that axis, not a second one along it, so the distance can still be changed.
#[test]
fn auto_constrain_sizes_a_centre_on_an_axis_across_it() {
    for (center, along) in [([10, 0], 'x'), ([0, 10], 'y'), ([-10, 0], 'x')] {
        let mut s = new_sketch();
        run(&mut s, "sketch.circle.center", json!({"center": center, "radius": 3}));
        run(&mut s, "sketch.dimension", json!({"entities": ["c1"], "type": "diameter", "value": "6", "scale_sketch": false}));
        run(&mut s, "sketch.dimension", json!({"entities": ["origin", "c1.center"], "type": "distance", "value": "10", "scale_sketch": false}));
        let r = run(&mut s, "sketch.auto_constrain_from_datum", json!({}));
        assert_eq!((&r["dof"], r["added"].as_array().map(Vec::len)), (&json!(0), Some(1)), "{center:?}: {r}");
        let added = sketch(&s).constraints.last().unwrap().kind.clone();
        let across = match added {
            ConstraintKind::DistanceY { value, .. } => along == 'x' && value.abs() < 1e-9,
            ConstraintKind::DistanceX { value, .. } => along == 'y' && value.abs() < 1e-9,
            _ => false,
        };
        assert!(across, "{center:?}: {added:?}");
        run(&mut s, "parameters.change", json!({"changes": {"d2": "11"}}));
        let sk = sketch(&s);
        let at = sk.center(sk.curve_index("c1").unwrap()).unwrap();
        let want = center.map(|v| f64::from(v) * 1.1);
        assert!((at.x - want[0]).abs() < 1e-7 && (at.y - want[1]).abs() < 1e-7, "{center:?}: {at:?}");
    }
}

/// #43692: a freedom that only touching curves take away, and that Auto Constrain finds nothing
/// for, is not one it reports: the reply's degrees of freedom are the sketch's.
#[test]
fn auto_constrain_reports_the_freedoms_the_sketch_shows() {
    let mut s = new_sketch();
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5, "id": "c1"}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["c1"]}));
    run(&mut s, "sketch.point", json!({"point": [5, 0], "id": "p1"}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "p1", "b": "c1"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["origin", "p1"], "type": "distance_x", "value": 5}));
    run(&mut s, "sketch.line", json!({"points": [[20, 10], [31, 17]], "infer": false}));
    let r = run(&mut s, "sketch.auto_constrain", json!({"dimensions": false}));
    assert_eq!((&r["dof"], &r["sketch"]["dof"]), (&json!(4), &json!(4)), "{r}");
}

/// #43833: a slot with one of its corners on the sketch origin, and the same slot beside it.
#[test]
fn auto_constrain_makes_a_corner_on_the_origin_tangent() {
    for x in [0.0, 5.0] {
        let mut s = new_sketch();
        run(&mut s, "parameters.add", json!({"name": "width", "expression": "16 mm"}));
        run(&mut s, "sketch.arc.center_point", json!({"center": [x + 24.0, -8], "start": [x + 24.0, -16], "end": [x + 24.0, 0], "clockwise": false}));
        run(&mut s, "sketch.line", json!({"points": [[x + 24.0, 0], [x, 0]]}));
        run(&mut s, "sketch.arc.center_point", json!({"center": [x, -8], "start": [x, 0], "end": [x, -16], "clockwise": false}));
        run(&mut s, "sketch.line", json!({"points": [[x, -16], [x + 24.0, -16]]}));
        run(&mut s, "sketch.dimension", json!({"entities": ["a1"], "type": "diameter", "value": "width"}));
        run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "type": "length", "value": 24}));
        let r = run(&mut s, "sketch.auto_constrain_from_datum", json!({}));
        assert_eq!(r["dof"], 0, "{r}");
        let tangents = sketch(&s).constraints.iter().filter(|c| matches!(c.kind, ConstraintKind::Tangent { .. })).count();
        assert_eq!(tangents, 4, "at x = {x}");
        run(&mut s, "parameters.change", json!({"name": "width", "expression": "20 mm"}));
        let sk = sketch(&s);
        for arc in ["a1", "a2"] {
            let radius = sk.radius(sk.curve_index(arc).unwrap()).unwrap();
            assert!((radius - 10.0).abs() < 1e-6, "{arc} at x = {x}: {radius}");
        }
    }
}

/// #40053: judged in groups, the lengths and radii kept are the ones that trying each by itself
/// keeps, and the dimensions come in the order of the curves and then of the points.
#[test]
fn auto_constrain_keeps_the_dimensions_that_one_at_a_time_keeps() {
    let mut s = new_sketch();
    // A rectangle, a triangle at the origin, a slanted four-sided shape, an arc on a line, a circle.
    run(&mut s, "sketch.line", json!({"points": [[10, 10], [30, 10], [30, 25], [10, 25]], "closed": true, "infer": false}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [-20, 3], [-9, 17]], "closed": true, "infer": false}));
    run(&mut s, "sketch.line", json!({"points": [[40, 0], [55, 4], [60, 21], [43, 16]], "closed": true, "infer": false}));
    run(&mut s, "sketch.line", json!({"points": [[5, -30], [25, -26]], "infer": false}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [30, -10], "start": [38, -10], "end": [30, -2]}));
    run(&mut s, "sketch.circle.center", json!({"center": [70, -20], "radius": 6}));
    run(&mut s, "sketch.auto_constrain", json!({"dimensions": false}));
    let drawn = sketch(&s);

    let mut alone = drawn.clone();
    let mut dof = solidcraft_sketch::solve(&mut alone).dof;
    let mut expected = Vec::new();
    for (i, c) in drawn.curves.iter().enumerate() {
        let k = match c.kind {
            CurveKind::Circle { r, .. } => ConstraintKind::Diameter { c: i, value: 2.0 * r },
            CurveKind::Arc { .. } => ConstraintKind::Radius { c: i, value: drawn.radius(i).unwrap() },
            CurveKind::Line { a, b } => ConstraintKind::Length { l: i, value: drawn.point(a).unwrap().dist(drawn.point(b).unwrap()) },
            _ => continue,
        };
        let mut trial = alone.clone();
        trial.add_constraint(k, None).unwrap();
        let rep = solidcraft_sketch::solve(&mut trial);
        if rep.ok() && rep.dof < dof {
            (alone, dof) = (trial, rep.dof);
            expected.push(i);
        }
    }
    assert!(expected.len() < drawn.curves.len(), "the rectangle's third and fourth sides are implied");

    let r = run(&mut s, "sketch.auto_constrain", json!({}));
    assert_eq!(r["dof"], 0, "{r}");
    let after = sketch(&s);
    let added = &after.constraints[drawn.constraints.len()..];
    let sized: Vec<usize> = added.iter().flat_map(|c| c.kind.indices().1).collect();
    assert_eq!(sized, expected);
    let placed: Vec<usize> = added.iter().filter_map(|c| c.kind.indices().0.last().copied()).collect();
    assert!(placed.is_sorted(), "{placed:?}");
    assert!(added.iter().all(|c| c.param.is_some()));
    for i in 0..drawn.points.len() {
        assert!(drawn.point(i).unwrap().dist(after.point(i).unwrap()) < 1e-9, "point {i}");
    }
}

#[test]
fn auto_constrain_dimensions_keep_the_measured_values() {
    for units in ["mm", "in", "m", "km"] {
        let mut s = new_sketch();
        s.doc_mut().units = units.into();
        let id = s.active_sketch.unwrap();
        let points = json!([[0, 0], [40.123456789, 0.000004321], [40.2, 25.987654321], [0.000007, 26], [0, 0]]);
        run(&mut s, "sketch.line", json!({"points": points, "infer": false}));
        let drawn = sketch(&s);
        let r = run(&mut s, "sketch.auto_constrain", json!({"tolerance": 1e-6, "angle_tolerance": 0.0001}));
        assert_eq!(r["dof"], 0, "{units}: {r}");
        let state = s.model.state();
        let after = &state.sketch(id).unwrap().sketch;
        // Horizontal and Vertical level the bottom and left lines (4.3 and 7 µm), as the angle
        // tolerance asks; the dimensions move nothing else.
        for i in 0..drawn.points.len() {
            let (a, b) = (drawn.point(i).unwrap(), after.point(i).unwrap());
            let x = if a.x < 1e-5 { 0.0 } else { a.x };
            assert!((x - b.x).abs() < 1e-8, "{units}, point {i}: {a:?} -> {b:?}");
        }
        let top = |sk: &solidcraft_sketch::Sketch| sk.point(sk.points.len() - 1).unwrap().y;
        assert!((top(&drawn) - top(after)).abs() < 1e-8, "{units}");
    }
}

#[test]
fn auto_constrain_dimensions_construction_curves_without_moving_them() {
    for command in ["sketch.auto_constrain", "sketch.auto_constrain_from_datum", "sketch.finish_auto_constrain"] {
        for (create, params, dimension) in [
            ("sketch.circle.center", json!({"center": [20, 15], "radius": 5}), "diameter"),
            ("sketch.line", json!({"points": [[10, 20], [30, 35]]}), "length"),
            ("sketch.arc.center_point", json!({"center": [20, 15], "start": [25, 15], "end": [20, 20]}), "radius"),
        ] {
            let mut s = new_sketch();
            let curves = run(&mut s, create, params)["curves"].clone();
            run(&mut s, "sketch.construction", json!({"curves": curves, "value": true}));
            let id = s.active_sketch.unwrap();
            let before = sketch(&s);
            let r = run(&mut s, command, json!({"datum": "origin"}));
            assert_eq!(r["dof"], 0, "{command}, {create}: {r}");
            let si = run(&mut s, "sketch.inspect", json!({"sketch": id}));
            assert_eq!(si["fully_constrained"], true, "{si}");
            assert!(si["constraints"].as_array().unwrap().iter().any(|c| c["type"] == dimension), "{si}");
            let state = s.model.state();
            let after = &state.sketch(id).unwrap().sketch;
            assert_eq!(before.curves.len(), after.curves.len());
            assert_eq!(before.points.len(), after.points.len());
            for (a, b) in before.curves.iter().zip(&after.curves) {
                assert_eq!(a.id, b.id);
                assert!(b.construction);
            }
            for (i, _) in before.points.iter().enumerate() {
                assert!(before.point(i).unwrap().dist(after.point(i).unwrap()) < 1e-6);
            }
            for i in 0..before.curves.len() {
                if let Some(radius) = before.radius(i) {
                    assert!((radius - after.radius(i).unwrap()).abs() < 1e-6);
                }
            }
        }
    }
}

#[test]
fn auto_constrain_construction_circle_respects_options_and_existing_constraints() {
    let mut s = new_sketch();
    run(&mut s, "sketch.circle.center", json!({"center": [20, 15], "radius": 5, "construction": true}));
    let r = run(&mut s, "sketch.auto_constrain", json!({"dimensions": false}));
    assert_eq!(r["dof"], 3, "{r}");
    assert!(r["added"].as_array().unwrap().is_empty());
    run(&mut s, "sketch.auto_constrain", json!({}));
    let constrained = sketch(&s);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(run(&mut s, "sketch.inspect", json!({}))["dof"], 3);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(sketch(&s), constrained);
    let r = run(&mut s, "sketch.auto_constrain", json!({}));
    assert!(r["added"].as_array().unwrap().is_empty(), "{r}");
    assert_eq!(sketch(&s), constrained);

    let mut s = new_sketch();
    run(&mut s, "sketch.circle.center", json!({"center": [20, 15], "radius": 5, "construction": true}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": "c1"}));
    let fixed = sketch(&s);
    let r = run(&mut s, "sketch.auto_constrain", json!({}));
    assert!(r["added"].as_array().unwrap().is_empty(), "{r}");
    assert_eq!(sketch(&s), fixed);
}

#[test]
fn internal_freedom_queries_skip_redundancy_and_keep_constraint_acceptance() {
    use solidcraft_sketch::{ConstraintKind, Sketch, profiling::capture};

    let mut sk = Sketch::new();
    let q = sk.add_point(Vec2::new(10.0, 2.0), None).unwrap();
    let k = ConstraintKind::Distance { p: 0, q, value: 10.0 };
    sk.add_constraint(k.clone(), None).unwrap();
    let redundant = sk.add_constraint(k.clone(), None).unwrap();
    let (dof, profile) = capture(|| super::freedom_now(&sk).dof);
    assert_eq!(dof, 1);
    assert_eq!(profile.counters.redundancy_checks, 0);

    let (rejected, profile) = capture(|| super::solved_with(&sk, [&k]));
    assert_eq!(rejected.unwrap().1.dof, dof, "a duplicate is no DOF reduction");
    assert_eq!(profile.counters.redundancy_checks, 0);

    let (accepted, profile) = capture(|| super::solved_with(&sk, [&ConstraintKind::DistanceX { p: 0, q, value: 6.0 }]));
    let (solved, left) = accepted.unwrap();
    assert_eq!(left.dof, 0);
    assert_eq!(profile.counters.redundancy_checks, 0);
    sk = solved;
    let full = solidcraft_sketch::solve(&mut sk);
    assert!(full.ok());
    assert_eq!(full.dof, 0);
    assert!(full.redundant.contains(&redundant), "the final full report must retain diagnostics");
}

#[test]
fn drawing_infers_tangent_and_perpendicular() {
    let mut s = new_sketch();
    let l1 = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 10]], "infer": true}))["curves"])[0].clone();
    let r = run(&mut s, "sketch.line", json!({"points": [format!("{l1}.end"), [20, 0]], "infer": true}));
    assert_eq!(r["constraints"].as_array().unwrap().len(), 1, "{r}");
    let a = ids(&run(&mut s, "sketch.arc.center_point", json!({"center": [50, 0], "start": [60, 0], "end": [50, 10]}))["curves"])[0].clone();
    let r = run(&mut s, "sketch.line", json!({"points": [format!("{a}.end"), [30, 10]], "infer": true}));
    let si = run(&mut s, "sketch.inspect", json!({}));
    let names: Vec<&str> = si["constraints"].as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap()).collect();
    assert!(names.contains(&"Perpendicular") && names.contains(&"Tangent"), "{names:?} {r}");
}

#[test]
fn smart_constrain_and_driven_toggle() {
    let mut s = new_sketch();
    let a = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0.5]]}))["curves"])[0].clone();
    let b = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 5], [10, 6]]}))["curves"])[0].clone();
    let r = run(&mut s, "sketch.constrainer", json!({"entities": [a]}));
    assert_eq!(r["type"], "Horizontal");
    let r = run(&mut s, "sketch.constrainer", json!({"entities": [a, b]}));
    assert_eq!(r["type"], "Parallel");
    let c1 = ids(&run(&mut s, "sketch.circle.center", json!({"center": [50, 0], "radius": 5}))["curves"])[0].clone();
    let c2 = ids(&run(&mut s, "sketch.circle.center", json!({"center": [50.3, 0.2], "radius": 3}))["curves"])[0].clone();
    let r = run(&mut s, "sketch.constrainer", json!({"entities": [c1, c2]}));
    assert_eq!(r["type"], "Concentric");
    // Driven toggle.
    let d = run(&mut s, "sketch.dimension", json!({"entities": [c1], "value": 10}));
    let g = run(&mut s, "sketch.glyphs", json!({}));
    let did = g["glyphs"].as_array().unwrap().iter().find(|x| x["param"] == d["param"]).unwrap()["id"].as_str().unwrap().to_string();
    let r = run(&mut s, "sketch.toggle_driven", json!({"constraint": did}));
    assert_eq!(r["driven"], true);
    assert!(s.doc.param(d["param"].as_str().unwrap()).is_none(), "the parameter goes");
    let r = run(&mut s, "sketch.toggle_driven", json!({"constraint": did}));
    assert_eq!(r["driven"], false);
}

/// #7499: a circle's or an arc's dimension switches between its radius and its diameter, the
/// circle keeping its size: the parameter is halved or doubled, an expression wrapped.
#[test]
fn a_radius_dimension_switches_to_a_diameter_and_back() {
    use solidcraft_sketch::ConstraintKind;
    let mut s = new_sketch();
    let dim = |s: &Session, param: &str| sketch(s).constraints.iter().find(|c| c.param.as_deref() == Some(param)).unwrap().clone();
    let c1 = ids(&run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}))["curves"])[0].clone();
    let d = run(&mut s, "sketch.dimension", json!({"entities": [c1]}));
    let p1 = d["param"].as_str().unwrap().to_string();
    let did = dim(&s, &p1).id;
    assert!(matches!(dim(&s, &p1).kind, ConstraintKind::Diameter { .. }), "a circle is dimensioned by its diameter");
    let r = run(&mut s, "sketch.toggle_diameter", json!({"constraint": did}));
    assert_eq!(r["diameter"], false, "{r}");
    assert!(matches!(dim(&s, &p1).kind, ConstraintKind::Radius { value, .. } if (value - 10.0).abs() < 1e-9), "{:?}", dim(&s, &p1).kind);
    assert_eq!(s.doc.param(&p1).unwrap().expr, "10 mm");
    assert!((sketch(&s).radius(0).unwrap() - 10.0).abs() < 1e-9, "the circle keeps its size");
    // Asking for what it already is changes nothing; then back to the diameter.
    let r = run(&mut s, "sketch.toggle_diameter", json!({"constraint": did, "diameter": false}));
    assert_eq!(r["diameter"], false, "{r}");
    run(&mut s, "sketch.toggle_diameter", json!({"constraint": did}));
    assert!(matches!(dim(&s, &p1).kind, ConstraintKind::Diameter { value, .. } if (value - 20.0).abs() < 1e-9));
    assert_eq!(s.doc.param(&p1).unwrap().expr, "20 mm");

    // An expression is wrapped, so it still reads the parameters it names.
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "30 mm"}));
    let c2 = ids(&run(&mut s, "sketch.circle.center", json!({"center": [50, 0], "radius": 10}))["curves"])[0].clone();
    let p2 = run(&mut s, "sketch.dimension", json!({"entities": [c2], "value": "w"}))["param"].as_str().unwrap().to_string();
    let d2 = dim(&s, &p2).id;
    run(&mut s, "sketch.toggle_diameter", json!({"constraint": d2}));
    assert_eq!(s.doc.param(&p2).unwrap().expr, "(w) / 2");
    assert!((sketch(&s).radius(1).unwrap() - 15.0).abs() < 1e-6, "{:?}", sketch(&s).radius(1));

    // Another user of the parameter would change size with it: refused, nothing changes.
    run(&mut s, "parameters.add", json!({"name": "k", "expression": format!("{p1} + 1 mm")}));
    let e = s.execute("sketch.toggle_diameter", &json!({"constraint": did})).unwrap_err().to_string();
    assert!(e.contains("also used by parameter k"), "{e}");
    assert!(matches!(dim(&s, &p1).kind, ConstraintKind::Diameter { .. }));
    assert_eq!(s.doc.param(&p1).unwrap().expr, "20 mm");

    // An arc's driven radius becomes its driven diameter; a line's length is no radius.
    let a = ids(&run(&mut s, "sketch.arc.center_point", json!({"center": [0, 80], "start": [20, 80], "sweep": 90}))["curves"])[0].clone();
    run(&mut s, "sketch.dimension", json!({"entities": [a], "driven": true}));
    let arc = sketch(&s).curves.iter().position(|c| c.id == a).unwrap();
    let driven = sketch(&s).constraints.iter().find(|c| matches!(c.kind, ConstraintKind::Radius { c, .. } if c == arc)).unwrap().clone();
    assert!(driven.driven && driven.param.is_none());
    run(&mut s, "sketch.toggle_diameter", json!({"constraint": driven.id}));
    let now = sketch(&s).constraints.iter().find(|c| c.id == driven.id).unwrap().clone();
    assert!(now.driven && matches!(now.kind, ConstraintKind::Diameter { value, .. } if (value - 40.0).abs() < 1e-6), "{now:?}");
    let l = ids(&run(&mut s, "sketch.line", json!({"points": [[0, -50], [10, -50]]}))["curves"])[0].clone();
    let pl = run(&mut s, "sketch.dimension", json!({"entities": [l], "value": 10}))["param"].as_str().unwrap().to_string();
    let dl = dim(&s, &pl).id;
    let e = s.execute("sketch.toggle_diameter", &json!({"constraint": dl})).unwrap_err().to_string();
    assert!(e.contains("is not a circle's or an arc's radius or diameter dimension"), "{e}");
}

/// #4691: a point put on a line's midpoint snap is held there (a MidPoint constraint), and one
/// put on a curve stays on it, as a line's end does: they no longer move freely.
#[test]
fn a_point_on_a_midpoint_or_a_curve_snap_is_held_there() {
    let mut s = new_sketch();
    let l = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0]]}))["curves"])[0].clone();
    let m = run(&mut s, "sketch.point", json!({"point": format!("mid:{l}")}))["point"].as_str().unwrap().to_string();
    let on = run(&mut s, "sketch.point", json!({"point": format!("on:{l}:5,0.2")}))["point"].as_str().unwrap().to_string();
    let si = run(&mut s, "sketch.inspect", json!({}));
    let names: Vec<&str> = si["constraints"].as_array().unwrap().iter().filter_map(|c| c["name"].as_str()).collect();
    assert!(names.contains(&"MidPoint") && names.contains(&"Coincident"), "{si}");
    // Lengthen the line: the midpoint's point follows the middle, the other stays on the line.
    run(&mut s, "sketch.move_point", json!({"point": format!("{l}.end"), "to": [40, 0]}));
    let sk = sketch(&s);
    let at = |id: &str| sk.resolve_point(id).and_then(|i| sk.point(i)).unwrap();
    assert!(at(&m).dist(Vec2::new(20.0, 0.0)) < 1e-7, "{:?}", at(&m));
    assert!(at(&on).y.abs() < 1e-7, "{:?}", at(&on));
    // A snap that can't be read is refused and makes nothing (it was answered as a point).
    let points = sk.points.len();
    for bad in ["on:c1:abc", "on:c1", "on:c1:1,2,3", "on:l1:1"] {
        let e = s.execute("sketch.point", &json!({"point": bad.replace("l1", &l)})).unwrap_err().to_string();
        assert!(e.contains("is not a snap it takes"), "{bad}: {e}");
    }
    assert_eq!(sketch(&s).points.len(), points, "nothing made");
}

#[test]
fn drawing_from_a_line_midpoint_keeps_it_there() {
    let mut s = new_sketch();
    let l = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0]]}))["curves"])[0].clone();
    let r = run(&mut s, "sketch.line", json!({"points": [format!("mid:{l}"), [10, 15]]}));
    let si = run(&mut s, "sketch.inspect", json!({}));
    assert!(si["constraints"].as_array().unwrap().iter().any(|c| c["name"] == "MidPoint"), "{si}");
    // Lengthen the first line: the second one's start follows the middle.
    run(&mut s, "sketch.move_point", json!({"point": format!("{l}.end"), "to": [40, 0]}));
    let sk = sketch(&s);
    let n = ids(&r["curves"])[0].clone();
    let st = sk.resolve_point(&format!("{n}.start")).and_then(|i| sk.point(i)).unwrap();
    let a = sk.resolve_point(&format!("{l}.start")).and_then(|i| sk.point(i)).unwrap();
    let b = sk.resolve_point(&format!("{l}.end")).and_then(|i| sk.point(i)).unwrap();
    assert!(st.dist((a + b) * 0.5) < 1e-7, "{st:?}");
}

/// #26218: a slot whose length is dimensioned still has its position and turn free, so its
/// centre (or centre line) goes to a fixed line's middle as a rigid move, keeping its shape.
#[test]
fn a_dimensioned_slot_moves_whole_onto_a_fixed_lines_midpoint() {
    for a in ["p5", "l4"] {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, 12]]}));
        run(&mut s, "sketch.constraint.fix", json!({"entities": ["l1"]}));
        run(&mut s, "sketch.slot.overall", json!({"p0": [20, 8], "p1": [20, 1], "width": 2.54}));
        run(&mut s, "sketch.dimension", json!({"entities": ["l4"], "value": "3.81"}));
        // `l4` spans the outer ends of an Overall Slot, so its width must be dimensioned to hold
        // the radius at 1.27 while the overall length moves from 7.0 to 3.81 (#35713).
        run(&mut s, "sketch.dimension", json!({"entities": ["a1"], "type": "diameter", "value": "2.54"}));
        run(&mut s, "sketch.constraint.midpoint", json!({"a": a, "b": "l1"}));
        let sk = sketch(&s);
        let at = |id: &str| sk.resolve_point(id).and_then(|i| sk.point(i)).unwrap();
        assert!(at("p5").dist(Vec2::new(0.0, 6.0)) < 1e-6, "{a}: {:?}", at("p5"));
        assert!(line_midpoint(&sk, "l4").dist(Vec2::new(0.0, 6.0)) < 1e-6, "{a}");
        assert!((at("l4.start").dist(at("l4.end")) - 3.81).abs() < 1e-6, "{a}: the length holds");
        // The fixed line stays, and the slot keeps its width (2.54) and overall length (3.81), so
        // each straight side is overall length minus width (3.81 - 2.54 = 1.27).
        assert!(at("l1.start").dist(Vec2::new(0.0, 0.0)) < 1e-9 && at("l1.end").dist(Vec2::new(0.0, 12.0)) < 1e-9, "{a}");
        for side in ["l2", "l3"] {
            assert!((at(&format!("{side}.start")).dist(at(&format!("{side}.end"))) - (3.81 - 2.54)).abs() < 1e-6, "{a}: {side}");
        }
        let width = at("l2.start").dist(at("l3.end")).min(at("l2.start").dist(at("l3.start")));
        assert!((width - 2.54).abs() < 1e-6, "{a}: width {width}");
    }
}

#[test]
fn drawing_onto_a_curve_keeps_the_point_on_it() {
    let mut s = new_sketch();
    let c = ids(&run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}))["curves"])[0].clone();
    let r = run(&mut s, "sketch.line", json!({"points": [format!("on:{c}:7.2,7.1"), [30, 30]]}));
    let n = ids(&r["curves"])[0].clone();
    run(&mut s, "sketch.dimension", json!({"entities": [c], "value": 16}));
    let sk = sketch(&s);
    let st = sk.resolve_point(&format!("{n}.start")).and_then(|i| sk.point(i)).unwrap();
    let cc = sk.center(sk.curve_index(&c).unwrap()).unwrap();
    assert!((st.dist(cc) - 8.0).abs() < 1e-7, "{st:?} {cc:?}");
}

#[test]
fn drawing_at_a_curve_crossing_keeps_the_point_on_both() {
    let mut s = new_sketch();
    let a = ids(&run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}))["curves"])[0].clone();
    let b = ids(&run(&mut s, "sketch.circle.center", json!({"center": [10, 0], "radius": 10}))["curves"])[0].clone();
    let hi = [5.0, 5.0 * 3.0f64.sqrt()];
    let r = run(&mut s, "sketch.line", json!({"points": [format!("x:{a}+{b}:{},{}", hi[0], hi[1]), [40, 10]], "infer": false, "connect": false}));
    let n = ids(&r["curves"])[0].clone();
    let sk = sketch(&s);
    let st = sk.resolve_point(&format!("{n}.start")).and_then(|i| sk.point(i)).unwrap();
    assert!(st.dist(Vec2::new(hi[0], hi[1])) < 1e-6, "{st:?}");
    let start = sk.resolve_point(&format!("{n}.start")).unwrap();
    let ia = sk.curve_index(&a).unwrap();
    let ib = sk.curve_index(&b).unwrap();
    let on = |c: usize| {
        sk.constraints.iter().any(|k| matches!(k.kind, crate::sketch::ConstraintKind::PointOnCurve { p, c: curve } if p == start && curve == c))
    };
    assert!(on(ia) && on(ib), "{:?}", sk.constraints);
    run(&mut s, "sketch.dimension", json!({"entities": [a], "value": 12}));
    let sk = sketch(&s);
    let st = sk.resolve_point(&format!("{n}.start")).and_then(|i| sk.point(i)).unwrap();
    assert!(sk.shape(ia).expect("circle a").dist(st) < 1e-5, "on the resized circle: {st:?}");
    assert!(sk.shape(ib).expect("circle b").dist(st) < 1e-5, "still on the other circle: {st:?}");
    assert!(st.y > 0.0, "the upper crossing: {st:?}");
}

/// #15387: `sketch.point` at a curve crossing (`"x:<a>+<b>:x,y"`) holds the point on both curves
/// with `PointOnCurve` constraints, so moving one curve slides the point along the other rather
/// than leaving it behind.
#[test]
fn a_point_at_a_curve_crossing_is_held_on_both() {
    let mut s = new_sketch();
    let a = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 20]], "infer": false}))["curves"])[0].clone();
    let b = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 20], [20, 0]], "infer": false}))["curves"])[0].clone();
    let p = run(&mut s, "sketch.point", json!({"point": format!("x:{a}+{b}:10.2,9.8")}))["point"].as_str().unwrap().to_string();
    let sk = sketch(&s);
    let pi = sk.resolve_point(&p).unwrap();
    let (ia, ib) = (sk.curve_index(&a).unwrap(), sk.curve_index(&b).unwrap());
    assert!(sk.point(pi).unwrap().dist(Vec2::new(10.0, 10.0)) < 1e-9);
    for ci in [ia, ib] {
        assert!(sk.constraints.iter().any(|k| matches!(k.kind, crate::sketch::ConstraintKind::PointOnCurve { p: q, c } if q == pi && c == ci)));
    }
    // Move one line's end: the point stays on both lines at their new crossing.
    run(&mut s, "sketch.constraint.fix", json!({"entity": b}));
    run(&mut s, "sketch.move_point", json!({"point": format!("{a}.end"), "to": [20, 10]}));
    let sk = sketch(&s);
    let at = sk.point(sk.resolve_point(&p).unwrap()).unwrap();
    let want = Vec2::new(40.0 / 3.0, 20.0 / 3.0);
    assert!(at.dist(want) < 1e-6, "at {at:?}, expected {want:?}");
    assert!(sk.shape(ia).unwrap().dist(at) < 1e-6 && sk.shape(ib).unwrap().dist(at) < 1e-6);
}

#[test]
fn drawing_at_an_infinite_line_crossing_keeps_the_point_on_both() {
    let mut s = new_sketch();
    let a = ids(&run(&mut s, "sketch.construction_line.vertical", json!({"at": [20, 40]}))["curves"])[0].clone();
    let b = ids(&run(&mut s, "sketch.construction_line.horizontal", json!({"at": [40, 15]}))["curves"])[0].clone();
    let r = run(&mut s, "sketch.line", json!({"points": [format!("x:{a}+{b}:20.4,15.4"), [30, 25]], "infer": false, "connect": false}));
    let line = ids(&r["curves"])[0].clone();
    let sk = sketch(&s);
    let start = sk.resolve_point(&format!("{line}.start")).unwrap();
    assert!(sk.point(start).unwrap().dist(Vec2::new(20.0, 15.0)) < 1e-9);
    for name in [a, b] {
        let curve = sk.curve_index(&name).unwrap();
        assert!(sk.constraints.iter().any(|k| matches!(k.kind, crate::sketch::ConstraintKind::PointOnCurve { p, c } if p == start && c == curve)));
    }
    let before_undo = s.doc.to_json();
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(sketch(&s).curves.len(), 2);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc.to_json(), before_undo);
}

#[test]
fn drawing_at_a_curve_crossing_refuses_hostile_arguments() {
    let mut s = new_sketch();
    let a = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "infer": false}))["curves"])[0].clone();
    let b = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 10], [10, 10]], "infer": false}))["curves"])[0].clone();
    for p in [
        json!({"points": ["x:", [1, 1]]}),
        json!({"points": [format!("x:{a}:1,1"), [1, 1]]}),
        json!({"points": [format!("x:{a}+{a}:5,0"), [1, 1]]}),
        json!({"points": [format!("x:{a}+{b}:nan,0"), [1, 1]]}),
        json!({"points": [format!("x:{a}+{b}:1,2,3"), [1, 1]]}),
        json!({"points": ["x:missing+also:0,0", [1, 1]]}),
        json!({"points": [format!("x:{a}+{b}:5,5"), [1, 1]]}),
        json!({"points": [format!("x:{}+{b}:0,0", "z".repeat(200)), [1, 1]]}),
    ] {
        assert!(s.execute("sketch.line", &p).is_err(), "{p}");
    }
}

/// A faucet spout path: a vertical riser, a horizontal top and an outlet sloping down, joined
/// by fillets. The riser points up and the outlet down-left, so their directions are 150° apart
/// while the lines meet at 30°.
fn spout() -> Session {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[795, 955], [795, 1068], [689, 1068], [661, 1020]], "ids": ["l1", "l2", "l3"]}));
    run(&mut s, "sketch.fillet", json!({"point": "l1.end", "radius": 50}));
    run(&mut s, "sketch.fillet", json!({"point": "l2.end", "radius": 35}));
    run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": "l1", "mode": "vertical"}));
    run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": "l2", "mode": "horizontal"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["origin", "l1.start"], "type": "horizontal", "value": 795}));
    run(&mut s, "sketch.dimension", json!({"entities": ["origin", "l1.start"], "type": "vertical", "value": 955}));
    run(&mut s, "sketch.dimension", json!({"entities": ["origin", "l2.start"], "type": "vertical", "value": 1068}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l3.end", "l1.start"], "type": "horizontal", "value": 134}));
    let d = run(&mut s, "sketch.dimension", json!({"entities": ["origin", "l3.end"], "type": "vertical", "value": 1020}));
    assert_eq!(d["sketch"]["dof"], 1, "{d}");
    s
}

/// The angle (degrees, 0..=90) between two lines of the active sketch.
fn line_angle(s: &Session, a: &str, b: &str) -> f64 {
    let sk = sketch(s);
    let dir = |l: &str| {
        let c = sk.curve_index(l).unwrap();
        let (p, q) = crate::cmd::sketch::line_pts(&sk, c).unwrap();
        q - p
    };
    let (u, v) = (dir(a), dir(b));
    let t = u.cross(v).abs().det_atan2(u.dot(v)).to_degrees();
    t.min(180.0 - t)
}

#[test]
fn an_angle_between_lines_takes_the_reading_nearest_its_value_and_reports_degrees() {
    // The riser and the outlet are not adjacent and meet at 30°; their directions are 150°
    // apart. Asking for 30° used to swing the outlet round and was refused as over-constraining.
    for ents in [["l1", "l3"], ["l3", "l1"]] {
        let mut s = spout();
        let d = run(&mut s, "sketch.dimension", json!({"entities": ents, "type": "angle", "value": "30 deg"}));
        assert_eq!(d["sketch"]["dof"], 0, "{d}");
        assert_eq!(d["unit"], "deg", "{d}");
        assert!((d["measured"].as_f64().unwrap() - 30.0).abs() < 1e-6, "{d}");
        assert!((line_angle(&s, "l1", "l3") - 30.0).abs() < 1e-6);
    }
    // The other reading still works, and the adjacent top line measures 60° the same way.
    let mut s = spout();
    let d = run(&mut s, "sketch.dimension", json!({"entities": ["l1", "l3"], "value": "150 deg"}));
    assert_eq!(d["sketch"]["dof"], 0, "{d}");
    assert!((line_angle(&s, "l1", "l3") - 30.0).abs() < 1e-6);
    let mut s = spout();
    let d = run(&mut s, "sketch.dimension", json!({"entities": ["l2", "l3"], "value": "60 deg"}));
    assert!((d["measured"].as_f64().unwrap() - 60.0).abs() < 1e-6, "{d}");
    // Without a value the acute angle is kept as it is.
    let mut s = spout();
    let d = run(&mut s, "sketch.dimension", json!({"entities": ["l1", "l3"]}));
    let e = d["expression"].as_str().unwrap();
    assert!(e.ends_with(" deg") && (e.trim_end_matches(" deg").parse::<f64>().unwrap() - 30.3).abs() < 0.1, "{d}");
    // Lengths report millimetres.
    let d = run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "driven": true}));
    assert_eq!(d["unit"], "mm", "{d}");
}

#[test]
fn an_angle_between_two_lines_from_one_point_measures_the_angle_between_them() {
    // #2724: two radii of a circle 120° apart measured 60°, and 150° apart 30°.
    for deg in [30.0_f64, 60.0, 90.0, 120.0, 150.0] {
        let far = [20.0 * deg.to_radians().det_cos(), 20.0 * deg.to_radians().det_sin()];
        // Both drawn out from the centre, the second drawn in towards it, or a corner.
        let shapes = [
            vec![json!([[0, 0], [20, 0]]), json!([[0, 0], far])],
            vec![json!([[0, 0], [20, 0]]), json!([far, [0, 0]])],
            vec![json!([[20, 0], [0, 0], far])],
        ];
        for (i, lines) in shapes.iter().enumerate() {
            let mut s = new_sketch();
            for pts in lines {
                run(&mut s, "sketch.line", json!({"points": pts, "connect": false}));
            }
            let d = run(&mut s, "sketch.dimension", json!({"entities": ["l1", "l2"]}));
            assert!((d["measured"].as_f64().unwrap() - deg).abs() < 1e-4, "{deg}° shape {i}: {d}");
        }
        // A value turns the corner's sides to it, keeping them on the same side of each other.
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points": [[20, 0], [0, 0], far], "connect": false}));
        let want = deg + 10.0;
        let d = run(&mut s, "sketch.dimension", json!({"entities": ["l1", "l2"], "value": format!("{want} deg")}));
        assert!((d["measured"].as_f64().unwrap() - want).abs() < 1e-6, "{deg}°: {d}");
        let sk = sketch(&s);
        let line = |l: &str| crate::cmd::sketch::line_pts(&sk, sk.curve_index(l).unwrap()).unwrap();
        let ((a0, a1), (b0, b1)) = (line("l1"), line("l2"));
        assert!(a1.dist(b0) < 1e-9, "the corner stays joined");
        let (ra, rb) = (a0 - a1, b1 - b0);
        let between = ra.cross(rb).abs().det_atan2(ra.dot(rb)).to_degrees();
        assert!((between - want).abs() < 1e-6, "{deg}°: the sides are {between}° apart");
    }
    // Lines that share no end keep the acute reading.
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0]], "connect": false}));
    run(&mut s, "sketch.line", json!({"points": [[30, 10], [40, 27.3205]], "connect": false}));
    let d = run(&mut s, "sketch.dimension", json!({"entities": ["l1", "l2"]}));
    assert!((d["measured"].as_f64().unwrap() - 60.0).abs() < 1e-3, "{d}");
}

#[test]
fn symmetry_moves_a_free_line_between_two_fixed_lines() {
    // #1796: with both mirrored lines fixed, the symmetry line between them (a free construction
    // line) is the one to move; it was refused as "neither entity can move".
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, 20]], "ids": ["left"]}));
    run(&mut s, "sketch.line", json!({"points": [[10, 0], [10, 20]], "ids": ["right"]}));
    run(&mut s, "sketch.line", json!({"points": [[3, 0], [3, 20]], "construction": true, "ids": ["mid"]}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["left", "right"]}));
    run(&mut s, "sketch.constraint.symmetry", json!({"a": "left", "b": "right", "line": "mid"}));
    let sk = sketch(&s);
    let at = |r: &str| sk.point(sk.resolve_point(r).unwrap()).unwrap();
    for end in ["mid.start", "mid.end"] {
        assert!((at(end).x - 5.0).abs() < 1e-7, "{end} at {:?}", at(end));
    }
    for (end, x) in [("left.start", 0.0), ("left.end", 0.0), ("right.start", 10.0), ("right.end", 10.0)] {
        assert!((at(end).x - x).abs() < 1e-9, "{end} moved to {:?}", at(end));
    }
}

/// A 20 x 10 rectangle (sides l1..l4; left = l4 and right = l2 run in opposite directions) and a
/// free vertical line at x = -20 as the symmetry line (#2940, #2961).
fn rectangle_and_axis(dimension_left: bool) -> (Session, Vec<String>) {
    let mut s = new_sketch();
    let r = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-12, 0], "p1": [8, 10]}));
    let sides = ids(&r["curves"]);
    run(&mut s, "sketch.line", json!({"points": [[-20, -5], [-20, 15]], "construction": true, "ids": ["axis"]}));
    if dimension_left {
        run(&mut s, "sketch.dimension", json!({"entities": [sides[3].clone()], "value": 10}));
    }
    (s, sides)
}

/// Both sides keep their `height` and their ends mirror in x about `axis_x`.
fn assert_sides_mirror_with_height(s: &Session, left: &str, right: &str, axis_x: f64, height: f64) {
    let sk = sketch(s);
    let at = |r: String| sk.point(sk.resolve_point(&r).unwrap()).unwrap();
    for side in [left, right] {
        let (a, b) = (at(format!("{side}.start")), at(format!("{side}.end")));
        assert!(((a.y - b.y).abs() - height).abs() < 1e-3, "{side} height {:?} {:?}", a, b);
        assert!((a.x - b.x).abs() < 1e-7, "{side} not vertical: {:?} {:?}", a, b);
    }
    let (l, r) = (at(format!("{left}.start")), at(format!("{right}.start")));
    assert!((l.x + r.x - 2.0 * axis_x).abs() < 1e-6, "sides not mirrored: {l:?} {r:?}");
}

#[test]
fn symmetry_of_rectangle_sides_keeps_their_height() {
    // #2940: the opposite sides of a rectangle run in opposite directions, so pairing their ends
    // by index forced both heights to 0.
    let (mut s, sides) = rectangle_and_axis(false);
    run(&mut s, "sketch.constraint.symmetry", json!({"a": sides[3], "b": sides[1], "line": "axis"}));
    assert_sides_mirror_with_height(&s, &sides[3], &sides[1], -20.0, 10.0);
}

#[test]
fn symmetry_of_a_dimensioned_rectangle_side_is_accepted() {
    // #2961: with a length on a side, the same symmetry was refused as "neither entity can move".
    let (mut s, sides) = rectangle_and_axis(true);
    run(&mut s, "sketch.constraint.symmetry", json!({"a": sides[3], "b": sides[1], "line": "axis"}));
    assert_sides_mirror_with_height(&s, &sides[3], &sides[1], -20.0, 10.0);
}

#[test]
fn symmetry_of_rectangle_sides_with_swapped_arguments() {
    let (mut s, sides) = rectangle_and_axis(true);
    run(&mut s, "sketch.constraint.symmetry", json!({"a": sides[1], "b": sides[3], "line": "axis"}));
    assert_sides_mirror_with_height(&s, &sides[3], &sides[1], -20.0, 10.0);
}

#[test]
fn symmetry_of_rectangle_sides_about_the_y_axis() {
    let mut s = new_sketch();
    let r = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-12, 0], "p1": [8, 10]}));
    let sides = ids(&r["curves"]);
    run(&mut s, "sketch.dimension", json!({"entities": [sides[3].clone()], "value": 10}));
    run(&mut s, "sketch.constraint.symmetry", json!({"a": sides[3], "b": sides[1], "line": "y"}));
    assert_sides_mirror_with_height(&s, &sides[3], &sides[1], 0.0, 10.0);
}

#[test]
fn symmetry_slides_a_rectangle_whose_width_is_dimensioned() {
    // #4030: with the width fixed, the second side can't move on its own and the axis never
    // moves, so the symmetry was refused as "neither entity can move". The whole rectangle slides
    // sideways instead, keeping its 42 mm width.
    let mut s = new_sketch();
    let r = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-19, -16], "p1": [23, 10], "construction": true}));
    let sides = ids(&r["curves"]);
    run(&mut s, "sketch.dimension", json!({"entities": [sides[0].clone()], "value": 42}));
    run(&mut s, "sketch.constraint.symmetry", json!({"a": sides[3], "b": sides[1], "line": "y"}));
    assert_sides_mirror_with_height(&s, &sides[3], &sides[1], 0.0, 26.0);
    let sk = sketch(&s);
    let at = |r: String| sk.point(sk.resolve_point(&r).unwrap()).unwrap();
    let (l, r) = (at(format!("{}.start", sides[3])), at(format!("{}.start", sides[1])));
    assert!((r.x - l.x - 42.0).abs() < 1e-6 && (l.x + 21.0).abs() < 1e-6, "sides at ±21: {l:?} {r:?}");
}

#[test]
fn symmetry_of_two_corners_of_one_edge_about_the_origin() {
    // #4850: two corners of the same rectangle edge, symmetric about the origin point, were
    // refused as "neither entity can move" although sliding the rectangle meets it.
    let mut s = new_sketch();
    let r = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-12, -6], "p1": [18, 10]}));
    let sides = ids(&r["curves"]);
    let sk = sketch(&s);
    let bottom = sides
        .iter()
        .find(|id| {
            let (a, b) = line_ends(&sk, id);
            (a.y + 6.0).abs() < 1e-9 && (b.y + 6.0).abs() < 1e-9
        })
        .unwrap_or_else(|| panic!("no bottom side in {sides:?}"))
        .clone();
    run(&mut s, "sketch.constraint.symmetry", json!({"a": format!("{bottom}.start"), "b": format!("{bottom}.end"), "point": "origin"}));
    let sk = sketch(&s);
    let (a, b) = line_ends(&sk, &bottom);
    assert!((a.x + b.x).abs() < 1e-6 && (a.y + b.y).abs() < 1e-6, "corners not mirrored about the origin: {a:?} {b:?}");
    assert!(a.y.abs() < 1e-6 && b.y.abs() < 1e-6, "corners not on y = 0: {a:?} {b:?}");
    assert!((a.x - b.x).abs() > 1.0, "the bottom side collapsed: {a:?} {b:?}");
    for corner in [a, b] {
        let met = sides.iter().filter(|id| **id != bottom).any(|id| {
            let (p, q) = line_ends(&sk, id);
            p.dist(corner) < 1e-6 || q.dist(corner) < 1e-6
        });
        assert!(met, "no adjacent side meets the corner {corner:?}");
    }
}

#[test]
fn symmetry_pairs_the_ends_of_fixed_lines_drawn_the_opposite_way() {
    // #1796: the sides of a face outline run in opposite directions (up one side, down the
    // other). Pairing start with start asked for a reflection no line gives, and centring a
    // construction line between them was refused as "neither entity can move".
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, 20]], "ids": ["left"]}));
    run(&mut s, "sketch.line", json!({"points": [[10, 20], [10, 0]], "ids": ["right"]}));
    run(&mut s, "sketch.line", json!({"points": [[3, 2], [3, 18]], "construction": true, "ids": ["mid"]}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["left", "right"]}));
    run(&mut s, "sketch.constraint.symmetry", json!({"a": "left", "b": "right", "line": "mid"}));
    let sk = sketch(&s);
    let at = |r: &str| sk.point(sk.resolve_point(r).unwrap()).unwrap();
    for end in ["mid.start", "mid.end"] {
        assert!((at(end).x - 5.0).abs() < 1e-7, "{end} at {:?}", at(end));
    }
    assert!((at("mid.end").y - at("mid.start").y - 16.0).abs() < 1e-7, "the line keeps its length");
}

#[test]
fn symmetry_pairs_ends_by_their_mirror_images() {
    // Free lines: each `b` end goes to the mirror image of the `a` end nearest it, so a line
    // drawn either way round mirrors without flipping, and lines meeting at the axis (a V) or
    // end to end along it keep their pairs.
    for (a, b, axis, want) in [
        ([[0.0, 0.0], [0.0, 20.0]], [[10.0, 21.0], [10.0, 1.0]], [[5.0, -5.0], [5.0, 30.0]], [[10.0, 20.0], [10.0, 0.0]]),
        ([[0.0, 0.0], [4.0, 10.0]], [[10.0, 1.0], [6.0, 9.0]], [[5.0, -5.0], [5.0, 30.0]], [[10.0, 0.0], [6.0, 10.0]]),
        ([[0.0, 0.0], [10.0, 0.0]], [[29.0, 1.0], [21.0, -1.0]], [[15.0, -5.0], [15.0, 5.0]], [[30.0, 0.0], [20.0, 0.0]]),
    ] {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points": a, "ids": ["a"]}));
        run(&mut s, "sketch.line", json!({"points": b, "ids": ["b"]}));
        run(&mut s, "sketch.line", json!({"points": axis, "construction": true, "ids": ["m"]}));
        run(&mut s, "sketch.constraint.fix", json!({"entities": ["a", "m"]}));
        run(&mut s, "sketch.constraint.symmetry", json!({"a": "a", "b": "b", "line": "m"}));
        let sk = sketch(&s);
        let at = |r: &str| sk.point(sk.resolve_point(r).unwrap()).unwrap();
        for (end, [x, y]) in ["b.start", "b.end"].into_iter().zip(want) {
            assert!(at(end).dist(Vec2::new(x, y)) < 1e-6, "{a:?} {b:?}: {end} at {:?}, want [{x}, {y}]", at(end));
        }
    }
}

#[test]
fn line_symmetry_mirrors_supporting_lines_and_undoes_in_one_step() {
    let mut s = line_symmetry_repro();
    // Three independent segments start with four freedoms each. Connecting axis.start to
    // the origin removes two, and reflection imposes two equations on the supporting lines.
    assert_eq!(run(&mut s, "sketch.inspect", json!({}))["dof"], 10);
    let before = s.doc.to_json();
    let undo = s.undo.len();
    let reply = run(&mut s, "sketch.constraint.symmetry", json!({"a": "l", "b": "r", "line": "axis", "mode": "lines"}));
    assert_eq!(reply["sketch"]["solved"], true);
    assert_eq!(reply["sketch"]["dof"], 8);
    let check = |s: &Session| {
        let sk = sketch(s);
        let (start, end) = line_ends(&sk, "r");
        for p in [start, end] {
            // Reflecting l in x = 0 gives x = 3 + y/5.
            assert!((p.x - (3.0 + p.y / 5.0)).abs() < 1e-6, "{p:?}");
        }
        // r's midpoint (4, 7) projects onto (3, 0) + t * (2, 10) at t = 72/104, and r keeps its own length
        // sqrt(200) along that support, so its far end is the midpoint plus half of sqrt(200/104) * (2, 10).
        let (mid_t, half) = (72.0 / 104.0, (200.0f64 / 104.0).sqrt() / 2.0);
        let expected = Vec2::new(3.0 + 2.0 * (mid_t + half), 10.0 * (mid_t + half));
        assert!(end.dist(expected) < 1e-6, "the far end moved to {end:?}, expected {expected:?}");
        let (a, b) = line_ends(&sk, "l");
        assert!((end.dist(start) - b.dist(a)).abs() > 2.0, "the two segments keep different lengths");
    };
    check(&s);
    assert_eq!(s.undo.len(), undo + 1);
    let after = s.doc.to_json();
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
    assert_eq!(line_ends(&sketch(&s), "r").1, Vec2::new(5.0, 14.0));
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc.to_json(), after);
    check(&s);

    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&after).unwrap());
    reopened.active_sketch = s.active_sketch;
    assert_eq!(run(&mut reopened, "sketch.inspect", json!({}))["dof"], 8);
    check(&reopened);
}

fn line_symmetry_repro() -> Session {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, 20]], "ids": ["axis"], "construction": true}));
    run(&mut s, "sketch.line", json!({"points": [[-3, 0], [-5, 10]], "ids": ["l"]}));
    run(&mut s, "sketch.line", json!({"points": [[3, 0], [5, 14]], "ids": ["r"]}));
    s
}

#[test]
fn line_symmetry_preserves_independently_dimensioned_lengths() {
    let mut s = unequal_dimensioned_lines();
    let reply = run(&mut s, "sketch.constraint.symmetry", json!({"a": "l", "b": "r", "line": "y", "mode": "lines"}));
    // Two segments have eight freedoms. Two lengths and reflection remove four in total.
    assert_eq!(reply["sketch"]["solved"], true);
    assert_eq!(reply["sketch"]["dof"], 4);
    let sk = sketch(&s);
    for (id, length, ends) in [("l", 5.0, [(-3.0, 0.0), (-6.0, 4.0)]), ("r", 10.0, [(9.0, 8.0), (3.0, 0.0)])] {
        let (a, b) = line_ends(&sk, id);
        assert!((a.dist(b) - length).abs() < 1e-6, "{id} length");
        for (p, (x, y)) in [a, b].into_iter().zip(ends) {
            assert!(p.dist(Vec2::new(x, y)) < 1e-6, "{id} moved to {p:?}");
        }
    }
}

/// Two lines on each other's mirror in x = 0, with lengths 5 and 10 dimensioned: their supporting
/// lines can mirror, their ends cannot.
fn unequal_dimensioned_lines() -> Session {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[-3, 0], [-6, 4]], "ids": ["l"]}));
    // The reverse direction and different length leave r on l's mirror in x = 0.
    run(&mut s, "sketch.line", json!({"points": [[9, 8], [3, 0]], "ids": ["r"]}));
    for (id, length) in [("l", 5.0), ("r", 10.0)] {
        run(&mut s, "sketch.dimension", json!({"entities": [id], "type": "length", "value": length}));
    }
    s
}

/// Why the symmetry was refused, having checked that the refusal left the design and its
/// history as they were.
fn symmetry_refusal(s: &mut Session, p: Value) -> String {
    let before = (s.doc.to_json(), s.undo.len(), s.redo.len());
    let refusal = refused(s, "sketch.constraint.symmetry", p.clone());
    assert_eq!((s.doc.to_json(), s.undo.len(), s.redo.len()), before, "{p}: the refused call changed the design");
    refusal
}

#[test]
fn symmetry_of_two_lines_whose_ends_cannot_mirror_mirrors_the_lines() {
    // #30210: without a mode the call mirrored the ends, which the two lengths rule out, and was
    // refused, so the layout could not be made from the UI (it never sends a mode).
    let mut s = unequal_dimensioned_lines();
    let undo = s.undo.len();
    let reply = run(&mut s, "sketch.constraint.symmetry", json!({"a": "l", "b": "r", "line": "y"}));
    assert_eq!(reply["sketch"]["solved"], true);
    assert!(reply["note"].as_str().is_some_and(|note| note.contains("ends")), "the reply says the lines were mirrored instead: {reply}");
    assert_eq!(s.undo.len(), undo + 1);
    let made: Vec<_> = sketch(&s).constraints.iter().filter(|c| ids(&reply["constraints"]).contains(&c.id)).map(|c| c.kind.clone()).collect();
    assert!(matches!(made.as_slice(), [ConstraintKind::SymmetricLines { .. }]), "{made:?}");
    // Nothing of the refused attempt stays: the design is the one asking for lines mode gives.
    let mut asked = unequal_dimensioned_lines();
    let asked_reply = run(&mut asked, "sketch.constraint.symmetry", json!({"a": "l", "b": "r", "line": "y", "mode": "lines"}));
    assert_eq!(s.doc.to_json(), asked.doc.to_json());
    assert!(asked_reply.get("note").is_none(), "a call that asked for lines mode has nothing to explain: {asked_reply}");
}

#[test]
fn symmetry_of_two_lines_that_end_on_a_circle_mirrors_the_lines() {
    // The layout of #30210: the lines end on a curve that is not itself symmetric about the
    // axis, so they have different lengths and their ends cannot mirror.
    let on_a_circle = || {
        let mut s = new_sketch();
        let c = ids(&run(&mut s, "sketch.circle.center", json!({"center": [2, 0], "radius": 10}))["curves"])[0].clone();
        run(&mut s, "sketch.line", json!({"points": [[-4, 0], [-4, 8]], "ids": ["l"]}));
        run(&mut s, "sketch.line", json!({"points": [[4, 0], [4, 9.8]], "ids": ["r"]}));
        run(&mut s, "sketch.constraint.fix", json!({"entities": [c, "l"]}));
        run(&mut s, "sketch.constraint.coincident", json!({"a": "r.end", "b": c}));
        run(&mut s, "sketch.constraint.coincident", json!({"a": "r.start", "b": "x"}));
        s
    };
    symmetry_refusal(&mut on_a_circle(), json!({"a": "l", "b": "r", "line": "y", "mode": "endpoints"}));
    let mut s = on_a_circle();
    let reply = run(&mut s, "sketch.constraint.symmetry", json!({"a": "l", "b": "r", "line": "y"}));
    assert_eq!(reply["sketch"]["solved"], true);
    assert!(reply["note"].is_string(), "{reply}");
    let sk = sketch(&s);
    let (start, end) = line_ends(&sk, "r");
    for p in [start, end] {
        assert!((p.x - 4.0).abs() < 1e-6, "r left the mirror of l: {p:?}");
    }
    assert!(start.y.abs() < 1e-6 && (end.y - 96.0f64.sqrt()).abs() < 1e-6, "r still runs from the X axis to the circle: {start:?} {end:?}");
}

#[test]
fn symmetry_of_points_or_circles_that_cannot_mirror_is_still_refused() {
    let mut s = unequal_dimensioned_lines();
    let [ca, cb] = [([-8, 8], 2), ([9, 3], 3)]
        .map(|(center, radius)| ids(&run(&mut s, "sketch.circle.center", json!({"center": center, "radius": radius}))["curves"])[0].clone());
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["l", "r", ca, cb]}));
    for (a, b) in [("l.start", "r.start"), (ca.as_str(), cb.as_str())] {
        symmetry_refusal(&mut s, json!({"a": a, "b": b, "line": "y"}));
    }
}

#[test]
fn symmetry_asked_to_mirror_ends_that_cannot_mirror_is_still_refused() {
    let mut s = unequal_dimensioned_lines();
    let refusal = symmetry_refusal(&mut s, json!({"a": "l", "b": "r", "line": "y", "mode": "endpoints"}));
    assert!(refusal.contains("conflicts with the sketch"), "{refusal}");
}

#[test]
fn symmetry_that_neither_mode_can_place_keeps_the_refusal_of_mirroring_the_ends() {
    // The first line is fixed and the second is held level: neither its ends nor its supporting
    // line can reach the mirror image.
    let fixed = || {
        let mut s = unequal_dimensioned_lines();
        run(&mut s, "sketch.constraint.fix", json!({"entity": "l"}));
        run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": "r", "mode": "horizontal"}));
        s
    };
    let ends = symmetry_refusal(&mut fixed(), json!({"a": "l", "b": "r", "line": "y", "mode": "endpoints"}));
    let lines = symmetry_refusal(&mut fixed(), json!({"a": "l", "b": "r", "line": "y", "mode": "lines"}));
    assert_ne!(ends, lines, "the two modes word their refusals alike, so this cannot tell which one is kept");
    assert_eq!(symmetry_refusal(&mut fixed(), json!({"a": "l", "b": "r", "line": "y"})), ends);
}

#[test]
fn line_symmetry_aligns_perpendicular_segments_without_collapsing_them() {
    for (fixed, moving) in [("l", "r"), ("r", "l")] {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points": [[-3, -5], [-3, 7]], "ids": ["l"]}));
        run(&mut s, "sketch.line", json!({"points": [[1, 2], [7, 2]], "ids": ["r"]}));
        run(&mut s, "sketch.constraint.fix", json!({"entity": fixed}));
        let reply = run(&mut s, "sketch.constraint.symmetry", json!({"a": "l", "b": "r", "line": "y", "mode": "lines"}));
        assert_eq!(reply["sketch"]["solved"], true, "{fixed} fixed");
        assert_eq!(reply["sketch"]["dof"], 2, "the moving segment's ends can slide independently");
        let (a, b) = line_ends(&sketch(&s), moving);
        assert!(a.dist(b) > 1e-6, "{moving} collapsed: {a:?} to {b:?}");
        for p in [a, b] {
            // Reflection across the Y axis maps x = -3 to x = 3 and leaves y = 2 invariant.
            let offset = if fixed == "l" { p.x - 3.0 } else { p.y - 2.0 };
            assert!(offset.abs() < 1e-6, "{fixed} fixed: {p:?}");
        }
    }
}

/// A segment keeps its own length however close to perpendicular it starts to the mirrored support,
/// at any scale: it turns onto the mirror of the support's direction instead of being projected.
#[test]
fn line_symmetry_keeps_the_length_of_a_nearly_perpendicular_segment_at_any_scale() {
    for scale in [1e-6, 1e-3, 1.0, 1000.0] {
        for deg in [0.0f64, 1.0, 30.0, 60.0, 89.0, 89.99, 89.9999, 89.99999, 90.0] {
            let mut s = new_sketch();
            run(&mut s, "sketch.line", json!({"points": [[-3.0 * scale, 0.0], [-3.0 * scale, 10.0 * scale]], "ids": ["l"]}));
            let (sin, cos) = deg.to_radians().det_sin_cos();
            let length = 10.0 * scale;
            run(&mut s, "sketch.line", json!({"points": [[3.0 * scale, 0.0], [3.0 * scale + length * sin, length * cos]], "ids": ["r"]}));
            run(&mut s, "sketch.constraint.fix", json!({"entity": "l"}));
            let reply = run(&mut s, "sketch.constraint.symmetry", json!({"a": "l", "b": "r", "line": "y", "mode": "lines"}));
            let what = format!("scale {scale}, {deg} degrees");
            assert_eq!(reply["sketch"]["solved"], true, "{what}");
            let (a, b) = line_ends(&sketch(&s), "r");
            assert!((a.dist(b) - length).abs() <= 1e-9 * length, "{what}: length {length} became {}", a.dist(b));
            // Reflecting the vertical support across the Y axis leaves it vertical, at x = 3 * scale.
            assert!((b.x - a.x).abs() <= 1e-9 * length, "{what}: direction {a:?} to {b:?}");
            for p in [a, b] {
                assert!((p.x - 3.0 * scale).abs() <= 1e-9 * length, "{what}: {p:?} is off the mirrored support");
            }
        }
    }
}

/// The mirrored segment keeps its own length when the source line is turned after the symmetry
/// exists, by a parameter or by moving its end, as it does when the source was turned first.
#[test]
fn line_symmetry_keeps_the_mirrored_length_when_the_source_turns_later() {
    let build = |dimensioned: bool| {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points": [[-3, 0], [-3, 10]], "ids": ["l"]}));
        run(&mut s, "sketch.line", json!({"points": [[3, 0], [3, 10]], "ids": ["r"]}));
        run(&mut s, "sketch.constraint.fix", json!({"entity": "l.start"}));
        if dimensioned {
            run(&mut s, "sketch.dimension", json!({"entities": ["l"], "type": "length", "value": 10}));
            run(&mut s, "sketch.dimension", json!({"entities": ["l"], "type": "angle", "value": "ang = 90 deg"}));
        }
        run(&mut s, "sketch.constraint.symmetry", json!({"a": "l", "b": "r", "line": "y", "mode": "lines"}));
        s
    };
    // l turns about (-3, 0), so r's support passes (3, 0) along the unit vector `u`. r's midpoint (3, 5)
    // lands at t = 5 * u.y on it and r keeps its length 10, so its ends sit at t = 5 * u.y -/+ 5.
    let check = |s: &Session, u: Vec2, what: &str| {
        let (a, b) = line_ends(&sketch(s), "r");
        assert!((a.dist(b) - 10.0).abs() <= 1e-9 * 10.0, "{what}: length 10 became {}", a.dist(b));
        let at = |t: f64| Vec2::new(3.0, 0.0) + u * t;
        let (lo, hi) = (at(5.0 * u.y - 5.0), at(5.0 * u.y + 5.0));
        assert!(a.dist(lo) < 1e-6 && b.dist(hi) < 1e-6, "{what}: {a:?} to {b:?}, expected {lo:?} to {hi:?}");
    };
    for deg in [30.0f64, 89.0, 89.9, 179.0] {
        let mut s = build(true);
        run(&mut s, "parameters.change", json!({"name": "ang", "expression": format!("{deg} deg")}));
        let t = deg.to_radians();
        check(&s, Vec2::new(-t.det_cos(), t.det_sin()), &format!("ang {deg}"));
    }
    // Without the dimensions l is free to follow its dragged end.
    let mut s = build(false);
    run(&mut s, "sketch.move_point", json!({"point": "l.end", "to": [-13, 0.2]}));
    let u = Vec2::new(10.0, 0.2).normalized().unwrap();
    check(&s, u, "l.end moved");
}

/// Where a line of a line symmetry lands when it keeps its length on the support through
/// `support.0` along `support.1`: the midpoint of its old ends `was` projected onto the support,
/// its ends half its old length either side, in its old order.
fn assert_on_support(s: &Session, id: &str, support: (Vec2, Vec2), was: (Vec2, Vec2), what: &str) {
    let (origin, u) = support;
    let (len, mid) = (was.0.dist(was.1), (was.0 + was.1) * 0.5);
    let u = if u.dot(was.1 - was.0) < 0.0 { u * -1.0 } else { u };
    let t = (mid - origin).dot(u);
    let (lo, hi) = (origin + u * (t - len / 2.0), origin + u * (t + len / 2.0));
    let (a, b) = line_ends(&sketch(s), id);
    assert!((a.dist(b) - len).abs() <= 1e-9 * len, "{what}: {id} length {len} became {}", a.dist(b));
    assert!(a.dist(lo) < 1e-6 && b.dist(hi) < 1e-6, "{what}: {id} at {a:?} to {b:?}, expected {lo:?} to {hi:?}");
}

/// A mirrored line tied by Equal to a free line keeps its length when the source turns later: r on
/// its new support with length 10 and c left at 10 satisfy every constraint.
#[test]
fn line_symmetry_keeps_an_equal_partner_when_the_source_turns_later() {
    for deg in [1.0f64, 30.0, 60.0, 89.0] {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points": [[-3, 0], [-3, 10]], "ids": ["l"]}));
        run(&mut s, "sketch.line", json!({"points": [[3, 0], [3, 10]], "ids": ["r"]}));
        run(&mut s, "sketch.line", json!({"points": [[10, 0], [20, 0]], "ids": ["c"]}));
        run(&mut s, "sketch.constraint.equal", json!({"a": "r", "b": "c"}));
        run(&mut s, "sketch.constraint.fix", json!({"entity": "l.start"}));
        run(&mut s, "sketch.dimension", json!({"entities": ["l"], "type": "length", "value": 10}));
        run(&mut s, "sketch.dimension", json!({"entities": ["l"], "type": "angle", "value": "ang = 90 deg"}));
        run(&mut s, "sketch.constraint.symmetry", json!({"a": "l", "b": "r", "line": "y", "mode": "lines"}));
        let reply = run(&mut s, "parameters.change", json!({"name": "ang", "expression": format!("{deg} deg")}));
        let what = format!("ang {deg}: {reply}");
        // l from (-3, 0) along (cos t, sin t) mirrors in x = 0 to the support through (3, 0) along (-cos t, sin t).
        let t = deg.to_radians();
        assert_on_support(&s, "r", (Vec2::new(3.0, 0.0), Vec2::new(-t.det_cos(), t.det_sin())), (Vec2::new(3.0, 0.0), Vec2::new(3.0, 10.0)), &what);
        let (a, b) = line_ends(&sketch(&s), "c");
        assert!(a.dist(Vec2::new(10.0, 0.0)) < 1e-6 && b.dist(Vec2::new(20.0, 0.0)) < 1e-6, "{what}: c moved to {a:?} to {b:?}");
    }
}

/// Line symmetry treats its two lines alike: when b is the one that is set (dimensioned, or fixed
/// while the axis turns), a is the line that moves, and it keeps its length.
#[test]
fn line_symmetry_keeps_the_length_of_whichever_line_moves() {
    // r is set by its fixed start, its length and its angle; l follows on r's mirror in x = 0, the
    // support through (-3, 0) along (-cos t, sin t).
    for deg in [1.0f64, 30.0, 89.0] {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points": [[-3, 0], [-3, 10]], "ids": ["l"]}));
        run(&mut s, "sketch.line", json!({"points": [[3, 0], [3, 10]], "ids": ["r"]}));
        run(&mut s, "sketch.constraint.fix", json!({"entity": "r.start"}));
        run(&mut s, "sketch.dimension", json!({"entities": ["r"], "type": "length", "value": 10}));
        run(&mut s, "sketch.dimension", json!({"entities": ["r"], "type": "angle", "value": "ang = 90 deg"}));
        run(&mut s, "sketch.constraint.symmetry", json!({"a": "l", "b": "r", "line": "y", "mode": "lines"}));
        let reply = run(&mut s, "parameters.change", json!({"name": "ang", "expression": format!("{deg} deg")}));
        let t = deg.to_radians();
        let what = format!("r at {deg}: {reply}");
        assert_on_support(
            &s,
            "l",
            (Vec2::new(-3.0, 0.0), Vec2::new(-t.det_cos(), t.det_sin())),
            (Vec2::new(-3.0, 0.0), Vec2::new(-3.0, 10.0)),
            &what,
        );
    }
    // r is fixed and the axis through the origin turns to w = (cos a, sin a): l follows on r's
    // reflection v -> 2 (v . w) w - v, through the image of (3, 0) along the image of (0, 1). (At 45
    // degrees that image is perpendicular to l, and either order of its ends is as near.)
    for deg in [10.0f64, 30.0, 60.0, 80.0] {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, 20]], "ids": ["axis"], "construction": true}));
        run(&mut s, "sketch.line", json!({"points": [[-3, 0], [-3, 10]], "ids": ["l"]}));
        run(&mut s, "sketch.line", json!({"points": [[3, 0], [3, 10]], "ids": ["r"]}));
        run(&mut s, "sketch.constraint.fix", json!({"entities": ["axis.start", "r"]}));
        run(&mut s, "sketch.dimension", json!({"entities": ["axis"], "type": "angle", "value": "ang = 90 deg"}));
        run(&mut s, "sketch.constraint.symmetry", json!({"a": "l", "b": "r", "line": "axis", "mode": "lines"}));
        let reply = run(&mut s, "parameters.change", json!({"name": "ang", "expression": format!("{deg} deg")}));
        let a = deg.to_radians();
        let w = Vec2::new(a.det_cos(), a.det_sin());
        let reflect = |v: Vec2| w * (2.0 * v.dot(w)) - v;
        let what = format!("axis at {deg}: {reply}");
        assert_on_support(&s, "l", (reflect(Vec2::new(3.0, 0.0)), reflect(Vec2::Y)), (Vec2::new(-3.0, 0.0), Vec2::new(-3.0, 10.0)), &what);
    }
}

/// Turning the source a right angle turns the mirrored support across the line itself: its ends
/// would project onto one point. r keeps its length 10 on y = 0 about its midpoint (3, 5) projected
/// to (3, 0); its old direction (0, 1) is square to the support, so either order of its ends is as near.
#[test]
fn line_symmetry_turns_a_mirrored_line_a_right_angle() {
    for deg in [0.0f64, 180.0] {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points": [[-3, 0], [-3, 10]], "ids": ["l"]}));
        run(&mut s, "sketch.line", json!({"points": [[3, 0], [3, 10]], "ids": ["r"]}));
        run(&mut s, "sketch.constraint.fix", json!({"entity": "l.start"}));
        run(&mut s, "sketch.dimension", json!({"entities": ["l"], "type": "length", "value": 10}));
        run(&mut s, "sketch.dimension", json!({"entities": ["l"], "type": "angle", "value": "ang = 90 deg"}));
        run(&mut s, "sketch.constraint.symmetry", json!({"a": "l", "b": "r", "line": "y", "mode": "lines"}));
        run(&mut s, "parameters.change", json!({"name": "ang", "expression": format!("{deg} deg")}));
        let (a, b) = line_ends(&sketch(&s), "r");
        let (lo, hi) = if a.x < b.x { (a, b) } else { (b, a) };
        assert!(lo.dist(Vec2::new(-2.0, 0.0)) < 1e-6 && hi.dist(Vec2::new(8.0, 0.0)) < 1e-6, "ang {deg}: r at {a:?} to {b:?}");
    }
}

/// A chain of mirrors: r mirrors l in x = 0 and q mirrors r in x = 10. Turning l turns both, and
/// each keeps its own length.
#[test]
fn line_symmetry_keeps_lengths_along_a_chain_of_mirrors() {
    for deg in [1.0f64, 30.0, 89.0] {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points": [[10, 0], [10, 20]], "ids": ["m"], "construction": true}));
        run(&mut s, "sketch.line", json!({"points": [[-3, 0], [-3, 10]], "ids": ["l"]}));
        run(&mut s, "sketch.line", json!({"points": [[3, 0], [3, 10]], "ids": ["r"]}));
        run(&mut s, "sketch.line", json!({"points": [[17, 0], [17, 10]], "ids": ["q"]}));
        run(&mut s, "sketch.constraint.fix", json!({"entities": ["m", "l.start"]}));
        run(&mut s, "sketch.dimension", json!({"entities": ["l"], "type": "length", "value": 10}));
        run(&mut s, "sketch.dimension", json!({"entities": ["l"], "type": "angle", "value": "ang = 90 deg"}));
        run(&mut s, "sketch.constraint.symmetry", json!({"a": "l", "b": "r", "line": "y", "mode": "lines"}));
        run(&mut s, "sketch.constraint.symmetry", json!({"a": "r", "b": "q", "line": "m", "mode": "lines"}));
        let reply = run(&mut s, "parameters.change", json!({"name": "ang", "expression": format!("{deg} deg")}));
        let t = deg.to_radians();
        let what = format!("ang {deg}: {reply}");
        // r's support passes (3, 0) along (-cos t, sin t); its mirror in x = 10 passes (17, 0) along (cos t, sin t).
        assert_on_support(&s, "r", (Vec2::new(3.0, 0.0), Vec2::new(-t.det_cos(), t.det_sin())), (Vec2::new(3.0, 0.0), Vec2::new(3.0, 10.0)), &what);
        assert_on_support(&s, "q", (Vec2::new(17.0, 0.0), Vec2::new(t.det_cos(), t.det_sin())), (Vec2::new(17.0, 0.0), Vec2::new(17.0, 10.0)), &what);
    }
}

#[test]
fn line_symmetry_moves_a_free_axis_between_fixed_supporting_lines() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[-8, 0], [-4, 0]], "ids": ["l"]}));
    run(&mut s, "sketch.line", json!({"points": [[6, -2], [6, 2]], "ids": ["r"]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 4], [0, 12]], "ids": ["axis"], "construction": true}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["l", "r"]}));
    let reply = run(&mut s, "sketch.constraint.symmetry", json!({"a": "l", "b": "r", "line": "axis", "mode": "lines"}));
    assert_eq!(reply["sketch"]["solved"], true);
    assert_eq!(reply["sketch"]["dof"], 2, "the axis ends can slide along either bisector");
    let (a, b) = line_ends(&sketch(&s), "axis");
    let direction = b - a;
    let length = direction.len();
    assert!(length > 1e-6, "the axis collapsed: {a:?} to {b:?}");
    // The supporting lines intersect at (6, 0). Both bisectors pass through it at ±45°.
    let offset = Vec2::new(6.0, 0.0) - a;
    assert!((direction.x * offset.y - direction.y * offset.x).abs() / length < 1e-6, "the axis misses the intersection: {a:?} to {b:?}");
    assert!((direction.x.abs() - direction.y.abs()).abs() / length < 1e-6, "the axis does not bisect the angle: {a:?} to {b:?}");
}

#[test]
fn line_symmetry_endpoint_mode_matches_the_default() {
    for mode in [None, Some("endpoints")] {
        let mut s = line_symmetry_repro();
        let mut params = json!({"a": "l", "b": "r", "line": "axis"});
        if let Some(mode) = mode {
            params["mode"] = json!(mode);
        }
        let reply = run(&mut s, "sketch.constraint.symmetry", params);
        // The two endpoint pairs contribute four equations to a sketch with ten freedoms.
        assert_eq!(reply["sketch"]["dof"], 6, "{mode:?}");
        let (start, end) = line_ends(&sketch(&s), "r");
        assert!(start.dist(Vec2::new(3.0, 0.0)) < 1e-6, "{mode:?}: {start:?}");
        assert!(end.dist(Vec2::new(5.0, 10.0)) < 1e-6, "{mode:?}: {end:?}");
    }
}

#[test]
fn line_symmetry_reopens_a_historical_endpoint_pair() {
    // A format 64 sketch with the two `symmetric` records written for an endpoint pair.
    let saved = r#"{
        "format": "solidcraft/64", "name": "Old symmetry", "params": [], "next_id": 2,
        "features": [{
            "id": 1, "name": "S", "type": "sketch", "plane": {"type": "origin", "name": "XY"},
            "sketch": {
                "points": [
                    {"id": "origin", "pos": [0, 0], "fixed": true},
                    {"id": "axis.end", "pos": [0, 20], "fixed": true},
                    {"id": "l.start", "pos": [-3, 0], "fixed": true},
                    {"id": "l.end", "pos": [-5, 10], "fixed": true},
                    {"id": "r.start", "pos": [3, 0]},
                    {"id": "r.end", "pos": [5, 10]}
                ],
                "curves": [
                    {"id": "axis", "type": "line", "a": 0, "b": 1, "construction": true},
                    {"id": "l", "type": "line", "a": 2, "b": 3},
                    {"id": "r", "type": "line", "a": 4, "b": 5}
                ],
                "constraints": [
                    {"id": "c1", "type": "symmetric", "p": 2, "q": 4, "l": 0},
                    {"id": "c2", "type": "symmetric", "p": 3, "q": 5, "l": 0}
                ]
            }
        }]
    }"#;
    let mut s = Session::new(solidcraft_doc::Document::from_json(saved).unwrap());
    s.active_sketch = Some(1);
    assert_eq!(run(&mut s, "sketch.inspect", json!({}))["dof"], 0);
    let sk = sketch(&s);
    assert_eq!(line_ends(&sk, "l").1, Vec2::new(-5.0, 10.0));
    assert_eq!(line_ends(&sk, "r").1, Vec2::new(5.0, 10.0));
}

#[test]
fn line_symmetry_rejects_invalid_operands_atomically() {
    let mut s = line_symmetry_repro();
    let check = |s: &mut Session, params: Value| {
        let before = s.doc.to_json();
        let steps = (s.undo.len(), s.redo.len());
        assert!(s.execute("sketch.constraint.symmetry", &params).is_err(), "{params}");
        assert_eq!(s.doc.to_json(), before, "{params}");
        assert_eq!((s.undo.len(), s.redo.len()), steps, "{params}");
    };
    for (a, b, axis) in
        [("axis", "r", "axis"), ("l", "axis", "axis"), ("l", "l", "axis"), ("missing", "r", "axis"), ("l", "missing", "axis"), ("l", "r", "missing")]
    {
        check(&mut s, json!({"a": a, "b": b, "line": axis, "mode": "lines"}));
    }
    check(&mut s, json!({"a": "l", "b": "r", "line": "axis", "mode": "wrong"}));
    check(&mut s, json!({"a": "l.start", "b": "r.start", "line": "axis", "mode": "lines"}));
    // The line command refuses zero length at creation. Simulate coincident ends in authored geometry.
    let id = s.active_sketch.unwrap();
    for (start, end) in [("l.start", "l.end"), ("r.start", "r.end"), ("axis.start", "axis.end")] {
        let mut doc = (*s.doc).clone();
        let sk = doc.sketch_mut(id).unwrap();
        let a = sk.resolve_point(start).unwrap();
        let b = sk.resolve_point(end).unwrap();
        sk.points[b].pos = sk.points[a].pos;
        let mut invalid = Session::new(doc);
        invalid.active_sketch = Some(id);
        check(&mut invalid, json!({"a": "l", "b": "r", "line": "axis", "mode": "lines"}));
    }
}

#[test]
fn midpoint_alignment_persists_undoes_and_survives_endpoint_edits() {
    use solidcraft_sketch::ConstraintKind;
    for mode in ["horizontal", "vertical"] {
        for reverse in [false, true] {
            let mut s = new_sketch();
            run(&mut s, "sketch.line", json!({"points":[[10,10],[30,20]],"infer":false,"connect":false}));
            run(&mut s, "sketch.point", json!({"point":[24,40],"id":"target"}));
            let before = s.doc.to_json();
            let undo = s.undo.len();
            let refs = if reverse { json!(["target",{"midpoint":"l1"}]) } else { json!([{"midpoint":"l1"},"target"]) };
            let result = run(&mut s, "sketch.constraint.horizontal_vertical", json!({"points":refs,"mode":mode}));
            assert_eq!(result["created"]["points"].as_array().unwrap().len(), 1);
            assert_eq!(result["created"]["constraints"].as_array().unwrap().len(), 2);
            assert_eq!(result["sketch"]["dof"], 5, "H/V removes one degree of freedom; the midpoint adds none");
            assert!(result["created"]["curves"].as_array().unwrap().is_empty());
            assert_eq!(s.undo.len(), undo + 1);
            let after = s.doc.to_json();
            run(&mut s, "edit.undo", json!({}));
            assert_eq!(s.doc.to_json(), before);
            run(&mut s, "edit.redo", json!({}));
            assert_eq!(s.doc.to_json(), after);
            let mut reopened = Session::new(solidcraft_doc::Document::from_json(&after).unwrap());
            reopened.active_sketch = s.active_sketch;
            for end in [[50., -15.], [-20., 65.]] {
                run(&mut reopened, "sketch.move_point", json!({"point":"l1.end","to":end}));
                let sk = sketch(&reopened);
                let point = sk.point(sk.resolve_point("target").unwrap()).unwrap();
                let mid = line_midpoint(&sk, "l1");
                assert!((if mode == "horizontal" { point.y - mid.y } else { point.x - mid.x }).abs() < 1e-6);
                assert_eq!(sk.points.len(), 5);
            }
            let sk = sketch(&reopened);
            assert!(sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Midpoint { .. })));
            assert!(sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::HorizontalPoints { .. } | ConstraintKind::VerticalPoints { .. })));
            run(&mut reopened, "sketch.delete", json!({"entities":["l1"]}));
            assert!(!sketch(&reopened).constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Midpoint { .. })));
            assert!(sketch(&reopened).constraints.iter().any(|c| c.id == result["constraint"].as_str().unwrap()));
        }
    }
}

#[test]
fn midpoint_alignment_rejects_invalid_or_conflicting_references_atomically() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points":[[10,10],[30,20]],"infer":false,"connect":false}));
    run(&mut s, "sketch.circle.center", json!({"center":[40,50],"radius":3}));
    run(&mut s, "sketch.constraint.fix", json!({"entities":["l1","c1"]}));
    for points in [
        json!([{"midpoint":"l1"},"c1.center"]),
        json!([{"midpoint":"c1"},"origin"]),
        json!([{"midpoint":"missing"},"origin"]),
        json!([{"midpoint":"l1"},{"midpoint":"l1"}]),
        json!([{"midpoint":12},"origin"]),
        json!([{"midpoint":"l1"}]),
        json!([{"midpoint":"l1"},"origin","c1.center"]),
    ] {
        let before = s.doc.to_json();
        let undo = s.undo.len();
        assert!(s.execute("sketch.constraint.horizontal_vertical", &json!({"points":points,"mode":"vertical"})).is_err(), "{points}");
        assert_eq!(s.doc.to_json(), before);
        assert_eq!(s.undo.len(), undo);
    }
}

/// #10311: Coincident takes a line's middle as `{midpoint: line}`, first or second. With another
/// line the middle lies on it, with a point it lands on the point; a point tied to the middle by
/// a Midpoint constraint stands for it, in one undo step.
#[test]
fn coincident_takes_a_line_midpoint_either_way_round() {
    for other in ["l2", "target"] {
        for reverse in [false, true] {
            let mut s = new_sketch();
            run(&mut s, "sketch.line", json!({"points":[[10,10],[30,20]],"infer":false,"connect":false}));
            run(&mut s, "sketch.line", json!({"points":[[0,40],[60,40]],"infer":false,"connect":false}));
            run(&mut s, "sketch.point", json!({"point":[24,50],"id":"target"}));
            run(&mut s, "sketch.constraint.fix", json!({"entities":["l2","target"]}));
            let before = s.doc.to_json();
            let undo = s.undo.len();
            let middle = json!({"midpoint":"l1"});
            let (a, b) = if reverse { (json!(other), middle) } else { (middle, json!(other)) };
            let result = run(&mut s, "sketch.constraint.coincident", json!({"a":a,"b":b}));
            assert_eq!(result["created"]["points"].as_array().unwrap().len(), 1, "{other} {reverse}: {result}");
            assert_eq!(s.undo.len(), undo + 1);
            let sk = sketch(&s);
            let mid = line_midpoint(&sk, "l1");
            if other == "l2" {
                assert!((mid.y - 40.0).abs() < 1e-6, "{other} {reverse}: middle at {mid:?}");
            } else {
                assert!(mid.dist(Vec2::new(24.0, 50.0)) < 1e-6, "{other} {reverse}: middle at {mid:?}");
            }
            assert!(sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Midpoint { .. })));
            run(&mut s, "edit.undo", json!({}));
            assert_eq!(s.doc.to_json(), before);
        }
    }
}

/// A model edge's middle, `{midpoint: {edge}}`, is that edge's middle (#17920): the edge is
/// projected (linked) and the point is tied to the projected line's middle, not put anywhere
/// on the edge or at its end, wherever along the edge it was picked.
#[test]
fn coincident_takes_a_model_edge_midpoint() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 50]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Base", "distance": "20 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": "30 mm"}));
    run(&mut s, "sketch.point", json!({"point": [40, 80], "id": "target"}));
    let edge = json!({"edge": [100, 10, 20], "body": "Body1"});
    let result = run(&mut s, "sketch.constraint.coincident", json!({"a": "target", "b": {"midpoint": edge}}));
    let sk = sketch(&s);
    let at = sk.point(sk.resolve_point("target").unwrap()).unwrap();
    assert!(at.dist(Vec2::new(100.0, 25.0)) < 1e-6, "the right-hand edge's middle, not {at:?}: {result}");
    assert!(sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Midpoint { .. })), "{result}");
    assert!(!sk.links.is_empty(), "the edge is projected linked");
}

/// A middle Coincident can't take (not a line, an unknown curve, the same middle twice, or the
/// point already tied there) is refused and leaves the sketch as it was.
#[test]
fn coincident_refuses_a_midpoint_it_cannot_take_atomically() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points":[[10,10],[30,20]],"infer":false,"connect":false}));
    run(&mut s, "sketch.circle.center", json!({"center":[40,50],"radius":3}));
    let tied = run(&mut s, "sketch.point", json!({"point":"mid:l1"}))["point"].as_str().unwrap().to_owned();
    for (a, b) in [
        (json!({"midpoint":"c1"}), json!("origin")),
        (json!({"midpoint":"missing"}), json!("origin")),
        (json!({"midpoint":"l1"}), json!({"midpoint":"l1"})),
        (json!({"midpoint":"l1"}), json!(tied)),
    ] {
        let before = s.doc.to_json();
        let undo = s.undo.len();
        assert!(s.execute("sketch.constraint.coincident", &json!({"a":a,"b":b})).is_err(), "{a} {b}");
        assert_eq!(s.doc.to_json(), before, "{a} {b}");
        assert_eq!(s.undo.len(), undo);
    }
}

fn line_midpoint(sk: &solidcraft_sketch::Sketch, id: &str) -> Vec2 {
    // Read the curve's current endpoints: after a corner cut an original endpoint
    // id can still name the retained construction side's corner.
    let solidcraft_sketch::CurveKind::Line { a, b } = sk.curves[sk.curve_index(id).unwrap()].kind else { panic!("expected line") };
    (sk.point(a).unwrap() + sk.point(b).unwrap()) * 0.5
}

#[test]
fn midpoint_alignment_reuses_associative_points_and_rejects_self_alignment() {
    use solidcraft_sketch::ConstraintKind;
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points":[[10,10],[30,20]],"infer":false,"connect":false}));
    // A drawing-time midpoint is an ordinary, reusable point too.
    run(&mut s, "sketch.line", json!({"points":["mid:l1",[20,40]],"infer":false,"connect":false}));
    run(&mut s, "sketch.point", json!({"point":[24,50],"id":"target"}));
    let count = sketch(&s).points.len();
    let result = run(&mut s, "sketch.constraint.horizontal_vertical", json!({"points":[{"midpoint":"l1"},"target"],"mode":"vertical"}));
    assert!(result["created"]["points"].as_array().unwrap().is_empty());
    assert_eq!(result["created"]["constraints"].as_array().unwrap().len(), 1);
    let sk = sketch(&s);
    assert_eq!(sk.points.len(), count);
    assert_eq!(sk.constraints.iter().filter(|c| matches!(c.kind, ConstraintKind::Midpoint { .. })).count(), 1);
    for refs in [json!([{"midpoint":"l1"},"l2.start"]), json!(["l2.start",{"midpoint":"l1"}])] {
        let before = s.doc.to_json();
        let undo = s.undo.len();
        assert!(s.execute("sketch.constraint.horizontal_vertical", &json!({"points":refs})).is_err());
        assert_eq!(s.doc.to_json(), before);
        assert_eq!(s.undo.len(), undo);
    }
}

#[test]
fn midpoint_alignment_constraints_delete_independently_and_leave_the_point() {
    use solidcraft_sketch::ConstraintKind;
    for delete_midpoint in [false, true] {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points":[[10,10],[30,20]],"infer":false,"connect":false}));
        run(&mut s, "sketch.point", json!({"point":[24,40],"id":"target"}));
        run(&mut s, "sketch.constraint.fix", json!({"entity":"l1"}));
        let result = run(&mut s, "sketch.constraint.horizontal_vertical", json!({"points":[{"midpoint":"l1"},"target"],"mode":"vertical"}));
        let sk = sketch(&s);
        let helper = result["created"]["points"][0].as_str().unwrap().to_string();
        let mid = sk.constraints.iter().find(|c| matches!(c.kind, ConstraintKind::Midpoint { .. })).unwrap().id.clone();
        let hv = result["constraint"].as_str().unwrap().to_string();
        let deleted = if delete_midpoint { &mid } else { &hv };
        let retained = if delete_midpoint { &hv } else { &mid };
        let before = s.doc.to_json();
        run(&mut s, "sketch.delete", json!({"entities":[deleted]}));
        let sk = sketch(&s);
        assert!(sk.resolve_point(&helper).is_some());
        assert!(sk.constraints.iter().any(|c| &c.id == retained));
        assert!(!sk.constraints.iter().any(|c| &c.id == deleted));
        assert_eq!(sk.points.len(), 5);
        let after = s.doc.to_json();
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.to_json(), before);
        run(&mut s, "edit.redo", json!({}));
        assert_eq!(s.doc.to_json(), after);
        let mut reopened = Session::new(solidcraft_doc::Document::from_json(&after).unwrap());
        reopened.active_sketch = s.active_sketch;
        assert_eq!(sketch(&reopened).points.len(), 5);
        if delete_midpoint {
            // Once its defining relation is deleted it is an ordinary free point.
            run(&mut reopened, "sketch.move_point", json!({"point":helper,"to":[55,65]}));
            let sk = sketch(&reopened);
            let helper = sk.point(sk.resolve_point(&helper).unwrap()).unwrap();
            let target = sk.point(sk.resolve_point("target").unwrap()).unwrap();
            assert!((helper.x - target.x).abs() < 1e-6);
            assert!(helper.dist(line_midpoint(&sk, "l1")) > 1.0);
        } else {
            run(&mut reopened, "sketch.move_point", json!({"point":"target","to":[55,65]}));
            let sk = sketch(&reopened);
            let helper = sk.point(sk.resolve_point(&helper).unwrap()).unwrap();
            assert!(helper.dist(line_midpoint(&sk, "l1")) < 1e-6);
            assert!((sk.point(sk.resolve_point("target").unwrap()).unwrap().x - helper.x).abs() > 1.0);
        }
    }
}

#[test]
fn midpoint_alignment_keeps_original_side_after_fillet_and_chamfer() {
    use solidcraft_sketch::ConstraintKind;
    for (command, params) in
        [("sketch.fillet", json!({"point":"l1.end","radius":3})), ("sketch.chamfer.equal_distance", json!({"point":"l1.end","distance":3}))]
    {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points":[[10,10],[50,10],[50,40]],"infer":true}));
        run(&mut s, "sketch.point", json!({"point":[32,60],"id":"target"}));
        let aligned = run(&mut s, "sketch.constraint.horizontal_vertical", json!({"points":[{"midpoint":"l1"},"target"],"mode":"vertical"}));
        let helper = aligned["created"]["points"][0].as_str().unwrap();
        let before = sketch(&s);
        let original_mid = before.point(before.resolve_point(helper).unwrap()).unwrap();
        run(&mut s, command, params);
        let after = s.doc.to_json();
        let mut reopened = Session::new(solidcraft_doc::Document::from_json(&after).unwrap());
        reopened.active_sketch = s.active_sketch;
        let sk = sketch(&reopened);
        let (point, line) = sk
            .constraints
            .iter()
            .find_map(|c| match c.kind {
                ConstraintKind::Midpoint { p, l } => Some((p, l)),
                _ => None,
            })
            .unwrap();
        assert!(sk.curves[line].construction);
        let mid = sk.point(point).unwrap();
        assert!(mid.dist(original_mid) < 1e-5, "{command}: {mid:?} vs {original_mid:?}");
        assert!((sk.point(sk.resolve_point("target").unwrap()).unwrap().x - mid.x).abs() < 1e-6);
        assert!(mid.dist(line_midpoint(&sk, "l1")) > 0.5, "midpoint belongs to original full side");
        assert!(mid.dist(line_midpoint(&sk, &sk.curves[line].id)) < 1e-6);
    }
}

#[test]
fn midpoint_alignment_remaps_after_unrelated_geometry_is_deleted() {
    use solidcraft_sketch::ConstraintKind;
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points":[[-30,-20],[-10,-10]],"infer":false,"connect":false}));
    run(&mut s, "sketch.line", json!({"points":[[10,10],[30,20]],"infer":false,"connect":false}));
    run(&mut s, "sketch.point", json!({"point":[24,40],"id":"target"}));
    let result = run(&mut s, "sketch.constraint.horizontal_vertical", json!({"points":[{"midpoint":"l2"},"target"],"mode":"vertical"}));
    run(&mut s, "sketch.delete", json!({"entities":["l1"]}));
    run(&mut s, "sketch.move_point", json!({"point":"l2.end","to":[60,-10]}));
    let sk = sketch(&s);
    let helper = sk.point(sk.resolve_point(result["created"]["points"][0].as_str().unwrap()).unwrap()).unwrap();
    assert!(helper.dist(line_midpoint(&sk, "l2")) < 1e-6);
    assert!((sk.point(sk.resolve_point("target").unwrap()).unwrap().x - helper.x).abs() < 1e-6);
    assert!(sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Midpoint { l: 0, .. })));
    // Deleting the helper itself removes its H/V and Midpoint relationships.
    run(&mut s, "sketch.delete", json!({"entities":[result["created"]["points"][0]]}));
    assert!(sketch(&s).constraints.is_empty());
}

fn line_ends(sk: &solidcraft_sketch::Sketch, id: &str) -> (Vec2, Vec2) {
    let solidcraft_sketch::CurveKind::Line { a, b } = sk.curves[sk.curve_index(id).unwrap()].kind else { panic!("expected line") };
    (sk.point(a).unwrap(), sk.point(b).unwrap())
}

#[test]
fn midpoint_of_two_lines_centres_the_second_on_the_first() {
    use solidcraft_sketch::ConstraintKind;
    for reverse in [false, true] {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points":[[0,0],[60,0]],"infer":false,"connect":false}));
        run(&mut s, "sketch.line", json!({"points":[[5,-10],[25,-10]],"infer":false,"connect":false}));
        let (first, second) = if reverse { ("l2", "l1") } else { ("l1", "l2") };
        let stays = line_ends(&sketch(&s), first);
        let length = {
            let (a, b) = line_ends(&sketch(&s), second);
            a.dist(b)
        };
        let before = s.doc.to_json();
        let undo = s.undo.len();
        let result = run(&mut s, "sketch.constraint.midpoint", json!({"a":first,"b":second}));
        assert_eq!(result["created"]["points"].as_array().unwrap().len(), 1);
        assert_eq!(result["created"]["constraints"].as_array().unwrap().len(), 2);
        assert_eq!(s.undo.len(), undo + 1);
        let sk = sketch(&s);
        assert_eq!(line_ends(&sk, first), stays, "the first pick stays put");
        let (a, b) = line_ends(&sk, second);
        assert!((a.dist(b) - length).abs() < 1e-6, "the second keeps its length");
        assert!(line_midpoint(&sk, first).dist(line_midpoint(&sk, second)) < 1e-6);
        assert_eq!(sk.constraints.iter().filter(|c| matches!(c.kind, ConstraintKind::Midpoint { .. })).count(), 2);

        // Saved as ordinary points and constraints: it reopens and keeps holding.
        let after = s.doc.to_json();
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.to_json(), before);
        run(&mut s, "edit.redo", json!({}));
        assert_eq!(s.doc.to_json(), after);
        let mut reopened = Session::new(solidcraft_doc::Document::from_json(&after).unwrap());
        reopened.active_sketch = s.active_sketch;
        run(&mut reopened, "sketch.move_point", json!({"point":"l1.end","to":[80,15]}));
        let sk = sketch(&reopened);
        assert!(line_midpoint(&sk, "l1").dist(line_midpoint(&sk, "l2")) < 1e-6);
    }
}

#[test]
fn midpoint_takes_a_point_and_a_line_in_either_pick_order() {
    for (a, b) in [("p", "l1"), ("l1", "p")] {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points":[[0,0],[40,0]],"infer":false,"connect":false}));
        run(&mut s, "sketch.point", json!({"point":[7,9],"id":"p"}));
        run(&mut s, "sketch.constraint.midpoint", json!({"a":a,"b":b}));
        let sk = sketch(&s);
        let p = sk.point(sk.resolve_point("p").unwrap()).unwrap();
        assert!(p.dist(line_midpoint(&sk, "l1")) < 1e-6, "{a} then {b}");
    }
}

#[test]
fn midpoint_of_two_lines_reuses_an_existing_midpoint() {
    use solidcraft_sketch::ConstraintKind;
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points":[[0,0],[60,0]],"infer":false,"connect":false}));
    run(&mut s, "sketch.line", json!({"points":[[5,-10],[25,-10]],"infer":false,"connect":false}));
    // l3 starts at the midpoint of l2: that point is reused, not duplicated.
    run(&mut s, "sketch.line", json!({"points":["mid:l2",[15,-30]],"infer":false,"connect":false}));
    let count = sketch(&s).points.len();
    let result = run(&mut s, "sketch.constraint.midpoint", json!({"a":"l1","b":"l2"}));
    assert!(result["created"]["points"].as_array().unwrap().is_empty());
    let sk = sketch(&s);
    assert_eq!(sk.points.len(), count);
    assert_eq!(sk.constraints.iter().filter(|c| matches!(c.kind, ConstraintKind::Midpoint { .. })).count(), 2);
    assert!(line_midpoint(&sk, "l1").dist(line_midpoint(&sk, "l2")) < 1e-6);
    // Applying it again finds nothing to add.
    let before = s.doc.to_json();
    assert!(s.execute("sketch.constraint.midpoint", &json!({"a":"l2","b":"l1"})).is_err());
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn midpoint_rejects_wrong_picks_without_changing_the_sketch() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points":[[0,0],[60,0]],"infer":false,"connect":false}));
    run(&mut s, "sketch.circle.center", json!({"center":[40,50],"radius":3}));
    run(&mut s, "sketch.point", json!({"point":[7,9],"id":"p"}));
    for params in [
        json!({"a":"l1","b":"l1"}),
        json!({"a":"l1","b":"c1"}),
        json!({"a":"c1","b":"l1"}),
        json!({"a":"p","b":"origin"}),
        json!({"a":"p","b":"c1"}),
        json!({"a":"l1","b":"missing"}),
        json!({"a":"l1"}),
        json!({"a":12,"b":"l1"}),
        // The line's own end: it would shrink the line to a point.
        json!({"a":"l1.end","b":"l1"}),
        json!({"a":"l1","b":"l1.start"}),
        json!({"point":"l1.end","line":"l1"}),
    ] {
        let before = s.doc.to_json();
        let undo = s.undo.len();
        assert!(s.execute("sketch.constraint.midpoint", &params).is_err(), "{params}");
        assert_eq!(s.doc.to_json(), before, "{params}");
        assert_eq!(s.undo.len(), undo, "{params}");
    }
}

/// MidPoint given another sketch's line by its bare id, while a 3D sketch is edited (#29512): the
/// refusal says the id is not in that sketch and gives the reference that names the line. It names
/// a sketch only when exactly one has the id, and the command never picks the sketch itself.
#[test]
fn midpoint_refusal_says_how_to_name_a_line_of_another_sketch() {
    let cmd = "sketch.constraint.midpoint";
    let design = |names: &[&str]| {
        let mut s = Session::default();
        for name in names {
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": *name}));
            run(&mut s, "sketch.line", json!({"points": [[0, 20], [40, 20]], "ids": ["guide"], "infer": false}));
            run(&mut s, "sketch.finish", json!({}));
        }
        run(&mut s, "sketch.create3d", json!({"name": "Spatial"}));
        run(&mut s, "sketch.point", json!({"point": [7, 9], "id": "p", "connect": false}));
        s
    };
    let refused = |s: &mut Session, params: &Value| {
        let before = s.doc.to_json();
        let e = s.execute(cmd, params).unwrap_err().to_string();
        assert_eq!(s.doc.to_json(), before, "{params}: a refusal changes nothing");
        assert!(e.contains("unknown sketch point or curve `guide`: it is not in the sketch being edited"), "{params}: {e}");
        e
    };
    let forms = [json!({"a": "p", "b": "guide"}), json!({"a": "guide", "b": "p"}), json!({"point": "p", "line": "guide"})];

    for params in &forms {
        let mut s = design(&["Reference"]);
        let owner = s.doc.features.iter().find(|f| f.name == "Reference").unwrap().id;
        let e = refused(&mut s, params);
        assert!(e.contains("`Reference`"), "{e}");
        // The reference in the message is what the command takes.
        let given: Value = serde_json::from_str(&e[e.find('{').unwrap()..=e.rfind('}').unwrap()]).unwrap();
        assert_eq!(given, json!({"sketch": owner, "curve": "guide"}), "{e}");
        run(&mut s, cmd, json!({"a": "p", "b": given}));
        let sk = sketch(&s);
        let p = sk.point(sk.resolve_point("p").unwrap()).unwrap();
        assert!(p.dist(Vec2::new(20.0, 20.0)) < 1e-6, "{p:?} should be the middle of the other sketch's line");
    }

    // Two sketches have the id, or none does: no sketch is named, and the form still is.
    let cases: [&[&str]; 2] = [&["Reference", "Other"], &[]];
    for names in cases {
        for params in &forms {
            let e = refused(&mut design(names), params);
            assert!(!e.contains("`Reference`") && !e.contains("`Other`"), "{e}");
            assert!(e.contains("\"sketch\"") && e.contains("\"curve\""), "{e}");
        }
    }
}

/// A two-curve constraint picked on one curve twice is refused, leaving the sketch and the undo
/// history as they were. Parallel, collinear, equal or concentric with itself always held (a
/// constraint that did nothing); perpendicular or tangent to itself never could, and the refusal
/// blamed geometry that can't move.
#[test]
fn a_two_curve_constraint_on_one_curve_twice_is_refused() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points":[[0,0],[60,10]],"infer":false,"connect":false}));
    run(&mut s, "sketch.circle.center", json!({"center":[40,50],"radius":3}));
    for (cmd, curve) in [
        ("parallel", "l1"),
        ("perpendicular", "l1"),
        ("collinear", "l1"),
        ("tangent", "c1"),
        ("equal", "l1"),
        ("equal", "c1"),
        ("concentric", "c1"),
        ("parallel", "x"),
    ] {
        let before = s.doc.to_json();
        let undo = s.undo.len();
        let err = match s.execute(&format!("sketch.constraint.{cmd}"), &json!({"a":curve,"b":curve})) {
            Ok(v) => panic!("{cmd} of {curve} with itself was accepted: {v}"),
            Err(e) => e.to_string(),
        };
        assert!(err.contains("same curve"), "{cmd} {curve}: {err}");
        assert_eq!(s.doc.to_json(), before, "{cmd} {curve}");
        assert_eq!(s.undo.len(), undo, "{cmd} {curve}");
    }
    run(&mut s, "sketch.constraint.parallel", json!({"a":"l1","b":"x"}));
}

/// A parameter's row in `parameters.list` (Null when there is none).
fn param_row(s: &mut Session, name: &str) -> Value {
    let l = run(s, "parameters.list", json!({}));
    l["parameters"].as_array().and_then(|a| a.iter().find(|p| p["name"] == name)).cloned().unwrap_or(Value::Null)
}

/// The distance between a line's ends on the solved sketch.
fn line_length(s: &Session, line: &str) -> f64 {
    let sk = sketch(s);
    let at = |r: &str| sk.point(sk.resolve_point(r).unwrap()).unwrap();
    at(&format!("{line}.start")).dist(at(&format!("{line}.end")))
}

/// A session with the user parameter `len = 60 mm` and a sketch holding one 30 mm line `la`
/// whose start is on the origin.
fn sketch_with_len() -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "len", "expression": "60 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [30, 0]], "ids": ["la"], "infer": false}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "la.start", "b": "origin"}));
    s
}

/// `name = expression` in a dimension's value adds the user parameter and dimensions with it
/// (#2916): the expression may be anything the parameter editor takes (arithmetic, units,
/// parentheses, functions, other parameters), and is stored as typed on the new parameter.
#[test]
fn a_dimension_value_can_define_a_user_parameter() {
    let cases = [
        ("w = 20", "20"),
        ("w=40/2", "40/2"),
        ("  w = (10 + 30) / 2 ", "(10 + 30) / 2"),
        ("w = 1 in - 5.4 mm", "1 in - 5.4 mm"),
        ("w = len / 3", "len / 3"),
        ("w = sqrt(400)", "sqrt(400)"),
        ("#w = 20", "20"),
        ("#w = len / 3", "len / 3"),
        ("w = 2 * (len / 6)", "2 * (len / 6)"),
        ("w = min(len, 20 mm)", "min(len, 20 mm)"),
    ];
    for (value, stored) in cases {
        let mut s = sketch_with_len();
        let d = run(&mut s, "sketch.dimension", json!({"entities": ["la"], "value": value}));
        assert_eq!(d["defined"], "w", "{value}: {d}");
        assert_eq!(d["expression"], "w", "{value}: the dimension refers to the parameter: {d}");
        assert!((d["measured"].as_f64().unwrap() - 20.0).abs() < 1e-6, "{value}: {d}");
        assert!((line_length(&s, "la") - 20.0).abs() < 1e-6, "{value}");
        let w = param_row(&mut s, "w");
        assert_eq!(w["source"], "user", "{value}: {w}");
        assert_eq!(w["expression"], stored, "{value}: {w}");
        assert_eq!(w["unit"], "mm", "{value}: {w}");
        assert!((w["value"].as_f64().unwrap() - 20.0).abs() < 1e-9, "{value}: {w}");
        // The dimension follows the parameter from now on.
        run(&mut s, "parameters.change", json!({"name": "w", "expression": "30 mm"}));
        assert!((line_length(&s, "la") - 30.0).abs() < 1e-6, "{value}");
    }
}

/// A bare right-hand side is in the design's unit, like a bare dimension value, and the new
/// parameter carries that unit; an angle's parameter is in degrees.
#[test]
fn a_defined_parameter_takes_the_design_unit_or_degrees() {
    let mut s = Session::default();
    run(&mut s, "document.units", json!({"units": "in"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [30, 0]], "ids": ["la"], "infer": false}));
    let d = run(&mut s, "sketch.dimension", json!({"entities": ["la"], "value": "w = 2"}));
    assert_eq!(d["defined"], "w", "{d}");
    assert!((d["measured"].as_f64().unwrap() - 50.8).abs() < 1e-6, "{d}");
    // Stored with the design's unit spelled out, as a bare dimension value is.
    let w = param_row(&mut s, "w");
    assert_eq!((w["unit"].as_str(), w["expression"].as_str()), (Some("in"), Some("2 in")), "{w}");
    assert!((line_length(&s, "la") - 50.8).abs() < 1e-6);
    // A unit in the expression wins over the design's.
    run(&mut s, "sketch.line", json!({"points": [[0, 50], [30, 50]], "ids": ["lb"], "infer": false}));
    let d = run(&mut s, "sketch.dimension", json!({"entities": ["lb"], "value": "h = 20 mm"}));
    assert!((d["measured"].as_f64().unwrap() - 20.0).abs() < 1e-6, "{d}");
    assert_eq!((param_row(&mut s, "h")["unit"].as_str(), param_row(&mut s, "h")["expression"].as_str()), (Some("in"), Some("20 mm")));

    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "ids": ["a"], "infer": false}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 10]], "ids": ["b"], "infer": false}));
    let d = run(&mut s, "sketch.dimension", json!({"entities": ["a", "b"], "type": "angle", "value": "ang = 60"}));
    assert_eq!((d["defined"].as_str(), d["unit"].as_str()), (Some("ang"), Some("deg")), "{d}");
    assert!((d["measured"].as_f64().unwrap() - 60.0).abs() < 1e-6, "{d}");
    let ang = param_row(&mut s, "ang");
    assert_eq!((ang["unit"].as_str(), ang["expression"].as_str()), (Some("deg"), Some("60")), "{ang}");
    assert!((line_angle(&s, "a", "b") - 60.0).abs() < 1e-6);
}

/// A definition that cannot be made is refused with the reason, and leaves no parameter behind:
/// a taken or reserved name, no expression, a driven dimension, a left side that is not a name
/// (which stays the old parse error), and a dimension the sketch refuses.
#[test]
fn a_definition_that_cannot_be_made_is_refused_and_leaves_nothing() {
    let refused = [
        ("w = 20", json!({"name": "w", "expression": "5 mm"}), "there is already a parameter `w`: type `w` to use it"),
        ("len = 20", Value::Null, "there is already a parameter `len`"),
        ("mm = 5", Value::Null, "`mm` is a unit name, so it cannot be a parameter name"),
        ("sin = 5", Value::Null, "`sin` is a function name, so it cannot be a parameter name"),
        ("pi = 5", Value::Null, "`pi` is a constant, so it cannot be a parameter name"),
        ("w =", Value::Null, "`w =` needs a value after the `=`"),
        ("w = ", Value::Null, "needs a value"),
        ("2 = 3", Value::Null, "unexpected `=`"),
        ("w == 3", Value::Null, "unexpected `=`"),
        ("w = nope", Value::Null, "nope"),
        ("w = 1 deg", Value::Null, ""),
        ("w = w", Value::Null, ""),
    ];
    for (value, add, message) in refused {
        let mut s = sketch_with_len();
        if !add.is_null() {
            run(&mut s, "parameters.add", add);
        }
        let before = run(&mut s, "parameters.list", json!({}))["count"].clone();
        let e = s.execute("sketch.dimension", &json!({"entities": ["la"], "value": value})).unwrap_err().to_string();
        assert!(e.contains(message), "{value}: {e}");
        assert_eq!(run(&mut s, "parameters.list", json!({}))["count"], before, "{value}: a refused definition added a parameter");
        assert_eq!(sketch(&s).constraints.iter().filter(|c| c.param.is_some()).count(), 0, "{value}: a refused definition added a dimension");
    }
    // A driven (reference) dimension has no value, so it defines nothing.
    let mut s = sketch_with_len();
    let e = s.execute("sketch.dimension", &json!({"entities": ["la"], "value": "w = 20", "driven": true})).unwrap_err().to_string();
    assert!(e.contains("driven"), "{e}");
    assert!(param_row(&mut s, "w").is_null());
    // A dimension the sketch already determines is refused as before, and its parameter with it.
    let mut s = sketch_with_len();
    run(&mut s, "sketch.dimension", json!({"entities": ["la"], "value": 30}));
    let e = s.execute("sketch.dimension", &json!({"entities": ["la.start", "la.end"], "value": "w = 30"})).unwrap_err().to_string();
    assert!(e.contains("already determined"), "{e}");
    assert!(param_row(&mut s, "w").is_null(), "the parameter of a refused dimension was kept");
    // Placed as driven instead (`if_redundant`), it has no value and defines nothing.
    let d = run(&mut s, "sketch.dimension", json!({"entities": ["la.start", "la.end"], "value": "w = 30", "if_redundant": "driven"}));
    assert_eq!((d["driven"].as_bool(), d.get("defined")), (Some(true), None), "{d}");
    assert!(param_row(&mut s, "w").is_null(), "a driven dimension kept the parameter");
}

/// The parameter and the dimension are one command, so one undo removes both and one redo
/// brings both back.
#[test]
fn undoing_a_defining_dimension_removes_the_parameter_too() {
    let mut s = sketch_with_len();
    let params = run(&mut s, "parameters.list", json!({}))["count"].as_u64().unwrap();
    run(&mut s, "sketch.dimension", json!({"entities": ["la"], "value": "w = 20"}));
    assert_eq!(run(&mut s, "parameters.list", json!({}))["count"].as_u64().unwrap(), params + 2, "the user parameter and the dimension's own");
    run(&mut s, "edit.undo", json!({}));
    assert!(param_row(&mut s, "w").is_null());
    assert_eq!(run(&mut s, "parameters.list", json!({}))["count"].as_u64().unwrap(), params);
    assert!((line_length(&s, "la") - 30.0).abs() < 1e-6);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(param_row(&mut s, "w")["expression"], "20");
    assert!((line_length(&s, "la") - 20.0).abs() < 1e-6);
}

/// Coincident on two circles (or arcs) lays the second on the first: one centre and one
/// radius, in one step, and the first stays. It used to be refused ("two curves must both be
/// straight lines").
#[test]
fn coincident_refuses_a_lines_two_ends() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points":[[0,0],[60,0]],"infer":false,"connect":false}));
    run(&mut s, "sketch.line", json!({"points":[[0,20],[60,20]],"infer":false,"connect":false}));
    // The line would shrink to a point, leaving a later Parallel or Perpendicular on it no
    // direction to hold.
    for params in [json!({"a":"l1.start","b":"l1.end"}), json!({"a":"l1.end","b":"l1.start"})] {
        let before = s.doc.to_json();
        let undo = s.undo.len();
        let err = s.execute("sketch.constraint.coincident", &params).unwrap_err().to_string();
        assert!(err.contains("shrink to a point"), "{params}: {err}");
        assert_eq!(s.doc.to_json(), before, "{params}");
        assert_eq!(s.undo.len(), undo, "{params}");
    }
    // Ends of two different lines still join.
    run(&mut s, "sketch.constraint.coincident", json!({"a":"l1.end","b":"l2.end"}));
}

/// A constraint whose solve finds only a far solution is not allowed to throw points far away:
/// the held solve is tried without it, or the constraint is refused. Here a centre that is
/// already the midpoint of two lines is made the midpoint of a third, and the solve threw two
/// line ends to x = -2.2e8 mm while the sketch said solved (found by a local sketch fuzzer).
#[test]
fn a_constraint_never_throws_the_sketch_far_away() {
    let mut s = Session::default();
    for (id, p) in [
        ("sketch.create", json!({"plane": "XY"})),
        ("sketch.arc.three_point", json!({"end": [-15, 6], "start": [-24, -21], "through": [-12, -1]})),
        ("sketch.arc.three_point", json!({"end": [-18, -27], "start": [3, 13], "through": [22, 21]})),
        ("sketch.dimension", json!({"entities": ["a1.start", "a2.center"], "value": 29})),
        ("sketch.dimension", json!({"entities": ["a2.end", "a1.start"], "value": 38})),
        ("sketch.circle.center", json!({"center": [-23, -10], "radius": 7})),
        ("sketch.constraint.coincident", json!({"a": "a2.start", "b": "a1.end"})),
        ("sketch.rectangle.two_point", json!({"p0": [22, -9], "p1": [19, -10]})),
        ("sketch.line", json!({"ids": ["l16"], "points": [[-14, -29], [-5, 5]]})),
        ("sketch.circle.center", json!({"center": [-14, 19], "radius": 14})),
        ("sketch.constraint.fix", json!({"entity": "c1.center"})),
        ("sketch.rectangle.two_point", json!({"p0": [-10, 23], "p1": [16, 13]})),
        ("sketch.line", json!({"ids": ["l22"], "points": [[-8, 21], [25, 14]]})),
        ("sketch.circle.center", json!({"center": [6, 10], "radius": 10})),
        ("sketch.circle.center", json!({"center": [8, -12], "radius": 11})),
        ("sketch.rectangle.two_point", json!({"p0": [-4, -7], "p1": [-5, -27]})),
        ("sketch.constraint.concentric", json!({"a": "a1", "b": "c4"})),
        ("sketch.rectangle.two_point", json!({"p0": [-12, -14], "p1": [-1, -17]})),
        ("sketch.constraint.midpoint", json!({"line": "l12", "point": "c4.center"})),
        ("sketch.constraint.midpoint", json!({"line": "l14", "point": "c4.center"})),
        ("sketch.rectangle.two_point", json!({"p0": [23, 22], "p1": [-28, 8]})),
        ("sketch.constraint.fix", json!({"entity": "p15"})),
        ("sketch.dimension", json!({"entities": ["p17", "a1.start"], "value": 35})),
        ("sketch.constraint.coincident", json!({"a": "p19", "b": "p12"})),
        ("sketch.constraint.tangent", json!({"a": "c1", "b": "l11"})),
        ("sketch.line", json!({"closed": true, "points": [[8, -29], [-5, 24], [-9, -6], [26, -8]]})),
        ("sketch.constraint.perpendicular", json!({"a": "l15", "b": "l17"})),
        ("sketch.dimension", json!({"entities": ["l12"], "value": 13})),
        ("sketch.dimension", json!({"entities": ["l26", "l17"], "type": "angle", "value": 14})),
        ("sketch.constraint.fix", json!({"entity": "p18"})),
        ("sketch.constraint.tangent", json!({"a": "l23", "b": "c4"})),
        ("sketch.constraint.coincident", json!({"a": "origin", "b": "l23.start"})),
        ("sketch.constraint.midpoint", json!({"line": "l18", "point": "c4.center"})),
    ] {
        let _ = s.execute(id, &p);
    }
    let sk = sketch(&s);
    let far = sk.points.iter().map(|p| p.pos.len()).fold(0.0_f64, f64::max);
    assert!(far < 1e4, "a point went {far} mm away");
}

/// A constraint that can only be met by shrinking curves to a point is refused, as one that
/// throws the sketch far away is: making a rectangle's corner the midpoint of the opposite side,
/// or two opposite corners coincident, squeezed the whole rectangle to a point while the sketch
/// said solved (found by a local sketch fuzzer).
#[test]
fn a_constraint_that_would_shrink_a_rectangle_to_a_point_is_refused() {
    for (id, p) in
        [("sketch.constraint.midpoint", json!({"line": "l4", "point": "p2"})), ("sketch.constraint.coincident", json!({"a": "p1", "b": "p3"}))]
    {
        let mut s = new_sketch();
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-30, 4], "p1": [11, 27]}));
        let before = sketch(&s);
        let e = s.execute(id, &p).unwrap_err().to_string();
        assert!(e.contains("shrink") && e.contains("to a point"), "{id} {p}: {e}");
        assert_eq!(sketch(&s), before, "{id} {p}");
    }
}

/// Two rectangles, a corner of one made coincident with a corner of the other and then a second
/// pair of corners made coincident: one solve squeezed a 49 mm side to about 1.2e-6 mm, just
/// longer than the check took for a point, and the next took it the rest of the way, so the
/// constraint was taken (found by a local sketch fuzzer).
#[test]
fn a_constraint_that_squeezes_a_side_to_a_hair_is_refused() {
    let mut s = new_sketch();
    for (id, p) in [
        ("sketch.rectangle.two_point", json!({"p0": [27, 29], "p1": [1, 19]})),
        ("sketch.rectangle.two_point", json!({"p0": [23, -8], "p1": [-21, -20]})),
        ("sketch.constraint.perpendicular", json!({"a": "l5", "b": "l4"})),
        ("sketch.constraint.coincident", json!({"a": "p5", "b": "p1"})),
    ] {
        run(&mut s, id, p);
    }
    let before = sketch(&s);
    let e = s.execute("sketch.constraint.coincident", &json!({"a": "p6", "b": "p3"})).unwrap_err().to_string();
    // Each is named by its type and the entities it holds now (#18474): "k2 (Horizontal on `l3`)".
    // The list still opens with k2 and still holds k5, in that order.
    assert!(e.contains("conflicts with k2 ("), "{e}");
    assert!(e.contains("k5 ("), "{e}");
    assert!(e.find("k2 (") < e.find("k5 ("), "{e}");
    assert_eq!(sketch(&s), before);
}

/// An arc length of nothing, or of a hair, is refused as a length or a radius of nothing is: the
/// solver met it by closing the arc's sweep to about 1e-9 turn, so both its ends sat on one point
/// while the sketch said solved. The same holds for editing a dimension that is already there.
#[test]
fn an_arc_length_of_nothing_is_refused_like_a_radius_of_nothing() {
    for inch in [false, true] {
        for value in [json!(0), json!(1e-7)] {
            let mut s = Session::default();
            if inch {
                run(&mut s, "document.units", json!({"units": "in"}));
            }
            run(&mut s, "sketch.create", json!({"plane": "XY"}));
            let made = run(&mut s, "sketch.arc.center_point", json!({"center": [50, 30], "start": [54, 30], "end": [50, 34]}));
            let arc = ids(&made["curves"])[0].clone();
            let before = sketch(&s);
            let undo = s.undo.len();
            let params = json!({"entities": [&arc], "type": "arc_length", "value": value});
            let e = s.execute("sketch.dimension", &params).unwrap_err().to_string();
            assert!(e.contains("shrink") && e.contains("to a point"), "inch={inch} {value}: {e}");
            assert_eq!(sketch(&s), before, "inch={inch} {value}");
            assert_eq!(s.undo.len(), undo);
            // A dimension already there, edited to nothing, is refused the same way.
            let made = run(&mut s, "sketch.dimension", json!({"entities": [&arc], "type": "arc_length", "value": "6 mm"}));
            let name = made["param"].as_str().unwrap().to_string();
            let before = sketch(&s);
            let e = s.execute("parameters.change", &json!({"name": name, "expression": format!("{value} mm")})).unwrap_err().to_string();
            assert!(e.contains("shrink") && e.contains("to a point"), "edit, inch={inch} {value}: {e}");
            assert_eq!(sketch(&s), before, "edit, inch={inch} {value}");
        }
    }
}

/// An arc that is a hair long (0.0004 mm, a radius of 4 mm) still loses its radius to nothing as
/// any arc does: its radius is judged against its own size before, not against its length.
#[test]
fn a_radius_of_nothing_is_refused_on_an_arc_a_hair_long() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let made = run(&mut s, "sketch.arc.center_point", json!({"center": [50, 30], "start": [54, 30], "end": [54.0 - 2e-8, 30.0004]}));
    let arc = ids(&made["curves"])[0].clone();
    let before = sketch(&s);
    let undo = s.undo.len();
    let e = s.execute("sketch.dimension", &json!({"entities": [&arc], "type": "radius", "value": 1e-7})).unwrap_err().to_string();
    assert!(e.contains("shrink") && e.contains("to a point"), "{e}");
    assert_eq!(sketch(&s), before);
    assert_eq!(s.undo.len(), undo);
}

/// The length of arc `arc` in the evaluated sketch `feature`.
fn evaluated_arc_length(s: &Session, feature: u64, arc: &str) -> f64 {
    let state = s.model.state();
    let sk = &state.sketch(feature).unwrap().sketch;
    match sk.segs(sk.curve_index(arc).unwrap()).first() {
        Some(cad_values::Seg2::Arc { radius, sweep, .. }) => radius * sweep,
        other => panic!("{arc} is no arc: {other:?}"),
    }
}

/// #40435: designs saved by SolidCraft 0.72.0, before #35313 refused an arc length of nothing.
/// The issue's sketch, a quadrilateral and a separate arc of radius 2.08 closed by `al` = 0 to
/// about 1e-8 turn; and the same quadrilateral with its first corner filleted (radius 2.26,
/// tangent to both sides), `al` = 0 turning the two sides almost straight (3.9e-7 rad).
const SAVED_ARC_OF_NOTHING: &str = r#"{"features":[{"id":1,"name":"S","plane":{"name":"XY","type":"origin"},"sketch":{"constraints":[{"id":"k1","p":0,"q":1,"type":"coincident"},{"id":"k2","l":2,"param":"d1","type":"length","value":76.29},{"id":"k3","l":3,"param":"d2","type":"length","value":33.21},{"c":4,"id":"k4","param":"d3","type":"arc_length","value":0.0}],"counters":{"a":1,"k":4},"curves":[{"a":1,"b":2,"construction":false,"id":"a","type":"line"},{"a":2,"b":3,"construction":false,"id":"b","type":"line"},{"a":3,"b":4,"construction":false,"id":"c","type":"line"},{"a":4,"b":1,"construction":false,"id":"d","type":"line"},{"a":6,"b":7,"c":5,"construction":false,"id":"a1","type":"arc"}],"points":[{"fixed":true,"id":"origin","pos":[0.0,0.0]},{"fixed":false,"id":"a.start","pos":[0.0,0.0]},{"fixed":false,"id":"a.end","pos":[55.85,0.0]},{"fixed":false,"id":"b.end","pos":[75.84848446285173,25.000164041661407]},{"fixed":false,"id":"c.end","pos":[0.0015155444764677023,33.20999996541887]},{"fixed":false,"id":"a1.center","pos":[199.77105530733462,29.77063597369446]},{"fixed":false,"id":"a1.start","pos":[201.2444723930199,31.24468196670304]},{"fixed":false,"id":"a1.end","pos":[201.24447229994163,31.244682060181084]}]},"suppressed":false,"type":"sketch"},{"body_names":["B"],"extent":{"convention":"total_distance","direction":"positive","distance":"th"},"id":2,"name":"Extrude1","operation":"new_body","param_names":["d4"],"profiles":{"type":"all"},"requested_body_names":["B"],"sketch":1,"suppressed":false,"type":"extrude"}],"format":"solidcraft/101","name":"arc","next_component_color_index":0,"next_id":3,"params":[{"expr":"33.21 mm","model":false,"name":"hh","unit":"mm"},{"expr":"76.29 mm","model":false,"name":"lc","unit":"mm"},{"expr":"5 mm","model":false,"name":"th","unit":"mm"},{"expr":"0 mm","model":false,"name":"al","unit":"mm"},{"expr":"lc","model":true,"name":"d1","unit":"mm"},{"expr":"hh","model":true,"name":"d2","unit":"mm"},{"expr":"al","model":true,"name":"d3","unit":"mm"}],"units":"mm"}"#;
const SAVED_FILLET_OF_NOTHING: &str = r#"{"features":[{"id":1,"name":"S","plane":{"name":"XY","type":"origin"},"sketch":{"constraints":[{"id":"k1","p":0,"q":1,"type":"coincident"},{"a":0,"b":4,"id":"k2","type":"tangent"},{"a":1,"b":4,"id":"k3","type":"tangent"},{"c":4,"id":"k4","param":"d1","type":"radius","value":2.26},{"id":"k5","l":2,"param":"d2","type":"length","value":76.29},{"id":"k6","l":3,"param":"d3","type":"length","value":33.21},{"c":4,"id":"k7","param":"d4","type":"arc_length","value":0.0}],"counters":{"a":1,"k":7,"p":2},"curves":[{"a":1,"b":4,"construction":false,"id":"a","type":"line"},{"a":5,"b":2,"construction":false,"id":"b","type":"line"},{"a":2,"b":3,"construction":false,"id":"c","type":"line"},{"a":3,"b":1,"construction":false,"id":"d","type":"line"},{"a":4,"b":5,"c":6,"construction":false,"id":"a1","type":"arc"}],"points":[{"fixed":true,"id":"origin","pos":[0.0,0.0]},{"fixed":false,"id":"a.start","pos":[9.843397464379847e-15,-6.900777458196305e-14]},{"fixed":false,"id":"b.end","pos":[79.68040385144998,12.341097360462841]},{"fixed":false,"id":"c.end","pos":[6.139803986569378,32.63750767148899]},{"fixed":false,"id":"p1","pos":[51.971824562363466,8.049517158630774]},{"fixed":false,"id":"p2","pos":[51.97182542401214,8.049517292085401]},{"fixed":false,"id":"a1.center","pos":[51.62591484799336,10.282888258449189]}]},"suppressed":false,"type":"sketch"},{"body_names":["B"],"extent":{"convention":"total_distance","direction":"positive","distance":"th"},"id":2,"name":"Extrude1","operation":"new_body","param_names":["d5"],"profiles":{"type":"all"},"requested_body_names":["B"],"sketch":1,"suppressed":false,"type":"extrude"}],"format":"solidcraft/101","name":"fillet","next_component_color_index":0,"next_id":3,"params":[{"expr":"33.21 mm","model":false,"name":"hh","unit":"mm"},{"expr":"76.29 mm","model":false,"name":"lc","unit":"mm"},{"expr":"5 mm","model":false,"name":"th","unit":"mm"},{"expr":"0 mm","model":false,"name":"al","unit":"mm"},{"expr":"2.26","model":true,"name":"d1","unit":"mm"},{"expr":"lc","model":true,"name":"d2","unit":"mm"},{"expr":"hh","model":true,"name":"d3","unit":"mm"},{"expr":"al","model":true,"name":"d4","unit":"mm"}],"units":"mm"}"#;

/// #40435: giving such an arc a normal length again was refused as "its constraints would
/// conflict": the solver read the length's slope across the sweep's jump from nothing to a full
/// turn. The arc now takes 3 mm, and the design rebuilds.
#[test]
fn an_arc_saved_with_a_length_of_nothing_takes_a_normal_length_again() {
    for (case, saved) in [("on its own", SAVED_ARC_OF_NOTHING), ("rounding a corner", SAVED_FILLET_OF_NOTHING)] {
        let mut s = Session::new(solidcraft_doc::Document::from_json(saved).unwrap());
        let feature = s.doc.find_feature("S").map(|f| f.id).unwrap();
        let before = evaluated_arc_length(&s, feature, "a1");
        assert!(before < 1e-6, "{case}: the arc opens {before} long");
        let r = s.execute("parameters.change", &json!({"name": "al", "expression": "3 mm"})).unwrap_or_else(|e| panic!("{case}: {e}"));
        assert!(r["errors"].as_array().is_none_or(Vec::is_empty), "{case}: {r}");
        let after = evaluated_arc_length(&s, feature, "a1");
        assert!((after - 3.0).abs() < 1e-6, "{case}: {after} {r}");
    }
}

/// A sketch as an edit can leave it: the vertical line `l2` is stored 30 mm long, but both its
/// ends lie on the slanted fixed line `l1`, so it solves (and shows) with no length. `l3` and
/// `l4` are free lines that nothing ties to it.
fn sketch_with_a_line_its_constraints_collapse() -> Session {
    let mut s = new_sketch();
    for (points, infer) in [
        (json!([[0, 0], [0, 100]]), false),
        (json!(["on:l1:0,10", "on:l1:0,40"]), true),
        (json!([[50, 0], [80, 7]]), false),
        (json!([[50, 30], [70, 60]]), false),
    ] {
        run(&mut s, "sketch.line", json!({"points": points, "infer": infer}));
        if s.doc.sketch(s.active_sketch.unwrap()).unwrap().curves.len() == 1 {
            run(&mut s, "sketch.constraint.fix", json!({"entity": "l1"}));
        }
    }
    let id = s.active_sketch.unwrap();
    let mut doc = (*s.doc).clone();
    let sk = doc.sketch_mut(id).unwrap();
    for (point, at) in [("l1.end", Vec2::new(10.0, 100.0)), ("l2.start", Vec2::new(1.0, 10.0)), ("l2.end", Vec2::new(1.0, 40.0))] {
        let i = sk.resolve_point(point).unwrap();
        sk.points[i].pos = at;
    }
    let mut s = Session::new(doc);
    s.active_sketch = Some(id);
    assert!(line_length(&s, "l2") < 1e-6, "l2 shows with no length");
    s
}

/// A line the sketch's own constraints already shrink to a point does not get other constraints
/// refused (#33391): Perpendicular between two lines it has nothing to do with "conflicted" with
/// its constraints, or "would shrink" it, although it showed as a point before.
#[test]
fn a_line_already_shrunk_to_a_point_refuses_no_other_constraint() {
    for (id, p) in [
        ("sketch.constraint.perpendicular", json!({"a": "l3", "b": "l4"})),
        ("sketch.constraint.perpendicular", json!({"a": "l3", "b": "l1"})),
        ("sketch.constraint.parallel", json!({"a": "l3", "b": "l4"})),
        ("sketch.constraint.equal", json!({"a": "l3", "b": "l4"})),
        ("sketch.constraint.horizontal", json!({"line": "l3"})),
        ("sketch.dimension", json!({"entities": ["l3"], "value": 20})),
    ] {
        let mut s = sketch_with_a_line_its_constraints_collapse();
        let before = sketch(&s);
        let r = s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
        assert_eq!(r["sketch"]["solved"], true, "{id} {p}: {r}");
        let after = sketch(&s);
        assert_eq!(after.constraints.len(), before.constraints.len() + 1, "{id} {p}");
        for point in ["l1.start", "l1.end", "l2.start", "l2.end"] {
            let at = |sk: &solidcraft_sketch::Sketch| sk.point(sk.resolve_point(point).unwrap()).unwrap();
            assert!(at(&before).dist(at(&after)) < 1e-6, "{id} {p}: {point} moved");
        }
        assert!(line_length(&s, "l3") > 1.0 && line_length(&s, "l4") > 1.0, "{id} {p}: a free line shrank");
    }
}

/// Such a line does not hide a constraint that would shrink another curve to a point.
#[test]
fn a_line_already_shrunk_to_a_point_does_not_hide_another_that_would_shrink() {
    let mut s = sketch_with_a_line_its_constraints_collapse();
    let r = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-60, 4], "p1": [-19, 27]}));
    let sides = ids(&r["curves"]);
    let before = s.doc.to_json();
    let undo = s.undo.len();
    let p = json!({"a": format!("{}.start", sides[0]), "b": format!("{}.start", sides[2])});
    let e = s.execute("sketch.constraint.coincident", &p).unwrap_err().to_string();
    assert!(sides.iter().any(|side| e.contains(side.as_str())), "the refusal names the rectangle's side: {e}");
    assert!(!e.contains("l2"), "the refusal leaves l2 out: {e}");
    assert_eq!(s.doc.to_json(), before);
    assert_eq!(s.undo.len(), undo);
}

#[test]
fn coincident_circles_lie_on_each_other() {
    let mut s = new_sketch();
    run(&mut s, "sketch.circle.center", json!({"center":[0,0],"radius":10}));
    run(&mut s, "sketch.circle.center", json!({"center":[3,1],"radius":8}));
    let undo = s.undo.len();
    let r = run(&mut s, "sketch.constraint.coincident", json!({"a":"c1","b":"c2"}));
    assert_eq!(r["constraints"].as_array().unwrap().len(), 2, "{r}");
    assert_eq!(s.undo.len(), undo + 1);
    let sk = sketch(&s);
    let circle = |id: &str| {
        let c = sk.curve_index(id).unwrap();
        match sk.curves[c].kind {
            solidcraft_sketch::CurveKind::Circle { c, r } => (sk.point(c).unwrap(), r),
            _ => panic!("{id} is a circle"),
        }
    };
    let ((c1, r1), (c2, r2)) = (circle("c1"), circle("c2"));
    assert!(c1.dist(Vec2::new(0.0, 0.0)) < 1e-6 && (r1 - 10.0).abs() < 1e-6, "the first stays");
    assert!(c2.dist(c1) < 1e-6 && (r2 - r1).abs() < 1e-6, "the second lies on it: {c2:?} r {r2}");
    // Again: nothing to add.
    assert!(s.execute("sketch.constraint.coincident", &json!({"a":"c1","b":"c2"})).is_err());
    // An arc onto a circle.
    run(&mut s, "sketch.arc.three_point", json!({"start":[20,0],"through":[25,5],"end":[30,0]}));
    run(&mut s, "sketch.constraint.coincident", json!({"a":"c1","b":"a1"}));
    let sk = sketch(&s);
    let a = sk.curve_index("a1").unwrap();
    let solidcraft_sketch::CurveKind::Arc { c, a: start, .. } = sk.curves[a].kind else { panic!("a1 is an arc") };
    assert!(sk.point(c).unwrap().dist(Vec2::new(0.0, 0.0)) < 1e-6);
    assert!((sk.point(start).unwrap().dist(sk.point(c).unwrap()) - 10.0).abs() < 1e-6);
}

#[test]
fn midpoint_edge_dimensions_track_the_midpoint_and_reuse_it() {
    for reverse in [false, true] {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points":[[0,10],[20,10]]}));
        run(&mut s, "sketch.line", json!({"points":[[-10,-10],[-10,40]]}));
        run(&mut s, "sketch.constraint.fix", json!({"entity":"l2"}));
        let length = run(&mut s, "sketch.dimension", json!({"entities":["l1"],"value":20}))["param"].as_str().unwrap().to_string();
        let baseline = s.doc.to_json();
        let entities = if reverse { json!(["l2", "mid:l1"]) } else { json!(["mid:l1", "l2"]) };
        let d = run(&mut s, "sketch.dimension", json!({"entities":entities,"value":25}));
        assert_eq!(d["unit"], "mm");
        assert!((d["measured"].as_f64().unwrap() - 25.).abs() < 1e-6);
        let param = d["param"].as_str().unwrap().to_string();
        let accepted = s.doc.to_json();
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.to_json(), baseline, "the helper and dimension undo together");
        run(&mut s, "edit.redo", json!({}));
        assert_eq!(s.doc.to_json(), accepted);
        run(&mut s, "parameters.change", json!({"name":length,"expression":"40 mm"}));
        run(&mut s, "parameters.change", json!({"name":param,"expression":"30 mm"}));
        run(&mut s, "sketch.dimension", json!({"entities":entities,"driven":true}));
        let sk = sketch(&s);
        let mids: Vec<_> = sk
            .constraints
            .iter()
            .filter_map(|c| match c.kind {
                solidcraft_sketch::ConstraintKind::Midpoint { p, l } if l == sk.curve_index("l1").unwrap() => Some(p),
                _ => None,
            })
            .collect();
        assert_eq!(mids.len(), 1, "another dimension reuses the constrained midpoint");
        let mid = sk.point(mids[0]).unwrap();
        let a = sk.point(sk.resolve_point("l1.start").unwrap()).unwrap();
        let b = sk.point(sk.resolve_point("l1.end").unwrap()).unwrap();
        assert!(mid.dist((a + b) * 0.5) < 1e-6);
        assert!((mid.x - 20.).abs() < 1e-6, "distance from the fixed x=-10 edge is 30 mm");
        assert!((a.dist(b) - 40.).abs() < 1e-6);
        let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        reopened.active_sketch = s.active_sketch;
        assert_eq!(sketch(&reopened), sk);
    }
}

#[test]
fn invalid_midpoint_dimension_references_leave_the_design_unchanged() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points":[[0,10],[20,10]]}));
    run(&mut s, "sketch.circle.center", json!({"center":[30,30],"radius":5}));
    let baseline = s.doc.to_json();
    for entities in [json!(["mid:missing", "l1"]), json!(["mid:c1", "l1"]), json!(["mid:l1", "missing"])] {
        assert!(s.execute("sketch.dimension", &json!({"entities":entities,"value":10})).is_err());
        assert_eq!(s.doc.to_json(), baseline);
    }
}

#[test]
fn midpoint_pair_orientation_uses_the_text_box_and_respects_explicit_types() {
    use solidcraft_sketch::ConstraintKind as K;
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points":[[0,10],[20,10]],"infer":false}));
    run(&mut s, "sketch.line", json!({"points":[[40,20],[40,40]],"infer":false}));
    for (ty, at, axis) in [
        ("auto", [25., 33.], 'x'),
        ("auto", [43., 20.], 'y'),
        ("auto", [25., 20.], 'd'),
        // The box's outer corners keep the distance between them, as before #7355.
        ("auto", [50., 45.], 'd'),
        ("auto", [55., 35.], 'd'),
        ("auto", [0., 0.], 'd'),
        ("auto", [-5., 5.], 'd'),
        ("distance", [25., 33.], 'd'),
        ("horizontal", [43., 20.], 'x'),
        ("vertical", [25., 33.], 'y'),
    ] {
        let mut trial = s.scratch();
        run(&mut trial, "sketch.dimension", json!({"entities":["mid:l1","mid:l2"],"type":ty,"text_at":at,"driven":true}));
        let sk = sketch(&trial);
        let c = sk.constraints.iter().rev().find(|c| c.kind.is_dimension()).unwrap();
        assert!(
            match axis {
                'x' => matches!(c.kind, K::DistanceX { .. }),
                'y' => matches!(c.kind, K::DistanceY { .. }),
                _ => matches!(c.kind, K::Distance { .. }),
            },
            "{ty} at {at:?}: {:?}",
            c.kind
        );
        let expected = match axis {
            'x' => 30.,
            'y' => 20.,
            _ => 1300_f64.sqrt(),
        };
        assert!((solidcraft_sketch::measure_dimension(&sk, &c.kind).unwrap() - expected).abs() < 1e-6);
    }
}

/// Four circles, `c1` dimensioned to radius 5 (diameter 10).
fn four_circles() -> Session {
    let mut s = new_sketch();
    for (x, r) in [(0, 5), (20, 3), (40, 7), (60, 4)] {
        run(&mut s, "sketch.circle.center", json!({"center": [x, 0], "radius": r}));
    }
    run(&mut s, "sketch.dimension", json!({"entities": ["c1"], "value": 10}));
    s
}

fn radius_of(s: &Session, id: &str) -> f64 {
    let sk = sketch(s);
    sk.radius(sk.curve_index(id).unwrap()).unwrap()
}

#[test]
fn equal_over_a_list_of_curves_makes_them_all_equal_in_one_step() {
    // #4985: whatever the order, the dimensioned circle keeps its size and the others take it.
    for order in [["c1", "c2", "c3", "c4"], ["c4", "c3", "c2", "c1"]] {
        let mut s = four_circles();
        let r1 = radius_of(&s, "c1");
        let undo = s.undo.len();
        let out = run(&mut s, "sketch.constraint.equal", json!({"curves": order}));
        assert_eq!(out["constraints"].as_array().unwrap().len(), 3, "{order:?}");
        assert_eq!(s.undo.len(), undo + 1, "one undo step");
        for id in ["c1", "c2", "c3", "c4"] {
            assert!((radius_of(&s, id) - r1).abs() < 1e-6, "{order:?} {id}: {}", radius_of(&s, id));
        }
        // Applying it again adds nothing: those pairs are already equal.
        let again = run(&mut s, "sketch.constraint.equal", json!({"curves": order}));
        assert!(again["constraints"].as_array().unwrap().is_empty());
    }
}

fn offset_lines(vertical: bool) -> Session {
    let mut s = new_sketch();
    let points = if vertical { json!([[0, 0], [0, 40]]) } else { json!([[0, 0], [40, 0]]) };
    run(&mut s, "sketch.line", json!({"points": points, "ids": ["base"], "infer": false}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": "base"}));
    let points = if vertical { json!([[10, 43], [10, 48]]) } else { json!([[43, 10], [48, 10]]) };
    run(&mut s, "sketch.line", json!({"points": points, "ids": ["slider"], "infer": false, "connect": false}));
    run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": "slider", "mode": if vertical { "vertical" } else { "horizontal" }}));
    run(&mut s, "sketch.dimension", json!({"entities": ["slider"], "value": 5}));
    run(
        &mut s,
        "sketch.dimension",
        json!({"entities": ["base.end", "slider.start"], "type": if vertical { "horizontal" } else { "vertical" }, "value": 10}),
    );
    assert_eq!(run(&mut s, "sketch.inspect", json!({}))["dof"], 1);
    s
}

#[test]
fn component_dimensions_beside_a_perpendicular_dimension_solve() {
    use solidcraft_sketch::ConstraintKind;
    for vertical in [false, true] {
        for ty in if vertical { ["vertical", "distance_y"] } else { ["horizontal", "distance_x"] } {
            for value in [0.0, 0.5, 1.0] {
                let mut s = offset_lines(vertical);
                let out = run(&mut s, "sketch.dimension", json!({"entities": ["base.end", "slider.start"], "type": ty, "value": value}));
                assert_eq!(out["sketch"]["dof"], 0, "{ty}, {value}: {out}");
                let sk = sketch(&s);
                let k = &sk.constraints.last().unwrap().kind;
                assert!(
                    if vertical { matches!(k, ConstraintKind::DistanceY { .. }) } else { matches!(k, ConstraintKind::DistanceX { .. }) },
                    "{k:?}"
                );
                let a = sk.point(sk.resolve_point("base.end").unwrap()).unwrap();
                let b = sk.point(sk.resolve_point("slider.start").unwrap()).unwrap();
                let d = b - a;
                assert!((if vertical { d.y } else { d.x }.abs() - value).abs() < 1e-6, "{d:?}");
                assert!((if vertical { d.x } else { d.y }.abs() - 10.0).abs() < 1e-6, "{d:?}");
            }
        }
    }
}

#[test]
fn equal_over_a_list_refuses_bad_lists_and_conflicts_without_changing_the_sketch() {
    let mut s = four_circles();
    let before = s.doc.to_json();
    for bad in [json!({"curves": ["c1"]}), json!({"curves": ["c1", "c1"]}), json!({"curves": ["c1", "nope"]}), json!({"curves": vec!["c1"; 201]})] {
        assert!(s.execute("sketch.constraint.equal", &bad).is_err(), "{bad}");
        assert_eq!(s.doc.to_json(), before, "{bad}");
    }
    // Two circles dimensioned to different sizes can't be made equal: nothing changes.
    run(&mut s, "sketch.dimension", json!({"entities": ["c2"], "value": 6}));
    let before = s.doc.to_json();
    assert!(s.execute("sketch.constraint.equal", &json!({"curves": ["c1", "c2", "c3"]})).is_err());
    assert_eq!(s.doc.to_json(), before);
}

fn line_and_semicircle() -> Session {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]]}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [20, 0], "through": [25, 5], "end": [30, 0]}));
    s
}

/// #37699: the R5 semicircle's length is 5π mm, while its chord is already 10 mm.
#[test]
fn equal_matches_a_line_to_the_length_along_an_arc_in_either_order() {
    let equal = crate::find_command("sketch.constraint.equal").unwrap();
    let curve = |id: &str| crate::Sel::SketchCurve { id: id.into(), sketch: None };
    for (a, b, expected) in [("l1", "a1", 5.0 * std::f64::consts::PI), ("a1", "l1", 10.0)] {
        let mut s = line_and_semicircle();
        let sid = s.active_sketch.unwrap();
        run(&mut s, "sketch.constraint.fix", json!({"entity": b}));
        s.selection = vec![curve(a), curve(b)];
        let params = equal.for_selection(&s).unwrap();
        assert_eq!(params, json!({"a": a, "b": b}));
        let before = s.doc.to_json();
        let made = run(&mut s, equal.id, params);
        assert!(made["constraint"].is_string());
        assert!((line_length(&s, "l1") - expected).abs() < 1e-6);
        assert!((evaluated_arc_length(&s, sid, "a1") - expected).abs() < 1e-6);

        let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        reopened.active_sketch = Some(sid);
        run(&mut reopened, "sketch.constraint.fix", json!({"entity": b, "fixed": false}));
        run(&mut reopened, "sketch.dimension", json!({"entities": ["l1"], "value": 12}));
        assert!((evaluated_arc_length(&reopened, sid, "a1") - 12.0).abs() < 1e-6);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.to_json(), before);
    }
}

#[test]
fn equal_takes_a_line_and_an_arc_only_as_a_pair_and_keeps_round_radii_equal() {
    let mut s = line_and_semicircle();
    run(&mut s, "sketch.circle.center", json!({"center": [40, 0], "radius": 2}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": "a1"}));
    let equal = crate::find_command("sketch.constraint.equal").unwrap();
    let before = s.doc.to_json();
    for ids in [vec!["l1", "c1"], vec!["a1", "c1", "l1"]] {
        s.selection = ids.iter().map(|id| crate::Sel::SketchCurve { id: id.to_string(), sketch: None }).collect();
        assert_eq!(equal.for_selection(&s), None);
        assert!(s.execute(equal.id, &json!({"curves": ids})).is_err());
        assert_eq!(s.doc.to_json(), before);
    }
    let out = run(&mut s, equal.id, json!({"curves": ["a1", "l1"]}));
    assert_eq!(ids(&out["constraints"]).len(), 1);
    assert!((line_length(&s, "l1") - 5.0 * std::f64::consts::PI).abs() < 1e-6);
    let again = run(&mut s, equal.id, json!({"curves": ["l1", "a1"]}));
    assert_eq!(again["constraints"], json!([]));
    run(&mut s, equal.id, json!({"a": "a1", "b": "c1"}));
    assert!((radius_of(&s, "c1") - 5.0).abs() < 1e-6);
}

/// Two ellipses, a circle, a line and two fit-point splines, for Equal (#24228).
fn equal_kinds_sketch() -> Session {
    let mut s = new_sketch();
    run(&mut s, "sketch.ellipse", json!({"center": [0, 0], "major": [30, 0], "minor_radius": 15, "axes": false}));
    run(&mut s, "sketch.ellipse", json!({"center": [60, 0], "major": [80, 5], "minor_radius": 8, "axes": false}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 50], "radius": 6, "id": "c1"}));
    run(&mut s, "sketch.line", json!({"points": [[20, 50], [40, 50]], "ids": ["l1"]}));
    for (id, y) in [("s1", 80), ("s2", 100)] {
        let made = run(&mut s, "sketch.spline.fit_point", json!({"points": [[0, y], [10, y + 5], [20, y]]}));
        let made = ids(&made["curves"]);
        assert_eq!(made, [id], "the splines' ids");
    }
    s
}

/// #24228: Equal makes two ellipses the same size, both half-axes, as a pair or in a list. Before,
/// it was accepted as redundant and did nothing.
#[test]
fn equal_makes_two_ellipses_the_same_size() {
    for params in [json!({"a": "e1", "b": "e2"}), json!({"curves": ["e1", "e2"]})] {
        let mut s = equal_kinds_sketch();
        let before = run(&mut s, "sketch.inspect", json!({}))["dof"].as_u64().unwrap();
        let out = run(&mut s, "sketch.constraint.equal", params.clone());
        assert_eq!(out["sketch"]["dof"].as_u64(), Some(before - 2), "{params}: two half-axes");
        let sk = sketch(&s);
        let axes = |id: &str| match sk.curves[sk.curve_index(id).unwrap()].kind {
            solidcraft_sketch::CurveKind::Ellipse { c, m, r } => (sk.point(c).unwrap().dist(sk.point(m).unwrap()), r),
            ref other => panic!("{id}: {other:?}"),
        };
        let ((major1, minor1), (major2, minor2)) = (axes("e1"), axes("e2"));
        assert!((major1 - major2).abs() < 1e-6 && (minor1 - minor2).abs() < 1e-6, "{params}: {major1} {minor1} / {major2} {minor2}");
    }
}

/// #24228: two selected ellipses take Equal from the selection, as two lines or two circles do;
/// an ellipse with a circle doesn't.
#[test]
fn two_selected_ellipses_take_equal_from_the_selection() {
    let mut s = equal_kinds_sketch();
    let curve = |id: &str| crate::Sel::SketchCurve { id: id.into(), sketch: None };
    let equal = crate::find_command("sketch.constraint.equal").unwrap();
    s.selection = vec![curve("e1"), curve("e2")];
    assert_eq!(equal.for_selection(&s), Some(json!({"a": "e1", "b": "e2"})));
    s.selection = vec![curve("e1"), curve("c1")];
    assert_eq!(equal.for_selection(&s), None);
}

/// #24228: Equal refuses two curves it can't compare, and leaves the sketch as it was. It read an
/// ellipse's or a spline's radius as 0: with a circle it shrank the circle ("that would shrink c1
/// to a point"), and two splines it accepted and left as they were.
#[test]
fn equal_refuses_curves_it_cannot_compare() {
    let mut s = equal_kinds_sketch();
    let before = s.doc.to_json();
    for (a, b) in [("e1", "c1"), ("c1", "e1"), ("e1", "l1"), ("s1", "s2"), ("c1", "s1"), ("e1", "s1")] {
        for params in [json!({"a": a, "b": b}), json!({"curves": [a, b]})] {
            let refused = s.execute("sketch.constraint.equal", &params).unwrap_err().to_string();
            assert!(refused.contains("Equal takes two lines, two circles or arcs, or two ellipses"), "{params}: {refused}");
            assert_eq!(s.doc.to_json(), before, "{params}");
        }
    }
}

/// #24228: a design saved with an Equal between two splines (the command took it then, and it did
/// nothing) still opens and solves, with the splines where they were.
#[test]
fn a_saved_equal_between_two_splines_still_evaluates() {
    let mut s = equal_kinds_sketch();
    let sid = s.active_sketch.unwrap();
    let mut doc = (*s.doc).clone();
    {
        let sk = doc.sketch_mut(sid).unwrap();
        let (a, b) = (sk.curve_index("s1").unwrap(), sk.curve_index("s2").unwrap());
        sk.constraints.push(solidcraft_sketch::Constraint {
            id: "k_saved_equal".into(),
            kind: ConstraintKind::Equal { a, b },
            param: None,
            driven: false,
            driven_param: None,
            text: None,
            tolerance: None,
            role: Default::default(),
            count: None,
        });
    }
    let spline_points = |s: &Session| {
        let sk = sketch(s);
        sk.curves[sk.curve_index("s2").unwrap()].kind.point_ids().iter().map(|p| sk.point(*p).unwrap()).collect::<Vec<Vec2>>()
    };
    let before = spline_points(&s);
    s.set_doc(doc);
    s.refresh();
    run(&mut s, "sketch.point", json!({"point": [50, 50]}));
    assert!(sketch(&s).constraints.iter().any(|c| c.id == "k_saved_equal"), "kept");
    assert!(before.iter().zip(&spline_points(&s)).all(|(a, b)| a.dist(*b) < 1e-9), "the spline stays");
}

/// MidPoint on a point and a line, picked either way round: the point goes to the line's
/// middle and the line stays. Picked point first, the line used to turn about its far end to
/// bring its middle to the point (the end of another line clicked, then the line).
#[test]
fn midpoint_moves_the_point_whichever_is_picked_first() {
    for (a, b) in [("l2.start", "l1"), ("l1", "l2.start")] {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points":[[0,0],[20,0]],"infer":false,"connect":false}));
        run(&mut s, "sketch.line", json!({"points":[[5,5],[15,15]],"infer":false,"connect":false}));
        let stays = line_ends(&sketch(&s), "l1");
        run(&mut s, "sketch.constraint.midpoint", json!({"a": a, "b": b}));
        let sk = sketch(&s);
        assert_eq!(line_ends(&sk, "l1"), stays, "{a}, {b}: the line stays");
        let (start, _) = line_ends(&sk, "l2");
        assert!(start.dist(Vec2::new(10.0, 0.0)) < 1e-6, "{a}, {b}: the point is at the middle: {start:?}");
    }
    // A point that can't move: the line comes to it instead.
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points":[[0,0],[20,0]],"infer":false,"connect":false}));
    run(&mut s, "sketch.point", json!({"point":[5,5],"id":"p"}));
    run(&mut s, "sketch.constraint.fix", json!({"entities":["p"],"fixed":true}));
    run(&mut s, "sketch.constraint.midpoint", json!({"a":"p","b":"l1"}));
    assert!(line_midpoint(&sketch(&s), "l1").dist(Vec2::new(5.0, 5.0)) < 1e-6);
}

#[test]
fn conflicting_component_dimension_is_still_refused() {
    let mut s = offset_lines(false);
    let before = serde_json::to_value(sketch(&s)).unwrap();
    let error =
        s.execute("sketch.dimension", &json!({"entities": ["base.end", "slider.start"], "type": "vertical", "value": 11})).unwrap_err().to_string();
    assert!(error.contains("would over-constrain the sketch (conflicts with"), "{error}");
    assert_eq!(serde_json::to_value(sketch(&s)).unwrap(), before);
}

/// #754: an arc and one of its end points, in either order, dimension the arc's length (the
/// pair was refused). A line's end that meets the arc's end counts too; another point does not.
#[test]
fn an_arc_and_its_end_point_dimension_the_arc_length() {
    let arc_length = |s: &Session, a: &str| {
        let sk = sketch(s);
        match sk.segs(sk.curve_index(a).unwrap())[0] {
            cad_values::Seg2::Arc { radius, sweep, .. } => radius * sweep.abs(),
            _ => f64::NAN,
        }
    };
    for (entities, value) in [(json!(["a1", "a1.end"]), 20.0), (json!(["a1.start", "a1"]), 18.0), (json!(["a1", "l1.start"]), 25.0)] {
        let mut s = new_sketch();
        run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [10, 0], "end": [0, 10], "id": "a1"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 10], [-15, 10]], "ids": ["l1"]}));
        let r = run(&mut s, "sketch.dimension", json!({"entities": entities, "value": value}));
        assert_eq!(r["type"], "ArcLengthDimension", "{entities}: {r}");
        assert!((arc_length(&s, "a1") - value).abs() < 1e-6, "{entities}: {}", arc_length(&s, "a1"));
    }
    let mut s = new_sketch();
    run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [10, 0], "end": [0, 10], "id": "a1"}));
    run(&mut s, "sketch.point", json!({"point": [20, 20], "id": "p9"}));
    let e = s.execute("sketch.dimension", &json!({"entities": ["a1", "p9"]})).map(|v| v["type"].clone());
    assert!(!matches!(e, Ok(ref t) if t == "ArcLengthDimension"), "a point off the arc's ends is not an arc length: {e:?}");
}

/// #7464: the distance between a slot's two arc caps measures the centre-to-centre distance
/// (the slot's length), not the gap between their inner edges.
#[test]
fn slot_caps_dimension_is_the_centre_to_centre_distance() {
    let mut s = new_sketch();
    // Centre [0,0], one arc centre [20,0], width 10: caps at ±20 of radius 5, centre-to-centre 40.
    let sl = run(&mut s, "sketch.slot.center_point", json!({"center": [0, 0], "end": [20, 0], "width": 10}));
    // The slot returns its curves as [bottom line, right cap, top line, left cap].
    let curves = ids(&sl["curves"]);
    let d = run(&mut s, "sketch.dimension", json!({"entities": [curves[1], curves[3]], "driven": true}));
    assert!((d["measured"].as_f64().unwrap() - 40.0).abs() < 1e-6, "{d}");
    let sk = sketch(&s);
    assert!(
        sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Distance { .. })),
        "{:?}",
        sk.constraints.iter().map(|c| &c.kind).collect::<Vec<_>>()
    );
    // Two circles drawn apart, not joined as a slot, still measure the gap between their edges (#4064).
    let mut s = new_sketch();
    let c1 = ids(&run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5}))["curves"])[0].clone();
    let c2 = ids(&run(&mut s, "sketch.circle.center", json!({"center": [30, 0], "radius": 5}))["curves"])[0].clone();
    let d = run(&mut s, "sketch.dimension", json!({"entities": [c1, c2], "driven": true}));
    assert!((d["measured"].as_f64().unwrap() - 20.0).abs() < 1e-6, "{d}");
}

/// #26202: a slot's two caps, both measured to their outer edges (`far`, the side of each cap
/// the Dimension tool's click was on), give the slot's overall length; one cap to its outer edge
/// measures from that edge to the other cap's inner edge.
#[test]
fn slot_caps_to_their_outer_edges_dimension_the_overall_length() {
    let mut s = new_sketch();
    // Caps of radius 5 centred at ±20: overall 40 + 5 + 5 = 50.
    let sl = run(&mut s, "sketch.slot.center_point", json!({"center": [0, 0], "end": [20, 0], "width": 10}));
    let curves = ids(&sl["curves"]);
    let (right, left) = (curves[1].clone(), curves[3].clone());
    let d = run(&mut s, "sketch.dimension", json!({"entities": [right, left], "far": [right, left], "driven": true}));
    assert!((d["measured"].as_f64().unwrap() - 50.0).abs() < 1e-6, "{d}");
    assert!(sketch(&s).constraints.iter().any(|c| matches!(c.kind, ConstraintKind::SlotOverallLength { .. })));
    // The right cap's outer edge (x = 25) to the left cap's inner edge (x = −15): 40.
    let d = run(&mut s, "sketch.dimension", json!({"entities": [right, left], "far": [right], "driven": true}));
    assert!((d["measured"].as_f64().unwrap() - 40.0).abs() < 1e-6, "{d}");

    // Lead-ins beside the caps (`continuity` g2) change neither: 0.950366 of the half width is left
    // for the caps' radius.
    let mut s = new_sketch();
    let sl = run(&mut s, "sketch.slot.center_point", json!({"center": [0, 0], "end": [20, 0], "width": 10, "continuity": "g2"}));
    let curves = ids(&sl["curves"]);
    let (right, left) = (curves[1].clone(), curves[3].clone());
    for (far, measured) in [(json!([]), 40.0), (json!([right, left]), 49.50366)] {
        let d = run(&mut s, "sketch.dimension", json!({"entities": [right, left], "far": far, "driven": true}));
        assert!((d["measured"].as_f64().unwrap() - measured).abs() < 1e-4, "{d}");
    }
}

/// A slot's round end dragged by its arc or by a lead-in beside it takes the cursor's distance from
/// its centre, and the slot stays one: each lead-in still runs from a side into its arc.
#[test]
fn a_slot_with_lead_ins_is_dragged_as_one() {
    for grab in ["arc", "lead"] {
        let mut s = new_sketch();
        let sl = run(&mut s, "sketch.slot.center_to_center", json!({"p0": [0, 0], "p1": [40, 0], "width": 10, "continuity": "g2"}));
        let curves = ids(&sl["curves"]);
        // The arc's outer end, and the lead-in's end on it, at 45 degrees.
        let (entity, from) = if grab == "arc" { (&curves[1], [44.75183, 0.0]) } else { (&curves[4], [43.36005, -3.36005]) };
        let to = [40.0 + 1.5 * (from[0] - 40.0), 1.5 * from[1]];
        run(&mut s, "sketch.drag", json!({"entity": entity, "from": from, "to": to}));
        let mut sk = sketch(&s);
        let report = solidcraft_sketch::solve(&mut sk);
        assert!(report.ok(), "{grab}: {report:?}");
        let arc = |k: usize| sk.radius(sk.curve_index(&curves[k]).unwrap()).unwrap();
        assert!((arc(1) - 1.5 * 4.75183).abs() < 1e-3 && (arc(1) - arc(3)).abs() < 1e-6, "{grab}: {} and {}", arc(1), arc(3));
        for lead in &curves[4..] {
            assert!(sk.curves[sk.curve_index(lead).unwrap()].kind.circle_lead_in().is_some(), "{grab}");
        }
    }
}

/// Another arc that starts where a lead-in leaves its side is not the one the lead-in runs into: a
/// drag by the lead-in sizes the slot's.
#[test]
fn a_drag_by_a_lead_in_sizes_the_arc_it_runs_into() {
    let mut s = new_sketch();
    // The lead-ins start 1.138894 half widths behind the arcs' centres.
    let start = [40.0 - 1.138_894 * 5.0, -5.0];
    let other = run(&mut s, "sketch.arc.three_point", json!({"start": [30, -10], "through": [34, -8], "end": start, "connect": false}));
    let other = ids(&other["curves"])[0].clone();
    let sl = run(&mut s, "sketch.slot.center_to_center", json!({"p0": [0, 0], "p1": [40, 0], "width": 10, "continuity": "g2", "connect": false}));
    let curves = ids(&sl["curves"]);
    run(&mut s, "sketch.constraint.coincident", json!({"a": format!("{other}.end"), "b": format!("{}.end", curves[0])}));
    let radius = |s: &Session, c: &String| sketch(s).radius(sketch(s).curve_index(c).unwrap()).unwrap();
    let before = sketch(&s);
    let end = |c: &String| before.curves[before.curve_index(c).unwrap()].kind.ends().unwrap();
    assert_eq!(end(&other).1, end(&curves[4]).0, "the two share that point");
    assert!((radius(&s, &curves[1]) - 4.75183).abs() < 1e-4, "the slot is as it was drawn");
    let from = [43.36005, -3.36005];
    run(&mut s, "sketch.drag", json!({"entity": curves[4], "from": from, "to": [40.0 + 1.5 * (from[0] - 40.0), 1.5 * from[1]]}));
    assert!((radius(&s, &curves[1]) - 1.5 * 4.75183).abs() < 1e-3, "{}", radius(&s, &curves[1]));
}

/// A slot only just long enough for its lead-ins, or a rounded corner whose lead-ins nearly meet the
/// far ends of its lines, stops growing where a drag would run its lines back over the lead-ins: it
/// stays one outline.
#[test]
fn a_drag_stops_where_the_lead_ins_have_no_room() {
    let along = |sk: &solidcraft_sketch::Sketch, line: &str| {
        let (a, b) = sk.curves[sk.curve_index(line).unwrap()].kind.ends().unwrap();
        sk.points[b].pos - sk.points[a].pos
    };
    for (grab, to) in [("side", [75.0, -15.0]), ("arc", [100.0, -30.0]), ("lead", [100.0, -10.0])] {
        let mut s = new_sketch();
        let slot = json!({"p0": [70, -30], "p1": [80, -30], "width": 20, "continuity": "g2", "lead_in": 0.46});
        let curves = ids(&run(&mut s, "sketch.slot.center_to_center", slot)["curves"]);
        let before = sketch(&s);
        let at = |k: usize, t: f64| {
            let segs = before.segs(before.curve_index(&curves[k]).unwrap());
            let p = segs[(segs.len() as f64 * t) as usize].point_at(0.5);
            [p.x, p.y]
        };
        let (entity, from) = match grab {
            "side" => (&curves[2], at(2, 0.5)),
            "arc" => (&curves[1], at(1, 0.5)),
            _ => (&curves[4], at(4, 0.7)),
        };
        // A drag that can't get there is a drag as far as it can, or none.
        let _ = s.execute("sketch.drag", &json!({"entity": entity, "from": from, "to": to}));
        let after = sketch(&s);
        for side in [&curves[0], &curves[2]] {
            let (was, is) = (along(&before, side), along(&after, side));
            assert!(was.dot(is) > 0.0, "{grab}: {is:?} was {was:?}");
        }
        assert_eq!(run(&mut s, "sketch.finish", json!({}))["profiles"], 1, "{grab}");
    }
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 40], [0, 0], [40, 0]]}));
    let round = run(&mut s, "sketch.fillet", json!({"point": "l1.end", "radius": 20, "type": "curvature"}));
    let round = round["curves"][0].as_str().unwrap().to_string();
    let size = sketch(&s).constraints.iter().find(|c| matches!(c.kind, ConstraintKind::Radius { .. })).unwrap().id.clone();
    run(&mut s, "sketch.delete", json!({"entities": [size]}));
    let before = sketch(&s);
    let _ = s.execute("sketch.drag", &json!({"entity": round, "from": [5.857864, 5.857864], "to": [12, 12]}));
    let after = sketch(&s);
    for line in ["l1", "l2"] {
        let (was, is) = (along(&before, line), along(&after, line));
        assert!(was.dot(is) > 0.0, "{line}: {is:?} was {was:?}");
    }
}

/// Two arcs joined by two lines but bulging inward are not a slot's caps: their distance stays
/// the gap between the edges, not a centre-to-centre distance.
#[test]
fn inward_bulging_arc_pairs_keep_the_gap_dimension() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0]], "ids": ["l1"]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 10], [40, 10]], "ids": ["l2"]}));
    run(&mut s, "sketch.arc.three_point", json!({"start": "l1.start", "through": [3, 5], "end": "l2.start", "id": "ca"}));
    run(&mut s, "sketch.arc.three_point", json!({"start": "l1.end", "through": [37, 5], "end": "l2.end", "id": "cb"}));
    let d = run(&mut s, "sketch.dimension", json!({"entities": ["ca", "cb"], "driven": true}));
    // The shape spans x 0..40; the gap between the inward edges is 34 mm, not an overall length.
    assert!((d["measured"].as_f64().unwrap() - 34.0).abs() < 1e-6, "{d}");
    let sk = sketch(&s);
    assert!(
        sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::CircleCircleDistance { .. })),
        "{:?}",
        sk.constraints.iter().map(|c| &c.kind).collect::<Vec<_>>()
    );
}

/// A two-point fit spline between projected endpoints has no independent end directions until
/// the user adds tangent handles. The failed constraint should point to that command (#29299).
#[test]
fn tangent_on_a_two_point_spline_between_projections_explains_how_to_bend_it() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Reference"}));
    run(&mut s, "sketch.line", json!({"points": [[-10, 0], [0, 0]]}));
    run(&mut s, "sketch.line", json!({"points": [[10, 10], [10, 20]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.project", json!({"refs": [{"sketch": "Reference", "curve": "l1"}, {"sketch": "Reference", "curve": "l2"}]}));
    let fit = run(&mut s, "sketch.spline.fit_point", json!({"points": ["l1.end", "l2.start"]}));
    let spline = fit["curves"][0].as_str().unwrap();

    let before = s.doc.to_json();
    for (a, b) in [(spline, "l1"), ("l2", spline)] {
        let err = s.execute("sketch.constraint.tangent", &json!({"a": a, "b": b})).unwrap_err().to_string();
        assert!(err.contains("sketch.spline.handles") && err.contains(&format!("`{spline}`")), "{err}");
        assert_eq!(s.doc.to_json(), before);
    }
    // Fixing the whole spline also fixes its direction. The ordinary refusal still applies.
    run(&mut s, "sketch.constraint.fix", json!({"entity": spline}));
    let err = s.execute("sketch.constraint.tangent", &json!({"a": spline, "b": "l1"})).unwrap_err().to_string();
    assert!(err.contains("fixed") && !err.contains("sketch.spline.handles"), "{err}");
    run(&mut s, "sketch.constraint.fix", json!({"entity": spline}));

    run(&mut s, "sketch.spline.handles", json!({"curve": spline}));
    for (a, b) in [(spline, "l1"), ("l2", spline)] {
        let result = run(&mut s, "sketch.constraint.tangent", json!({"a": a, "b": b}));
        assert_eq!(result["sketch"]["solved"], true);
    }
}

/// #9735: the over-constrain conflict list named the refused dimension's own id — the trial
/// sketch already holds the new constraint under the id it would get, and the next constraint
/// added takes that id. The list names only constraints the sketch already has.
#[test]
fn over_constrain_message_leaves_out_the_refused_dimensions_own_id() {
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": 50}));
    // The sketch holds k1..k6: the refused dimension would take k7, which is not yet one of them.
    let e = s.execute("sketch.dimension", &json!({"entities": ["l3"], "value": 30})).unwrap_err().to_string();
    assert!(e.contains("would over-constrain the sketch (conflicts with"), "{e}");
    assert!(e.contains("k3") && e.contains("k4") && e.contains("k6"), "{e}");
    assert!(!e.contains("k7"), "{e}: the refused dimension's own id must not be listed");
    // The next constraint takes k7: the id the message must not have burned.
    run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": 25}));
    assert_eq!(sketch(&s).constraints.last().unwrap().id, "k7");
}

/// A refused dimension names the constraints it conflicts with, as a refused constraint does:
/// all of them, and none that has nothing to do with it. The solve's own list named a line's
/// join to the origin against an angle between parallel lines, and named nothing against two
/// fixed points.
#[test]
fn over_constrain_message_names_what_the_dimension_conflicts_with() {
    let named = |e: &str| -> Vec<String> {
        let list = e.split("conflicts with ").nth(1).unwrap_or_default();
        let mut ids: Vec<String> = list.trim_end_matches(')').split(", ").map(str::to_string).filter(|x| !x.is_empty()).collect();
        ids.sort();
        ids
    };
    let id_of = |s: &Session, f: &dyn Fn(&ConstraintKind) -> bool| sketch(s).constraints.iter().find(|c| f(&c.kind)).unwrap().id.clone();

    // Parallel lines, one of them joined to the origin: an angle between them conflicts with
    // the Parallel alone.
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [30, 5]], "ids": ["a"], "infer": false}));
    run(&mut s, "sketch.line", json!({"points": [[0, 10], [20, 19]], "ids": ["b"], "infer": false}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "a.start", "b": "origin"}));
    run(&mut s, "sketch.constraint.parallel", json!({"a": "a", "b": "b"}));
    let parallel = id_of(&s, &|k| matches!(k, ConstraintKind::Parallel { .. }));
    let e = s.execute("sketch.dimension", &json!({"entities": ["a", "b"], "type": "angle", "value": "30 deg"})).unwrap_err().to_string();
    assert_eq!(named(&e), vec![parallel], "{e}");

    // Two fixed points 10 apart: a distance of 30 conflicts with both Fixes.
    let mut s = new_sketch();
    run(&mut s, "sketch.point", json!({"point": [5, 5], "id": "p"}));
    run(&mut s, "sketch.point", json!({"point": [15, 5], "id": "q"}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["p", "q"]}));
    let mut want: Vec<String> =
        sketch(&s).constraints.iter().filter(|c| matches!(c.kind, ConstraintKind::Fix { .. })).map(|c| c.id.clone()).collect();
    want.sort();
    assert_eq!(want.len(), 2);
    let e = s.execute("sketch.dimension", &json!({"entities": ["p", "q"], "value": 30})).unwrap_err().to_string();
    assert_eq!(named(&e), want, "{e}");
}

/// #36177: a new dimension that fixed lines block names them, since Fix on a line is no
/// constraint the list could hold. The lines are 10 apart and neither can move.
#[test]
fn over_constrain_message_names_the_fixed_lines_in_the_way() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[5, 5], [25, 5]], "ids": ["a"], "infer": false}));
    run(&mut s, "sketch.line", json!({"points": [[5, 15], [25, 15]], "ids": ["b"], "infer": false}));
    run(&mut s, "sketch.line", json!({"points": [[50, 5], [60, 15]], "ids": ["far"], "infer": false}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["a", "b", "far"], "fixed": true}));
    let before = serde_json::to_value(sketch(&s)).unwrap();
    let e = s.execute("sketch.dimension", &json!({"entities": ["a.start", "b.start"], "value": 30})).unwrap_err().to_string();
    assert!(e.contains("would over-constrain the sketch"), "{e}");
    // The dimension needs one of the two to move; the third line has nothing to do with it.
    assert!(e.contains("; `a` (a line) and `b` (a line) are fixed, so they cannot move: Fix/Unfix releases them"), "{e}");
    assert!(!e.contains("`far`"), "{e}");
    assert_eq!(serde_json::to_value(sketch(&s)).unwrap(), before);
}

/// #9735: "neither entity can move … (they are fixed or fully constrained)" fired for sketches
/// with free degrees of freedom. The refusal now lists the constraints the new one conflicts
/// with by id, as the over-constrain message does.
#[test]
fn conflict_lists_the_constraints_instead_of_claiming_the_entities_are_fixed() {
    // A rectangle from (10,10): 4 degrees of freedom, nothing fixed; its bottom side cannot be
    // made parallel to its right side — the conflict is with the rectangle's own constraints.
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 10], "p1": [50, 30]}));
    let before = serde_json::to_value(sketch(&s)).unwrap();
    let e = s.execute("sketch.constraint.parallel", &json!({"a": "l1", "b": "l2"})).unwrap_err().to_string();
    assert!(!e.contains("fixed or fully constrained"), "{e}");
    // The horizontal on l1 (k1) and the vertical on l2 (k3) are what the parallel conflicts with,
    // each named by its type and the entities it holds (#18474).
    assert!(e.contains("k1 (Horizontal on `l1`)"), "{e}");
    assert!(e.contains("k3 (Vertical on `l2`)"), "{e}");
    assert!(!e.contains("k5"), "{e}: the refused constraint's own id must not be listed");
    assert_eq!(serde_json::to_value(sketch(&s)).unwrap(), before, "the sketch does not change");
    // A rectangle drawn from the origin (2 degrees of freedom): the same refusals name the
    // constraints they conflict with, not fixed entities.
    for (cmd, params) in [
        ("sketch.constraint.parallel", json!({"a": "l1", "b": "l2"})),
        ("sketch.constraint.coincident", json!({"a": "p1", "b": "p3"})),
        ("sketch.constraint.perpendicular", json!({"a": "l1", "b": "l3"})),
    ] {
        let mut s = new_sketch();
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]}));
        let e = s.execute(cmd, &params).unwrap_err().to_string();
        assert!(!e.contains("fixed or fully constrained"), "{cmd} {params}: {e}");
        assert!(e.contains("conflicts with"), "{cmd} {params}: {e}");
    }
}

/// #36002: a refused Collinear says in plain words what keeps the two lines off one line, and
/// still names the constraints. A horizontal and a vertical line can share a line only if one of
/// them shrinks to a point, which the refusal used to talk about instead.
#[test]
fn a_refused_collinear_says_why_in_plain_words_and_names_the_constraints() {
    let id_of = |s: &Session, f: &dyn Fn(&ConstraintKind) -> bool| sketch(s).constraints.iter().find(|c| f(&c.kind)).unwrap().id.clone();
    let corner = || {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points": [[10, 10], [50, 10], [50, 30]], "ids": ["l1", "l2"], "infer": false}));
        s
    };
    let refusal = |s: &mut Session| {
        let before = serde_json::to_value(sketch(s)).unwrap();
        let e = refused(s, "sketch.constraint.collinear", json!({"a": "l1", "b": "l2"}));
        assert_eq!(serde_json::to_value(sketch(s)).unwrap(), before, "the sketch does not change");
        e
    };

    // One horizontal, one vertical, joined at a corner.
    let mut s = corner();
    run(&mut s, "sketch.constraint.horizontal", json!({"line": "l1"}));
    run(&mut s, "sketch.constraint.vertical", json!({"line": "l2"}));
    let (h, v) = (id_of(&s, &|k| matches!(k, ConstraintKind::Horizontal { .. })), id_of(&s, &|k| matches!(k, ConstraintKind::Vertical { .. })));
    let e = refusal(&mut s);
    assert!(
        e.contains(&format!(
            "that conflicts with the sketch: `l1` and `l2` cannot lie on one line while `l1` is horizontal, `l2` is vertical and they meet at a corner; it conflicts with {h} (Horizontal on `l1`), {v} (Vertical on `l2`)"
        )),
        "{e}"
    );

    // Held square to each other: that alone is in the way.
    let mut s = corner();
    run(&mut s, "sketch.constraint.perpendicular", json!({"a": "l1", "b": "l2"}));
    let square = id_of(&s, &|k| matches!(k, ConstraintKind::Perpendicular { .. }));
    let e = refusal(&mut s);
    assert!(e.contains("cannot lie on one line while `l1` and `l2` are perpendicular and they meet at a corner"), "{e}");
    assert!(e.contains(&format!("it conflicts with {square} (Perpendicular on `l1` and `l2`)")), "{e}");

    // Parallel lines a dimension keeps 5 apart: the sentence names both reasons.
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[10, 10], [50, 10]], "ids": ["l1"], "infer": false}));
    run(&mut s, "sketch.line", json!({"points": [[10, 15], [50, 15]], "ids": ["l2"], "infer": false}));
    run(&mut s, "sketch.constraint.parallel", json!({"a": "l1", "b": "l2"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l2.start", "l1"], "value": 5}));
    let d = id_of(&s, &|k| matches!(k, ConstraintKind::PointLineDistance { .. }));
    let e = refusal(&mut s);
    assert!(
        e.contains("`l1` and `l2` cannot lie on one line while `l1` and `l2` are parallel and the distance from `l2.start` to `l1` is dimensioned;"),
        "{e}"
    );
    assert!(e.contains(&format!("{d} (LinearDimension on ")), "{e}");

    // Without a constraint in the way the corner opens out: Collinear is taken as before.
    let mut s = corner();
    run(&mut s, "sketch.constraint.collinear", json!({"a": "l1", "b": "l2"}));
}

/// #18474: a point held on a curve is named as the rest of the product names it — the glyph, the
/// sketch report and `sketch.glyphs` all call it Coincident, so a refusal calling it anything else
/// would send the person looking for a constraint that is not on screen under that name.
#[test]
fn a_point_held_on_a_curve_is_named_coincident_as_the_rest_of_the_product_names_it() {
    let mut s = new_sketch();
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 20, "id": "c1"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 20], [40, 20]], "ids": ["l1"]}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "l1.start", "b": "c1"}));
    let sk = sketch(&s);
    let Some(held) = sk.constraints.iter().find(|c| matches!(c.kind, ConstraintKind::PointOnCurve { .. })) else {
        panic!("{:?}", sk.constraints.iter().map(|c| &c.kind).collect::<Vec<_>>())
    };
    assert_eq!(crate::cmd::sketch::named(&sk, held), "k2 (Coincident on `l1.start` and `c1`)");
}

/// #18474: every constraint a refusal names leads back to something on screen — the type name the
/// glyphs and the sketch report use, and the id of every point and curve it holds. Checked over a
/// spread of kinds, so a kind that grows a naming rule of its own, or one whose entities go
/// missing, is caught here rather than in a refusal the person is left to puzzle over.
#[test]
fn a_named_constraint_leads_back_to_its_type_and_every_entity_it_holds() {
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]}));
    run(&mut s, "sketch.circle.center", json!({"center": [60, 10], "radius": 8, "id": "c1"}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [80, 0], "through": [90, 10], "end": [80, 20], "id": "a1"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["c1"], "value": 16}));
    let sk = sketch(&s);
    assert!(sk.constraints.len() > 4, "{:?}", sk.constraints.iter().map(|c| &c.id).collect::<Vec<_>>());
    for c in &sk.constraints {
        let text = crate::cmd::sketch::named(&sk, c);
        assert!(text.starts_with(&format!("{} ({}", c.id, c.kind.name())), "{text}");
        let (points, curves) = c.kind.indices();
        for id in points.iter().filter_map(|i| sk.points.get(*i)).map(|p| &p.id) {
            assert!(text.contains(&format!("`{id}`")), "{text}: leaves out the point {id}");
        }
        for id in curves.iter().filter_map(|i| sk.curves.get(*i)).map(|c| &c.id) {
            assert!(text.contains(&format!("`{id}`")), "{text}: leaves out the curve {id}");
        }
    }
}

/// The constraint commands say which selection they take whole (#5501): two lines give the
/// line pairs their `a, b` in pick order, a line and a circle give Tangent, and a selection a
/// command can't take whole (or a command outside a sketch) gives nothing.
#[test]
fn constraints_take_the_selection_from_their_own_specs() {
    use crate::Sel;
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "ids": ["l1"]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 5], [10, 8]], "ids": ["l2"]}));
    run(&mut s, "sketch.circle.center", json!({"center": [20, 10], "radius": 5, "id": "c"}));
    let curve = |id: &str| Sel::SketchCurve { id: id.into(), sketch: None };
    let fits =
        |s: &Session| -> Vec<&'static str> { crate::command_specs().into_iter().filter(|c| c.for_selection(s).is_some()).map(|c| c.id).collect() };
    s.selection = vec![curve("l2"), curve("l1")];
    let two_lines = fits(&s);
    for id in ["sketch.constraint.parallel", "sketch.constraint.perpendicular", "sketch.constraint.collinear", "sketch.constraint.equal"] {
        assert!(two_lines.contains(&id), "{id} takes two lines: {two_lines:?}");
        let p = crate::find_command(id).and_then(|c| c.for_selection(&s)).unwrap();
        assert_eq!(p, json!({"a": "l2", "b": "l1"}), "{id} keeps pick order");
    }
    assert!(!two_lines.contains(&"sketch.constraint.horizontal_vertical"), "{two_lines:?}");
    s.selection = vec![curve("l1"), curve("c")];
    assert!(fits(&s).contains(&"sketch.constraint.tangent"));
    // The same curve twice, and nothing selected, fit no pair.
    s.selection = vec![curve("l1"), curve("l1")];
    assert!(!fits(&s).contains(&"sketch.constraint.parallel"));
    s.selection.clear();
    assert!(fits(&s).is_empty(), "{:?}", fits(&s));
    // Outside a sketch the constraints are disabled, so they take nothing.
    run(&mut s, "sketch.finish", json!({}));
    s.selection = vec![curve("l2"), curve("l1")];
    assert!(fits(&s).is_empty(), "{:?}", fits(&s));
}

/// #25717: selecting a fit-point spline together with one of its own tangent handle lines (or the
/// handle line alone) lets Horizontal/Vertical, Horizontal and Vertical constrain that handle.
#[test]
fn horizontal_vertical_preselection_takes_a_splines_own_tangent_handle() {
    let mut s = new_sketch();
    let spline = run(&mut s, "sketch.spline.fit_point", json!({"points": [[0, 0], [10, 6], [20, 2]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.spline.handles", json!({"curve": spline}));
    let other_line = run(&mut s, "sketch.line", json!({"points": [[0, -10], [10, -10]], "infer": false}))["curves"][0].as_str().unwrap().to_string();
    let handle =
        sketch(&s).curves.iter().find(|c| c.spline_handle_of.as_deref() == Some(spline.as_str())).expect("a stored tangent handle line").id.clone();
    let curve = |id: &str| crate::Sel::SketchCurve { id: id.into(), sketch: None };

    for sel in [vec![curve(&handle)], vec![curve(&spline), curve(&handle)], vec![curve(&handle), curve(&spline)]] {
        s.selection = sel.clone();
        for cmd in ["sketch.constraint.horizontal_vertical", "sketch.constraint.horizontal", "sketch.constraint.vertical"] {
            let params = crate::find_command(cmd).and_then(|c| c.for_selection(&s));
            assert_eq!(params, Some(json!({"line": handle})), "{cmd} for {sel:?}");
        }
    }

    // An unrelated line selected with the spline is not accepted as the spline's handle.
    s.selection = vec![curve(&spline), curve(&other_line)];
    for cmd in ["sketch.constraint.horizontal_vertical", "sketch.constraint.horizontal", "sketch.constraint.vertical"] {
        assert!(crate::find_command(cmd).and_then(|c| c.for_selection(&s)).is_none(), "{cmd} must refuse spline + unrelated line");
    }
}

/// A point placed by a parameter expression (#16554): the inspection says why it is fixed,
/// Unfix frees it as plain numbers, and moving it before that is refused with the expression.
#[test]
fn a_point_placed_by_an_expression_says_so_unfixes_and_refuses_a_move() {
    let point = |s: &mut Session, id: &str| {
        run(s, "sketch.inspect", json!({}))["points"].as_array().and_then(|a| a.iter().find(|p| p["id"] == id).cloned()).unwrap_or(Value::Null)
    };
    for toggle in [false, true] {
        let mut s = new_sketch();
        run(&mut s, "parameters.add", json!({"name": "w", "expression": "20"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], ["w", 0]]}));
        let p1 = point(&mut s, "p1");
        assert_eq!(p1["fixed"], true, "{p1}");
        assert_eq!(p1["fixed_by"], json!({"x": "w"}), "{p1}");
        let e = s.execute("sketch.move_points", &json!({"moves": [{"point": "p1", "to": [5, 5]}]})).unwrap_err().to_string();
        assert!(e.contains("\"w\"") && e.contains("p1"), "{e}");
        let params = if toggle { json!({"entities": ["p1"]}) } else { json!({"entities": ["p1"], "fixed": false}) };
        let r = run(&mut s, "sketch.constraint.fix", params);
        assert_eq!(r["result"], json!({"fixed": false, "changed": 1}), "{r}");
        let p1 = point(&mut s, "p1");
        assert!(p1.get("fixed_by").is_none_or(Value::is_null), "{p1}");
        assert_eq!(p1["at"], json!([20.0, 0.0]), "{p1}");
        // Free now: it no longer follows the parameter, and it can be moved.
        run(&mut s, "parameters.change", json!({"name": "w", "expression": "30"}));
        assert_eq!(point(&mut s, "p1")["at"], json!([20.0, 0.0]));
        let r = run(&mut s, "sketch.move_points", json!({"moves": [{"point": "p1", "to": [25, 0]}]}));
        assert_eq!(r["moved"][0]["reached"], true, "{r}");
    }
    // An equation curve's fit points come from its formulas at every solve: unfixing one is refused.
    let mut s = new_sketch();
    let r = run(&mut s, "sketch.equation_curve", json!({"x": "t", "y": "t * t", "start": -2, "end": 2}));
    let curve = r["curve"].as_str().unwrap_or_default().to_string();
    let before = serde_json::to_value(sketch(&s)).unwrap();
    let pt = sketch(&s).points.iter().find(|p| p.fixed && p.id != "origin").map(|p| p.id.clone()).unwrap();
    let e = s.execute("sketch.constraint.fix", &json!({"entities": [pt], "fixed": false})).unwrap_err().to_string();
    assert!(e.contains("equation") && e.contains(&curve), "{e}");
    assert_eq!(serde_json::to_value(sketch(&s)).unwrap(), before, "the sketch does not change");
}

/// A point already fixed, or placed by an expression, takes a new expression through
/// `sketch.point` with its own `id`: it keeps its id and the lines on it, follows the new
/// parameter, and a point that is free still refuses the id as taken.
#[test]
fn sketch_point_with_the_id_of_a_held_point_puts_it_on_new_expressions() {
    let at = |s: &mut Session, id: &str| {
        run(s, "sketch.inspect", json!({}))["points"].as_array().and_then(|a| a.iter().find(|p| p["id"] == id).cloned()).unwrap_or(Value::Null)
    };
    for fixed_by_number in [false, true] {
        let mut s = new_sketch();
        run(&mut s, "parameters.add", json!({"name": "w", "expression": "20"}));
        run(&mut s, "parameters.add", json!({"name": "k", "expression": "35"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]]}));
        run(&mut s, "sketch.line", json!({"points": [[10, 0], ["w", 15]]}));
        let corner = if fixed_by_number {
            // Held by a plain Fix constraint instead of by expressions.
            run(&mut s, "sketch.point", json!({"point": [12, 12], "id": "corner"}));
            run(&mut s, "sketch.constraint.fix", json!({"entity": "corner"}));
            "corner".to_string()
        } else {
            sketch(&s).points.iter().find(|p| p.exprs.is_some()).map(|p| p.id.clone()).expect("the corner placed by `w`")
        };
        let corner = corner.as_str();
        let before = sketch(&s);
        let r = run(&mut s, "sketch.point", json!({"point": ["k", 8], "id": corner}));
        assert_eq!(r["point"], corner, "{r}");
        let moved = at(&mut s, corner);
        assert_eq!(moved["at"], json!([35.0, 8.0]), "{moved}");
        assert_eq!(moved["fixed_by"], json!({"x": "k"}), "{moved}");
        let after = sketch(&s);
        assert_eq!(after.points.len(), before.points.len(), "no point is drawn");
        assert_eq!(after.curves.len(), before.curves.len());
        assert_eq!(after.constraints.len(), before.constraints.len() - usize::from(fixed_by_number), "its other constraints stay");
        // It follows the new parameter, not the old one.
        run(&mut s, "parameters.change", json!({"name": "k", "expression": "50"}));
        assert_eq!(at(&mut s, corner)["at"], json!([50.0, 8.0]));
        // Plain numbers take the expression off and leave the point fixed there.
        run(&mut s, "sketch.point", json!({"point": [3, 4], "id": corner}));
        let plain = at(&mut s, corner);
        assert_eq!(plain["at"], json!([3.0, 4.0]), "{plain}");
        assert_eq!(plain["fixed"], true, "{plain}");
        assert!(plain.get("fixed_by").is_none_or(Value::is_null), "{plain}");
    }
    // A free point, or the origin, still refuses the id: nothing is moved by mistake.
    let mut s = new_sketch();
    run(&mut s, "sketch.point", json!({"point": [5, 5], "id": "free"}));
    let before = serde_json::to_value(sketch(&s)).unwrap();
    for id in ["free", "origin"] {
        assert!(s.execute("sketch.point", &json!({"point": [9, 9], "id": id})).is_err(), "{id}");
    }
    assert_eq!(serde_json::to_value(sketch(&s)).unwrap(), before);
}

/// A negative value on a sided distance dimension flips the free side to the opposite side of its
/// reference and stores the positive magnitude; intrinsic sizes (length, radius) still refuse it.
#[test]
fn negative_distance_dimension_flips_to_the_opposite_side() {
    // DistanceX from origin to a point on +X.
    let mut s = new_sketch();
    run(&mut s, "sketch.point", json!({"point": [15, 0]}));
    let d = run(&mut s, "sketch.dimension", json!({"entities": ["origin", "p1"], "type": "horizontal", "value": -10}));
    assert!((d["measured"].as_f64().unwrap() - 10.0).abs() < 1e-6, "{d}");
    assert_eq!(d["expression"], "10 mm");
    assert!((sketch(&s).points[1].pos.x + 10.0).abs() < 1e-6, "p1 should flip to -10: {:?}", sketch(&s).points[1].pos);

    // DistanceY from origin to a point on +Y.
    let mut s = new_sketch();
    run(&mut s, "sketch.point", json!({"point": [0, 15]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["origin", "p1"], "type": "vertical", "value": -12}));
    assert!((sketch(&s).points[1].pos.y + 12.0).abs() < 1e-6, "p1 should flip to -12: {:?}", sketch(&s).points[1].pos);

    // PointLineDistance from the sketch's y-axis to a point on +X.
    let mut s = new_sketch();
    run(&mut s, "sketch.point", json!({"point": [15, 5]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["y", "p1"], "value": -8}));
    assert!((sketch(&s).points[1].pos.x + 8.0).abs() < 1e-6, "p1 should flip across y-axis to -8: {:?}", sketch(&s).points[1].pos);

    // Distance between origin and a point on +X.
    let mut s = new_sketch();
    run(&mut s, "sketch.point", json!({"point": [15, 0]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["origin", "p1"], "value": -10}));
    assert!((sketch(&s).points[1].pos.x + 10.0).abs() < 1e-6, "p1 should flip to -10: {:?}", sketch(&s).points[1].pos);

    // Negative parametric expression keeps the parameter link.
    let mut s = new_sketch();
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "10 mm"}));
    run(&mut s, "sketch.point", json!({"point": [15, 0]}));
    let d = run(&mut s, "sketch.dimension", json!({"entities": ["origin", "p1"], "type": "horizontal", "value": "-w"}));
    assert_eq!(d["expression"], "-(-w)");
    assert!((sketch(&s).points[1].pos.x + 10.0).abs() < 1e-6);

    // Editing an existing sided distance dimension to a negative value also flips and normalizes.
    let mut s = new_sketch();
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "10 mm"}));
    run(&mut s, "sketch.point", json!({"point": [15, 0]}));
    let d = run(&mut s, "sketch.dimension", json!({"entities": ["origin", "p1"], "type": "horizontal", "value": 15}));
    let param = d["param"].as_str().unwrap().to_string();
    let changed = run(&mut s, "parameters.change", json!({"name": param, "expression": "-10"}));
    assert_eq!(changed["expression"], "10 mm");
    assert!((sketch(&s).points[1].pos.x + 10.0).abs() < 1e-6, "p1 should flip to -10: {:?}", sketch(&s).points[1].pos);
    let changed = run(&mut s, "parameters.change", json!({"name": param, "expression": "-w"}));
    assert_eq!(changed["expression"], "-(-w)");
    assert!((sketch(&s).points[1].pos.x - 10.0).abs() < 1e-6, "p1 should flip back to +10: {:?}", sketch(&s).points[1].pos);

    // Intrinsic sizes (line length, circle radius) still refuse negative values.
    let mut s = sketch_with_len();
    assert!(s.execute("sketch.dimension", &json!({"entities": ["la"], "value": -10})).is_err());
    let c = ids(&run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5}))["curves"])[0].clone();
    assert!(s.execute("sketch.dimension", &json!({"entities": [c], "value": -5})).is_err());
}

/// An arc's centre and radius, as the sketch holds them.
fn round_of(sk: &solidcraft_sketch::Sketch, id: &str) -> (Vec2, f64) {
    let i = sk.curve_index(id).unwrap();
    let solidcraft_sketch::CurveKind::Arc { c, .. } = sk.curves[i].kind else { panic!("{id} is not an arc") };
    (sk.point(c).unwrap(), sk.radius(i).unwrap())
}

/// Where the point halfway along an arc lies, from the arc as the sketch holds it, and the middle
/// of its chord.
fn arc_middles(sk: &solidcraft_sketch::Sketch, id: &str) -> (Vec2, Vec2) {
    let i = sk.curve_index(id).unwrap();
    let solidcraft_sketch::CurveKind::Arc { c, a, b } = sk.curves[i].kind else { panic!("{id} is not an arc") };
    let (centre, start, end) = (sk.point(c).unwrap(), sk.point(a).unwrap(), sk.point(b).unwrap());
    let mut sweep = (end - centre).angle() - (start - centre).angle();
    while sweep <= 0.0 {
        sweep += std::f64::consts::TAU;
    }
    let half = (start - centre).angle() + sweep / 2.0;
    let radius = centre.dist(start);
    (centre + Vec2::new(radius * half.det_cos(), radius * half.det_sin()), (start + end) * 0.5)
}

/// MidPoint on an arc: the point goes halfway along the arc, which is not the middle of its
/// chord, from a point and an arc picked either way round or given as `point` and `line`; it
/// stays there when the arc's radius is dimensioned afterwards (#16860).
#[test]
fn midpoint_holds_a_point_halfway_along_an_arc() {
    for form in 0..3 {
        let mut s = new_sketch();
        let arc = ids(&run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [10, 0], "end": [0, 10]}))["curves"])[0].clone();
        run(&mut s, "sketch.point", json!({"point": [3, 1], "id": "m", "connect": false}));
        let params = match form {
            0 => json!({"point": "m", "line": arc}),
            1 => json!({"a": "m", "b": arc}),
            _ => json!({"a": arc, "b": "m"}),
        };
        let made = run(&mut s, "sketch.constraint.midpoint", params);
        assert_eq!(made["sketch"]["solved"], true, "form {form}: {made}");
        let sk = sketch(&s);
        let m = sk.point(sk.resolve_point("m").unwrap()).unwrap();
        let (middle, chord) = arc_middles(&sk, &arc);
        assert!(m.dist(middle) < 1e-5, "form {form}: {m:?} should be halfway along the arc, at {middle:?}");
        // The arc stays and the point comes to it, whichever way it was named: halfway along the
        // arc, not at the middle of its chord (5, 5).
        let r = std::f64::consts::FRAC_1_SQRT_2 * 10.0;
        assert!(m.dist(Vec2::new(r, r)) < 1e-5, "form {form}: {m:?}");
        assert!(m.dist(chord) > 1.0, "form {form}: not the middle of the chord {chord:?}: {m:?}");
        run(&mut s, "sketch.dimension", json!({"entities": [arc], "value": 20}));
        let sk = sketch(&s);
        let m = sk.point(sk.resolve_point("m").unwrap()).unwrap();
        let (centre, radius) = round_of(&sk, &arc);
        assert!((radius - 20.0).abs() < 1e-6, "form {form}: radius {radius}");
        assert!(m.dist(arc_middles(&sk, &arc).0) < 1e-5, "form {form}: still halfway along the arc: {m:?} (centre {centre:?})");
    }
}

#[test]
fn moving_a_mirrored_fillet_with_a_midpoint_reaches_the_cursor() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [44.75, 0], [17.576789335255352, 30.65]]}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": "l1.start", "fixed": true}));
    run(&mut s, "sketch.fillet", json!({"a": "l1", "b": "l2", "radius": 3.15}));
    run(&mut s, "sketch.point", json!({"point": [41.6, 1.575], "id": "m", "connect": false}));
    run(&mut s, "sketch.constraint.midpoint", json!({"point": "m", "line": "a1"}));
    for (point, to) in [("l2.end", [-17.55, -28.16]), ("l2.end", [77.83, 18.1]), ("l1.end", [69.75, -6.72])] {
        run(&mut s, "sketch.move_point", json!({"point": point, "to": to}));
    }
    let sk = sketch(&s);
    let end = sk.point(sk.resolve_point("l1.end").unwrap()).unwrap();
    assert!(end.dist(Vec2::new(69.75, -6.72)) < 1e-6, "{end:?}");
}

/// What MidPoint on an arc refuses: a circle, which has no middle, and one of the arc's own
/// ends, which would shrink the arc to a point.
#[test]
fn midpoint_refuses_a_circle_and_an_end_of_the_arc() {
    let mut s = new_sketch();
    let arc = ids(&run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [10, 0], "end": [0, 10]}))["curves"])[0].clone();
    let circle = ids(&run(&mut s, "sketch.circle.center", json!({"center": [40, 0], "radius": 5}))["curves"])[0].clone();
    run(&mut s, "sketch.point", json!({"point": [3, 1], "id": "m", "connect": false}));
    let e = s.execute("sketch.constraint.midpoint", &json!({"a": "m", "b": circle})).unwrap_err().to_string();
    assert!(e.contains("a point and a line or an arc"), "{e}");
    let end = sketch(&s).curves.iter().find_map(|c| (c.id == arc).then(|| c.kind.ends())).flatten().unwrap().0;
    let end = sketch(&s).points[end].id.clone();
    let e = s.execute("sketch.constraint.midpoint", &json!({"a": end, "b": arc})).unwrap_err().to_string();
    assert!(e.contains("an arc's own end"), "{e}");
}

/// A menu or toolbar offers MidPoint for a point picked with an arc, but not with a circle, which
/// has no ends (#16860).
#[test]
fn midpoint_is_offered_for_a_point_and_an_arc_but_not_a_circle() {
    let mut s = new_sketch();
    let arc = ids(&run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [10, 0], "end": [0, 10]}))["curves"])[0].clone();
    let circle = ids(&run(&mut s, "sketch.circle.center", json!({"center": [30, 0], "radius": 4}))["curves"])[0].clone();
    run(&mut s, "sketch.point", json!({"point": [3, 1], "id": "m", "connect": false}));
    let midpoint = crate::find_command("sketch.constraint.midpoint").unwrap();
    let pick = |curve: &str| vec![crate::Sel::SketchPoint { id: "m".into() }, crate::Sel::SketchCurve { id: curve.into(), sketch: None }];
    s.selection = pick(&arc);
    assert!(midpoint.for_selection(&s).is_some(), "a point and an arc");
    s.selection = pick(&circle);
    assert!(midpoint.for_selection(&s).is_none(), "a point and a circle");
}

/// A 40 × 20 rectangle (l1 bottom, l2 right, l3 top, l4 left) with its sizes dimensioned and a
/// circle c1 of radius 5 inside, made into group "Plate" with `scale`; returns the group's reply.
fn plate_group(s: &mut Session, scale: &str) -> Value {
    run(s, "sketch.rectangle.two_point", json!({"p0": [10, 5], "p1": [50, 25]}));
    run(s, "sketch.dimension", json!({"entities": ["l1"], "value": 40}));
    run(s, "sketch.dimension", json!({"entities": ["l2"], "value": 20}));
    run(s, "sketch.circle.center", json!({"center": [30, 15], "radius": 5}));
    run(s, "sketch.group.make", json!({"curves": ["l1", "l2", "l3", "l4", "c1"], "scale": scale, "name": "Plate"}))
}

fn at(s: &Session, point: &str) -> Vec2 {
    let sk = sketch(s);
    sk.point(sk.resolve_point(point).unwrap()).unwrap()
}

fn refused(s: &mut Session, id: &str, p: Value) -> String {
    match s.execute(id, &p) {
        Ok(v) => panic!("{id} {p} should be refused: {v}"),
        Err(e) => e.to_string(),
    }
}

/// #4069: Make Group holds the profile's own constraints and leaves the group three freedoms;
/// a coincident on its origin and a horizontal on its axis place it fully.
#[test]
fn a_group_is_placed_by_a_coincident_on_its_origin_and_a_direction_on_its_axis() {
    let mut s = new_sketch();
    let made = plate_group(&mut s, "fixed");
    assert_eq!(made["dof"], json!(3), "{made}");
    assert!(made["sketch"]["solved"].as_bool().unwrap(), "{made}");
    let held = ids(&made["held"]);
    assert!(held.len() >= 6, "the rectangle's relations and dimensions are held: {made}");
    let sk = sketch(&s);
    assert!(held.iter().all(|h| sk.is_held(h)));
    let origin = made["origin"].as_str().unwrap().to_string();
    let axis = made["axis"].as_str().unwrap().to_string();
    assert!(at(&s, &origin).dist(Vec2::new(30.0, 15.0)) < 1e-9, "the origin goes at the box centre");
    run(&mut s, "sketch.constraint.coincident", json!({"a": origin, "b": "origin"}));
    let placed = run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": axis, "mode": "horizontal"}));
    assert_eq!(placed["sketch"]["dof"], json!(0), "{placed}");
    assert!(at(&s, "l1.start").dist(Vec2::new(-20.0, -10.0)) < 1e-6, "the group moved as one: {:?}", at(&s, "l1.start"));
    assert!(at(&s, "l3.start").dist(Vec2::new(20.0, 10.0)) < 1e-6);
}

/// Ungrouping a group makes its held constraints drive again; a group's id given to Delete, or its
/// axis deleted, ungroups it too; deleting its last member deletes it with its axis.
#[test]
fn ungroup_and_delete_turn_a_group_back_into_plain_geometry() {
    let mut s = new_sketch();
    let made = plate_group(&mut s, "fixed");
    let group = made["group"].as_str().unwrap().to_string();
    let ungrouped = run(&mut s, "sketch.group.ungroup", json!({"group": group}));
    assert_eq!(ids(&ungrouped["restored"]), ids(&made["held"]));
    assert_eq!(ids(&ungrouped["curves"]), ["l1", "l2", "l3", "l4", "c1"]);
    let sk = sketch(&s);
    assert!(sk.groups.is_empty() && !sk.is_held(&ids(&made["held"])[0]));
    assert!(sk.curve_index(made["axis"].as_str().unwrap()).is_some(), "the axis stays as a construction line");

    let mut s = new_sketch();
    let made = plate_group(&mut s, "fixed");
    run(&mut s, "sketch.delete", json!({"entities": [made["group"]]}));
    let sk = sketch(&s);
    assert!(sk.groups.is_empty() && sk.curves.len() == 6, "only the group goes: {:?}", sk.curves);

    let mut s = new_sketch();
    let made = plate_group(&mut s, "fixed");
    run(&mut s, "sketch.delete", json!({"entities": [made["axis"]]}));
    assert!(sketch(&s).groups.is_empty());

    let mut s = new_sketch();
    let made = plate_group(&mut s, "fixed");
    run(&mut s, "sketch.delete", json!({"entities": ["c1"]}));
    assert_eq!(sketch(&s).groups[0].curves, ["l1", "l2", "l3", "l4"]);
    run(&mut s, "sketch.delete", json!({"entities": ["l1", "l2", "l3", "l4"]}));
    let sk = sketch(&s);
    assert!(sk.groups.is_empty() && sk.curve_index(made["axis"].as_str().unwrap()).is_none(), "{:?}", sk.curves);
}

/// In a free group one length dimension between members sets the size; a second that disagrees
/// is refused. A closed group keeps its shape: any other constraint wholly inside it is refused
/// and points to Edit Group Contents, and is taken while the group is open (and held once it closes);
/// a reference dimension inside it is taken.
#[test]
fn a_group_takes_one_size_when_free_and_none_when_rigid() {
    let mut s = new_sketch();
    let made = plate_group(&mut s, "free");
    assert_eq!(made["dof"], json!(4), "{made}");
    let sized = run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": 80}));
    assert_eq!(sized["sketch"]["dof"], json!(3), "{sized}");
    assert!((at(&s, "l2.start").dist(at(&s, "l2.end")) - 40.0).abs() < 1e-6, "the proportions stay");
    let second = refused(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": 50}));
    assert!(second.contains("over-constrain"), "{second}");

    let mut s = new_sketch();
    let made = plate_group(&mut s, "fixed");
    let group = made["group"].as_str().unwrap();
    let edit_contents = "which keeps its shape: open the group with Edit Group Contents to change its shape";
    let parallel = refused(&mut s, "sketch.constraint.parallel", json!({"a": "l1", "b": "l3"}));
    assert!(parallel.contains("group Plate") && parallel.contains(edit_contents), "{parallel}");
    let length = refused(&mut s, "sketch.dimension", json!({"entities": ["l3"], "value": 45}));
    assert!(length.contains(edit_contents), "{length}");
    let reference = run(&mut s, "sketch.dimension", json!({"entities": ["l3"], "driven": true}));
    assert_eq!(reference["driven"], json!(true), "{reference}");
    run(&mut s, "sketch.group.open", json!({"group": group}));
    let parallel = run(&mut s, "sketch.constraint.parallel", json!({"a": "l1", "b": "l3"}));
    let id = parallel["constraint"].as_str().unwrap().to_string();
    let closed = run(&mut s, "sketch.group.close", json!({}));
    assert!(ids(&closed["held"]).contains(&id), "a constraint added while open is held once it closes: {closed}");
}

/// Members cannot be trimmed, filleted or offset on their own; what cannot be a
/// member is refused; bad parameters are refused, not crashed on.
#[test]
fn group_members_refuse_edits_that_would_change_them_alone() {
    let mut s = new_sketch();
    plate_group(&mut s, "fixed");
    let why = "`l1` is part of group Plate, which keeps its shape: open it with Edit Group Contents to change it";
    assert!(refused(&mut s, "sketch.trim", json!({"curve": "l1", "at": [20, 5]})).contains(why));
    assert!(refused(&mut s, "sketch.fillet", json!({"a": "l1", "b": "l2", "radius": 2})).contains("is part of group Plate"));
    assert!(refused(&mut s, "sketch.offset", json!({"curves": ["l1"], "distance": 2})).contains(why));
    run(&mut s, "sketch.line", json!({"points": [[100, 0], [120, 0]], "infer": false}));
    let lines = sketch(&s).curves.iter().filter(|c| c.link.is_none()).count();
    assert!(refused(&mut s, "sketch.group.make", json!({"curves": ["l2"]})).contains("already part of group Plate"));
    let axis = sketch(&s).groups[0].axis.clone();
    assert!(refused(&mut s, "sketch.group.make", json!({"curves": [axis]})).contains("axis"));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "l6.start", "b": "x"}));
    let linked = sketch(&s).curves.iter().find(|c| c.link.is_some()).map(|c| c.id.clone()).unwrap();
    assert!(refused(&mut s, "sketch.group.make", json!({"curves": [linked]})).contains("projected"));
    for p in [
        json!({}),
        json!({"curves": []}),
        json!({"curves": ["nope"]}),
        json!({"curves": ["l6"], "origin": "nope"}),
        json!({"curves": ["l6"], "scale": "huge"}),
        json!({"curves": ["l6"], "origin": [f64::MAX, 0]}),
    ] {
        refused(&mut s, "sketch.group.make", p);
    }
    refused(&mut s, "sketch.group.ungroup", json!({"group": "l6"}));
    refused(&mut s, "sketch.group.properties", json!({"group": "nope"}));
    assert_eq!(sketch(&s).curves.iter().filter(|c| c.link.is_none()).count(), lines, "refusals change nothing");
}

/// Placed "Plate" (fixed): its origin coincident with the sketch origin and its axis horizontal,
/// and an outside line whose end is coincident with the member point `l3.start` (the top right
/// corner). Returns (group id, axis id, the ids of those three constraints, the outside line).
fn placed_plate(s: &mut Session) -> (String, String, Vec<String>, String) {
    let made = plate_group(s, "fixed");
    let (group, axis, origin) =
        (made["group"].as_str().unwrap().to_string(), made["axis"].as_str().unwrap().to_string(), made["origin"].as_str().unwrap().to_string());
    let mut placing = Vec::new();
    placing.push(run(s, "sketch.constraint.coincident", json!({"a": origin, "b": "origin"}))["constraint"].as_str().unwrap().to_string());
    placing.push(
        run(s, "sketch.constraint.horizontal_vertical", json!({"line": axis, "mode": "horizontal"}))["constraint"].as_str().unwrap().to_string(),
    );
    let line = ids(&run(s, "sketch.line", json!({"points": [[60, 40], [45, 30]], "infer": false}))["curves"])[0].clone();
    placing.push(
        run(s, "sketch.constraint.coincident", json!({"a": "l3.start", "b": format!("{line}.end")}))["constraint"].as_str().unwrap().to_string(),
    );
    (group, axis, placing, line)
}

/// The axis ends and the outside line's ends, which an open group holds still.
fn held_still(s: &Session, axis: &str, line: &str) -> Vec<Vec2> {
    [format!("{axis}.start"), format!("{axis}.end"), format!("{line}.start"), format!("{line}.end")].iter().map(|p| at(s, p)).collect()
}

/// #4069 Edit Group Contents: a group opened in place keeps its place while a dimension inside it
/// changes; closing it captures the new shape into the same group, its axis and the outside
/// constraints (onto the axis and onto a member point) unchanged and satisfied, the constraints
/// inside it held again. Trim and Fillet are refused on a closed group and taken on an open one;
/// a curve drawn while it is open joins it, and a member deleted leaves it.
#[test]
fn a_group_is_edited_in_place_and_closes_into_the_same_group() {
    let mut s = new_sketch();
    let (group, axis, placing, line) = placed_plate(&mut s);
    let before = held_still(&s, &axis, &line);
    let placed_dof = run(&mut s, "sketch.solve", json!({}))["dof"].clone();
    let held = sketch(&s).groups[0].held.clone();
    let opened = run(&mut s, "sketch.group.open", json!({"group": group}));
    assert_eq!(ids(&opened["restored"]), held, "{opened}");
    assert!(ids(&opened["dropped"]).is_empty() && opened.get("closed").is_none(), "{opened}");
    assert!(sketch(&s).groups[0].is_open());
    // The dimension of l1 (40) changes while the group is open.
    let param = sketch(&s).constraints.iter().find(|c| c.kind.value() == Some(40.0)).and_then(|c| c.param.clone()).unwrap();
    run(&mut s, "parameters.change", json!({"name": param, "expression": "30 mm"}));
    assert!((at(&s, "l1.start").dist(at(&s, "l1.end")) - 30.0).abs() < 1e-6, "the shape changes");
    assert_eq!(held_still(&s, &axis, &line), before, "nothing outside moves, nor the axis");
    let closed = run(&mut s, "sketch.group.close", json!({}));
    assert_eq!(closed["group"], json!(group), "{closed}");
    assert!(closed.get("removed").is_none() && ids(&closed["added"]).is_empty(), "{closed}");
    let sk = sketch(&s);
    assert_eq!(sk.groups.len(), 1);
    assert!(!sk.groups[0].is_open() && sk.groups[0].axis == axis);
    let mut now = sk.groups[0].held.clone();
    let mut was = held.clone();
    now.sort();
    was.sort();
    assert_eq!(now, was, "the constraints inside are held again");
    assert!(placing.iter().all(|id| sk.constraints.iter().any(|c| c.id == *id) && !sk.is_held(id)), "the outside constraints stay");
    assert!(closed["sketch"]["solved"].as_bool().unwrap(), "{closed}");
    assert_eq!(run(&mut s, "sketch.solve", json!({}))["dof"], placed_dof, "placed as before");
    assert_eq!(held_still(&s, &axis, &line), before);
    assert!((at(&s, "l1.start").dist(at(&s, "l1.end")) - 30.0).abs() < 1e-6, "the new shape is kept");
    assert!(at(&s, format!("{line}.end").as_str()).dist(at(&s, "l3.start")) < 1e-9, "the outside coincident still holds");

    // Trim and Fillet: refused while closed, taken while open; what they make joins the group.
    let why = "open it with Edit Group Contents to change it";
    assert!(refused(&mut s, "sketch.fillet", json!({"a": "l1", "b": "l2", "radius": 2})).contains(why));
    run(&mut s, "sketch.group.open", json!({"group": group}));
    let fillet = run(&mut s, "sketch.fillet", json!({"a": "l1", "b": "l2", "radius": 2}));
    assert!(fillet["sketch"]["solved"].as_bool().unwrap(), "{fillet}");
    let drawn = ids(&run(&mut s, "sketch.line", json!({"points": [[-15, 5], [5, 5]], "infer": false}))["curves"])[0].clone();
    run(&mut s, "sketch.delete", json!({"entities": ["c1"]}));
    let closed = run(&mut s, "sketch.group.close", json!({"group": group}));
    let added = ids(&closed["added"]);
    assert!(added.contains(&drawn) && added.len() >= 2, "the fillet's arc and the line join: {closed}");
    let sk = sketch(&s);
    assert!(added.iter().all(|c| sk.groups[0].curves.contains(c)) && !sk.groups[0].curves.iter().any(|c| c == "c1"));
    assert!(!sk.groups[0].curves.contains(&line));
    assert!(refused(&mut s, "sketch.trim", json!({"curve": drawn, "at": [-12.5, 5]})).contains(why));
    run(&mut s, "sketch.group.open", json!({"group": group}));
    run(&mut s, "sketch.trim", json!({"curve": drawn, "at": [-12.5, 5]}));
    run(&mut s, "sketch.group.close", json!({}));
    assert_eq!(held_still(&s, &axis, &line), before);
}

/// A free group opened and closed keeps the length that sizes it driving; Undo and Redo step
/// over Edit Group Contents, an edit inside and Close Group one at a time; finishing the sketch with a
/// group open closes it with what was drawn; a design saved with a group open opens with it
/// closed, with only the members it lists.
#[test]
fn a_free_group_and_undo_redo_and_leaving_the_sketch_with_a_group_open() {
    let mut s = new_sketch();
    let made = plate_group(&mut s, "free");
    let group = made["group"].as_str().unwrap().to_string();
    let param = run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": 80}))["param"].as_str().unwrap().to_string();
    let size = sketch(&s).constraints.iter().find(|c| c.param.as_deref() == Some(param.as_str())).unwrap().id.clone();
    run(&mut s, "sketch.group.open", json!({"group": group}));
    assert_eq!(sketch(&s).groups[0].open.as_ref().unwrap().driving, vec![size.clone()]);
    let closed = run(&mut s, "sketch.group.close", json!({}));
    assert!(!ids(&closed["held"]).contains(&size), "{closed}");
    assert_eq!(closed["dof"], json!(3), "{closed}");

    // Undo and redo, one step each.
    let shape = |s: &Session| (sketch(s).groups.clone(), sketch(s).curves.len());
    let start = shape(&s);
    run(&mut s, "sketch.group.open", json!({"group": group}));
    let opened = shape(&s);
    run(&mut s, "sketch.delete", json!({"entities": ["c1"]}));
    let deleted = shape(&s);
    run(&mut s, "sketch.group.close", json!({}));
    let end = shape(&s);
    for want in [&deleted, &opened, &start] {
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(&shape(&s), want);
    }
    for want in [&opened, &deleted, &end] {
        run(&mut s, "edit.redo", json!({}));
        assert_eq!(&shape(&s), want);
    }
    assert!(!sketch(&s).groups[0].curves.iter().any(|c| c == "c1"));

    // Saved while open: opened closed, with the members it lists; what was drawn stays plain.
    run(&mut s, "sketch.group.open", json!({"group": group}));
    let drawn = ids(&run(&mut s, "sketch.line", json!({"points": [[20, 10], [25, 12]], "infer": false}))["curves"])[0].clone();
    let saved = s.doc.to_json();
    let reopened = solidcraft_doc::Document::from_json(&saved).unwrap();
    let back = reopened.sketch(s.active_sketch.unwrap()).unwrap();
    assert!(!back.groups[0].is_open() && !back.groups[0].curves.contains(&drawn) && back.curve_index(&drawn).is_some(), "{:?}", back.groups[0]);

    // Finishing the sketch closes the open group, with what was drawn in it.
    let id = s.active_sketch.unwrap();
    run(&mut s, "sketch.finish", json!({}));
    let sk = s.doc.sketch(id).unwrap();
    assert!(!sk.groups[0].is_open() && sk.groups[0].curves.contains(&drawn), "{:?}", sk.groups[0]);
}

/// While a group is open everything outside it stays as it is: a command that would change,
/// consume or move an outside curve, point or constraint, or the group's axis, is refused and
/// says to close the group first; one that only reads outside geometry as a reference is taken.
/// Curves and points made while it is open, a copy of an outside curve included, join it; a
/// curve of a group made while it is open stays that group's and is not reported. A relation
/// between a member and the axis of a closed group is refused.
#[test]
fn an_open_group_keeps_the_outside_still_and_takes_what_is_made_in_it() {
    let mut s = new_sketch();
    let (group, axis, _, line) = placed_plate(&mut s);
    let close_first = "is open for editing its contents: close the group first";
    assert!(refused(&mut s, "sketch.constraint.parallel", json!({"a": "l1", "b": axis})).contains("Edit Group Contents"), "a member and the axis");
    run(&mut s, "sketch.group.open", json!({"group": group}));
    let before = s.doc.to_json();
    let middle = (at(&s, &format!("{line}.start")) + at(&s, &format!("{line}.end"))) * 0.5;
    for (id, p) in [
        ("sketch.break", json!({"curve": line, "points": [[middle.x, middle.y]]})),
        ("sketch.delete", json!({"entities": [line]})),
        ("sketch.move", json!({"entities": [line], "translate": [5, 0]})),
        ("sketch.construction", json!({"curves": [line], "value": true})),
        ("sketch.constraint.horizontal_vertical", json!({"line": line, "mode": "horizontal"})),
        ("sketch.move", json!({"entities": [axis], "translate": [5, 0]})),
        ("sketch.delete", json!({"entities": [axis]})),
        ("sketch.group.make", json!({"curves": [line]})),
    ] {
        let why = refused(&mut s, id, p.clone());
        assert!(why.contains(close_first), "{id} {p}: {why}");
    }
    assert_eq!(s.doc.to_json(), before, "the refusals change nothing");
    // Read as references: a dimension from a member point to an outside point.
    run(&mut s, "sketch.dimension", json!({"entities": ["l1.start", format!("{line}.start")], "driven": true}));
    // Made while open: a copy of the outside line, a lone point, and a group of its own.
    run(&mut s, "sketch.copy", json!({"entities": [line]}));
    let pasted = ids(&run(&mut s, "sketch.paste", json!({"at": [0, -30]}))["curves"]);
    let point = run(&mut s, "sketch.point", json!({"point": [0, -5]}))["point"].as_str().unwrap().to_string();
    let inner = ids(&run(&mut s, "sketch.line", json!({"points": [[-5, -40], [5, -40]], "infer": false}))["curves"]);
    let inner_group = run(&mut s, "sketch.group.make", json!({"curves": inner}));
    let closed = run(&mut s, "sketch.group.close", json!({}));
    let sk = sketch(&s);
    let b = sk.groups.iter().find(|b| b.id == group).unwrap();
    assert!(pasted.iter().all(|c| b.curves.contains(c)), "the pasted copy joins: {closed}");
    assert!(b.loose.contains(&point) && b.points.iter().any(|(p, _)| *p == point), "the lone point joins: {:?}", b.loose);
    assert!(!b.curves.contains(&line) && !b.curves.iter().any(|c| inner.contains(c)), "{:?}", b.curves);
    let reported = closed.get("left_out").map(ids).unwrap_or_default();
    assert!(
        !reported.iter().any(|c| inner.contains(c) || Some(c.as_str()) == inner_group["axis"].as_str()),
        "another group's curves are not left out: {closed}"
    );
    assert!(closed["sketch"]["solved"].as_bool().unwrap(), "{closed}");
}

/// Edit Group Contents on a turned group keeps the directions its lines had: a held Horizontal or
/// Vertical that no longer holds becomes Parallel or Perpendicular to the group's axis and is
/// held again when the group closes; nothing is dropped. Copy and Paste take an open group's
/// curves as a group holding what it will hold.
#[test]
fn a_turned_group_keeps_its_directions_on_the_axis_and_an_open_group_copies() {
    let mut s = new_sketch();
    let made = plate_group(&mut s, "fixed");
    let group = made["group"].as_str().unwrap().to_string();
    let axis = made["axis"].as_str().unwrap().to_string();
    // Turned by a constraint, so its held horizontals and verticals stay as they were.
    let slope = ids(&run(&mut s, "sketch.line", json!({"points": [[-80, -40], [6.6, 10]], "infer": false}))["curves"])[0].clone();
    run(&mut s, "sketch.constraint.fix", json!({"entities": [slope]}));
    run(&mut s, "sketch.constraint.parallel", json!({"a": slope, "b": axis}));
    let directions: Vec<String> = sketch(&s)
        .constraints
        .iter()
        .filter(|c| matches!(c.kind, ConstraintKind::Horizontal { .. } | ConstraintKind::Vertical { .. }) && sketch(&s).is_held(&c.id))
        .map(|c| c.id.clone())
        .collect();
    assert!(!directions.is_empty(), "the rectangle's horizontals and verticals are held");
    let opened = run(&mut s, "sketch.group.open", json!({"group": group}));
    assert!(ids(&opened["dropped"]).is_empty(), "{opened}");
    let sk = sketch(&s);
    let a = sk.curve_index(&axis).unwrap();
    for id in &directions {
        let c = sk.constraints.iter().find(|c| c.id == *id).unwrap();
        assert!(
            matches!(c.kind, ConstraintKind::Parallel { b, .. } | ConstraintKind::Perpendicular { b, .. } if b == a),
            "{id} is on the axis now: {:?}",
            c.kind
        );
    }
    // Copy and Paste of the open group's curves.
    run(&mut s, "sketch.copy", json!({"entities": ["l1", "l2", "l3", "l4", "c1"]}));
    let pasted = run(&mut s, "sketch.paste", json!({"at": [100, 0]}));
    assert_eq!(sketch(&s).groups.len(), 2, "{pasted}");
    run(&mut s, "sketch.group.close", json!({"group": group}));
    let sk = sketch(&s);
    let b = sk.groups.iter().find(|b| b.id == group).unwrap();
    assert!(directions.iter().all(|id| b.held.contains(id)), "held again on closing: {:?}", b.held);
}

/// Finish with AutoConstrain puts the history back that Edit Sketch rolled to its sketch, as Finish Sketch does
/// (#43337): with the sketch changed or not, at the end or where the marker stood before. Undo opens the sketch
/// again as it was, and Redo finishes it again.
#[test]
fn finish_with_auto_constrain_brings_the_later_features_back() {
    // Each body and the x it starts at.
    let bodies = |s: &Session| -> Vec<(String, f64)> {
        s.model.state().bodies.iter().map(|b| (b.name.clone(), b.body.exact_bounds().unwrap().min.x.round())).collect()
    };
    let rows = |want: &[(&str, f64)]| -> Vec<(String, f64)> { want.iter().map(|(name, x)| (name.to_string(), *x)).collect() };
    // The sketch, its disc, `Foot` and `Last`: rolled back before `Last`, the marker is at 3.
    for (marker, change) in [(None, true), (None, false), (Some(3), true)] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Round"}));
        run(&mut s, "sketch.circle.center", json!({"center": [30, 6], "radius": 4, "id": "r"}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Round", "distance": 5, "operation": "new", "body_name": "Disc"}));
        for (name, x) in [("Foot", 100), ("Last", 200)] {
            run(&mut s, "solid.box", json!({"corner": [x, 0, 0], "length": 10, "width": 10, "height": 10, "operation": "new", "body_name": name}));
        }
        if let Some(position) = marker {
            run(&mut s, "timeline.rollback", json!({"position": position}));
        }
        let all = |disc: f64| rows(&[("Disc", disc), ("Foot", 100.0), ("Last", 200.0)][..if marker.is_some() { 2 } else { 3 }]);
        assert_eq!(bodies(&s), all(26.0));

        run(&mut s, "sketch.edit", json!({"sketch": "Round"}));
        let rolled = s.doc.marker;
        assert_eq!((rolled, bodies(&s).len()), (Some(1), 0));
        let disc = if change { 36.0 } else { 26.0 };
        if change {
            run(&mut s, "sketch.move_point", json!({"point": "r.center", "to": [40, 6]}));
        }
        run(&mut s, "sketch.finish_auto_constrain", json!({}));
        let finished = |s: &Session, when: &str| {
            assert_eq!((s.active_sketch, s.doc.marker, s.sketch_restore_marker()), (None, marker, None), "{marker:?}, {change}, {when}");
            assert_eq!(bodies(s), all(disc), "{marker:?}, {change}, {when}");
        };
        finished(&s, "finished");
        run(&mut s, "edit.undo", json!({}));
        assert!(s.active_sketch.is_some() && s.doc.marker == rolled && s.sketch_restore_marker() == Some(marker), "{marker:?}, {change}");
        run(&mut s, "edit.redo", json!({}));
        finished(&s, "redone");
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "sketch.finish", json!({}));
        finished(&s, "undone, then finished");
    }
}

/// Every way of leaving a sketch closes its open group: Finish with AutoConstrain, a redo of a
/// step undone while the sketch was edited after it was finished, and a sheet sketch's Finish.
/// A drawing's sketch saved with a group open opens with it closed.
#[test]
fn every_way_out_of_a_sketch_closes_its_open_group() {
    // Finish with AutoConstrain.
    let mut s = new_sketch();
    let made = plate_group(&mut s, "fixed");
    let id = s.active_sketch.unwrap();
    run(&mut s, "sketch.group.open", json!({"group": made["group"]}));
    run(&mut s, "sketch.finish_auto_constrain", json!({}));
    assert!(s.active_sketch.is_none() && s.doc.sketch(id).unwrap().groups.iter().all(|b| !b.is_open()));

    // A redo after Finish of a step undone while editing (with a later feature, so the edit rolls
    // the timeline back and Finish folds its steps).
    let mut s = new_sketch();
    let made = plate_group(&mut s, "fixed");
    let id = s.active_sketch.unwrap();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XZ"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.edit", json!({"sketch": id}));
    run(&mut s, "sketch.group.open", json!({"group": made["group"]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [5, 5]], "infer": false}));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "sketch.finish", json!({}));
    let redone = s.execute("edit.redo", &json!({})).unwrap();
    assert_eq!(redone["redone"], json!("Line"), "{redone}");
    {
        let sk = s.doc.sketch(id).unwrap();
        let at = |p: &str| sk.point(sk.resolve_point(p).unwrap()).unwrap();
        let line = sk.curves.iter().rev().find(|c| !c.construction).unwrap().id.clone();
        assert!(
            at(&format!("{line}.start")).dist(Vec2::new(0.0, 0.0)) < 1e-9 && at(&format!("{line}.end")).dist(Vec2::new(5.0, 5.0)) < 1e-9,
            "the redo restores the line"
        );
    }
    assert!(s.active_sketch.is_none(), "the redo stays out of the sketch");
    assert!(s.doc.sketch(id).unwrap().groups.iter().all(|b| !b.is_open()), "no group is left open outside its sketch's edit");

    // A sheet sketch.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 5}));
    let drawing = run(&mut s, "drawing.create", json!({"name": "Sheet"}));
    run(&mut s, "drawing.sketch.create", json!({"owner": drawing["sheets"][0]["id"]}));
    let lines = ids(&run(&mut s, "sketch.line", json!({"points": [[10, 10], [70, 10], [70, 40]], "infer": false}))["curves"]);
    let group = run(&mut s, "sketch.group.make", json!({"curves": lines}))["group"].as_str().unwrap().to_string();
    run(&mut s, "sketch.group.open", json!({"group": group}));
    let open_in = |doc: &solidcraft_doc::Document| doc.drawings.iter().flat_map(|d| d.sketches.iter()).any(|r| r.sketch.open_group_now().is_some());
    assert!(open_in(&s.doc), "the sheet sketch's group is open");
    let reopened = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    assert!(!open_in(&reopened), "a drawing's sketch saved with a group open opens with it closed");
    run(&mut s, "sketch.finish", json!({}));
    assert!(!open_in(&s.doc), "finishing the sheet sketch closes its group");
}

/// Edit Group Contents and Close Group refuse what they cannot take, without changing anything.
#[test]
fn edit_contents_and_close_group_refuse_bad_parameters() {
    let mut s = new_sketch();
    let made = plate_group(&mut s, "fixed");
    let group = made["group"].as_str().unwrap();
    let before = s.doc.to_json();
    for (id, p) in [
        ("sketch.group.open", json!({})),
        ("sketch.group.open", json!({"group": 5})),
        ("sketch.group.open", json!({"group": "nope"})),
        ("sketch.group.open", json!({"group": "l1"})),
        ("sketch.group.close", json!({})),
        ("sketch.group.close", json!({"group": 3})),
        ("sketch.group.close", json!({"group": "nope"})),
        ("sketch.group.close", json!({"group": group})),
    ] {
        refused(&mut s, id, p);
    }
    assert_eq!(s.doc.to_json(), before, "refusals change nothing");
    run(&mut s, "sketch.group.open", json!({"group": group}));
    assert!(refused(&mut s, "sketch.group.properties", json!({"group": group, "name": "X"})).contains("close it first"));
    let again = run(&mut s, "sketch.group.open", json!({"group": group}));
    assert!(again.get("closed").is_none(), "opening the open group again changes nothing: {again}");
}

/// Move, Transform and Scale take the whole group when any member is picked; Scale resizes a
/// rigid group, which keeps its new size.
#[test]
fn a_group_moves_turns_and_scales_as_one() {
    let mut s = new_sketch();
    plate_group(&mut s, "fixed");
    let before = [at(&s, "l1.start"), at(&s, "l3.start"), at(&s, "c1.center")];
    let moved = run(&mut s, "sketch.move", json!({"entities": ["l1"], "translate": [10, 5]}));
    assert!(moved["sketch"]["solved"].as_bool().unwrap(), "{moved}");
    for (p, was) in ["l1.start", "l3.start", "c1.center"].into_iter().zip(before) {
        assert!(at(&s, p).dist(was + Vec2::new(10.0, 5.0)) < 1e-6, "{p}");
    }
    run(&mut s, "sketch.transform", json!({"entities": ["c1"], "angle": 90, "center": [0, 0]}));
    assert!(at(&s, "l1.start").dist(Vec2::new(-10.0, 20.0)) < 1e-6, "{:?}", at(&s, "l1.start"));
    let scaled = run(&mut s, "sketch.scale", json!({"entities": ["l2"], "base": [0, 0], "factor": 2}));
    assert!(scaled["sketch"]["solved"].as_bool().unwrap(), "{scaled}");
    assert_eq!(scaled["sketch"]["dof"], json!(3), "{scaled}");
    assert!((at(&s, "l1.start").dist(at(&s, "l1.end")) - 80.0).abs() < 1e-6);
    let sk = sketch(&s);
    assert!((sk.groups[0].length - 40.0).abs() < 1e-9, "the rigid group's length doubled: {}", sk.groups[0].length);
    let r = sk.radius(sk.curve_index("c1").unwrap()).unwrap();
    assert!((r - 10.0).abs() < 1e-6, "{r}");
    let spans = |s: &Session| at(s, "l1.start").dist(at(s, "l3.start"));
    let diagonal = spans(&s);
    let turned = run(&mut s, "sketch.move", json!({"entities": ["l4"], "angle": 30, "center": [0, 0]}));
    assert_eq!(turned["sketch"]["dof"], json!(3), "{turned}");
    assert!((spans(&s) - diagonal).abs() < 1e-6);
    let state = s.model.state();
    let report = &state.sketch(s.active_sketch.unwrap()).unwrap().report;
    assert!(report.redundant.is_empty(), "the relations put in place of the held ones are held too: {report:?}");
}

/// Copying a whole group pastes an independent group; copying part of one pastes plain geometry.
/// Move with copy makes a group of a whole group's copies too.
#[test]
fn a_whole_group_copies_as_a_group_and_a_part_as_plain_geometry() {
    let mut s = new_sketch();
    plate_group(&mut s, "free");
    run(&mut s, "sketch.copy", json!({"entities": ["l1", "l2", "l3", "l4", "c1"]}));
    let pasted = run(&mut s, "sketch.paste", json!({"at": [100, 0]}));
    let sk = sketch(&s);
    assert_eq!(sk.groups.len(), 2, "{pasted}");
    assert_eq!(sk.groups[1].scale, solidcraft_sketch::GroupScale::Free);
    assert_eq!(sk.groups[1].name.as_deref(), Some("Plate"));
    assert_eq!(sk.groups[1].curves.len(), 5);
    assert!(pasted["sketch"]["solved"].as_bool().unwrap(), "{pasted}");
    run(&mut s, "sketch.copy", json!({"entities": ["l1", "l2"]}));
    run(&mut s, "sketch.paste", json!({"at": [0, 100]}));
    assert_eq!(sketch(&s).groups.len(), 2, "a part of a group pastes as plain geometry");
    run(&mut s, "sketch.move", json!({"entities": ["l1", "l2", "l3", "l4", "c1"], "translate": [0, -60], "copy": true}));
    assert_eq!(sketch(&s).groups.len(), 3, "a copy of a whole group is a group");
}

/// AutoConstrain adds nothing among a group's members: that would only lock its pose.
#[test]
fn auto_constrain_leaves_a_groups_insides_alone() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [30, 0], [30, 10]], "infer": false}));
    run(&mut s, "sketch.group.make", json!({"curves": ["l1", "l2"]}));
    let out = run(&mut s, "sketch.auto_constrain", json!({}));
    let sk = sketch(&s);
    let insides = sk.group_members_now(true);
    let added = out["added"].as_array().unwrap_or_else(|| panic!("AutoConstrain names what it added: {out}"));
    assert!(!added.is_empty(), "it adds something outside the group: {out}");
    for id in ids(&out["added"]) {
        let c = sk.constraints.iter().find(|c| c.id == id).unwrap();
        assert!(!insides.hold(&c.kind), "{id}: {:?}, nothing among the members or on the axis", c.kind);
    }
}

/// Groups are saved with the design and read back as they were.
#[test]
fn a_group_survives_save_and_open() {
    let mut s = new_sketch();
    plate_group(&mut s, "free");
    let saved = s.doc.to_json();
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap());
    reopened.refresh();
    let id = s.active_sketch.unwrap();
    let state = reopened.model.state();
    let back = state.sketch(id).unwrap();
    assert_eq!(back.sketch.groups, sketch(&s).groups);
    assert_eq!(back.report.dof, 4);
}

/// Whether a closed group shows the constraints it holds: off on a new group and not saved
/// then, set by Group Properties alone (on an open group too) or with Make Group, saved and read back,
/// undone and redone, kept by a paste, and refused when it is not true or false.
#[test]
fn a_groups_show_constraints_choice_is_saved_undone_and_copied() {
    let mut s = new_sketch();
    let made = plate_group(&mut s, "fixed");
    let group = made["group"].as_str().unwrap().to_string();
    let shows = |s: &Session| sketch(s).groups.iter().find(|b| b.id == group).map(|b| b.show_held);
    assert_eq!(shows(&s), Some(false), "hidden by default");
    assert!(!s.doc.to_json().contains("show_held"), "the default is not saved");
    let before = s.doc.to_json();
    let undo = s.undo.len();
    let shown = run(&mut s, "sketch.group.properties", json!({"group": group, "show_constraints": true}));
    assert_eq!(shown["held"], made["held"], "showing them changes nothing else: {shown}");
    assert_eq!(s.undo.len(), undo + 1, "one undo step");
    assert_eq!(shows(&s), Some(true));
    let after = s.doc.to_json();
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&after).unwrap());
    reopened.refresh();
    let state = reopened.model.state();
    assert_eq!(state.sketch(s.active_sketch.unwrap()).unwrap().sketch.groups, sketch(&s).groups, "saved and read back");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc.to_json(), after);
    for bad in [json!(1), json!("yes"), json!([true])] {
        assert!(refused(&mut s, "sketch.group.properties", json!({"group": group, "show_constraints": bad})).contains("true or false"));
        assert!(refused(&mut s, "sketch.group.make", json!({"curves": ["l1"], "show_constraints": bad})).contains("true or false"));
    }
    assert_eq!(s.doc.to_json(), after, "refusals change nothing");
    run(&mut s, "sketch.copy", json!({"entities": ["l1", "l2", "l3", "l4", "c1"]}));
    run(&mut s, "sketch.paste", json!({"at": [100, 0]}));
    assert!(sketch(&s).groups.get(1).is_some_and(|b| b.show_held), "a pasted group keeps the choice");
    run(&mut s, "sketch.group.open", json!({"group": group}));
    run(&mut s, "sketch.group.properties", json!({"group": group, "show_constraints": false}));
    assert_eq!(shows(&s), Some(false), "an open group takes the choice");
    assert!(sketch(&s).groups.iter().any(|b| b.id == group && b.is_open()), "and stays open");
    run(&mut s, "sketch.group.close", json!({}));
    assert_eq!(shows(&s), Some(false), "closing keeps it");
    run(&mut s, "sketch.line", json!({"points": [[0, 60], [20, 60]], "ids": ["q"]}));
    run(&mut s, "sketch.line", json!({"points": [[20, 60], [20, 70]], "ids": ["r"]}));
    let other = run(&mut s, "sketch.group.make", json!({"curves": ["q", "r"], "show_constraints": true}));
    assert!(sketch(&s).groups.iter().any(|b| b.id == other["group"] && b.show_held), "Make Group takes it: {other}");
}

/// A group of 300 points (150 separate lines) is made, placed and solved through the commands.
#[test]
fn a_group_of_three_hundred_points_is_made_and_placed() {
    let mut s = new_sketch();
    let id = s.active_sketch.unwrap();
    let mut doc = (*s.doc).clone();
    let sk = doc.sketch_mut(id).unwrap();
    let mut curves = Vec::new();
    for i in 0..150 {
        let x = i as f64 * 3.0;
        let l = sk.add_line(Vec2::new(x, 0.0), Vec2::new(x + 2.0, 1.0 + (i % 7) as f64), None, None, None).unwrap();
        curves.push(sk.curves[l].id.clone());
    }
    *s.doc_mut() = doc;
    s.refresh();
    let made = run(&mut s, "sketch.group.make", json!({"curves": curves}));
    assert_eq!(made["dof"], json!(3), "{made}");
    let placed = run(&mut s, "sketch.constraint.coincident", json!({"a": made["origin"], "b": "origin"}));
    assert_eq!(placed["sketch"]["dof"], json!(1), "{placed}");
}

/// Fillet and Chamfer at a point held coincident with a group member's end would weld the member
/// in and cut it back: refused, as on the member itself.
#[test]
fn a_corner_welded_to_a_group_member_is_refused() {
    let mut s = new_sketch();
    plate_group(&mut s, "fixed");
    let line = run(&mut s, "sketch.line", json!({"points": [[-10, -20], [10, 5]], "infer": false}));
    let end = format!("{}.end", ids(&line["curves"])[0]);
    for (cmd, p) in [("sketch.fillet", json!({"point": end, "radius": 1})), ("sketch.chamfer.equal_distance", json!({"point": end, "distance": 1}))] {
        let why = refused(&mut s, cmd, p);
        assert!(why.contains("is part of group Plate"), "{cmd}: {why}");
    }
}

/// Ungroup leaves a solved sketch: a resized free group's parameter-driven dimensions, and a
/// turned rigid group's horizontals and verticals, no longer hold and are dropped (and reported);
/// what still holds drives again.
#[test]
fn ungroup_drops_held_constraints_that_no_longer_hold() {
    let mut s = new_sketch();
    let made = plate_group(&mut s, "free");
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": 80}));
    let ungrouped = run(&mut s, "sketch.group.ungroup", json!({"group": made["group"]}));
    assert_eq!(ungrouped["sketch"]["solved"], json!(true), "{ungrouped}");
    assert_eq!(ids(&ungrouped["dropped"]).len(), 2, "the two old dimensions: {ungrouped}");
    assert!((at(&s, "l2.start").dist(at(&s, "l2.end")) - 40.0).abs() < 1e-6);

    let mut s = new_sketch();
    let made = plate_group(&mut s, "fixed");
    let slope = run(&mut s, "sketch.line", json!({"points": [[-50, 0], [-32.679, 10]], "infer": false}));
    let slope = ids(&slope["curves"])[0].clone();
    run(&mut s, "sketch.constraint.fix", json!({"entity": slope}));
    run(&mut s, "sketch.constraint.parallel", json!({"a": "l1", "b": slope}));
    let ungrouped = run(&mut s, "sketch.group.ungroup", json!({"group": made["group"]}));
    assert_eq!(ungrouped["sketch"]["solved"], json!(true), "{ungrouped}");
    let sk = sketch(&s);
    for id in ids(&ungrouped["dropped"]) {
        assert!(sk.constraints.iter().all(|c| c.id != id), "{id} is gone");
    }
    assert!(!ids(&ungrouped["dropped"]).is_empty() && !ids(&ungrouped["restored"]).is_empty(), "{ungrouped}");
}

/// A group member spline keeps its points and handles until the group is ungrouped; a held
/// dimension, and the parameter that drives only it, cannot be changed while it is held.
#[test]
fn group_members_and_held_dimensions_refuse_changes_that_would_do_nothing_or_break_them() {
    let mut s = new_sketch();
    let spline = run(&mut s, "sketch.spline.fit_point", json!({"points": [[0, 0], [10, 5], [20, 0]]}));
    let curve = ids(&spline["curves"])[0].clone();
    let made = run(&mut s, "sketch.group.make", json!({"curves": [curve]}));
    assert_eq!(made["dof"], json!(3), "{made}");
    for (cmd, p) in [
        ("sketch.spline.insert_point", json!({"curve": curve, "at": [5, 3]})),
        ("sketch.spline.insert_point", json!({"curve": curve, "at": [25, 0], "end": "end"})),
        ("sketch.spline.remove_point", json!({"curve": curve, "point": format!("{curve}.end")})),
        ("sketch.spline.handles", json!({"curve": curve})),
        ("sketch.spline.reset_handles", json!({"curve": curve})),
    ] {
        assert!(refused(&mut s, cmd, p.clone()).contains("is part of group"), "{cmd} {p}");
    }

    let mut s = new_sketch();
    let made = plate_group(&mut s, "fixed");
    let held = ids(&made["held"]);
    let sk = sketch(&s);
    let dimension = sk.constraints.iter().find(|c| held.contains(&c.id) && c.param.is_some()).unwrap().clone();
    let why = refused(&mut s, "sketch.toggle_driven", json!({"constraint": dimension.id}));
    assert!(why.contains("held by group Plate"), "{why}");
    let why = refused(&mut s, "parameters.change", json!({"name": dimension.param, "expression": "45 mm"}));
    assert!(why.contains("open the group with Edit Group Contents"), "{why}");
}

/// A pasted copy of a whole sized free group keeps the size: the length that drove in the source
/// drives in the copy, so the copy has three freedoms, not four.
#[test]
fn a_pasted_sized_free_group_keeps_its_size() {
    let mut s = new_sketch();
    plate_group(&mut s, "free");
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": 80}));
    let before = sketch(&s).groups[0].held.len();
    run(&mut s, "sketch.copy", json!({"entities": ["l1", "l2", "l3", "l4", "c1"]}));
    let pasted = run(&mut s, "sketch.paste", json!({"at": [300, 0]}));
    assert_eq!(pasted["sketch"]["dof"], json!(6), "two placed-free groups of three freedoms each: {pasted}");
    assert_eq!(sketch(&s).groups[1].held.len(), before);
}

/// Move with copy follows the clipboard: a whole group makes a new group with an axis of its own,
/// part of one makes plain geometry.
#[test]
fn move_copy_of_a_group_follows_the_clipboard_rule() {
    let mut s = new_sketch();
    plate_group(&mut s, "fixed");
    let axis = sketch(&s).groups[0].axis.clone();
    let curves = sketch(&s).curves.len();
    run(&mut s, "sketch.move", json!({"entities": ["l1", "l2", "l3", "l4", "c1", axis], "translate": [0, 60], "copy": true}));
    let sk = sketch(&s);
    assert_eq!(sk.groups.len(), 2);
    assert_eq!(sk.curves.len(), curves * 2, "five copies and one new axis, no stray copy of the old axis");
    run(&mut s, "sketch.move", json!({"entities": ["l1"], "translate": [0, -60], "copy": true}));
    let sk = sketch(&s);
    assert_eq!(sk.groups.len(), 2, "part of a group copies as plain geometry");
    assert_eq!(sk.curves.len(), curves * 2 + 1);
}

/// A group's points are never merged into another point: a line drawn from a group corner, and
/// a Coincident from a group corner, each tie on with a constraint and the group keeps its points.
#[test]
fn a_group_point_is_tied_with_a_coincident_not_merged() {
    let mut s = new_sketch();
    plate_group(&mut s, "fixed");
    let corner = at(&s, "l1.start");
    let drawn = run(&mut s, "sketch.line", json!({"points": [[corner.x, corner.y], [0, -20]]}));
    assert_eq!(ids(&drawn["constraints"]).len(), 1, "{drawn}");
    let line = ids(&run(&mut s, "sketch.line", json!({"points": [[70, 40], [60, 30]], "infer": false}))["curves"])[0].clone();
    let tied = run(&mut s, "sketch.constraint.coincident", json!({"a": "l3.start", "b": format!("{line}.end")}));
    assert!(tied["constraint"].is_string(), "{tied}");
    let sk = sketch(&s);
    assert!(sk.groups[0].points.iter().all(|(id, _)| sk.resolve_point(id).is_some()), "every group point is still there");
    sk.validate_groups().unwrap();
}

/// Edit Group Contents opens a group only in the sketch being edited.
#[test]
fn edit_contents_refuses_a_sketch_not_being_edited() {
    let mut s = new_sketch();
    let made = plate_group(&mut s, "fixed");
    let id = s.active_sketch.unwrap();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XZ"}));
    let why = refused(&mut s, "sketch.group.open", json!({"sketch": id, "group": made["group"]}));
    assert!(why.contains("sketch being edited"), "{why}");
    assert!(s.doc.sketch(id).unwrap().groups.iter().all(|b| !b.is_open()));
}

/// A dimension wholly inside a closed group is refused, or with `if_redundant: "driven"` placed
/// as a reference dimension that measures the group.
#[test]
fn a_dimension_inside_a_closed_group_can_measure_it() {
    let mut s = new_sketch();
    plate_group(&mut s, "fixed");
    assert!(s.execute("sketch.dimension", &json!({"entities": ["l3"]})).is_err());
    let driven = |s: &Session| sketch(s).constraints.iter().filter(|c| c.driven).count();
    let before = driven(&s);
    run(&mut s, "sketch.dimension", json!({"entities": ["l3"], "if_redundant": "driven"}));
    assert_eq!(driven(&s), before + 1, "a reference dimension on the group's top edge");
}

/// Rounding a corner refuses a group's curve only when the curve meets that corner, not when it
/// meets the far end of one of the corner's lines.
#[test]
fn a_fillet_away_from_a_group_is_not_refused() {
    let mut s = new_sketch();
    plate_group(&mut s, "fixed");
    let corner = at(&s, "l1.start");
    let lines = ids(&run(&mut s, "sketch.line", json!({"points": [[corner.x, corner.y], [-20, 5], [-20, 30]], "infer": false}))["curves"]);
    run(&mut s, "sketch.fillet", json!({"a": lines[0], "b": lines[1], "radius": 2}));
    assert_eq!(sketch(&s).groups[0].curves.len(), 5, "the group is as it was");
    let why = refused(&mut s, "sketch.fillet", json!({"a": "l1", "b": "l4", "radius": 2}));
    assert!(why.contains("part of group Plate"), "{why}");
}

/// Make Group from the selection takes curves of the sketch being edited only.
#[test]
fn make_group_from_the_selection_ignores_another_sketchs_curves() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "infer": false}));
    let id = s.active_sketch.unwrap();
    let make = crate::find_command("sketch.group.make").unwrap();
    s.selection = vec![crate::Sel::SketchCurve { id: "l1".into(), sketch: Some(id) }];
    assert!(make.for_selection(&s).is_some());
    s.selection = vec![crate::Sel::SketchCurve { id: "l1".into(), sketch: Some(id + 1000) }];
    assert!(make.for_selection(&s).is_none(), "l1 of another sketch is not this sketch's l1");
}

/// Detach Point follows a Symmetry to the mirrored curve, and refuses when that curve is a
/// closed group's.
#[test]
fn detach_point_refuses_a_mirrored_curve_in_a_closed_group() {
    let mut s = new_sketch();
    let member = ids(&run(&mut s, "sketch.line", json!({"points": [[10, 0], [20, 5]], "infer": false}))["curves"])[0].clone();
    let x = ids(&run(&mut s, "sketch.line", json!({"points": [[-10, 0], [-20, 5]], "infer": false}))["curves"])[0].clone();
    run(&mut s, "sketch.line", json!({"points": [[-10, 0], [-10, 10]], "infer": false}));
    run(&mut s, "sketch.line", json!({"points": [[10, 0], [10, 10]], "infer": false}));
    run(&mut s, "sketch.constraint.symmetry", json!({"a": format!("{x}.start"), "b": format!("{member}.start"), "line": "y"}));
    run(&mut s, "sketch.group.make", json!({"curves": [member]}));
    let why = refused(&mut s, "sketch.detach_point", json!({"curve": x, "point": format!("{x}.start"), "distance": 2}));
    assert!(why.contains("part of group"), "{why}");
}

/// A constraint that would shrink a free group's axis to a point, collapsing the group onto its
/// origin, is refused.
#[test]
fn a_free_groups_axis_cannot_shrink_to_a_point() {
    let mut s = new_sketch();
    let made = plate_group(&mut s, "free");
    let axis = made["axis"].as_str().unwrap().to_string();
    for p in [json!({"a": format!("{axis}.start"), "b": format!("{axis}.end")}), json!({"a": format!("{axis}.end"), "b": made["origin"]})] {
        let why = refused(&mut s, "sketch.constraint.coincident", p.clone());
        assert!(why.contains("shrink to a point"), "{p}: {why}");
    }
    // Both axis ends onto one outside point, one at a time.
    let point = run(&mut s, "sketch.point", json!({"point": [-30, -30]}))["created"]["points"][0].clone();
    run(&mut s, "sketch.constraint.coincident", json!({"a": made["origin"], "b": point}));
    let why = refused(&mut s, "sketch.constraint.coincident", json!({"a": format!("{axis}.end"), "b": point}));
    assert!(why.contains("group Plate"), "{why}");
    let why = refused(&mut s, "sketch.dimension", json!({"entities": [axis], "value": 0}));
    assert!(why.contains("group Plate"), "{why}");
    let sk = sketch(&s);
    assert!(sk.groups[0].points.iter().all(|(id, _)| sk.resolve_point(id).is_some()));
}

/// Delete Group on an open group closes it first: the curves drawn in it go with it, in one
/// undo step.
#[test]
fn deleting_an_open_group_takes_what_was_drawn_in_it() {
    let mut s = new_sketch();
    let made = plate_group(&mut s, "fixed");
    let axis = made["axis"].as_str().unwrap().to_string();
    run(&mut s, "sketch.group.open", json!({"group": made["group"]}));
    let drawn = ids(&run(&mut s, "sketch.line", json!({"points": [[20, 10], [40, 20]], "infer": false}))["curves"])[0].clone();
    run(&mut s, "sketch.delete", json!({"entities": ["l1", "l2", "l3", "l4", "c1"]}));
    let sk = sketch(&s);
    assert!(sk.groups.is_empty(), "{:?}", sk.groups);
    assert!(sk.curve_index(&drawn).is_none() && sk.curve_index(&axis).is_none(), "{:?}", sk.curves.iter().map(|c| &c.id).collect::<Vec<_>>());
    run(&mut s, "edit.undo", json!({}));
    let sk = sketch(&s);
    assert!(sk.groups.len() == 1 && sk.groups[0].is_open() && sk.curve_index(&drawn).is_some(), "one undo brings it all back, still open");
}

/// Detach Point and Unlink From Group change one curve, so a closed group's member refuses them.
#[test]
fn detach_and_unlink_refuse_a_closed_groups_member() {
    let mut s = new_sketch();
    plate_group(&mut s, "fixed");
    let why = refused(&mut s, "sketch.detach_point", json!({"curve": "l1", "point": "l1.start"}));
    assert!(why.contains("part of group Plate"), "{why}");
    let why = refused(&mut s, "sketch.unlink_curve_group", json!({"curve": "l1", "kind": "equal"}));
    assert!(why.contains("part of group Plate"), "{why}");
}

/// Sketch groups can contain text (#34470): text-only and mixed groups move, rotate, drag, scale,
/// copy/paste, undo/redo, and save/reopen as one unit while keeping the text editable.
#[test]
fn a_sketch_group_can_contain_text_and_move_turn_scale_and_drag_as_one() {
    let mut s = new_sketch();
    let txt = run(&mut s, "sketch.text", json!({"at": [0, 0], "text": "AB", "height": 10}));
    let text_curves = ids(&txt["curves"]);
    assert!(text_curves.len() > 2);

    // Exact #34470 repro: pass only two curves of the text; the whole text link joins.
    let made = run(&mut s, "sketch.group.make", json!({"curves": [&text_curves[0], &text_curves[1]], "name": "Label"}));
    assert_eq!(sketch(&s).groups[0].curves.len(), text_curves.len(), "{made}");
    assert_eq!(sketch(&s).groups[0].texts.len(), 1);

    // Move and rotate as a unit.
    let moved = run(&mut s, "sketch.move", json!({"entities": [&text_curves[0]], "translate": [20, 10], "angle": 30}));
    assert!(moved["sketch"]["solved"].as_bool().unwrap(), "{moved}");
    {
        let sk = sketch(&s);
        let solidcraft_sketch::LinkSource::Text { at, height, angle, .. } = &sk.links[0].source else { panic!("text link") };
        assert!(at.dist(Vec2::new(20.0, 10.0)) < 1e-4, "moved text anchor: {at:?}");
        assert!((height - 10.0).abs() < 1e-6, "fixed group keeps height: {height}");
        assert!((angle.to_degrees() - 30.0).abs() < 1e-4, "turned 30 deg: {}", angle.to_degrees());
    }

    // Dragging a text curve inside a closed group moves the whole group through the solver.
    let before = at(&s, &format!("{}.start", text_curves[0]));
    run(&mut s, "sketch.drag", json!({"entity": text_curves[0], "from": [before.x, before.y], "to": [before.x + 5.0, before.y - 3.0]}));
    let after = at(&s, &format!("{}.start", text_curves[0]));
    assert!(after.dist(before + Vec2::new(5.0, -3.0)) < 1e-2, "drag moved closed text group: {before:?} -> {after:?}");

    // Mixed group (rectangle + text, free scale): transform/scale resize text height with geometry,
    // copy/paste and move-copy preserve independent groups with editable text, and save/reopen holds.
    let mut s = new_sketch();
    let rect = ids(&run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-4, -4], "p1": [26, 14]}))["curves"]);
    let txt = run(&mut s, "sketch.text", json!({"at": [0, 0], "text": "AB", "height": 10}));
    let t_curves = ids(&txt["curves"]);
    let mut members = rect.clone();
    members.push(t_curves[0].clone());
    run(&mut s, "sketch.group.make", json!({"curves": members, "scale": "free", "name": "Badge"}));

    let scaled = run(&mut s, "sketch.transform", json!({"entities": [&rect[0]], "factor": 1.5, "center": [0, 0]}));
    assert!(scaled["sketch"]["solved"].as_bool().unwrap(), "{scaled}");
    let solidcraft_sketch::LinkSource::Text { height, .. } = &sketch(&s).links[0].source else { panic!("text link") };
    assert!((height - 15.0).abs() < 1e-4, "transform scaled text height: {height}");

    let stretched = refused(&mut s, "sketch.transform", json!({"entities": [&rect[0]], "scale_x": 2.0, "scale_y": 1.0}));
    assert!(stretched.contains("evenly"), "{stretched}");

    let rescaled = run(&mut s, "sketch.scale", json!({"entities": [&t_curves[0]], "base": [0, 0], "factor": 2.0}));
    assert!(rescaled["sketch"]["solved"].as_bool().unwrap(), "{rescaled}");
    let solidcraft_sketch::LinkSource::Text { height, .. } = &sketch(&s).links[0].source else { panic!("text link") };
    assert!((height - 30.0).abs() < 1e-4, "scale doubled text height: {height}");

    // Copy/paste whole group with text.
    let all_members = sketch(&s).groups[0].curves.clone();
    run(&mut s, "sketch.copy", json!({"entities": all_members}));
    let pasted = run(&mut s, "sketch.paste", json!({"at": [100, 0]}));
    assert!(pasted["sketch"]["solved"].as_bool().unwrap(), "{pasted}");
    assert_eq!(sketch(&s).groups.len(), 2, "pasted whole text group stays a group");
    assert_eq!(sketch(&s).links.len(), 2, "pasted group owns an independent text link");
    assert_eq!(sketch(&s).groups[1].texts.len(), 1);

    // Move with copy on whole group.
    run(&mut s, "sketch.move", json!({"entities": all_members, "translate": [0, -80], "copy": true}));
    assert_eq!(sketch(&s).groups.len(), 3, "move-copy of whole text group makes a group");
    assert_eq!(sketch(&s).links.len(), 3);

    // Save/open round-trip and undo/redo.
    let saved = s.doc.to_json();
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap());
    reopened.refresh();
    let sid = s.active_sketch.unwrap();
    let state = reopened.model.state();
    let back = state.sketch(sid).unwrap();
    assert_eq!(back.sketch.groups, sketch(&s).groups);
    assert!(back.sketch.validate_groups().is_ok());

    run(&mut s, "edit.undo", json!({}));
    assert_eq!(sketch(&s).groups.len(), 2);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(sketch(&s).groups.len(), 3);
}

/// Direct text edits and Explode Text are refused while a group is closed (and outside an open
/// group), allowed inside Edit Group Contents, and parametric text words update in place at the
/// closed group's moved pose.
#[test]
fn grouped_text_refuses_direct_edits_while_closed_and_allows_them_when_open() {
    let mut s = new_sketch();
    run(&mut s, "parameters.add", json!({"name": "tag", "unit": "text", "expression": "AB"}));
    let txt = run(&mut s, "sketch.text", json!({"at": [0, 0], "text_expression": "tag", "height": 10}));
    let link = txt["link"].as_str().unwrap().to_string();
    let curve = ids(&txt["curves"])[0].clone();
    let outside = run(&mut s, "sketch.text", json!({"at": [60, 0], "text": "OUT", "height": 10}));
    let outside_link = outside["link"].as_str().unwrap().to_string();

    let made = run(&mut s, "sketch.group.make", json!({"curves": [&curve], "name": "Stamp"}));
    let group = made["group"].as_str().unwrap().to_string();

    // Closed group refuses direct edit_text and break_link.
    let why = refused(&mut s, "sketch.edit_text", json!({"link": &link, "text": "NO"}));
    assert!(why.contains("Edit Group Contents"), "{why}");
    let why = refused(&mut s, "sketch.break_link", json!({"link": &link}));
    assert!(why.contains("Edit Group Contents"), "{why}");

    // Move closed group, then update the parameter driving its text words: outlines rebuild at the
    // moved pose and stay tracked in the closed group.
    run(&mut s, "sketch.move", json!({"entities": [&curve], "translate": [25, 15], "angle": 45}));
    run(&mut s, "parameters.change", json!({"name": "tag", "expression": "XY"}));
    {
        let sk = sketch(&s);
        let solidcraft_sketch::LinkSource::Text { text, at, angle, .. } = &sk.link(&link).unwrap().source else { panic!("text") };
        assert_eq!(text, "XY");
        assert!(at.dist(Vec2::new(25.0, 15.0)) < 1e-4, "parametric update kept moved anchor: {at:?}");
        assert!((angle.to_degrees() - 45.0).abs() < 1e-4, "parametric update kept angle: {}", angle.to_degrees());
        assert!(sk.validate_groups().is_ok());
    }

    // Open group: editing the group's text succeeds, editing outside text is refused, and closing
    // recaptures the edited text so subsequent moves carry it cleanly.
    run(&mut s, "sketch.group.open", json!({"group": &group}));
    let why = refused(&mut s, "sketch.edit_text", json!({"link": &outside_link, "text": "NO"}));
    assert!(why.contains("outside"), "{why}");
    let why = refused(&mut s, "sketch.break_link", json!({"link": &outside_link}));
    assert!(why.contains("outside"), "{why}");
    run(&mut s, "sketch.edit_text", json!({"link": &link, "text": "OK"}));
    run(&mut s, "sketch.group.close", json!({}));
    assert_eq!(sketch(&s).groups[0].texts.len(), 1);
    let any_curve = sketch(&s).groups[0].curves[0].clone();
    let moved = run(&mut s, "sketch.move", json!({"entities": [&any_curve], "translate": [10, 0]}));
    assert!(moved["sketch"]["solved"].as_bool().unwrap(), "{moved}");
    let sk = sketch(&s);
    let solidcraft_sketch::LinkSource::Text { text, at, .. } = &sk.link(&link).unwrap().source else { panic!("text") };
    assert_eq!(text, "OK");
    assert!(at.dist(Vec2::new(35.0, 15.0)) < 1e-4, "closed edited text moved cleanly: {at:?}");
}

/// Text on a circle in a closed sketch group turns with its group across every turn, copy/paste,
/// save/reopen, free-scale transform, and Edit Group Contents, while ungrouped text on the same
/// circle stays at the top and Ungroup returns grouped text to the top (#36957).
#[test]
fn grouped_text_on_a_closed_curve_turns_with_its_group_and_returns_to_top_on_ungroup() {
    let text_points = |s: &Session, link: &str| -> Vec<Vec2> {
        let sk = sketch(s);
        sk.link_points(link).into_iter().filter_map(|i| sk.point(i)).collect()
    };
    let text_mid_angle_deg = |pts: &[Vec2], center: Vec2| -> f64 {
        let sum = pts.iter().fold(Vec2::ZERO, |acc, p| acc + (*p - center));
        let mean = sum / (pts.len().max(1) as f64);
        mean.y.det_atan2(mean.x).to_degrees().rem_euclid(360.0)
    };
    let rotate_pt = |p: Vec2, center: Vec2, deg: f64| -> Vec2 { center + cad_geom::rigid::Rigid2::turn(deg.to_radians()).vector(p - center) };
    let max_rot_err = |got: &[Vec2], base: &[Vec2], center: Vec2, deg: f64| -> f64 {
        assert!(!base.is_empty());
        assert_eq!(got.len(), base.len());
        got.iter().zip(base).map(|(p, p0)| p.dist(rotate_pt(*p0, center, deg))).fold(0.0_f64, f64::max)
    };

    // Exact #36957 reproduction: circle r=20 at origin, radius line along +X, "AB" on c1.
    let mut s = new_sketch();
    let c1 = ids(&run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 20}))["curves"])[0].clone();
    let l1 = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]]}))["curves"])[0].clone();
    let txt = run(&mut s, "sketch.text", json!({"at": [0, 0], "text": "AB", "height": 5, "path": &c1}));
    let link = txt["link"].as_str().unwrap().to_string();
    let first_text_curve = ids(&txt["curves"])[0].clone();

    // Ungrouped text on the same circle must stay at the top when the group turns.
    let free_txt = run(&mut s, "sketch.text", json!({"at": [0, 0], "text": "AB", "height": 5, "path": &c1}));
    let free_link = free_txt["link"].as_str().unwrap().to_string();

    let made = run(&mut s, "sketch.group.make", json!({"curves": [&c1, &l1, &first_text_curve], "name": "Dial"}));
    let group = made["group"].as_str().unwrap().to_string();

    let base_pts = text_points(&s, &link);
    assert!(!base_pts.is_empty());
    let base_mid = text_mid_angle_deg(&base_pts, Vec2::ZERO);
    assert!((base_mid - 74.0).abs() < 2.0, "initial circle text midpoint near 74 deg: {base_mid}");

    // Turn through 30, 90, 180 and back to 0: every outline point matches the exact turn.
    let mut total_deg = 0.0;
    for step_deg in [30.0, 60.0, 90.0, -180.0] {
        let moved = run(&mut s, "sketch.move", json!({"entities": [&l1], "angle": step_deg, "center": [0, 0]}));
        assert!(moved["sketch"]["solved"].as_bool().unwrap(), "{moved}");
        total_deg += step_deg;
        let pts = text_points(&s, &link);
        let err = max_rot_err(&pts, &base_pts, Vec2::ZERO, total_deg);
        assert!(err < 1e-9, "turn {total_deg} deg outline max error: {err}");
        let mid = text_mid_angle_deg(&pts, Vec2::ZERO);
        let expected_mid = (base_mid + total_deg).rem_euclid(360.0);
        let ang_diff = ((mid - expected_mid + 540.0).rem_euclid(360.0) - 180.0).abs();
        assert!(ang_diff < 1e-6, "turn {total_deg} deg midpoint {mid} vs {expected_mid}");

        let free_err = max_rot_err(&text_points(&s, &free_link), &base_pts, Vec2::ZERO, 0.0);
        assert!(free_err < 1e-9, "ungrouped text stayed at top: {free_err}");
    }

    // Turn 90 deg, save/reopen, Edit Group Contents (edit text and close), and copy/paste.
    run(&mut s, "sketch.move", json!({"entities": [&l1], "angle": 90.0, "center": [0, 0]}));
    let turned_90 = text_points(&s, &link);
    assert!(max_rot_err(&turned_90, &base_pts, Vec2::ZERO, 90.0) < 1e-9);

    let saved = s.doc.to_json();
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap());
    reopened.refresh();
    let sid = s.active_sketch.unwrap();
    let reopened_state = reopened.model.state();
    let reopened_sk = &reopened_state.sketch(sid).unwrap().sketch;
    let reopened_pts: Vec<Vec2> = reopened_sk.link_points(&link).into_iter().filter_map(|i| reopened_sk.point(i)).collect();
    assert!(max_rot_err(&reopened_pts, &base_pts, Vec2::ZERO, 90.0) < 1e-9, "reopened design keeps turned circle text");

    // Copy/paste whole turned group keeps the pasted text turned 90 deg at the pasted circle.
    let all_members = sketch(&s).groups[0].curves.clone();
    run(&mut s, "sketch.copy", json!({"entities": all_members}));
    let pasted = run(&mut s, "sketch.paste", json!({"at": [80, 0]}));
    assert!(pasted["sketch"]["solved"].as_bool().unwrap(), "{pasted}");
    assert_eq!(sketch(&s).groups.len(), 2);
    let pasted_link = sketch(&s).groups[1].texts[0].link.clone();
    let pasted_circle_id = match &sketch(&s).link(&pasted_link).unwrap().source {
        solidcraft_sketch::LinkSource::Text { style, .. } => style.path.clone().unwrap(),
        _ => panic!("expected pasted text link"),
    };
    let pasted_center = at(&s, &format!("{pasted_circle_id}.center"));
    let pasted_mid = text_mid_angle_deg(&text_points(&s, &pasted_link), pasted_center);
    let expected_90 = (base_mid + 90.0).rem_euclid(360.0);
    assert!(((pasted_mid - expected_90 + 540.0).rem_euclid(360.0) - 180.0).abs() < 1e-4, "pasted text mid {pasted_mid} vs {expected_90}");
    run(&mut s, "edit.undo", json!({}));

    // Move with copy and an extra 90 deg turn (total 180 deg) keeps the copied group turned 180 deg.
    let all_members = sketch(&s).groups[0].curves.clone();
    run(&mut s, "sketch.move", json!({"entities": all_members, "translate": [0, 80], "angle": 90.0, "center": [0, 0], "copy": true}));
    assert_eq!(sketch(&s).groups.len(), 2);
    let moved_copy_link = sketch(&s).groups[1].texts[0].link.clone();
    let moved_copy_circle = match &sketch(&s).link(&moved_copy_link).unwrap().source {
        solidcraft_sketch::LinkSource::Text { style, .. } => style.path.clone().unwrap(),
        _ => panic!("expected move-copied text link"),
    };
    let moved_copy_center = at(&s, &format!("{moved_copy_circle}.center"));
    let moved_copy_mid = text_mid_angle_deg(&text_points(&s, &moved_copy_link), moved_copy_center);
    let expected_180 = (base_mid + 180.0).rem_euclid(360.0);
    assert!(
        ((moved_copy_mid - expected_180 + 540.0).rem_euclid(360.0) - 180.0).abs() < 1e-4,
        "move-copy text mid {moved_copy_mid} vs {expected_180}"
    );
    run(&mut s, "edit.undo", json!({}));

    // Edit Group Contents keeps the text at 90 deg while open, during edit_text, and after close.
    run(&mut s, "sketch.group.open", json!({"group": &group}));
    assert!(max_rot_err(&text_points(&s, &link), &base_pts, Vec2::ZERO, 90.0) < 1e-9, "open group keeps circle text in place");
    run(&mut s, "sketch.edit_text", json!({"link": &link, "text": "CD"}));
    let edited_open_mid = text_mid_angle_deg(&text_points(&s, &link), Vec2::ZERO);
    assert!((edited_open_mid - expected_90).abs() < 4.0, "edited text in open group stays near 90 deg turn: {edited_open_mid}");
    run(&mut s, "sketch.group.close", json!({}));
    let edited_closed_mid = text_mid_angle_deg(&text_points(&s, &link), Vec2::ZERO);
    assert!((edited_closed_mid - edited_open_mid).abs() < 1e-6, "close group keeps edited circle text: {edited_closed_mid}");

    // Ungroup returns the text to the top of the circle, and undo restores the turned group.
    run(&mut s, "sketch.group.ungroup", json!({"group": &group}));
    let ungrouped_mid = text_mid_angle_deg(&text_points(&s, &link), Vec2::ZERO);
    assert!((ungrouped_mid - base_mid).abs() < 4.0, "ungroup returns circle text to top: {ungrouped_mid} vs {base_mid}");
    run(&mut s, "edit.undo", json!({}));
    let restored_mid = text_mid_angle_deg(&text_points(&s, &link), Vec2::ZERO);
    assert!((restored_mid - edited_closed_mid).abs() < 1e-6, "undo restores turned circle text: {restored_mid}");

    // Free-scale group: transform with both rotation and uniform scale keeps text rotated and scaled.
    let mut s = new_sketch();
    let c1 = ids(&run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 20}))["curves"])[0].clone();
    let txt = run(&mut s, "sketch.text", json!({"at": [0, 0], "text": "AB", "height": 5, "path": &c1}));
    let link = txt["link"].as_str().unwrap().to_string();
    let t_curve = ids(&txt["curves"])[0].clone();
    run(&mut s, "sketch.group.make", json!({"curves": [&c1, &t_curve], "scale": "free"}));
    let base_mid = text_mid_angle_deg(&text_points(&s, &link), Vec2::ZERO);
    let tr = run(&mut s, "sketch.transform", json!({"entities": [&c1], "angle": 90.0, "factor": 1.5, "center": [0, 0]}));
    assert!(tr["sketch"]["solved"].as_bool().unwrap(), "{tr}");
    let sk = sketch(&s);
    let solidcraft_sketch::LinkSource::Text { height, .. } = &sk.link(&link).unwrap().source else { panic!("text") };
    assert!((height - 7.5).abs() < 1e-4, "free transform scaled circle text height: {height}");
    let scaled_mid = text_mid_angle_deg(&text_points(&s, &link), Vec2::ZERO);
    let expected = (base_mid + 90.0).rem_euclid(360.0);
    assert!(((scaled_mid - expected + 540.0).rem_euclid(360.0) - 180.0).abs() < 1.0, "scaled+turned mid {scaled_mid} vs {expected}");
}

/// `text-on-a-circle-in-a-turned-group-0.72.0.sc`, written by the 0.72.0 release CLI: a circle of
/// radius 20, a line from its centre and an "I" 10 mm tall centred on the circle in one group,
/// the group turned by 90 degrees, and the letter extruded 3 mm as `Mark`. 0.72.0 left the
/// letter at the top of the circle; this build turns it with the group. The letter's middle is
/// half its height outside the circle, 25 from the centre: on +Y as saved, on -X as rebuilt. The
/// volume is the same, so only the place tells them apart. The window shows the design as saved
/// and says that Mark came out differently, and Undo shows the rebuilt one. An edit made before
/// the rebuild ends is kept on the rebuilt body, with the same words.
#[test]
fn text_on_a_circle_in_a_turned_group_saved_by_0_72_0_opens_as_saved_and_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/text-on-a-circle-in-a-turned-group-0.72.0.sc");
    let open = || {
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": &path}));
        s
    };
    // The letter's middle within 0.2 mm of `at` (its side bearings are not equal), and its height.
    let mark_is_at = |s: &mut Session, at: [f64; 2], height: f64, when: &str| {
        let m = run(s, "inspect.measure", json!({"bodies": ["Mark"]}));
        let c = &m["bodies"][0]["center_of_mass"];
        let (x, y, z) = (c[0].as_f64().unwrap(), c[1].as_f64().unwrap(), c[2].as_f64().unwrap());
        assert!((x - at[0]).abs() < 0.2 && (y - at[1]).abs() < 0.2, "{when}: {c}");
        assert!((z - height / 2.0).abs() < 1e-9, "{when}: {c}");
    };
    let (top, turned) = ([0.0, 25.0], [-25.0, 0.0]);

    let mut s = open();
    mark_is_at(&mut s, top, 3.0, "as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Mark came out differently") && said.contains("Undo shows the rebuilt one"), "{said}");
    mark_is_at(&mut s, top, 3.0, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    mark_is_at(&mut s, turned, 3.0, "rebuilt");

    let mut s = open();
    run(&mut s, "parameters.change", json!({"name": "d1", "expression": "4 mm"}));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Mark came out differently") && said.contains("edited before that was known"), "{said}");
    mark_is_at(&mut s, turned, 4.0, "edited");
    crate::wait_for_kept_designs();
}

#[test]
fn renamed_free_group_keeps_scaled_pattern_on_release() {
    for release in ["sketch.group.ungroup", "sketch.group.open"] {
        let mut s = new_sketch();
        run(&mut s, "parameters.add", json!({"name": "gap", "expression": "30 mm"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 10], [10, 10]], "ids": ["seed"]}));
        let pat = run(&mut s, "sketch.pattern.rectangular", json!({"entities": ["seed"], "count": 2, "spacing": "gap"}));
        let copy = format!("{}.start", ids(&pat["curves"])[0]);
        let made = run(&mut s, "sketch.group.make", json!({"curves": ["seed"], "scale": "free"}));
        run(&mut s, "sketch.dimension", json!({"entities": ["seed"], "value": 20}));
        let scaled = at(&s, &copy);
        assert!((scaled.x - 36.67).abs() < 0.005, "{scaled:?}");
        let renamed = run(&mut s, "sketch.group.properties", json!({"group": made["group"], "name": "Renamed"}));
        assert_eq!(renamed["dropped"], pat["dimensions"]);
        assert!(at(&s, &copy).dist(scaled) < 1e-6);
        run(&mut s, release, json!({"group": made["group"]}));
        let after = at(&s, &copy);
        assert!(after.dist(scaled) < 1e-6, "{release} moved the copy from {scaled:?} to {after:?}");
        assert!((after.x - at(&s, "seed.start").x - 60.0).abs() < 1e-6);
    }
}

#[test]
fn held_pattern_count_can_change_when_a_motion_study_reads_it() {
    let mut s = new_sketch();
    run(&mut s, "parameters.add", json!({"name": "n", "expression": "2", "unit": ""}));
    run(&mut s, "parameters.add", json!({"name": "gap", "expression": "10 mm"}));
    run(&mut s, "parameters.add", json!({"name": "label", "expression": "Base", "unit": "text"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 10], "radius": 3}));
    run(&mut s, "sketch.pattern.rectangular", json!({"entities": ["c1"], "count": "n", "spacing": 15}));
    run(&mut s, "sketch.group.make", json!({"curves": ["c1"], "name": "Grid"}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "motion.study",
        json!({"name": "Move", "steps": 4, "params": [
            {"step": 2, "name": "n", "value": "3"}, {"step": 2, "name": "label", "value": "n"}
        ]}),
    );
    let before = s.doc.to_json();
    assert!(refused(&mut s, "parameters.change", json!({"name": "n", "expression": "3"})).contains("group Grid"));
    assert_eq!(s.doc.to_json(), before);
    run(&mut s, "motion.study", json!({"study": "Move", "steps": 4, "params": [{"step": 2, "name": "gap", "value": "n * 10 mm"}]}));
    run(&mut s, "parameters.change", json!({"name": "n", "expression": "3"}));
    run(&mut s, "motion.study", json!({"study": "Move", "steps": 4, "params": [{"step": 2, "name": "label", "value": "'N=' + number(n, 0)"}]}));
    run(&mut s, "parameters.change", json!({"changes": {"n": "4"}}));
}

/// Sketch groups can carry sketch patterns (#38115): making a group from copy curves pulls in the
/// whole pattern with 3 degrees of freedom and no redundancy, refuses direct edits while closed,
/// moves, turns, scales, drags, saves/reopens and undoes/redoes cleanly, opens to edit the
/// pattern, ungroups back to a live pattern, and captures a brand-new pattern made while open.
#[test]
fn a_group_containing_a_sketch_pattern_moves_turns_scales_edits_and_ungroups() {
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5, 5], "p1": [15, 11]}));
    let pat = run(
        &mut s,
        "sketch.pattern.rectangular",
        json!({"entities": ["l1", "l2", "l3", "l4"], "count": 2, "spacing": 20, "count2": 2, "spacing2": 15}),
    );
    let pattern = pat["pattern"].as_str().unwrap().to_string();
    let spacing_dim = ids(&pat["dimensions"])[0].clone();
    assert_eq!(ids(&pat["curves"]).len(), 12, "{pat}");

    // Exact #38115 repro: pass only copy curves; all 16 curves of the 2×2 pattern join the group.
    let made = run(&mut s, "sketch.group.make", json!({"curves": ["l5", "l6", "l7", "l8"], "scale": "fixed", "name": "Grid"}));
    let group = made["group"].as_str().unwrap().to_string();
    assert_eq!(made["sketch"]["solved"], json!(true), "{made}");
    assert_eq!(made["dof"], json!(3), "{made}");
    {
        let state = s.model.state();
        let entry = state.sketch(s.active_sketch.unwrap()).unwrap();
        assert!(entry.report.ok(), "{:?}", entry.report);
        assert!(entry.report.redundant.is_empty(), "no redundant constraints: {:?}", entry.report);
        assert_eq!(entry.sketch.groups.len(), 1);
        assert_eq!(entry.sketch.groups[0].curves.len(), 16);
        assert_eq!(entry.sketch.groups[0].patterns.len(), 1);
        assert_eq!(entry.sketch.groups[0].patterns[0].pattern, pattern);
        entry.sketch.validate_groups().unwrap();
    }

    // Held-pattern refusals while closed: editing the carried pattern, toggling its carried
    // PatternSpacing dimension, and changing its held spacing parameter are refused.
    let why = refused(&mut s, "sketch.pattern.rectangular", json!({"pattern": &pattern, "count": 3}));
    assert!(why.contains("group Grid") && why.contains("Edit Group Contents"), "{why}");
    let why = refused(&mut s, "sketch.toggle_driven", json!({"constraint": &spacing_dim, "driven": true}));
    assert!(why.contains("held by group Grid"), "{why}");
    let spacing_param = sketch(&s).constraints.iter().find(|c| c.id == spacing_dim).and_then(|c| c.param.clone()).unwrap();
    let why = refused(&mut s, "parameters.change", json!({"name": &spacing_param, "expression": "25 mm"}));
    assert!(why.contains("group Grid") && why.contains("Edit Group Contents"), "{why}");

    // Parameters referenced in a carried pattern's spacing or count expression refuse
    // `parameters.change` while the group is closed.
    {
        let mut ps = new_sketch();
        run(&mut ps, "parameters.add", json!({"name": "sp", "expression": "20 mm"}));
        run(&mut ps, "parameters.add", json!({"name": "n", "expression": "2", "unit": ""}));
        run(&mut ps, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 6]}));
        run(
            &mut ps,
            "sketch.pattern.rectangular",
            json!({"entities": ["l1", "l2", "l3", "l4"], "distance1": "spacing_extent", "spacing": "sp", "extent1": 50}),
        );
        run(&mut ps, "sketch.group.make", json!({"curves": ["l5"], "scale": "fixed", "name": "ParamSpacing"}));
        let why_sp = refused(&mut ps, "parameters.change", json!({"name": "sp", "expression": "25 mm"}));
        assert!(why_sp.contains("group ParamSpacing") && why_sp.contains("Edit Group Contents"), "{why_sp}");

        run(&mut ps, "sketch.circle.center", json!({"center": [0, 40], "radius": 3, "id": "c_cnt"}));
        run(&mut ps, "sketch.pattern.rectangular", json!({"entities": ["c_cnt"], "count": "n", "spacing": 15}));
        run(&mut ps, "sketch.group.make", json!({"curves": ["c_cnt"], "scale": "fixed", "name": "ParamCount"}));
        let why_n = refused(&mut ps, "parameters.change", json!({"name": "n", "expression": "3"}));
        assert!(why_n.contains("group ParamCount") && why_n.contains("Edit Group Contents"), "{why_n}");

        // Sharing `n` with an active, ungrouped sketch point expression (`n * 10 mm`) gives `n`
        // a free consumer: both single and batch `parameters.change` must succeed.
        run(&mut ps, "sketch.point", json!({"point": ["n * 10 mm", "0"], "id": "live_pt"}));
        run(&mut ps, "parameters.change", json!({"name": "n", "expression": "3"}));
        run(&mut ps, "parameters.change", json!({"changes": {"n": "4"}}));
        let pt_pos = at(&ps, "live_pt");
        assert!((pt_pos.x - 40.0).abs() < 1e-6 && pt_pos.y.abs() < 1e-6, "live point followed shared param n: {pt_pos:?}");

        // Sharing a carried pattern's count parameter `k3d` with an active 3D wire point expression
        // (`WireConstraintKind::Fix`) also gives `k3d` a free consumer in single & batch updates.
        run(&mut ps, "parameters.add", json!({"name": "k3d", "expression": "2", "unit": ""}));
        run(&mut ps, "sketch.circle.center", json!({"center": [0, 80], "radius": 3, "id": "c_cnt3d"}));
        run(&mut ps, "sketch.pattern.rectangular", json!({"entities": ["c_cnt3d"], "count": "k3d", "spacing": 15}));
        run(&mut ps, "sketch.group.make", json!({"curves": ["c_cnt3d"], "scale": "fixed", "name": "ParamCount3d"}));
        let why_m = refused(&mut ps, "parameters.change", json!({"name": "k3d", "expression": "3"}));
        assert!(why_m.contains("group ParamCount3d") && why_m.contains("Edit Group Contents"), "{why_m}");
        run(&mut ps, "sketch.options", json!({"sketch_3d": true}));
        run(&mut ps, "sketch.point3d", json!({"point": ["k3d * 10 mm", "0", "5 mm"]}));
        run(&mut ps, "parameters.change", json!({"name": "k3d", "expression": "3"}));
        run(&mut ps, "parameters.change", json!({"changes": {"k3d": "4"}}));
        let wire_at = sketch(&ps).wires.last().and_then(|w| w.fit.first().copied()).expect("3D wire point exists");
        assert!((wire_at.x - 40.0).abs() < 1e-6 && (wire_at.z - 5.0).abs() < 1e-6, "3D point followed shared param k3d: {wire_at:?}");

        // Sharing a carried pattern's count parameter `k_rule` with a sheet metal rule expression
        // (`k_factor = k_rule / 10`) also gives `k_rule` a free reader in single & batch updates.
        run(&mut ps, "parameters.add", json!({"name": "k_rule", "expression": "3", "unit": ""}));
        run(&mut ps, "sketch.circle.center", json!({"center": [0, 120], "radius": 3, "id": "c_rule"}));
        run(&mut ps, "sketch.pattern.rectangular", json!({"entities": ["c_rule"], "count": "k_rule", "spacing": 15}));
        run(&mut ps, "sketch.group.make", json!({"curves": ["c_rule"], "scale": "fixed", "name": "ParamRule"}));
        let why_rule = refused(&mut ps, "parameters.change", json!({"name": "k_rule", "expression": "4"}));
        assert!(why_rule.contains("group ParamRule") && why_rule.contains("Edit Group Contents"), "{why_rule}");
        run(&mut ps, "sheet.manage_rules", json!({"name": "SharedRule", "thickness": "1.5 mm", "bend_radius": "2 mm", "k_factor": "k_rule / 10"}));
        run(&mut ps, "parameters.change", json!({"name": "k_rule", "expression": "4"}));
        run(&mut ps, "parameters.change", json!({"changes": {"k_rule": "5"}}));

        // Changing a parameter shared with a carried pattern's PatternSpacing dimension (`30 -> 45 mm`)
        // while its Fixed group is closed defers updating the pattern; opening or ungrouping the
        // unchanged group preserves the parameter binding and applies spacing 45 immediately.
        for release_cmd in ["sketch.group.open", "sketch.group.ungroup"] {
            let mut def = new_sketch();
            run(&mut def, "parameters.add", json!({"name": "gap", "expression": "30 mm"}));
            run(&mut def, "sketch.point", json!({"point": ["gap", "0"], "id": "free_gap"}));
            run(&mut def, "sketch.line", json!({"points": [[0, 10], [10, 10]], "ids": ["gl1"]}));
            let gpat = run(&mut def, "sketch.pattern.rectangular", json!({"entities": ["gl1"], "count": 2, "spacing": "gap"}));
            let copy_l = ids(&gpat["curves"])[0].clone();
            let sp_cid = ids(&gpat["dimensions"])[0].clone();
            let gid = run(&mut def, "sketch.group.make", json!({"curves": ["gl1"], "scale": "fixed"}))["group"].as_str().unwrap().to_string();
            run(&mut def, "parameters.change", json!({"name": "gap", "expression": "45 mm"}));
            assert!((at(&def, &format!("{copy_l}.start")).x - 30.0).abs() < 1e-4, "closed group holds copies at 30 while closed");
            run(&mut def, "sketch.group.properties", json!({"group": &gid, "name": "Unscaled"}));
            run(&mut def, release_cmd, json!({"group": &gid}));
            let sk = sketch(&def);
            let spacing_c = sk.constraints.iter().find(|c| c.id == sp_cid).expect("PatternSpacing dimension must survive release");
            assert!(spacing_c.param.is_some(), "PatternSpacing parameter binding must survive release on {release_cmd}");
            assert!(
                (at(&def, &format!("{copy_l}.start")).x - 45.0).abs() < 1e-4,
                "released carried pattern must adopt deferred spacing 45 on {release_cmd}: {:?}",
                at(&def, &format!("{copy_l}.start"))
            );
        }
    }

    // Move and rotate as one via `sketch.transform`.
    let before_seed = at(&s, "l1.start");
    let before_copy = at(&s, "l5.start");
    let moved = run(&mut s, "sketch.transform", json!({"entities": ["l5"], "translate": [25, 10], "angle": 90, "center": [0, 0]}));
    assert_eq!(moved["sketch"]["solved"], json!(true), "{moved}");
    assert_eq!(moved["sketch"]["dof"], json!(3), "{moved}");
    let rot90 = cad_geom::rigid::Rigid2::turn(std::f64::consts::FRAC_PI_2);
    assert!(at(&s, "l1.start").dist(rot90.vector(before_seed) + Vec2::new(25.0, 10.0)) < 1e-6);
    assert!(at(&s, "l5.start").dist(rot90.vector(before_copy) + Vec2::new(25.0, 10.0)) < 1e-6);

    // Scale as one via `sketch.scale` and verify spacing scaled cleanly (and unparameterized
    // carried `PatternSpacing` was not scaled twice!), plus undo/redo.
    let before_scale_doc = s.doc.to_json();
    let dist_before_scale = at(&s, "l1.start").dist(at(&s, "l5.start"));
    let scaled = run(&mut s, "sketch.scale", json!({"entities": ["l5"], "base": [0, 0], "factor": 2.0}));
    assert_eq!(scaled["sketch"]["solved"], json!(true), "{scaled}");
    assert_eq!(scaled["sketch"]["dof"], json!(3), "{scaled}");
    assert!((at(&s, "l1.start").dist(at(&s, "l5.start")) - dist_before_scale * 2.0).abs() < 1e-6);
    // Dedicated unparameterized `PatternSpacing` fixture: clear `.param` on both carried spacing
    // dimensions before scaling 2x and verify both are visited and scaled exactly once (40 & 30).
    {
        let mut unparam =
            Session { doc: solidcraft_doc::format::read(&before_scale_doc).unwrap().into(), active_sketch: s.active_sketch, ..Default::default() };
        unparam.refresh();
        let sid = unparam.active_sketch.unwrap();
        let mut cleared = 0usize;
        for c in &mut unparam.doc_mut().sketch_mut(sid).unwrap().constraints {
            if matches!(&c.kind, ConstraintKind::PatternSpacing { pattern: pid, .. } if pid == &pattern) {
                c.param = None;
                cleared += 1;
            }
        }
        assert_eq!(cleared, 2, "expected both carried PatternSpacing dimensions before scaling");
        run(&mut unparam, "sketch.scale", json!({"entities": ["l5"], "base": [0, 0], "factor": 2.0}));
        let sk = sketch(&unparam);
        let mut visited = 0usize;
        for c in &sk.constraints {
            if let ConstraintKind::PatternSpacing { pattern: pid, second, value } = &c.kind
                && pid == &pattern
                && c.param.is_none()
            {
                let expected = if *second { 30.0 } else { 40.0 };
                assert!((*value - expected).abs() < 1e-6, "carried PatternSpacing must scale once to {expected}, not double: {value}");
                visited += 1;
            }
        }
        assert_eq!(visited, 2, "must verify both unparameterized PatternSpacing dimensions");
    }
    let after_scale_doc = s.doc.to_json();
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before_scale_doc);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc.to_json(), after_scale_doc);

    // Drag a copy curve inside the closed group: the whole group moves through the solver.
    let drag_seed_before = at(&s, "l1.start");
    let drag_copy_before = at(&s, "l5.start");
    run(
        &mut s,
        "sketch.drag",
        json!({"entity": "l5", "from": [drag_copy_before.x, drag_copy_before.y], "to": [drag_copy_before.x + 6.0, drag_copy_before.y - 4.0]}),
    );
    assert!(at(&s, "l1.start").dist(drag_seed_before + Vec2::new(6.0, -4.0)) < 1e-2);
    assert!(at(&s, "l5.start").dist(drag_copy_before + Vec2::new(6.0, -4.0)) < 1e-2);

    // Save & reopen round-trip via `solidcraft_doc::format::read`.
    {
        let saved = s.doc.to_json();
        let mut reopened =
            Session { doc: solidcraft_doc::format::read(&saved).unwrap().into(), active_sketch: s.active_sketch, ..Default::default() };
        reopened.refresh();
        let state = reopened.model.state();
        let back = state.sketch(s.active_sketch.unwrap()).unwrap();
        assert!(back.report.ok(), "{:?}", back.report);
        assert!(back.report.redundant.is_empty(), "{:?}", back.report);
        assert_eq!(back.report.dof, 3);
        assert_eq!(back.sketch.groups, sketch(&s).groups);
        assert_eq!(back.sketch.patterns, sketch(&s).patterns);
        back.sketch.validate_groups().unwrap();
    }

    // Open -> edit the carried pattern (count 2 -> 3) -> close: new curves join the group.
    run(&mut s, "sketch.group.open", json!({"group": &group}));
    let edited = run(&mut s, "sketch.pattern.rectangular", json!({"pattern": &pattern, "count": 3}));
    assert_eq!(edited["sketch"]["solved"], json!(true), "{edited}");
    assert_eq!(ids(&edited["curves"]).len(), 20, "3×2 pattern has 5 copy rectangles (20 curves): {edited}");
    let closed = run(&mut s, "sketch.group.close", json!({}));
    assert_eq!(closed["sketch"]["solved"], json!(true), "{closed}");
    assert_eq!(closed["dof"], json!(3), "{closed}");
    assert_eq!(ids(&closed["added"]).len(), 8, "two new copy rectangles (8 curves) joined: {closed}");
    {
        let state = s.model.state();
        let entry = state.sketch(s.active_sketch.unwrap()).unwrap();
        assert!(entry.report.ok(), "{:?}", entry.report);
        assert!(entry.report.redundant.is_empty(), "{:?}", entry.report);
        assert_eq!(entry.sketch.groups[0].curves.len(), 24);
        assert_eq!(entry.sketch.groups[0].patterns.len(), 1);
        entry.sketch.validate_groups().unwrap();
    }

    // Undo and redo over Close Group.
    run(&mut s, "edit.undo", json!({}));
    assert!(sketch(&s).groups[0].is_open());
    run(&mut s, "edit.redo", json!({}));
    assert!(!sketch(&s).groups[0].is_open() && sketch(&s).groups[0].curves.len() == 24);

    // Ungroup -> carried pattern is live and editable again.
    let ungrouped = run(&mut s, "sketch.group.ungroup", json!({"group": &group}));
    assert_eq!(ungrouped["sketch"]["solved"], json!(true), "{ungrouped}");
    assert!(sketch(&s).groups.is_empty());
    let live_edit = run(&mut s, "sketch.pattern.rectangular", json!({"pattern": &pattern, "count": 2}));
    assert_eq!(live_edit["sketch"]["solved"], json!(true), "{live_edit}");
    assert_eq!(ids(&live_edit["curves"]).len(), 12, "{live_edit}");

    // Creating a brand-new rectangular pattern INSIDE an open group passes `GroupGuard` and
    // captures the pattern cleanly on Close Group.
    let mut s = new_sketch();
    let made = plate_group(&mut s, "fixed");
    let group = made["group"].as_str().unwrap().to_string();
    run(&mut s, "sketch.group.open", json!({"group": &group}));
    let inside_pat = run(&mut s, "sketch.pattern.rectangular", json!({"entities": ["c1"], "count": 3, "spacing": 8}));
    assert_eq!(inside_pat["sketch"]["solved"], json!(true), "{inside_pat}");
    let inside_pat_id = inside_pat["pattern"].as_str().unwrap().to_string();
    let closed = run(&mut s, "sketch.group.close", json!({}));
    assert_eq!(closed["sketch"]["solved"], json!(true), "{closed}");
    assert_eq!(closed["dof"], json!(3), "{closed}");
    assert_eq!(ids(&closed["added"]).len(), 2, "two new patterned circles joined: {closed}");
    {
        let state = s.model.state();
        let entry = state.sketch(s.active_sketch.unwrap()).unwrap();
        assert!(entry.report.ok(), "{:?}", entry.report);
        assert!(entry.report.redundant.is_empty(), "{:?}", entry.report);
        assert_eq!(entry.sketch.groups[0].curves.len(), 7);
        assert_eq!(entry.sketch.groups[0].patterns.len(), 1);
        assert_eq!(entry.sketch.groups[0].patterns[0].pattern, inside_pat_id);
        entry.sketch.validate_groups().unwrap();
    }
}

/// Patterning a closed sketch group (#38115) copies the whole group with zero redundancy, supports
/// driven pattern spacing, refuses direct edits on copy groups, propagates Edit Group Contents to
/// every copy with stable copy group ids, accepts circular patterns by group id, updates
/// parameter-driven grouped text in both seed and copy groups, and round-trips through save/open.
#[test]
fn patterning_a_closed_group_keeps_shape_syncs_edits_and_round_trips() {
    let mut s = new_sketch();
    let made = plate_group(&mut s, "fixed");
    let seed = made["group"].as_str().unwrap().to_string();

    // Pattern a closed Fixed group rectangularly by passing a single member curve.
    let rect = run(&mut s, "sketch.pattern.rectangular", json!({"entities": ["l1"], "count": 3, "spacing": 50}));
    let copy_groups = ids(&rect["groups"]);
    assert_eq!(copy_groups.len(), 2, "{rect}");
    assert_eq!(rect["sketch"]["solved"], json!(true), "{rect}");
    assert_eq!(rect["sketch"]["dof"], json!(3), "{rect}");
    let spacing_dim = ids(&rect["dimensions"])[0].clone();
    {
        let state = s.model.state();
        let entry = state.sketch(s.active_sketch.unwrap()).unwrap();
        assert!(entry.report.ok(), "{:?}", entry.report);
        assert!(entry.report.redundant.is_empty(), "{:?}", entry.report);
        assert_eq!(entry.sketch.groups.len(), 3);
        entry.sketch.validate_groups().unwrap();
    }

    // Driven spacing dimension works cleanly on the patterned group, and toggles back to driving.
    let driven = run(&mut s, "sketch.toggle_driven", json!({"constraint": &spacing_dim, "driven": true}));
    assert_eq!(driven["driven"], json!(true), "{driven}");
    assert_eq!(driven["sketch"]["solved"], json!(true), "{driven}");
    assert_eq!(driven["sketch"]["dof"], json!(4), "{driven}");
    assert!(s.model.state().sketch(s.active_sketch.unwrap()).unwrap().report.redundant.is_empty());
    let driving = run(&mut s, "sketch.toggle_driven", json!({"constraint": &spacing_dim, "driven": false}));
    assert_eq!(driving["driven"], json!(false), "{driving}");
    assert_eq!(driving["sketch"]["solved"], json!(true), "{driving}");
    assert_eq!(driving["sketch"]["dof"], json!(3), "{driving}");

    // Copy groups refuse `sketch.group.open` and structural `sketch.group.properties` edits.
    let why_open = refused(&mut s, "sketch.group.open", json!({"group": &copy_groups[0]}));
    assert!(why_open.contains("copy in pattern") && why_open.contains("edit group Plate instead"), "{why_open}");
    let why_props = refused(&mut s, "sketch.group.properties", json!({"group": &copy_groups[0], "scale": "free"}));
    assert!(why_props.contains("copy in pattern") && why_props.contains("edit group Plate instead"), "{why_props}");

    // Edit seed group contents: add a circle inside, close, and verify every copy group gained a
    // matching circle with stable copy group ids, solved == true, dof == 3, zero redundancy.
    run(&mut s, "sketch.group.open", json!({"group": &seed}));
    let added_circle = ids(&run(&mut s, "sketch.circle.center", json!({"center": [20, 15], "radius": 2}))["curves"])[0].clone();
    let closed = run(&mut s, "sketch.group.close", json!({}));
    assert_eq!(closed["sketch"]["solved"], json!(true), "{closed}");
    assert_eq!(closed["dof"], json!(3), "{closed}");
    assert!(ids(&closed["added"]).contains(&added_circle), "{closed}");
    {
        let state = s.model.state();
        let entry = state.sketch(s.active_sketch.unwrap()).unwrap();
        assert!(entry.report.ok(), "{:?}", entry.report);
        assert!(entry.report.redundant.is_empty(), "{:?}", entry.report);
        assert_eq!(entry.sketch.groups.len(), 3);
        let seed_grp = entry.sketch.groups.iter().find(|b| b.id == seed).unwrap();
        assert_eq!(seed_grp.curves.len(), 6);
        for (i, cid) in copy_groups.iter().enumerate() {
            let grp = entry.sketch.groups.iter().find(|b| b.id == *cid).unwrap();
            assert_eq!(grp.curves.len(), 6, "copy group {cid} gained the new circle: {:?}", grp.curves);
            let expected_center = Vec2::new(20.0 + 50.0 * (i + 1) as f64, 15.0);
            let has_added = grp.curves.iter().any(|curve_id| {
                let Some(ci) = entry.sketch.curve_index(curve_id) else { return false };
                matches!(entry.sketch.curves[ci].kind, solidcraft_sketch::CurveKind::Circle { .. })
                    && entry.sketch.center(ci).is_some_and(|c| c.dist(expected_center) < 1e-6)
                    && entry.sketch.radius(ci).is_some_and(|r| (r - 2.0).abs() < 1e-6)
            });
            assert!(has_added, "copy group {cid} has matching circle at {expected_center:?}");
        }
        entry.sketch.validate_groups().unwrap();
    }

    // Save & reopen the rectangularly patterned group.
    {
        let saved = s.doc.to_json();
        let mut reopened =
            Session { doc: solidcraft_doc::format::read(&saved).unwrap().into(), active_sketch: s.active_sketch, ..Default::default() };
        reopened.refresh();
        let state = reopened.model.state();
        let back = state.sketch(s.active_sketch.unwrap()).unwrap();
        assert!(back.report.ok(), "{:?}", back.report);
        assert!(back.report.redundant.is_empty(), "{:?}", back.report);
        assert_eq!(back.report.dof, 3);
        assert_eq!(back.sketch.groups, sketch(&s).groups);
        assert_eq!(back.sketch.patterns, sketch(&s).patterns);
        back.sketch.validate_groups().unwrap();
    }

    // Pattern a closed group by passing its group id to `sketch.pattern.circular`.
    let mut cs = new_sketch();
    let cmade = plate_group(&mut cs, "fixed");
    let cseed = cmade["group"].as_str().unwrap().to_string();
    let seed_origin = at(&cs, cmade["origin"].as_str().unwrap());
    let circ = run(&mut cs, "sketch.pattern.circular", json!({"entities": [&cseed], "center": [0, 0], "count": 4}));
    let circ_copies = ids(&circ["groups"]);
    assert_eq!(circ_copies.len(), 3, "{circ}");
    assert_eq!(circ["sketch"]["solved"], json!(true), "{circ}");
    {
        let state = cs.model.state();
        let entry = state.sketch(cs.active_sketch.unwrap()).unwrap();
        assert!(entry.report.ok(), "{:?}", entry.report);
        assert!(entry.report.redundant.is_empty(), "{:?}", entry.report);
        assert_eq!(entry.sketch.groups.len(), 4);
        for (i, cid) in circ_copies.iter().enumerate() {
            let grp = entry.sketch.groups.iter().find(|b| b.id == *cid).unwrap();
            let axis_ci = entry.sketch.curve_index(&grp.axis).unwrap();
            let (o_idx, _) = entry.sketch.curves[axis_ci].kind.ends().unwrap();
            let copy_origin = entry.sketch.point(o_idx).unwrap();
            let expected = cad_geom::rigid::Rigid2::turn(((i + 1) as f64 * 90.0).to_radians()).vector(seed_origin);
            assert!(copy_origin.dist(expected) < 1e-6, "copy {i} origin {copy_origin:?} vs {expected:?}");
        }
        entry.sketch.validate_groups().unwrap();
    }
    {
        let saved = cs.doc.to_json();
        let mut reopened =
            Session { doc: solidcraft_doc::format::read(&saved).unwrap().into(), active_sketch: cs.active_sketch, ..Default::default() };
        reopened.refresh();
        let state = reopened.model.state();
        let back = state.sketch(cs.active_sketch.unwrap()).unwrap();
        assert!(back.report.ok(), "{:?}", back.report);
        assert!(back.report.redundant.is_empty(), "{:?}", back.report);
        assert_eq!(back.sketch.groups, sketch(&cs).groups);
        assert_eq!(back.sketch.patterns, sketch(&cs).patterns);
        back.sketch.validate_groups().unwrap();
    }

    // A closed group carrying `sketch.text` with a parameter-driven text expression rebuilds its
    // outlines in both seed and copy groups when the parameter changes, and round-trips cleanly.
    let mut ts = new_sketch();
    run(&mut ts, "parameters.add", json!({"name": "tag", "expression": "\"I\"", "unit": "text"}));
    let txt = run(&mut ts, "sketch.text", json!({"at": [0, 0], "text_expression": "tag", "height": 8}));
    let text_link = txt["link"].as_str().unwrap().to_string();
    let t_curve = ids(&txt["curves"])[0].clone();
    let tmade = run(&mut ts, "sketch.group.make", json!({"curves": [&t_curve], "scale": "fixed", "name": "Badge"}));
    let tseed = tmade["group"].as_str().unwrap().to_string();
    let tpat = run(&mut ts, "sketch.pattern.rectangular", json!({"entities": [&tseed], "count": 2, "spacing": 40}));
    let tcopy = ids(&tpat["groups"])[0].clone();
    assert_eq!(tpat["sketch"]["solved"], json!(true), "{tpat}");
    let seed_curves_before = sketch(&ts).groups.iter().find(|b| b.id == tseed).unwrap().curves.len();
    let copy_curves_before = sketch(&ts).groups.iter().find(|b| b.id == tcopy).unwrap().curves.len();
    assert_eq!(seed_curves_before, copy_curves_before);

    run(&mut ts, "parameters.change", json!({"name": "tag", "expression": "\"AB\""}));
    {
        let state = ts.model.state();
        let entry = state.sketch(ts.active_sketch.unwrap()).unwrap();
        assert!(entry.report.ok(), "{:?}", entry.report);
        assert!(entry.report.redundant.is_empty(), "{:?}", entry.report);
        let solidcraft_sketch::LinkSource::Text { text, .. } = &entry.sketch.link(&text_link).unwrap().source else {
            panic!("expected text link");
        };
        assert_eq!(text, "AB", "seed text words updated to AB");
        let seed_curves_after = entry.sketch.groups.iter().find(|b| b.id == tseed).unwrap().curves.len();
        let copy_curves_after = entry.sketch.groups.iter().find(|b| b.id == tcopy).unwrap().curves.len();
        assert!(seed_curves_after > seed_curves_before, "rebuilt AB has more curves than I: {seed_curves_before} -> {seed_curves_after}");
        assert_eq!(seed_curves_after, copy_curves_after, "copy group rebuilt to match seed text outlines");
        entry.sketch.validate_groups().unwrap();
        entry.sketch.validate_patterns().unwrap();
    }

    // Simultaneous text outline rebuild + pattern spacing update via a shared parameter `sp` on a
    // patterned text group must adopt both the rebuilt outlines and the new pattern spacing cleanly.
    let mut both = new_sketch();
    run(&mut both, "parameters.add", json!({"name": "sp", "expression": "10 mm"}));
    let btxt = run(&mut both, "sketch.text", json!({"at": [0, 0], "text_expression": "'P' + number(sp)", "height": 8}));
    let bcurve = ids(&btxt["curves"])[0].clone();
    let bmade = run(&mut both, "sketch.group.make", json!({"curves": [&bcurve], "scale": "fixed"}));
    let bseed = bmade["group"].as_str().unwrap().to_string();
    let bpat = run(&mut both, "sketch.pattern.rectangular", json!({"entities": [&bseed], "count": 2, "spacing": "sp * 4"}));
    let bcopy = ids(&bpat["groups"])[0].clone();
    run(&mut both, "parameters.change", json!({"name": "sp", "expression": "15 mm"}));
    {
        let sk = sketch(&both);
        let so = sk.point(sk.resolve_point(&format!("{}.start", sk.groups.iter().find(|b| b.id == bseed).unwrap().axis)).unwrap()).unwrap();
        let co = sk.point(sk.resolve_point(&format!("{}.start", sk.groups.iter().find(|b| b.id == bcopy).unwrap().axis)).unwrap()).unwrap();
        assert!((co.x - so.x - 60.0).abs() < 1e-4, "pattern spacing updated to 4*15=60: {so:?} -> {co:?}");
        let sc = sk.groups.iter().find(|b| b.id == bseed).unwrap().curves.len();
        let cc = sk.groups.iter().find(|b| b.id == bcopy).unwrap().curves.len();
        assert_eq!(sc, cc, "rebuilt text outlines match across seed and copy after simultaneous spacing update");
        sk.validate_groups().unwrap();
        sk.validate_patterns().unwrap();
    }

    // Count-1 pattern of a text-bearing group updates `pat.entities` when text outlines rebuild
    // so the pattern association survives at count == 1.
    let mut one_txt = new_sketch();
    run(&mut one_txt, "parameters.add", json!({"name": "tag", "expression": "\"I\"", "unit": "text"}));
    let ot = run(&mut one_txt, "sketch.text", json!({"at": [0, 0], "text_expression": "tag", "height": 8}));
    let oc = ids(&ot["curves"])[0].clone();
    let og = run(&mut one_txt, "sketch.group.make", json!({"curves": [&oc], "scale": "fixed"}))["group"].as_str().unwrap().to_string();
    run(&mut one_txt, "sketch.pattern.rectangular", json!({"entities": [&og], "count": 1, "spacing": 30}));
    run(&mut one_txt, "parameters.change", json!({"name": "tag", "expression": "\"AB\""}));
    {
        let sk = sketch(&one_txt);
        assert_eq!(sk.patterns.len(), 1, "count-1 text-group pattern survives text rebuild");
        let seed_curves = &sk.groups.iter().find(|b| b.id == og).unwrap().curves;
        assert_eq!(&sk.patterns[0].entities, seed_curves);
        sk.validate_groups().unwrap();
        sk.validate_patterns().unwrap();
    }

    // Saving a design while a group is open with a newly added pattern inside it must still pass
    // format validation and close cleanly on reopen without splitting the untrusted pattern across
    // the group boundary (`close_open_groups_as_saved` takes nothing drawn while open).
    let mut open_save = new_sketch();
    let open_made = plate_group(&mut open_save, "fixed");
    let open_gid = open_made["group"].as_str().unwrap().to_string();
    run(&mut open_save, "sketch.group.open", json!({"group": &open_gid}));
    run(&mut open_save, "sketch.pattern.rectangular", json!({"entities": ["c1"], "count": 2, "spacing": 8}));
    let reopened_doc = solidcraft_doc::format::read(&open_save.doc.to_json()).unwrap();
    let reopened_sk = reopened_doc.sketch(open_save.active_sketch.unwrap()).unwrap();
    assert!(!reopened_sk.groups[0].is_open(), "saved open group closes on reopen");
    assert_eq!(reopened_sk.patterns.len(), 1, "pattern stays intact on reopen");
    assert!(reopened_sk.groups[0].patterns.is_empty(), "untrusted open-group pattern stays whole outside the group");
    reopened_sk.validate_groups().unwrap();
    reopened_sk.validate_patterns().unwrap();

    let saved = ts.doc.to_json();
    let mut reopened = Session { doc: solidcraft_doc::format::read(&saved).unwrap().into(), active_sketch: ts.active_sketch, ..Default::default() };
    reopened.refresh();
    let state = reopened.model.state();
    let back = state.sketch(ts.active_sketch.unwrap()).unwrap();
    assert!(back.report.ok(), "{:?}", back.report);
    assert!(back.report.redundant.is_empty(), "{:?}", back.report);
    assert_eq!(back.sketch.groups, sketch(&ts).groups);
    assert_eq!(back.sketch.patterns, sketch(&ts).patterns);
    back.sketch.validate_groups().unwrap();
}

#[test]
fn detach_point_uses_real_curve_arc_length_and_propagates_mirror_symmetry() {
    let mut s = new_sketch();
    // Quarter arc of radius 10 from (10, 0) to (0, 10) meeting a line at (10, 0).
    let l1 = ids(&run(&mut s, "sketch.line", json!({"points": [[10, 0], [20, 0]]}))["curves"])[0].clone();
    let a1 = ids(&run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [10, 0], "end": [0, 10]}))["curves"])[0].clone();
    let shared_id = {
        let sk = sketch(&s);
        let p = sk.resolve_point(&format!("{l1}.start")).unwrap();
        assert_eq!(Some(p), sk.resolve_point(&format!("{a1}.start")));
        sk.points[p].id.clone()
    };
    // Detach arc by 5 mm along the real arc: endpoint must stay exactly on radius 10 at angle 0.5 rad.
    let res = run(&mut s, "sketch.detach_point", json!({"curve": a1, "point": shared_id, "distance": 5.0}));
    let new_pt_id = res["point"].as_str().unwrap().to_string();
    let sk = sketch(&s);
    let new_pos = sk.point(sk.resolve_point(&new_pt_id).unwrap()).unwrap();
    let want = Vec2::new(10.0 * 0.5_f64.det_cos(), 10.0 * 0.5_f64.det_sin());
    assert!(new_pos.dist(want) < 1e-4, "detached arc point {new_pos:?} vs exact {want:?}");

    // Mirror detachment: two symmetric shared corners stay symmetric when one branch detaches.
    let mut s = new_sketch();
    let ax = ids(&run(&mut s, "sketch.line", json!({"points": [[0, -10], [0, 20]], "construction": true, "infer": false}))["curves"])[0].clone();
    run(&mut s, "sketch.constraint.fix", json!({"entities": [ax]}));
    let l_a = ids(&run(&mut s, "sketch.line", json!({"points": [[-10, 0], [-20, 10]], "infer": false}))["curves"])[0].clone();
    let l_base = ids(&run(&mut s, "sketch.line", json!({"points": [[-10, 0], [-10, -10]], "infer": false}))["curves"])[0].clone();
    let r_a = ids(&run(&mut s, "sketch.line", json!({"points": [[10, 0], [20, 10]], "infer": false}))["curves"])[0].clone();
    let r_base = ids(&run(&mut s, "sketch.line", json!({"points": [[10, 0], [10, -10]], "infer": false}))["curves"])[0].clone();
    run(&mut s, "sketch.constraint.symmetry", json!({"a": format!("{l_a}.start"), "b": format!("{r_a}.start"), "line": ax}));
    run(&mut s, "sketch.constraint.symmetry", json!({"a": format!("{l_a}.end"), "b": format!("{r_a}.end"), "line": ax}));
    let p_left = sketch(&s).points[sketch(&s).resolve_point(&format!("{l_a}.start")).unwrap()].id.clone();
    run(&mut s, "sketch.detach_point", json!({"curve": l_a, "point": p_left, "distance": 3.0}));
    let sk = sketch(&s);
    let la_start = sk.curves[sk.curve_index(&l_a).unwrap()].kind.ends().unwrap().0;
    let lbase_start = sk.curves[sk.curve_index(&l_base).unwrap()].kind.ends().unwrap().0;
    let ra_start = sk.curves[sk.curve_index(&r_a).unwrap()].kind.ends().unwrap().0;
    let rbase_start = sk.curves[sk.curve_index(&r_base).unwrap()].kind.ends().unwrap().0;
    assert_ne!(la_start, lbase_start);
    assert_ne!(ra_start, rbase_start, "mirrored curve also detached");
    assert!(
        sk.constraints
            .iter()
            .any(|c| matches!(c.kind, ConstraintKind::Symmetric { p, q, .. } if (p, q) == (la_start, ra_start) || (p, q) == (ra_start, la_start))),
        "detached mirrored ends gained a replacement symmetry constraint"
    );
}

#[test]
fn point_merge_protects_expression_referenced_points_and_remaps_draw_point_reply() {
    let mut s = new_sketch();
    let p1 = run(&mut s, "sketch.point", json!({"point": [10, 0], "id": "A"}))["point"].as_str().unwrap().to_string();
    // Second plain point on A merges and returns the surviving point id, never empty.
    let p2 = run(&mut s, "sketch.point", json!({"point": [10, 0]}))["point"].as_str().unwrap().to_string();
    assert_eq!(p2, p1, "merged sketch.point returns surviving point id");

    // A point named by another point's expression is protected and keeps a Coincident instead of being deleted.
    let mut s = new_sketch();
    run(&mut s, "sketch.point", json!({"point": [10, 0], "id": "B"}));
    run(&mut s, "sketch.point", json!({"point": ["B.x + 5", "0"], "id": "C"}));
    run(&mut s, "sketch.point", json!({"point": [20, 0], "id": "D"}));
    let r = run(&mut s, "sketch.constraint.coincident", json!({"a": "D", "b": "B"}));
    assert!(r.get("constraint").is_some(), "expression-referenced point stays protected: {r}");
    assert!(sketch(&s).resolve_point("B").is_some(), "point B still exists for C's expression");
}

/// A point given an `id` that lands on an existing point keeps its id: it is made coincident
/// with that point, not merged into it, so later commands can name it (#24863).
#[test]
fn a_point_with_an_id_landing_on_a_point_keeps_its_id() {
    let mut s = new_sketch();
    run(&mut s, "sketch.point", json!({"point": [1, 2], "id": "first"}));
    let r = run(&mut s, "sketch.point", json!({"point": [1, 2], "id": "second"}));
    assert_eq!(r["point"], "second", "{r}");
    let k = r["constraints"].as_array().unwrap();
    assert_eq!(k.len(), 1, "one coincident with `first`: {r}");
    let sk = sketch(&s);
    let (a, b) = (sk.resolve_point("first").unwrap(), sk.resolve_point("second").unwrap());
    assert_ne!(a, b, "two points");
    let c = sk.constraints.iter().find(|c| c.id == k[0].as_str().unwrap()).unwrap();
    assert!(matches!(c.kind, ConstraintKind::Coincident { p, q } if [p, q] == [a, b] || [p, q] == [b, a]), "{:?}", c.kind);

    // The issue's script runs through: `second` can be dimensioned, and stays on `first`.
    // `third` starts 8 mm away, so only the solved dimension brings it to 4.
    run(&mut s, "sketch.point", json!({"point": [9, 2], "id": "third"}));
    let d = run(&mut s, "sketch.dimension", json!({"entities": ["second", "third"], "value": "4", "type": "distance"}));
    assert_eq!(d["sketch"]["solved"], true, "{d}");
    let sk = sketch(&s);
    assert!(sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Distance { .. })), "the dimension is kept: {d}");
    let at = |id: &str| sk.points[sk.resolve_point(id).unwrap()].pos;
    assert!((at("second").dist(at("third")) - 4.0).abs() < 1e-9, "{:?} {:?}", at("second"), at("third"));
    assert!(at("first").dist(at("second")) < 1e-9);
}

#[test]
fn saved_sketch_with_coincident_constraints_replays_unchanged() {
    let mut s = new_sketch();
    let sid = s.active_sketch.unwrap();
    // Construct a legacy-style closed triangle whose three corners use separate endpoints tied by
    // explicit Coincident constraints (as saved by designs created before point merging).
    let l1 = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "connect": false, "infer": false}))["curves"])[0].clone();
    let l2 = ids(&run(&mut s, "sketch.line", json!({"points": [[10, 0], [10, 15]], "connect": false, "infer": false}))["curves"])[0].clone();
    let l3 = ids(&run(&mut s, "sketch.line", json!({"points": [[10, 15], [0, 0]], "connect": false, "infer": false}))["curves"])[0].clone();
    let mut doc = (*s.doc).clone();
    {
        let sk = doc.sketch_mut(sid).unwrap();
        let (a0, a1) = sk.curves[sk.curve_index(&l1).unwrap()].kind.ends().unwrap();
        let (b0, b1) = sk.curves[sk.curve_index(&l2).unwrap()].kind.ends().unwrap();
        let (c0, c1) = sk.curves[sk.curve_index(&l3).unwrap()].kind.ends().unwrap();
        assert_ne!(a1, b0);
        assert_ne!(b1, c0);
        assert_ne!(c1, a0);
        for (id, p, q) in [("k_legacy_1", a1, b0), ("k_legacy_2", b1, c0), ("k_legacy_3", c1, a0)] {
            sk.constraints.push(solidcraft_sketch::Constraint {
                id: id.into(),
                kind: ConstraintKind::Coincident { p, q },
                param: None,
                driven: false,
                driven_param: None,
                text: None,
                tolerance: None,
                role: Default::default(),
                count: None,
            });
        }
    }
    s.set_doc(doc);
    s.refresh();
    let saved = s.doc.to_json();
    let before = sketch(&s);
    let before_coinc: Vec<String> =
        before.constraints.iter().filter(|c| matches!(c.kind, ConstraintKind::Coincident { .. })).map(|c| c.id.clone()).collect();
    assert_eq!(before_coinc, vec!["k_legacy_1", "k_legacy_2", "k_legacy_3"]);

    // Reload the saved design into a cold session and replay from scratch.
    let mut cold = Session { doc: solidcraft_doc::format::read(&saved).unwrap().into(), ..Default::default() };
    cold.refresh();
    assert_eq!(cold.doc.to_json(), saved, "saved design JSON replays without mutation");
    let state = cold.model.state();
    let replayed = state.sketch(sid).unwrap();
    assert!(replayed.report.ok(), "replayed legacy sketch solves cleanly: {:?}", replayed.report);
    assert_eq!(replayed.sketch.points.len(), before.points.len(), "legacy points are not retroactively merged on load");
    for (p_after, p_before) in replayed.sketch.points.iter().zip(before.points.iter()) {
        assert_eq!(p_after.id, p_before.id);
        assert!(p_after.pos.dist(p_before.pos) < 1e-12, "point {} moved: {:?} vs {:?}", p_before.id, p_after.pos, p_before.pos);
    }
    assert_eq!(replayed.sketch.curves, before.curves, "curve endpoint indices stay identical");
    assert_eq!(replayed.sketch.constraints, before.constraints, "legacy Coincident constraints stay intact");
    let total_area: f64 = replayed.profiles.iter().map(|p| p.area.abs()).sum();
    assert!((total_area - 75.0).abs() < 1e-6, "replayed triangle profile area unchanged: {total_area}");
}

#[test]
fn detach_point_on_circle_centre_respects_distance_and_explicit_offset() {
    let mut s = new_sketch();
    let c1 = ids(&run(&mut s, "sketch.circle.center", json!({"center": [10, 0], "radius": 5}))["curves"])[0].clone();
    let c2 = ids(&run(&mut s, "sketch.circle.center", json!({"center": [10, 0], "radius": 5}))["curves"])[0].clone();
    let shared_zero = {
        let sk = sketch(&s);
        let p = sk.resolve_point(&format!("{c1}.center")).unwrap();
        assert_eq!(Some(p), sk.resolve_point(&format!("{c2}.center")));
        sk.points[p].id.clone()
    };
    run(&mut s, "sketch.detach_point", json!({"curve": c2, "point": shared_zero, "distance": 0.0}));
    let sk = sketch(&s);
    assert_ne!(sk.resolve_point(&format!("{c1}.center")), sk.resolve_point(&format!("{c2}.center")));
    assert!(sk.point(sk.resolve_point(&format!("{c2}.center")).unwrap()).unwrap().dist(Vec2::new(10.0, 0.0)) < 1e-9);

    let c3 = ids(&run(&mut s, "sketch.circle.center", json!({"center": [30, 0], "radius": 5}))["curves"])[0].clone();
    let c4 = ids(&run(&mut s, "sketch.circle.center", json!({"center": [30, 0], "radius": 5}))["curves"])[0].clone();
    let shared_dist = {
        let sk = sketch(&s);
        let p = sk.resolve_point(&format!("{c3}.center")).unwrap();
        assert_eq!(Some(p), sk.resolve_point(&format!("{c4}.center")));
        sk.points[p].id.clone()
    };
    run(&mut s, "sketch.detach_point", json!({"curve": c4, "point": shared_dist, "distance": 3.0}));
    let sk = sketch(&s);
    assert_ne!(sk.resolve_point(&format!("{c3}.center")), sk.resolve_point(&format!("{c4}.center")));
    assert!(
        sk.point(sk.resolve_point(&format!("{c4}.center")).unwrap()).unwrap().dist(Vec2::new(30.0, 0.0)) < 1e-9,
        "non-zero distance on a circle centre must not jump along its circumference"
    );

    let c5 = ids(&run(&mut s, "sketch.circle.center", json!({"center": [50, 0], "radius": 5}))["curves"])[0].clone();
    let c6 = ids(&run(&mut s, "sketch.circle.center", json!({"center": [50, 0], "radius": 5}))["curves"])[0].clone();
    let shared_off = {
        let sk = sketch(&s);
        let p = sk.resolve_point(&format!("{c5}.center")).unwrap();
        assert_eq!(Some(p), sk.resolve_point(&format!("{c6}.center")));
        sk.points[p].id.clone()
    };
    run(&mut s, "sketch.detach_point", json!({"curve": c6, "point": shared_off, "offset": [2.0, -1.0]}));
    let sk = sketch(&s);
    assert_ne!(sk.resolve_point(&format!("{c5}.center")), sk.resolve_point(&format!("{c6}.center")));
    assert!(sk.point(sk.resolve_point(&format!("{c6}.center")).unwrap()).unwrap().dist(Vec2::new(52.0, -1.0)) < 1e-9);
}

#[test]
fn unlink_curve_group_removes_one_curve_and_relinks_the_rest() {
    let mut s = new_sketch();
    let l1 = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "connect": false, "infer": false}))["curves"])[0].clone();
    let l2 = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 5], [15, 5]], "connect": false, "infer": false}))["curves"])[0].clone();
    let l3 = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 10], [20, 10]], "connect": false, "infer": false}))["curves"])[0].clone();
    run(&mut s, "sketch.constraint.equal", json!({"a": l1, "b": l2}));
    run(&mut s, "sketch.constraint.equal", json!({"a": l2, "b": l3}));

    let unlinked_eq = run(&mut s, "sketch.unlink_curve_group", json!({"curve": l2, "kind": "equal"}));
    assert_eq!(ids(&unlinked_eq["removed"]).len(), 2, "{unlinked_eq}");
    assert_eq!(ids(&unlinked_eq["added"]).len(), 1, "{unlinked_eq}");
    let sk = sketch(&s);
    let (i1, i2, i3) = (sk.curve_index(&l1).unwrap(), sk.curve_index(&l2).unwrap(), sk.curve_index(&l3).unwrap());
    assert!(!sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Equal { a, b } if a == i2 || b == i2)));
    assert!(sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Equal { a, b } if (a, b) == (i1, i3) || (a, b) == (i3, i1))));

    run(&mut s, "sketch.constraint.parallel", json!({"a": l1, "b": l2}));
    run(&mut s, "sketch.constraint.parallel", json!({"a": l2, "b": l3}));
    let unlinked_par = run(&mut s, "sketch.unlink_curve_group", json!({"curve": l2, "kind": "parallel"}));
    assert_eq!(ids(&unlinked_par["removed"]).len(), 2, "{unlinked_par}");
    assert_eq!(ids(&unlinked_par["added"]).len(), 1, "{unlinked_par}");
    let sk = sketch(&s);
    let (i1, i2, i3) = (sk.curve_index(&l1).unwrap(), sk.curve_index(&l2).unwrap(), sk.curve_index(&l3).unwrap());
    assert!(!sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Parallel { a, b } if a == i2 || b == i2)));
    assert!(sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Parallel { a, b } if (a, b) == (i1, i3) || (a, b) == (i3, i1))));
}

/// Horizontal and Vertical on their own go the way they say, not the nearer way that
/// Horizontal/Vertical picks: a line drawn nearly vertical can be made horizontal, and two points
/// nearly level can be put one above the other. Their length and first end stay where they were.
#[test]
fn horizontal_and_vertical_go_the_way_they_say() {
    for (id, from, to) in [("sketch.constraint.horizontal", [10.0, 10.0], [13.0, 40.0]), ("sketch.constraint.vertical", [10.0, 10.0], [40.0, 13.0])] {
        let horizontal = id.ends_with(".horizontal");
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points": [from, to], "infer": false, "connect": false}));
        run(&mut s, id, json!({"line": "l1"}));
        let sk = sketch(&s);
        assert!(
            sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Horizontal { .. }) == horizontal
                && matches!(c.kind, ConstraintKind::Horizontal { .. } | ConstraintKind::Vertical { .. })),
            "{id}"
        );
        let a = sk.point(sk.resolve_point("l1.start").unwrap()).unwrap();
        let b = sk.point(sk.resolve_point("l1.end").unwrap()).unwrap();
        let d = b - a;
        if horizontal {
            assert!(d.y.abs() < 1e-6, "{id}: {a:?} {b:?}");
        } else {
            assert!(d.x.abs() < 1e-6, "{id}: {a:?} {b:?}");
        }
        // A mode the combined command would read is not one these take: the command decides.
        let mut s = new_sketch();
        run(&mut s, "sketch.point", json!({"point": [0, 20], "id": "p", "connect": false}));
        run(&mut s, "sketch.point", json!({"point": [30, 21], "id": "q", "connect": false}));
        run(&mut s, id, json!({"points": ["p", "q"]}));
        let sk = sketch(&s);
        let (p, q) = (sk.point(sk.resolve_point("p").unwrap()).unwrap(), sk.point(sk.resolve_point("q").unwrap()).unwrap());
        let kind = &sk.constraints.last().unwrap().kind;
        if horizontal {
            assert!(matches!(kind, ConstraintKind::HorizontalPoints { .. }) && (p.y - q.y).abs() < 1e-6, "{id}: {p:?} {q:?}");
        } else {
            assert!(matches!(kind, ConstraintKind::VerticalPoints { .. }) && (p.x - q.x).abs() < 1e-6, "{id}: {p:?} {q:?}");
        }
    }
}

/// A line that starts at the end of a fixed line or in the center of a fixed circle turns about that
/// point and keeps its length, and the fixed geometry stays.
#[test]
fn horizontal_and_vertical_turn_a_line_about_the_end_on_fixed_geometry() {
    let line = |id: &str, from: [i32; 2], to: [i32; 2]| ("sketch.line", json!({"points": [from, to], "ids": [id], "infer": false}));
    let circle = ("sketch.circle.center", json!({"center": [10, 0], "radius": 3, "id": "o1"}));
    for fixed in [line("o1", [-5, 2], [10, 0]), circle] {
        for (id, to, turned) in [("sketch.constraint.vertical", [18, 6], [10.0, 10.0]), ("sketch.constraint.horizontal", [16, 8], [20.0, 0.0])] {
            let mut s = new_sketch();
            run(&mut s, fixed.0, fixed.1.clone());
            let (command, params) = line("l1", [10, 0], to);
            run(&mut s, command, params);
            run(&mut s, "sketch.constraint.fix", json!({"entities": ["o1"]}));
            run(&mut s, id, json!({"line": "l1"}));
            let sk = sketch(&s);
            for (end, [x, y]) in [("l1.start", [10.0, 0.0]), ("l1.end", turned)] {
                let at = sk.point(sk.resolve_point(end).unwrap()).unwrap();
                assert!((at - Vec2::new(x, y)).len() < 1e-6, "{id}, {}: {end} is at {at:?}", fixed.0);
            }
        }
    }
}

/// Horizontal on a line running the other way, exactly vertical or nearly, and Vertical on one
/// lying flat, turn the line keeping its length (it would otherwise shrink to its short extent,
/// or to nothing): about its middle when both ends are free, about a fixed end when one is.
#[test]
fn horizontal_and_vertical_turn_a_line_running_the_other_way_keeping_its_length() {
    for (id, to) in [
        ("sketch.constraint.horizontal", [10.0, 40.0]),
        ("sketch.constraint.horizontal", [13.0, 40.0]),
        ("sketch.constraint.vertical", [40.0, 10.0]),
        ("sketch.constraint.vertical", [40.0, 13.0]),
    ] {
        for fixed_start in [false, true] {
            let horizontal = id.ends_with(".horizontal");
            let mut s = new_sketch();
            run(&mut s, "sketch.line", json!({"points": [[10.0, 10.0], to], "infer": false, "connect": false}));
            if fixed_start {
                run(&mut s, "sketch.constraint.fix", json!({"entity": "l1.start"}));
            }
            let length = (Vec2::new(to[0], to[1]) - Vec2::new(10.0, 10.0)).len();
            run(&mut s, id, json!({"line": "l1"}));
            let sk = sketch(&s);
            let a = sk.point(sk.resolve_point("l1.start").unwrap()).unwrap();
            let b = sk.point(sk.resolve_point("l1.end").unwrap()).unwrap();
            let d = b - a;
            let case = format!("{id} to {to:?}, fixed start {fixed_start}: {a:?} {b:?}");
            assert!((d.len() - length).abs() < 1e-6, "{case}: length {} not {length}", d.len());
            assert!(if horizontal { d.y.abs() < 1e-6 && d.x > 0.0 } else { d.x.abs() < 1e-6 && d.y > 0.0 }, "{case}");
            if fixed_start {
                assert!((a - Vec2::new(10.0, 10.0)).len() < 1e-9, "{case}: the fixed end stays");
            } else {
                let middle = (Vec2::new(to[0], to[1]) + Vec2::new(10.0, 10.0)) * 0.5;
                assert!(((a + b) * 0.5 - middle).len() < 1e-6, "{case}: turned about its middle");
            }
        }
    }
}

/// A selection the combined tool takes, Horizontal and Vertical take too, without a `mode`: one
/// line, two points, or a point and a line (aligned with the line's middle).
#[test]
fn horizontal_and_vertical_take_the_selection_without_a_mode() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [30, 10]], "infer": false, "connect": false}));
    run(&mut s, "sketch.point", json!({"point": [5, 30], "id": "p", "connect": false}));
    let line = crate::Sel::SketchCurve { id: "l1".into(), sketch: None };
    let point = crate::Sel::SketchPoint { id: "p".into() };
    for id in ["sketch.constraint.horizontal", "sketch.constraint.vertical"] {
        let spec = crate::find_command(id).unwrap();
        s.selection = vec![line.clone()];
        assert_eq!(spec.for_selection(&s), Some(json!({"line": "l1"})), "{id}");
        s.selection = vec![point.clone(), line.clone()];
        assert_eq!(spec.for_selection(&s), Some(json!({"points": ["p", {"midpoint": "l1"}]})), "{id}");
        s.selection = vec![point.clone(), crate::Sel::SketchPoint { id: "l1.start".into() }];
        assert_eq!(spec.for_selection(&s), Some(json!({"points": ["p", "l1.start"]})), "{id}");
    }
    // The vertical one runs on the point and line: the point goes above the line's middle.
    s.selection = vec![point, line];
    let p = crate::find_command("sketch.constraint.vertical").unwrap().for_selection(&s).unwrap();
    run(&mut s, "sketch.constraint.vertical", p);
    let sk = sketch(&s);
    let at = sk.point(sk.resolve_point("p").unwrap()).unwrap();
    let a = sk.point(sk.resolve_point("l1.start").unwrap()).unwrap();
    let b = sk.point(sk.resolve_point("l1.end").unwrap()).unwrap();
    assert!((at.x - (a.x + b.x) / 2.0).abs() < 1e-6, "{at:?} {a:?} {b:?}");
}

/// Two points and an origin axis, selected in any order, take Symmetry about the axis: the
/// sketch's own `x` / `y` it lies along. An axis that isn't one of them, or whose `x` / `y` id a
/// curve of the sketch has, goes in as its reference, which the command projects (#24314).
#[test]
fn symmetry_takes_two_points_and_an_origin_axis_from_the_selection() {
    use crate::Sel;
    let spec = crate::find_command("sketch.constraint.symmetry").unwrap();
    let axis = |name: &str| Sel::Axis { name: name.into(), feature: None };
    let point = |id: &str| Sel::SketchPoint { id: id.into() };
    let mut s = new_sketch();
    run(&mut s, "sketch.point", json!({"point": [10, 5], "id": "p"}));
    run(&mut s, "sketch.point", json!({"point": [-12, -3], "id": "q"}));
    for (name, line) in [("Y", "y"), ("X", "x")] {
        for order in [[0, 1, 2], [0, 2, 1], [2, 0, 1]] {
            let picks = [point("p"), point("q"), axis(name)];
            s.selection = order.iter().map(|i| picks[*i].clone()).collect();
            assert_eq!(spec.for_selection(&s), Some(json!({"a": "p", "b": "q", "line": line})), "{name} {order:?}");
        }
    }
    s.selection = vec![point("p"), point("q"), axis("Y")];
    let params = spec.for_selection(&s).unwrap();
    run(&mut s, "sketch.constraint.symmetry", params);
    let sk = sketch(&s);
    let at = |id: &str| sk.point(sk.resolve_point(id).unwrap()).unwrap();
    let (p, q) = (at("p"), at("q"));
    assert!((p.x + q.x).abs() < 1e-6 && (p.y - q.y).abs() < 1e-6, "mirrored in the Y axis: {p:?} {q:?}");
    // The Z axis runs through an XY sketch, not along it.
    s.selection = vec![point("p"), point("q"), axis("Z")];
    assert_eq!(spec.for_selection(&s), Some(json!({"a": "p", "b": "q", "line": {"axis": "Z"}})));
    // A construction axis called `Z` is not the origin's.
    s.selection = vec![point("p"), point("q"), Sel::Axis { name: "Z".into(), feature: Some(7) }];
    assert_eq!(spec.for_selection(&s), None);

    // In an XZ sketch the Z axis is the sketch's own y.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ"}));
    run(&mut s, "sketch.point", json!({"point": [10, 5], "id": "p"}));
    run(&mut s, "sketch.point", json!({"point": [-12, -3], "id": "q"}));
    s.selection = vec![axis("Z"), point("p"), point("q")];
    assert_eq!(spec.for_selection(&s), Some(json!({"a": "p", "b": "q", "line": "y"})));

    // A sketch 10 above XY: the Y axis lies outside it.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 10}));
    run(&mut s, "sketch.point", json!({"point": [10, 5], "id": "p"}));
    run(&mut s, "sketch.point", json!({"point": [-12, -3], "id": "q"}));
    s.selection = vec![point("p"), point("q"), axis("Y")];
    assert_eq!(spec.for_selection(&s), Some(json!({"a": "p", "b": "q", "line": {"axis": "Y"}})));

    // A line with the id `y`: the command would read `y` as that line, so the axis goes in as its
    // reference. q goes to p mirrored in the axis (-10, 5), not in the line at x = 30 (50, 5).
    let mut s = new_sketch();
    run(&mut s, "sketch.point", json!({"point": [10, 5], "id": "p"}));
    run(&mut s, "sketch.point", json!({"point": [-12, -3], "id": "q"}));
    run(&mut s, "sketch.line", json!({"points": [[30, 0], [30, 10]], "ids": ["y"]}));
    s.selection = vec![point("p"), point("q"), axis("Y")];
    let params = spec.for_selection(&s).unwrap();
    assert_eq!(params, json!({"a": "p", "b": "q", "line": {"axis": "Y"}}));
    run(&mut s, "sketch.constraint.symmetry", params);
    let sk = sketch(&s);
    let q = sk.point(sk.resolve_point("q").unwrap()).unwrap();
    assert!((q.x + 10.0).abs() < 1e-6 && (q.y - 5.0).abs() < 1e-6, "mirrored in the Y axis: {q:?}");
}

/// Pre-selecting an external model edge/vertex or another sketch's curve/point alongside active
/// sketch geometry produces constraint parameters that project the external entity in one undo
/// step (#25898). Selecting external entities alone never produces a constraint.
#[test]
fn constraints_project_preselected_external_edges_and_vertices() {
    use crate::Sel;
    use solidcraft_kernel::api::record::Vec3;

    // A 40x30x20 box ([0..40] x [0..30] x [0..20]) with a sketch on its top face (z = 20) plus an
    // earlier reference sketch.
    let setup = || -> (Session, Sel, Sel, Sel, Sel, u64) {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "name": "Box"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 20}));
        let earlier = s.active_sketch.unwrap();
        run(&mut s, "sketch.line", json!({"points": [[5, -10], [25, -10]], "ids": ["ref_l"], "infer": false}));
        run(&mut s, "sketch.point", json!({"point": [12, -10], "id": "ref_p"}));
        run(&mut s, "sketch.finish", json!({}));

        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 20}));
        run(&mut s, "sketch.line", json!({"points": [[5, 5], [15, 9]], "ids": ["l1"], "infer": false}));
        run(&mut s, "sketch.line", json!({"points": [[22, 6], [27, 13]], "ids": ["l2"], "infer": false}));
        run(&mut s, "sketch.circle.center", json!({"center": [15, 12], "radius": 4, "ids": ["c1"]}));
        run(&mut s, "sketch.point", json!({"point": [10, 18], "id": "p1"}));
        run(&mut s, "sketch.point", json!({"point": [14, 10], "id": "p2"}));

        let top_edge = Sel::Edge { body: "Box".into(), index: 0, point: Vec3::new(20.0, 30.0, 20.0) };
        let corner_vertex = Sel::Vertex { body: "Box".into(), point: Vec3::new(40.0, 30.0, 20.0) };
        let ext_curve = Sel::ExternalSketchCurve { sketch: earlier, id: "ref_l".into() };
        let ext_point = Sel::ExternalSketchPoint { sketch: earlier, id: "ref_p".into() };
        (s, top_edge, corner_vertex, ext_curve, ext_point, earlier)
    };

    let curve = |id: &str| Sel::SketchCurve { id: id.into(), sketch: None };
    let point = |id: &str| Sel::SketchPoint { id: id.into() };

    // External entities alone never produce constraint parameters.
    let (mut s, edge, vertex, ext_curve, ext_point, earlier) = setup();
    let other_edge = Sel::Edge { body: "Box".into(), index: 1, point: Vec3::new(40.0, 15.0, 20.0) };
    let other_vertex = Sel::Vertex { body: "Box".into(), point: Vec3::new(0.0, 30.0, 20.0) };
    for cmd in [
        "sketch.constraint.coincident",
        "sketch.constraint.parallel",
        "sketch.constraint.perpendicular",
        "sketch.constraint.collinear",
        "sketch.constraint.equal",
        "sketch.constraint.tangent",
        "sketch.constraint.concentric",
        "sketch.constraint.midpoint",
        "sketch.constraint.horizontal_vertical",
        "sketch.constraint.horizontal",
        "sketch.constraint.vertical",
        "sketch.constraint.curvature",
        "sketch.constraint.symmetry",
        "sketch.constraint.fix",
    ] {
        let spec = crate::find_command(cmd).unwrap();
        for external_only in [
            vec![edge.clone()],
            vec![edge.clone(), other_edge.clone()],
            vec![vertex.clone(), other_vertex.clone()],
            vec![ext_curve.clone(), edge.clone()],
            vec![ext_point.clone(), vertex.clone()],
            vec![edge.clone(), other_edge.clone(), ext_curve.clone()],
        ] {
            s.selection = external_only;
            assert_eq!(spec.for_selection(&s), None, "{cmd} must not accept external-only selection");
        }
    }
    // Fix never accepts an external entity even when mixed with a sketch entity.
    s.selection = vec![curve("l1"), edge.clone()];
    assert_eq!(crate::find_command("sketch.constraint.fix").unwrap().for_selection(&s), None);

    // Every constraint accepts pre-selected external geometry alongside active sketch geometry
    // and applies cleanly via `execute`.
    let cases: Vec<(&str, Vec<Sel>)> = vec![
        ("sketch.constraint.coincident", vec![point("p1"), edge.clone()]),
        ("sketch.constraint.coincident", vec![edge.clone(), point("p1")]),
        ("sketch.constraint.coincident", vec![point("p1"), vertex.clone()]),
        ("sketch.constraint.coincident", vec![curve("l1"), edge.clone()]),
        ("sketch.constraint.coincident", vec![point("p1"), ext_curve.clone()]),
        ("sketch.constraint.coincident", vec![point("p1"), ext_point.clone()]),
        ("sketch.constraint.parallel", vec![curve("l1"), edge.clone()]),
        ("sketch.constraint.parallel", vec![edge.clone(), curve("l1")]),
        ("sketch.constraint.parallel", vec![curve("l1"), Sel::SketchCurve { id: "ref_l".into(), sketch: Some(earlier) }]),
        ("sketch.constraint.perpendicular", vec![curve("l1"), edge.clone()]),
        ("sketch.constraint.collinear", vec![curve("l1"), edge.clone()]),
        ("sketch.constraint.equal", vec![curve("l1"), edge.clone()]),
        ("sketch.constraint.equal", vec![curve("l1"), curve("l2"), edge.clone()]),
        ("sketch.constraint.tangent", vec![curve("c1"), edge.clone()]),
        ("sketch.constraint.concentric", vec![curve("c1"), vertex.clone()]),
        ("sketch.constraint.midpoint", vec![point("p1"), edge.clone()]),
        ("sketch.constraint.midpoint", vec![curve("l1"), edge.clone()]),
        ("sketch.constraint.horizontal_vertical", vec![point("p1"), vertex.clone()]),
        ("sketch.constraint.horizontal", vec![point("p1"), vertex.clone()]),
        ("sketch.constraint.vertical", vec![point("p1"), ext_point.clone()]),
        ("sketch.constraint.horizontal", vec![point("p1"), ext_curve.clone()]),
        ("sketch.constraint.vertical", vec![point("p1"), edge.clone()]),
        ("sketch.constraint.horizontal_vertical", vec![point("p1"), ext_curve.clone()]),
        ("sketch.constraint.symmetry", vec![point("p1"), point("p2"), edge.clone()]),
        ("sketch.constraint.symmetry", vec![point("p1"), edge.clone(), point("p2")]),
        ("sketch.constraint.symmetry", vec![edge.clone(), point("p1"), point("p2")]),
    ];
    for (cmd, sel) in cases {
        let (mut s, _, _, _, _, _) = setup();
        let links_before = sketch(&s).links.len();
        s.selection = sel.clone();
        let params = crate::find_command(cmd).unwrap().for_selection(&s).unwrap_or_else(|| panic!("{cmd} rejected {sel:?}"));
        run(&mut s, cmd, params);
        let sk = sketch(&s);
        assert!(sk.links.len() > links_before, "{cmd} should project external selection into the sketch");
        assert!(!sk.constraints.is_empty(), "{cmd} should add a constraint");
    }

    // Concentric with a circular external edge on a cylinder.
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 20, "name": "Cyl"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 20}));
    run(&mut s, "sketch.circle.center", json!({"center": [3, 4], "radius": 5, "ids": ["c1"]}));
    let rim = Sel::Edge { body: "Cyl".into(), index: 0, point: Vec3::new(10.0, 0.0, 20.0) };
    s.selection = vec![curve("c1"), rim];
    let params = crate::find_command("sketch.constraint.concentric").unwrap().for_selection(&s).unwrap();
    run(&mut s, "sketch.constraint.concentric", params);
    let centre = at(&s, "c1.center");
    assert!(centre.dist(Vec2::ZERO) < 1e-6, "circle moved onto cylinder axis: {centre:?}");

    // Curvature (G2) between an active spline and an external edge meeting at an endpoint:
    // projection creates a distinct point index, so Smooth ties the endpoints and solves cleanly.
    let (mut s, edge, _, _, _, _) = setup();
    let sp = ids(&run(&mut s, "sketch.spline.control_point", json!({"points": [[0, 30], [-5, 32], [-10, 36], [-15, 45]]}))["curves"])[0].clone();
    s.selection = vec![curve(&sp), edge];
    let params = crate::find_command("sketch.constraint.curvature").unwrap().for_selection(&s).unwrap();
    let res = run(&mut s, "sketch.constraint.curvature", params);
    assert_eq!(res["sketch"]["solved"], true, "{res}");
    let sk = sketch(&s);
    assert!(sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Smooth { .. })));
    assert!(sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Coincident { .. })));
    // G2 to the horizontal edge y = 30 brings the spline's first two interior control points onto y = 30.
    let c = sk.curves.iter().find(|c| c.id == sp).unwrap();
    if let solidcraft_sketch::CurveKind::Spline { pts, .. } = &c.kind {
        for &pi in &pts[..3] {
            let pt = sk.point(pi).unwrap();
            assert!((pt.y - 30.0).abs() < 1e-4, "G2 should flatten spline onto y=30: {pt:?}");
        }
    } else {
        panic!("expected spline");
    }
}

/// A search that has used `trials` of its solves.
fn search(trials: usize) -> super::Search {
    super::Search { trials, max_trials: super::MAX_TRIALS, judged: 0, total: 0, stopped: false }
}

/// At the limit of solves a group's count is not handed to a half that nobody judged: it would
/// keep both sizes of one circle and report the other's freedom as gone (#40053).
#[test]
fn dimensions_left_unjudged_at_the_limit_of_solves_are_not_kept() {
    let mut s = new_sketch();
    run(&mut s, "sketch.circle.center", json!({"center": [0, 20], "radius": 5}));
    run(&mut s, "sketch.circle.center", json!({"center": [30, 20], "radius": 7}));
    let sk = sketch(&s);
    let circles: Vec<usize> = (0..sk.curves.len()).filter(|i| matches!(sk.curves[*i].kind, CurveKind::Circle { .. })).collect();
    let group = [
        (0, ConstraintKind::Diameter { c: circles[1], value: 14.0 }),
        (1, ConstraintKind::Diameter { c: circles[0], value: 10.0 }),
        (2, ConstraintKind::Radius { c: circles[0], value: 5.0 }),
    ];
    let dof = solidcraft_sketch::solve(&mut sk.clone()).dof;
    let kept = |trials: usize| {
        let mut dims = super::MeasuredDims { sk: sk.clone(), free: dof, touching: 0, search: search(trials), kept: Vec::new() };
        dims.keep(&group, None);
        (dims.kept.iter().map(|(at, _)| *at).collect::<Vec<_>>(), dims.free)
    };
    assert_eq!(kept(0), (vec![0, 1], dof - 2));
    assert_eq!(kept(super::MAX_TRIALS - 1), (vec![], dof));
}

/// Wherever the limit of solves is met, the freedom counted is what a fresh solve of the sketch
/// with the kept dimensions finds.
#[test]
fn the_freedom_left_is_right_wherever_the_limit_of_solves_is_met() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [30, 4], [26, 25], [-3, 19]], "closed": true, "infer": false}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [50, 0], "p1": [80, 20]}));
    let sk = sketch(&s);
    let group: Vec<(usize, ConstraintKind)> = sk
        .curves
        .iter()
        .enumerate()
        .filter_map(|(i, c)| match c.kind {
            CurveKind::Line { a, b } => {
                let (p, q) = (sk.point(a)?, sk.point(b)?);
                Some([
                    (2 * i, ConstraintKind::Distance { p: a, q: b, value: p.dist(q) }),
                    (2 * i + 1, ConstraintKind::Length { l: i, value: p.dist(q) }),
                ])
            }
            _ => None,
        })
        .flatten()
        .collect();
    let dof = solidcraft_sketch::solve(&mut sk.clone()).dof;
    let judge = |trials: usize| {
        let mut dims = super::MeasuredDims { sk: sk.clone(), free: dof, touching: 0, search: search(trials), kept: Vec::new() };
        dims.keep(&group, None);
        let (_, fresh) = super::solved_with(&sk, dims.kept.iter().map(|(_, k)| k)).unwrap();
        assert_eq!(dims.free, fresh.dof, "{} solves", super::MAX_TRIALS - trials);
        (dims.kept.len(), dims.search.trials - trials)
    };
    let (all, needed) = judge(0);
    assert!(all == 6 && needed > 2, "{all} {needed}");
    for solves in 0..=needed {
        let (kept, _) = judge(super::MAX_TRIALS - solves);
        assert!(kept <= all, "{solves}: {kept}");
    }
}

#[test]
fn cut_with_nothing_selected_names_itself_and_points_to_trim() {
    let mut s = Session::default();
    s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
    s.execute("sketch.line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
    s.execute("select.clear", &json!({})).unwrap();
    let said = s.execute("sketch.cut", &json!({})).unwrap_err().to_string();
    assert!(said.starts_with("Cut: select") && said.contains("Trim") && !said.contains("sketch.copy"), "{said}");
}

#[test]
fn tangent_on_line_ending_on_two_equal_circles_succeeds_for_vertical_horizontal_and_angled() {
    // Vertical (exact #41510 repro), horizontal, and 30°-rotated cases.
    for (angle, orient_cmd, orient_params, label) in [
        (0.0_f64, "sketch.constraint.vertical", json!({"line": "l1"}), "vertical"),
        (std::f64::consts::FRAC_PI_2, "sketch.constraint.horizontal", json!({"line": "l1"}), "horizontal"),
        (30.0_f64.to_radians(), "sketch.dimension", json!({"entities": ["l1"], "type": "angle", "value": "-60 deg"}), "30deg"),
    ] {
        let rot = |x: f64, y: f64| -> [f64; 2] {
            let (s, c) = cad_geom::det::sin_cos(angle);
            [x * c - y * s, x * s + y * c]
        };
        let mut s = new_sketch();
        run(&mut s, "sketch.circle.center", json!({"center": rot(0.0, 0.0), "radius": 5, "id": "c1"}));
        run(&mut s, "sketch.circle.center", json!({"center": rot(0.0, -20.0), "radius": 5, "id": "c2"}));
        run(&mut s, "sketch.constraint.fix", json!({"entities": ["c1", "c2"]}));
        run(&mut s, "sketch.line", json!({"points": [rot(-4.0, -3.0), rot(-4.0, -23.0)], "ids": ["l1"]}));
        run(&mut s, orient_cmd, orient_params);
        run(&mut s, "sketch.constraint.coincident", json!({"a": "l1.start", "b": "c1"}));
        run(&mut s, "sketch.constraint.coincident", json!({"a": "l1.end", "b": "c2"}));
        let tan = run(&mut s, "sketch.constraint.tangent", json!({"a": "l1", "b": "c1"}));
        assert_eq!(tan["sketch"]["solved"], true, "{label}: {tan}");
        assert_eq!(tan["sketch"]["dof"], 0, "{label}: {tan}");
        assert_ne!(tan["redundant"], json!(true), "{label}: {tan}");

        let insp = run(&mut s, "sketch.inspect", json!({}));
        let pts = insp["points"].as_array().unwrap();
        let find_pt = |id: &str| pts.iter().find(|p| p["id"] == id).unwrap();
        let p_start = find_pt("l1.start");
        let p_end = find_pt("l1.end");
        assert_eq!(p_start["fully_constrained"], true, "{label}: {p_start}");
        assert_eq!(p_end["fully_constrained"], true, "{label}: {p_end}");
        let exp_start = rot(-5.0, 0.0);
        let exp_end = rot(-5.0, -20.0);
        let got_start = p_start["at"].as_array().unwrap();
        let got_end = p_end["at"].as_array().unwrap();
        assert!(
            (got_start[0].as_f64().unwrap() - exp_start[0]).abs() < 1e-6 && (got_start[1].as_f64().unwrap() - exp_start[1]).abs() < 1e-6,
            "{label}: {got_start:?} vs {exp_start:?}"
        );
        assert!(
            (got_end[0].as_f64().unwrap() - exp_end[0]).abs() < 1e-6 && (got_end[1].as_f64().unwrap() - exp_end[1]).abs() < 1e-6,
            "{label}: {got_end:?} vs {exp_end:?}"
        );

        // The line is tangent to the second circle already, but its end there is held only by the
        // touch: the Tangent holds it firmly, so it is not redundant (#43751). Once more, it is.
        let tan2 = run(&mut s, "sketch.constraint.tangent", json!({"a": "l1", "b": "c2"}));
        assert_eq!(tan2["sketch"]["dof"], 0, "{label}: {tan2}");
        assert_ne!(tan2["redundant"], json!(true), "{label}: {tan2}");
        let again = run(&mut s, "sketch.constraint.tangent", json!({"a": "l1", "b": "c2"}));
        assert_eq!(again["redundant"], json!(true), "{label}: {again}");
    }

    // Reverse order (Tangent before second Coincident) also succeeds with dof 0 and is not redundant.
    let mut s = new_sketch();
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5, "id": "c1"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, -20], "radius": 5, "id": "c2"}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["c1", "c2"]}));
    run(&mut s, "sketch.line", json!({"points": [[-4, -3], [-4, -25]], "ids": ["l1"]}));
    run(&mut s, "sketch.constraint.vertical", json!({"line": "l1"}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "l1.start", "b": "c1"}));
    run(&mut s, "sketch.constraint.tangent", json!({"a": "l1", "b": "c1"}));
    let coinc2 = run(&mut s, "sketch.constraint.coincident", json!({"a": "l1.end", "b": "c2"}));
    assert_eq!(coinc2["sketch"]["solved"], true, "{coinc2}");
    assert_eq!(coinc2["sketch"]["dof"], 0, "{coinc2}");
    assert_ne!(coinc2["redundant"], json!(true), "{coinc2}");

    // Genuinely impossible second circle (smaller radius r2 = 3) is still refused as over-constrained.
    let mut s = new_sketch();
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5, "id": "c1"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, -20], "radius": 3, "id": "c2"}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["c1", "c2"]}));
    run(&mut s, "sketch.line", json!({"points": [[-4, -3], [-4, -21]], "ids": ["l1"]}));
    run(&mut s, "sketch.constraint.vertical", json!({"line": "l1"}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "l1.start", "b": "c1"}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "l1.end", "b": "c2"}));
    let err = s.execute("sketch.constraint.tangent", &json!({"a": "l1", "b": "c1"})).unwrap_err().to_string();
    assert!(err.contains("conflicts with") || err.contains("over-constrain"), "{err}");

    // DistanceX = 5 on a point already at (5, 0) on a fixed circle (0, 0) r=5 succeeds with dof 0.
    let mut s = new_sketch();
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5, "id": "c1"}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["c1"]}));
    run(&mut s, "sketch.point", json!({"point": [5, 0], "id": "p1"}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "p1", "b": "c1"}));
    let dim = run(&mut s, "sketch.dimension", json!({"entities": ["origin", "p1"], "type": "distance_x", "value": 5}));
    assert_eq!(dim["sketch"]["solved"], true, "{dim}");
    assert_eq!(dim["sketch"]["dof"], 0, "{dim}");
}

/// #7705: a construction or origin plane among a constraint's operands stands for the line where
/// it cuts the sketch. A plane parallel to the sketch has no such line and is refused, with
/// nothing changed.
#[test]
fn a_plane_is_a_constraint_operand_for_the_line_where_it_cuts_the_sketch() {
    let mut s = Session::default();
    run(&mut s, "construct.plane.offset", json!({"base": "YZ", "offset": 10, "name": "Side"}));
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 5, "name": "Above"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[3, 4], [30, 9]], "infer": false, "ids": ["l"]}));
    let at = |s: &Session, id: &str| {
        let sk = sketch(s);
        sk.point(sk.resolve_point(id).unwrap()).unwrap()
    };
    let before = s.doc.to_json();
    let refused = s.execute("sketch.constraint.coincident", &json!({"a": "l.start", "b": {"plane": "Above"}})).unwrap_err().to_string();
    assert!(refused.contains("Above") || refused.contains("parallel"), "{refused}");
    assert_eq!(s.doc.to_json(), before, "a refusal changes nothing");
    run(&mut s, "sketch.constraint.coincident", json!({"a": "l.start", "b": {"plane": "Side"}}));
    assert!((at(&s, "l.start").x - 10.0).abs() < 1e-9);
    run(&mut s, "sketch.constraint.parallel", json!({"a": "l", "b": {"plane": "XZ"}}));
    assert!((at(&s, "l.start").y - at(&s, "l.end").y).abs() < 1e-9);
    // Either pick may be the plane, and moving it takes the held point along.
    run(&mut s, "timeline.edit", json!({"feature": "Side", "set": {"plane.distance": "12"}}));
    assert!((at(&s, "l.start").x - 12.0).abs() < 1e-9);
}
