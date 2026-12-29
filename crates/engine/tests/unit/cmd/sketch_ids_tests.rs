//! Every command that adds sketch geometry returns `created: {points, curves, constraints,
//! dimensions}` with the real ids of what it added, so a script can dimension and constrain the
//! new geometry right away; ids are never reused after a delete.

use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;
use solidcraft_math::det::DetMath;
use solidcraft_sketch::{CurveKind, Sketch};
use solidcraft_values::Vec3;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn strs(v: &Value) -> Vec<String> {
    v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default()
}

fn sketch(s: &Session) -> Sketch {
    s.doc.sketch(s.active_sketch.unwrap()).unwrap().clone()
}

fn new_sketch() -> Session {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    s
}

#[test]
fn named_3d_segments_keep_their_endpoints_when_the_route_grows() {
    for extra in [false, true] {
        let mut s = crate::schema::tests::session_at(crate::schema::ParamCheck::Strict);
        run(&mut s, "sketch.create3d", json!({"name":"Route"}));
        if extra {
            run(&mut s, "sketch.line3d", json!({"points":[[-5,0,0],[0,0,0]]}));
        }
        let lines = run(&mut s, "sketch.line3d", json!({"points":[[0,0,0],[10,0,0],[10,0,20]],"ids":["base","post"]}));
        assert_eq!(lines["curves"], json!(["base", "post"]));
        assert_eq!(lines["created"]["wires"], lines["curves"]);
        let arc = run(&mut s, "sketch.arc3d", json!({"start":[10,0,20],"through":[15,0,25],"end":[20,0,20],"id":"bend"}));
        assert_eq!(arc["curves"], json!(["bend"]));
        assert_eq!(arc["created"]["wires"], arc["curves"]);
        let sk = sketch(&s);
        let post = &sk.wires[sk.wire_index("post").unwrap()];
        assert_eq!(post.fit, [Vec3::new(10.0, 0.0, 0.0), Vec3::new(10.0, 0.0, 20.0)]);
        assert!(sk.wires[sk.wire_index("bend").unwrap()].arc.is_some());
        assert_eq!(sk.wire_point_at(&sk.wire_point("post.end").unwrap()), Some(Vec3::new(10.0, 0.0, 20.0)));
        assert_eq!(sk.wire_point_at(&sk.wire_point("bend.through").unwrap()), Some(Vec3::new(15.0, 0.0, 25.0)));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "frame.member", json!({"sketch":"Route","lines":["post"],"profile":{"kind":"bar","width":2,"height":2}}));
        let state = s.model.state();
        assert_eq!(state.bodies.len(), 1);
        let bounds = state.bodies[0].body.exact_bounds().unwrap();
        // A 2 mm square bar centred on the post runs from z = 0 to z = 20.
        assert!(bounds.min.dist(Vec3::new(9.0, -1.0, 0.0)) < 1e-6);
        assert!(bounds.max.dist(Vec3::new(11.0, 1.0, 20.0)) < 1e-6);
    }
}

#[test]
fn named_3d_lines_share_the_sketch_namespace_and_refusals_are_atomic() {
    let mut s = crate::session();
    run(&mut s, "sketch.create3d", json!({}));
    let lines = run(&mut s, "sketch.line3d", json!({"points":[[0,0,0],[10,0,0],[10,0,20]],"ids":["w1"]}));
    assert_eq!(lines["curves"], json!(["w1", "w2"]));
    let before = sketch(&s);
    for ids in [vec!["x", "x"], vec!["x", "w2"], vec!["x", "y", "z"], vec![""], vec!["x.end"], vec!["x:2"], vec!["x@1"], vec!["x|y"], vec!["x y"]] {
        assert!(s.execute("sketch.line3d", &json!({"points":[[0,1,0],[1,1,0],[2,1,0]],"ids":ids})).is_err());
        assert_eq!(sketch(&s), before);
    }
    let arc = |id: &str| json!({"start":[10,0,20],"through":[15,0,25],"end":[20,0,20],"id":id});
    let duplicate = s.execute("sketch.arc3d", &arc("w1")).unwrap_err();
    assert!(duplicate.to_string().contains("duplicate id"), "{duplicate}");
    assert_eq!(sketch(&s), before);
    assert!(s.execute("sketch.arc3d", &arc("bend.through")).is_err());
    assert_eq!(sketch(&s), before);
}

/// The ids in `r.created` exist in the active sketch, and each curve and point takes a
/// dimension (driven, so it never conflicts) and a fix right away. `before`: the sketch before
/// the command. Returns `created`.
fn check(s: &mut Session, cmd: &str, r: &Value, before: &Sketch) -> Value {
    let c = r.get("created").cloned().unwrap_or_else(|| panic!("{cmd}: no `created` in {r}"));
    for k in ["points", "curves", "constraints", "dimensions"] {
        assert!(c[k].is_array(), "{cmd}: created.{k} in {c}");
    }
    let sk = sketch(s);
    let curves = strs(&c["curves"]);
    let points = strs(&c["points"]);
    assert!(!curves.is_empty() || !points.is_empty() || c.get("wires").is_some(), "{cmd}: nothing created: {c}");
    for id in &points {
        assert!(sk.point_index(id).is_some(), "{cmd}: point {id} not in the sketch");
        assert_ne!(id, "origin", "{cmd}");
    }
    for id in strs(&c["constraints"]).iter().chain(&strs(&c["dimensions"])) {
        // 3D constraints (#10608) are constraints too.
        assert!(
            sk.constraints.iter().any(|k| &k.id == id) || sk.wire_constraints.iter().any(|k| &k.id == id),
            "{cmd}: constraint {id} not in the sketch"
        );
    }
    for id in strs(&c["dimensions"]) {
        assert!(sk.constraints.iter().any(|k| k.id == id && k.kind.is_dimension()), "{cmd}: {id} is not a dimension");
    }
    for id in strs(&c.get("wires").cloned().unwrap_or_default()) {
        assert!(sk.wire_index(&id).is_some(), "{cmd}: wire {id} not in the sketch");
    }
    // The new curves in the command's own list (where it has one) are in `created`.
    let wires = strs(&c.get("wires").cloned().unwrap_or_default());
    for id in strs(&r["curves"]) {
        let old = before.curve_index(&id).is_some() || before.wire_index(&id).is_some();
        assert!(old || curves.contains(&id) || wires.contains(&id), "{cmd}: returned curve {id} missing from created {c}");
    }
    for id in curves.iter().chain(&points) {
        assert!(before.curve_index(id).is_none() && before.point_index(id).is_none(), "{cmd}: {id} is not new");
    }
    for id in &curves {
        let i = sk.curve_index(id).unwrap_or_else(|| panic!("{cmd}: curve {id} not in the sketch"));
        let measurable = matches!(sk.curves[i].kind, CurveKind::Line { .. } | CurveKind::Circle { .. } | CurveKind::Arc { .. });
        if measurable {
            run(s, "sketch.dimension", json!({"entities": [id], "driven": true}));
        }
        run(s, "sketch.constraint.fix", json!({"entity": id, "fixed": true}));
        run(s, "edit.undo", json!({}));
        if measurable {
            run(s, "edit.undo", json!({}));
        }
    }
    for id in &points {
        run(s, "sketch.dimension", json!({"entities": [id, "origin"], "driven": true}));
        run(s, "edit.undo", json!({}));
    }
    c
}

/// Run `cmd` in `s` and check what it reports.
fn made(s: &mut Session, cmd: &str, p: Value) -> Value {
    let before = sketch(s);
    let r = run(s, cmd, p);
    check(s, cmd, &r, &before)
}

#[test]
fn drawing_commands_return_the_ids_they_create() {
    let cases: Vec<(&str, Value)> = vec![
        ("sketch.line", json!({"points": [[0, 0], [10, 0], [10, 5]]})),
        ("sketch.rectangle.two_point", json!({"p0": [1, 1], "p1": [21, 15]})),
        ("sketch.rectangle.three_point", json!({"p0": [0, 0], "p1": [20, 5], "p2": [18, 15]})),
        ("sketch.rectangle.center", json!({"center": [3, 2], "corner": [13, 9]})),
        ("sketch.circle.center", json!({"center": [5, 5], "diameter": 8})),
        ("sketch.circle.two_point", json!({"p0": [0, 0], "p1": [10, 0]})),
        ("sketch.circle.three_point", json!({"p0": [0, 0], "p1": [10, 0], "p2": [5, 6]})),
        ("sketch.arc.three_point", json!({"start": [0, 0], "end": [10, 0], "through": [5, 4]})),
        ("sketch.arc.center_point", json!({"center": [0, 0], "start": [10, 0], "end": [0, 10]})),
        ("sketch.polygon.inscribed", json!({"center": [0, 0], "radius": 10, "sides": 6})),
        ("sketch.polygon.circumscribed", json!({"center": [0, 0], "radius": 10, "sides": 5})),
        ("sketch.polygon.edge", json!({"p0": [0, 0], "p1": [10, 0], "sides": 4})),
        ("sketch.slot.center_to_center", json!({"p0": [0, 0], "p1": [20, 0], "width": 6})),
        ("sketch.slot.overall", json!({"p0": [0, 0], "p1": [20, 0], "width": 6})),
        ("sketch.slot.center_point", json!({"center": [0, 0], "end": [10, 0], "width": 4})),
        ("sketch.slot.arc_three_point", json!({"start": [0, 0], "through": [10, 5], "end": [20, 0], "width": 3})),
        ("sketch.slot.arc_center", json!({"center": [0, 0], "start": [10, 0], "end": [0, 10], "width": 3})),
        ("sketch.point", json!({"point": [3, 4]})),
        ("sketch.line.midpoint", json!({"mid": [0, 0], "end": [10, 5]})),
        ("sketch.ellipse", json!({"center": [0, 0], "major": [10, 0], "minor_radius": 4})),
        ("sketch.spline.fit_point", json!({"points": [[0, 0], [5, 5], [10, 0]]})),
        ("sketch.spline.fit_point", json!({"points": [[0, 0], [5, 5], [10, 0]], "periodic": true})),
        ("sketch.spline.control_point", json!({"points": [[0, 0], [5, 5], [10, 0], [15, 5]]})),
        ("sketch.spline.control_point_5", json!({"points": [[0, 0], [3, 5], [6, 0], [9, 5], [12, 0], [15, 5]]})),
        ("sketch.conic", json!({"start": [0, 0], "end": [10, 0], "apex": [5, 6]})),
        ("sketch.text", json!({"text": "IT", "at": [0, 0], "height": 10})),
    ];
    for (cmd, p) in cases {
        let mut s = new_sketch();
        made(&mut s, cmd, p);
    }
}

#[test]
fn drawn_ids_take_driving_dimensions_and_constraints() {
    let mut s = new_sketch();
    let c = made(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "connect": false}));
    let l = strs(&c["curves"]);
    let pts = strs(&c["points"]);
    assert_eq!((l.len(), pts.len()), (1, 2), "{c}");
    run(&mut s, "sketch.constraint.coincident", json!({"a": pts[0], "b": "origin"}));
    run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": l[0]}));
    let d = run(&mut s, "sketch.dimension", json!({"entities": [l[0]], "value": 30}));
    assert_eq!(strs(&d["created"]["dimensions"]).len(), 1, "{d}");
    let sk = sketch(&s);
    let end = sk.point(sk.point_index(&pts[1]).unwrap()).unwrap();
    assert!((end.x - 30.0).abs() < 1e-6 && end.y.abs() < 1e-6, "{end:?}");

    let c = made(&mut s, "sketch.circle.center", json!({"center": [50, 0], "radius": 4}));
    let circle = strs(&c["curves"]);
    run(&mut s, "sketch.dimension", json!({"entities": [circle[0]], "type": "diameter", "value": 12}));
    let sk = sketch(&s);
    let i = sk.curve_index(&circle[0]).unwrap();
    assert!(matches!(sk.curves[i].kind, CurveKind::Circle { r, .. } if (r - 6.0).abs() < 1e-6));
}

#[test]
fn modify_commands_return_the_ids_they_create() {
    // Corner tools: an open L of two lines.
    for (cmd, extra) in [
        ("sketch.fillet", json!({"radius": 2})),
        ("sketch.chamfer.equal_distance", json!({"distance": 2})),
        ("sketch.chamfer.distance_angle", json!({"distance": 2, "angle": 40})),
        ("sketch.chamfer.two_distance", json!({"distance": 2, "distance2": 3})),
    ] {
        let mut s = new_sketch();
        let c = made(&mut s, "sketch.line", json!({"points": [[0, 10], [0, 0], [10, 0]]}));
        let l = strs(&c["curves"]);
        let mut p = extra;
        p["point"] = json!(format!("{}.end", l[0]));
        let c = made(&mut s, cmd, p);
        assert!(!strs(&c["curves"]).is_empty(), "{cmd}: {c}");
    }

    let mut s = new_sketch();
    let rect = strs(&made(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]}))["curves"]);
    let c = made(&mut s, "sketch.offset", json!({"curves": [rect[0]], "distance": 2, "side": [10, 5]}));
    assert_eq!(strs(&c["curves"]).len(), 4, "{c}");
    made(&mut s, "sketch.move", json!({"entities": [rect[0]], "translate": [0, -20], "copy": true}));
    made(&mut s, "sketch.pattern.rectangular", json!({"entities": [rect[2]], "count": 3, "spacing": 30}));
    let circle = strs(&made(&mut s, "sketch.circle.center", json!({"center": [100, 0], "radius": 2}))["curves"]);
    made(&mut s, "sketch.pattern.circular", json!({"entities": [circle[0]], "center": [90, 0], "count": 4}));
    let axis = strs(&made(&mut s, "sketch.line", json!({"points": [[200, -10], [200, 10]]}))["curves"]);
    let sm = strs(&made(&mut s, "sketch.circle.center", json!({"center": [190, 0], "radius": 2}))["curves"]);
    made(&mut s, "sketch.mirror", json!({"entities": [sm[0]], "line": axis[0]}));

    // Break and trim split a curve where another crosses it.
    let mut s = new_sketch();
    let h = strs(&made(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0]]}))["curves"]);
    made(&mut s, "sketch.line", json!({"points": [[10, -5], [10, 5]]}));
    made(&mut s, "sketch.break", json!({"curve": h[0], "at": [5, 0]}));
    let mut s = new_sketch();
    let h = strs(&made(&mut s, "sketch.line", json!({"points": [[0, 0], [30, 0]]}))["curves"]);
    made(&mut s, "sketch.line", json!({"points": [[10, -5], [10, 5]]}));
    made(&mut s, "sketch.line", json!({"points": [[20, -5], [20, 5]]}));
    made(&mut s, "sketch.trim", json!({"curve": h[0], "at": [15, 0]}));

    // Tangent tools and blends start from existing curves.
    let mut s = new_sketch();
    let l = strs(&made(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]]}))["curves"]);
    made(&mut s, "sketch.arc.tangent", json!({"start": format!("{}.end", l[0]), "end": [20, 10]}));
    let a = strs(&made(&mut s, "sketch.line", json!({"points": [[0, 30], [10, 30]]}))["curves"]);
    let b = strs(&made(&mut s, "sketch.line", json!({"points": [[20, 40], [30, 40]]}))["curves"]);
    made(&mut s, "sketch.blend_curve", json!({"a": format!("{}.end", a[0]), "b": format!("{}.start", b[0])}));
    let x = strs(&made(&mut s, "sketch.line", json!({"points": [[100, 0], [140, 0]], "connect": false}))["curves"]);
    let y = strs(&made(&mut s, "sketch.line", json!({"points": [[100, 0], [100, 40]], "connect": false}))["curves"]);
    made(&mut s, "sketch.circle.two_tangent", json!({"curves": [x[0], y[0]], "radius": 5, "near": [106, 4]}));
    let z = strs(&made(&mut s, "sketch.line", json!({"points": [[100, 40], [140, 40]], "connect": false}))["curves"]);
    made(&mut s, "sketch.circle.three_tangent", json!({"curves": [x[0], y[0], z[0]], "near": [120, 20]}));
}

#[test]
fn dimensioned_drawing_reports_its_geometry_and_driving_dimensions() {
    // The creator runs nested inside sketch.draw.dimensioned; `created` must still cover the
    // dimensions the wrapper adds afterwards, not just the nested creator's geometry.
    for (cmd, p, dims) in [
        ("sketch.line", json!({"points": [[0, 0], [5, 5]]}), json!({"length": 10, "angle": 45})),
        ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]}), json!({"width": 30, "height": 15})),
        ("sketch.circle.center", json!({"center": [0, 0], "radius": 3}), json!({"diameter": 12})),
        ("sketch.polygon.inscribed", json!({"center": [0, 0], "radius": 10, "sides": 6}), json!({"radius": 8})),
    ] {
        let mut s = new_sketch();
        let c = made(&mut s, "sketch.draw.dimensioned", json!({"command": cmd, "params": p, "dimensions": dims}));
        let n = dims.as_object().map_or(0, |d| d.len());
        assert_eq!(strs(&c["dimensions"]).len(), n, "{cmd}: {c}");
        assert!(!strs(&c["curves"]).is_empty(), "{cmd}: {c}");
    }
}

#[test]
fn breaking_an_offset_association_creates_nothing() {
    let mut s = new_sketch();
    let e = strs(&made(&mut s, "sketch.ellipse", json!({"center": [0, 0], "major": [10, 0], "minor_radius": 5, "connect": false}))["curves"]);
    let c = made(&mut s, "sketch.offset", json!({"curves": [e[0]], "distance": -1, "chain": false}));
    let out = strs(&c["curves"]);
    let r = run(&mut s, "sketch.offset.break", json!({"curve": out[0]}));
    let c = &r["created"];
    for k in ["points", "curves", "constraints", "dimensions"] {
        assert_eq!(c[k], json!([]), "{r}");
    }
}

#[test]
fn text_edits_and_imports_return_the_ids_they_create() {
    let mut s = new_sketch();
    let r = run(&mut s, "sketch.text", json!({"text": "I", "at": [0, 0], "height": 10}));
    check(&mut s, "sketch.text", &r, &Sketch::new());
    let before = sketch(&s);
    let link = r["link"].as_str().map(str::to_string).unwrap_or_else(|| panic!("{r}"));
    let r = run(&mut s, "sketch.edit_text", json!({"link": link, "text": "II"}));
    check(&mut s, "sketch.edit_text", &r, &before);

    let svg = r#"<svg width="40mm" height="40mm" viewBox="0 0 40 40"><path d="M0 0 H40 V40 H0 Z"/></svg>"#;
    let mut s = new_sketch();
    let c = made(&mut s, "sketch.insert_svg", json!({"text": svg}));
    assert_eq!(strs(&c["curves"]).len(), 4, "{c}");
    let dxf = run(&mut s, "sketch.export_dxf", json!({}))["dxf"].as_str().unwrap_or_default().to_string();
    let mut s = new_sketch();
    let c = made(&mut s, "sketch.insert_dxf", json!({"text": dxf}));
    assert_eq!(strs(&c["curves"]).len(), 4, "{c}");
}

#[test]
fn projections_and_3d_curves_return_the_ids_they_create() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 20, "width": 20, "height": 10}));
    let body = s.model.state().bodies.first().map(|b| b.name.clone()).unwrap_or_default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 5}));
    made(&mut s, "sketch.project", json!({"refs": [{"edge": [10, 0, 10]}]}));
    made(&mut s, "sketch.intersect", json!({"refs": [{"body": body}]}));
    made(&mut s, "sketch.include_3d", json!({"refs": [{"edge": [20, 10, 10]}]}));
    made(&mut s, "sketch.fit_curves_to_section", json!({"body": body}));
    made(&mut s, "sketch.isoparametric_curve", json!({"face": [10, 10, 10]}));

    let mut s = new_sketch();
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    let c = made(&mut s, "sketch.line3d", json!({"points": [[0, 0, 0], [0, 0, 10], [10, 0, 10]]}));
    assert_eq!(strs(&c["wires"]).len(), 2, "{c}");
    made(&mut s, "sketch.spline3d", json!({"points": [[0, 0, 0], [5, 5, 5], [10, 0, 10]]}));
    made(&mut s, "sketch.point3d", json!({"point": [5, 5, 5]}));
}

#[test]
fn a_new_sketch_reports_its_projected_face_edges() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 20, "width": 20, "height": 10}));
    let r = run(&mut s, "sketch.create", json!({"plane": {"face": [10, 10, 10]}}));
    let c = check(&mut s, "sketch.create", &r, &Sketch::new());
    assert_eq!(strs(&c["curves"]).len(), 4, "{c}");
}

/// #28343: a tangent arc that turns clockwise is stored from its end and reversed. Its new point
/// is still its drawn end: `<id>.end` names it and `<id>.start` the point the arc leaves, as on
/// an arc that turns counter-clockwise.
#[test]
fn a_tangent_arcs_start_and_end_name_its_drawn_ends_whichever_way_it_turns() {
    for y in [10.0, -10.0] {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "connect": false, "infer": false}));
        let r = run(&mut s, "sketch.arc.tangent", json!({"start": "l1.end", "curve": "l1", "end": [20, y]}));
        assert_eq!(strs(&r["created"]["curves"]), ["a1"], "y {y}");
        assert!(strs(&r["created"]["points"]).contains(&"a1.end".to_string()), "y {y}: {r}");
        let sk = sketch(&s);
        let at = |r: &str| sk.point_by_ref(r).map(|p| (p.pos.x, p.pos.y)).unwrap_or_else(|| panic!("y {y}: no point `{r}`"));
        assert_eq!(at("a1.start"), (10.0, 0.0), "y {y}");
        assert_eq!(at("a1.end"), (20.0, y), "y {y}");
        assert!(sk.point_index("a1.start").is_none(), "y {y}: the start is the line's point, not one of the arc's own");
        // A line drawn from each name starts where the name says.
        run(&mut s, "sketch.line", json!({"points": ["a1.start", [40, 40]], "connect": false, "infer": false}));
        run(&mut s, "sketch.line", json!({"points": ["a1.end", [50, 50]], "connect": false, "infer": false}));
        let sk = sketch(&s);
        let start_of = |id: &str| match sk.curves[sk.curve_index(id).unwrap()].kind {
            CurveKind::Line { a, .. } => sk.point(a).map(|p| (p.x, p.y)),
            _ => None,
        };
        assert_eq!(start_of("l2"), Some((10.0, 0.0)), "y {y}");
        assert_eq!(start_of("l3"), Some((20.0, y)), "y {y}");
    }

    // A point that already has the name the new end would take does not stop the arc.
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "connect": false, "infer": false}));
    run(&mut s, "sketch.point", json!({"id": "a1.end", "point": [99, 99], "connect": false}));
    let r = run(&mut s, "sketch.arc.tangent", json!({"start": "l1.end", "curve": "l1", "end": [20, -10]}));
    assert_eq!(strs(&r["created"]["curves"]), ["a1"]);
    let sk = sketch(&s);
    assert_eq!(sk.point_by_ref("a1.end").map(|p| (p.pos.x, p.pos.y)), Some((99.0, 99.0)), "the named point is kept");
    assert_eq!(sk.point_by_ref("a1.start").map(|p| (p.pos.x, p.pos.y)), Some((10.0, 0.0)));
}

#[test]
fn ids_are_never_reused_after_a_delete() {
    let mut s = new_sketch();
    let first = made(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]]}));
    let circle = made(&mut s, "sketch.circle.center", json!({"center": [30, 0], "radius": 3}));
    let dim = run(&mut s, "sketch.dimension", json!({"entities": [strs(&circle["curves"])[0]], "value": 8}));
    let mut gone: Vec<String> = ["points", "curves"].iter().flat_map(|k| strs(&first[k]).into_iter().chain(strs(&circle[k]))).collect();
    gone.extend(strs(&dim["created"]["dimensions"]));
    // Deleting the curves takes their own end and centre points (and the dimension) with them.
    run(&mut s, "sketch.delete", json!({"entities": strs(&first["curves"]).into_iter().chain(strs(&circle["curves"])).collect::<Vec<_>>()}));
    let sk = sketch(&s);
    assert!(sk.curves.is_empty() && sk.points.len() == 1 && sk.constraints.is_empty(), "{:?}", sk.curves);
    // The same commands again: every id is new.
    let again = made(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]]}));
    let circle2 = made(&mut s, "sketch.circle.center", json!({"center": [30, 0], "radius": 3}));
    let dim2 = run(&mut s, "sketch.dimension", json!({"entities": [strs(&circle2["curves"])[0]], "value": 8}));
    let mut fresh: Vec<String> = ["points", "curves"].iter().flat_map(|k| strs(&again[k]).into_iter().chain(strs(&circle2[k]))).collect();
    fresh.extend(strs(&dim2["created"]["dimensions"]));
    assert_eq!(fresh.len(), gone.len(), "{fresh:?} {gone:?}");
    for id in &fresh {
        assert!(!gone.contains(id), "id {id} reused: {gone:?} -> {fresh:?}");
    }
    // Undo of a delete brings the old ids back unchanged (they still name the same geometry).
    let line = strs(&again["curves"])[0].clone();
    run(&mut s, "sketch.delete", json!({"entities": [line]}));
    run(&mut s, "edit.undo", json!({}));
    assert!(sketch(&s).curve_index(&line).is_some());
}

/// The example in docs/control-protocol.md.
#[test]
fn documented_example_holds() {
    let mut s = new_sketch();
    let r = run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0]]}));
    assert_eq!(r["curves"], json!(["l1"]));
    assert_eq!(r["created"], json!({"points": ["l1.start", "l1.end"], "curves": ["l1"], "constraints": ["k1"], "dimensions": []}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": 50}));
}

#[test]
fn commands_that_add_nothing_report_empty_lists() {
    let mut s = new_sketch();
    let c = made(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 5]]}));
    let r = run(&mut s, "sketch.move_point", json!({"point": strs(&c["points"])[1], "to": [12, 6]}));
    assert_eq!(r["created"], json!({"points": [], "curves": [], "constraints": [], "dimensions": []}), "{r}");
}

/// Conic curves take the curve prefix `n`, not the constraints' `k` (#6173): however a conic
/// is created — drawn, a Move/Copy copy, a pattern copy — its id still says it is a curve.
#[test]
fn conic_curves_take_the_n_prefix_not_the_constraints_k() {
    let mut s = new_sketch();
    let drawn = run(&mut s, "sketch.conic", json!({"start": [80, 490], "end": [100, 490], "apex": [90, 505], "rho": 0.5}));
    let conic = strs(&drawn["curves"])[0].clone();
    assert_eq!(conic, "n1", "a drawn conic starts its own counter");

    // A constraint keeps its prefix, and it no longer shares a counter with conics.
    run(&mut s, "sketch.constraint.fix", json!({"entity": format!("{conic}.start")}));
    let sk = sketch(&s);
    assert!(sk.constraints.iter().any(|k| k.id == "k1"), "constraint ids: {:?}", sk.constraints.iter().map(|k| &k.id).collect::<Vec<_>>());

    let copy = run(&mut s, "sketch.move", json!({"entities": [conic], "translate": [40, 0], "copy": true}));
    assert_eq!(strs(&copy["curves"]), vec!["n2".to_string()], "a Move/Copy copy continues the conic counter");

    let pattern = run(&mut s, "sketch.pattern.rectangular", json!({"entities": [conic], "count": 2, "spacing": 40}));
    let made: Vec<String> = strs(&pattern["curves"]);
    assert!(!made.is_empty(), "{pattern}");
    for id in made {
        assert!(id.starts_with('n'), "a pattern copy keeps the conic prefix: {id}");
    }
}

/// A curve id goes into the face names of the features that use the curve, so an id with a
/// character the name grammar reads (`|`, `,`, `~`, `]`, `#`, `(` and `)`) would split every
/// name it lands in: an id of `c|1` gave the edges of an extrusion the names
/// `F2:side:c|1#1|F2:side:c|1#2~1`, three separators where an edge has two faces and one
/// separator. An id that cannot be written into a name whole is refused instead (#5858).
#[test]
fn a_curve_id_that_cannot_be_written_into_a_name_is_refused() {
    let mut s = new_sketch();
    for id in ["c|1", "c,1", "c~1", "c]1", "c#1", "c(1", "c)1"] {
        let p = json!({"center": [0, 0], "radius": 5, "id": id});
        let e = match s.execute("sketch.circle.center", &p) {
            Ok(v) => panic!("the id `{id}` was taken: {v:?}"),
            Err(e) => e.to_string(),
        };
        assert!(e.contains(id), "the error names the id: {e}");
    }
    // The id that can be written into a name is still taken, and the faces it makes are
    // named with it whole.
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5, "id": "c1"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10}));
    let edges = run(&mut s, "model.edges", json!({"body": "Body1"}));
    let listed: Vec<String> = edges["edges"].as_array().unwrap().iter().filter_map(|e| e["name"].as_str().map(str::to_string)).collect();
    assert!(!listed.is_empty(), "{edges}");
    // Every edge names each face it bounds once, whole, separated by one `|` each: two faces
    // where it separates two (the rims), one where both its sides are the same face (the side's
    // seam, on a kernel that keeps the side whole). The id is never cut.
    let world = s.world_state().unwrap();
    let body = world.body("Body1").unwrap();
    let faces = solidcraft_doc::naming::face_names(body);
    let names = solidcraft_doc::naming::edge_names(body);
    let mesh = body.mesh();
    assert_eq!(names.len(), mesh.edge_faces.len());
    let mut sorted = names.clone();
    sorted.sort();
    let mut shown = listed.clone();
    shown.sort();
    assert_eq!(sorted, shown, "model.edges lists the body's edge names");
    assert!(faces.iter().any(|f| f == "F2:side:c1" || f.starts_with("F2:side:c1#")), "the side is named with the id whole: {faces:?}");
    let mut rims = 0;
    for ((name, between), points) in names.iter().zip(&mesh.edge_faces).zip(&mesh.edges) {
        let whole = name.rsplit_once('~').filter(|(_, k)| k.parse::<u32>().is_ok()).map_or(name.as_str(), |(n, _)| n);
        let parts: Vec<&str> = whole.split('|').collect();
        let own: Vec<&str> = between.iter().map(|f| faces[*f as usize].as_str()).collect();
        assert_eq!(parts.len(), own.len(), "an edge names each face it bounds, separated once each: {name}");
        for part in &parts {
            assert!(own.contains(part), "`{part}` of {name} is a whole face name among {own:?}");
        }
        match own.as_slice() {
            [_, _] => rims += 1,
            [side] => {
                // A seam: along the side from the bottom to the top, at one place on the circle.
                assert!(side.starts_with("F2:side:c1"), "only the side has a seam: {name}");
                let (Some(a), Some(b)) = (points.first(), points.last()) else { panic!("an empty edge: {name}") };
                assert!(
                    (a.z - b.z).abs() > 9.999 && (a.x - b.x).det_hypot(a.y - b.y) < 1e-6 && (a.x.det_hypot(a.y) - 5.).abs() < 1e-6,
                    "{name}: {a:?} {b:?}"
                );
            }
            other => panic!("{name} bounds {other:?}"),
        }
    }
    assert!(rims >= 2, "the top and bottom rims: {names:?}");
}

/// A curve id is also saved where a feature picks a profile by its curves, and a design file
/// reads no id back there that holds a control character. An id with a line break was taken,
/// and an extrude of its profile by index then left a design that could not be saved ("this
/// design would not open again, so it was not written: damaged design: invalid analytic offset
/// topology or boundary reference"). Such an id is refused where it is given, saying why, and
/// an id without one is saved in the pick and read back.
#[test]
fn a_curve_id_that_a_design_file_cannot_keep_is_refused() {
    let outline = |id: &str| json!({"points": [[0, 0], [40, 0], [40, 20], [0, 20]], "closed": true, "infer": false, "ids": [id, "b", "c", "d"]});
    for id in ["a\nb", "edge-1\n", "a\u{1}b", "a\tb"] {
        let why = "control character";
        let mut s = new_sketch();
        let empty = sketch(&s);
        let commands = [
            ("sketch.line", outline(id)),
            ("sketch.circle.center", json!({"center": [0, 0], "radius": 5, "id": id})),
            ("sketch.point", json!({"point": [1, 1], "id": id})),
        ];
        for (command, p) in commands {
            let e = match s.execute(command, &p) {
                Ok(v) => panic!("{command} took the id {id:?}: {v:?}"),
                Err(e) => e.to_string(),
            };
            assert!(e.contains(why), "{command} says why {id:?} is refused: {e}");
        }
        assert!(sketch(&s) == empty, "a refused id draws nothing");
    }
    // The same outline with the line break left off. Its profile is picked by index, which saves
    // the ids of the curves around it, and the design is written and read back with them.
    let mut s = new_sketch();
    run(&mut s, "sketch.line", outline("edge-1"));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"profiles": [0], "distance": 2}));
    let pick = |doc: &solidcraft_doc::Document| serde_json::to_value(&doc.features.last().unwrap().kind).unwrap().to_string();
    assert!(pick(&s.doc).contains("\"edge-1\""), "the pick is saved by the ids of its curves: {}", pick(&s.doc));
    let file = solidcraft_io::write_design(&s.doc).unwrap_or_else(|e| panic!("the design saves: {e}"));
    assert_eq!(pick(&solidcraft_io::read_design(&file).unwrap()), pick(&s.doc), "and opens with the pick as it was saved");
}

/// #30888: a hull with leaning sides, its section offset 7 outwards and extruded. The rounds of the
/// section are splines, whose number of points follows their radius, and their faces have no name.
/// With other radii they had new ids, and the offset failed: "source vanished". Now the outline
/// keeps its ids and the plate is the one the same steps make with those radii from the start.
#[test]
fn an_offset_of_a_leaning_hulls_section_follows_the_rounds() {
    let (long, wide, high, lean) = (2000.0, 1000.0, 600.0, 8.0_f64);
    // Half way up, a side has moved out by this much.
    let out = lean.to_radians().det_tan() * high / 2.0;
    let hull = |radii: [f64; 2]| {
        let mut s = crate::session();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Foot"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [long, wide]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Foot", "distance": high, "taper": lean, "body_name": "Hull"}));
        let fore = json!([[-out, -out, high / 2.0], [-out, wide + out, high / 2.0]]);
        run(&mut s, "solid.fillet", json!({"body": "Hull", "edges": fore, "radius": radii[0]}));
        run(&mut s, "solid.fillet", json!({"body": "Hull", "edges": [[long + out, wide + out, high / 2.0]], "radius": radii[1]}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 200, "name": "Cut"}));
        let section = run(&mut s, "sketch.intersect", json!({"refs": [{"body": "Hull"}]}))["created"]["curves"].clone();
        // The side is the first curve's, so the far wall goes first and the point beyond it.
        let cut = sketch(&s);
        let far = |c: &solidcraft_sketch::Curve| matches!(c.kind, CurveKind::Line { a, b } if cut.points[a].pos.x.min(cut.points[b].pos.x) > long);
        let mut picks: Vec<&str> = cut.curves.iter().map(|c| c.id.as_str()).collect();
        let first = cut.curves.iter().position(far).unwrap();
        picks.swap(0, first);
        run(&mut s, "sketch.offset", json!({"curves": picks, "distance": 7, "side": [long + 100.0, 400]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Cut", "distance": 5, "operation": "new_body", "profiles": "all", "body_name": "Plate"}));
        (s, section)
    };
    let plate = |s: &mut Session, when: &str| {
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{when}: {:?}", s.model.results);
        let bodies = run(s, "inspect.measure", json!({}))["bodies"].clone();
        let plate = bodies.as_array().unwrap().iter().find(|b| b["name"] == "Plate").unwrap_or_else(|| panic!("{when}: {bodies}"));
        plate["volume_mm3"].as_f64().unwrap()
    };
    let (mut edited, section) = hull([240.0, 420.0]);
    for radii in [[190.0, 420.0], [60.0, 300.0], [280.0, 510.0]] {
        for (feature, radius) in ["Fillet1", "Fillet2"].iter().zip(radii) {
            run(&mut edited, "timeline.edit", json!({"feature": feature, "set": {"radius": format!("{radius} mm")}}));
        }
        let when = format!("{radii:?}");
        let (got, want) = (plate(&mut edited, &when), plate(&mut hull(radii).0, &when));
        assert!((got - want).abs() < 1e-6 * want, "{when}: {got}, not {want}");
        let cut = edited.doc.find_feature("Cut").unwrap().id;
        let ids: Vec<String> = edited.model.state().sketch(cut).unwrap().sketch.curves.iter().map(|c| c.id.clone()).collect();
        assert!(section.as_array().unwrap().iter().all(|id| ids.iter().any(|i| id == i.as_str())), "{when}: {section} is now {ids:?}");
    }
}
