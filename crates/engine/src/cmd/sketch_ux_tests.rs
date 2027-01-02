//! Sketch interaction tests: dimension placement, Fix/Unfix, the construction toggle, and
//! which entity moves when a two-entity constraint is applied.

use cad_geom::det::DetMath;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;
use solidcraft_sketch::{CurveKind, DimFrame, Sketch, dim_frame, dim_layout};

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn sketch(s: &Session) -> Sketch {
    let id = s.active_sketch.expect("a sketch is being edited");
    s.doc.sketch(id).expect("the sketch").clone()
}

fn new_sketch() -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    s
}

// ---------------------------------------------------------------------------------------------
// Dimensions

#[test]
fn every_dimension_kind_has_a_drawable_frame() {
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [60, 40]}));
    run(&mut s, "sketch.circle.center", json!({"center": [30, 20], "radius": 8}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [100, 0], "start": [110, 0], "end": [100, 10]}));
    run(&mut s, "sketch.line", json!({"points": [[-40, 0], [-10, 0]]}));
    run(&mut s, "sketch.line", json!({"points": [[-40, 0], [-20, 25]]}));
    for (ents, ty) in [
        (json!(["l1"]), "auto"),
        (json!(["l2"]), "vertical"),
        (json!(["l1.start", "c1.center"]), "horizontal"),
        (json!(["c1"]), "auto"),
        (json!(["a1"]), "radius"),
        (json!(["a1"]), "arc_length"),
        (json!(["l5", "l6"]), "angle"),
    ] {
        run(&mut s, "sketch.dimension", json!({"entities": ents, "type": ty}));
    }
    run(&mut s, "sketch.dimension", json!({"entities": ["c1.center", "l2"], "driven": true}));
    let sk = sketch(&s);
    let dims: Vec<_> = sk.constraints.iter().filter(|c| c.kind.is_dimension()).collect();
    assert_eq!(dims.len(), 8);
    let mut kinds = Vec::new();
    for c in dims {
        let f = dim_frame(&sk, &c.kind).unwrap_or_else(|| panic!("no frame for {c:?}"));
        let l = dim_layout(&f, None, 0.1, cad_values::Vec2::new(1.0, 0.5));
        assert!(!l.lines.is_empty() && !l.arrows.is_empty(), "{c:?}");
        assert!(l.text.is_finite());
        kinds.push(std::mem::discriminant(&f));
    }
    for f in [
        DimFrame::Linear { p0: Default::default(), p1: Default::default(), dir: Default::default() },
        DimFrame::Radial { center: Default::default(), radius: 1.0, diameter: true, arc: None },
        DimFrame::Angular { vertex: Default::default(), d0: Default::default(), sweep: 1.0 },
        DimFrame::ArcLength { center: Default::default(), radius: 1.0, start: 0.0, sweep: 1.0 },
    ] {
        assert!(kinds.contains(&std::mem::discriminant(&f)));
    }
}

#[test]
fn dimension_text_is_stored_relative_to_the_dimension_and_follows_it() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0]], "connect": false}));
    let d = run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "text_at": [20, -8]}));
    let param = d["param"].as_str().unwrap_or_default().to_string();
    let text = |s: &Session| {
        let sk = sketch(s);
        let c = sk.constraints.iter().find(|c| c.kind.is_dimension()).cloned().expect("dimension");
        let f = dim_frame(&sk, &c.kind).expect("frame");
        dim_layout(&f, c.text, 0.1, Default::default()).text
    };
    assert!(text(&s).dist(cad_values::Vec2::new(20.0, -8.0)) < 1e-9);
    // Moved by the parameter name; then the line moves and the text goes with it.
    run(&mut s, "sketch.dimension_text", json!({"dimension": param, "at": [30, 12]}));
    assert!(text(&s).dist(cad_values::Vec2::new(30.0, 12.0)) < 1e-9);
    run(&mut s, "sketch.move_point", json!({"point": "l1.start", "to": [0, 10]}));
    run(&mut s, "sketch.move_point", json!({"point": "l1.end", "to": [40, 10]}));
    // Still 10 along and 12 across from the middle of the (moved) line.
    let sk = sketch(&s);
    let Some(DimFrame::Linear { p0, p1, dir }) = sk.constraints.iter().find_map(|c| dim_frame(&sk, &c.kind)) else { panic!("linear frame") };
    assert!(p0.y > 5.0, "the line moved: {p0:?}");
    let off = text(&s) - (p0 + p1) * 0.5;
    assert!((off.dot(dir) - 10.0).abs() < 1e-9 && (off.dot(dir.perp()) - 12.0).abs() < 1e-9, "{off:?}");
    // Reset puts it back to the default place; undo restores the drag.
    run(&mut s, "sketch.dimension_text", json!({"dimension": param, "reset": true}));
    assert!(sketch(&s).constraints.iter().all(|c| c.text.is_none()));
    assert!(s.execute("sketch.dimension_text", &json!({"dimension": "nope", "at": [0, 0]})).is_err());
    assert!(s.execute("sketch.dimension_text", &json!({"dimension": param, "at": [f64::NAN, 0]})).is_err());
}

/// #44833: two nearly parallel lines cross far below their ends. The angle's label stays where it
/// was put when the value changes, as the dimension is made and later by its parameter, though the
/// crossing runs far away.
#[test]
fn an_angles_label_stays_in_place_while_its_lines_crossing_runs_away() {
    use cad_values::Vec2;
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, 60]], "connect": false}));
    run(&mut s, "sketch.line", json!({"points": [[20, 0], [30, 60]], "connect": false}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["l1"]}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["l2.start"]}));
    // Where the label is drawn, and the lines' crossing.
    let label = |s: &Session| {
        let sk = sketch(s);
        let c = sk.constraints.iter().find(|c| c.kind.is_dimension()).cloned().expect("dimension");
        let f = solidcraft_sketch::dim_frame_at(&sk, &c.kind, c.text).expect("frame");
        let DimFrame::Angular { vertex, .. } = f else { panic!("{f:?}") };
        (dim_layout(&f, c.text, 0.1, Vec2::ZERO).text, vertex)
    };
    let at = Vec2::new(8.0, -12.0);
    let d = run(&mut s, "sketch.dimension", json!({"entities": ["l1", "l2"], "type": "angle", "value": 6, "text_at": [at.x, at.y]}));
    let (text, vertex) = label(&s);
    assert!(text.dist(at) < 1e-6, "made at another value: {text:?}");
    assert!(vertex.y < -150.0, "{vertex:?}");
    let param = d["param"].as_str().expect("a driving dimension").to_string();
    for angle in ["1 deg", "0.2 deg", "9 deg"] {
        run(&mut s, "parameters.change", json!({"name": param, "expression": angle}));
        let (text, vertex) = label(&s);
        assert!(text.dist(at) < 1e-6, "{angle}: {text:?}, the lines cross at {vertex:?}");
    }
    run(&mut s, "edit.undo", json!({}));
    assert!(label(&s).0.dist(at) < 1e-6);
}

/// An edge a line follows moved, and with it that line, before the solve: the label is taken from the
/// lines as they are stored, so it stays beside them though the solve moves nothing (#44833).
#[test]
fn an_angles_label_stays_when_a_linked_line_moved_before_the_solve() {
    use cad_values::Vec2;
    use solidcraft_sketch::ConstraintKind;
    let mut stored = Sketch::new();
    let a = stored.add_line(Vec2::ZERO, Vec2::new(10.0, 0.0), None, None, None).unwrap();
    let b = stored.add_line(Vec2::new(0.0, 10.0), Vec2::new(10.0, 11.0), None, None, None).unwrap();
    for p in &mut stored.points {
        p.fixed = true;
    }
    stored.add_constraint(ConstraintKind::Angle { a, b, value: 0.1, flip: false }, None).unwrap();
    stored.constraints[0].driven = true;
    let vertex = |sk: &Sketch| {
        let Some(DimFrame::Angular { vertex, .. }) = dim_frame(sk, &sk.constraints[0].kind) else { panic!("no frame") };
        vertex
    };
    stored.constraints[0].text = Some(Vec2::new(5.0, 5.0) - vertex(&stored));
    let mut sk = stored.clone();
    let CurveKind::Line { a: b0, b: b1 } = sk.curves[b].kind else { panic!() };
    for p in [b0, b1] {
        sk.points[p].pos.y += 10.0;
    }
    Session::default().doc.solve_sketch(&Default::default(), &mut sk, &stored.driving_values(), Some(&stored)).unwrap();
    assert!(vertex(&sk).dist(vertex(&stored)) > 50.0, "the crossing ran away");
    let at = vertex(&sk) + sk.constraints[0].text.unwrap();
    assert!(at.dist(Vec2::new(5.0, 5.0)) < 1e-6, "{at:?}");
}

/// Two lines that meet at a corner divide the plane around it into four sectors (the lines
/// taken as extended past their ends): the text placed in one dimensions that sector's angle,
/// and the arc is drawn there, in either of the two sectors past the corner that measure the
/// supplement, not only the one beside the longer line (#11800).
#[test]
fn an_angle_dimension_measures_and_draws_the_sector_its_text_is_in() {
    use cad_values::Vec2;
    use solidcraft_sketch::dim_frame_at;
    // A 100 long base running left from the corner, a slanted line up and right from it: 135°
    // inside, 45° to the base's extension past the corner.
    let corner = |at: [f64; 2], value: Option<&str>| {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points": [[-100, 0], [0, 0], [30, 30]]}));
        let mut p = json!({"entities": ["l1", "l2"], "text_at": at});
        if let Some(v) = value {
            p["value"] = json!(v);
        }
        let measured = run(&mut s, "sketch.dimension", p)["measured"].as_f64().unwrap_or(f64::NAN);
        (measured, sketch(&s))
    };
    let tau = std::f64::consts::TAU;
    let in_sector = |d0: Vec2, sweep: f64, t: Vec2| (t.angle() - d0.angle()).rem_euclid(tau) <= sweep;
    for (at, expected) in [([-5.0, 20.0], 135.0), ([20.0, 5.0], 45.0), ([-20.0, -5.0], 45.0), ([5.0, -20.0], 135.0)] {
        let (measured, sk) = corner(at, None);
        assert!((measured - expected).abs() < 1e-6, "text at {at:?}: measured {measured}");
        let c = sk.constraints.iter().find(|c| c.kind.is_angle()).expect("an angle dimension");
        let Some(DimFrame::Angular { vertex, d0, sweep }) = dim_frame_at(&sk, &c.kind, c.text) else { panic!("an angular frame") };
        let t = Vec2::new(at[0], at[1]) - vertex;
        assert!(vertex.len() < 1e-9 && (sweep.to_degrees() - expected).abs() < 1e-6, "text at {at:?}: {vertex:?} {sweep}");
        assert!(in_sector(d0, sweep, t), "text at {at:?}: the arc from {d0:?} by {sweep} is drawn away from it");
        // Both rays lie along the lines.
        let along = |u: Vec2| u.y.abs() < 1e-9 || (u.x - u.y).abs() < 1e-9;
        assert!(along(d0) && along(Vec2::from_angle(d0.angle() + sweep)), "{d0:?} {sweep}");
        let lay = dim_layout(&DimFrame::Angular { vertex, d0, sweep }, c.text, 0.1, Default::default());
        assert!(lay.text.dist(Vec2::new(at[0], at[1])) < 1e-9);
    }
    // A value typed for the sector past the corner drives that angle, and the arc stays there.
    let (_, sk) = corner([20.0, 5.0], Some("30 deg"));
    let pt = |id: &str| sk.point(sk.resolve_point(id).expect("a point")).expect("its position");
    let (base, slant) = (pt("l1.end") - pt("l1.start"), pt("l2.end") - pt("l2.start"));
    assert!((base.cross(slant).det_atan2(base.dot(slant)).to_degrees() - 30.0).abs() < 1e-6, "{base:?} {slant:?}");
    let c = sk.constraints.iter().find(|c| c.kind.is_angle()).expect("an angle dimension");
    let Some(DimFrame::Angular { vertex, d0, sweep }) = dim_frame_at(&sk, &c.kind, c.text) else { panic!("an angular frame") };
    assert!(in_sector(d0, sweep, Vec2::new(20.0, 5.0) - vertex), "{d0:?} {sweep}");
    // Without a text the arc keeps to the rays that point at the lines.
    let Some(DimFrame::Angular { d0: plain, .. }) = dim_frame_at(&sk, &c.kind, None) else { panic!("an angular frame") };
    assert!(Some(DimFrame::Angular { vertex, d0: plain, sweep }) == solidcraft_sketch::dim_frame(&sk, &c.kind));
}

#[test]
fn deleting_a_dimension_frees_its_parameter() {
    let mut s = new_sketch();
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5}));
    let d = run(&mut s, "sketch.dimension", json!({"entities": ["c1"]}));
    let param = d["param"].as_str().unwrap_or_default().to_string();
    let id = sketch(&s).constraints.iter().find(|c| c.param.as_deref() == Some(param.as_str())).map(|c| c.id.clone()).expect("dim");
    run(&mut s, "sketch.delete", json!({"entities": [id]}));
    assert!(sketch(&s).constraints.iter().all(|c| !c.kind.is_dimension()));
    assert!(s.doc.param(&param).is_none());
}

// ---------------------------------------------------------------------------------------------
// Fix / Unfix

fn pt(s: &Session, id: &str) -> cad_values::Vec2 {
    let sk = sketch(s);
    sk.resolve_point(id).and_then(|i| sk.point(i)).unwrap_or_else(|| panic!("no point {id}"))
}

fn dof(s: &mut Session) -> i64 {
    run(s, "sketch.inspect", json!({}))["dof"].as_i64().unwrap_or(-1)
}

#[test]
fn fixed_points_survive_drags_and_solves_and_unfix_frees_them() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [30, 0], [30, 20]], "connect": false}));
    let free = dof(&mut s);
    let r = run(&mut s, "sketch.constraint.fix", json!({"entity": "l1.end"}));
    assert_eq!(r["result"]["fixed"], true);
    assert_eq!(dof(&mut s), free - 2);
    let corner = pt(&s, "l1.end");
    // Dragging the fixed point does nothing; dragging its neighbours never moves it.
    run(&mut s, "sketch.move_point", json!({"point": "l1.end", "to": [50, 50]}));
    assert_eq!(pt(&s, "l1.end"), corner);
    run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": "l2", "mode": "vertical"}));
    run(&mut s, "sketch.move_point", json!({"point": "l2.end", "to": [40, 25]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": 12}));
    assert!(pt(&s, "l1.end").dist(corner) < 1e-12, "{:?}", pt(&s, "l1.end"));
    assert!((pt(&s, "l1.start").dist(corner) - 12.0).abs() < 1e-6);
    // Unfix: the point moves again.
    let r = run(&mut s, "sketch.constraint.fix", json!({"entity": "l1.end"}));
    assert_eq!(r["result"]["fixed"], false);
    run(&mut s, "sketch.move_point", json!({"point": "l1.end", "to": [30, -5]}));
    assert!(pt(&s, "l1.end").dist(corner) > 1.0);
}

#[test]
fn fixing_curves_holds_their_points_and_radius() {
    let mut s = new_sketch();
    run(&mut s, "sketch.circle.center", json!({"center": [10, 10], "radius": 5}));
    run(&mut s, "sketch.line", json!({"points": [[30, 0], [50, 0]]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [0, 40], "start": [10, 40], "end": [0, 50]}));
    run(&mut s, "sketch.ellipse", json!({"center": [60, 40], "major": [70, 40], "minor_radius": 4}));
    let free = dof(&mut s);
    // Multi-select fixes them all (circle 3, line 4, arc 5, ellipse 5 degrees of freedom).
    let r = run(&mut s, "sketch.constraint.fix", json!({"entities": ["c1", "l1", "a1", "e1"]}));
    assert_eq!(r["result"]["changed"], 4);
    assert_eq!(dof(&mut s), free - 17);
    let si = run(&mut s, "sketch.inspect", json!({}));
    // The ellipse's construction axes were not picked.
    assert!(si["curves"].as_array().is_some_and(|c| c.iter().filter(|c| c["construction"] != true).all(|c| c["fixed"] == true)), "{si}");
    // A fixed circle keeps centre and radius; a dimension on it conflicts.
    run(&mut s, "sketch.move_point", json!({"point": "c1.center", "to": [0, 0]}));
    assert_eq!(pt(&s, "c1.center"), cad_values::Vec2::new(10.0, 10.0));
    assert!(s.execute("sketch.dimension", &json!({"entities": ["c1"], "value": 20})).is_err());
    let r0 = sketch(&s).radius(0);
    assert_eq!(r0, Some(5.0));
    // Toggle without `fixed`: all fixed, so all are unfixed.
    let r = run(&mut s, "sketch.constraint.fix", json!({"entities": ["c1", "l1", "a1", "e1"]}));
    assert_eq!(r["result"]["fixed"], false);
    assert_eq!(dof(&mut s), free);
    run(&mut s, "sketch.dimension", json!({"entities": ["c1"], "type": "radius", "value": 7}));
    assert!((sketch(&s).radius(0).unwrap_or(0.0) - 7.0).abs() < 1e-9);
    // Mixed selection: one fixed, one free → both end up fixed.
    run(&mut s, "sketch.constraint.fix", json!({"entity": "l1"}));
    let r = run(&mut s, "sketch.constraint.fix", json!({"entities": ["l1", "l1.start", "a1"]}));
    assert_eq!(r["result"]["fixed"], true);
    assert!(sketch(&s).curves.iter().filter(|c| c.id == "l1" || c.id == "a1").all(|c| c.fixed));
}

#[test]
fn fixing_counts_only_the_curves_it_changed() {
    let mut s = new_sketch();
    run(&mut s, "sketch.circle.center", json!({"center": [10, 10], "radius": 5}));
    run(&mut s, "sketch.line", json!({"points": [[30, 0], [50, 0]]}));
    let fix = |s: &mut Session, entities: Value, fixed: bool| run(s, "sketch.constraint.fix", json!({"entities": entities, "fixed": fixed}));
    assert_eq!(fix(&mut s, json!(["l1"]), true)["result"]["changed"], 1);
    // `l1` already is fixed: only the circle changes.
    assert_eq!(fix(&mut s, json!(["l1", "c1"]), true)["result"]["changed"], 1);
    assert_eq!(fix(&mut s, json!(["l1", "c1"]), true)["result"]["changed"], 0, "nothing to change");
    // A curve listed twice is released once, and counted once.
    assert_eq!(fix(&mut s, json!(["c1", "c1"]), false)["result"]["changed"], 1);
    assert!(sketch(&s).curves.iter().all(|c| c.fixed == (c.id == "l1")));
}

#[test]
fn projected_geometry_counts_as_fixed() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let r = run(&mut s, "sketch.project", json!({"refs": [{"edge": [10, 0, 5]}]}));
    let sk = sketch(&s);
    let ci = sk.curves.iter().position(|c| c.link.is_some()).unwrap_or_else(|| panic!("projected: {r}"));
    let id = sk.curves[ci].id.clone();
    assert!(sk.curve_locked(ci));
    let r = run(&mut s, "sketch.constraint.fix", json!({"entity": id}));
    // Already fixed: the toggle unfixes, which projected geometry ignores, and says why.
    assert_eq!(r["result"]["changed"], 0);
    assert!(r["result"]["note"].as_str().is_some_and(|n| n.contains("Break Link")), "{r}");
    assert!(sketch(&s).curve_locked(ci));
}

// ---------------------------------------------------------------------------------------------
// Construction toggle

fn profiles(s: &mut Session) -> i64 {
    run(s, "sketch.solve", json!({}))["profiles"].as_i64().unwrap_or(-1)
}

fn curve_ids(v: &Value) -> Vec<String> {
    v["curves"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default()
}

#[test]
fn construction_toggle_takes_shapes_out_of_profiles_and_back() {
    let mut s = new_sketch();
    let rect = curve_ids(&run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]})));
    let slot = curve_ids(&run(&mut s, "sketch.slot.center_to_center", json!({"p0": [40, 5], "p1": [60, 5], "width": 6})));
    let poly = curve_ids(&run(&mut s, "sketch.polygon.inscribed", json!({"center": [0, 40], "radius": 8, "sides": 6})));
    let circ = curve_ids(&run(&mut s, "sketch.circle.center", json!({"center": [40, 40], "radius": 5})));
    let ell = curve_ids(&run(&mut s, "sketch.ellipse", json!({"center": [70, 40], "major": [80, 40], "minor_radius": 4})));
    assert_eq!(profiles(&mut s), 5);
    for (shape, left) in [(&rect, 4), (&slot, 3), (&poly, 2), (&circ, 1), (&ell, 0)] {
        let r = run(&mut s, "sketch.construction", json!({ "curves": shape }));
        assert_eq!(r["construction"], true);
        assert_eq!(profiles(&mut s), left, "{shape:?}");
    }
    // Back again in one go.
    let all: Vec<String> = [rect, slot, poly, circ, ell].concat();
    let r = run(&mut s, "sketch.construction", json!({ "curves": all }));
    assert_eq!(r["construction"], false);
    assert_eq!(profiles(&mut s), 5);
    // A mixed selection becomes construction as a whole.
    run(&mut s, "sketch.construction", json!({"curves": ["l1"]}));
    let r = run(&mut s, "sketch.construction", json!({"curves": ["l1", "l2", "l3", "l4"]}));
    assert_eq!(r["construction"], true);
    assert!(sketch(&s).curves.iter().filter(|c| ["l1", "l2", "l3", "l4"].contains(&c.id.as_str())).all(|c| c.construction));
    assert!(s.execute("sketch.construction", &json!({"curves": ["nope"]})).is_err());
}

#[test]
fn circles_and_arcs_honour_construction() {
    let cases = [
        ("sketch.arc.center_point", json!({"center": [0, 0], "start": [8, 0], "end": [-8, 0]})),
        ("sketch.arc.center_point", json!({"center": [0, 0], "start": [8, 0], "sweep": -90})),
        ("sketch.arc.three_point", json!({"start": [8, 0], "end": [-8, 0], "through": [0, 8]})),
        ("sketch.circle.two_point", json!({"p0": [-8, 0], "p1": [8, 0]})),
        ("sketch.circle.three_point", json!({"p0": [8, 0], "p1": [0, 8], "p2": [-8, 0]})),
    ];
    for (cmd, params) in cases {
        for construction in [false, true] {
            let mut s = new_sketch();
            let mut p = params.clone();
            if construction {
                p["construction"] = json!(true);
            }
            run(&mut s, cmd, p);
            let sk = sketch(&s);
            let curve = sk.curves.last().expect("created curve");
            assert_eq!(curve.construction, construction, "{cmd} {params}");
        }
    }
}

#[test]
fn centerline_can_become_construction_directly() {
    let mut s = new_sketch();
    let l = curve_ids(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0]]})));
    run(&mut s, "sketch.centerline", json!({ "curves": l, "value": true }));
    let r = run(&mut s, "sketch.construction", json!({ "curves": l, "value": true }));
    assert_eq!(r["changed"], 1);
    let sk = sketch(&s);
    assert!(sk.curves.iter().filter(|c| l.contains(&c.id)).all(|c| c.construction && !c.centerline));
    // And back to a centerline.
    run(&mut s, "sketch.centerline", json!({ "curves": l, "value": true }));
    let sk = sketch(&s);
    assert!(sk.curves.iter().filter(|c| l.contains(&c.id)).all(|c| c.centerline && !c.construction));
}

#[test]
fn projected_geometry_can_become_construction() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.project", json!({"refs": [{"edge": [10, 0, 5]}]}));
    let id = sketch(&s).curves.iter().find(|c| c.link.is_some()).map(|c| c.id.clone()).expect("projected");
    let r = run(&mut s, "sketch.construction", json!({ "curves": [id.clone()] }));
    assert_eq!(r["changed"], 1);
    let sk = sketch(&s);
    assert!(sk.curves.iter().any(|c| c.id == id && c.construction && c.link.is_some()));
}

// ---------------------------------------------------------------------------------------------
// Two-entity constraints: the first pick stays, the second moves

/// Positions of an entity's points (and its radius).
fn snap(s: &Session, id: &str) -> (Vec<cad_values::Vec2>, Option<f64>) {
    let sk = sketch(s);
    if let Some(i) = sk.curve_index(id) {
        let pts = sk.curves[i].kind.point_ids().into_iter().filter_map(|p| sk.point(p)).collect();
        return (pts, sk.radius(i));
    }
    (vec![pt(s, id)], None)
}

fn same(a: &(Vec<cad_values::Vec2>, Option<f64>), b: &(Vec<cad_values::Vec2>, Option<f64>)) -> bool {
    a.0.len() == b.0.len() && a.0.iter().zip(&b.0).all(|(p, q)| p.dist(*q) < 1e-9) && a.1.zip(b.1).is_none_or(|(x, y)| (x - y).abs() < 1e-9)
}

/// A free line l1 (5,3)–(45,3) and a circle c1 at (20,18) with radius 5.
fn line_and_circle() -> Session {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[5, 3], [45, 3]]}));
    run(&mut s, "sketch.circle.center", json!({"center": [20, 18], "radius": 5}));
    s
}

/// Apply `cmd` with `a` then `b`; the first must not move, the second must.
fn check_order(mut s: Session, cmd: &str, a: &str, b: &str) {
    let (a0, b0) = (snap(&s, a), snap(&s, b));
    run(&mut s, cmd, json!({"a": a, "b": b}));
    assert!(same(&snap(&s, a), &a0), "{cmd}: first `{a}` moved: {a0:?} -> {:?}", snap(&s, a));
    assert!(!same(&snap(&s, b), &b0), "{cmd}: second `{b}` did not move");
}

#[test]
fn tangent_moves_only_the_second_pick() {
    // Line then circle: only the circle moves (and keeps its size).
    let mut s = line_and_circle();
    let l0 = snap(&s, "l1");
    run(&mut s, "sketch.constraint.tangent", json!({"a": "l1", "b": "c1"}));
    assert!(same(&snap(&s, "l1"), &l0), "line moved: {:?}", snap(&s, "l1"));
    let c = snap(&s, "c1");
    assert!((c.1.unwrap_or(0.0) - 5.0).abs() < 1e-9 && (c.0[0].y - 8.0).abs() < 1e-6, "{c:?}");
    // Circle then line: only the line moves.
    check_order(line_and_circle(), "sketch.constraint.tangent", "c1", "l1");
}

/// #12092: Tangent with a line's end point and a circle puts that end on the circle and makes the
/// line tangent there, in one step. In either pick order only the picked end moves: the line turns
/// about its other end and gets longer or shorter, and the circle stays.
#[test]
fn tangent_at_a_lines_end_puts_the_end_on_the_circle() {
    // Where the line ends up: its end's distance from the centre, and the line's.
    let touch = |s: &Session| {
        let sk = sketch(s);
        let (a, b) = (pt(s, "l1.start"), pt(s, "l1.end"));
        let c = sk.point(sk.resolve_point("c1.center").unwrap()).unwrap();
        let line = (b - a).cross(c - a).abs() / a.dist(b);
        (b.dist(c), line, sk.radius(sk.curve_index("c1").unwrap()).unwrap())
    };
    for (a, b) in [("c1", "l1.end"), ("l1.end", "c1")] {
        let mut s = line_and_circle();
        let circle = snap(&s, "c1");
        let undo = s.undo.len();
        let r = run(&mut s, "sketch.constraint.tangent", json!({"a": a, "b": b}));
        assert_eq!(r["constraints"].as_array().map(Vec::len), Some(2), "{a}, {b}: {r}");
        let (end, line, radius) = touch(&s);
        assert!((radius - 5.0).abs() < 1e-9, "{a}, {b}: the circle keeps its size: {radius}");
        assert!((end - 5.0).abs() < 1e-6 && (line - 5.0).abs() < 1e-6, "{a}, {b}: end {end}, line {line} from the centre");
        assert!(same(&snap(&s, "c1"), &circle), "{a}, {b}: the circle moved");
        let start = pt(&s, "l1.start");
        assert!(start.dist(cad_values::Vec2::new(5.0, 3.0)) < 1e-9, "{a}, {b}: the line's other end moved to {start:?}");
        assert_eq!(s.undo.len(), undo + 1, "{a}, {b}: one undo step");
    }
    // A point that ends no curve names no curve to be tangent: the refusal says what to pick.
    let mut s = line_and_circle();
    let e = s.execute("sketch.constraint.tangent", &json!({"a": "l1", "b": "c1.center"})).unwrap_err().to_string();
    assert!(e.contains("end"), "{e}");
}

/// A line whose end is already joined to an arc's end (the coincident a click there adds): Tangent
/// on that end and the arc, or on the two ends in either order, adds only the tangent, since the
/// end already lies on the arc. The joint holds. With the end and the arc the line stays and the
/// arc moves; with two ends the first pick stays.
#[test]
fn tangent_at_a_joint_adds_only_the_tangent() {
    for (a, b, stays) in [("l1.end", "a1", "l1"), ("a1", "l1.end", "l1"), ("l1.end", "a1.start", "l1"), ("a1.start", "l1.end", "a1")] {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points": [[2, 3], [12, 3]]}));
        run(&mut s, "sketch.arc.center_point", json!({"center": [16, 9], "start": [12, 3], "sweep": 90}));
        let joints = sketch(&s).constraints.len();
        let kept = snap(&s, stays);
        let r = run(&mut s, "sketch.constraint.tangent", json!({"a": a, "b": b}));
        assert!(same(&snap(&s, stays), &kept), "{a}, {b}: {stays} moved");
        assert_eq!(r["constraints"].as_array().map(Vec::len), Some(1), "{a}, {b}: {r}");
        assert_eq!(sketch(&s).constraints.len(), joints + 1, "{a}, {b}: only the tangent is new");
        let sk = sketch(&s);
        let arc = sk.curve_index("a1").unwrap();
        let (p, q, c) = (pt(&s, "l1.start"), pt(&s, "l1.end"), sk.center(arc).unwrap());
        assert!(q.dist(pt(&s, "a1.start")) < 1e-6, "{a}, {b}: the joint came apart");
        assert!(((q - p).cross(c - p).abs() / p.dist(q) - sk.radius(arc).unwrap()).abs() < 1e-6, "{a}, {b}: not tangent");
    }
}

/// Tangent on a line's end and a circle the end already touches tangentially, as for two curves
/// (`constrain`): what already holds moves nothing. With both fixed the tangent removes no degree
/// of freedom, so it is kept and reported as redundant, or refused with `if_redundant: "refuse"`,
/// leaving the sketch as it was.
#[test]
fn tangent_at_an_end_that_already_holds_is_redundant() {
    let touching = |fixed: bool| {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points": [[5, 3], [20, 3]]}));
        run(&mut s, "sketch.circle.center", json!({"center": [20, 8], "radius": 5}));
        if fixed {
            run(&mut s, "sketch.constraint.fix", json!({"entities": ["l1", "c1"], "fixed": true}));
        }
        s
    };
    for (a, b) in [("l1.end", "c1"), ("c1", "l1.end")] {
        let mut s = touching(false);
        let (line, circle) = (snap(&s, "l1"), snap(&s, "c1"));
        let r = run(&mut s, "sketch.constraint.tangent", json!({"a": a, "b": b}));
        assert!(same(&snap(&s, "l1"), &line) && same(&snap(&s, "c1"), &circle), "{a}, {b}: something moved");
        assert!(r.get("redundant").is_none(), "{a}, {b}: free, so not redundant: {r}");

        let mut s = touching(true);
        let r = run(&mut s, "sketch.constraint.tangent", json!({"a": a, "b": b}));
        assert_eq!(r["redundant"], true, "{a}, {b}: {r}");
        // Fixed entities are held, not constrained, so no constraint is listed.
        assert!(r["determined_by"].is_array(), "{a}, {b}: {r}");
        assert_eq!(r["constraints"].as_array().map(Vec::len), Some(2), "{a}, {b}: {r}");

        let mut s = touching(true);
        let count = sketch(&s).constraints.len();
        let e = s.execute("sketch.constraint.tangent", &json!({"a": a, "b": b, "if_redundant": "refuse"})).unwrap_err().to_string();
        assert!(e.contains("already determined by"), "{a}, {b}: {e}");
        assert_eq!(sketch(&s).constraints.len(), count, "{a}, {b}: nothing added");
    }
}

/// The same with free curves whose own constraints already decide it: circle c2 is concentric
/// with c1 and equal to it, the line is tangent to c2 and its end lies on c2. Tangent on that end
/// and c1 adds the end on c1 and the tangent, and names what determines the tangent: at the end
/// it says the line is square to the radius there, so the shared centre and the tangent on c2
/// decide it, and the equal radius does not.
#[test]
fn tangent_at_an_end_names_the_constraints_that_determine_it() {
    for (a, b) in [("l1.end", "c1"), ("c1", "l1.end")] {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points": [[5, 3], [20, 3]]}));
        run(&mut s, "sketch.circle.center", json!({"center": [20, 8], "radius": 5}));
        run(&mut s, "sketch.circle.center", json!({"center": [40, 30], "radius": 2}));
        let mut id = |cmd: &str, p: Value| run(&mut s, cmd, p)["constraint"].as_str().unwrap_or_default().to_string();
        let concentric = id("sketch.constraint.concentric", json!({"a": "c1", "b": "c2"}));
        id("sketch.constraint.equal", json!({"a": "c1", "b": "c2"}));
        let tangent = id("sketch.constraint.tangent", json!({"a": "l1", "b": "c2"}));
        id("sketch.constraint.coincident", json!({"a": "l1.end", "b": "c2"}));
        let r = run(&mut s, "sketch.constraint.tangent", json!({"a": a, "b": b}));
        assert_eq!(r["redundant"], true, "{a}, {b}: {r}");
        assert_eq!(r["constraints"].as_array().map(Vec::len), Some(2), "{a}, {b}: {r}");
        let by = json!([format!("{concentric} (Concentric)"), format!("{tangent} (Tangent)")]);
        assert_eq!(r["determined_by"], by, "{a}, {b}: {r}");
    }
}

#[test]
fn a_fixed_second_pick_makes_the_first_move() {
    let mut s = line_and_circle();
    run(&mut s, "sketch.constraint.fix", json!({"entity": "l1"}));
    let l0 = snap(&s, "l1");
    let c0 = snap(&s, "c1");
    run(&mut s, "sketch.constraint.tangent", json!({"a": "c1", "b": "l1"}));
    assert!(same(&snap(&s, "l1"), &l0));
    assert!(!same(&snap(&s, "c1"), &c0));
    // Fixed first: the second moves as usual.
    let mut s = line_and_circle();
    run(&mut s, "sketch.constraint.fix", json!({"entity": "c1"}));
    let c0 = snap(&s, "c1");
    run(&mut s, "sketch.constraint.tangent", json!({"a": "c1", "b": "l1"}));
    assert!(same(&snap(&s, "c1"), &c0));
}

#[test]
fn two_fully_constrained_entities_conflict_and_nothing_moves() {
    let mut s = line_and_circle();
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["l1.start", "l1.end", "c1.center"]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["c1"], "type": "radius", "value": 5}));
    let si = run(&mut s, "sketch.inspect", json!({}));
    assert!(si["curves"].as_array().is_some_and(|c| c.iter().all(|c| c["fully_constrained"] == true)), "{si}");
    let before = sketch(&s);
    let e = s.execute("sketch.constraint.tangent", &json!({"a": "l1", "b": "c1"}));
    assert!(e.is_err(), "{e:?}");
    assert_eq!(sketch(&s), before);
}

#[test]
fn line_pairs_keep_the_first_line() {
    let lines = || {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [30, 2]], "connect": false}));
        run(&mut s, "sketch.line", json!({"points": [[5, 20], [25, 35]]}));
        s
    };
    let len = |s: &Session, l: &str| {
        let p = snap(s, l).0;
        p[0].dist(p[1])
    };
    for cmd in ["sketch.constraint.parallel", "sketch.constraint.perpendicular", "sketch.constraint.equal", "sketch.constraint.collinear"] {
        check_order(lines(), cmd, "l1", "l2");
        check_order(lines(), cmd, "l2", "l1");
        // The second line turns and slides; only Equal changes its length.
        let mut s = lines();
        let l0 = len(&s, "l2");
        run(&mut s, cmd, json!({"a": "l1", "b": "l2"}));
        if cmd != "sketch.constraint.equal" {
            assert!((len(&s, "l2") - l0).abs() < 1e-6, "{cmd}: {l0} -> {}", len(&s, "l2"));
        } else {
            assert!((len(&s, "l2") - len(&s, "l1")).abs() < 1e-6);
        }
    }
}

#[test]
fn circle_pairs_keep_the_first_circle() {
    let circles = || {
        let mut s = new_sketch();
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5, "connect": false}));
        run(&mut s, "sketch.circle.center", json!({"center": [30, 10], "radius": 8}));
        s
    };
    for cmd in ["sketch.constraint.concentric", "sketch.constraint.equal", "sketch.constraint.tangent"] {
        check_order(circles(), cmd, "c1", "c2");
        check_order(circles(), cmd, "c2", "c1");
    }
    // Equal resizes the second to the first.
    let mut s = circles();
    run(&mut s, "sketch.constraint.equal", json!({"a": "c2", "b": "c1"}));
    assert!((snap(&s, "c1").1.unwrap_or(0.0) - 8.0).abs() < 1e-9);
}

#[test]
fn point_constraints_keep_the_first_pick() {
    let pts = || {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [30, 0]]}));
        run(&mut s, "sketch.line", json!({"points": [[10, 10], [20, 25]]}));
        s
    };
    check_order(pts(), "sketch.constraint.coincident", "l2.start", "l1.end");
    check_order(pts(), "sketch.constraint.coincident", "l1.end", "l2.start");
    // Curve picked first, point second: the point goes onto the line.
    check_order(pts(), "sketch.constraint.coincident", "l1", "l2.start");
    // Midpoint: the point stays, the line moves.
    let mut s = pts();
    let p0 = snap(&s, "l2.end");
    run(&mut s, "sketch.constraint.midpoint", json!({"point": "l2.end", "line": "l1"}));
    assert!(same(&snap(&s, "l2.end"), &p0));
    // Symmetry: the first point and the line stay, the second mirrors.
    let mut s = pts();
    run(&mut s, "sketch.point", json!({"point": [3, 7]}));
    run(&mut s, "sketch.point", json!({"point": [4, -9]}));
    let (a0, l0) = (snap(&s, "p1"), snap(&s, "l1"));
    run(&mut s, "sketch.constraint.symmetry", json!({"a": "p1", "b": "p2", "line": "l1"}));
    assert!(same(&snap(&s, "p1"), &a0) && same(&snap(&s, "l1"), &l0));
    assert!(pt(&s, "p2").dist(cad_values::Vec2::new(3.0, -7.0)) < 1e-6, "{:?}", pt(&s, "p2"));
}

#[test]
fn coincident_line_pairs_resolve_ties_independently_of_pick_order() {
    for (a, b) in [("l1", "l2"), ("l2", "l1")] {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points":[[10,10],[30,10]],"infer":false,"connect":false}));
        run(&mut s, "sketch.line", json!({"points":[[10,20],[30,20]],"infer":false,"connect":false}));
        run(&mut s, "sketch.constraint.coincident", json!({"a":a,"b":b}));
        let sk = sketch(&s);
        let p = sk.resolve_point("l1.start").unwrap();
        let q = sk.resolve_point("l2.start").unwrap();
        assert!(sk.point(p).unwrap().dist(sk.point(q).unwrap()) < 1e-6);
        let count = sk.constraints.len();
        let result = run(&mut s, "sketch.constraint.coincident", json!({"a":b,"b":a}));
        assert_eq!(result["existing"], true);
        assert_eq!(sketch(&s).constraints.len(), count);
    }
}

#[test]
fn coincident_refuses_invalid_curve_pairs_atomically() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points":[[10,10],[30,10]],"infer":false,"connect":false}));
    run(&mut s, "sketch.circle.center", json!({"center":[40,40],"radius":5}));
    let before = serde_json::to_value(&s.doc).unwrap();
    let undo = s.undo.len();
    for (a, b, message) in [("l1", "l1", "distinct lines"), ("l1", "c1", "straight lines"), ("c1", "l1", "straight lines")] {
        let error = s.execute("sketch.constraint.coincident", &json!({"a":a,"b":b})).unwrap_err();
        assert!(error.to_string().contains(message), "{error}");
        assert_eq!(serde_json::to_value(&s.doc).unwrap(), before);
        assert_eq!(s.undo.len(), undo);
    }
}

// ---------------------------------------------------------------------------------------------
// Sketch Palette options

#[test]
fn palette_options_are_kept_with_each_sketch() {
    let mut s = new_sketch();
    let o = run(&mut s, "sketch.options", json!({}));
    assert_eq!(o["options"]["show_dimensions"], true);
    assert_eq!(o["options"]["slice"], false);
    let o = run(&mut s, "sketch.options", json!({"show_dimensions": false, "snap": false, "slice": true, "sketch_3d": true}));
    assert_eq!(o["options"]["show_dimensions"], false);
    assert_eq!(o["options"]["snap"], false);
    assert_eq!(o["options"]["slice"], true);
    let v = sketch(&s).view;
    assert!(v.hide_dimensions && v.no_snap && v.slice && v.three_d && !v.hide_points);
    // Another sketch starts with the defaults; the first keeps its options after finishing.
    let first = s.active_sketch.expect("sketch");
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XZ"}));
    assert_eq!(sketch(&s).view, solidcraft_sketch::SketchView::default());
    let o = run(&mut s, "sketch.options", json!({"sketch": first}));
    assert_eq!(o["options"]["show_dimensions"], false);
    // Saved with the design.
    let text = serde_json::to_string(&s.doc.sketch(first).expect("first").clone()).expect("json");
    let back: Sketch = serde_json::from_str(&text).expect("parse");
    assert!(back.view.slice);
    assert!(s.execute("sketch.options", &json!({"bogus": true})).is_err());
    // Undo restores the option.
    run(&mut s, "sketch.options", json!({"show_points": false}));
    run(&mut s, "edit.undo", json!({}));
    assert!(!sketch(&s).view.hide_points);
}

/// Construction Geometries is a display option of one sketch, saved with it, and it changes
/// nothing about the geometry: construction curves were already outside every profile, and
/// they still are while hidden. Centerlines are a line type of their own and keep showing. A
/// design written before the option existed carries no key for it and loads with construction
/// geometry shown.
#[test]
fn hiding_construction_geometry_is_per_sketch_saved_and_leaves_profiles_and_centerlines_alone() {
    use crate::view::sketch_curve_visible;
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 45], [40, 45]], "connect": false, "infer": false}));
    run(&mut s, "sketch.line", json!({"points": [[0, 55], [40, 55]], "connect": false, "infer": false}));
    run(&mut s, "sketch.construction", json!({"curves": ["l5"], "value": true}));
    run(&mut s, "sketch.centerline", json!({"curves": ["l6"], "value": true}));
    let (rect, construction, centerline) = (0, 4, 5);
    let profiles = run(&mut s, "sketch.inspect", json!({}))["profiles"].clone();
    assert_eq!(profiles.as_array().map(Vec::len), Some(1), "the rectangle is one profile: {profiles}");

    assert_eq!(run(&mut s, "sketch.options", json!({}))["options"]["show_construction"], true);
    let o = run(&mut s, "sketch.options", json!({"show_construction": false}));
    assert_eq!(o["options"]["show_construction"], false);
    let sk = sketch(&s);
    assert!(sk.view.hide_construction);
    assert!(!sketch_curve_visible(&sk, construction), "construction geometry is hidden");
    assert!(sketch_curve_visible(&sk, centerline), "a centerline is its own line type");
    assert!(sketch_curve_visible(&sk, rect), "ordinary geometry stays");
    // Hiding is display only: the curves, their line types and the profiles are untouched.
    let after = run(&mut s, "sketch.inspect", json!({}));
    assert_eq!(after["profiles"], profiles);
    assert_eq!(after["curves"][construction]["construction"], true);
    assert!(sketch(&s).curves[centerline].centerline, "the centerline keeps its line type");
    // Undo puts the option back.
    run(&mut s, "edit.undo", json!({}));
    assert!(!sketch(&s).view.hide_construction);
    run(&mut s, "sketch.options", json!({"show_construction": false}));

    // Another sketch shows construction geometry; the first keeps the option after finishing.
    let first = s.active_sketch.expect("sketch");
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XZ"}));
    assert_eq!(run(&mut s, "sketch.options", json!({}))["options"]["show_construction"], true);
    assert_eq!(run(&mut s, "sketch.options", json!({"sketch": first}))["options"]["show_construction"], false);

    // Saved with the design.
    let text = serde_json::to_string(s.doc.sketch(first).expect("first")).expect("json");
    assert!(text.contains("hide_construction"), "{text}");
    let back: Sketch = serde_json::from_str(&text).expect("parse");
    assert!(back.view.hide_construction);

    // An older design file has no `hide_construction` key at all: `SketchView`'s serde default
    // fills it in, and construction geometry shows, the way it did before the option existed.
    let older = r#"{"points":[{"id":"origin","pos":[0.0,0.0],"fixed":true}],"curves":[],"constraints":[],
        "view":{"hide_projected":true,"slice":true}}"#;
    let old: Sketch = serde_json::from_str(older).expect("an older sketch still loads");
    assert!(old.view.hide_projected && old.view.slice && !old.view.hide_construction);
}

// ---------------------------------------------------------------------------------------------
// Dragging

fn drag(s: &mut Session, e: &str, from: [f64; 2], to: [f64; 2]) {
    run(s, "sketch.drag", json!({"entity": e, "from": from, "to": to}));
}

fn v(x: f64, y: f64) -> cad_values::Vec2 {
    cad_values::Vec2::new(x, y)
}

/// The corners of the polygon drawn by `out`, in order, and its support circle's centre and radius.
fn polygon_shape(s: &Session, out: &Value) -> (Vec<cad_values::Vec2>, cad_values::Vec2, f64) {
    use solidcraft_sketch::CurveKind;
    let sk = sketch(s);
    let corners = out["curves"]
        .as_array()
        .unwrap()
        .iter()
        .map(|id| match &sk.curves[sk.curve_index(id.as_str().unwrap()).unwrap()].kind {
            CurveKind::Line { a, .. } => sk.point(*a).unwrap(),
            other => panic!("a side is a line: {other:?}"),
        })
        .collect();
    let support = &sk.curves[sk.curve_index(out["support_circle"].as_str().unwrap()).unwrap()].kind;
    let CurveKind::Circle { c, r } = support else { panic!("support circle: {support:?}") };
    (corners, sk.point(*c).unwrap(), *r)
}

/// A regular polygon: corners equally far from `c`, sides equally long.
fn assert_regular(corners: &[cad_values::Vec2], c: cad_values::Vec2, what: &str) {
    let n = corners.len();
    let reach: Vec<f64> = corners.iter().map(|q| q.dist(c)).collect();
    let sides: Vec<f64> = (0..n).map(|i| corners[i].dist(corners[(i + 1) % n])).collect();
    let even = |xs: &[f64]| xs.iter().all(|x| (x - xs[0]).abs() < 1e-6);
    assert!(even(&reach) && even(&sides), "{what}: corners {reach:?}, sides {sides:?}");
}

/// #7395: a circumscribed polygon had equal sides tangent to its circle only, which leaves every
/// other corner free (dof 9 for a hexagon); dragging its centre or a corner pulled it out of
/// shape. It is held regular now, as an inscribed one: dof 4 (centre, size, turn), and a drag
/// moves or turns it without deforming it.
#[test]
fn dragging_a_circumscribed_polygon_keeps_it_regular() {
    for sides in [4, 5, 6] {
        for drag_corner in [false, true] {
            let mut s = new_sketch();
            let out = run(&mut s, "sketch.polygon.circumscribed", json!({"center": [50, 50], "radius": 10, "sides": sides}));
            assert_eq!(out["sketch"]["dof"], 4, "{sides} sides: centre, size and turn only: {}", out["sketch"]);
            let (corners, c, r) = polygon_shape(&s, &out);
            assert_regular(&corners, c, "as drawn");
            assert!((r - 10.0).abs() < 1e-9);
            let support = out["support_circle"].as_str().unwrap();
            if drag_corner {
                let from = corners[0];
                let to = from + v(3.0, -4.0);
                drag(&mut s, &format!("{}.start", out["curves"][0].as_str().unwrap()), [from.x, from.y], [to.x, to.y]);
            } else {
                drag(&mut s, &format!("{support}.center"), [50.0, 50.0], [70.0, 60.0]);
            }
            run(&mut s, "sketch.drag_end", json!({}));
            let (corners, c, r) = polygon_shape(&s, &out);
            let what = format!("{sides} sides, dragged by its {}", if drag_corner { "corner" } else { "centre" });
            assert_regular(&corners, c, &what);
            let apothem = corners[0].dist(corners[1]) / (2.0 * (std::f64::consts::PI / sides as f64).det_tan());
            assert!((apothem - r).abs() < 1e-6, "{what}: the sides touch the support circle (apothem {apothem}, radius {r})");
            // A drag may change a free size by a hair (an inscribed polygon's too); the polygon
            // went from radius 10 to 8.02.
            if !drag_corner {
                assert!((r - 10.0).abs() < 1e-2 && c.dist(v(70.0, 60.0)) < 1e-6, "{what}: moved whole, radius {r}, centre {c:?}");
            }
        }
    }
}

/// A circumscribed polygon's radius, typed as an expression over a parameter, is a dimension
/// driven by it: the polygon follows the parameter. Its sides count, typed as an expression, is
/// read when the polygon is drawn (#20920).
#[test]
fn a_circumscribed_polygon_follows_a_radius_parameter() {
    let mut s = new_sketch();
    run(&mut s, "parameters.add", json!({"name": "r", "expression": "10 mm"}));
    run(&mut s, "parameters.add", json!({"name": "n", "expression": "5", "unit": ""}));
    let out = run(&mut s, "sketch.polygon.circumscribed", json!({"center": [0, 0], "radius": "r", "sides": "n"}));
    assert_eq!(out["curves"].as_array().unwrap().len(), 5, "sides read from the parameter n");
    assert_eq!(out["sketch"]["dof"], 1, "only the turn is free (the centre sits on the origin, the size is driven): {}", out["sketch"]);
    let (corners, _, r) = polygon_shape(&s, &out);
    assert!((r - 10.0).abs() < 1e-9);
    run(&mut s, "parameters.change", json!({"name": "r", "expression": "20 mm"}));
    let (corners_after, c, r) = polygon_shape(&s, &out);
    assert!((r - 20.0).abs() < 1e-6, "the polygon follows r: {r}");
    assert_regular(&corners_after, c, "after r changed");
    assert_eq!(corners.len(), corners_after.len());
    // A diameter works the same way.
    let out = run(&mut s, "sketch.polygon.circumscribed", json!({"center": [60, 0], "diameter": "2 * r", "sides": 4}));
    run(&mut s, "parameters.change", json!({"name": "r", "expression": "12 mm"}));
    let (_, _, r) = polygon_shape(&s, &out);
    assert!((r - 12.0).abs() < 1e-6, "the diameter follows 2 * r: {r}");
    let bad = s.execute("sketch.polygon.circumscribed", &json!({"center": [0, 0], "radius": 5, "sides": "n * 0.3"}));
    assert!(bad.is_err(), "a count that is not a whole number is refused");
}

#[test]
fn dragging_a_line_slides_it_and_an_end_keeps_the_other_end() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[10, 10], [40, 20]]}));
    drag(&mut s, "l1", [25.0, 15.0], [30.0, 25.0]);
    assert!(pt(&s, "l1.start").dist(v(15.0, 20.0)) < 1e-9 && pt(&s, "l1.end").dist(v(45.0, 30.0)) < 1e-9);
    drag(&mut s, "l1.end", [45.0, 30.0], [50.0, 0.0]);
    assert!(pt(&s, "l1.end").dist(v(50.0, 0.0)) < 1e-9);
    assert!(pt(&s, "l1.start").dist(v(15.0, 20.0)) < 1e-9);
}

#[test]
fn dragging_a_rectangle_side_moves_that_side_only() {
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 10], "p1": [40, 30]}));
    // l2 is the right side (x = 40): dragged right, it stays vertical, the left side stays.
    let left = snap(&s, "l4");
    drag(&mut s, "l2", [40.0, 20.0], [50.0, 20.0]);
    assert!(same(&snap(&s, "l4"), &left), "left side moved");
    let (a, b) = (pt(&s, "l2.start"), pt(&s, "l2.end"));
    assert!((a.x - 50.0).abs() < 1e-6 && (b.x - 50.0).abs() < 1e-6, "{a:?} {b:?}");
}

#[test]
fn dragging_circles_and_arcs() {
    let mut s = new_sketch();
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5, "connect": false}));
    // The edge changes the radius about a fixed centre; the centre moves the circle.
    drag(&mut s, "c1", [5.0, 0.0], [0.0, 8.0]);
    assert!((snap(&s, "c1").1.unwrap_or(0.0) - 8.0).abs() < 1e-9);
    assert!(pt(&s, "c1.center").dist(v(0.0, 0.0)) < 1e-9);
    drag(&mut s, "c1.center", [0.0, 0.0], [20.0, 5.0]);
    assert!(pt(&s, "c1.center").dist(v(20.0, 5.0)) < 1e-9);
    assert!((snap(&s, "c1").1.unwrap_or(0.0) - 8.0).abs() < 1e-9);
    run(&mut s, "sketch.arc.center_point", json!({"center": [50, 0], "start": [60, 0], "end": [50, 10]}));
    drag(&mut s, "a1", [57.07, 7.07], [50.0 + 200f64.sqrt(), 200f64.sqrt()]);
    assert!(pt(&s, "a1.center").dist(v(50.0, 0.0)) < 1e-9);
    assert!((snap(&s, "a1").1.unwrap_or(0.0) - 20.0).abs() < 1e-9, "{:?}", snap(&s, "a1"));
    assert!(pt(&s, "a1.start").dist(v(70.0, 0.0)) < 1e-9, "{:?}", pt(&s, "a1.start"));
}

/// A circle whose diameter is dimensioned can't change size, so a drag on its edge moves it, the
/// grabbed place staying under the pointer (#37811).
#[test]
fn dragging_the_edge_of_a_dimensioned_circle_moves_it() {
    let mut s = new_sketch();
    run(&mut s, "sketch.circle.center", json!({"center": [60, 0], "radius": 3}));
    run(&mut s, "sketch.dimension", json!({"entities": ["c1"], "value": "6"}));
    // Grabbed 3 mm right of the centre and taken by (7, 20): the centre goes to (67, 20).
    let out = run(&mut s, "sketch.drag", json!({"entity": "c1", "from": [63, 0], "to": [70, 20]}));
    assert!(pt(&s, "c1.center").dist(v(67.0, 20.0)) < 1e-9, "{:?}", pt(&s, "c1.center"));
    assert!((snap(&s, "c1").1.unwrap_or(0.0) - 3.0).abs() < 1e-9);
    assert_eq!(out["reached"].as_f64(), Some(1.0), "{out}");
    let at = &out["at"];
    assert!(v(at[0].as_f64().unwrap(), at[1].as_f64().unwrap()).dist(v(70.0, 20.0)) < 1e-9, "{out}");
}

/// Tangent to a large fixed circle, the same drag slides it round: the centres stay 20 + 3 apart,
/// and it lands where dragging its centre the same way does (#37811).
#[test]
fn dragging_the_edge_of_a_dimensioned_tangent_circle_slides_it_round() {
    let slid = |entity: &str, from: [f64; 2], to: [f64; 2]| {
        let mut s = new_sketch();
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 20}));
        run(&mut s, "sketch.constraint.fix", json!({"entity": "c1"}));
        run(&mut s, "sketch.circle.center", json!({"center": [23, 0], "radius": 3}));
        run(&mut s, "sketch.constraint.tangent", json!({"a": "c1", "b": "c2"}));
        run(&mut s, "sketch.dimension", json!({"entities": ["c2"], "value": "6"}));
        drag(&mut s, entity, from, to);
        assert!((snap(&s, "c2").1.unwrap_or(0.0) - 3.0).abs() < 1e-6);
        pt(&s, "c2.center")
    };
    let by_edge = slid("c2", [26.0, 0.0], [26.0, 8.0]);
    let by_centre = slid("c2.center", [23.0, 0.0], [23.0, 8.0]);
    assert!((by_edge.dist(v(0.0, 0.0)) - 23.0).abs() < 1e-6 && by_edge.y > 5.0, "{by_edge:?}");
    assert!(by_edge.dist(by_centre) < 1e-9, "{by_edge:?} {by_centre:?}");
}

/// An Equal to a dimensioned circle holds the radius too; an Equal between two free circles
/// does not, and the edge drag still resizes both (#37811).
#[test]
fn an_equal_circle_moves_by_its_edge_only_when_the_radius_is_held() {
    for dimensioned in [true, false] {
        let mut s = new_sketch();
        run(&mut s, "sketch.circle.center", json!({"center": [10, 40], "radius": 4}));
        run(&mut s, "sketch.circle.center", json!({"center": [50, 40], "radius": 4}));
        run(&mut s, "sketch.constraint.equal", json!({"a": "c1", "b": "c2"}));
        if dimensioned {
            run(&mut s, "sketch.dimension", json!({"entities": ["c1"], "type": "radius", "value": 4}));
        }
        // Grabbed at the right of c2 and taken 5 mm up and 3 mm right.
        drag(&mut s, "c2", [54.0, 40.0], [57.0, 45.0]);
        let (centre, radius) = (pt(&s, "c2.center"), snap(&s, "c2").1.unwrap_or(0.0));
        // Free, the radius becomes the distance from (50, 40) to (57, 45): √(49 + 25).
        let (at, r) = if dimensioned { (v(53.0, 45.0), 4.0) } else { (v(50.0, 40.0), 74f64.sqrt()) };
        assert!(centre.dist(at) < 1e-6 && (radius - r).abs() < 1e-6, "{dimensioned}: {centre:?} {radius}");
        assert!(pt(&s, "c1.center").dist(v(10.0, 40.0)) < 1e-6);
        assert!((snap(&s, "c1").1.unwrap_or(0.0) - r).abs() < 1e-6);
    }
}

/// An arc with a radius dimension, grabbed on its curve, moves whole (#37811).
#[test]
fn dragging_the_edge_of_a_dimensioned_arc_moves_it_with_its_ends() {
    let mut s = new_sketch();
    run(&mut s, "sketch.arc.center_point", json!({"center": [50, 30], "start": [60, 30], "end": [50, 40]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["a1"], "type": "radius", "value": 10}));
    drag(&mut s, "a1", [57.07, 37.07], [62.07, 40.07]);
    for (id, at) in [("a1.center", v(55.0, 33.0)), ("a1.start", v(65.0, 33.0)), ("a1.end", v(55.0, 43.0))] {
        assert!(pt(&s, id).dist(at) < 1e-9, "{id}: {:?}", pt(&s, id));
    }
}

#[test]
fn dragging_a_conic_reads_rho_off_the_cursor_and_its_apex_slides_like_any_point() {
    let mut s = new_sketch();
    run(&mut s, "sketch.conic", json!({"start": [0, 0], "end": [40, 0], "apex": [20, 20]}));
    let rho = |s: &Session| match sketch(s).curves[0].kind {
        solidcraft_sketch::CurveKind::Conic { rho, .. } => rho,
        ref k => panic!("not a conic: {k:?}"),
    };
    assert!((rho(&s) - 0.5).abs() < 1e-9, "default rho: {}", rho(&s));

    // Grabbed on the curve itself (its midpoint, at the default rho of 0.5): `rho` follows the
    // cursor, read off where it falls between the chord's midpoint (20, 0) and the apex (20,
    // 20). The three defining points stay exactly where they were.
    drag(&mut s, "n1", [20.0, 10.0], [20.0, 14.0]);
    assert!((rho(&s) - 0.7).abs() < 1e-6, "rho after drag: {}", rho(&s));
    assert!(pt(&s, "n1.start").dist(v(0.0, 0.0)) < 1e-9);
    assert!(pt(&s, "n1.end").dist(v(40.0, 0.0)) < 1e-9);
    assert!(pt(&s, "n1.apex").dist(v(20.0, 20.0)) < 1e-9);

    // Grabbed on the apex itself: it slides like any other point (not a `rho` edit), and `rho`
    // is unaffected.
    drag(&mut s, "n1.apex", [20.0, 20.0], [10.0, 30.0]);
    assert!(pt(&s, "n1.apex").dist(v(10.0, 30.0)) < 1e-9);
    assert!((rho(&s) - 0.7).abs() < 1e-6, "rho after apex drag: {}", rho(&s));
}

#[test]
fn constrained_geometry_resists_drags() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[10, 10], [40, 10]]}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["l1.start", "l1.end"]}));
    let l0 = snap(&s, "l1");
    drag(&mut s, "l1", [25.0, 10.0], [25.0, 30.0]);
    assert!(same(&snap(&s, "l1"), &l0));
    // A horizontal line dragged at its end stays horizontal; its length dimension holds.
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[10, 10], [40, 10]]}));
    run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": "l1"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": 30}));
    drag(&mut s, "l1.end", [40.0, 10.0], [45.0, 20.0]);
    let (a, b) = (pt(&s, "l1.start"), pt(&s, "l1.end"));
    assert!((a.y - b.y).abs() < 1e-6 && (a.dist(b) - 30.0).abs() < 1e-6, "{a:?} {b:?}");
}

/// How the arm's link lengths are set.
#[derive(Clone, Copy, Debug)]
enum Links {
    /// Length dimensions on both links.
    Dimensioned,
    /// Equal to fixed reference lines (no length dimension anywhere).
    EqualToFixed,
}

/// Two-link arm: shoulder `l1.start` fixed, |l1| = 30 and |l2| = 20, the hand `l2.end` dragged
/// in one `sketch.drag` call along a straight path that stays clear of the singular poses. The
/// elbow has two solutions for every hand position; a drag must keep the one it started on.
/// 1000 deterministic cases (fixed-seed LCG). Returns (elbow flips, drags that stopped short).
fn arm_drags(links: Links) -> (usize, usize) {
    use std::f64::consts::TAU;
    let (a, b) = (30.0, 20.0);
    let (lo, hi) = ((a - b) + 3.0, a + b - 3.0);
    let mut s = new_sketch();
    // Away from the sketch origin so nothing connects to it.
    let o = v(200.0, 100.0);
    run(&mut s, "sketch.line", json!({"points": [[o.x, o.y], [o.x + a, o.y], [o.x + a, o.y + b]], "ids": ["l1", "l2"]}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["l1.start"]}));
    match links {
        Links::Dimensioned => {
            run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": a}));
            run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": b}));
        }
        Links::EqualToFixed => {
            run(&mut s, "sketch.line", json!({"points": [[o.x, o.y - 100.0], [o.x + a, o.y - 100.0]], "ids": ["r1"]}));
            run(&mut s, "sketch.line", json!({"points": [[o.x, o.y - 120.0], [o.x + b, o.y - 120.0]], "ids": ["r2"]}));
            run(&mut s, "sketch.constraint.fix", json!({"entities": ["r1", "r2"]}));
            run(&mut s, "sketch.constraint.equal", json!({"a": "r1", "b": "l1"}));
            run(&mut s, "sketch.constraint.equal", json!({"a": "r2", "b": "l2"}));
        }
    }
    let id = s.active_sketch.expect("sketch");
    let sk0 = sketch(&s);
    assert_eq!(sk0.constraints.iter().any(|c| c.kind.is_dimension()), matches!(links, Links::Dimensioned));
    let ix = |r: &str| sk0.resolve_point(r).unwrap_or_else(|| panic!("no point {r}"));
    let (p1, p2, p3) = (ix("l1.start"), ix("l1.end"), ix("l2.end"));
    let p2b = ix("l2.start");
    let side = |sk: &Sketch| {
        let (x1, x2, x3) = (sk.points[p1].pos, sk.points[p2].pos, sk.points[p3].pos);
        (x3 - x1).cross(x2 - x1).signum()
    };
    let mut seed = 11u64;
    let mut rnd = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 11) as f64 / (1u64 << 53) as f64
    };
    let (mut kept, mut flips, mut short) = (0, 0, 0);
    while kept < 1000 {
        let th1 = rnd() * TAU;
        let bend = (0.4 + rnd() * 2.2) * if rnd() < 0.5 { 1.0 } else { -1.0 };
        let v2 = o + v(a * th1.det_cos(), a * th1.det_sin());
        let v3 = v2 + v(b * (th1 + bend).det_cos(), b * (th1 + bend).det_sin());
        let (tr, tt) = (lo + rnd() * (hi - lo), rnd() * TAU);
        let to = o + v(tr * tt.det_cos(), tr * tt.det_sin());
        let clear = |p: cad_values::Vec2| (lo..=hi).contains(&p.dist(o));
        if !(0..=100).all(|i| clear(v3 + (to - v3) * (i as f64 / 100.0))) {
            continue;
        }
        kept += 1;
        {
            let sk = s.doc_mut().sketch_mut(id).expect("sketch");
            for (p, at) in [(p1, o), (p2, v2), (p2b, v2), (p3, v3)] {
                sk.points[p].pos = at;
            }
        }
        let before = side(&sketch(&s));
        drag(&mut s, "l2.end", [v3.x, v3.y], [to.x, to.y]);
        let sk = sketch(&s);
        if side(&sk) != before {
            flips += 1;
        }
        if sk.points[p3].pos.dist(to) > 1e-6 {
            short += 1;
        }
    }
    (flips, short)
}

#[test]
fn a_dragged_two_link_arm_keeps_its_elbow_side() {
    for links in [Links::Dimensioned, Links::EqualToFixed] {
        let (flips, short) = arm_drags(links);
        eprintln!("two-link arm ({links:?}), one-call drags: {flips}/1000 elbow flips, {short} stopped short");
        assert_eq!(flips, 0, "{links:?}: elbow flipped in {flips}/1000 drags");
        assert_eq!(short, 0, "{links:?}: {short}/1000 drags stopped short of the cursor");
    }
}

/// Each step of a drag is seeded on the positions from before it, so even a drag made in one
/// step (one held solve from the grab to the cursor) keeps the elbow of an arm whose links are
/// dimensioned or held equal to fixed lines (the seed reads both).
#[test]
fn a_single_step_arm_drag_keeps_its_elbow_side() {
    for links in [Links::Dimensioned, Links::EqualToFixed] {
        let (flips, short) = super::drag::step_cap::with(1, || arm_drags(links));
        eprintln!("two-link arm ({links:?}), one-step drags: {flips}/1000 elbow flips, {short} stopped short");
        assert_eq!(flips, 0, "{links:?}: elbow flipped in {flips}/1000 one-step drags");
        assert_eq!(short, 0, "{links:?}: {short}/1000 one-step drags stopped short of the cursor");
    }
}

/// Two-link arm (shoulder fixed, |l1| = 30, |l2| = 20) with a thin triangle (sides 3.9, 2, 2)
/// hanging off the hand: pinned there at one point, free to turn about it. The hand is dragged
/// in one `sketch.drag` call along a straight path clear of the arm's singular poses, `n`
/// deterministic cases with the triangle at random turns and on either side. Returns the drags
/// that turned the triangle over.
fn hanging_triangle_flips(n: usize) -> usize {
    use std::f64::consts::TAU;
    let (a, b) = (30.0, 20.0);
    let (lo, hi) = ((a - b) + 3.0, a + b - 3.0);
    let o = v(200.0, 100.0);
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[o.x, o.y], [o.x + a, o.y], [o.x + a, o.y + b]], "ids": ["l1", "l2"]}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["l1.start"]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": a}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": b}));
    let hand = pt(&s, "l2.end");
    let (q, r) = (hand + v(3.9, 0.0), hand + v(1.95, (4.0f64 - 1.95 * 1.95).sqrt()));
    run(&mut s, "sketch.line", json!({"points": [[hand.x, hand.y], [q.x, q.y], [r.x, r.y], [hand.x, hand.y]], "ids": ["t1", "t2", "t3"]}));
    for (l, value) in [("t1", 3.9), ("t2", 2.0), ("t3", 2.0)] {
        run(&mut s, "sketch.dimension", json!({"entities": [l], "value": value}));
    }
    let id = s.active_sketch.expect("sketch");
    let sk0 = sketch(&s);
    let ix = |r: &str| sk0.resolve_point(r).unwrap_or_else(|| panic!("no point {r}"));
    let (p1, p2, p2b, p3) = (ix("l1.start"), ix("l1.end"), ix("l2.start"), ix("l2.end"));
    let (t1a, t1b, t2a, t2b, t3a, t3b) = (ix("t1.start"), ix("t1.end"), ix("t2.start"), ix("t2.end"), ix("t3.start"), ix("t3.end"));
    let side = |s: &Session| (pt(s, "t1.end") - pt(s, "l2.end")).cross(pt(s, "t2.end") - pt(s, "l2.end")).signum();
    let mut seed = 23u64;
    let mut rnd = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 11) as f64 / (1u64 << 53) as f64
    };
    let (mut kept, mut flips) = (0, 0);
    while kept < n {
        let th1 = rnd() * TAU;
        let bend = (0.4 + rnd() * 2.2) * if rnd() < 0.5 { 1.0 } else { -1.0 };
        let v2 = o + v(a * th1.det_cos(), a * th1.det_sin());
        let v3 = v2 + v(b * (th1 + bend).det_cos(), b * (th1 + bend).det_sin());
        let (tr, tt) = (lo + rnd() * (hi - lo), rnd() * TAU);
        let to = o + v(tr * tt.det_cos(), tr * tt.det_sin());
        let clear = |p: cad_values::Vec2| (lo..=hi).contains(&p.dist(o));
        if !(0..=100).all(|i| clear(v3 + (to - v3) * (i as f64 / 100.0))) {
            continue;
        }
        kept += 1;
        let turn = rnd() * TAU;
        let u = cad_values::Vec2::from_angle(turn);
        let normal = u.perp() * if rnd() < 0.5 { 1.0 } else { -1.0 };
        let (tq, tr) = (v3 + u * 3.9, v3 + u * 1.95 + normal * (4.0f64 - 1.95 * 1.95).sqrt());
        {
            let sk = s.doc_mut().sketch_mut(id).expect("sketch");
            for (p, at) in [(p1, o), (p2, v2), (p2b, v2), (p3, v3), (t1a, v3), (t1b, tq), (t2a, tq), (t2b, tr), (t3a, tr), (t3b, v3)] {
                sk.points[p].pos = at;
            }
        }
        let before = side(&s);
        let r = run(&mut s, "sketch.drag", json!({"entity": "l2.end", "from": [v3.x, v3.y], "to": [to.x, to.y]}));
        assert_eq!(r["sketch"]["solved"], json!(true), "{r}");
        assert!(pt(&s, "l2.end").dist(to) < 1e-6, "{:?} vs {to:?}: {r}", pt(&s, "l2.end"));
        if side(&s) != before {
            flips += 1;
        }
    }
    flips
}

/// A rigid cluster pinned at a single point is placed by its reference pose (turned about the
/// pin, never reflected): a thin triangle hanging off a dragged arm's hand never turns over,
/// however few steps the drag takes.
#[test]
fn a_triangle_hanging_off_a_dragged_point_keeps_its_side() {
    let flips: Vec<(usize, usize)> =
        [1, 2, 4, usize::MAX].into_iter().map(|cap| (cap, super::drag::step_cap::with(cap, || hanging_triangle_flips(100)))).collect();
    eprintln!("thin triangle on a dragged hand, (step cap, turned over /100): {flips:?}");
    assert!(flips.iter().all(|(_, f)| *f == 0), "{flips:?}");
}

/// Two-link arm with both ends fixed: the elbow is pinned to one of two places. Its drags (one
/// step each) to `n` cursors across the shoulder-hand line all fail their held solve and leave
/// the elbow placed there; returns how many of the sketch's own solves that follow put it on
/// the other side. `move_point`: moved by `sketch.move_point` rather than `sketch.drag`.
fn pinned_elbow_flips(n: usize, move_point: bool) -> usize {
    let o = v(200.0, 100.0);
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[o.x, o.y], [o.x + 30.0, o.y + 10.0], [o.x + 40.0, o.y]], "ids": ["l1", "l2"]}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["l1.start", "l2.end"]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": 30}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": 20}));
    let start = s.doc.clone();
    let side = |s: &Session| (pt(s, "l2.end") - pt(s, "l1.start")).cross(pt(s, "l1.end") - pt(s, "l1.start")).signum();
    let before = side(&s);
    let mut flips = 0;
    for i in 0..n {
        s.doc = start.clone();
        let elbow = pt(&s, "l1.end");
        // Across the line, spread along it.
        let to = o + v(-10.0 + 60.0 * i as f64 / n as f64, -2.0 - 20.0 * ((i * 7) % n) as f64 / n as f64);
        let r = if move_point {
            run(&mut s, "sketch.move_point", json!({"point": "l1.end", "to": [to.x, to.y]}))
        } else {
            run(&mut s, "sketch.drag", json!({"entity": "l1.end", "from": [elbow.x, elbow.y], "to": [to.x, to.y]}))
        };
        assert_eq!(r["sketch"]["solved"], json!(true), "{r}");
        if side(&s) != before {
            flips += 1;
        }
    }
    flips
}

/// A drag whose held solve fails leaves the step placed for the sketch's own solve, which keeps
/// the orientation of the last solved state: an elbow pinned by both ends of its arm, dragged
/// across the shoulder-hand line in one step, stays on its side.
#[test]
fn a_failed_drag_step_keeps_the_last_solved_orientation() {
    for move_point in [false, true] {
        let flips = super::drag::step_cap::with(1, || pinned_elbow_flips(50, move_point));
        eprintln!("pinned elbow, one-step moves across the line (move_point {move_point}): {flips}/50 flips");
        assert_eq!(flips, 0, "move_point {move_point}");
    }
}

/// #37797: `l3` starts at (4, 3), where a fixed radius of the circle of radius 5 ends, is tangent
/// to the circle and ends on the fixed line y = 25. The only such line runs along 4x + 3y = 25, so
/// its free end is at ((25 - 3 * 25) / 4, 25) = (-12.5, 25). The stored end is then moved to
/// (-14, 25), which the evaluation solves back.
fn held_tangent_line(start: [f64; 2]) -> Session {
    let mut s = new_sketch();
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [4, 3]]}));
    run(&mut s, "sketch.line", json!({"points": [[-90, 25], [90, 25]]}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["c1", "l1", "l2"], "fixed": true}));
    run(&mut s, "sketch.line", json!({"points": [[4, 3], [-12, 25]]}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "l3.end", "b": "l2"}));
    run(&mut s, "sketch.constraint.tangent", json!({"a": "l3", "b": "c1"}));
    let id = s.active_sketch.unwrap();
    let mut sk = super::sketch_store::read(&s.doc, id).unwrap().clone();
    let (end, shared) = (sk.resolve_point("l3.end").unwrap(), sk.resolve_point("l1.end").unwrap());
    sk.points[end].pos = v(-14.0, 25.0);
    sk.points[shared].pos = v(start[0], start[1]);
    let mut doc = (*s.doc).clone();
    super::sketch_store::write(&mut doc, id, sk).unwrap();
    s.set_doc(doc);
    s
}

/// #37797: no step of a drag of a line with no freedom can be solved, and where the drag placed it
/// the solver doesn't find its way back: the last solved state goes back instead.
#[test]
fn a_drag_of_a_held_line_that_cannot_solve_leaves_it_solved() {
    let far = [500.0, -300.0];
    for (command, p) in [
        ("sketch.drag", json!({"entity": "l3.end", "from": [-12.5, 25.0], "to": far})),
        ("sketch.drag", json!({"entity": "l3", "from": [-5.0, 14.0], "to": far})),
        ("sketch.move_points", json!({"moves": [{"point": "l3.end", "to": far}, {"point": "l3.end", "to": [500.0, -290.0]}]})),
    ] {
        let mut s = held_tangent_line([4.0, 3.0]);
        let r = run(&mut s, command, p.clone());
        assert_eq!(r["sketch"]["solved"], json!(true), "{command} {p}: {r}");
        // The tangent meets the circle at a fixed point of it, which the solver places to about
        // 1e-3 along y = 25.
        let end = pt(&s, "l3.end");
        assert!(end.dist(v(-12.5, 25.0)) < 2e-3, "{command} {p}: {end:?}");
    }
}

/// A sketch that fails before the drag keeps the step the drag placed: with the shared point at
/// (0, 1), inside the circle, no line from it is tangent.
#[test]
fn a_drag_of_a_failing_sketch_keeps_the_step_it_placed() {
    let mut s = held_tangent_line([0.0, 1.0]);
    let r = run(&mut s, "sketch.drag", json!({"entity": "l3.end", "from": [-14.0, 25.0], "to": [500.0, -300.0]}));
    assert_eq!(r["sketch"]["solved"], json!(false), "{r}");
    assert!(pt(&s, "l3.end").dist(v(500.0, -300.0)) < 1e-9, "{r}");
}

/// After a failed step the drag follows as far as the geometry can, and `reached` says how far:
/// an arm's hand (reach 50) dragged in one step from 49 to 50.5 from its shoulder gets about
/// two thirds of the way.
#[test]
fn a_drag_follows_up_to_where_its_step_fails() {
    let o = v(200.0, 100.0);
    let mut s = new_sketch();
    // Elbow bent so the hand is 49 from the shoulder, along +x.
    let c = (30.0f64 * 30.0 + 49.0 * 49.0 - 20.0 * 20.0) / (2.0 * 30.0 * 49.0);
    let elbow = o + v(30.0 * c, 30.0 * (1.0 - c * c).sqrt());
    run(&mut s, "sketch.line", json!({"points": [[o.x, o.y], [elbow.x, elbow.y], [o.x + 49.0, o.y]], "ids": ["l1", "l2"]}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["l1.start"]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": 30}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": 20}));
    assert_eq!(drag_steps(&s, "l2.end", [o.x + 49.0, o.y], [o.x + 50.5, o.y]), 1);
    let r = run(&mut s, "sketch.drag", json!({"entity": "l2.end", "from": [o.x + 49.0, o.y], "to": [o.x + 50.5, o.y]}));
    let reached = r["reached"].as_f64().unwrap_or(f64::NAN);
    eprintln!("arm hand past its reach in one step: {r}");
    assert!((1.0 / 1.5 - 1.0 / 16.0..=1.0 / 1.5).contains(&reached), "{r}");
    assert_eq!(r["sketch"]["solved"], json!(true), "{r}");
}

/// The test-only step cap limits the steps a drag takes, not the plan tests read, and is
/// restored when the capped code panics.
#[test]
fn the_step_cap_leaves_the_plan_and_is_restored() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[100, 0], [120, 0]], "ids": ["l1"]}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["l1.start"]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": 20}));
    let uncapped = super::drag::step_cap::get();
    let plan = drag_steps(&s, "l1.end", [120.0, 0.0], [100.0, 20.0]);
    assert!(plan > 1);
    assert_eq!(super::drag::step_cap::with(1, || drag_steps(&s, "l1.end", [120.0, 0.0], [100.0, 20.0])), plan);
    assert_eq!(super::drag::step_cap::get(), uncapped);
    assert!(std::panic::catch_unwind(|| super::drag::step_cap::with(1, || panic!("capped"))).is_err());
    assert_eq!(super::drag::step_cap::get(), uncapped);
}

/// Stored (counter-clockwise) sweep of an arc, degrees in [0, 360).
fn sweep_deg(s: &Session, arc: &str) -> f64 {
    let sk = sketch(s);
    let Some(solidcraft_sketch::CurveKind::Arc { c, a, b }) = sk.curve_index(arc).map(|i| sk.curves[i].kind.clone()) else { panic!("no arc {arc}") };
    let (c, a, b) = (sk.points[c].pos, sk.points[a].pos, sk.points[b].pos);
    ((b - c).angle() - (a - c).angle()).rem_euclid(std::f64::consts::TAU).to_degrees()
}

/// A free arc of radius 10 about a fixed centre (50, 50), from angle 0 sweeping `sweep`°.
fn free_arc(sweep: f64) -> Session {
    let mut s = new_sketch();
    run(&mut s, "sketch.arc.center_point", json!({"center": [50, 50], "start": [60, 50], "sweep": sweep, "id": "a1"}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["a1.center"]}));
    s
}

fn on_arc(deg: f64) -> [f64; 2] {
    let t = deg.to_radians();
    [50.0 + 10.0 * t.det_cos(), 50.0 + 10.0 * t.det_sin()]
}

/// An arc's end dragged through its start never wraps the sweep (15° → 0° → 345°, or
/// 330° → 360° → 30°): the arc stops short, in one call or in many.
#[test]
fn a_dragged_arc_end_never_wraps_through_its_start() {
    // One call, clockwise through the start: 90° → -60°.
    let mut s = free_arc(90.0);
    drag(&mut s, "a1.end", on_arc(90.0), on_arc(-60.0));
    let sw = sweep_deg(&s, "a1");
    eprintln!("free arc, CW one call 90° → -60°: sweep {sw:.1}°");
    assert!(sw > 0.0 && sw < 30.0, "CW one call: sweep {sw}°");
    // One call, counter-clockwise past a full turn: 330° → 390°.
    let mut s = free_arc(330.0);
    drag(&mut s, "a1.end", on_arc(330.0), on_arc(390.0));
    let sw = sweep_deg(&s, "a1");
    eprintln!("free arc, CCW one call 330° → 390°: sweep {sw:.1}°");
    assert!(sw > 330.0 && sw < 360.0, "CCW one call: sweep {sw}°");
    // 30° calls, clockwise: 90 → -60.
    let mut s = free_arc(90.0);
    let mut last = 90.0;
    let mut log = Vec::new();
    for deg in [60.0, 30.0, 0.0, -30.0, -60.0] {
        drag(&mut s, "a1.end", on_arc(last), on_arc(deg));
        last = deg;
        log.push(sweep_deg(&s, "a1"));
    }
    eprintln!("free arc, CW 30° calls: sweeps {log:.1?}");
    assert!(log.windows(2).all(|w| w[1] <= w[0] + 1e-9) && log.iter().all(|&x| x > 0.0), "CW calls: {log:?}");
    // 30° calls, counter-clockwise: 90 → 450.
    let mut s = free_arc(90.0);
    let mut last = 90.0;
    let mut log = Vec::new();
    for deg in (4..=15).map(|i| (i * 30) as f64) {
        drag(&mut s, "a1.end", on_arc(last), on_arc(deg));
        last = deg;
        log.push(sweep_deg(&s, "a1"));
    }
    eprintln!("free arc, CCW 30° calls: sweeps {log:.1?}");
    assert!(log.windows(2).all(|w| w[1] >= w[0] - 1e-9) && log.iter().all(|&x| x < 360.0), "CCW calls: {log:?}");
    assert!(log.last().is_some_and(|&x| x > 330.0), "CCW calls: {log:?}");
}

/// #39568: a drag step that would wrap an arc is undone together with what the driven angle
/// between the arc's radii read there. The end goes 70° on along the chord, in 5 steps of at most
/// a quarter of the radius. From 330° the second ends at atan2(-0.43, 8.26) = -3.0°, a sweep of
/// 357.0°, and the third would end at atan2(1.86, 8.06) = 13.0°, past the start: the drag stops at
/// 357.0°. An angle left at the undone 13.0° would count as one below half a turn, so the next
/// solve would swap its lines and read 3.0°. From 30° it is the same turned over: 3.0° stays, and
/// the undone step reads 347.0°.
#[test]
fn a_driven_angle_stays_as_it_was_when_a_drag_undoes_a_step() {
    for (sweep, to, stops) in [(330.0, 400.0, 357.0), (30.0, -40.0, 3.0)] {
        let mut s = free_arc(sweep);
        for (line, end) in [("la", "a1.start"), ("lb", "a1.end")] {
            let at = pt(&s, end);
            run(&mut s, "sketch.line", json!({"points": [[50, 50], [at.x, at.y]], "ids": [line], "connect": false}));
            run(&mut s, "sketch.constraint.coincident", json!({"a": "a1.center", "b": format!("{line}.start")}));
            run(&mut s, "sketch.constraint.coincident", json!({"a": end, "b": format!("{line}.end")}));
        }
        let id = s.active_sketch.unwrap();
        let sk = s.doc_mut().sketch_mut(id).unwrap();
        let lines = (sk.curve_index("la").unwrap(), sk.curve_index("lb").unwrap());
        let angle = solidcraft_sketch::ConstraintKind::Angle { a: lines.0, b: lines.1, value: f64::to_radians(sweep), flip: false };
        let k = sk.add_constraint(angle, None).unwrap();
        sk.constraints.iter_mut().find(|c| c.id == k).unwrap().driven = true;
        s.refresh();
        drag(&mut s, "a1.end", on_arc(sweep), on_arc(to));
        let left = sweep_deg(&s, "a1");
        assert!((left - stops).abs() < 0.1, "from {sweep}°: the drag stops at {left}°");
        let sk = sketch(&s);
        let kind = &sk.constraints.iter().find(|c| c.id == k).unwrap().kind;
        let solidcraft_sketch::ConstraintKind::Angle { a, b, value, .. } = *kind else { panic!("{kind:?}") };
        assert_eq!((a, b), lines, "from {sweep}°: its lines keep their order");
        assert!((value.to_degrees() - left).abs() < 1e-6, "from {sweep}°: it reads {}° on a sweep of {left}°", value.to_degrees());
    }
}

/// A fillet (radius 5, tangent to both legs) whose second leg is dragged round the corner
/// 90° → 174° → 14° → 90° in 2° calls stays inside the corner; with a 40 mm leg the leg turns
/// over near 14° (the tangent length passes 40) and comes back on the way up.
#[test]
fn a_dragged_fillet_stays_in_its_corner() {
    for (leg, strict) in [(80.0, true), (40.0, false)] {
        let mut s = new_sketch();
        let o = v(100.0, 100.0);
        run(&mut s, "sketch.line", json!({"points": [[o.x + 40.0, o.y], [o.x, o.y], [o.x, o.y + leg]], "ids": ["l1", "l2"]}));
        run(&mut s, "sketch.fillet", json!({"point": "l1.end", "radius": 5}));
        run(&mut s, "sketch.constraint.fix", json!({"entities": ["l1.start"]}));
        run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": "l1", "mode": "horizontal"}));
        let sk0 = sketch(&s);
        let arc = sk0.curves.iter().position(|c| matches!(c.kind, solidcraft_sketch::CurveKind::Arc { .. })).expect("fillet arc");
        let arc_id = sk0.curves[arc].id.clone();
        let inside = |s: &Session| {
            let sk = sketch(s);
            let side = |p: cad_values::Vec2, a: cad_values::Vec2, b: cad_values::Vec2| (b - a).cross(p - a).signum();
            let c = sk.center(arc).expect("centre");
            let (p0, k1, k2, p3) = (pt(s, "l1.start"), pt(s, "l1.end"), pt(s, "l2.start"), pt(s, "l2.end"));
            let r = sk.radius(arc).unwrap_or(0.0);
            side(c, p0, k1) == side(p3, p0, k1) && side(c, k2, p3) == side(p0, k2, p3) && (r - 5.0).abs() < 1e-6
        };
        assert!(inside(&s));
        let mut path: Vec<f64> = (45..=87).map(|i| (i * 2) as f64).collect();
        path.extend((7..=87).rev().map(|i| (i * 2) as f64));
        path.extend((8..=45).map(|i| (i * 2) as f64));
        let corner = o;
        let at = |deg: f64| {
            let t = deg.to_radians();
            [corner.x + leg * t.det_cos(), corner.y + leg * t.det_sin()]
        };
        let mut bad = Vec::new();
        let mut last = at(90.0);
        for deg in path {
            let to = at(deg);
            drag(&mut s, "l2.end", last, to);
            last = to;
            let sw = sweep_deg(&s, &arc_id);
            if !(inside(&s) && sw < 180.0) {
                bad.push(deg);
            }
        }
        if strict {
            assert!(bad.is_empty(), "leg {leg}: bad states at {bad:?}");
        }
        assert!(inside(&s) && sweep_deg(&s, &arc_id) < 180.0, "leg {leg}: did not recover (bad at {bad:?})");
    }
}

/// Hostile `from` / `to` are refused and change nothing; a zero-length drag changes nothing.
#[test]
fn hostile_drags_change_nothing() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[10, 10], [40, 20]]}));
    let l0 = snap(&s, "l1");
    for bad in [json!(f64::NAN), json!(f64::INFINITY), json!(1e300), json!(-1e300), json!("x"), json!([1.0]), json!(null)] {
        for (from, to) in [(json!([10, 10]), json!([bad.clone(), 0])), (json!([bad.clone(), 0]), json!([10, 10]))] {
            for e in ["l1", "l1.end"] {
                let r = s.execute("sketch.drag", &json!({"entity": e, "from": from.clone(), "to": to.clone()}));
                assert!(r.is_err(), "{e} {from} {to}: {r:?}");
                assert!(same(&snap(&s, "l1"), &l0));
            }
        }
        assert!(s.execute("sketch.move_point", &json!({"point": "l1.end", "to": [bad.clone(), 0]})).is_err());
        assert!(same(&snap(&s, "l1"), &l0));
    }
    drag(&mut s, "l1", [20.0, 10.0], [20.0, 10.0]);
    drag(&mut s, "l1.end", [40.0, 20.0], [40.0, 20.0]);
    run(&mut s, "sketch.move_point", json!({"point": "l1.end", "to": [40, 20]}));
    assert!(same(&snap(&s, "l1"), &l0));
    // A huge (but finite, in-range) jump on a constrained group is capped and never panics.
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": 30}));
    assert_eq!(drag_steps(&s, "l1.end", [40.0, 20.0], [9.0e8, -9.0e8]), 64);
    drag(&mut s, "l1.end", [40.0, 20.0], [9.0e8, -9.0e8]);
    let (a, b) = (pt(&s, "l1.start"), pt(&s, "l1.end"));
    assert!(a.is_finite() && b.is_finite(), "{a:?} {b:?}");
}

/// The solves a drag of `entity` from `from` to `to` would take.
fn drag_steps(s: &Session, entity: &str, from: [f64; 2], to: [f64; 2]) -> usize {
    let sk = sketch(s);
    let e = super::ent(&sk, entity).unwrap_or_else(|| panic!("no entity {entity}"));
    super::drag::drag_steps(&sk, e, v(from[0], from[1]), v(to[0], to[1]))
}

/// Continuation costs nothing on a normal mouse frame: a short move next to the geometry is one
/// held solve, as it was before; only a long one is split.
#[test]
fn a_short_drag_is_a_single_solve() {
    let mut s = new_sketch();
    // Ten dimensioned 20 × 10 rectangles, free to move (clear of the origin).
    for i in 0..10 {
        let x = 100.0 + 30.0 * i as f64;
        let r = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [x, 0], "p1": [x + 20.0, 10]}));
        let c = curve_ids(&r);
        run(&mut s, "sketch.dimension", json!({"entities": [c[0]], "value": 20}));
        run(&mut s, "sketch.dimension", json!({"entities": [c[1]], "value": 10}));
    }
    assert_eq!(drag_steps(&s, "l1.end", [120.0, 0.0], [120.5, 0.3]), 1);
    assert_eq!(drag_steps(&s, "l1", [110.0, 0.0], [110.5, 0.5]), 1);
    drag(&mut s, "l1.end", [120.0, 0.0], [120.5, 0.3]);
    assert!(pt(&s, "l1.end").dist(v(120.5, 0.3)) < 1e-9);
    // A long move (more than an eighth of the 10 mm side) is split into steps.
    assert!(drag_steps(&s, "l1.end", [120.5, 0.3], [140.0, -20.0]) > 1);
    drag(&mut s, "l1.end", [120.5, 0.3], [140.0, -20.0]);
    assert!(pt(&s, "l1.end").dist(v(140.0, -20.0)) < 1e-9);
}

/// The drag group stops at fixed points, as the solve does: a tiny dimension on geometry that
/// only shares a fixed point with the dragged geometry does not shrink its steps.
#[test]
fn the_drag_step_ignores_geometry_beyond_a_fixed_point() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[100, 100], [120, 100]], "ids": ["la"]}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["la.start"]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["la"], "value": 20}));
    let before = drag_steps(&s, "la.end", [120.0, 100.0], [120.0, 101.0]);
    run(&mut s, "sketch.line", json!({"points": [[100, 100], [100.01, 100]], "ids": ["lb"]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["lb"], "value": 0.01}));
    assert_eq!(drag_steps(&s, "la.end", [120.0, 100.0], [120.0, 101.0]), before);
    assert_eq!(before, 1);
    // A free radius couples like a point: a line tangent to a circle whose centre is fixed
    // steps by the circle's radius (r 2: steps of 0.5 mm), its only link to the line.
    let mut s = new_sketch();
    run(&mut s, "sketch.circle.center", json!({"center": [100, 100], "radius": 2, "connect": false}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["c1.center"]}));
    run(&mut s, "sketch.line", json!({"points": [[90, 102], [110, 102]], "ids": ["lt"], "connect": false}));
    run(&mut s, "sketch.constraint.tangent", json!({"a": "c1", "b": "lt"}));
    assert_eq!(drag_steps(&s, "lt.end", [110.0, 102.0], [110.0, 105.0]), 6);
}

/// The step counts every size the constraints hold, offsets along an axis too (the solver holds
/// their size on either side), except a length between two points the drag holds: a dimensioned
/// line slid by its middle keeps its length whatever the step.
#[test]
fn the_drag_step_counts_every_held_size_but_the_dragged_length() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[100, 100], [100.5, 100]], "ids": ["la"]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["la"], "value": 0.5}));
    let steps = drag_steps(&s, "la", [100.25, 100.0], [105.25, 100.0]);
    eprintln!("0.5 mm line slid 5 mm: {steps} steps");
    assert_eq!(steps, 1);
    // B 0.05 mm right of A (horizontal dimension); A dragged 1 mm right in one call: B stays
    // right of A instead of jumping to the other side.
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[100, 100], [100, 110]], "ids": ["la"]}));
    run(&mut s, "sketch.line", json!({"points": [[100.05, 120], [110, 120]], "ids": ["lb"], "connect": false}));
    run(&mut s, "sketch.dimension", json!({"entities": ["la.start", "lb.start"], "type": "horizontal", "value": 0.05}));
    assert!(sketch(&s).constraints.iter().any(|c| matches!(c.kind, solidcraft_sketch::ConstraintKind::DistanceX { .. })));
    let steps = drag_steps(&s, "la.start", [100.0, 100.0], [101.0, 100.0]);
    drag(&mut s, "la.start", [100.0, 100.0], [101.0, 100.0]);
    let (a, b) = (pt(&s, "la.start"), pt(&s, "lb.start"));
    eprintln!("1 mm drag with a 0.05 mm DistanceX: {steps} steps; A {a:?} B {b:?}");
    assert!(steps > 1);
    assert!(a.dist(v(101.0, 100.0)) < 1e-9 && (b.x - a.x - 0.05).abs() < 1e-6, "B went to the other side: {a:?} {b:?}");
}

/// A circle shares only its centre with a dragged line's end (coincident): the solve couples
/// its centre, never its radius, so a tiny circle does not shrink the step.
#[test]
fn a_circle_centred_on_a_dragged_end_does_not_set_the_step() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[100, 100], [120, 100]], "ids": ["la"]}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["la.start"]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["la"], "value": 20}));
    run(&mut s, "sketch.circle.center", json!({"center": [120, 100], "radius": 0.01}));
    let sk = sketch(&s);
    assert_eq!(sk.resolve_point("la.end"), sk.resolve_point("c1.center"), "circle centre merges into la.end");
    assert!(
        !sk.constraints.iter().any(|c| matches!(c.kind, solidcraft_sketch::ConstraintKind::Coincident { .. })),
        "shared centre needs no Coincident constraint"
    );
    let steps = drag_steps(&s, "la.end", [120.0, 100.0], [120.0, 101.0]);
    eprintln!("1 mm drag next to a 0.01 mm circle on the end: {steps} steps");
    assert_eq!(steps, 1);
}

/// A one-call drag whose straight path crosses where the geometry cannot reach (an arm's hand
/// through the hole round its shoulder) still lands on a cursor it can reach.
#[test]
fn a_drag_across_an_unreachable_middle_still_reaches_the_cursor() {
    let mut s = new_sketch();
    let o = v(200.0, 100.0);
    run(&mut s, "sketch.line", json!({"points": [[o.x, o.y], [o.x + 30.0, o.y], [o.x + 30.0, o.y + 20.0]], "ids": ["l1", "l2"]}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["l1.start"]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": 30}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": 20}));
    // From (30, 20) to (-30, -20) about the shoulder: the path passes through it.
    let to = [o.x - 30.0, o.y - 20.0];
    let steps = drag_steps(&s, "l2.end", [o.x + 30.0, o.y + 20.0], to);
    let r = run(&mut s, "sketch.drag", json!({"entity": "l2.end", "from": [o.x + 30.0, o.y + 20.0], "to": to}));
    eprintln!("arm hand across the hole: {steps} steps, {r}");
    assert!(steps > 1);
    assert!(pt(&s, "l2.end").dist(v(to[0], to[1])) < 1e-6, "{:?}", pt(&s, "l2.end"));
    assert_eq!(r["reached"], json!(1.0));
}

/// Past the unreachable stretch round its shoulder, an arm's drag keeps stepping (no one jump to
/// the cursor), so a thin triangle hanging off the hand (it can turn over) keeps its side.
#[test]
fn a_drag_past_an_unreachable_stretch_keeps_stepping() {
    let mut s = new_sketch();
    let o = v(200.0, 100.0);
    let elbow = o + v(19.702247520273062, 22.62347105662377);
    let hand = o + v(39.654744430607906, 21.245840103473398);
    let to = o + v(-28.82686238241851, -31.24580379872583);
    run(&mut s, "sketch.line", json!({"points": [[o.x, o.y], [elbow.x, elbow.y], [hand.x, hand.y]], "ids": ["l1", "l2"]}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["l1.start"]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": 30}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": 20}));
    // A triangle with sides 3.9, 2 and 2 on the hand.
    let hand = pt(&s, "l2.end");
    let (q, r) = (hand + v(3.9, 0.0), hand + v(1.95, (4.0f64 - 1.95 * 1.95).sqrt()));
    run(&mut s, "sketch.line", json!({"points": [[hand.x, hand.y], [q.x, q.y], [r.x, r.y], [hand.x, hand.y]], "ids": ["t1", "t2", "t3"]}));
    for (l, value) in [("t1", 3.9), ("t2", 2.0), ("t3", 2.0)] {
        run(&mut s, "sketch.dimension", json!({"entities": [l], "value": value}));
    }
    let side = |s: &Session| (pt(s, "t1.end") - pt(s, "l2.end")).cross(pt(s, "t2.end") - pt(s, "l2.end")).signum();
    let before = side(&s);
    let r = run(&mut s, "sketch.drag", json!({"entity": "l2.end", "from": [hand.x, hand.y], "to": [to.x, to.y]}));
    eprintln!("arm with a thin triangle past the hole: {r}, side {before} -> {}", side(&s));
    assert!(pt(&s, "l2.end").dist(to) < 1e-6, "{:?}", pt(&s, "l2.end"));
    assert_eq!(side(&s), before, "the triangle turned over");
    assert_eq!(r["reached"], json!(1.0));
}

/// The sweep guard stops an arc's end crossing its start, never mere closeness: an arc at
/// 359.99999° or 1e-7 rad still lets its own end and geometry joined to it be dragged.
#[test]
fn arcs_near_a_full_turn_or_nothing_can_still_be_dragged() {
    // (sweep, a nudge of the end towards the inside of the sweep that keeps it within 1e-6 rad
    // of the limit).
    for (sweep, nudge) in [(359.99999, -5e-7), (1e-7_f64.to_degrees(), 5e-7)] {
        let mut s = free_arc(sweep);
        // A dimensioned line hangs off the arc's end.
        let end = pt(&s, "a1.end");
        run(&mut s, "sketch.line", json!({"points": [[end.x, end.y], [end.x + 10.0, end.y + 10.0]], "ids": ["lc"], "connect": false}));
        run(&mut s, "sketch.constraint.coincident", json!({"a": "a1.end", "b": "lc.start"}));
        run(&mut s, "sketch.dimension", json!({"entities": ["lc"], "value": 200f64.sqrt()}));
        let sw0 = sweep_deg(&s, "a1");
        // The arc's own end.
        let t = (end - v(50.0, 50.0)).angle() + nudge;
        let to = [50.0 + 10.0 * t.det_cos(), 50.0 + 10.0 * t.det_sin()];
        drag(&mut s, "a1.end", [end.x, end.y], to);
        assert!(pt(&s, "a1.end").dist(v(to[0], to[1])) < 1e-9, "sweep {sweep}°: the arc's end did not move");
        // The joined line's far end, which pulls the arc's end along (inwards).
        let far = pt(&s, "lc.end");
        let target = v(far.x, far.y + 1e-5 * nudge.signum());
        drag(&mut s, "lc.end", [far.x, far.y], [target.x, target.y]);
        assert!(pt(&s, "lc.end").dist(target) < 1e-9, "sweep {sweep}°: the joined line did not move");
        assert!((sweep_deg(&s, "a1") - sw0).abs() < 1.0, "sweep {sweep}° became {}°", sweep_deg(&s, "a1"));
    }
}

#[test]
fn fully_constrained_feedback_is_per_entity() {
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 10], "p1": [50, 35]}));
    run(&mut s, "sketch.circle.center", json!({"center": [80, 20], "radius": 8}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": 40}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": 25}));
    run(&mut s, "sketch.dimension", json!({"entities": ["origin", "l1.start"], "type": "horizontal", "value": 10}));
    run(&mut s, "sketch.dimension", json!({"entities": ["origin", "l1.start"], "type": "vertical", "value": 10}));
    let si = run(&mut s, "sketch.inspect", json!({}));
    assert_eq!(si["dof"], 3);
    for c in si["curves"].as_array().expect("curves") {
        assert_eq!(c["fully_constrained"], c["type"] == "line", "{c}");
    }
    // Colours follow: fully constrained lines in the fixed colour, the free circle in blue.
    let sk = sketch(&s);
    let st = s.model.state();
    let ss = st.sketch(s.active_sketch.expect("sketch")).expect("solved");
    let lines = crate::view::sketch_lines(&sk, &ss.plane, true, &ss.report.curve_determined);
    assert!(lines.iter().filter(|l| l.1 == crate::view::colors::SKETCH_FIXED).count() >= 4);
    assert!(lines.iter().any(|l| l.1 == crate::view::colors::SKETCH));
}

// ---------------------------------------------------------------------------------------------
// Selection inside sketches

#[test]
fn chain_follows_shared_and_coincident_ends() {
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]}));
    run(&mut s, "sketch.line", json!({"points": [[40, 0], [50, 0]]}));
    run(&mut s, "sketch.line", json!({"points": [[50.5, 0], [60, 5]]}));
    run(&mut s, "sketch.circle.center", json!({"center": [80, 0], "radius": 3}));
    let chain = |s: &mut Session, c: &str| -> Vec<String> {
        let v = run(s, "sketch.chain", json!({"curve": c}));
        v["curves"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default()
    };
    assert_eq!(chain(&mut s, "l3"), ["l3", "l1", "l2", "l4"]);
    assert_eq!(chain(&mut s, "l5"), ["l5"]);
    assert_eq!(chain(&mut s, "c1"), ["c1"]);
    // Joined by a coincident constraint, the two lines are one chain.
    run(&mut s, "sketch.constraint.coincident", json!({"a": "l5.end", "b": "l6.start"}));
    assert_eq!(chain(&mut s, "l6"), ["l6", "l5"]);
    assert!(s.execute("sketch.chain", &json!({"curve": "nope"})).is_err());
}

#[test]
fn constraints_and_dimensions_can_be_selected_and_deleted_together() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [30, 0]], "connect": false}));
    run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": "l1"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": 30}));
    let ids: Vec<String> = sketch(&s).constraints.iter().map(|c| c.id.clone()).collect();
    assert_eq!(ids.len(), 2);
    let items: Vec<Value> = ids.iter().map(|id| json!({"type": "sketch_constraint", "id": id})).collect();
    run(&mut s, "select.set", json!({ "items": items }));
    assert_eq!(s.selection.len(), 2);
    run(&mut s, "selection.delete", json!({"items": items}));
    assert!(sketch(&s).constraints.is_empty());
}

// ---------------------------------------------------------------------------------------------
// 3D sketch

#[test]
fn three_d_curves_need_the_option_and_move_joined() {
    let mut s = new_sketch();
    assert!(s.execute("sketch.line3d", &json!({"points": [[0, 0, 0], [0, 0, 10]]})).is_err());
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    let r = run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 0], [0, 0, 10], [10, 0, 10]]}));
    let ids = curve_ids(&r);
    assert_eq!(ids.len(), 2);
    run(&mut s, "sketch.point3d", json!({"point": [5, 5, 5]}));
    let sp = run(&mut s, "sketch.spline3d", json!({"points": [[10, 0, 10], [15, 5, 12], [20, 0, 20]]}));
    let sid = curve_ids(&sp)[0].clone();
    let sk = sketch(&s);
    let w = &sk.wires[sk.wire_index(&sid).expect("spline")];
    assert!(w.pts.len() > 10);
    assert!(w.pts.first().expect("p").dist(cad_values::Vec3::new(10.0, 0.0, 10.0)) < 1e-12);
    assert!(w.pts.last().expect("p").dist(cad_values::Vec3::new(20.0, 0.0, 20.0)) < 1e-12);
    // The shared corner moves for both lines (and the spline that starts there).
    let r = run(&mut s, "sketch.move3d", json!({"wire": ids[1], "index": 1, "by": [0, 0, 5]}));
    assert_eq!(r["moved"], 2);
    let r = run(&mut s, "sketch.move3d", json!({"wire": ids[0], "index": 1, "to": [0, 3, 12]}));
    assert_eq!(r["moved"], 2);
    let sk = sketch(&s);
    let fit = |id: &str| sk.wires[sk.wire_index(id).expect("w")].fit.clone();
    assert_eq!(fit(&ids[0])[1], fit(&ids[1])[0]);
    assert!(s.execute("sketch.move3d", &json!({"wire": "nope", "to": [0, 0, 0]})).is_err());
    assert!(s.execute("sketch.line3d", &json!({"points": [[0, 0, 0], [0, 0, 0]]})).is_err());
    assert!(s.execute("sketch.line3d", &json!({"points": [[0, 0, 0], [f64::NAN, 0, 0]]})).is_err());
    // Deleting works like any sketch entity.
    run(&mut s, "sketch.delete", json!({"entities": [sid]}));
    assert!(sketch(&s).wire_index(&curve_ids(&sp)[0]).is_none());
}

/// Refs #5878: a pipe must use the sketch frame for both position and direction.
#[test]
fn pipe_follows_a_line_on_a_translated_rotated_sketch_plane() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": {"origin": [12, 23, 34], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "Path"}));
    run(&mut s, "sketch.line", json!({"points": [[10, 20], [40, 60]], "ids": ["l4"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.pipe", json!({"path_sketch": "Path", "path": ["l4"], "diameter": 10, "wall": 2}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let measured = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(measured["body_count"], 1);
    let body = &measured["bodies"][0];
    assert_eq!(body["closed"], true);
    // World endpoints (12,33,54), (12,63,94): length 50, radii 5 and 3.
    let expected = 800.0 * std::f64::consts::PI;
    assert!((body["volume_mm3"].as_f64().unwrap() - expected).abs() < 1e-5);
    // Axis midpoint, and radius-5 cross sections perpendicular to (0,3,4).
    for (field, expected) in [("center_of_mass", [12.0, 48.0, 74.0]), ("min", [7.0, 29.0, 51.0]), ("max", [17.0, 67.0, 97.0])] {
        let values = if field == "center_of_mass" { &body[field] } else { &body["bbox"][field] };
        for (i, coordinate) in expected.into_iter().enumerate() {
            assert!((values[i].as_f64().unwrap() - coordinate).abs() < 1e-5, "{body}");
        }
    }
}

#[test]
fn pipe_and_sweep_follow_3d_sketch_curves() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    let r = run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 0], [0, 0, 30], [20, 0, 30]]}));
    let mut path = curve_ids(&r);
    let sp = run(&mut s, "sketch.spline3d", json!({"points": [[20, 0, 30], [35, 10, 35], [50, 0, 50]]}));
    path.extend(curve_ids(&sp));
    run(&mut s, "sketch.finish", json!({}));
    let p = run(&mut s, "solid.pipe", json!({"path_sketch": "Path", "path": path, "diameter": 4}));
    let si = run(&mut s, "document.inspect", json!({"measure": true}));
    let body = si["bodies"].as_array().and_then(|b| b.first()).cloned().unwrap_or_default();
    // The tube runs from the first line's start to the spline's end (radius 2 around them; the
    // end cap is square to the spline, so it reaches up to 2 past the end point).
    let (lo, hi) = (&body["bbox"]["min"], &body["bbox"]["max"]);
    let near = |v: &Value, x: f64| (v.as_f64().unwrap_or(f64::NAN) - x).abs() < 0.5;
    let within = |v: &Value, a: f64, b: f64| v.as_f64().is_some_and(|x| x > a - 0.1 && x < b + 0.1);
    assert!(near(&lo[0], -2.0) && near(&lo[2], 0.0) && within(&hi[0], 50.0, 52.0) && within(&hi[2], 50.0, 52.0), "{p} {body}");
    assert!(body["volume_mm3"].as_f64().unwrap_or(0.0) > 4.0 * std::f64::consts::PI * 50.0 * 0.95, "{p} {body}");
}

/// Between two points, or on a line, that don't line up with an axis, an `auto` dimension takes
/// its orientation from where its text goes: across from the two (and a tenth of their distance
/// past) the distance between them; pulled further past an end, up or down from it the
/// horizontal distance, sideways the vertical one (#257, #7295).
#[test]
fn auto_dimension_orientation_follows_where_its_text_is_placed() {
    use solidcraft_sketch::ConstraintKind;
    let dimension = |start: [f64; 2], end: [f64; 2], entities: Value, extra: Value| {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points": [start, end], "connect": false}));
        let mut p = json!({"entities": entities});
        if let (Some(p), Some(extra)) = (p.as_object_mut(), extra.as_object()) {
            p.extend(extra.clone());
        }
        let r = run(&mut s, "sketch.dimension", p);
        let sk = sketch(&s);
        let kind = sk.constraints.iter().find(|c| c.kind.is_dimension()).map(|c| c.kind.clone()).expect("a dimension");
        (kind, r["measured"].as_f64().unwrap_or(f64::NAN), sk)
    };
    let points = json!(["l1.start", "l1.end"]);
    // A 30 × 40 line (50 long), and a shallow one, 50 × 10: above or below the middle of it is
    // the distance between its ends, and past its ends both other types have wide zones.
    let shallow = 2600_f64.sqrt();
    let cases: [([f64; 2], [f64; 2], [f64; 3], &[([f64; 2], &str)]); 2] = [
        (
            [0.0, 0.0],
            [30.0, 40.0],
            [30.0, 40.0, 50.0],
            &[
                ([15.0, 60.0], "horizontal"),
                ([15.0, -20.0], "horizontal"),
                ([-20.0, -25.0], "horizontal"),
                ([40.0, 55.0], "horizontal"),
                ([-30.0, 5.0], "vertical"),
                ([55.0, 38.0], "vertical"),
                ([-25.0, -20.0], "vertical"),
                ([20.0, 10.0], "aligned"),
                ([10.0, 30.0], "aligned"),
                ([15.0, 41.0], "aligned"),
                ([-20.0, 25.0], "aligned"),
                ([45.0, 10.0], "aligned"),
                ([32.0, 43.0], "aligned"),
            ],
        ),
        (
            [10.0, 10.0],
            [60.0, 0.0],
            [50.0, 10.0, shallow],
            &[
                ([80.0, 40.0], "horizontal"),
                ([65.0, -30.0], "horizontal"),
                ([0.0, -10.0], "horizontal"),
                ([2.0, 30.0], "horizontal"),
                ([80.0, 5.0], "vertical"),
                ([90.0, -2.0], "vertical"),
                ([0.0, 3.0], "vertical"),
                ([35.0, 30.0], "aligned"),
                ([35.0, -20.0], "aligned"),
                ([35.0, 6.0], "aligned"),
                ([12.0, 40.0], "aligned"),
                ([63.0, 5.0], "aligned"),
            ],
        ),
    ];
    for (start, end, [dx, dy, len], placements) in cases {
        for entities in [points.clone(), json!(["l1"])] {
            for &(at, expected) in placements {
                let (kind, measured, _) = dimension(start, end, entities.clone(), json!({"text_at": at}));
                let (got, value) = match kind {
                    ConstraintKind::DistanceX { .. } => ("horizontal", dx),
                    ConstraintKind::DistanceY { .. } => ("vertical", dy),
                    ConstraintKind::Distance { .. } | ConstraintKind::Length { .. } => ("aligned", len),
                    other => panic!("{entities} at {at:?}: {other:?}"),
                };
                assert_eq!(got, expected, "{start:?}–{end:?}: {entities} with its text at {at:?}");
                assert!((measured - value).abs() < 1e-6, "{entities} at {at:?} measured {measured}");
            }
        }
    }
    for entities in [points.clone(), json!(["l1"])] {
        // No text, an explicit type, or two ends already on an axis keep today's dimension.
        let (kind, ..) = dimension([0.0, 0.0], [30.0, 40.0], entities.clone(), json!({}));
        assert!(matches!(kind, ConstraintKind::Distance { .. } | ConstraintKind::Length { .. }), "{kind:?}");
        let (kind, ..) = dimension([0.0, 0.0], [30.0, 40.0], entities.clone(), json!({"type": "distance", "text_at": [15, 60]}));
        assert!(matches!(kind, ConstraintKind::Distance { .. } | ConstraintKind::Length { .. }), "{kind:?}");
        let (kind, ..) = dimension([0.0, 0.0], [30.0, 40.0], entities.clone(), json!({"type": "vertical", "text_at": [15, 60]}));
        assert!(matches!(kind, ConstraintKind::DistanceY { .. }), "{kind:?}");
        let (kind, ..) = dimension([0.0, 0.0], [40.0, 0.0], json!(["l1.start", "l1.end"]), json!({"text_at": [60, 5]}));
        assert!(matches!(kind, ConstraintKind::Distance { .. }), "{kind:?}");
        let (kind, ..) = dimension([0.0, 0.0], [40.0, 0.0], json!(["l1.start", "l1.end"]), json!({"text_at": [20, 15]}));
        assert!(matches!(kind, ConstraintKind::Distance { .. }), "{kind:?}");
    }
    // The chosen dimension drives that coordinate: 24 across X, the 40 in Y kept.
    let (_, _, sk) = dimension([0.0, 0.0], [30.0, 40.0], points, json!({"text_at": [15, 60], "value": 24}));
    let end = sk.point(sk.resolve_point("l1.end").expect("end")).expect("end point");
    let start = sk.point(sk.resolve_point("l1.start").expect("start")).expect("start point");
    assert!(((end.x - start.x).abs() - 24.0).abs() < 1e-6 && ((end.y - start.y).abs() - 40.0).abs() < 1e-6, "{start:?} {end:?}");
}

/// An ellipse with half-axes 20 and 8, turned by 45 degrees when asked: its id, and its
/// construction axis lines, major first.
fn ellipse_with_axes(s: &mut Session, turn: bool) -> (String, String, String) {
    let at = |x: f64, y: f64| if turn { [std::f64::consts::FRAC_1_SQRT_2 * (x - y), std::f64::consts::FRAC_1_SQRT_2 * (x + y)] } else { [x, y] };
    let e = run(s, "sketch.ellipse", json!({"center": [0, 0], "major": at(20.0, 0.0), "minor_radius": 8}))["curves"][0]
        .as_str()
        .expect("the ellipse")
        .to_string();
    let sk = sketch(s);
    let mut lines: Vec<(f64, String)> = sk
        .curves
        .iter()
        .filter_map(|c| match c.kind {
            solidcraft_sketch::CurveKind::Line { a, b } if c.construction => Some((sk.point(a)?.dist(sk.point(b)?), c.id.clone())),
            _ => None,
        })
        .collect();
    lines.sort_by(|x, y| y.0.total_cmp(&x.0));
    let [(_, major), (_, minor)] = <[(f64, String); 2]>::try_from(lines).expect("two axis lines");
    (e, major, minor)
}

/// D on an ellipse's outline gives a half-axis, the distance from the centre to an axis end,
/// chosen as a line chooses horizontal or vertical, in the ellipse's own frame: text pulled
/// across the major axis measures along it, text pulled out past an end of it measures across
/// it. Near the boundary a placement keeps the half-axis it had. D on an axis line gives the
/// whole axis. An ellipse without axes keeps its minor radius.
#[test]
fn an_ellipse_half_axis_dimension_follows_where_its_text_is_pulled() {
    use solidcraft_sketch::ConstraintKind;
    let dimension = |turn: bool, extra: Value| {
        let mut s = new_sketch();
        let (e, ..) = ellipse_with_axes(&mut s, turn);
        let mut p = json!({"entities": [e]});
        if let (Some(p), Some(extra)) = (p.as_object_mut(), extra.as_object()) {
            p.extend(extra.clone());
        }
        let r = run(&mut s, "sketch.dimension", p);
        let sk = sketch(&s);
        let kind = sk.constraints.iter().find(|c| c.kind.is_dimension()).map(|c| c.kind.clone()).expect("a dimension");
        let ConstraintKind::Distance { p, q, .. } = kind else { return ("radius".to_string(), 0.0, r) };
        let (pc, end) = (sk.point(p).expect("centre"), sk.point(q).expect("axis end"));
        assert!(pc.len() < 1e-9, "measured from the centre: {pc:?}");
        let which = if (pc.dist(end) - 20.0).abs() < 1e-6 { "major" } else { "minor" };
        assert_eq!(r["axis"], json!(which), "{r}");
        // The end on the text's side.
        let side = extra.get("text_at").and_then(Value::as_array).map(|t| (t[0].as_f64().unwrap_or(0.0), t[1].as_f64().unwrap_or(0.0)));
        (which.to_string(), side.map_or(1.0, |(x, y)| end.x * x + end.y * y), r)
    };
    let turned = |x: f64, y: f64, turn: bool| {
        if turn { [std::f64::consts::FRAC_1_SQRT_2 * (x - y), std::f64::consts::FRAC_1_SQRT_2 * (x + y)] } else { [x, y] }
    };
    for turn in [false, true] {
        for ((x, y), expected) in [
            ((3.0, 16.0), "major"),
            ((-4.0, -14.0), "major"),
            ((18.0, 12.0), "major"),
            ((30.0, 3.0), "minor"),
            ((-28.0, -2.0), "minor"),
            ((24.0, 6.0), "minor"),
        ] {
            let (which, side, r) = dimension(turn, json!({"text_at": turned(x, y, turn)}));
            assert_eq!(which, expected, "turned {turn}, text at ({x}, {y}): {r}");
            assert!(side > 0.0, "turned {turn}, text at ({x}, {y}): the end on the other side");
        }
        // Near the boundary (0.5 of the major half-axis along, 0.55 or 0.45 of the minor
        // across) the half-axis a placement had is kept, from either side; well past it, it is not.
        let near = json!(turned(10.0, 4.4, turn));
        assert_eq!(dimension(turn, json!({"text_at": near})).0, "major");
        assert_eq!(dimension(turn, json!({"text_at": near, "previous_axis": "minor"})).0, "minor");
        let near = json!(turned(10.0, 3.6, turn));
        assert_eq!(dimension(turn, json!({"text_at": near})).0, "minor");
        assert_eq!(dimension(turn, json!({"text_at": near, "previous_axis": "major"})).0, "major");
        assert_eq!(dimension(turn, json!({"text_at": turned(16.0, 4.0, turn), "previous_axis": "major"})).0, "minor");
    }
    // An explicit type wins; with no text, the minor half-axis; radius, and any other type,
    // stays the minor radius as on an ellipse without axes.
    assert_eq!(dimension(false, json!({"type": "major", "text_at": [30, 3]})).0, "major");
    assert_eq!(dimension(false, json!({"type": "minor", "text_at": [3, 16]})).0, "minor");
    assert_eq!(dimension(false, json!({})).0, "minor");
    assert_eq!(dimension(false, json!({"type": "radius", "text_at": [3, 16]})).0, "radius");
    assert_eq!(dimension(false, json!({"type": "diameter", "text_at": [3, 16]})).0, "radius");
    assert_eq!(dimension(false, json!({"type": "horizontal", "text_at": [3, 16]})).0, "radius");
    // With half_axes false (Draw ellipses with their axes off), auto is the minor radius
    // wherever the text is, as before half-axes; an explicit type still gives its half-axis.
    for at in [[3.0, 16.0], [30.0, 3.0]] {
        assert_eq!(dimension(false, json!({"half_axes": false, "text_at": at})).0, "radius", "text at {at:?}");
    }
    assert_eq!(dimension(false, json!({"half_axes": false, "type": "major"})).0, "major");
    let mut s = new_sketch();
    let (e, ..) = ellipse_with_axes(&mut s, false);
    assert!(s.execute("sketch.dimension", &json!({"entities": [e], "half_axes": "no"})).is_err());
    // An axis line is a line: its length is the whole axis.
    let mut s = new_sketch();
    let (_, major, minor) = ellipse_with_axes(&mut s, true);
    assert_eq!(run(&mut s, "sketch.dimension", json!({"entities": [major]}))["measured"], json!(40.0));
    assert_eq!(run(&mut s, "sketch.dimension", json!({"entities": [minor]}))["measured"], json!(16.0));
    // Also with the text beside or above the box a turned axis spans, where a free line gives
    // its horizontal or vertical distance; and it holds that half-axis, so D on the outline
    // then gives the other one.
    for (axis, at, whole) in [("major", [30.0, 0.0], 40.0), ("major", [0.0, -30.0], 40.0), ("minor", [20.0, 0.0], 16.0), ("minor", [0.0, 20.0], 16.0)]
    {
        let mut s = new_sketch();
        let (e, major, minor) = ellipse_with_axes(&mut s, true);
        let line = if axis == "major" { major } else { minor };
        let r = run(&mut s, "sketch.dimension", json!({"entities": [line], "text_at": at}));
        assert!(r["measured"].as_f64().is_some_and(|v| (v - whole).abs() < 1e-6), "{axis} axis, text at {at:?}: {r}");
        let r = run(&mut s, "sketch.dimension", json!({"entities": [e], "text_at": [3, 16]}));
        assert_ne!(r["axis"], json!(axis), "{axis} axis, text at {at:?}: {r}");
    }
    // With one axis deleted the half-axis is still chosen by where the text is, as if the axis
    // were there: the major half-axis to the major end, the minor one to what is left of its axis
    // or, with that gone, as the minor radius.
    let placed = |gone: &str, extra: Value| {
        let mut s = new_sketch();
        let (e, major, minor) = ellipse_with_axes(&mut s, true);
        run(&mut s, "sketch.delete", json!({"entities": [if gone == "major" { major } else { minor }]}));
        let mut p = json!({"entities": [e]});
        if let (Some(p), Some(extra)) = (p.as_object_mut(), extra.as_object()) {
            p.extend(extra.clone());
        }
        let r = run(&mut s, "sketch.dimension", p);
        let sk = sketch(&s);
        let kind = sk.constraints.iter().find(|c| c.kind.is_dimension()).map(|c| c.kind.clone()).expect("a dimension");
        // Where the dimension ends: the axis end it measures to, none for a radius.
        let end = match kind {
            ConstraintKind::Distance { q, .. } => sk.point(q),
            ConstraintKind::Radius { .. } => None,
            other => panic!("a half-axis, not {other:?}"),
        };
        (r, end)
    };
    for gone in ["major", "minor"] {
        for ((x, y), expected) in [((3.0, 16.0), "major"), ((-4.0, -14.0), "major"), ((30.0, 3.0), "minor"), ((-28.0, -2.0), "minor")] {
            let at = [std::f64::consts::FRAC_1_SQRT_2 * (x - y), std::f64::consts::FRAC_1_SQRT_2 * (x + y)];
            let (r, end) = placed(gone, json!({"text_at": at}));
            assert_eq!(r["axis"], json!(expected), "{gone} axis deleted, text at ({x}, {y}): {r}");
            let want = if expected == "major" { 20.0 } else { 8.0 };
            assert!(r["measured"].as_f64().is_some_and(|v| (v - want).abs() < 1e-6), "{gone} axis deleted, text at ({x}, {y}): {r}");
            // To the axis end on the text's side while there is one: the major end from either
            // side once the point opposite is gone, a radius once the minor axis is.
            match (gone, expected) {
                ("minor", "minor") => assert!(end.is_none(), "the minor radius: {r}"),
                ("major", "major") => {
                    let m = cad_values::Vec2::new(20.0, 20.0) * std::f64::consts::FRAC_1_SQRT_2;
                    assert!(end.is_some_and(|q| q.dist(m) < 1e-6), "the major end: {r}")
                }
                _ => assert!(
                    end.is_some_and(|q| q.x * at[0] + q.y * at[1] > 0.0),
                    "{gone} axis deleted, text at ({x}, {y}): the end on the other side"
                ),
            }
        }
    }
    // With the major axis deleted and no text, the minor half-axis to its axis end, named in
    // the reply as with both axes.
    let (r, end) = placed("major", json!({}));
    assert_eq!((r["axis"].clone(), r["type"].clone()), (json!("minor"), json!("LinearDimension")), "{r}");
    assert!(end.is_some_and(|q| (q.len() - 8.0).abs() < 1e-6), "{r}");
    // Without its axes (an older design, or both deleted) the half-axis is still chosen by
    // where the text is: the major one to the ellipse's own major end, the minor one as its
    // minor radius; with no text, the minor radius as before.
    for ((x, y), expected, want) in [((3.0, 16.0), "major", 20.0), ((-4.0, -14.0), "major", 20.0), ((30.0, 3.0), "minor", 8.0)] {
        let mut s = new_sketch();
        let (e, major, minor) = ellipse_with_axes(&mut s, false);
        run(&mut s, "sketch.delete", json!({"entities": [major, minor]}));
        let r = run(&mut s, "sketch.dimension", json!({"entities": [e], "text_at": [x, y]}));
        assert_eq!(r["axis"], json!(expected), "text at ({x}, {y}): {r}");
        assert!(r["measured"].as_f64().is_some_and(|v| (v - want).abs() < 1e-6), "text at ({x}, {y}): {r}");
    }
    let mut s = new_sketch();
    let (e, major, minor) = ellipse_with_axes(&mut s, false);
    run(&mut s, "sketch.delete", json!({"entities": [major, minor]}));
    run(&mut s, "sketch.dimension", json!({"entities": [e]}));
    assert!(sketch(&s).constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Radius { .. })));
    // The mirror of an ellipse has no axes (Mirror copies no midpoints): D on it reaches the
    // major half-axis as well.
    let mut s = new_sketch();
    let (e, major, minor) = ellipse_with_axes(&mut s, false);
    run(&mut s, "sketch.delete", json!({"entities": [minor]}));
    let line = run(&mut s, "sketch.line", json!({"points": [[40, -30], [40, 30]], "connect": false}))["curves"][0].as_str().unwrap().to_string();
    let copy = run(&mut s, "sketch.mirror", json!({"entities": [e, major], "line": line}))["curves"][0].as_str().unwrap().to_string();
    let sk = sketch(&s);
    assert!(sk.ellipse_axis_lines(sk.curve_index(&copy).unwrap()).is_none(), "the mirror has no axes");
    let r = run(&mut s, "sketch.dimension", json!({"entities": [copy], "text_at": [77, 16]}));
    assert_eq!((r["axis"].clone(), r["measured"].clone()), (json!("major"), json!(20.0)), "{r}");
}

/// With one half-axis already dimensioned, D on the outline gives the other one wherever the
/// text is pulled: guessing the one that is already there would only be refused. Either order,
/// with both axes, with one deleted and with none.
#[test]
fn an_ellipse_s_second_half_axis_is_the_one_not_yet_dimensioned() {
    for gone in [&[][..], &["major"][..], &["minor"][..], &["major", "minor"][..]] {
        for (first, at, second) in [("major", [3.0, 16.0], "minor"), ("minor", [30.0, 3.0], "major")] {
            let mut s = new_sketch();
            let (e, major, minor) = ellipse_with_axes(&mut s, false);
            let deleted: Vec<String> = gone.iter().map(|g| if *g == "major" { major.clone() } else { minor.clone() }).collect();
            if !deleted.is_empty() {
                run(&mut s, "sketch.delete", json!({"entities": deleted}));
            }
            let r = run(&mut s, "sketch.dimension", json!({"entities": [e], "text_at": at}));
            assert_eq!(r["axis"], json!(first), "{gone:?}: {r}");
            let r = run(&mut s, "sketch.dimension", json!({"entities": [e], "text_at": at}));
            assert_eq!(r["axis"], json!(second), "{gone:?}, {first} first, then text at {at:?} again: {r}");
            assert!(r["param"].is_string(), "{gone:?}: the second one drives: {r}");
        }
    }
    // The whole axis held counts too: as a distance between its ends, or as its line's length
    // with the other axis deleted.
    for axis in ["major", "minor"] {
        let mut s = new_sketch();
        let (e, major, minor) = ellipse_with_axes(&mut s, false);
        let line = if axis == "major" { &major } else { &minor };
        run(&mut s, "sketch.dimension", json!({"entities": [format!("{line}.start"), format!("{line}.end")], "type": "distance"}));
        let at = if axis == "major" { [3.0, 16.0] } else { [30.0, 3.0] };
        let r = run(&mut s, "sketch.dimension", json!({"entities": [e], "text_at": at}));
        assert_ne!(r["axis"], json!(axis), "{axis} held between its ends: {r}");
        let mut s = new_sketch();
        let (e, major, minor) = ellipse_with_axes(&mut s, false);
        let (line, other) = if axis == "major" { (major, minor) } else { (minor, major) };
        run(&mut s, "sketch.delete", json!({"entities": [other]}));
        run(&mut s, "sketch.dimension", json!({"entities": [line]}));
        let r = run(&mut s, "sketch.dimension", json!({"entities": [e], "text_at": at}));
        assert_ne!(r["axis"], json!(axis), "{axis} held by its line, the other axis deleted: {r}");
    }
}

/// A horizontal dimension across a level major axis is its length, so D on the outline then
/// gives the minor half-axis; across a slanted axis it is only a projection, and the major
/// half-axis is still free to take.
#[test]
fn a_horizontal_dimension_across_a_level_major_axis_counts_as_holding_it() {
    for turn in [false, true] {
        let mut s = new_sketch();
        let (e, major, _) = ellipse_with_axes(&mut s, turn);
        run(&mut s, "sketch.dimension", json!({"entities": [format!("{major}.start"), format!("{major}.end")], "type": "horizontal"}));
        let at = if turn { [std::f64::consts::FRAC_1_SQRT_2 * (3.0 - 16.0), std::f64::consts::FRAC_1_SQRT_2 * (3.0 + 16.0)] } else { [3.0, 16.0] };
        let r = run(&mut s, "sketch.dimension", json!({"entities": [e], "text_at": at}));
        let want = if turn { "major" } else { "minor" };
        assert_eq!(r["axis"], json!(want), "turned {turn}: {r}");
        assert!(r["param"].is_string(), "turned {turn}: it drives: {r}");
    }
}

/// The same for the minor axis: a vertical dimension across its ends holds it while it stands
/// upright, so D with the text out past the major axis's end then gives the major half-axis.
#[test]
fn a_vertical_dimension_across_an_upright_minor_axis_counts_as_holding_it() {
    for turn in [false, true] {
        let mut s = new_sketch();
        let (e, _, minor) = ellipse_with_axes(&mut s, turn);
        run(&mut s, "sketch.dimension", json!({"entities": [format!("{minor}.start"), format!("{minor}.end")], "type": "vertical"}));
        let at = if turn { [std::f64::consts::FRAC_1_SQRT_2 * (30.0 - 3.0), std::f64::consts::FRAC_1_SQRT_2 * (30.0 + 3.0)] } else { [30.0, 3.0] };
        let r = run(&mut s, "sketch.dimension", json!({"entities": [e], "text_at": at}));
        let want = if turn { "minor" } else { "major" };
        assert_eq!(r["axis"], json!(want), "turned {turn}: {r}");
        assert!(r["param"].is_string(), "turned {turn}: it drives: {r}");
    }
}

/// A half-axis and its whole axis are one dimension: whichever comes second is determined by
/// the first, so the Dimension tool's `if_redundant: "driven"` adds it as a reference, and
/// without it the command refuses it. Both orders, both axes. After the whole axis, D on the
/// outline with no type gives the other half-axis, the one not yet held; the same half-axis
/// is asked for by its type.
#[test]
fn an_ellipse_half_axis_and_its_whole_axis_determine_each_other() {
    for (axis, text_at) in [("major", [3.0, 16.0]), ("minor", [30.0, 3.0])] {
        for half_first in [true, false] {
            let mut s = new_sketch();
            let (e, major, minor) = ellipse_with_axes(&mut s, false);
            let line = if axis == "major" { major } else { minor };
            let half = json!({"entities": [e], "text_at": text_at, "type": axis});
            let whole = json!({"entities": [line]});
            if !half_first {
                let mut t = new_sketch();
                let (e, major, minor) = ellipse_with_axes(&mut t, false);
                run(&mut t, "sketch.dimension", json!({"entities": [if axis == "major" { major } else { minor }]}));
                let r = run(&mut t, "sketch.dimension", json!({"entities": [e], "text_at": text_at}));
                assert_ne!(r["axis"], json!(axis), "{axis}: after the whole axis, the other half-axis: {r}");
            }
            let (first, second) = if half_first { (half, whole) } else { (whole, half) };
            let r = run(&mut s, "sketch.dimension", first);
            assert!(r["param"].is_string(), "{axis}: the first one drives: {r}");
            let refused = s.execute("sketch.dimension", &second).expect_err("the second one is determined").to_string();
            assert!(refused.contains("already determined"), "{axis}: {refused}");
            let mut second = second;
            second["if_redundant"] = json!("driven");
            let r = run(&mut s, "sketch.dimension", second);
            assert_eq!((r["redundant"].clone(), r["driven"].clone()), (json!(true), json!(true)), "{axis}, half first {half_first}: {r}");
        }
    }
}

/// A two-link arm (B, elbow E, hand H) hanging off a rigid triangle A B C that only the cluster
/// decomposition places: pinned at F by two of its corners and held at G by the third. Every
/// line is dimensioned. Without decomposition budget the elbow's seed has nothing to build on.
fn hung_arm() -> Session {
    let mut s = new_sketch();
    let o = v(200.0, 100.0);
    let at = |x: f64, y: f64| json!([o.x + x, o.y + y]);
    run(&mut s, "sketch.line", json!({"points": [at(0.0, 0.0), at(5.0, 15.0), at(20.0, 25.0), at(15.0, 8.0)], "ids": ["fa", "ab", "bc"]}));
    run(&mut s, "sketch.line", json!({"points": ["bc.end", "ab.start"], "ids": ["ca"]}));
    run(&mut s, "sketch.line", json!({"points": ["fa.start", "bc.end"], "ids": ["fc"]}));
    run(&mut s, "sketch.line", json!({"points": [at(40.0, 0.0), "ab.end"], "ids": ["gb"]}));
    run(&mut s, "sketch.line", json!({"points": ["ab.end", at(35.0, 40.0), at(50.0, 30.0)], "ids": ["be", "eh"]}));
    for id in ["fa", "ab", "bc", "ca", "fc", "gb", "be", "eh"] {
        run(&mut s, "sketch.dimension", json!({"entities": [id]}));
    }
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["fa.start", "gb.start"]}));
    s
}

/// The elbow's side of the shoulder–hand line.
fn hung_elbow_side(s: &Session) -> f64 {
    let b = pt(s, "ab.end");
    (pt(s, "eh.end") - b).cross(pt(s, "be.end") - b).signum()
}

/// The hand of `hung_arm` swung by `angle` about the shoulder.
fn hung_hand_target(s: &Session, angle: f64, scale: f64) -> cad_values::Vec2 {
    let (b, h) = (pt(s, "ab.end"), pt(s, "eh.end"));
    let r = h - b;
    let (c, si) = (angle.det_cos(), angle.det_sin());
    b + v(r.x * c - r.y * si, r.x * si + r.y * c) * scale
}

/// A live drag whose seed runs out of decomposition budget takes the rest of the way in short
/// steps (continuation keeps the elbow the seed no longer places).
#[test]
fn a_drag_out_of_decomposition_budget_takes_short_steps() {
    let start = hung_arm();
    let before = hung_elbow_side(&start);
    let h = pt(&start, "eh.end");
    let mut flips = 0;
    for k in [-3.0, -2.0, -1.0, 1.0, 2.0, 3.0] {
        let mut s = hung_arm();
        let to = hung_hand_target(&s, k * 0.7, 1.0);
        let planned = drag_steps(&s, "eh.end", [h.x, h.y], [to.x, to.y]);
        let r = super::drag::last_drag::with_frame_work(0, || {
            run(&mut s, "sketch.drag", json!({"entity": "eh.end", "from": [h.x, h.y], "to": [to.x, to.y], "live": true}))
        });
        let d = super::drag::last_drag::get();
        assert!(d.cut, "{d:?}");
        assert!(d.count > planned, "{planned} steps planned, {d:?}: the rest in short steps");
        assert!(pt(&s, "eh.end").dist(to) < 1e-6, "{r}");
        if hung_elbow_side(&s) != before {
            flips += 1;
        }
    }
    assert_eq!(flips, 0);
}

/// A live frame whose numerical solves have done their share takes no more held solves. Before,
/// a large sketch's frame could run 64 failing held solves of 150 ms each (10 s), where the
/// geometry couldn't follow. Progress so far stays and asks for another frame (`retry`).
#[test]
fn a_live_frame_stops_once_its_numerical_solves_are_spent() {
    let start = hung_arm();
    let h = pt(&start, "eh.end");
    let far = hung_hand_target(&start, 2.0, 1.5);
    let drag = |s: &mut Session| run(s, "sketch.drag", json!({"entity": "eh.end", "from": [h.x, h.y], "to": [far.x, far.y], "live": true}));
    let mut s = hung_arm();
    drag(&mut s);
    let whole = super::drag::last_drag::get();
    let mut s = hung_arm();
    let r = super::drag::last_drag::with_frame_numeric(1, || drag(&mut s));
    let short = super::drag::last_drag::get();
    assert!(short.numeric && short.count < whole.count, "{short:?} against {whole:?}");
    // What it reached stays, and asks for the next frame.
    let reached = r["reached"].as_f64().unwrap_or(0.0);
    assert!(reached > 0.0 && reached < 1.0 && r["retry"] == json!(true), "{r}");
}

/// A drag from a script (not live) past the arm's reach: the steps after a failed one are solved
/// at once and those that fail in a row are taken as tried. The drag ends where solving every
/// step one by one ends it, with the same held solves counted.
#[test]
fn a_scripted_drag_solves_the_steps_past_a_failure_at_once_and_ends_where_one_by_one_does() {
    let start = hung_arm();
    let h = pt(&start, "eh.end");
    let far = hung_hand_target(&start, 2.0, 1.5);
    let drag = |s: &mut Session| run(s, "sketch.drag", json!({"entity": "eh.end", "from": [h.x, h.y], "to": [far.x, far.y]}));
    let points = |s: &Session| s.doc.sketch(s.active_sketch.unwrap()).unwrap().points.iter().map(|p| (p.id.clone(), p.pos)).collect::<Vec<_>>();
    let mut one = hung_arm();
    let r1 = super::drag::last_drag::one_by_one(|| drag(&mut one));
    let solves1 = super::drag::last_drag::get();
    super::drag::last_drag::skipped();
    let mut ahead = hung_arm();
    let r2 = drag(&mut ahead);
    let solves2 = super::drag::last_drag::get();
    assert!(super::drag::last_drag::skipped() > 0, "steps were solved ahead");
    assert_eq!(r2, r1);
    assert_eq!(points(&ahead), points(&one));
    assert_eq!((solves2.count, solves2.work), (solves1.count, solves1.work));
}

/// #7648: past a failed step, the first step solved ahead that solves becomes the sketch, so the
/// walk doesn't solve it again, and a batch holds one step per core. The drag still ends where
/// one by one ends it, with the same held solves counted. Out past the arm's reach, and swung
/// round through the shoulder's hole and out of it again (a step fails, a later one solves).
#[test]
fn a_step_solved_ahead_that_solves_is_taken_not_solved_again() {
    use super::drag::last_drag;
    let start = hung_arm();
    let h = pt(&start, "eh.end");
    let points = |s: &Session| s.doc.sketch(s.active_sketch.unwrap()).unwrap().points.iter().map(|p| (p.id.clone(), p.pos)).collect::<Vec<_>>();
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    let mut taken_all = 0;
    for (angle, scale) in [(2.0, 1.5), (3.1, 1.0)] {
        let far = hung_hand_target(&start, angle, scale);
        let drag = |s: &mut Session| run(s, "sketch.drag", json!({"entity": "eh.end", "from": [h.x, h.y], "to": [far.x, far.y]}));
        let mut one = hung_arm();
        let r1 = last_drag::one_by_one(|| drag(&mut one));
        let solves1 = last_drag::get();
        assert_eq!(last_drag::ahead_counts(), (0, 0), "one by one solves nothing ahead");
        last_drag::skipped();
        let mut ahead = hung_arm();
        let r2 = drag(&mut ahead);
        let solves2 = last_drag::get();
        let (solved_ahead, taken) = last_drag::ahead_counts();
        let skipped = last_drag::skipped();
        assert_eq!(r2, r1, "{angle}");
        assert_eq!(points(&ahead), points(&one), "{angle}");
        assert_eq!((solves2.count, solves2.work), (solves1.count, solves1.work), "{angle}");
        // What a batch solved is tried steps, the step taken, and the steps past it, which ran
        // beside them on other cores.
        assert!(skipped + taken <= solved_ahead, "{angle}: {solved_ahead} solved ahead, {skipped} tried, {taken} taken");
        taken_all += taken;
    }
    if cores > 1 {
        assert!(taken_all > 0, "the walk went on from a step solved ahead");
    }
}

/// All the held solves of one live frame, halvings included, share one decomposition budget:
/// together they do at most a frame's work, and one solve's more.
#[test]
fn a_live_drag_shares_one_decomposition_budget() {
    let mut s = hung_arm();
    let h = pt(&s, "eh.end");
    let near = hung_hand_target(&s, 0.01, 1.0);
    run(&mut s, "sketch.drag", json!({"entity": "eh.end", "from": [h.x, h.y], "to": [near.x, near.y], "live": true}));
    let one = super::drag::last_drag::get();
    assert!(one.count == 1 && one.work > 0 && !one.cut, "{one:?}");
    // Swung round and out past the arm's reach: many steps, then halvings.
    let mut s = hung_arm();
    let far = hung_hand_target(&s, 2.0, 1.5);
    let budget = 3 * one.work;
    super::drag::last_drag::with_frame_work(budget, || {
        run(&mut s, "sketch.drag", json!({"entity": "eh.end", "from": [h.x, h.y], "to": [far.x, far.y], "live": true}))
    });
    let d = super::drag::last_drag::get();
    assert!(d.count > 6, "{d:?}");
    assert!(d.work <= budget + one.work, "{d:?} over a budget of {budget}");
}

/// #1365: lines drawn by eye and a construction line through the origin, as in the report.
fn drawn_by_eye() -> Session {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[-56.7, 0], [56.7, 0]], "construction": true, "ids": ["hc"]}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "origin", "b": "hc"}));
    run(&mut s, "sketch.line", json!({"points": [[0, -54], [0, 55.2]], "construction": true, "ids": ["vc"]}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "origin", "b": "vc"}));
    run(
        &mut s,
        "sketch.line",
        json!({"points": [[0, 26], [29.6, 26], [29.6, 41.2], [44, 41.2], [44, 0]], "infer": true, "ids": ["a", "b", "c", "d"]}),
    );
    run(&mut s, "sketch.constraint.coincident", json!({"a": "a.start", "b": "vc"}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "d.end", "b": "hc"}));
    s
}

#[test]
fn the_first_dimension_scales_a_sketch_drawn_by_eye() {
    let mut s = drawn_by_eye();
    let before = sketch(&s);
    let out = run(&mut s, "sketch.dimension", json!({"entities": ["vc", "b"], "value": "50 mm", "text_at": [15, 47], "scale_sketch": true}));
    let f = 50.0 / 29.6;
    assert!((out["scaled"].as_f64().unwrap() - f).abs() < 1e-6, "{out}");
    assert!((out["measured"].as_f64().unwrap() - 50.0).abs() < 1e-6, "{out}");
    // Every point scaled about the origin: the shape and the construction lines keep their
    // directions (the vertical construction line stays vertical), only the size changes.
    let after = sketch(&s);
    for (p, q) in before.points.iter().zip(&after.points) {
        assert!(q.pos.dist(p.pos * f) < 1e-6, "{} {:?} -> {:?}", p.id, p.pos, q.pos);
    }
    // The second dimension sizes the sketch as usual: nothing scales again.
    let out = run(&mut s, "sketch.dimension", json!({"entities": ["c"], "value": "30 mm", "scale_sketch": true}));
    assert!(out.get("scaled").is_none(), "{out}");
    assert!((pt(&s, "c.end").x - pt(&s, "c.start").x - 30.0).abs() < 1e-6);
    assert!((pt(&s, "b.start").x - pt(&s, "vc.start").x - 50.0).abs() < 1e-6);
    // The construction line can still be made vertical (it already is: redundant, not a conflict).
    run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": "vc"}));
}

#[test]
fn the_first_dimension_scales_a_profile_symmetric_about_the_sketch_axis() {
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-10, 20], "p1": [10, 30]}));
    run(&mut s, "sketch.constraint.symmetry", json!({"a": "l1.start", "b": "l1.end", "line": "y"}));
    let before = sketch(&s);

    let out = run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": "40 mm", "scale_sketch": true}));
    assert_eq!(out["scaled"], 2.0, "{out}");
    assert_eq!(out["measured"], 40.0, "{out}");
    let after = sketch(&s);
    for (p, q) in before.points.iter().zip(&after.points) {
        let want = if p.fixed { p.pos } else { p.pos * 2.0 };
        assert!(q.pos.dist(want) < 1e-6, "{}: {:?} -> {:?}, expected {want:?}", p.id, p.pos, q.pos);
    }
}

/// #29994: a value placed in its stored form (`text_offset`, as the Dimension tool's automatic
/// placement sends it) keeps that form when the first dimension scales the sketch, so it lands
/// where the scaled preview showed it. The same spot sent only as a sketch point is converted
/// against the sketch as the command leaves it, scaled ×2, and lands elsewhere: that point was
/// the spot against the sketch before scaling.
#[test]
fn a_first_dimension_that_scales_the_sketch_keeps_its_text_offset() {
    let stored = |offset: Option<[f64; 2]>| {
        let mut s = new_sketch();
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-10, 20], "p1": [10, 30]}));
        run(&mut s, "sketch.constraint.symmetry", json!({"a": "l1.start", "b": "l1.end", "line": "y"}));
        let mut p = json!({"entities": ["l1"], "value": "40 mm", "scale_sketch": true, "text_at": [0, 13]});
        if let Some(o) = offset {
            p["text_offset"] = json!(o);
        }
        let out = run(&mut s, "sketch.dimension", p);
        assert_eq!(out["scaled"], 2.0, "{out}");
        sketch(&s).constraints.last().and_then(|c| c.text).unwrap()
    };
    assert_eq!(stored(Some([0.0, -7.0])), v(0.0, -7.0), "kept as given");
    assert!(stored(None).dist(v(0.0, -7.0)) > 1.0, "a sketch point alone is converted against the scaled sketch");
}

#[test]
fn the_first_dimension_leaves_another_profile_on_the_same_sketch_axis_alone() {
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-10, 20], "p1": [10, 30]}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-6, 50], "p1": [6, 65]}));
    for [a, b] in [["l1.start", "l1.end"], ["l5.start", "l5.end"]] {
        run(&mut s, "sketch.constraint.symmetry", json!({"a": a, "b": b, "line": "y"}));
    }
    let before = sketch(&s);

    let out = run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": "40 mm", "scale_sketch": true}));
    assert!(out.get("scaled").is_none(), "{out}");
    let after = sketch(&s);
    // The second rectangle's four points remain at their original positions.
    for (p, q) in before.points.iter().zip(&after.points).skip(5).take(4) {
        assert!(q.pos.dist(p.pos) < 1e-6, "{}: {:?} -> {:?}", p.id, p.pos, q.pos);
    }
}

#[test]
fn the_first_dimension_measuring_to_a_sketch_axis_endpoint_uses_its_fixed_position() {
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-10, 20], "p1": [10, 30]}));
    run(&mut s, "sketch.constraint.symmetry", json!({"a": "l1.start", "b": "l1.end", "line": "y"}));
    let before = sketch(&s);
    let axis = before.sketch_axis_curve("y").unwrap();
    let end = format!("{}.end", before.curves[axis].id);
    let end_pos = pt(&s, &end);

    let out = run(&mut s, "sketch.dimension", json!({"entities": ["l1.start", end], "type": "vertical", "value": "60 mm", "scale_sketch": true}));
    assert!(out.get("scaled").is_none(), "{out}");
    assert_eq!(out["measured"], 60.0, "{out}");
    assert_eq!(pt(&s, &end), end_pos);
}

/// #11043: a centre rectangle drawn away from the origin, with nothing tying it there, keeps
/// its centre when its first dimension scales it; it does not run off along the line from the
/// origin. `scale_about_origin` keeps the scaling about the origin, as before.
#[test]
fn the_first_dimension_scales_a_free_shape_about_its_own_centre() {
    for about_origin in [false, true] {
        let mut s = new_sketch();
        run(&mut s, "sketch.rectangle.center", json!({"center": [100, 100], "corner": [105, 105]}));
        let before = sketch(&s);
        let out =
            run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": "500 mm", "scale_sketch": true, "scale_about_origin": about_origin}));
        assert_eq!(out["scaled"], 50.0, "{out}");
        assert_eq!(out["measured"], 500.0, "{out}");
        let after = sketch(&s);
        let anchor = if about_origin { v(0.0, 0.0) } else { v(100.0, 100.0) };
        for (p, q) in before.points.iter().zip(&after.points) {
            let want = if p.fixed { p.pos } else { anchor + (p.pos - anchor) * 50.0 };
            assert!(q.pos.dist(want) < 1e-6, "about origin {about_origin}, {}: {:?} -> {:?}, expected {want:?}", p.id, p.pos, q.pos);
        }
    }
}

#[test]
fn the_first_dimension_does_not_scale_a_sketch_that_has_a_size() {
    // A sketch with projected or fixed geometry, or another length dimension, already has a
    // size: its first new dimension sizes what it measures as before.
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [60, 40]}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": "l1.end"}));
    let out = run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": "50 mm", "scale_sketch": true}));
    assert!(out.get("scaled").is_none(), "{out}");
    // An angle never scales.
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [30, 0], [50, 20]]}));
    let out = run(&mut s, "sketch.dimension", json!({"entities": ["l1", "l2"], "value": "60 deg", "scale_sketch": true}));
    assert!(out.get("scaled").is_none(), "{out}");
}

/// #3786: shapes that nothing links together are not one drawing: the first dimension sizes
/// the shape it measures and leaves the other alone.
#[test]
fn the_first_dimension_leaves_a_separate_shape_alone() {
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [30, 10], "p1": [45, 20]}));
    let other = sketch(&s);
    let out = run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": "30 mm", "scale_sketch": true}));
    assert!(out.get("scaled").is_none(), "{out}");
    let after = sketch(&s);
    // The second rectangle (points 4..8, after the origin and the first rectangle's four) is untouched.
    for (p, q) in other.points.iter().zip(&after.points).skip(5) {
        assert!(q.pos.dist(p.pos) < 1e-6, "{} {:?} -> {:?}", p.id, p.pos, q.pos);
    }
}

/// #11438: a lone circle has no proportions to keep, so its first dimension sizes it in place.
/// Scaling the sketch about its origin would only move the circle's centre.
#[test]
fn the_first_dimension_of_a_lone_circle_keeps_its_centre() {
    for ty in ["diameter", "radius"] {
        let mut s = new_sketch();
        let out = run(&mut s, "sketch.circle.center", json!({"center": [-9, 40.5], "radius": 5.852349955359813}));
        let circle = out["curves"][0].as_str().unwrap().to_string();
        let out = run(&mut s, "sketch.dimension", json!({"entities": [circle], "type": ty, "value": "6.5 mm", "scale_sketch": true}));
        assert!(out.get("scaled").is_none(), "{ty}: {out}");
        let sk = sketch(&s);
        let c = sk.curves.iter().position(|c| c.id == circle).unwrap();
        let centre = sk.center(c).unwrap();
        assert!(centre.dist(cad_values::Vec2::new(-9.0, 40.5)) < 1e-6, "{ty}: the centre moved to {centre:?}");
        let want = if ty == "diameter" { 3.25 } else { 6.5 };
        assert!((sk.radius(c).unwrap() - want).abs() < 1e-6, "{ty}: radius {:?}", sk.radius(c));
    }
    // A size far below the drawn one is taken too, and the centre still stays where it is.
    for (ty, value, want) in [("radius", "0.000003 mm", 0.000003), ("diameter", "0.000006 mm", 0.000003)] {
        let mut s = new_sketch();
        let out = run(&mut s, "sketch.circle.center", json!({"center": [12, -7], "radius": 2}));
        let circle = out["curves"][0].as_str().unwrap().to_string();
        let out = run(&mut s, "sketch.dimension", json!({"entities": [circle], "type": ty, "value": value, "scale_sketch": true}));
        assert!(out.get("scaled").is_none(), "{ty}: {out}");
        let sk = sketch(&s);
        let c = sk.curves.iter().position(|c| c.id == circle).unwrap();
        let centre = sk.center(c).unwrap();
        assert!(centre.dist(cad_values::Vec2::new(12.0, -7.0)) < 1e-9, "{ty}: the centre moved to {centre:?}");
        assert!((sk.radius(c).unwrap() - want).abs() < 1e-12, "{ty}: radius {:?}", sk.radius(c));
    }
    // A first distance from the origin to the centre still scales the lone circle (#1365).
    let mut s = new_sketch();
    let out = run(&mut s, "sketch.circle.center", json!({"center": [30, 40], "radius": 5}));
    let circle = out["curves"][0].as_str().unwrap().to_string();
    let out = run(&mut s, "sketch.dimension", json!({"entities": ["origin", format!("{circle}.center")], "value": "100 mm", "scale_sketch": true}));
    assert!((out["scaled"].as_f64().unwrap() - 2.0).abs() < 1e-6, "{out}");
    let sk = sketch(&s);
    let c = sk.curves.iter().position(|c| c.id == circle).unwrap();
    let centre = sk.center(c).unwrap();
    assert!(centre.dist(cad_values::Vec2::new(60.0, 80.0)) < 1e-6, "the centre is at {centre:?}");
    assert!((sk.radius(c).unwrap() - 10.0).abs() < 1e-6, "radius {:?}", sk.radius(c));
    // A sketch axis the centre is held on is not a second curve: the diameter sizes the circle in place.
    let mut s = new_sketch();
    let out = run(&mut s, "sketch.circle.center", json!({"center": [0, 40], "radius": 5}));
    let circle = out["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.coincident", json!({"a": format!("{circle}.center"), "b": "y"}));
    let out = run(&mut s, "sketch.dimension", json!({"entities": [circle], "type": "diameter", "value": "20 mm", "scale_sketch": true}));
    assert!(out.get("scaled").is_none(), "{out}");
    let sk = sketch(&s);
    let c = sk.curves.iter().position(|c| c.id == circle).unwrap();
    let centre = sk.center(c).unwrap();
    assert!(centre.dist(cad_values::Vec2::new(0.0, 40.0)) < 1e-6, "the centre moved to {centre:?}");
    assert!((sk.radius(c).unwrap() - 10.0).abs() < 1e-6, "radius {:?}", sk.radius(c));
}

/// #1365 still holds for one drawing: shapes joined by a constraint scale together.
#[test]
fn the_first_dimension_scales_shapes_joined_by_a_constraint() {
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [30, 10], "p1": [45, 20]}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "l1.start", "b": "l5.start"}));
    let before = sketch(&s);
    let f = 40.0 / pt(&s, "l1.end").dist(pt(&s, "l1.start"));
    let out = run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": "40 mm", "scale_sketch": true}));
    assert!((out["scaled"].as_f64().unwrap() - f).abs() < 1e-6, "{out}");
    // l1 measures its value, and every point of both rectangles, the joined one too, scaled
    // about the origin by the same factor: the joined rectangle keeps its shape at its scaled place.
    assert!((pt(&s, "l1.end").dist(pt(&s, "l1.start")) - 40.0).abs() < 1e-6);
    let after = sketch(&s);
    for (p, q) in before.points.iter().zip(&after.points) {
        assert!(q.pos.dist(p.pos * f) < 1e-6, "{} {:?} -> {:?}", p.id, p.pos, q.pos);
    }
}

/// The cursor fallback shares the held solves' frame budget; a scripted drag can finish later.
#[test]
fn cursor_fallback_respects_an_exhausted_live_frame_budget() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [-10, 0]], "ids": ["crank"], "infer": false}));
    run(&mut s, "sketch.dimension", json!({"entities": ["crank"], "value": 10}));
    let target = v(-10.0, 16.0);
    let nearest = target * (10.0 / target.len());
    super::drag::last_drag::with_frame_work(0, || {
        run(&mut s, "sketch.drag", json!({"entity": "crank.end", "from": [-10, 0], "to": [target.x, target.y], "live": true}));
    });
    let at = pt(&s, "crank.end");
    assert!(at.dist(nearest) > 1.0, "an exhausted frame must not start unbudgeted cursor work: {at:?}");
    assert!((at.len() - 10.0).abs() < 1e-6);
    assert!(s.model.state().sketch(s.active_sketch.unwrap()).unwrap().report.ok());
    run(&mut s, "sketch.drag", json!({"entity": "crank.end", "from": [at.x, at.y], "to": [target.x, target.y], "live": false}));
    assert!(pt(&s, "crank.end").dist(nearest) < 1e-4, "scripted motion retains the full cursor objective");
}

fn four_bar_drag_sketch() -> Session {
    let mut s = new_sketch();
    let x = -10.0 + (1600.0 - 400.0 + 52.0 * 52.0) / 104.0;
    let y = -(1600.0_f64 - (x + 10.0) * (x + 10.0)).sqrt();
    run(&mut s, "sketch.line", json!({"points":[[0,0],[-10,0],[x,y],[42,0]],"ids":["crank","coupler","rocker"],"infer":false}));
    run(&mut s, "sketch.line", json!({"points":["crank.start","rocker.end"],"ids":["ground"],"infer":false}));
    for (line, len) in [("crank", 10), ("coupler", 40), ("rocker", 20), ("ground", 42)] {
        run(&mut s, "sketch.dimension", json!({"entities":[line],"value":len}));
    }
    run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line":"ground"}));
    s
}

#[test]
fn releasing_a_budget_limited_four_bar_drag_finishes_with_a_bounded_budget() {
    for (entity, fraction) in [("crank.end", 1.0), ("crank", 0.7)] {
        let mut s = four_bar_drag_sketch();
        let target = v(-10.0, 16.0) * fraction;
        let nearest = target * (10.0 * fraction / target.len());
        super::drag::last_drag::with_frame_work(0, || {
            run(&mut s, "sketch.drag", json!({"entity":entity,"from":[-10.0*fraction,0],"to":[target.x,target.y],"live":true}));
            let at = pt(&s, "crank.end") * fraction;
            assert!(at.dist(nearest) > 0.5);
        });
        // The release is a new frame, with the same normal frame budget, not an unbounded
        // final solve. The pointer has not moved since the budget-limited frame.
        let at = pt(&s, "crank.end") * fraction;
        run(&mut s, "sketch.drag", json!({"entity":entity,"from":[at.x,at.y],"to":[target.x,target.y],"live":true}));
        assert!((pt(&s, "crank.end") * fraction).dist(nearest) < 1e-4);
        run(&mut s, "sketch.drag_end", json!({}));
        assert!((pt(&s, "crank.end") * fraction).dist(nearest) < 1e-4);
    }
}

#[test]
fn budget_limited_cursor_progress_requests_a_frame_with_the_same_target() {
    let mut exercised = false;
    for budget in [2048, 4096, 8192, 16384, 32768] {
        let mut s = four_bar_drag_sketch();
        let target = v(-7.0, 11.2);
        let nearest = target * (7.0 / target.len());
        let r = super::drag::last_drag::with_frame_work(budget, || {
            run(&mut s, "sketch.drag", json!({"entity":"crank","from":[-7,0],"to":[target.x,target.y],"live":true}))
        });
        if r["retry"] != true {
            continue;
        }
        exercised = true;
        let at = pt(&s, "crank.end") * 0.7;
        assert!(at.dist(target) < v(-7.0, 0.0).dist(target));
        let r = run(&mut s, "sketch.drag", json!({"entity":"crank","from":[at.x,at.y],"to":[target.x,target.y],"live":true}));
        assert!((pt(&s, "crank.end") * 0.7).dist(nearest) < 1e-4);
        assert_eq!(r["retry"], false);
    }
    assert!(exercised, "exercise continuation after budget-limited progress");
}

// ---------------------------------------------------------------------------------------------
// Cancel Sketch (#3838)

fn sketch_below_a_solid() -> (Session, u64) {
    let mut s = Session::default();
    let id = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5}));
    (s, id)
}

#[test]
fn finishing_a_sketch_reports_only_features_that_worked_when_it_was_opened() {
    for in_place in [false, true] {
        let (mut s, id) = sketch_below_a_solid();
        let edit = if in_place { json!({"sketch": id, "restore_marker": false}) } else { json!({"sketch": id}) };
        run(&mut s, "sketch.edit", edit.clone());
        run(&mut s, "sketch.delete", json!({"entities": ["l1"]}));
        let checkpoint = run(&mut s, "edit.checkpoint", json!({}))["checkpoint"].as_u64().unwrap();
        let finish = run(&mut s, "sketch.finish", json!({}));
        let extrusion = s.model.results.iter().find(|result| result.name == "Extrude1").unwrap();
        let error = extrusion.error.as_deref().expect("the open rectangle cannot be extruded");
        assert_eq!(finish["failing"], json!([{"feature": "Extrude1", "error": error}]));
        assert_eq!(finish["profiles"], 0);

        run(&mut s, "edit.restore_checkpoint", json!({"checkpoint": checkpoint}));
        let restored = run(&mut s, "sketch.finish", json!({}));
        assert_eq!(restored["failing"], finish["failing"]);
        assert_eq!(s.doc.marker, None);

        run(&mut s, "sketch.edit", edit);
        let unchanged = run(&mut s, "sketch.finish", json!({}));
        assert!(unchanged.get("failing").is_none(), "the extrusion had already failed: {unchanged}");
    }
}

/// Finish names the joined wall a sketch edit left floating (#36378), or on its plate again, since
/// the sketch was opened: also when each sketch command rebuilds the wall, when the sketch was
/// opened again on a worker, and only for a sketch that was there before.
#[test]
fn finishing_a_sketch_lists_the_warning_of_a_wall_it_leaves_floating() {
    for (in_place, on_a_worker) in [(false, false), (true, false), (false, true)] {
        let mut s = Session::default();
        let id = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 10, "body_name": "Plate"}));
        // On the plate at x = 30 to 34.
        let wall = json!({"name": "Wall", "corner": [30, 5, 10], "length": 4, "width": 10, "height": 10, "operation": "join", "targets": "Plate"});
        let wall = run(&mut s, "solid.box", wall)["feature"].as_u64().unwrap();
        let edit = if in_place { json!({"sketch": id, "restore_marker": false}) } else { json!({"sketch": id}) };
        for (length, floats) in [(20, true), (40, false), (20, true)] {
            run(&mut s, "sketch.edit", edit.clone());
            let lines: Vec<String> = s.doc.sketch(id).unwrap().curves.iter().map(|curve| curve.id.clone()).collect();
            run(&mut s, "sketch.delete", json!({"entities": lines}));
            if on_a_worker {
                let mut worker = s.scratch();
                run(&mut worker, "sketch.edit", json!({"sketch": id}));
                s.accept_computed(worker).unwrap();
            }
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [length, 20]}));
            let finish = run(&mut s, "sketch.finish", json!({}));
            let result = s.model.result(wall).unwrap();
            assert!(!result.skipped && result.error.is_none(), "{length}: {:?}", result.error);
            assert_eq!(result.warning.as_ref().is_some_and(|w| w.contains("`Plate` is now in 2 separate pieces")), floats, "{:?}", result.warning);
            assert_eq!(finish["warnings"], json!([{"feature": "Wall", "warning": result.warning}]), "{length}: {finish}");
        }
        // The same warning as when it was opened, and with the wall left after the marker.
        for restore in [true, false] {
            run(&mut s, "sketch.edit", json!({"sketch": id}));
            let finish = run(&mut s, "sketch.finish", json!({"restore_marker": restore}));
            assert_eq!(s.model.result(wall).unwrap().skipped, !restore);
            assert!(finish.get("warnings").is_none(), "{finish}");
        }
        run(&mut s, "timeline.roll_to", json!({}));
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        let created = run(&mut s, "sketch.finish", json!({}));
        assert!(created.get("warnings").is_none(), "nothing uses the new sketch: {created}");
    }
}

#[test]
fn finishing_a_sketch_opened_on_a_worker_reports_failures_and_keeps_the_undo_boundary() {
    let (mut s, id) = sketch_below_a_solid();
    let before = s.doc.clone();
    let steps = s.undo.len();
    let mut worker = s.scratch();
    run(&mut worker, "sketch.edit", json!({"sketch": id}));
    run(&mut worker, "sketch.delete", json!({"entities": ["l1"]}));
    s.accept_computed(worker).unwrap();

    let mut worker = s.scratch();
    run(&mut worker, "sketch.line", json!({"points": [[30, 0], [40, 0]]}));
    s.accept_computed(worker).unwrap();
    let finish = run(&mut s, "sketch.finish", json!({}));
    assert_eq!(finish["failing"][0]["feature"], "Extrude1");
    assert_eq!(s.doc.marker, None);
    assert_eq!(s.undo.len(), steps + 1);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc, before);
}

#[test]
fn reentering_a_sketch_on_a_worker_keeps_the_original_failure_baseline_and_marker() {
    for in_place in [false, true] {
        let (mut s, id) = sketch_below_a_solid();
        let edit = if in_place { json!({"sketch": id, "restore_marker": false}) } else { json!({"sketch": id}) };
        run(&mut s, "sketch.edit", edit);
        run(&mut s, "sketch.delete", json!({"entities": ["l1"]}));
        let mut worker = s.scratch();
        run(&mut worker, "sketch.edit", json!({"sketch": id}));
        assert_eq!(worker.doc.marker, s.doc.marker);

        let mut cancelled = worker.scratch();
        run(&mut cancelled, "sketch.line", json!({"points": [[30, 0], [40, 0]]}));
        run(&mut cancelled, "sketch.cancel", json!({}));
        assert_eq!(cancelled.doc.sketch(id).unwrap(), s.doc.sketch(id).unwrap(), "Cancel keeps the deletion made before the worker entered");
        assert_eq!(cancelled.doc.marker, None);

        s.accept_computed(worker).unwrap();
        let finish = run(&mut s, "sketch.finish", json!({}));
        assert_eq!(s.doc.marker, None);
        assert_eq!(finish["failing"][0]["feature"], "Extrude1");
    }
}

#[test]
fn finishing_a_temporary_sketch_edit_at_the_undo_limit_keeps_the_original_design() {
    let (mut s, id) = sketch_below_a_solid();
    for i in 0..crate::MAX_UNDO {
        run(&mut s, "browser.visibility", json!({"items": ["Body1"], "visible": i % 2 != 0}));
    }
    assert_eq!(s.undo.len(), crate::MAX_UNDO);
    let before = s.doc.to_json();
    run(&mut s, "sketch.edit", json!({"sketch": id, "restore_marker": null}));
    for y in [20, 30] {
        run(&mut s, "sketch.line", json!({"points": [[0, y], [10, y]]}));
    }
    run(&mut s, "sketch.finish", json!({}));
    assert!(s.undo.len() <= crate::MAX_UNDO);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
    assert_eq!(s.active_sketch, None);
    assert_eq!(s.model.state().bodies.len(), 1);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc.marker, None);
    assert_eq!(s.doc.sketch(id).unwrap().curves.len(), 6);
}

/// #28318: at the undo limit every new step drops the oldest one, so the step the sketch was
/// opened after moves down in the history. Cancel still finds it, and still works when the limit
/// has dropped it and only the sketch's own steps are left.
#[test]
fn cancelling_a_sketch_at_the_undo_limit_puts_the_design_back() {
    for lines in [2, crate::MAX_UNDO + 3] {
        let (mut s, id) = sketch_below_a_solid();
        for i in 0..crate::MAX_UNDO {
            run(&mut s, "browser.visibility", json!({"items": ["Body1"], "visible": i % 2 != 0}));
        }
        assert_eq!(s.undo.len(), crate::MAX_UNDO);
        let before = s.doc.to_json();
        run(&mut s, "sketch.edit", json!({"sketch": id}));
        for i in 0..lines {
            run(&mut s, "sketch.line", json!({"points": [[0, 20 + i], [10, 20 + i]]}));
        }
        assert_eq!(s.undo.len(), crate::MAX_UNDO);
        assert_eq!(run(&mut s, "sketch.cancel", json!({}))["removed"], false, "{lines} lines");
        assert_eq!(s.doc.to_json(), before, "{lines} lines");
        assert_eq!(s.active_sketch, None);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.active_sketch, Some(id), "undo goes back into the sketch");
        assert_eq!(s.doc.sketch(id).unwrap().curves.len(), 4 + lines);
    }

    // A worker that enters the open sketch cancels back to where it entered, also when the limit
    // has counted the entry's place in the history down to nothing.
    let (mut s, id) = sketch_below_a_solid();
    for i in 0..crate::MAX_UNDO {
        run(&mut s, "browser.visibility", json!({"items": ["Body1"], "visible": i % 2 != 0}));
    }
    run(&mut s, "sketch.edit", json!({"sketch": id}));
    let mut worker = s.scratch();
    for i in 0..crate::MAX_UNDO + 3 {
        run(&mut worker, "sketch.line", json!({"points": [[0, 20 + i], [10, 20 + i]]}));
    }
    s.accept_computed(worker).unwrap();
    let entry = s.sketch_entry.as_ref().unwrap();
    assert!(entry.undo_len == 0 && entry.undo_top.is_some());
    for reenter in [true, false] {
        let mut worker = s.scratch();
        if reenter {
            run(&mut worker, "sketch.edit", json!({"sketch": id}));
        }
        run(&mut worker, "sketch.line", json!({"points": [[30, 0], [40, 0]]}));
        match worker.execute("sketch.cancel", &json!({})) {
            Ok(_) => assert!(reenter, "a worker that did not enter the sketch has no place to cancel to"),
            Err(e) => assert!(!reenter && e.to_string().contains("no longer leads back"), "{e}"),
        }
        if reenter {
            assert_eq!(worker.doc.sketch(id).unwrap(), s.doc.sketch(id).unwrap(), "Cancel keeps the lines drawn before the worker entered");
        }
    }

    // A history that no longer holds the step the sketch was opened after, with other steps in
    // it, is still refused.
    let (mut s, id) = sketch_below_a_solid();
    run(&mut s, "sketch.edit", json!({"sketch": id}));
    run(&mut s, "sketch.line", json!({"points": [[0, 20], [10, 20]]}));
    s.undo.remove(s.undo.len() - 2);
    let err = s.execute("sketch.cancel", &json!({})).unwrap_err().to_string();
    assert!(err.contains("no longer leads back"), "{err}");
}

#[test]
fn undoing_cancel_then_finishing_restores_the_temporary_sketch_marker() {
    let (mut s, id) = sketch_below_a_solid();
    run(&mut s, "sketch.edit", json!({"sketch": id, "restore_marker": null}));
    run(&mut s, "sketch.line", json!({"points": [[0, 20], [10, 20]]}));
    run(&mut s, "sketch.cancel", json!({}));
    assert_eq!(s.doc.marker, None);
    assert_eq!(s.doc.sketch(id).unwrap().curves.len(), 4);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.active_sketch, Some(id));
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(s.doc.marker, None);
    assert_eq!(s.active_sketch, None);
    assert_eq!(s.doc.sketch(id).unwrap().curves.len(), 5);
    assert_eq!(s.model.state().bodies.len(), 1);
}

/// #15414: another edit that finishes the sketch (the Extrude key pressed by mistake) leaves the
/// sketch's own steps in the history apart: one Undo takes back one change of the sketch, not
/// the whole session the person had drawn.
#[test]
fn undo_after_another_edit_finished_the_sketch_takes_back_one_change() {
    let (mut s, id) = sketch_below_a_solid();
    // The person opens the sketch and draws a circle and a line in it.
    run(&mut s, "sketch.edit", json!({"sketch": id}));
    run(&mut s, "sketch.circle.center", json!({"center": [40, 30], "radius": 6}));
    run(&mut s, "sketch.line", json!({"points": [[-20, 20], [-10, 25]]}));
    assert_eq!(s.doc.sketch(id).unwrap().curves.len(), 6);
    // The Extrude key by mistake: it finishes the sketch and makes the solid.
    run(&mut s, "solid.extrude", json!({"distance": 5}));
    assert_eq!(s.active_sketch, None, "the sketch is finished");
    // One Undo takes the extrude back; the sketch keeps every curve the person drew.
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.sketch(id).unwrap().curves.len(), 6, "the sketch keeps every curve");
    // The next Undo takes back ONE change of the sketch, not the whole session.
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.sketch(id).unwrap().curves.len(), 5, "one change of the sketch is taken back");
    // And the next one takes back the other, still one at a time.
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.sketch(id).unwrap().curves.len(), 4, "the other change is taken back too");
}

/// #14010: a sketch with features after it, opened by `sketch.edit` without `restore_marker`
/// (as MCP calls it), is edited with the timeline rolled to it: each sketch command evaluates up
/// to the sketch only, and the later features are rebuilt once, at Finish. A save made during the
/// edit (which names an unnamed design after its file) holds the whole timeline and leaves Finish
/// and Cancel working, Cancel puts the design back, and `restore_marker: false` keeps the old
/// in-place edit that rebuilds the later features after every command.
#[test]
fn editing_a_mid_timeline_sketch_rebuilds_later_features_once_at_finish() {
    let (mut s, id) = sketch_below_a_solid();
    for x in [40, 60, 80] {
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [x, 0, 0]}));
    }
    let bodies = s.model.state().bodies.len();
    let before = (*s.doc).clone();
    // The design as it was, under the name the last save gave it.
    let unchanged = |s: &Session| {
        let mut doc = (*s.doc).clone();
        doc.name.clone_from(&before.name);
        doc == before
    };
    let dir = std::env::temp_dir().join(format!("solidcraft-mid-edit-save-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    run(&mut s, "sketch.edit", json!({"sketch": id}));
    for y in [20, 30] {
        run(&mut s, "sketch.line", json!({"points": [[0, y], [10, y]]}));
        assert!(s.model.last_recomputed <= 1, "only the sketch is evaluated, not the 4 features after it: {}", s.model.last_recomputed);
        let shown = s.model.result(id).and_then(|r| r.state.sketch(id)).map(|k| k.sketch.curves.len());
        assert_eq!(shown, Some(s.doc.sketch(id).unwrap().curves.len()), "the sketch's own solve is shown");
    }
    // A save during the edit holds the whole timeline, not the temporary rollback.
    let path = dir.join("Mid edit.solidcraft");
    run(&mut s, "file.save_as", json!({"path": path.to_string_lossy()}));
    let saved = solidcraft_io::read_design(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!((saved.name.as_str(), saved.marker), ("Mid edit", None));
    assert_eq!(saved.sketch(id).unwrap().curves.len(), 6);
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(s.doc.marker, None);
    assert_eq!(s.model.state().bodies.len(), bodies);
    assert!(s.model.results.iter().all(|r| !r.stale && !r.skipped));
    let undone = run(&mut s, "edit.undo", json!({}));
    assert_eq!(undone["undone"], "Edit Sketch");
    assert_eq!(undone["undone_steps"], 2);
    assert!(unchanged(&s), "the edit is one Undo step");
    assert_eq!(s.active_sketch, None);
    assert_eq!(s.model.state().bodies.len(), bodies);
    let redone = run(&mut s, "edit.redo", json!({}));
    assert_eq!(redone["redone"], "Edit Sketch");
    assert_eq!(redone["redone_steps"], 2);
    let undone_again = run(&mut s, "edit.undo", json!({}));
    assert_eq!(undone_again["undone"], "Edit Sketch");
    assert_eq!(undone_again["undone_steps"], 2);

    // Cancel puts the timeline back as well, a save during the edit included.
    run(&mut s, "sketch.edit", json!({"sketch": id}));
    run(&mut s, "sketch.line", json!({"points": [[0, 20], [10, 20]]}));
    run(&mut s, "file.save_as", json!({"path": dir.join("Renamed.solidcraft").to_string_lossy()}));
    run(&mut s, "sketch.cancel", json!({}));
    assert!(unchanged(&s));
    assert_eq!(s.model.state().bodies.len(), bodies);
    let _ = std::fs::remove_dir_all(&dir);

    // The old in-place edit, kept behind `restore_marker: false`.
    run(&mut s, "sketch.edit", json!({"sketch": id, "restore_marker": false}));
    assert_eq!(s.doc.marker, None);
    run(&mut s, "sketch.line", json!({"points": [[0, 20], [10, 20]]}));
    // Rebuilt, or made again from what they changed when what they read is as it was (#6183).
    let evaluated = s.model.last_recomputed + s.model.last_restored;
    assert!(evaluated > 1, "in place, the later features are evaluated: {evaluated}");
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(s.doc.marker, None);
    assert!(s.execute("sketch.edit", &json!({"sketch": id, "restore_marker": true})).is_err());
}

#[test]
fn cancel_removes_a_new_sketch_with_its_dimensions_and_undo_brings_it_back() {
    let mut s = Session::default();
    let before = s.doc.to_json();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": 25}));
    let drawn = s.doc.to_json();
    let r = run(&mut s, "sketch.cancel", json!({}));
    assert_eq!(r["removed"], true);
    assert_eq!(s.active_sketch, None);
    assert_eq!(s.doc.to_json(), before, "the sketch and its dimension parameter are gone");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), drawn);
    assert!(s.active_sketch.is_some(), "undo goes back into the sketch");
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc.to_json(), before);
}

/// #30199: after a cancelled sketch the design's id counter is behind the ids the session
/// gave out, and the next Create Sketch raises it. Cancel still takes that sketch back.
#[test]
fn cancel_works_again_on_a_sketch_created_after_a_cancelled_one() {
    // The id counter moves on past cancelled ids (#28014): the rest of the design comes back.
    let without_counter = |s: &Session| {
        let mut doc = (*s.doc).clone();
        doc.next_id = 0;
        doc.to_json()
    };
    for drawn in [false, true] {
        let mut s = Session::default();
        for round in 0..3 {
            let before = without_counter(&s);
            run(&mut s, "sketch.create", json!({"plane": "XY"}));
            if drawn {
                run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 5]]}));
            }
            let r = run(&mut s, "sketch.cancel", json!({}));
            assert_eq!(r["removed"], true, "round {round}");
            assert_eq!(s.active_sketch, None);
            assert_eq!(without_counter(&s), before, "round {round}");
        }
    }
}

#[test]
fn cancel_puts_an_edited_sketch_back_as_it_was_opened() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5}));
    let opened = s.doc.to_json();
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    assert!((volume(&mut s) - 1000.0).abs() < 1e-6);
    run(&mut s, "sketch.edit", json!({"sketch": "Base"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": 40}));
    run(&mut s, "sketch.line", json!({"points": [[0, 20], [10, 30]]}));
    let r = run(&mut s, "sketch.cancel", json!({}));
    assert_eq!(r["removed"], false);
    assert_eq!(s.doc.to_json(), opened);
    assert!((volume(&mut s) - 1000.0).abs() < 1e-6, "the solid is built from the sketch as it was");

    // Finishing keeps the changes: there is nothing left to cancel.
    run(&mut s, "sketch.edit", json!({"sketch": "Base"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": 40}));
    run(&mut s, "sketch.finish", json!({}));
    assert!((volume(&mut s) - 2000.0).abs() < 1e-6);
    assert!(s.execute("sketch.cancel", &json!({})).is_err(), "not in a sketch");
}

/// #23035: Finish closes the editor; Undo can reopen its earlier drawing steps.
/// Cancel still returns to the entry of that sketch, as it did before Finish.
#[test]
fn cancel_works_after_undo_reopens_a_finished_new_sketch() {
    for extra_curve in [false, true] {
        let mut s = Session::default();
        let before = s.doc.to_json();
        let id = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 50]}));
        if extra_curve {
            run(&mut s, "sketch.circle.center", json!({"center": [120, 25], "radius": 5}));
        }
        run(&mut s, "sketch.finish", json!({}));
        assert_eq!(s.active_sketch, None);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.active_sketch, Some(id));
        assert_eq!(s.doc.sketch(id).unwrap().curves.len(), if extra_curve { 4 } else { 0 });
        let reopened = s.doc.to_json();

        let cancelled = run(&mut s, "sketch.cancel", json!({}));
        assert_eq!(cancelled["removed"], true);
        assert_eq!(s.active_sketch, None);
        assert_eq!(s.doc.to_json(), before, "Cancel removes the complete newly created sketch");

        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.active_sketch, Some(id));
        assert_eq!(s.doc.to_json(), reopened, "Undo of Cancel brings the reopened edit back");
        run(&mut s, "edit.redo", json!({}));
        assert_eq!(s.active_sketch, None);
        assert_eq!(s.doc.to_json(), before, "Redo of Cancel removes the same sketch");

        run(&mut s, "edit.undo", json!({}));
        assert_eq!(run(&mut s, "sketch.cancel", json!({}))["removed"], true);
        assert_eq!(s.doc.to_json(), before, "the restored entry also supports Cancel again");
    }
}

/// A single retained last entry is insufficient: Undo can cross a second finished
/// sketch and then reopen a drawing step of the first one.
#[test]
fn undo_restores_the_cancel_entry_of_an_earlier_finished_sketch() {
    let mut s = Session::default();
    let before = s.doc.to_json();
    let first = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "First"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 50]}));
    run(&mut s, "sketch.finish", json!({}));
    let second = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Second"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]}));
    run(&mut s, "sketch.finish", json!({}));

    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.active_sketch, Some(second));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc.feature(second).is_none());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.active_sketch, Some(first));

    assert_eq!(run(&mut s, "sketch.cancel", json!({}))["removed"], true);
    assert_eq!(s.active_sketch, None);
    assert_eq!(s.doc.to_json(), before, "Cancel uses the first sketch's entry, not the second one's");
}

/// Saving renames history documents. A reopened sketch's saved entry must
/// follow the same documents, including the Arc that anchors its undo boundary.
#[test]
fn cancel_after_undo_of_a_finished_sketch_keeps_its_saved_design_name() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5}));
    let mut before = (*s.doc).clone();
    let id = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 50]}));
    run(&mut s, "sketch.finish", json!({}));

    let dir = std::env::temp_dir().join(format!("solidcraft-reopened-cancel-save-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    run(&mut s, "file.save_as", json!({"path": dir.join("Reopened.solidcraft").to_string_lossy()}));
    assert_eq!(s.doc.name, "Reopened");
    before.name.clone_from(&s.doc.name);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.active_sketch, Some(id));
    assert_eq!(run(&mut s, "sketch.cancel", json!({}))["removed"], true);
    assert_eq!(s.doc.to_json(), before.to_json(), "Cancel preserves the saved name and the original body");
    let _ = std::fs::remove_dir_all(dir);
}

/// Save As preserves aliases between display-only undo steps and the entry anchor.
#[test]
fn saving_shared_history_before_undo_keeps_the_reopened_sketch_cancellable() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5}));
    for visible in [false, true] {
        run(&mut s, "browser.visibility", json!({"items": ["Body1"], "visible": visible}));
    }
    let entry_anchor = s.undo.len() - 1;
    let mut before = (*s.doc).clone();
    let id = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 50]}));
    run(&mut s, "sketch.finish", json!({}));

    let steps = &s.undo[entry_anchor - 1..=entry_anchor];
    assert!(std::sync::Arc::ptr_eq(&steps[0].doc, &steps[1].doc), "display-only steps still share their document before Save As");

    let dir = std::env::temp_dir().join(format!("solidcraft-shared-cancel-save-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    run(&mut s, "file.save_as", json!({"path": dir.join("Shared.solidcraft").to_string_lossy()}));
    assert_eq!(s.doc.name, "Shared");
    before.name.clone_from(&s.doc.name);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.active_sketch, Some(id));
    assert_eq!(run(&mut s, "sketch.cancel", json!({}))["removed"], true);
    assert_eq!(s.doc.to_json(), before.to_json(), "Cancel keeps the saved name and original body");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn cancel_refuses_once_undo_has_gone_back_past_where_the_sketch_was_opened() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.edit", json!({"sketch": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 5], [10, 5]]}));
    // Back past the edit: the first line's step is undone too, still inside the sketch.
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.active_sketch.is_some());
    let before = s.doc.to_json();
    let e = s.execute("sketch.cancel", &json!({})).unwrap_err().to_string();
    // What it names leaves the sketch from here; Undo, which led here, doesn't (#35188).
    assert!(e.contains("Finish Sketch") && !e.contains("use Undo"), "{e}");
    assert_eq!(s.doc.to_json(), before, "nothing changed");
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(s.active_sketch, None);
    assert!(s.doc.sketch(s.doc.features[0].id).unwrap().curves.is_empty(), "the sketch stays as Undo left it");
}

/// A sketch opened in the window that Undo has emptied goes when it is finished, so the refused
/// Cancel Sketch says that instead of promising to leave it as it is (#35188). With something
/// left in it, the sketch stays and the message says so.
#[test]
fn a_refused_cancel_says_when_finish_sketch_removes_the_emptied_sketch() {
    for (drawn_first, goes) in [(1, true), (2, false)] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        for y in 0..drawn_first {
            run(&mut s, "sketch.line", json!({"points": [[0, y], [10, y]], "infer": false}));
        }
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sketch.edit", json!({"sketch": "S"}));
        s.mark_sketch_entered_by_person();
        run(&mut s, "sketch.line", json!({"points": [[0, 5], [10, 5]], "infer": false}));
        // The line of this edit, then the last one drawn before it.
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "edit.undo", json!({}));
        let id = s.active_sketch.expect("the sketch is still open");
        assert_eq!(s.doc.sketch(id).unwrap().curves.is_empty(), goes);
        let e = s.execute("sketch.cancel", &json!({})).unwrap_err().to_string();
        assert_eq!(e.contains("Finish Sketch to leave it, which removes the sketch because it is empty now"), goes, "{e}");
        assert_eq!(e.contains("Finish Sketch to leave it as it is now"), !goes, "{e}");
        run(&mut s, "sketch.finish", json!({}));
        assert_eq!(s.active_sketch, None);
        assert_eq!(s.doc.feature(id).is_none(), goes, "Finish Sketch does what the message says");
    }
}

/// A line tangent to a free circle, one end dragged off the line: the other end stays where it
/// is and the circle takes the change (it moved the far end, by 0.4 mm towards the dragged one
/// for a 5 mm pull, though nothing needed it to).
#[test]
fn dragging_an_end_of_a_tangent_line_leaves_its_other_end_still() {
    let mut s = new_sketch();
    let c = run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}))["curves"][0].as_str().unwrap().to_string();
    let l = run(&mut s, "sketch.line", json!({"points": [[-20, 10], [20, 10]], "infer": false, "connect": false}))["curves"][0]
        .as_str()
        .unwrap()
        .to_string();
    run(&mut s, "sketch.constraint.tangent", json!({"a": l, "b": c}));
    let at = |s: &Session, id: &str| {
        let sk = sketch(s);
        sk.resolve_point(id).and_then(|i| sk.point(i)).unwrap()
    };
    let start = at(&s, &format!("{l}.start"));
    drag(&mut s, &format!("{l}.end"), [20.0, 10.0], [5.0, 12.0]);
    assert!(at(&s, &format!("{l}.start")).dist(start) < 1e-7, "the far end moved: {:?}", at(&s, &format!("{l}.start")));
    assert!(
        at(&s, &format!("{l}.end")).dist(cad_values::Vec2::new(5.0, 12.0)) < 1e-6,
        "the end went where dragged: {:?}",
        at(&s, &format!("{l}.end"))
    );
    let si = run(&mut s, "sketch.inspect", json!({}));
    assert!(si["failing"].as_array().is_some_and(Vec::is_empty), "still tangent: {si}");
}

// ---------------------------------------------------------------------------------------------
// A dimension without a value restates its measurement in the design's units (#3812): `1 in`
// for a 25.4 mm line in an inch design, so the value box opens in the units the text shows.

/// A sketch with a 25.4 mm line `l1` in a design in `units`.
fn units_line(units: &str) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [25.4, 0]], "ids": ["l1"]}));
    run(&mut s, "document.units", json!({"units": units}));
    s
}

fn units_param(s: &Session, name: &str) -> (String, String) {
    let p = s.doc.param(name).unwrap();
    (p.expr.clone(), p.unit.clone())
}

fn units_line_end(s: &Session) -> f64 {
    let state = s.model.state();
    let sk = &state.sketch(s.active_sketch.unwrap()).unwrap().sketch;
    sk.point(sk.resolve_point("l1.end").unwrap()).unwrap().x
}

#[test]
fn a_dimension_without_a_value_is_written_in_the_design_units() {
    for (units, expr) in [("in", "1 in"), ("mm", "25.4 mm"), ("cm", "2.54 cm"), ("ft", "0.083333333 ft"), ("m", "0.0254 m")] {
        let mut s = units_line(units);
        let r = run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "scale_sketch": true}));
        let name = r["param"].as_str().unwrap();
        assert_eq!(units_param(&s, name), (expr.to_string(), units.to_string()), "{units}");
        assert!((units_line_end(&s) - 25.4).abs() < 1e-5, "{units}: the restated dimension moves nothing ({})", units_line_end(&s));
    }
}

#[test]
fn a_typed_bare_number_still_means_the_design_units() {
    let mut s = units_line("in");
    let r = run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": "2"}));
    assert_eq!(units_param(&s, r["param"].as_str().unwrap()).0, "2 in");
    assert!((units_line_end(&s) - 50.8).abs() < 1e-6);
}

#[test]
fn a_driven_dimension_made_driving_and_autoconstrain_dimensions_use_the_design_units() {
    let mut s = units_line("in");
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "driven": true}));
    let state = s.model.state();
    let id = state.sketch(s.active_sketch.unwrap()).unwrap().sketch.constraints.iter().find(|c| c.driven).unwrap().id.clone();
    run(&mut s, "sketch.toggle_driven", json!({"constraint": id, "driven": false}));
    let made = s.doc.params.iter().find(|p| p.model).unwrap();
    assert_eq!((made.expr.as_str(), made.unit.as_str()), ("1 in", "in"));

    let mut s = units_line("in");
    run(&mut s, "sketch.auto_constrain", json!({}));
    let lengths: Vec<_> = s.doc.params.iter().filter(|p| p.model && p.unit != "deg").collect();
    assert!(!lengths.is_empty(), "AutoConstrain dimensioned the line");
    assert!(lengths.iter().all(|p| p.unit == "in" && p.expr.ends_with(" in")), "{lengths:?}");
}

/// A 1:10 diameter taper changes the radius by 5 mm over 100 mm, in either drawing direction.
/// Placing the text in the obtuse sector must not turn the profile through half a turn.
#[test]
fn diametral_taper_follows_the_run_and_reverses_after_reopening() {
    for (entities, points, fixed, free, kind) in
        [(["l1", "x"], [[0, 0], [100, 5]], "l1.start", "l1.end", "auto"), (["x", "l1"], [[100, 8], [0, 0]], "l1.end", "l1.start", "angle")]
    {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points": points, "connect": false}));
        run(&mut s, "sketch.constraint.fix", json!({"entity": fixed}));
        let length = run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "type": "horizontal", "value": 100}));
        let taper = run(&mut s, "sketch.dimension", json!({"entities": entities, "type": kind, "value": "1:10", "text_at": [50, 30]}));
        assert_eq!(taper["expression"], "atan2((1) / 2; (10))");
        let check = |s: &Session, x: f64, y: f64| {
            let end = pt(s, free);
            assert!((end.x - x).abs() < 1e-6 && (end.y - y).abs() < 1e-6, "{entities:?}: {end:?}");
        };
        check(&s, 100.0, 5.0);
        let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        reopened.active_sketch = s.active_sketch;
        assert_eq!(sketch(&reopened).diametral_tapers.len(), 1);
        assert_eq!(reopened.doc.param(taper["param"].as_str().unwrap()).unwrap().expr, taper["expression"]);
        run(&mut reopened, "parameters.change", json!({"name": length["param"], "expression": "120 mm"}));
        check(&reopened, 120.0, 6.0);
        run(&mut reopened, "parameters.change", json!({"name": taper["param"], "expression": "-1:10"}));
        check(&reopened, 120.0, -6.0);
        run(&mut reopened, "edit.undo", json!({}));
        check(&reopened, 120.0, 6.0);
    }
}

#[test]
fn a_clockwise_taper_reports_the_signed_angle_and_can_replace_a_sector_angle() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [100, -5]], "infer": false}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": "l1.start"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "type": "horizontal", "value": 100}));
    let angle = run(&mut s, "sketch.dimension", json!({"entities": ["l1", "x"], "value": "-1:10"}));
    // Clockwise atan(5 / 100), in degrees to the six places the command reports.
    assert_eq!(angle["measured"], -2.862405);
    run(&mut s, "edit.undo", json!({}));
    let sector = run(&mut s, "sketch.dimension", json!({"entities": ["l1", "x"], "text_at": [60, 30]}));
    assert!(sector["measured"].as_f64().unwrap() > 90.0);
    let name = sector["param"].as_str().unwrap();
    run(&mut s, "parameters.change", json!({"changes": {name: "1:10"}}));
    let end = pt(&s, "l1.end");
    assert!((end.x - 100.0).abs() < 1e-6 && (end.y - 5.0).abs() < 1e-6);
}

#[test]
fn only_a_ratio_marks_an_angle_as_a_taper() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [100, 5]], "infer": false}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": "l1.start"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "type": "horizontal", "value": 100}));
    let angle = run(&mut s, "sketch.dimension", json!({"entities": ["l1", "x"], "value": "slope = 1:10"}));
    assert_eq!(angle["expression"], "slope");
    assert_eq!(sketch(&s).diametral_tapers.len(), 1);
    run(&mut s, "parameters.change", json!({"name": angle["param"], "expression": "slope = −1:10"}));
    let end = pt(&s, "l1.end");
    assert!((end.x - 100.0).abs() < 1e-6 && (end.y + 5.0).abs() < 1e-6);
    run(&mut s, "parameters.change", json!({"name": "slope", "expression": "5 deg"}));
    assert!(sketch(&s).diametral_tapers.is_empty());
    run(&mut s, "parameters.change", json!({"changes": {"slope": "1:10"}}));
    assert_eq!(sketch(&s).diametral_tapers.len(), 1);
    assert!((pt(&s, "l1.end").y - 5.0).abs() < 1e-6);
    let name = angle["param"].as_str().unwrap();
    run(&mut s, "parameters.change", json!({"changes": {name: "5 deg", "slope": "1:20"}}));
    assert!(sketch(&s).diametral_tapers.is_empty());
    assert_eq!(s.doc.param(name).unwrap().expr, "5 deg");
    run(&mut s, "parameters.change", json!({"changes": {name: "=slope", "slope": "1:10"}}));
    assert_eq!(sketch(&s).diametral_tapers.len(), 1);
    run(&mut s, "parameters.change", json!({"name": name, "expression": "slope = -1:10"}));
    assert_eq!(s.doc.param(name).unwrap().expr, "=slope");
    assert!((pt(&s, "l1.end").y + 5.0).abs() < 1e-6);
    run(&mut s, "parameters.change", json!({"name": name, "expression": "atan2((1) / 2; (10))"}));
    assert!(sketch(&s).diametral_tapers.is_empty());
}

#[test]
fn resubmitting_a_named_taper_keeps_its_ratio_until_a_degree_edit() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [100, 5]], "infer": false}));
    let angle = run(&mut s, "sketch.dimension", json!({"entities": ["l1", "x"], "value": "slope = 1:10"}));
    let name = angle["param"].as_str().unwrap();
    run(&mut s, "parameters.change", json!({"changes": {name: "=slope", "slope": "1:10"}}));
    run(&mut s, "parameters.change", json!({"changes": {name: "=slope"}}));
    assert_eq!(sketch(&s).diametral_tapers.len(), 1);
    run(&mut s, "parameters.change", json!({"name": name, "expression": "slope = 5 deg"}));
    assert!(sketch(&s).diametral_tapers.is_empty());
    assert_eq!(s.doc.param(name).unwrap().expr, "=slope");
    assert_eq!(s.doc.param("slope").unwrap().expr, "5 deg");
}

fn copied_profile(value: &str) -> (Session, String) {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [100, 0]], "infer": false}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [100, 5]], "infer": false}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1", "l2"], "value": value}));
    run(&mut s, "sketch.copy", json!({"entities": ["l1", "l2"]}));
    let pasted = run(&mut s, "sketch.paste", json!({"translate": [0, 20]}));
    (s, pasted["constraints"][0].as_str().unwrap().to_string())
}

#[test]
fn a_pasted_taper_and_a_replaced_sketch_keep_the_ratio_on_the_new_dimensions() {
    let (mut s, pasted) = copied_profile("1:10");
    assert!(sketch(&s).diametral_tapers.contains(&pasted));
    let source = s.active_sketch.unwrap();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.replace", json!({"from": source}));
    let sk = sketch(&s);
    assert_eq!(sk.diametral_tapers.len(), 2);
    assert!(sk.constraints.iter().filter(|c| c.param.is_some()).all(|c| sk.diametral_tapers.contains(&c.id)));
}

#[test]
fn a_named_taper_only_keeps_its_parameter_in_the_same_design() {
    let (s, pasted) = copied_profile("slope = 1:10");
    let local = sketch(&s);
    let name = local.constraints.iter().find(|c| c.id == pasted).unwrap().param.as_deref().unwrap();
    assert_eq!(s.doc.param(name).unwrap().expr, "slope");

    let mut other = new_sketch();
    other.sketch_clipboard = Some(s.sketch_clipboard.as_ref().unwrap().for_another_design());
    run(&mut other, "sketch.paste", json!({}));
    let foreign = sketch(&other);
    let taper = foreign.constraints.iter().find(|c| foreign.diametral_tapers.contains(&c.id)).unwrap();
    let param = other.doc.param(taper.param.as_deref().unwrap()).unwrap();
    assert_eq!(param.expr, "atan2((1) / 2; (10))");
    assert!(other.doc.param("slope").is_none());
}

#[test]
fn a_shared_angle_becomes_a_taper_only_outside_a_closed_group() {
    let (mut s, pasted) = copied_profile("slope = 5 deg");
    run(&mut s, "sketch.group.make", json!({"curves": ["l1", "l2"]}));
    let before = sketch(&s);
    let held = before.constraints.iter().find(|c| c.param.is_some() && before.is_held(&c.id)).unwrap();
    run(&mut s, "parameters.change", json!({"name": "slope", "expression": "1:10"}));
    let after = sketch(&s);
    assert!(after.diametral_tapers.contains(&pasted));
    assert!(!after.diametral_tapers.contains(&held.id));
    // The shared value still updates, but the group keeps the original rays and sector.
    let mut expected = held.clone();
    expected.kind.set_value(after.constraints.iter().find(|c| c.id == pasted).unwrap().kind.value().unwrap());
    assert_eq!(after.constraints.iter().find(|c| c.id == held.id), Some(&expected));
}

#[test]
fn a_paste_follows_a_shared_angle_converted_to_or_from_a_taper_since_copy() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [100, 0]], "construction": true, "infer": false}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [100, -5]], "infer": false}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1", "l2"], "text_at": [60, -2], "value": "slope = 5 deg"}));
    run(&mut s, "sketch.copy", json!({"entities": ["l1", "l2"]}));
    run(&mut s, "parameters.change", json!({"name": "slope", "expression": "1:10"}));
    let pasted = run(&mut s, "sketch.paste", json!({"translate": [0, 30]}));
    assert!(sketch(&s).diametral_tapers.contains(pasted["constraints"][0].as_str().unwrap()));
    // Positive 1:10 must give +5 mm per 100 mm along the copied reference, even if it rotated.
    let axis = pt(&s, "l3.end") - pt(&s, "l3.start");
    let profile = pt(&s, "l4.end") - pt(&s, "l4.start");
    let rise = axis.x * profile.y - axis.y * profile.x;
    let run_length = axis.x * profile.x + axis.y * profile.y;
    assert!((rise / run_length - 0.05).abs() < 1e-6);

    run(&mut s, "sketch.copy", json!({"entities": ["l1", "l2"]}));
    run(&mut s, "parameters.change", json!({"name": "slope", "expression": "5 deg"}));
    run(&mut s, "sketch.paste", json!({"translate": [0, 60]}));
    assert!(sketch(&s).diametral_tapers.is_empty());
}

#[test]
fn diameter_tapers_accept_decimal_commas_on_either_side() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [100, 5]], "infer": false}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": "l1.start"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "type": "horizontal", "value": 100}));
    let angle = run(&mut s, "sketch.dimension", json!({"entities": ["l1", "x"], "value": "1:2,5"}));
    assert!((pt(&s, "l1.end").y - 20.0).abs() < 1e-6);
    run(&mut s, "parameters.change", json!({"name": angle["param"], "expression": "-0,5:2,5"}));
    assert!((pt(&s, "l1.end").y + 10.0).abs() < 1e-6);
    let expr = &s.doc.param(angle["param"].as_str().unwrap()).unwrap().expr;
    assert_eq!(solidcraft_doc::expr::diametral_taper_ratio(expr).as_deref(), Some("-0,5:2,5"));
    assert!(s.execute("parameters.change", &json!({"name": angle["param"], "expression": "1:2,5,6"})).is_err());
}

#[test]
fn invalid_diametral_taper_leaves_the_sketch_unchanged() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [100, 5]]}));
    let before = s.doc.clone();
    let undo = s.undo.len();
    for value in ["1:0", "1:-10", "1:2:3", "NaN:10"] {
        assert!(s.execute("sketch.dimension", &json!({"entities": ["l1", "x"], "value": value})).is_err(), "{value}");
        assert_eq!(s.doc, before);
        assert_eq!(s.undo.len(), undo);
    }
}

/// #40734: a changed angle turns the second line of the dimension about the corner, and the first one
/// stays where it is. Where the second one can't turn, the first one does.
#[test]
fn a_changed_angle_keeps_its_first_line() {
    for hold_second in [false, true] {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points": [[5, 5], [45, 5]], "infer": false}));
        run(&mut s, "sketch.line", json!({"points": [[5, 5], [35, 35]], "infer": false}));
        let angle = run(&mut s, "sketch.dimension", json!({"entities": ["l1", "l2"], "type": "angle", "value": "45 deg"}));
        if hold_second {
            run(&mut s, "sketch.constraint.fix", json!({"entity": "l2.start"}));
            run(&mut s, "sketch.constraint.fix", json!({"entity": "l2.end"}));
        }
        for degrees in [60.0, 30.0, 45.0] {
            run(&mut s, "parameters.change", json!({"name": angle["param"], "expression": format!("{degrees} deg")}));
            let sk = sketch(&s);
            let at = |p: &str| sk.point(sk.resolve_point(p).unwrap()).unwrap();
            let near = |p: &str, x: f64, y: f64| at(p).dist(cad_values::Vec2::new(x, y)) < 1e-6;
            let (first, second) = (at("l1.end") - at("l1.start"), at("l2.end") - at("l2.start"));
            let turned = first.cross(second).det_atan2(first.dot(second)).to_degrees();
            assert!((turned - degrees).abs() < 1e-6, "{degrees}, second held {hold_second}: {turned}");
            assert!(near("l1.start", 5.0, 5.0), "{degrees}, second held {hold_second}: {:?}", at("l1.start"));
            let (stays, x, y) = if hold_second { ("l2.end", 35.0, 35.0) } else { ("l1.end", 45.0, 5.0) };
            assert!(near(stays, x, y), "{degrees}, second held {hold_second}: {stays} at {:?}", at(stays));
        }
    }
}

/// #6070: changing a rectangle side's dimension keeps the side's first corner where it is, so
/// the side grows from where it was drawn, not from both ends. A centred rectangle (Symmetric
/// about the axis) still grows both ways, as it must.
#[test]
fn a_changed_length_dimension_keeps_its_first_point() {
    let at = |s: &Session, p: &str| {
        let sk = sketch(s);
        sk.point(sk.resolve_point(p).unwrap()).unwrap()
    };
    let mut s = new_sketch();
    let r = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 10], "p1": [50, 30]}));
    let bottom = r["sides"]["bottom"].as_str().unwrap().to_string();
    let right = r["sides"]["right"].as_str().unwrap().to_string();
    let width = run(&mut s, "sketch.dimension", json!({"entities": [bottom]}))["param"].as_str().unwrap().to_string();
    let height = run(&mut s, "sketch.dimension", json!({"entities": [right]}))["param"].as_str().unwrap().to_string();
    run(&mut s, "parameters.change", json!({"name": width, "expression": "60 mm"}));
    assert!(at(&s, "p1").dist(cad_values::Vec2::new(10.0, 10.0)) < 1e-6, "the first corner stays: {:?}", at(&s, "p1"));
    assert!(at(&s, "p2").dist(cad_values::Vec2::new(70.0, 10.0)) < 1e-6, "the far corner moves: {:?}", at(&s, "p2"));
    // Several at once: the right side grows up from its start, the bottom-right corner.
    run(&mut s, "parameters.change", json!({"changes": {height: "25 mm"}}));
    assert!(at(&s, "p2").dist(cad_values::Vec2::new(70.0, 10.0)) < 1e-6, "{:?}", at(&s, "p2"));
    assert!(at(&s, "p3").dist(cad_values::Vec2::new(70.0, 35.0)) < 1e-6, "{:?}", at(&s, "p3"));

    // Centred on the Y axis: holding a corner can't keep it symmetric, so both ends move.
    let mut s = new_sketch();
    let r = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-20, 0], "p1": [20, 10]}));
    let bottom = r["sides"]["bottom"].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.symmetry", json!({"a": "p1", "b": "p2", "line": "y"}));
    let width = run(&mut s, "sketch.dimension", json!({"entities": [bottom]}))["param"].as_str().unwrap().to_string();
    run(&mut s, "parameters.change", json!({"name": width, "expression": "60 mm"}));
    assert!((at(&s, "p1").x + 30.0).abs() < 1e-6 && (at(&s, "p2").x - 30.0).abs() < 1e-6, "{:?} {:?}", at(&s, "p1"), at(&s, "p2"));
}

/// #40731: a corner's new radius moves the arc and the line ends at it. The two lines stay where
/// they are, in a rectangle without lengths, between lines nothing keeps level, and with the radius
/// a formula; a corner whose line has a length of its own still solves.
#[test]
fn a_changed_corner_radius_leaves_the_lines_where_they_are() {
    let assert_line = |s: &Session, line: &str, from: [f64; 2], to: [f64; 2]| {
        let sk = sketch(s);
        for (end, [x, y]) in [("start", from), ("end", to)] {
            let at = sk.point(sk.resolve_point(&format!("{line}.{end}")).unwrap()).unwrap();
            assert!(at.dist(cad_values::Vec2::new(x, y)) < 1e-6, "{line}.{end} is at {at:?}, not at ({x}, {y})");
        }
    };
    let mut s = new_sketch();
    run(&mut s, "parameters.add", json!({"name": "r", "expression": "3 mm"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(&mut s, "sketch.fillet", json!({"points": ["l1.end", "l2.end", "l3.end", "l4.end"], "radius": "r"}));
    for (change, r) in [
        (json!({"name": "r", "expression": "5 mm"}), 5.0),
        (json!({"changes": {"r": "2 mm"}}), 2.0),
        (json!({"name": "r", "expression": "14 mm"}), 14.0),
        (json!({"name": "r", "expression": "3 mm"}), 3.0),
    ] {
        run(&mut s, "parameters.change", change);
        assert_line(&s, "l1", [r, 0.0], [40.0 - r, 0.0]);
        assert_line(&s, "l2", [40.0, r], [40.0, 30.0 - r]);
        assert_line(&s, "l3", [40.0 - r, 30.0], [r, 30.0]);
        assert_line(&s, "l4", [0.0, 30.0 - r], [0.0, r]);
        assert!((sketch(&s).radius(4).unwrap() - r).abs() < 1e-6);
    }

    // Nothing keeps these two lines level or upright: they turned. The radius is worked out from `t`.
    let mut s = new_sketch();
    run(&mut s, "parameters.add", json!({"name": "t", "expression": "1.5 mm"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0], [40, 30]]}));
    run(&mut s, "sketch.fillet", json!({"points": ["l1.end"], "radius": "t * 2"}));
    run(&mut s, "parameters.change", json!({"name": "t", "expression": "4 mm"}));
    assert_line(&s, "l1", [0.0, 0.0], [32.0, 0.0]);
    assert_line(&s, "l2", [40.0, 8.0], [40.0, 30.0]);

    // The straight part of `l1` is 37 long and stays so: the corner has to move.
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    let r = run(&mut s, "sketch.fillet", json!({"points": ["l1.end"], "radius": 3}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "type": "length"}));
    let radius =
        sketch(&s).constraints.iter().find_map(|c| matches!(c.kind, solidcraft_sketch::ConstraintKind::Radius { .. }).then(|| c.param.clone())?);
    run(&mut s, "parameters.change", json!({"name": radius.expect("the radius has a parameter"), "expression": "5 mm"}));
    let sk = sketch(&s);
    let end = |p: &str| sk.point(sk.resolve_point(p).unwrap()).unwrap();
    assert!((end("l1.start").dist(end("l1.end")) - 37.0).abs() < 1e-6 && (sk.radius(4).unwrap() - 5.0).abs() < 1e-6, "{r}");
}

/// A tab 60 mm long with a round end of radius 10, its sides `lean` degrees off parallel each and
/// held by nothing but the arc, before and after its radius is changed to `radius`.
fn tab_given_a_radius(lean: f64, radius: f64) -> [Sketch; 2] {
    let (sin, cos) = (lean.to_radians().det_sin(), lean.to_radians().det_cos());
    let (x, y) = (50.0 + 10.0 * sin, 10.0 * cos);
    let base = y + x * sin / cos;
    let mut s = new_sketch();
    run(&mut s, "parameters.add", json!({"name": "r", "expression": "10 mm"}));
    run(&mut s, "sketch.line", json!({"points": [[x, y], [0, base], [0, -base], [x, -y]], "infer": false}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [50, 0], "start": [x, -y], "end": [x, y]}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "a1.start", "b": "l3.end"}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "a1.end", "b": "l1.start"}));
    for side in ["l1", "l3"] {
        run(&mut s, "sketch.constraint.tangent", json!({"a": side, "b": "a1"}));
    }
    run(&mut s, "sketch.dimension", json!({"entities": ["a1"], "type": "radius", "value": "r"}));
    let before = sketch(&s);
    run(&mut s, "parameters.change", json!({"name": "r", "expression": format!("{radius} mm")}));
    [before, sketch(&s)]
}

/// The round end of a tab whose sides are nearly parallel stays in its place when its radius
/// changes from 10 to 8 or 12. Scaled about the point where the sides meet, `10 / sin(lean)` away, it
/// slid along the tab by `2 / sin(lean)`: 11.5 mm at 10 degrees, 57 at 2 and 229 at a half. From
/// 14.5 degrees, where that point is 4 radii away, it is a corner like any other: the sides stay
/// where they are.
#[test]
fn a_changed_radius_leaves_the_round_end_of_a_tapered_tab_in_its_place() {
    for lean in [0.001, 0.5, 2.0, 10.0, 14.4, 14.6, 20.0] {
        for radius in [8.0, 12.0] {
            let [before, after] = tab_given_a_radius(lean, radius);
            let case = format!("{lean} degrees, radius {radius}");
            let arc = after.curves.iter().position(|c| matches!(c.kind, CurveKind::Arc { .. })).unwrap();
            assert!((after.radius(arc).unwrap() - radius).abs() < 1e-6, "{case}");
            assert_eq!(before.points.len(), after.points.len(), "{case}");
            let far = before.points.iter().zip(&after.points).map(|(p, q)| p.pos.dist(q.pos)).fold(0.0, f64::max);
            if lean < 14.5 {
                assert!(far < 5.0, "{case}: a point moved {far} mm");
            } else {
                let slid = 2.0 / f64::to_radians(lean).det_sin();
                assert!((far - slid).abs() < 1e-6, "{case}: the arc moved {far} mm, not {slid}");
            }
        }
    }
}

/// #40731: one edit gives the corners a new radius and takes a copy out of a pattern drawn before
/// them, so the corners' points move up the list. The edit goes through as it did before, with the
/// outline still square: by one formula, by two parameters, and with a second pattern growing by the
/// copy the first loses, which leaves as many points as before.
#[test]
fn a_changed_corner_radius_goes_with_fewer_pattern_copies() {
    let new_values = [json!({"n": "5"}), json!({"n": "5", "r": "4 mm"}), json!({"n": "5", "q": "4", "r": "4 mm"})];
    for (radius, changes, r, circles) in [("n * 1 mm", 0, 5.0, 8), ("r", 1, 4.0, 8), ("r", 2, 4.0, 9)] {
        let mut s = new_sketch();
        for (name, expression, unit) in [("n", "6", ""), ("q", "3", ""), ("r", "6 mm", "mm")] {
            run(&mut s, "parameters.add", json!({"name": name, "expression": expression, "unit": unit}));
        }
        run(&mut s, "sketch.circle.center", json!({"center": [120, 60], "radius": 2}));
        run(&mut s, "sketch.pattern.circular", json!({"entities": ["c1"], "center": [150, 60], "count": "n"}));
        run(&mut s, "sketch.circle.center", json!({"center": [120, 160], "radius": 2}));
        run(&mut s, "sketch.pattern.circular", json!({"entities": ["c7"], "center": [150, 160], "count": "q"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [80, 0], [80, 60], [0, 60]], "closed": true}));
        run(&mut s, "sketch.fillet", json!({"points": ["l1.end", "l2.end", "l3.end", "l4.end"], "radius": radius}));
        run(&mut s, "parameters.change", json!({"changes": new_values[changes].clone()}));
        let sk = sketch(&s);
        let count = |arc: bool| {
            sk.curves.iter().filter(|c| matches!(c.kind, CurveKind::Arc { .. }) == arc && !matches!(c.kind, CurveKind::Line { .. })).count()
        };
        assert_eq!((count(true), count(false)), (4, circles), "{changes}");
        for (i, c) in sk.curves.iter().enumerate().filter(|(_, c)| matches!(c.kind, CurveKind::Arc { .. })) {
            assert!((sk.radius(i).unwrap() - r).abs() < 1e-6, "{changes}: {}", c.id);
        }
        // The solve that shares the change out moves these ends by about 2 mm.
        for (end, [x, y]) in [
            ("l1.start", [r, 0.0]),
            ("l1.end", [80.0 - r, 0.0]),
            ("l2.start", [80.0, r]),
            ("l2.end", [80.0, 60.0 - r]),
            ("l3.start", [80.0 - r, 60.0]),
            ("l3.end", [r, 60.0]),
            ("l4.start", [0.0, 60.0 - r]),
            ("l4.end", [0.0, r]),
        ] {
            let at = sk.point(sk.resolve_point(end).unwrap()).unwrap();
            assert!(at.dist(cad_values::Vec2::new(x, y)) < 2.5, "{changes}: {end} is at {at:?}, far from ({x}, {y})");
        }
    }
}

/// #40731: the lines beside a corner stay where they are too when the corner takes its new radius
/// from a circle, through Equal.
#[test]
fn a_corner_equal_to_a_circle_leaves_its_lines_where_they_are() {
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(&mut s, "sketch.circle.center", json!({"center": [70, 10], "radius": 3}));
    run(&mut s, "sketch.dimension", json!({"entities": ["c1"], "type": "radius"}));
    let made = run(&mut s, "sketch.fillet", json!({"points": ["l1.end"], "radius": 3}));
    run(&mut s, "sketch.delete", json!({"entities": made["created"]["dimensions"]}));
    run(&mut s, "sketch.constraint.equal", json!({"a": "c1", "b": "a1"}));
    run(&mut s, "parameters.change", json!({"name": "d1", "expression": "5 mm"}));
    let sk = sketch(&s);
    for (end, [x, y]) in [("l1.start", [0.0, 0.0]), ("l1.end", [35.0, 0.0]), ("l2.start", [40.0, 5.0]), ("l2.end", [40.0, 30.0])] {
        let at = sk.point(sk.resolve_point(end).unwrap()).unwrap();
        assert!(at.dist(cad_values::Vec2::new(x, y)) < 1e-6, "{end} is at {at:?}, not at ({x}, {y})");
    }
}

/// #41698: a corner radius raised past what fits is refused with the corner and the radius it must
/// stay below, not as a sketch that flips over. The limits follow from the outline: a round of
/// radius r takes r / tan(half the corner's angle) of each line beside it.
#[test]
fn a_corner_radius_past_what_fits_names_the_corner_and_the_limit() {
    let refused = |points: Value, rounds: Value, radius: &str| {
        let mut s = new_sketch();
        run(&mut s, "parameters.add", json!({"name": "r", "expression": "3 mm"}));
        run(&mut s, "sketch.line", json!({"points": points, "closed": true}));
        for end in ["l1.start", "l1.end", "l2.end", "l3.end"] {
            run(&mut s, "sketch.constraint.fix", json!({"entity": end}));
        }
        run(&mut s, "sketch.fillet", json!({"points": rounds, "radius": "r"}));
        run(&mut s, "sketch.finish", json!({}));
        let why = s.execute("parameters.change", &json!({"name": "r", "expression": radius})).unwrap_err().to_string();
        assert_eq!(s.doc.param("r").unwrap().expr, "3 mm", "the value was changed: {why}");
        assert!(why.contains("the values were not changed") && !why.contains("flip"), "{why}");
        why
    };
    let four = json!(["l1.start", "l1.end", "l2.end", "l3.end"]);
    let rectangle = json!([[0, 0], [40, 0], [40, 30], [0, 30]]);
    // Two rounds share the 30 mm side, each taking its own radius of it: 15.
    let why = refused(rectangle.clone(), four.clone(), "20 mm");
    assert!(why.contains("radius 20 mm") && why.contains("smaller than 15 mm"), "{why}");
    // One round has the whole 30 mm side.
    let why = refused(rectangle, json!(["l1.end"]), "31 mm");
    assert!(why.contains("radius 31 mm") && why.contains("rounded corner a1") && why.contains("smaller than 30 mm"), "{why}");
    // The short side of this trapezoid is 30 long. The slanted sides run (45, 154), so at its ends
    // tan(half)^2 = (L + 45) / (L - 45) with L = |(45, 154)|, and each round has 15 mm: r = 15 tan(half).
    let why = refused(json!([[60, 0], [15, -154], [-15, -154], [-60, 0]]), four, "21 mm");
    let slant = (45.0 * 45.0 + 154.0 * 154.0_f64).sqrt();
    let limit = 15.0 * ((slant + 45.0) / (slant - 45.0)).sqrt();
    let named: f64 = why.split("smaller than ").nth(1).and_then(|t| t.split(" mm").next()).unwrap().parse().unwrap();
    assert!((named - limit).abs() < 1e-5, "{named}, not {limit}: {why}");

    // One round of the 30 mm side shrinks as the other grows (10 and 10, then 24 and 7.2): the side
    // has room up to r = 22.5, not the 20 it has beside a round of 10, so no limit is named.
    let mut s = new_sketch();
    run(&mut s, "parameters.add", json!({"name": "r", "expression": "10 mm"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    for end in ["l1.start", "l1.end", "l2.end", "l3.end"] {
        run(&mut s, "sketch.constraint.fix", json!({"entity": end}));
    }
    run(&mut s, "sketch.fillet", json!({"points": ["l1.end"], "radius": "r"}));
    run(&mut s, "sketch.fillet", json!({"points": ["l2.end"], "radius": "12 mm - r / 5"}));
    let why = s.execute("parameters.change", &json!({"name": "r", "expression": "24 mm"})).unwrap_err().to_string();
    assert!(why.contains("the values were not changed") && !why.contains("smaller than"), "{why}");
}

/// #41698: the outline is tied to a projected rectangle that the same edit makes shorter, 30 to 20
/// mm, as the radii grow from 3 to 16 mm. There is room up to 10 mm then, and not the 15 mm the
/// outline had room for before the edit, so no limit is named.
#[test]
fn no_radius_limit_is_named_when_the_projected_outline_moves_too() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "r", "expression": "3 mm"}));
    run(&mut s, "parameters.add", json!({"name": "h", "expression": "30 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Source"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": "l1.start"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": 40}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": "h"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
    let refs: Vec<Value> = ["l1", "l2", "l3", "l4"].iter().map(|c| json!({"sketch": "Source", "curve": c})).collect();
    run(&mut s, "sketch.project", json!({"refs": refs}));
    let outline = run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0], [40, 30], [0, 30]], "closed": true}));
    let lines: Vec<String> = curve_ids(&outline);
    let corners: Vec<String> = lines.iter().map(|l| format!("{l}.start")).collect();
    run(&mut s, "sketch.fillet", json!({"points": corners, "radius": "r"}));
    run(&mut s, "sketch.finish", json!({}));
    let alone = s.execute("parameters.change", &json!({"name": "r", "expression": "16 mm"})).unwrap_err().to_string();
    assert!(alone.contains("smaller than 15 mm"), "{alone}");
    run(&mut s, "parameters.change", json!({"name": "h", "expression": "30 mm - (r - 3 mm) * 10 / 13"}));
    let both = s.execute("parameters.change", &json!({"name": "r", "expression": "16 mm"})).unwrap_err().to_string();
    assert!(both.contains("the values were not changed") && !both.contains("smaller than"), "{both}");
}

/// #7912: a dimension can measure a model edge: the edge is projected into the sketch and the
/// dimension measures the distance from the sketch's point to it.
#[test]
fn a_dimension_measures_a_model_edge() {
    let mut s = Session::default();
    // A sheet-metal base flange: a 100 x 50 plate whose front edge runs along y = 0.
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 50]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base", "body_name": "Flange"}));
    // A sketch with a point 25 above the flange's front edge.
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Near"}));
    let point = run(&mut s, "sketch.point", json!({"point": [50, 25]}))["point"].as_str().unwrap().to_string();
    let out = run(&mut s, "sketch.dimension", json!({"entities": [point, {"edge": [50, 0, 0], "body": "Flange"}]}));
    assert!((out["measured"].as_f64().unwrap() - 25.0).abs() < 1e-6, "the distance to the edge: {out}");
    // The edge is projected into the sketch, and the dimension measures that projection.
    let sk = sketch(&s);
    assert_eq!(sk.links.len(), 1, "{:?}", sk.links);
}

/// #7912: a dimension refuses a long list of entities before projecting any of them, so one
/// request cannot make the engine resolve thousands of model edges.
#[test]
fn a_dimension_refuses_a_long_list_of_entities() {
    // The most entities one call may project (the engine's `MAX_PROJECTED_ENTITIES`).
    const MAX_PROJECTED: usize = 1_000;
    let mut s = Session::default();
    // A sheet-metal base flange: a 100 x 50 plate whose front edge runs along y = 0.
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 50]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base", "body_name": "Flange"}));
    // A sketch with a point 25 above the flange's front edge.
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Near"}));
    let point = run(&mut s, "sketch.point", json!({"point": [50, 25]}))["point"].as_str().unwrap().to_string();
    // More entities than a call may project, every one of them a model edge to project.
    let mut entities = vec![json!(point)];
    for _ in 0..MAX_PROJECTED {
        entities.push(json!({"edge": [50, 0, 0], "body": "Flange"}));
    }
    let before = serde_json::to_value(&s.doc).unwrap();
    let error = s.execute("sketch.dimension", &json!({"entities": entities})).unwrap_err();
    assert!(error.to_string().contains("at most"), "{error}");
    // The refused request leaves the design as it was.
    assert_eq!(serde_json::to_value(&s.doc).unwrap(), before);
}

/// #5961: `sketch.move_points` moves several points of a polyline, each to its own target, by id
/// or by `near`, in one undo step; it says where each ended up, refuses a `near` that finds
/// nothing or two points as close, and reports a fixed point that can't move.
#[test]
fn move_points_moves_each_point_to_its_own_target() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0], [20, 0], [30, 0]]}));
    let undo_before = run(&mut s, "document.inspect", json!({}))["undo"].clone();
    let r = run(&mut s, "sketch.move_points", json!({"moves": [{"point": "l1.end", "to": [10, 5]}, {"near": [20.05, 0], "to": [20, -5]}]}));
    let moved = r["moved"].as_array().unwrap();
    assert_eq!(moved.len(), 2, "{r}");
    assert!(moved.iter().all(|m| m["reached"] == true), "{r}");
    assert_eq!(moved[1]["to"], json!([20.0, -5.0]));
    let sk = sketch(&s);
    let at = |id: &str| sk.point(sk.resolve_point(id).unwrap()).unwrap();
    assert!(at("l1.end").dist(cad_values::Vec2::new(10.0, 5.0)) < 1e-9);
    assert!(at("l2.end").dist(cad_values::Vec2::new(20.0, -5.0)) < 1e-9);
    assert!(at("l3.end").dist(cad_values::Vec2::new(30.0, 0.0)) < 1e-9, "the other points stay");
    // One undo step takes both back.
    let undo_after = run(&mut s, "document.inspect", json!({}))["undo"].as_u64().unwrap();
    assert_eq!(undo_after, undo_before.as_u64().unwrap() + 1);
    run(&mut s, "edit.undo", json!({}));
    assert!(pt(&s, "l1.end").dist(cad_values::Vec2::new(10.0, 0.0)) < 1e-9);
    // `near` that finds nothing, or a malformed move, is refused and moves nothing.
    for bad in [
        json!({"moves": [{"near": [100, 100], "to": [0, 0]}]}),
        json!({"moves": [{"near": [10, 0]}]}),
        json!({"moves": []}),
        json!({"moves": [{"point": "l1.end", "to": [1, 1]}], "tolerance": -1}),
    ] {
        let before = sketch(&s);
        assert!(s.execute("sketch.move_points", &bad).is_err(), "{bad}");
        assert_eq!(sketch(&s), before, "{bad}");
    }
    // A fixed point is reported, not silently left where it was.
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["l3.end"]}));
    let r = run(&mut s, "sketch.move_points", json!({"moves": [{"point": "l3.end", "to": [40, 0]}]}));
    assert_eq!(r["moved"][0]["reached"], false, "{r}");
    assert_eq!(r["moved"][0]["at"], json!([30.0, 0.0]), "{r}");
}

/// Two sketch points as close to `near` (two points at one place) can't be told apart: the
/// move is refused.
#[test]
fn move_points_refuses_a_near_that_two_points_answer() {
    let mut s = new_sketch();
    run(&mut s, "sketch.point", json!({"point": [10, 0]}));
    run(&mut s, "sketch.point", json!({"point": [10, 0], "connect": false}));
    let e = s.execute("sketch.move_points", &json!({"moves": [{"near": [10, 0], "to": [12, 0]}]})).unwrap_err().to_string();
    assert!(e.contains("as close"), "{e}");
}

/// A failed Save As renames history twice. The failed command must restore the same
/// Arc graph as the entry that Cancel and Finish use, not only equal document values.
fn failed_save_keeps_temporary_sketch_history(finish: bool) {
    for command in ["file.save", "file.save_as"] {
        for writer_error in ["compression", "write"] {
            let (mut s, id) = sketch_below_a_solid();
            let dir = std::env::temp_dir().join(format!("solidcraft-failed-sketch-save-{}-{command}-{writer_error}-{finish}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            run(&mut s, "file.save_as", json!({"path":dir.join("Borrowed.solidcraft").to_string_lossy()}));
            assert_eq!(s.doc.name, "Borrowed");
            assert!(!s.user_named, "the fixture uses a borrowed file name");
            let entry_document = s.doc.to_json();
            run(&mut s, "sketch.edit", json!({"sketch":id,"restore_marker":null}));
            assert_eq!(s.sketch_entry.as_ref().unwrap().restore_marker, Some(None));
            for y in [20, 30] {
                run(&mut s, "sketch.line", json!({"points":[[0,y],[10,y]]}));
            }
            // Retain an actual redo snapshot with its own historical SketchEntry as well.
            run(&mut s, "edit.undo", json!({}));
            assert_eq!(s.redo.len(), 1);
            let anchored = |s: &Session| {
                let entry = s.sketch_entry.as_ref().unwrap();
                let top = entry.undo_len.checked_sub(1).and_then(|i| s.undo.get(i)).unwrap();
                std::sync::Arc::ptr_eq(&top.doc, entry.undo_top.as_ref().unwrap())
            };
            assert!(anchored(&s), "the entry is genuinely anchored before the failed save");
            let before = s.doc.to_json();
            let history = (s.undo.len(), s.redo.len());
            let path = s.path.clone();
            let dirty = s.is_dirty();
            // An ordinary command failure still restores the pre-call entry and document.
            assert!(s.execute("sketch.line", &json!({"points":[[0,0]]})).is_err());
            assert_eq!(s.doc.to_json(), before);
            assert!(anchored(&s));
            let target = if writer_error == "write" {
                let missing = dir.join("missing-dir");
                assert!(!missing.exists());
                missing.join("Changed.solidcraft")
            } else {
                dir.join("Changed.solidcraft")
            };
            let mut params = json!({"path":target.to_string_lossy()});
            if writer_error == "compression" {
                params["compression"] = json!("invalid");
            }
            let error = s.execute(command, &params).unwrap_err();
            if writer_error == "compression" {
                assert!(error.to_string().contains("compression"), "{error}");
            }
            assert!(!target.exists(), "a refused save writes no target file");
            assert_eq!(s.doc.to_json(), before, "{command}/{writer_error}: failed save keeps the borrowed name and edit");
            assert_eq!((s.undo.len(), s.redo.len()), history);
            assert_eq!(s.path, path);
            assert_eq!(s.is_dirty(), dirty);
            let same_anchor = anchored(&s);
            run(&mut s, "edit.redo", json!({}));
            assert_eq!(s.doc.sketch(id).unwrap().curves.len(), 6);
            if finish {
                run(&mut s, "sketch.finish", json!({}));
                assert_eq!((s.active_sketch, s.doc.marker), (None, None));
                assert_eq!(s.doc.sketch(id).unwrap().curves.len(), 6);
                run(&mut s, "edit.undo", json!({}));
                assert_eq!(
                    s.doc.to_json(),
                    entry_document,
                    "{command}/{writer_error}: one Undo takes back the complete edit (anchor survived: {same_anchor})"
                );
                assert_eq!(s.active_sketch, None);
                run(&mut s, "edit.redo", json!({}));
                assert_eq!(s.doc.sketch(id).unwrap().curves.len(), 6);
            } else {
                let result = s.execute("sketch.cancel", &json!({}));
                assert!(result.is_ok(), "{command}/{writer_error}: Cancel still reaches the edit entry (anchor survived: {same_anchor}): {result:?}");
                assert_eq!(s.doc.to_json(), entry_document);
                run(&mut s, "edit.undo", json!({}));
                assert_eq!(s.active_sketch, Some(id));
                assert_eq!(s.doc.sketch(id).unwrap().curves.len(), 6);
                run(&mut s, "edit.redo", json!({}));
                assert_eq!(s.doc.to_json(), entry_document);
            }
            assert!(same_anchor, "the failed save restores real alias identity, not only equal values");
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

#[test]
fn failed_save_keeps_temporary_sketch_cancel_and_undo_redo() {
    failed_save_keeps_temporary_sketch_history(false);
}

#[test]
fn failed_save_keeps_temporary_sketch_finish_as_one_undo() {
    failed_save_keeps_temporary_sketch_history(true);
}

// ---------------------------------------------------------------------------------------------
// A long line through a batch (#28864)

/// Without `infer`, `sketch.line` adds its segments through a batch of the sketch's ids; with
/// it, one by one as before. On a closed polyline where `infer` finds nothing to add, both make
/// the same reply and the same sketch, with ids taken before the call and a reused point, and
/// the same refusal for an id already taken.
#[test]
fn a_long_line_makes_the_same_sketch_through_a_batch_as_one_by_one() {
    let mut points = vec![json!("l3.end")];
    points.extend((0..400).map(|i| {
        let t = f64::from(i) * 0.015 + 0.003;
        let r = 50.0 + 9.0 * (7.0 * t).det_sin();
        json!([r * t.det_cos(), r * t.det_sin()])
    }));
    let draw = |infer: bool, ids: &[&str]| {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points": [[-100, -100], [-90, -100]], "ids": ["l3"]}));
        let reply = s.execute("sketch.line", &json!({"points": points, "closed": true, "infer": infer, "ids": ids}));
        (reply.map_err(|e| e.to_string()), sketch(&s))
    };
    for ids in [&["l5", "p9"][..], &["l2", "l3"]] {
        let batched = draw(false, ids);
        assert_eq!(batched, draw(true, ids), "{ids:?}");
        assert_eq!(batched.0.is_ok(), ids[1] == "p9", "{:?}", batched.0);
    }
}

/// A polygon's sides or angle, an arc's sweep, a conic's rho or a sketch plane's offset given as no number (a number past
/// 1e9, `true`, a list) is refused naming it, never read as left out. Before, `sides: 1e10` drew a
/// hexagon, `angle: true` turned it to the default 90° and `rho: true` drew the default 0.5 conic.
/// Left out, each still takes its default, and nothing is drawn on a refusal.
#[test]
fn a_sketch_number_given_as_no_number_is_refused_naming_it() {
    let mut s = new_sketch();
    let cases: [(&str, Value, &[&str]); 4] = [
        ("sketch.polygon.inscribed", json!({"center": [0, 0], "radius": 8}), &["sides", "angle"]),
        ("sketch.polygon.circumscribed", json!({"center": [0, 0], "radius": 8}), &["angle"]),
        ("sketch.arc.center_point", json!({"center": [0, 0], "start": [8, 0], "end": [0, 8]}), &["sweep"]),
        ("sketch.conic", json!({"start": [0, 0], "end": [20, 0], "apex": [10, 10], "connect": false}), &["rho"]),
    ];
    let before = sketch(&s).curves.len();
    let mut wrong = Vec::new();
    for (command, p, keys) in &cases {
        for key in *keys {
            for (given, want) in [
                (json!(1e10), format!("`{key}` must be a number between -1e9 and 1e9")),
                (json!(true), format!("`{key}` must be a number")),
                (json!([]), format!("`{key}` must be a number")),
            ] {
                let mut q = p.clone();
                q[*key] = given.clone();
                let want = if *key == "sides" { "sides must be an integer from 3 to 200".to_string() } else { want };
                match s.execute(command, &q) {
                    Ok(_) => wrong.push(format!("{command} {key}={given}: drawn")),
                    Err(e) if !e.to_string().contains(&want) => wrong.push(format!("{command} {key}={given}: {e}")),
                    Err(_) => {}
                }
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{}",
        wrong.join(
            "
"
        )
    );
    assert_eq!(sketch(&s).curves.len(), before);
    // Left out, or null: a hexagon at the default angle, and the default conic.
    let hexagon = curve_ids(&run(&mut s, "sketch.polygon.inscribed", json!({"center": [0, 0], "radius": 8, "sides": null, "angle": null})));
    assert_eq!(hexagon.len(), 6, "{hexagon:?}");
    run(&mut s, "sketch.conic", json!({"start": [0, 30], "end": [20, 30], "apex": [10, 40], "connect": false}));
    // A sketch plane's offset as well: never the plane with no offset.
    for (given, want) in
        [(json!(1e10), "`offset` must be a number between -1e9 and 1e9"), (json!(true), "`offset` must be a number or an expression")]
    {
        let mut s = Session::default();
        let e = s.execute("sketch.create", &json!({"plane": "XY", "offset": given})).map(|_| ()).unwrap_err().to_string();
        assert!(e.contains(want), "{given}: {e}");
        assert!(s.doc.features.is_empty(), "{given}");
    }
    run(&mut Session::default(), "sketch.create", json!({"plane": "XY", "offset": ""}));
}

/// Two triangles (a-b-c, d-e-f) joined by links a-d, b-e, c-f (same geometry as
/// `parameters_tests::linkage_session`). Setting the nine distances to `LINKAGE_FLIPPING` is
/// solvable only by mirroring the top triangle (d-e-f).
const LINKAGE_LAYOUT: [[f64; 2]; 6] = [[0.0, 0.0], [40.0, 0.0], [18.0, 30.0], [8.0, 55.0], [52.0, 48.0], [30.0, 80.0]];
const LINKAGE_PAIRS: [(usize, usize); 9] = [(0, 1), (1, 2), (2, 0), (3, 4), (4, 5), (5, 3), (0, 3), (1, 4), (2, 5)];
const LINKAGE_FLIPPING: [f64; 9] = [
    26.483003374917082,
    90.0253808040292,
    84.67215428223084,
    54.580784880976275,
    68.12871394439186,
    30.98508537669166,
    116.94895853350752,
    103.75535113133466,
    32.83103173640168,
];

fn linkage_flip_sketch(count: usize) -> (Session, Vec<String>) {
    let ids = ["a", "b", "c", "d", "e", "f"];
    let mut s = new_sketch();
    for (id, at) in ids.iter().zip(LINKAGE_LAYOUT) {
        run(&mut s, "sketch.point", json!({"point": at, "id": id}));
    }
    run(&mut s, "sketch.constraint.horizontal_vertical", json!({"points": ["a", "b"], "mode": "horizontal"}));
    let params = LINKAGE_PAIRS
        .iter()
        .take(count)
        .map(|&(i, j)| run(&mut s, "sketch.dimension", json!({"entities": [ids[i], ids[j]]}))["param"].as_str().unwrap().to_string())
        .collect();
    (s, params)
}

/// Whether the active sketch flipped any constraint orientation relative to the baseline `before`,
/// delegated to the sketch solver's own orientation check.
fn sketch_flipped(s: &Session, before: &Sketch) -> bool {
    let cur = sketch(s);
    let mut probe = before.clone();
    for p in &mut probe.points {
        if let Some(i) = cur.resolve_point(&p.id) {
            p.pos = cur.points[i].pos;
        }
    }
    !solidcraft_sketch::flips_from_stored(&probe, before).is_empty()
}

/// `sketch.dimension` refuses a value that flips constraint orientations by default, accepts it
/// cleanly when `allow_flip: true`, and still refuses genuine constraint conflicts.
#[test]
fn sketch_dimension_allow_flip_accepts_orientation_flip_but_refuses_conflicts() {
    // Place 8 of the 9 linkage dimensions and move them to `LINKAGE_FLIPPING[0..8]` (still 1 DOF,
    // top triangle unflipped). Adding the 9th dimension (c-f = LINKAGE_FLIPPING[8]) can only solve
    // by flipping the top triangle (d-e-f).
    let (mut s, params) = linkage_flip_sketch(8);
    let mut prep = serde_json::Map::new();
    for (name, val) in params.iter().zip(&LINKAGE_FLIPPING[..8]) {
        prep.insert(name.clone(), json!(format!("{val} mm")));
    }
    run(&mut s, "parameters.change", json!({"changes": prep}));
    let before = sketch(&s);
    assert!(!sketch_flipped(&s, &before), "top triangle starts unflipped");

    let err = s.execute("sketch.dimension", &json!({"entities": ["c", "f"], "value": LINKAGE_FLIPPING[8]})).unwrap_err().to_string();
    assert!(solidcraft_sketch::flipped_constraints_in_refusal(&err).is_some(), "expected flip refusal, got: {err}");
    assert!(!sketch_flipped(&s, &before), "refused dimension must keep top triangle unflipped");

    // Non-boolean allow_flip is rejected.
    let bad_err =
        s.execute("sketch.dimension", &json!({"entities": ["c", "f"], "value": LINKAGE_FLIPPING[8], "allow_flip": "yes"})).unwrap_err().to_string();
    assert!(bad_err.contains("allow_flip"), "{bad_err}");

    // Opting in accepts the flip: the 9th dimension is added and the top triangle flips cleanly.
    let out = run(&mut s, "sketch.dimension", json!({"entities": ["c", "f"], "value": LINKAGE_FLIPPING[8], "allow_flip": true}));
    assert!((out["measured"].as_f64().unwrap() - LINKAGE_FLIPPING[8]).abs() < 1e-4, "{out}");
    assert!(sketch_flipped(&s, &before), "top triangle should flip when allow_flip: true");

    // A genuine conflict (impossible distance between a and f) is still refused even with allow_flip: true.
    let conflict = s.execute("sketch.dimension", &json!({"entities": ["a", "f"], "value": 5000, "allow_flip": true})).unwrap_err().to_string();
    assert!(solidcraft_sketch::flipped_constraints_in_refusal(&conflict).is_none(), "conflict must not look like a flip: {conflict}");
}

/// `parameters.change` refuses an edit that flips constraint orientations by default, adopts the
/// flipped sketch cleanly with no lingering warning when `allow_flip: true`, and undoes in one step.
#[test]
fn parameters_change_allow_flip_adopts_flipped_sketch_cleanly_and_undoes() {
    // Prepare the first 8 linkage dimensions at `LINKAGE_FLIPPING[0..8]` (top triangle unflipped),
    // place the 9th dimension (c-f) at its current length, then edit that single dimension to
    // `LINKAGE_FLIPPING[8]` which can only solve by flipping the top triangle (d-e-f).
    let (mut s, params) = linkage_flip_sketch(8);
    let mut prep = serde_json::Map::new();
    for (name, val) in params.iter().zip(&LINKAGE_FLIPPING[..8]) {
        prep.insert(name.clone(), json!(format!("{val} mm")));
    }
    run(&mut s, "parameters.change", json!({"changes": prep}));
    let param = run(&mut s, "sketch.dimension", json!({"entities": ["c", "f"]}))["param"].as_str().unwrap().to_string();
    let flip_expr = format!("{} mm", LINKAGE_FLIPPING[8]);
    let before = sketch(&s);
    assert!(!sketch_flipped(&s, &before), "top triangle starts unflipped");

    // Default refuses the flip.
    let err = s.execute("parameters.change", &json!({"name": param, "expression": flip_expr})).unwrap_err().to_string();
    assert!(solidcraft_sketch::flipped_constraints_in_refusal(&err).is_some(), "expected flip refusal, got: {err}");
    assert!(!sketch_flipped(&s, &before));

    // Non-boolean allow_flip is rejected.
    let bad_err = s.execute("parameters.change", &json!({"name": param, "expression": flip_expr, "allow_flip": "yes"})).unwrap_err().to_string();
    assert!(bad_err.contains("allow_flip"), "{bad_err}");

    // Opting in succeeds, adopts the flipped triangle, and leaves no warning on the sketch.
    let undo_before = run(&mut s, "document.inspect", json!({}))["undo"].as_u64().unwrap();
    run(&mut s, "parameters.change", json!({"name": param, "expression": flip_expr, "allow_flip": true}));
    assert!(sketch_flipped(&s, &before), "top triangle should flip when allow_flip: true");
    let sketch_id = s.active_sketch.unwrap();
    let result = s.model.results.iter().find(|r| r.id == sketch_id).unwrap();
    assert!(result.warning.is_none(), "adopted flipped sketch must have no lingering warning: {:?}", result.warning);
    assert!(result.state.sketch(sketch_id).unwrap().report.keeps_orientation());

    // Single undo step reverts both the parameter and the flipped geometry.
    let undo_after = run(&mut s, "document.inspect", json!({}))["undo"].as_u64().unwrap();
    assert_eq!(undo_after, undo_before + 1);
    run(&mut s, "edit.undo", json!({}));
    assert!(!sketch_flipped(&s, &before), "undo must restore unflipped top triangle");

    // Delete form ignores unrelated keys including malformed `allow_flip`.
    run(&mut s, "parameters.add", json!({"name": "spare_flip_test", "expression": "1 mm"}));
    run(&mut s, "parameters.change", json!({"delete": "spare_flip_test", "allow_flip": "yes"}));

    // Driven dimensions ignore `allow_flip` per schema contract.
    run(&mut s, "sketch.dimension", json!({"entities": ["a", "f"], "driven": true, "allow_flip": "yes"}));
}

/// Moving a fixed point placed by an expression across a line's side is refused without
/// `allow_flip` and accepted + cleanly stored with `allow_flip: true`.
#[test]
fn parameters_change_allow_flip_covers_expression_placed_point() {
    let mut s = new_sketch();
    run(&mut s, "parameters.add", json!({"name": "h", "expression": "10 mm"}));
    // Line `base` pivots about the origin with length 20 (1 DOF); `p` is fixed at `[0, h]`.
    // `PointLineDistance(p, base) = 10` locks `base` horizontal (not redundant) with `p` above it.
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0]], "ids": ["base"]}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "base.start", "b": "origin"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["base"], "type": "length", "value": 20}));
    let p = run(&mut s, "sketch.point", json!({"point": ["0", "h"], "fixed": true}))["point"].as_str().unwrap().to_string();
    run(&mut s, "sketch.dimension", json!({"entities": [p, "base"], "type": "distance", "value": 10}));

    // Moving `h` from 10 mm to -10 mm flips `p` to the other side of `base`: refused by default.
    let err = s.execute("parameters.change", &json!({"name": "h", "expression": "-10 mm"})).unwrap_err().to_string();
    assert!(solidcraft_sketch::flipped_constraints_in_refusal(&err).is_some(), "expected flip refusal, got: {err}");
    assert!((pt(&s, &p).y - 10.0).abs() < 1e-6);

    // Adding a second line whose endpoints collapse to the same point at `h = -10 mm` must still
    // be refused even when `allow_flip: true` accepts the orientation flip.
    let mut collapse_session = s.scratch();
    let cs = run(&mut collapse_session, "sketch.point", json!({"point": ["100", "0 * h"], "fixed": true}))["point"].as_str().unwrap().to_string();
    let ce = run(&mut collapse_session, "sketch.point", json!({"point": ["100", "h + 10 mm"], "fixed": true}))["point"].as_str().unwrap().to_string();
    run(&mut collapse_session, "sketch.line", json!({"points": [[100, 0], [100, 20]], "ids": ["collapsing"]}));
    run(&mut collapse_session, "sketch.constraint.coincident", json!({"a": "collapsing.start", "b": cs}));
    run(&mut collapse_session, "sketch.constraint.coincident", json!({"a": "collapsing.end", "b": ce}));
    let collapse_err =
        collapse_session.execute("parameters.change", &json!({"name": "h", "expression": "-10 mm", "allow_flip": true})).unwrap_err().to_string();
    assert!(collapse_err.contains("collapsing"), "expected collapse refusal naming `collapsing`, got: {collapse_err}");

    // With `allow_flip: true` and no collapsing geometry, the flip is accepted and stored cleanly.
    run(&mut s, "parameters.change", json!({"name": "h", "expression": "-10 mm", "allow_flip": true}));
    assert!((pt(&s, &p).y + 10.0).abs() < 1e-6, "p should flip to y=-10, got {:?}", pt(&s, &p));
    let sketch_id = s.active_sketch.unwrap();
    let result = s.model.results.iter().find(|r| r.id == sketch_id).unwrap();
    assert!(result.warning.is_none(), "adopted flipped sketch must have no warning: {:?}", result.warning);
    assert!(result.state.sketch(sketch_id).unwrap().report.keeps_orientation());
}
