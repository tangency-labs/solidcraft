use crate::Session;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::record::Vec2;
use solidcraft_sketch::ConstraintKind;

fn run(s: &mut Session, command: &str, params: Value) -> Value {
    s.execute(command, &params).unwrap_or_else(|error| panic!("{command} {params}: {error}"))
}
fn session() -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    s
}
fn sketch(s: &Session) -> solidcraft_sketch::Sketch {
    s.model.state().sketch(s.active_sketch.unwrap()).unwrap().sketch.clone()
}
fn draw(s: &mut Session, command: &str, params: Value, dimensions: Value) -> Value {
    run(s, "sketch.draw.dimensioned", json!({"command":command,"params":params,"dimensions":dimensions}))
}
fn close(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-6, "{a} != {b}");
}
fn measure(s: &Session, kind: fn(&ConstraintKind) -> bool) -> f64 {
    let sk = sketch(s);
    let c = sk.constraints.iter().find(|c| kind(&c.kind)).unwrap();
    solidcraft_sketch::measure_dimension(&sk, &c.kind).unwrap()
}

#[test]
fn typed_line_angle_survives_quadrants_move_reopen_and_one_undo() {
    let mut s = session();
    run(&mut s, "parameters.add", json!({"name":"heading","expression":"-45 deg","unit":"deg"}));
    let undo = s.undo.len();
    let out = draw(&mut s, "sketch.line", json!({"points":[[0,0],[10,0]],"infer":true}), json!({"length":"10 mm","angle":"heading"}));
    assert_eq!(s.undo.len(), undo + 1);
    assert!(!sketch(&s).constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Horizontal { .. } | ConstraintKind::Vertical { .. })));
    close(measure(&s, |k| matches!(k, ConstraintKind::LineAngle { .. })), -45f64.to_radians());
    for degrees in [135.0_f64, 270.0, -135.0, 0.0, 90.0] {
        let result = run(&mut s, "parameters.change", json!({"name":"heading","expression":format!("{degrees} deg")}));
        assert_eq!(result["errors"], json!([]));
        close(measure(&s, |k| matches!(k, ConstraintKind::LineAngle { .. })), degrees.to_radians());
        close(measure(&s, |k| matches!(k, ConstraintKind::Length { .. })), 10.0);
    }
    let encoded = serde_json::to_value(&*s.doc).unwrap();
    let doc: solidcraft_doc::Document = serde_json::from_value(encoded).unwrap();
    let mut reopened = Session { doc: std::sync::Arc::new(doc), active_sketch: s.active_sketch, ..Session::default() };
    reopened.refresh();
    close(measure(&reopened, |k| matches!(k, ConstraintKind::LineAngle { .. })), 90f64.to_radians());
    let before_move = reopened.doc.clone();
    for rotate_constraints in [false, true] {
        reopened.doc = before_move.clone();
        reopened.refresh();
        let result =
            run(&mut reopened, "sketch.move", json!({"entities":out["curves"],"translate":[4,3],"angle":20,"rotate_constraints":rotate_constraints}));
        assert_eq!(result["sketch"]["solved"], true);
        let expected = if rotate_constraints { 110.0_f64 } else { 90.0 };
        close(measure(&reopened, |k| matches!(k, ConstraintKind::LineAngle { .. })), expected.to_radians());
        close(measure(&reopened, |k| matches!(k, ConstraintKind::Length { .. })), 10.0);
        assert_eq!(reopened.doc.param("heading").unwrap().expr, "90 deg");
        let sk = sketch(&reopened);
        let c = sk.constraints.iter().find(|c| matches!(c.kind, ConstraintKind::LineAngle { .. })).unwrap();
        assert_eq!(reopened.doc.param(c.param.as_deref().unwrap()).unwrap().expr, if rotate_constraints { "(heading) + 20 deg" } else { "heading" });
        run(&mut reopened, "edit.undo", json!({}));
        close(measure(&reopened, |k| matches!(k, ConstraintKind::LineAngle { .. })), 90f64.to_radians());
    }
    let mut atomic = session();
    draw(&mut atomic, "sketch.line", json!({"points":[[0,0],[5,5]]}), json!({"length":10,"angle":45}));
    run(&mut atomic, "edit.undo", json!({}));
    assert!(sketch(&atomic).curves.is_empty());
    assert!(atomic.doc.params.iter().all(|p| !p.model));
}

#[test]
fn signed_arc_sweep_retains_radius_and_logical_endpoint_identity() {
    let mut s = session();
    run(&mut s, "parameters.add", json!({"name":"turn","expression":"-90 deg","unit":"deg"}));
    let out = draw(&mut s, "sketch.arc.center_point", json!({"center":[0,0],"start":[10,0],"end":[0,-10]}), json!({"radius":10,"sweep":"turn"}));
    let id = out["curves"][0].as_str().unwrap().to_string();
    let original = sketch(&s).resolve_point(&format!("{id}.start")).unwrap();
    for degrees in [-90.0_f64, -270.0, 90.0, 270.0, -45.0] {
        let result = run(&mut s, "parameters.change", json!({"name":"turn","expression":format!("{degrees} deg")}));
        assert_eq!(result["errors"], json!([]));
        let sk = sketch(&s);
        assert_eq!(sk.resolve_point(&format!("{id}.start")), Some(original));
        assert_eq!(sk.curves[sk.curve_index(&id).unwrap()].reversed, degrees < 0.0);
        close(measure(&s, |k| matches!(k, ConstraintKind::ArcSweep { .. })), degrees.to_radians());
        close(measure(&s, |k| matches!(k, ConstraintKind::Radius { .. })), 10.0);
    }
}

/// #20719: a 3-Point Arc takes a typed Radius and Sweep as dimensions on the arc it draws; its three
/// points stay as clicked, and it is never dimensioned unless a value is typed.
#[test]
fn a_three_point_arc_takes_a_typed_radius_and_sweep() {
    let mut s = session();
    let params = json!({"start":[0,50],"end":[50,0],"through":[50.0 - 50.0 * 0.5f64.sqrt(), 50.0 - 50.0 * 0.5f64.sqrt()]});
    draw(&mut s, "sketch.arc.three_point", params.clone(), json!({"radius":50,"sweep":"90 deg"}));
    close(measure(&s, |k| matches!(k, ConstraintKind::Radius { .. })), 50.0);
    close(measure(&s, |k| matches!(k, ConstraintKind::ArcSweep { .. })), std::f64::consts::FRAC_PI_2);
    let mut plain = session();
    run(&mut plain, "sketch.arc.three_point", params.clone());
    assert!(sketch(&plain).constraints.is_empty());
    // Asking for the sizes as drawn leaves a typed-only creator as it is drawn.
    let mut asked = session();
    run(&mut asked, "sketch.draw.dimensioned", json!({"command":"sketch.arc.three_point","params":params,"as_drawn":true,"locate":true}));
    assert!(sketch(&asked).constraints.is_empty());
}

/// #33770: a 3-Point Arc drawn clockwise with a typed Radius and Sweep stays where it was drawn, as
/// one drawn counter-clockwise does: its ends on the clicked points and its centre at (50, 50),
/// with the sweep it was typed with, not the arc on the other side of its chord.
#[test]
fn a_clockwise_three_point_arc_keeps_its_points_with_a_typed_sweep() {
    // 50 - 50 / sqrt(2): the arc's midpoint, on the circle about (50, 50) through both ends.
    let k = 14.644660940672622;
    // `=90 deg` is the same sweep marked as a formula.
    for ((start, end), sweep) in [([50.0, 0.0], [0.0, 50.0]), ([0.0, 50.0], [50.0, 0.0])].into_iter().flat_map(|e| [(e, "90 deg"), (e, "=90 deg")]) {
        let params = json!({"start":start,"end":end,"through":[k,k]});
        let mut s = session();
        let out = draw(&mut s, "sketch.arc.three_point", params.clone(), json!({"radius":50,"sweep":sweep}));
        let mut plain = session();
        run(&mut plain, "sketch.arc.three_point", params);
        let id = out["curves"][0].as_str().unwrap().to_string();
        let at = |s: &Session, which: &str| {
            let sk = sketch(s);
            let p = sk.points[sk.resolve_point(&format!("{id}.{which}")).unwrap()].pos;
            [p.x, p.y]
        };
        // the arc as drawn: its points where the plain 3-Point Arc puts them, centre (50, 50)
        assert!((at(&s, "center")[0] - 50.0).abs() < 1e-6 && (at(&s, "center")[1] - 50.0).abs() < 1e-6, "{start:?}: centre {:?}", at(&s, "center"));
        for which in ["start", "end", "center"] {
            let (got, want) = (at(&s, which), at(&plain, which));
            assert!((got[0] - want[0]).abs() < 1e-6 && (got[1] - want[1]).abs() < 1e-6, "{start:?} -> {end:?}: {which} {got:?}, drawn at {want:?}");
        }
        close(measure(&s, |k| matches!(k, ConstraintKind::ArcSweep { .. })).abs(), std::f64::consts::FRAC_PI_2);
        close(measure(&s, |k| matches!(k, ConstraintKind::Radius { .. })), 50.0);
    }
    // A sweep typed as `name = expression` on the clockwise arc defines `name` as typed, and the arc
    // stays; changing `name` changes the sweep and keeps the arc on its side of the chord.
    let mut s = session();
    let out =
        draw(&mut s, "sketch.arc.three_point", json!({"start":[50,0],"end":[0,50],"through":[k,k]}), json!({"radius":50,"sweep":"open = 90 deg"}));
    assert_eq!(out["defined"], json!(["open"]), "{out}");
    let id = out["curves"][0].as_str().unwrap().to_string();
    let centre = |s: &Session| {
        let sk = sketch(s);
        let p = sk.points[sk.resolve_point(&format!("{id}.center")).unwrap()].pos;
        [p.x, p.y]
    };
    assert!((centre(&s)[0] - 50.0).abs() < 1e-6 && (centre(&s)[1] - 50.0).abs() < 1e-6, "{:?}", centre(&s));
    let listed = run(&mut s, "parameters.list", json!({}));
    assert!(listed.to_string().contains("90 deg"), "{listed}");
    run(&mut s, "parameters.change", json!({"name":"open","expression":"60 deg"}));
    close(measure(&s, |k| matches!(k, ConstraintKind::ArcSweep { .. })).abs(), 60f64.to_radians());
    // A sweep text the sign would take past the longest expression is refused, not replaced by
    // the drawn sweep.
    let long = format!("({}60 deg)", " ".repeat(4086));
    let mut s = session();
    let refused = s.execute(
        "sketch.draw.dimensioned",
        &json!({"command":"sketch.arc.three_point","params":{"start":[50,0],"end":[0,50],"through":[k,k]},"dimensions":{"radius":50,"sweep":long}}),
    );
    assert!(refused.is_err(), "{refused:?}");
}

/// #20719: the quarter circle round the corner of an L, drawn through its outer point, is R 50 over
/// 90 deg with its centre on the corner, and a Coincident constraint keeps the centre there.
#[test]
fn a_three_point_arc_round_the_corner_of_an_l_keeps_its_centre_on_the_corner() {
    let mut s = session();
    run(&mut s, "sketch.line", json!({"points":[[0,0],[0,50]]}));
    run(&mut s, "sketch.line", json!({"points":[[0,0],[50,0]]}));
    let k = 50.0 * 0.5f64.sqrt();
    let out = run(&mut s, "sketch.arc.three_point", json!({"start":[0,50],"end":[50,0],"through":[k,k]}));
    let arc = out["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.coincident", json!({"a": format!("{arc}.center"), "b": "origin", "if_redundant": "refuse"}));
    let sk = sketch(&s);
    let i = sk.curves.iter().position(|c| c.id == arc).unwrap();
    assert!(sk.center(i).unwrap().len() < 1e-6);
    close(sk.radius(i).unwrap(), 50.0);
}

/// #6645: a clicked end with `clockwise` sweeps from the start the other way round, keeps the
/// start's radius and its `.start`/`.end` names, with and without a typed radius.
#[test]
fn a_clockwise_centre_arc_runs_from_its_start_to_its_end_the_other_way_round() {
    for dimensions in [None, Some(json!({"radius": 10}))] {
        let mut s = session();
        // The end is off the radius, as a cursor is: it is pulled onto the start's circle.
        let params = json!({"center":[0,0],"start":[10,0],"end":[0,4],"clockwise":true,"id":"a1","connect":false});
        match &dimensions {
            Some(d) => draw(&mut s, "sketch.arc.center_point", params, d.clone()),
            None => run(&mut s, "sketch.arc.center_point", params),
        };
        let sk = sketch(&s);
        let arc = &sk.curves[sk.curve_index("a1").unwrap()];
        assert!(arc.reversed, "{dimensions:?}");
        let at = |r: &str| sk.points[sk.resolve_point(r).unwrap()].pos;
        let (start, end) = (at("a1.start"), at("a1.end"));
        close(start.x, 10.0);
        close(start.y, 0.0);
        close(end.x, 0.0);
        close(end.y, 10.0);
        // Clockwise from 0° to 90° is 270° of arc through the bottom (-90°), not the top.
        let solidcraft_sketch::CurveKind::Arc { c, a, b } = arc.kind else { panic!("not an arc") };
        let (c, a, b) = (sk.points[c].pos, sk.points[a].pos, sk.points[b].pos);
        close(((b - c).angle() - (a - c).angle()).rem_euclid(std::f64::consts::TAU).to_degrees(), 270.0);
        if dimensions.is_some() {
            close(measure(&s, |k| matches!(k, ConstraintKind::Radius { .. })), 10.0);
        }
    }
    // Without the flag the same clicks keep the counter-clockwise quarter.
    let mut s = session();
    run(&mut s, "sketch.arc.center_point", json!({"center":[0,0],"start":[10,0],"end":[0,4],"id":"a1"}));
    assert!(!sketch(&s).curves[sketch(&s).curve_index("a1").unwrap()].reversed);
}

/// #38824: `end` only sets the direction of a centre arc's end. The reply says where the arc ends,
/// and warns when that is not the point given; a next curve from the arc's own end closes the outline.
#[test]
fn a_centre_arc_says_where_it_ends_when_that_is_not_the_end_given() {
    let ends_at = |r: &Value, x: f64, y: f64| {
        close(r["end"][0].as_f64().unwrap(), x);
        close(r["end"][1].as_f64().unwrap(), y);
    };
    let half = 10.0 * std::f64::consts::FRAC_1_SQRT_2;
    for clockwise in [false, true] {
        let mut s = session();
        let r = run(&mut s, "sketch.arc.center_point", json!({"center":[0,0],"start":[10,0],"end":[7.07,7.07],"clockwise":clockwise,"id":"a1"}));
        ends_at(&r, half, half);
        let warning = r["warnings"][0].as_str().unwrap();
        assert!(warning.contains("[7.071068, 7.071068]") && warning.contains("[7.07, 7.07]") && warning.contains("\"a1.end\""), "{warning}");
        run(&mut s, "sketch.line", json!({"points":["a1.end",[0,0],[10,0]]}));
        assert_eq!(solidcraft_sketch::find_profiles(&sketch(&s)).len(), 1, "clockwise {clockwise}");
    }
    let mut s = session();
    // An end on the arc's radius, one given to six decimals, and a sweep have nothing to warn of.
    for (extra, x, y) in [(json!({"end":[0,10]}), 0.0, 10.0), (json!({"end":[7.071068,7.071068]}), half, half), (json!({"sweep":90}), 0.0, 10.0)] {
        let mut p = json!({"center":[0,0],"start":[10,0],"connect":false});
        for (k, v) in extra.as_object().unwrap() {
            p[k] = v.clone();
        }
        let r = run(&mut s, "sketch.arc.center_point", p);
        ends_at(&r, x, y);
        assert!(r.get("warnings").is_none(), "{r}");
    }
    // An end beside a sweep that agrees in direction only, at 4 of the radius 10.
    let r = run(&mut s, "sketch.arc.center_point", json!({"center":[0,0],"start":[10,0],"end":[0,4],"sweep":90,"connect":false}));
    ends_at(&r, 0.0, 10.0);
    assert!(r["warnings"][0].as_str().unwrap().contains("6.000000 mm"), "{r}");
    // A radius placed with the arc moves its end: the reply tells where it ends now, and warns only
    // when that is not the end given.
    for end in [[0, 10], [0, 20]] {
        let mut s = session();
        let r = draw(&mut s, "sketch.arc.center_point", json!({"center":[0,0],"start":[10,0],"end":end}), json!({"radius":20}));
        let arc = r["curves"][0].as_str().unwrap();
        let drawn = sketch(&s);
        let at = drawn.point(drawn.resolve_point(&format!("{arc}.end")).unwrap()).unwrap();
        ends_at(&r, at.x, at.y);
        close(at.dist(drawn.point(drawn.resolve_point(&format!("{arc}.center")).unwrap()).unwrap()), 20.0);
        let given = cad_values::Vec2::new(end[0].into(), end[1].into());
        assert_eq!(r.get("warnings").is_some(), at.dist(given) > 1e-6, "{r}");
    }
    // A point of the sketch given as the end is the arc's own end.
    let point = run(&mut s, "sketch.point", json!({"point":[0,12]}))["point"].clone();
    let r = run(&mut s, "sketch.arc.center_point", json!({"center":[0,0],"start":[12,0],"end":point}));
    assert!(r.get("end").is_none() && r.get("warnings").is_none(), "{r}");
}

#[test]
fn slots_and_polygon_keep_permanent_typed_dimensions() {
    for command in ["sketch.slot.center_to_center", "sketch.slot.overall", "sketch.slot.center_point"] {
        let mut s = session();
        let out = draw(
            &mut s,
            command,
            json!({"p0":[2,3],"p1":[22,3],"center":[12,3],"end":[22,3],"width":4,"connect":false}),
            json!({"length":20,"width":4}),
        );
        let length = out["dimensions"]["length"]["param"].as_str().unwrap();
        let result = run(&mut s, "parameters.change", json!({"name":length,"expression":30}));
        assert_eq!(result["errors"], json!([]));
        close(measure(&s, |k| matches!(k, ConstraintKind::Length { .. } | ConstraintKind::SlotOverallLength { .. })), 30.0);
        let width = out["dimensions"]["width"]["param"].as_str().unwrap();
        let result = run(&mut s, "parameters.change", json!({"name":width,"expression":6}));
        assert_eq!(result["errors"], json!([]));
        close(measure(&s, |k| matches!(k, ConstraintKind::Diameter { .. })), 6.0);
        close(measure(&s, |k| matches!(k, ConstraintKind::Length { .. } | ConstraintKind::SlotOverallLength { .. })), 30.0);
    }
    for command in ["sketch.polygon.inscribed", "sketch.polygon.circumscribed"] {
        let mut s = session();
        let out = draw(&mut s, command, json!({"center":[4,5],"radius":10,"sides":6,"connect":false}), json!({"radius":10}));
        let support = out["support_circle"].as_str().unwrap();
        assert!(sketch(&s).curves[sketch(&s).curve_index(support).unwrap()].construction);
        let radius = out["dimensions"]["radius"]["param"].as_str().unwrap();
        let result = run(&mut s, "parameters.change", json!({"name":radius,"expression":15}));
        assert_eq!(result["errors"], json!([]));
        close(measure(&s, |k| matches!(k, ConstraintKind::Radius { .. })), 15.0);
    }
    // A polygon drawn by a side takes that side's length in place of its radius (#11271), and
    // every side follows it.
    let mut s = session();
    let undo = s.undo.len();
    let out = draw(&mut s, "sketch.polygon.edge", json!({"p0":[0,0],"p1":[10,0],"sides":5,"connect":false}), json!({"length":"12 mm"}));
    assert_eq!(s.undo.len(), undo + 1);
    let length = out["dimensions"]["length"]["param"].as_str().unwrap();
    let result = run(&mut s, "parameters.change", json!({"name":length,"expression":20}));
    assert_eq!(result["errors"], json!([]));
    let sk = sketch(&s);
    let sides: Vec<f64> = sk
        .curves
        .iter()
        .filter(|c| !c.construction)
        .filter_map(|c| match c.kind {
            solidcraft_sketch::CurveKind::Line { a, b } => Some(sk.points[a].pos.dist(sk.points[b].pos)),
            _ => None,
        })
        .collect();
    assert_eq!(sides.len(), 5);
    sides.iter().for_each(|l| close(*l, 20.0));
    // As drawn, a typed length leaves out the radius; both given are refused.
    let mut s = session();
    let out = run(
        &mut s,
        "sketch.draw.dimensioned",
        json!({"command":"sketch.polygon.edge","params":{"p0":[0,0],"p1":[10,0],"sides":5},"dimensions":{"length":10},"as_drawn":true}),
    );
    assert!(out["dimensions"].get("radius").is_none(), "{out}");
    let error = s
        .execute(
            "sketch.draw.dimensioned",
            &json!({"command":"sketch.polygon.edge","params":{"p0":[0,0],"p1":[10,0]},"dimensions":{"length":10,"radius":9}}),
        )
        .expect_err("both sizes")
        .to_string();
    assert!(error.contains("choose radius or length, not both"), "{error}");
}

#[test]
fn arc_slot_dimensions_survive_parameter_edits_and_reopening() {
    let mut s = session();
    let out = draw(
        &mut s,
        "sketch.slot.arc_center",
        json!({"center":[0,0],"start":[20,0],"end":[0,20],"width":6}),
        json!({"radius":20,"sweep":90,"width":6}),
    );
    for (role, value) in [("radius", 25), ("sweep", 120), ("width", 8)] {
        let name = out["dimensions"][role]["param"].as_str().unwrap();
        let result = run(&mut s, "parameters.change", json!({"name":name,"expression":value}));
        assert_eq!(result["errors"], json!([]), "{role}: {result}");
    }
    let doc = serde_json::from_value(serde_json::to_value(s.design()).unwrap()).unwrap();
    let mut reopened = Session::new(doc);
    reopened.active_sketch = s.active_sketch;
    close(measure(&reopened, |k| matches!(k, ConstraintKind::Radius { .. })), 25.0);
    close(measure(&reopened, |k| matches!(k, ConstraintKind::ArcSweep { .. })), 120f64.to_radians());
    close(measure(&reopened, |k| matches!(k, ConstraintKind::Diameter { .. })), 8.0);
}

/// Where point `id` of the active sketch is.
fn point_at(s: &Session, id: &Value) -> solidcraft_kernel::api::record::Vec2 {
    let sk = sketch(s);
    sk.point(sk.resolve_point(id.as_str().unwrap()).unwrap()).unwrap()
}

/// The solve of the active sketch: no conflict, nothing redundant.
fn clean_solve(s: &Session) -> solidcraft_sketch::SolveReport {
    let mut sk = sketch(s);
    let rep = solidcraft_sketch::solve(&mut sk);
    assert!(rep.ok() && rep.redundant.is_empty(), "{rep:?} {:?}", sk.constraints);
    rep
}

/// The arc slot `out`'s middle is on its centre arc (radius `r`, sweep `sweep`), halfway along it.
fn halfway(s: &Session, out: &Value, r: f64, sweep: f64) {
    let sk = sketch(s);
    let centre = sk.curve_index(out["centre_arc"].as_str().unwrap()).unwrap();
    let solidcraft_sketch::CurveKind::Arc { c, a, b } = sk.curves[centre].kind else { panic!("an arc") };
    let (o, a, b) = (sk.point(c).unwrap(), sk.point(a).unwrap(), sk.point(b).unwrap());
    let m = point_at(s, &out["middle"]);
    close(o.dist(a), r);
    close(o.dist(m), r);
    // Equal turns from each end, the two together the whole sweep.
    let turn = |p: solidcraft_kernel::api::record::Vec2, q: solidcraft_kernel::api::record::Vec2| {
        ((q - o).angle() - (p - o).angle()).rem_euclid(std::f64::consts::TAU)
    };
    close(turn(a, b), sweep);
    close(turn(a, m), sweep / 2.0);
    close(turn(m, b), sweep / 2.0);
}

/// The radius of a slot's arcs with the usual lead-ins, over half its width. A square corner's
/// curvature-continuous fillet of radius 1 has the curvature 1.178331274932518 in its middle, which
/// lies 1 - 1/√2 from either side: the arc goes on with it from there.
fn arc_with_lead_ins() -> (f64, f64) {
    use std::f64::consts::FRAC_1_SQRT_2;
    let bend = 1.178_331_274_932_518;
    // How far the arc's centre is from the side, over the fillet's radius.
    let side = 1.0 - FRAC_1_SQRT_2 + FRAC_1_SQRT_2 / bend;
    (1.0 / (bend * side), side)
}

/// The slot `out` draws has curvature-continuous ends: its arcs, whose centres are `centres` (the one
/// at the `p1` end first), are of the radius that the lead-ins beside them leave of half its `width`;
/// each lead-in runs from a side into an arc; and its sides are `width` apart.
fn has_curvature_ends(s: &Session, out: &Value, centres: [Vec2; 2], width: f64) {
    use solidcraft_sketch::CurveKind;
    let sk = sketch(s);
    let curves: Vec<usize> = out["curves"].as_array().unwrap().iter().map(|c| sk.curve_index(c.as_str().unwrap()).unwrap()).collect();
    assert_eq!(curves.len(), 8, "{out}");
    let leads: Vec<usize> = out["lead_ins"].as_array().unwrap().iter().map(|c| sk.curve_index(c.as_str().unwrap()).unwrap()).collect();
    assert_eq!(leads, curves[4..], "{out}");
    let ends = |c: usize| sk.curves[c].kind.ends().unwrap();
    for (k, (arc, centre)) in [curves[1], curves[3]].into_iter().zip(centres).enumerate() {
        assert!(sk.center(arc).unwrap().dist(centre) < 1e-6, "{:?} != {centre:?}", sk.center(arc));
        close(sk.radius(arc).unwrap(), 0.5 * width * arc_with_lead_ins().0);
        for (lead, on) in leads[2 * k..2 * k + 2].iter().zip([ends(arc).0, ends(arc).1]) {
            assert!(sk.curves[*lead].kind.circle_lead_in().is_some());
            let (start, end) = ends(*lead);
            assert_eq!(end, on, "it runs into the arc");
            assert!([curves[0], curves[2]].iter().any(|side| [ends(*side).0, ends(*side).1].contains(&start)), "it leaves a side");
        }
    }
    let CurveKind::Line { a, b } = sk.curves[curves[0]].kind else { panic!("a side") };
    let (a, along) = (sk.point(a).unwrap(), (sk.point(b).unwrap() - sk.point(a).unwrap()).normalized().unwrap());
    for q in [ends(curves[2]).0, ends(curves[2]).1] {
        close(along.cross(sk.point(q).unwrap() - a).abs(), width);
    }
}

/// With `continuity` g2 a straight slot's arcs have a lead-in on both sides. Each command keeps the
/// meaning of its points, the typed sizes are still the slot's own, and it follows them; what it cuts
/// out has the area worked out from the lead-in's curve.
#[test]
fn a_slots_curvature_ends_lead_into_its_arcs() {
    for command in ["sketch.slot.center_to_center", "sketch.slot.overall", "sketch.slot.center_point"] {
        let mut s = session();
        let undo = s.undo.len();
        let out = draw(
            &mut s,
            command,
            json!({"p0":[2,3],"p1":[22,3],"center":[12,3],"end":[22,3],"width":4,"continuity":"g2","connect":false}),
            json!({"length":20,"width":4}),
        );
        assert_eq!(s.undo.len(), undo + 1);
        assert_eq!(clean_solve(&s).dof, 3, "{command}: as free as a slot with plain ends");
        // The points are the arcs' centres, or the ends of the whole slot, an arc's radius from them.
        let inset = |width: f64| if command == "sketch.slot.overall" { 0.5 * width * arc_with_lead_ins().0 } else { 0.0 };
        has_curvature_ends(&s, &out, [Vec2::new(22.0 - inset(4.0), 3.0), Vec2::new(2.0 + inset(4.0), 3.0)], 4.0);
        for (role, value) in [("length", 30), ("width", 6)] {
            let name = out["dimensions"][role]["param"].as_str().unwrap();
            assert_eq!(run(&mut s, "parameters.change", json!({"name":name,"expression":value}))["errors"], json!([]));
        }
        let sk = sketch(&s);
        let centre = |k: usize| sk.center(sk.curve_index(out["curves"][k].as_str().unwrap()).unwrap()).unwrap();
        let (c1, c0) = (centre(1), centre(3));
        close(c1.dist(c0), 30.0 - 2.0 * inset(6.0));
        has_curvature_ends(&s, &out, [c1, c0], 6.0);
        assert!(point_at(&s, &out["middle"]).dist((c0 + c1) * 0.5) < 1e-6, "{command}");

        // A square corner's fillet of radius 1 with that lead-in leaves out 0.2331817999499131 of the
        // corner, half of it on either side of its middle.
        let (radius, side) = arc_with_lead_ins();
        let back = 1.91 / side - 1.0;
        let quarter = 1.0 + back - 0.5 * 0.233_181_799_949_913_1 / (side * side) - (0.5 - std::f64::consts::PI / 8.0 * radius * radius);
        let area = 9.0 * (4.0 * quarter + 2.0 * (c1.dist(c0) / 3.0 - 2.0 * back));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 10}));
        let world = s.world_state().unwrap();
        let body = &world.bodies.last().unwrap().body;
        let volume = solidcraft_kernel::measure(body).unwrap().volume;
        assert!((volume - 10.0 * area).abs() < 1e-3, "{command}: {volume} != {}", 10.0 * area);
        // Two flat faces, two sides, and at each end the arc between its lead-ins.
        assert_eq!(body.face_count(), 2 + 2 + 2 * 3, "{command}");
        let saved = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
        assert_eq!(saved.to_json(), s.doc.to_json());
    }
}

/// A slot drawn at a place where the lead-ins have no room gets the size typed with it. One too short
/// says how long its arcs have to be apart and which lead-in fits, and that one does; one too short
/// for any lead-in says so.
#[test]
fn a_short_slot_takes_the_lead_in_its_refusal_names() {
    let mut s = session();
    let out = draw(
        &mut s,
        "sketch.slot.center_to_center",
        json!({"p0":[0,0],"p1":[5,0],"width":30,"continuity":"g2","connect":false}),
        json!({"length":40,"width":10}),
    );
    has_curvature_ends(&s, &out, [Vec2::new(40.0, 0.0), Vec2::new(0.0, 0.0)], 10.0);

    let params = |lead_in: Value| json!({"p0":[0,0],"p1":[8,0],"width":10,"continuity":"G2","lead_in":lead_in,"connect":false});
    let mut s = session();
    let before = s.doc.to_json();
    let mut refused = |params: Value| {
        let error = s.execute("sketch.slot.center_to_center", &params).unwrap_err().to_string();
        assert_eq!(s.doc.to_json(), before);
        error
    };
    // The lead-ins start 1.138896 half widths behind the arcs' centres, on both sides.
    let error = refused(params(json!(null)));
    assert!(error.contains("8 mm apart and have to be more than 11.38") && error.contains("`lead_in` "), "{error}");
    let fits = error.split("`lead_in` ").nth(1).and_then(|rest| rest.split(' ').next()).unwrap().to_string();
    // It is the longest that does, to two places: they start 0.533 behind at 0.5 and 1.139 at 1, and
    // there is room for 0.8.
    let longest: f64 = fits.parse().unwrap();
    assert!(longest > 0.5 && longest < 1.0, "{longest}");
    refused(params(json!(longest + 0.01)));
    let error = refused(json!({"p0":[0,0],"p1":[1,0],"width":10,"continuity":"g2"}));
    assert!(error.contains("`continuity` g1") && !error.contains("`lead_in`"), "{error}");
    for (params, says) in [
        (params(json!(7)), "0.2"),
        (json!({"p0":[0,0],"p1":[40,0],"width":10,"lead_in":0.5}), "`continuity` g2"),
        (json!({"p0":[0,0],"p1":[40,0],"width":10,"continuity":"g3"}), "`continuity` must be g1"),
    ] {
        let error = refused(params);
        assert!(error.contains(says), "{error}");
    }
    let out = run(&mut s, "sketch.slot.center_to_center", params(json!(fits)));
    assert_eq!(clean_solve(&s).dof, 5, "{out}");
}

/// A point typed as text takes part in that as one given in numbers does. One that follows a
/// parameter stays where that puts it, and the other one moves.
#[test]
fn a_short_slot_with_typed_points_gets_its_typed_size() {
    for (command, [from, to], centres) in [
        ("sketch.slot.center_to_center", [json!(["0 mm", 0]), json!([5, 0])], [40.0, 0.0]),
        ("sketch.slot.center_to_center", [json!([0, 0]), json!(["at", 0])], [5.0, -35.0]),
        ("sketch.slot.center_point", [json!(["0 mm", "0 mm"]), json!([5, 0])], [20.0, -20.0]),
    ] {
        let mut s = session();
        run(&mut s, "parameters.add", json!({"name": "at", "expression": "5 mm"}));
        let params = json!({"p0": from, "p1": to, "center": from, "end": to, "width": 30, "continuity": "g2", "connect": false});
        let out = draw(&mut s, command, params, json!({"length": 40, "width": 10}));
        has_curvature_ends(&s, &out, centres.map(|x| Vec2::new(x, 0.0)), 10.0);
    }
}

/// An Overall Slot stays between its outer ends, so another lead-in gives its arcs other centres: the
/// one its refusal names is worked out with those, and is the longest it takes, drawn or changed.
#[test]
fn a_short_overall_slot_takes_the_lead_in_its_refusal_names() {
    let slot = |lead_in: Value| json!({"p0":[0,0],"p1":[13,0],"width":10,"continuity":"g2","lead_in":lead_in,"connect":false});
    let named = |error: String| -> f64 { error.split("`lead_in` ").nth(1).and_then(|rest| rest.split(' ').next()).unwrap().parse().unwrap() };
    let mut s = session();
    let fits = named(s.execute("sketch.slot.overall", &slot(json!(1))).unwrap_err().to_string());
    // Half the length over half the width, 1.3, is for the arc's radius and how far behind its centre
    // the lead-in starts: 0.997 + 0.209 at 0.2, 0.99 + 0.31 at 0.3.
    assert!(fits > 0.2 && fits < 0.32, "{fits}");
    assert_eq!(named(s.execute("sketch.slot.overall", &slot(json!(fits + 0.01))).unwrap_err().to_string()), fits);
    run(&mut s, "sketch.slot.overall", slot(json!(fits)));
    assert!(clean_solve(&s).ok());

    let mut s = session();
    let out = run(&mut s, "sketch.slot.overall", json!({"p0":[0,0],"p1":[13,0],"width":10,"connect":false}));
    let change = |lead_in: f64| json!({"curves": [out["curves"][0]], "continuity": "g2", "lead_in": lead_in});
    for lead_in in [1.0, fits + 0.01] {
        assert_eq!(named(s.execute("sketch.slot.edit", &change(lead_in)).unwrap_err().to_string()), fits, "{lead_in}");
    }
    run(&mut s, "sketch.slot.edit", change(fits));
    assert!(clean_solve(&s).ok());
}

/// The lead-in a slot's refusal names has the room that is needed over the length a side has to keep: a
/// slot whose lead-ins of 0.8 would leave its sides less than that is told a shorter one, which it takes.
#[test]
fn the_lead_in_a_slots_refusal_names_leaves_its_sides_a_length() {
    let mut s = session();
    let lead_in = cad_geom::circle_lead_in::CircleLeadIn::new(cad_geom::lead_in::reach_of(0.8)).unwrap();
    let apart = 10.0 * lead_in.back() + 0.5 * solidcraft_sketch::ENDPOINT_JOIN_TOL;
    let slot = |lead_in: Value| json!({"p0":[0,0],"p1":[apart,0],"width":10,"continuity":"g2","lead_in":lead_in,"connect":false});
    let error = s.execute("sketch.slot.center_to_center", &slot(json!(1))).unwrap_err().to_string();
    let fits = error.split("`lead_in` ").nth(1).and_then(|rest| rest.split([' ', ')']).next()).unwrap().to_string();
    assert_eq!(fits, "0.79");
    run(&mut s, "sketch.slot.center_to_center", slot(json!(fits)));
}

/// The preview of a slot is what its command draws: none at a width no slot has, and none where the
/// arcs alone are longer than the whole slot.
#[test]
fn a_slots_curvature_ends_are_previewed_at_widths_a_slot_has() {
    let ends = [Vec2::ZERO, Vec2::new(40.0, 0.0)];
    let preview = |overall: bool, width: f64| crate::cmd::curvature_slot_outline(ends, overall, width, 1.0);
    for overall in [false, true] {
        assert!(preview(overall, 10.0).is_some());
        for width in [0.0, -10.0, 1e-10, f64::NAN, f64::INFINITY, 60.0, 1e9] {
            assert!(preview(overall, width).is_none(), "{overall} {width}");
        }
    }
}

/// Every slot makes its middle point, held in the middle when the slot changes, and the
/// middle takes no freedom away nor adds any (#7908).
#[test]
fn every_slot_keeps_a_middle_point_in_the_middle() {
    for command in ["sketch.slot.center_to_center", "sketch.slot.overall", "sketch.slot.center_point"] {
        let mut s = session();
        let out = draw(
            &mut s,
            command,
            json!({"p0":[2,3],"p1":[22,3],"center":[12,3],"end":[22,3],"width":4,"connect":false}),
            json!({"length":20,"width":4}),
        );
        let middle = &out["middle"];
        assert!(middle.is_string(), "{command}: {out}");
        let sk = sketch(&s);
        let axis = sk.curve_index(out["centre_line"].as_str().unwrap()).unwrap();
        assert!(sk.curves[axis].construction, "{command}");
        let solidcraft_sketch::CurveKind::Line { a, b } = sk.curves[axis].kind else { panic!("{command}: a line") };
        assert!(sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Midpoint { l, .. } if l == axis)), "{command}");
        // Length and width set: only the slot's place and turn are free.
        assert_eq!(clean_solve(&s).dof, 3, "{command}");
        let length = out["dimensions"]["length"]["param"].as_str().unwrap();
        assert_eq!(run(&mut s, "parameters.change", json!({"name":length,"expression":40}))["errors"], json!([]));
        let sk = sketch(&s);
        let (pa, pb) = (sk.point(a).unwrap(), sk.point(b).unwrap());
        let m = point_at(&s, middle);
        assert!(m.dist((pa + pb) * 0.5) < 1e-6, "{command}: {m:?} between {pa:?} and {pb:?}");
        assert!(pa.dist(pb) > 20.0, "{command}: the slot grew");
        // Pinning the middle and the turn leaves the slot fully defined.
        run(&mut s, "sketch.constraint.fix", json!({"entity":middle,"fixed":true}));
        run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line":out["centre_line"]}));
        assert_eq!(clean_solve(&s).dof, 0, "{command}");
    }

    // Arc slots: the middle is halfway along the centre arc.
    let mut s = session();
    let out = draw(
        &mut s,
        "sketch.slot.arc_center",
        json!({"center":[0,0],"start":[20,0],"end":[0,20],"width":6}),
        json!({"radius":20,"sweep":90,"width":6}),
    );
    close(point_at(&s, &out["middle"]).dist(Vec2::from_angle(45f64.to_radians()) * 20.0), 0.0);
    halfway(&s, &out, 20.0, 90f64.to_radians());
    // The centre and the start angle are free.
    assert_eq!(clean_solve(&s).dof, 3);
    for (role, value) in [("radius", 25), ("sweep", 120)] {
        let name = out["dimensions"][role]["param"].as_str().unwrap();
        assert_eq!(run(&mut s, "parameters.change", json!({"name":name,"expression":value}))["errors"], json!([]));
    }
    halfway(&s, &out, 25.0, 120f64.to_radians());
    assert_eq!(clean_solve(&s).dof, 3);

    let mut s = session();
    let out = run(&mut s, "sketch.slot.arc_three_point", json!({"start":[0,0],"through":[10,5],"end":[20,0],"width":3}));
    let m = point_at(&s, &out["middle"]);
    close(m.x, 10.0);
    let sk = sketch(&s);
    let centre = sk.curve_index(out["centre_arc"].as_str().unwrap()).unwrap();
    assert!(m.y > sk.center(centre).unwrap().y, "on the drawn side of the arc: {m:?}");
    let solidcraft_sketch::CurveKind::Arc { c, a, b } = sk.curves[centre].kind else { panic!("an arc") };
    let (o, a, b) = (sk.point(c).unwrap(), sk.point(a).unwrap(), sk.point(b).unwrap());
    halfway(&s, &out, o.dist(a), ((b - o).angle() - (a - o).angle()).rem_euclid(std::f64::consts::TAU));
    // The centre, radius, start and sweep of the centre arc, and the width.
    assert_eq!(clean_solve(&s).dof, 6);
    // A radius takes one of them away whatever it is: the middle never takes another.
    let d = run(&mut s, "sketch.dimension", json!({"entities":[out["centre_arc"]],"type":"radius","value":22}));
    for radius in [22, 8, 12, 40] {
        assert_eq!(run(&mut s, "parameters.change", json!({"name":d["param"],"expression":radius}))["errors"], json!([]));
        assert_eq!(clean_solve(&s).dof, 5, "radius {radius}");
        let sk = sketch(&s);
        let centre = sk.curve_index(out["centre_arc"].as_str().unwrap()).unwrap();
        let solidcraft_sketch::CurveKind::Arc { c, a, b } = sk.curves[centre].kind else { panic!("an arc") };
        let (o, a, b) = (sk.point(c).unwrap(), sk.point(a).unwrap(), sk.point(b).unwrap());
        halfway(&s, &out, f64::from(radius), ((b - o).angle() - (a - o).angle()).rem_euclid(std::f64::consts::TAU));
    }
}

#[test]
fn invalid_dimensioned_shapes_are_atomic_including_late_constraint_failure() {
    let mut s = session();
    let before = serde_json::to_value(&*s.doc).unwrap();
    let history = s.undo.len();
    for params in [
        json!({"command":"edit.undo","params":{},"dimensions":{}}),
        json!({"command":"sketch.line","params":{"points":[[0,0],[10,0]]},"dimensions":{"length":"missing+1"}}),
        json!({"command":"sketch.line","params":{"points":[[0,0],[10,0]]},"dimensions":{"length":-1}}),
        json!({"command":"sketch.line","params":{"points":[[0,0],[10,0]]},"dimensions":{"length":"1".repeat(4097)}}),
        json!({"command":"sketch.arc.center_point","params":{"center":[0,0],"start":[10,0]},"dimensions":{"sweep":360}}),
        json!({"command":"sketch.polygon.inscribed","params":{"center":[0,0],"radius":10,"sides":3.5},"dimensions":{"radius":10}}),
        json!({"command":"sketch.line","params":{"points":[[0,0],[10,0]]},"dimensions":{"length":20,"angle":0}}),
    ] {
        // The last case connects both endpoints to fixed existing points and fails only after creation.
        if params["dimensions"]["length"] == 20 {
            run(&mut s, "sketch.point", json!({"point":[10,0]}));
            run(&mut s, "sketch.constraint.fix", json!({"entity":"p1","fixed":true}));
        }
        let snapshot = serde_json::to_value(&*s.doc).unwrap();
        let undo = s.undo.len();
        // Preserve a live redo branch, which scratch-only dimension failure must not consume.
        run(&mut s, "sketch.point", json!({"point":[100,100]}));
        run(&mut s, "edit.undo", json!({}));
        s.selection = vec![crate::Sel::SketchPoint { id: "origin".into() }];
        let redo = s.redo.len();
        let selection = s.selection.clone();
        let pending = s.pending_moves.clone();
        let active = (s.active_sketch, s.active_component, s.active_occurrence_path.clone());
        assert!(s.execute("sketch.draw.dimensioned", &params).is_err(), "{params}");
        assert_eq!(serde_json::to_value(&*s.doc).unwrap(), snapshot);
        assert_eq!(s.undo.len(), undo);
        assert_eq!(s.redo.len(), redo);
        assert_eq!(s.selection, selection);
        assert_eq!(s.pending_moves, pending);
        assert_eq!((s.active_sketch, s.active_component, s.active_occurrence_path.clone()), active);
    }
    assert_eq!(before["features"].as_array().unwrap().len(), 1);
    assert!(s.undo.len() >= history);
}

#[test]
fn a_dimensioned_midpoint_line_carries_its_length_and_angle() {
    let mut s = session();
    let out = draw(&mut s, "sketch.line.midpoint", json!({"mid":[0,0],"end":[10,0]}), json!({"length":20,"angle":0}));
    assert_eq!(out["curves"].as_array().map(|c| c.len()), Some(1), "{out}");
    close(measure(&s, |k| matches!(k, ConstraintKind::Length { .. })), 20.0);
    close(measure(&s, |k| matches!(k, ConstraintKind::LineAngle { .. })), 0.0);
    let sk = sketch(&s);
    let line = sk.curve_index(out["curves"][0].as_str().unwrap()).unwrap();
    let solidcraft_sketch::CurveKind::Line { a, b } = sk.curves[line].kind else { panic!("a line") };
    // The clicked middle is the line's middle.
    close((sk.points[a].pos.x + sk.points[b].pos.x) * 0.5, 0.0);
    close((sk.points[a].pos.y + sk.points[b].pos.y) * 0.5, 0.0);
    assert!(
        sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Midpoint { l, .. } if l == line)),
        "the middle is constrained: {:?}",
        sk.constraints
    );
}

#[test]
fn dimensioned_authoring_uses_selected_occurrence_and_keeps_local_geometry() {
    let mut s = Session::default();
    let component = run(&mut s, "component.create", json!({"name":"Shared"}))["component"].as_u64().unwrap();
    let second = run(&mut s, "occurrence.copy", json!({"component":component,"translate":[20,0,0]}))["occurrence"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component":component,"occurrence":second,"path":[second]}));
    run(&mut s, "solid.box", json!({"length":2,"width":2,"height":2,"corner":[20,0,0],"operation":"new"}));
    s.auto_project = false;
    run(&mut s, "sketch.create", json!({"plane":{"face":[21,1,2]}}));
    let out = draw(&mut s, "sketch.line", json!({"points":[[0,0],[5,5]]}), json!({"length":5,"angle":45}));
    let model = s.model.state();
    let local = model.sketch(s.active_sketch.unwrap()).unwrap();
    close(local.plane.origin.x, 0.0);
    close(local.plane.origin.z, 2.0);
    let world = s.world_state().unwrap();
    let displayed = world.sketch(s.active_sketch.unwrap()).unwrap();
    close(displayed.plane.origin.x, 20.0);
    close(displayed.plane.origin.z, 2.0);
    assert_eq!(s.active_occurrence_path, Some(vec![second]));
    let sk = sketch(&s);
    let line = sk.curve_index(out["curves"][0].as_str().unwrap()).unwrap();
    let solidcraft_sketch::CurveKind::Line { a, b } = sk.curves[line].kind else { panic!("line") };
    close(sk.points[a].pos.x, 0.0);
    close(sk.points[b].pos.x, 5.0 / std::f64::consts::SQRT_2);
}

/// The expression of the parameter driving the first dimension `kind` matches.
fn driving(s: &Session, kind: fn(&ConstraintKind) -> bool) -> String {
    let sk = sketch(s);
    let c = sk.constraints.iter().find(|c| kind(&c.kind)).unwrap();
    s.doc.param(c.param.as_deref().unwrap()).unwrap().expr.clone()
}

/// In an inch design the commands read a formula that names no parameter in mm, where a number alone is
/// in inches, and a fillet's radius in mm in both cases (#43711). Scripts rely on it, so that waits for
/// the versioned rule (#23215): each is what it was.
#[test]
fn a_scripts_sketch_size_without_a_unit_reads_as_before_in_an_inch_design() {
    let radius =
        |s: &Session| sketch(s).constraints.iter().find_map(|c| if let ConstraintKind::Radius { value, .. } = c.kind { Some(value) } else { None });
    for (text, number, formula) in [("0.25", 6.35, 0.25), ("1/4", 0.25, 0.25), ("1/4 in", 6.35, 6.35)] {
        let inch = || {
            let mut s = session();
            run(&mut s, "document.units", json!({"units":"in"}));
            s
        };
        let mut s = inch();
        let out = run(&mut s, "sketch.circle.center", json!({"center":[text, 0],"radius":text}));
        let sk = sketch(&s);
        let circle = sk.curve_index(out["curves"][0].as_str().unwrap()).unwrap();
        let solidcraft_sketch::CurveKind::Circle { c, r } = sk.curves[circle].kind else { panic!("a circle") };
        close(r, number);
        close(sk.points[c].pos.x, number);
        for command in [
            ("sketch.rectangle.rounded", json!({"p0":[0,0],"p1":[90,90],"radius":text})),
            ("sketch.fillet", json!({"points":["l1.end"],"radius":text})),
        ] {
            let mut s = inch();
            if command.0 == "sketch.fillet" {
                run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[90,90]}));
            }
            run(&mut s, command.0, command.1);
            close(radius(&s).unwrap(), formula);
        }
    }
}

/// A typed box value `name = expression` defines the user parameter `name`, which drives the
/// dimension, as the Dimension tool's value does (#7567).
#[test]
fn a_typed_definition_defines_the_parameter_that_drives_the_dimension() {
    let is_diameter = |k: &ConstraintKind| matches!(k, ConstraintKind::Diameter { .. });
    let mut s = session();
    let undo = s.undo.len();
    let out = draw(&mut s, "sketch.circle.center", json!({"center":[0,0],"radius":3}), json!({"diameter":"width = 20"}));
    assert_eq!(s.undo.len(), undo + 1);
    assert_eq!(out["defined"], json!(["width"]), "{out}");
    close(measure(&s, is_diameter), 20.0);
    let width = s.doc.param("width").unwrap();
    assert_eq!((width.expr.as_str(), width.unit.as_str(), width.model), ("20", "mm", false));
    assert_eq!(driving(&s, is_diameter), "width");
    run(&mut s, "edit.undo", json!({}));
    assert!(sketch(&s).curves.is_empty() && s.doc.param("width").is_none());

    // A bare number is in the design's unit, in the size checks too.
    let mut s = session();
    run(&mut s, "document.units", json!({"units":"in"}));
    draw(&mut s, "sketch.circle.center", json!({"center":[0,0],"radius":3}), json!({"diameter":"#w = 2"}));
    close(measure(&s, is_diameter), 50.8);
    assert_eq!(s.doc.param("w").unwrap().unit, "in");
    let mut s = session();
    run(&mut s, "document.units", json!({"units":"in"}));
    let slot = json!({"p0":[0,0],"p1":[60,0],"width":10,"connect":false});
    draw(&mut s, "sketch.slot.overall", slot.clone(), json!({"length":"len = 2","width":"0.5"}));
    close(measure(&s, |k| matches!(k, ConstraintKind::SlotOverallLength { .. })), 50.8);

    // So is one in a formula: 5/2 is 2.5 in, longer than the 10 mm width (#43711).
    let mut s = session();
    run(&mut s, "document.units", json!({"units":"in"}));
    draw(&mut s, "sketch.slot.overall", slot, json!({"length":"5/2"}));
    close(measure(&s, |k| matches!(k, ConstraintKind::SlotOverallLength { .. })), 63.5);

    // Both boxes of a rectangle may define a name.
    let mut s = session();
    let out = draw(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[5,5]}), json!({"width":"w = 30","height":"h=10"}));
    assert_eq!(out["defined"], json!(["h", "w"]), "{out}");
    let is_length = |k: &ConstraintKind| matches!(k, ConstraintKind::Length { .. });
    let sk = sketch(&s);
    let mut lengths: Vec<_> =
        sk.constraints.iter().filter(|c| is_length(&c.kind)).map(|c| solidcraft_sketch::measure_dimension(&sk, &c.kind).unwrap()).collect();
    lengths.sort_by(f64::total_cmp);
    assert_eq!(lengths.len(), 2);
    close(lengths[0], 10.0);
    close(lengths[1], 30.0);
}

/// The reply names the parameters the shape's own values defined too: a centre's coordinate, the corner
/// radius of a rounded rectangle.
#[test]
fn the_reply_names_the_parameters_the_shape_defined_and_those_of_its_dimensions() {
    let circle = json!({"center":["cx = 5 mm","cy = 6 mm"],"radius":3});
    let rounded = json!({"p0":[0,0],"p1":[90,90],"radius":"corner = 5 mm"});
    for (command, params, dimensions, names) in [
        ("sketch.circle.center", &circle, json!({"radius":"r = 3 mm"}), json!(["cx", "cy", "r"])),
        ("sketch.circle.center", &circle, json!({"radius":3}), json!(["cx", "cy"])),
        ("sketch.rectangle.rounded", &rounded, json!({"width":"wide = 80 mm"}), json!(["corner", "wide"])),
    ] {
        let mut s = session();
        let out = draw(&mut s, command, params.clone(), dimensions);
        assert_eq!(out["defined"], names, "{command}: {out}");
        for name in names.as_array().unwrap() {
            assert!(s.doc.param(name.as_str().unwrap()).is_some(), "{command}: {name}");
        }
    }
}

/// #44118: a circle, a polygon, an ellipse and every slot keep the name of a size typed as `r = 5 mm`,
/// as a fillet does: the parameter is made, the shape's dimension uses it and follows it. The shape
/// was drawn and the name dropped without a word.
#[test]
fn a_shapes_size_typed_as_a_definition_defines_the_parameter() {
    // The command, its other values, and the key of the size.
    let shapes = [
        ("sketch.circle.center", json!({"center":[0,0]}), "radius"),
        ("sketch.circle.center", json!({"center":[0,0]}), "diameter"),
        ("sketch.polygon.circumscribed", json!({"center":[0,0],"sides":6}), "radius"),
        ("sketch.polygon.circumscribed", json!({"center":[0,0],"sides":6}), "diameter"),
        ("sketch.ellipse", json!({"center":[0,0],"major":[60,0]}), "minor_radius"),
        ("sketch.slot.center_to_center", json!({"p0":[0,0],"p1":[60,0]}), "width"),
        ("sketch.slot.overall", json!({"p0":[0,0],"p1":[60,0]}), "width"),
        ("sketch.slot.center_point", json!({"center":[0,0],"end":[60,0]}), "width"),
        ("sketch.slot.arc_three_point", json!({"start":[0,0],"through":[40,20],"end":[80,0]}), "width"),
        ("sketch.slot.arc_center", json!({"center":[0,0],"start":[60,0],"end":[0,60]}), "width"),
    ];
    // What the dimension that `size` drives comes to in the evaluated sketch.
    let measured = |s: &Session| {
        let state = s.world_state().unwrap();
        let sk = &state.sketch(1).unwrap().sketch;
        let named = |name: &str| s.doc.param(name).is_some_and(|p| p.expr == "size");
        let c = sk.constraints.iter().find(|c| c.param.as_deref().is_some_and(named)).expect("a dimension on the size");
        solidcraft_sketch::measure_dimension(sk, &c.kind).unwrap()
    };
    for (command, params, key) in shapes {
        for (units, text, expr, mm) in [
            ("mm", "size = 8", "8", 8.0),
            ("mm", "#size = 4 + 4", "4 + 4", 8.0),
            ("in", "size = 0.5", "0.5 in", 12.7),
            ("in", "size = 8 mm", "8 mm", 8.0),
        ] {
            let what = format!("{command} {key} `{text}` in {units}");
            let mut s = session();
            run(&mut s, "document.units", json!({"units":units}));
            let undo = s.undo.len();
            let mut p = params.clone();
            p[key] = json!(text);
            let out = run(&mut s, command, p);
            assert_eq!((&out["defined"], s.undo.len()), (&json!("size"), undo + 1), "{what}: {out}");
            let size = s.doc.param("size").unwrap();
            assert_eq!((size.expr.as_str(), size.unit.as_str(), size.model), (expr, units, false), "{what}");
            assert!((measured(&s) - mm).abs() < 1e-6, "{what}: {}", measured(&s));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "parameters.change", json!({"name":"size","expression":"10 mm"}));
            assert!((measured(&s) - 10.0).abs() < 1e-6, "{what}, at 10 mm: {}", measured(&s));
        }
    }
    // A name that is taken is refused and draws nothing; a size without a name makes no parameter.
    let mut s = session();
    run(&mut s, "parameters.add", json!({"name":"taken","expression":"3 mm"}));
    let before = s.doc.to_json();
    let e = s.execute("sketch.circle.center", &json!({"center":[0,0],"radius":"taken = 5 mm"})).unwrap_err().to_string();
    assert!(e.contains("already a parameter `taken`"), "{e}");
    assert_eq!(s.doc.to_json(), before);
    run(&mut s, "sketch.circle.center", json!({"center":[0,0],"radius":"5 mm"}));
    assert_eq!(s.doc.params.len(), 1);
}

/// #44118: with a radius and a diameter of the same size, the one that defines or names a parameter
/// is the one the shape keeps. A name in the diameter was dropped. Where the radius is to be kept as
/// well, or is a number, a diameter that defines a parameter is refused.
#[test]
fn a_diameter_beside_a_radius_keeps_the_parameter_it_defines() {
    let is_radius = |k: &ConstraintKind| matches!(k, ConstraintKind::Radius { .. });
    let is_diameter = |k: &ConstraintKind| matches!(k, ConstraintKind::Diameter { .. });
    for (command, params) in [("sketch.circle.center", json!({"center":[0,0]})), ("sketch.polygon.circumscribed", json!({"center":[0,0],"sides":6}))]
    {
        let sized = |radius: Value, diameter: Value| {
            let mut s = session();
            run(&mut s, "parameters.add", json!({"name":"w","expression":"10 mm"}));
            let mut p = params.clone();
            p["radius"] = radius;
            p["diameter"] = diameter;
            let out = s.execute(command, &p).map_err(|e| e.to_string());
            (s, out)
        };
        // The diameter drives the shape, and the shape follows it.
        for (diameter, name) in [("d = 10 mm", "d"), ("w", "w")] {
            let (mut s, out) = sized(json!("5 mm"), json!(diameter));
            out.unwrap_or_else(|e| panic!("{command} {diameter}: {e}"));
            assert_eq!(driving(&s, is_diameter), name, "{command} {diameter}");
            run(&mut s, "parameters.change", json!({"name":name,"expression":"12 mm"}));
            close(measure(&s, is_diameter), 12.0);
        }
        // The radius drives it, as before.
        for (radius, diameter, name) in
            [(json!("r = 5 mm"), json!("10 mm"), "r"), (json!("r = 5 mm"), json!(10), "r"), (json!("w / 2"), json!("w"), "w / 2")]
        {
            let (s, out) = sized(radius.clone(), diameter);
            out.unwrap_or_else(|e| panic!("{command} {radius}: {e}"));
            assert_eq!(driving(&s, is_radius), name, "{command} {radius}");
        }
        for radius in [json!("r = 5 mm"), json!("w / 2"), json!(5)] {
            let (s, out) = sized(radius.clone(), json!("d = 10 mm"));
            let e = out.unwrap_err();
            assert!(e.contains("not both") && e.contains("`d`"), "{command} {radius}: {e}");
            assert!(sketch(&s).curves.is_empty() && s.doc.params.len() == 1, "{command} {radius}");
        }
    }
}

/// A drawing sheet's shape defines no parameter of the design: refused, as its dimensions do.
#[test]
fn a_size_on_a_drawing_sheet_that_defines_a_parameter_is_refused() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":40,"width":30,"height":5}));
    let made = run(&mut s, "drawing.create", json!({}));
    run(&mut s, "drawing.sketch.create", json!({"owner":made["sheets"][0]["id"]}));
    let before = s.doc.to_json();
    for (command, params) in [
        ("sketch.circle.center", json!({"center":[20,20],"radius":"r = 5"})),
        ("sketch.slot.center_to_center", json!({"p0":[20,20],"p1":[60,20],"width":"w = 5"})),
        ("sketch.point", json!({"point":["x = 5", 20]})),
    ] {
        let e = s.execute(command, &params).unwrap_err().to_string();
        assert!(e.contains("cannot define source parameters"), "{command}: {e}");
        assert_eq!(s.doc.to_json(), before, "{command}");
    }
    run(&mut s, "sketch.circle.center", json!({"center":[20,20],"radius":"5"}));
}

#[test]
fn a_refused_typed_definition_changes_nothing() {
    let mut s = session();
    run(&mut s, "parameters.add", json!({"name":"taken","expression":"5","unit":"mm"}));
    let circle = |value: &str| json!({"command":"sketch.circle.center","params":{"center":[0,0],"radius":3},"dimensions":{"diameter":value}});
    let rect =
        |w: &str, h: &str| json!({"command":"sketch.rectangle.two_point","params":{"p0":[0,0],"p1":[5,5]},"dimensions":{"width":w,"height":h}});
    for (params, says) in [
        (circle("taken = 20"), "already a parameter"),
        (circle("w ="), "needs a value"),
        (circle("2 = 3"), ""),
        (circle("w == 3"), ""),
        (circle("w = -4"), "invalid diameter"),
        (circle(&format!("w = {}", "1".repeat(4096))), "bounded"),
        // The same name twice: the second box finds it taken.
        (rect("w = 30", "w = 10"), "already a parameter"),
        // A box's value can't use a name the other box defines: neither exists yet.
        (rect("w = 30", "h = w / 2"), ""),
    ] {
        let snapshot = serde_json::to_value(&*s.doc).unwrap();
        let undo = s.undo.len();
        let error = s.execute("sketch.draw.dimensioned", &params).expect_err(&params.to_string()).to_string();
        assert!(error.contains(says), "{params}: {error}");
        assert_eq!(serde_json::to_value(&*s.doc).unwrap(), snapshot, "{params}");
        assert_eq!(s.undo.len(), undo);
    }
}

/// A drawing for each creator `dimension_roles` accepts. A creator added there needs one here,
/// or `as_drawn_dimensions_every_size_of_every_creator_where_it_was_drawn` fails.
fn sample(creator: &str) -> Option<Value> {
    Some(match creator {
        "sketch.line" => json!({"points":[[0,0],[6,8]]}),
        "sketch.line.midpoint" => json!({"mid":[3,4],"end":[9,12]}),
        "sketch.rectangle.two_point" => json!({"p0":[0,0],"p1":[30,20]}),
        "sketch.rectangle.center" => json!({"center":[0,0],"corner":[15,10]}),
        "sketch.rectangle.three_point" => json!({"p0":[0,0],"p1":[30,10],"p2":[25,25]}),
        "sketch.rectangle.rounded" => json!({"p0":[0,0],"p1":[30,20],"radius":3}),
        "sketch.rectangle.edge_center" => json!({"anchor":[0,0],"corner":[10,6],"direction":[1,0]}),
        "sketch.circle.center" => json!({"center":[0,0],"radius":5}),
        "sketch.circle.two_point" => json!({"p0":[0,0],"p1":[10,0]}),
        "sketch.circle.three_point" => json!({"p0":[0,0],"p1":[10,0],"p2":[5,5]}),
        "sketch.arc.center_point" => json!({"center":[0,0],"start":[10,0],"end":[0,10]}),
        "sketch.ellipse" => json!({"center":[0,0],"major":[10,6],"minor_radius":4}),
        "sketch.slot.center_to_center" | "sketch.slot.overall" => json!({"p0":[2,3],"p1":[22,3],"width":4}),
        "sketch.slot.center_point" => json!({"center":[12,3],"end":[22,3],"width":4}),
        "sketch.slot.arc_center" => json!({"center":[0,0],"start":[20,0],"end":[0,20],"width":6}),
        "sketch.slot.arc_three_point" => json!({"start":[20,0],"through":[14.142136,14.142136],"end":[0,20],"width":6}),
        "sketch.polygon.inscribed" | "sketch.polygon.circumscribed" => json!({"center":[4,5],"radius":10,"sides":6}),
        "sketch.polygon.edge" => json!({"p0":[0,0],"p1":[10,0],"sides":6}),
        _ => return None,
    })
}

fn points(s: &Session) -> Vec<(f64, f64)> {
    sketch(s).points.iter().map(|p| (p.pos.x, p.pos.y)).collect()
}

/// With `as_drawn`, every creator gets every size it has (one of radius and diameter) as driving
/// dimensions, in one undo step, and the shape stays exactly where it was drawn.
#[test]
fn as_drawn_dimensions_every_size_of_every_creator_where_it_was_drawn() {
    let creators: Vec<&str> = crate::command_specs().iter().map(|c| c.id).filter(|id| super::dimension_roles(id).is_some()).collect();
    assert!(creators.len() >= 17, "{creators:?}");
    for creator in creators {
        let params = sample(creator).unwrap_or_else(|| panic!("{creator}: add a sample drawing for it"));
        let mut plain = session();
        run(&mut plain, creator, params.clone());
        let mut s = session();
        let undo = s.undo.len();
        let out = run(&mut s, "sketch.draw.dimensioned", json!({"command":creator,"params":params,"as_drawn":true}));
        assert_eq!(s.undo.len(), undo + 1, "{creator}: one undo step");
        let placed = out["dimensions"].as_object().unwrap();
        for role in super::dimension_roles(creator).unwrap() {
            let alternative = super::ALTERNATIVES.iter().find(|pair| pair.contains(role)).and_then(|pair| pair.iter().find(|r| r != &role));
            assert!(
                placed.contains_key(*role) || alternative.is_some_and(|other| placed.contains_key(*other)),
                "{creator}: no {role} dimension in {placed:?}"
            );
            if let Some(other) = alternative {
                assert!(!(placed.contains_key(*role) && placed.contains_key(*other)), "{creator}: both {role} and {other}");
            }
        }
        for (role, result) in placed {
            assert_ne!(result["driven"], json!(true), "{creator}: {role} is driven");
        }
        for ((x, y), (px, py)) in points(&s).into_iter().zip(points(&plain)) {
            assert!((x - px).abs() < 1e-5 && (y - py).abs() < 1e-5, "{creator}: moved from ({px}, {py}) to ({x}, {y})");
        }
        run(&mut s, "edit.undo", json!({}));
        assert!(sketch(&s).curves.is_empty(), "{creator}: undo left geometry");
        assert!(s.doc.params.iter().all(|p| !p.model), "{creator}: undo left a dimension parameter");
    }
}

/// Typed values win over the size as drawn; a typed radius stands in for the diameter; a size the
/// sketch already determines (a line inferred horizontal has no angle to give) is left out.
#[test]
fn as_drawn_keeps_typed_values_alternatives_and_leaves_out_determined_sizes() {
    let mut s = session();
    let out = run(
        &mut s,
        "sketch.draw.dimensioned",
        json!({"command":"sketch.rectangle.two_point","params":{"p0":[0,0],"p1":[30,20]},"dimensions":{"width":40},"as_drawn":true}),
    );
    let mut placed: Vec<&String> = out["dimensions"].as_object().unwrap().keys().collect();
    placed.sort();
    assert_eq!(placed, ["height", "width"]);
    let lengths: Vec<f64> = sketch(&s)
        .constraints
        .iter()
        .filter(|c| matches!(c.kind, ConstraintKind::Length { .. }))
        .map(|c| solidcraft_sketch::measure_dimension(&sketch(&s), &c.kind).unwrap())
        .collect();
    assert_eq!(lengths.len(), 2);
    assert!(lengths.iter().any(|l| (l - 40.0).abs() < 1e-6) && lengths.iter().any(|l| (l - 20.0).abs() < 1e-6), "{lengths:?}");

    let mut s = session();
    let out = run(
        &mut s,
        "sketch.draw.dimensioned",
        json!({"command":"sketch.circle.center","params":{"center":[0,0],"radius":5},"dimensions":{"radius":"4 mm"},"as_drawn":true}),
    );
    assert_eq!(out["dimensions"].as_object().unwrap().keys().collect::<Vec<_>>(), ["radius"]);
    close(measure(&s, |k| matches!(k, ConstraintKind::Radius { .. })), 4.0);

    let mut s = session();
    let out =
        run(&mut s, "sketch.draw.dimensioned", json!({"command":"sketch.line","params":{"points":[[0,0],[10,0]],"infer":true},"as_drawn":true}));
    assert_eq!(out["dimensions"].as_object().unwrap().keys().collect::<Vec<_>>(), ["length"]);
    assert!(sketch(&s).constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Horizontal { .. })), "the inferred horizontal stays");
    close(measure(&s, |k| matches!(k, ConstraintKind::Length { .. })), 10.0);

    // Without as_drawn the call is unchanged: only what is typed.
    let mut s = session();
    let out = draw(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[30,20]}), json!({"width":40}));
    assert_eq!(out["dimensions"].as_object().unwrap().keys().collect::<Vec<_>>(), ["width"]);
}

/// An ellipse takes its major and minor radius (#10279): typed values drive it.
#[test]
fn an_ellipse_takes_a_typed_major_and_minor_radius() {
    let mut s = session();
    let out =
        draw(&mut s, "sketch.ellipse", json!({"center":[0,0],"major":[10,0],"minor_radius":4}), json!({"major_radius":"12 mm","minor_radius":5}));
    let mut placed: Vec<&String> = out["dimensions"].as_object().unwrap().keys().collect();
    placed.sort();
    assert_eq!(placed, ["major_radius", "minor_radius"]);
    close(measure(&s, |k| matches!(k, ConstraintKind::Distance { .. })), 12.0);
    close(measure(&s, |k| matches!(k, ConstraintKind::Radius { .. })), 5.0);
}

/// Every `[x, y]` point of a sample moved by `(dx, dy)`; sizes and counts stay.
fn shifted(v: &Value, dx: f64, dy: f64) -> Value {
    match v {
        Value::Array(xy) if xy.len() == 2 && xy.iter().all(Value::is_number) => {
            json!([xy[0].as_f64().unwrap() + dx, xy[1].as_f64().unwrap() + dy])
        }
        Value::Array(items) => Value::Array(items.iter().map(|item| shifted(item, dx, dy)).collect()),
        Value::Object(fields) => Value::Object(fields.iter().map(|(k, item)| (k.clone(), shifted(item, dx, dy))).collect()),
        other => other.clone(),
    }
}

fn dof(s: &mut Session) -> u64 {
    run(s, "sketch.solve", json!({}))["dof"].as_u64().unwrap()
}

/// With `as_drawn` and `locate`, every creator ends fully constrained wherever it is drawn: at its
/// sample place (several touch the origin, which anchors them) and moved away from the origin.
/// Nothing moves, and it is one undo step.
#[test]
fn locate_fully_constrains_every_creator_where_it_was_drawn() {
    let creators: Vec<&str> = crate::command_specs().iter().map(|c| c.id).filter(|id| super::dimension_roles(id).is_some()).collect();
    for creator in creators {
        let sample = sample(creator).unwrap_or_else(|| panic!("{creator}: add a sample drawing for it"));
        for params in [sample.clone(), shifted(&sample, 13.0, 7.0)] {
            let mut plain = session();
            run(&mut plain, creator, params.clone());
            let mut s = session();
            let undo = s.undo.len();
            let out = run(&mut s, "sketch.draw.dimensioned", json!({"command":creator,"params":params,"as_drawn":true,"locate":true}));
            assert_eq!(dof(&mut s), 0, "{creator} {params}: not fully constrained; located {}", out["located"]);
            assert_eq!(s.undo.len(), undo + 1, "{creator}: one undo step");
            for ((x, y), (px, py)) in points(&s).into_iter().zip(points(&plain)) {
                assert!((x - px).abs() < 1e-5 && (y - py).abs() < 1e-5, "{creator} {params}: moved from ({px}, {py}) to ({x}, {y})");
            }
            for placed in out["located"].as_array().unwrap() {
                assert_ne!(placed["driven"], json!(true), "{creator}: a driven position {placed}");
            }
            run(&mut s, "edit.undo", json!({}));
            assert!(sketch(&s).curves.is_empty() && sketch(&s).constraints.is_empty(), "{creator}: undo left something");
        }
    }
}

/// A shape anchored to the origin gets no position; a point on an axis goes onto the axis rather
/// than taking a 0 distance; one off both axes gets a horizontal and a vertical distance.
#[test]
fn locate_adds_only_what_the_shape_lacks() {
    let located = |center: [f64; 2]| -> (Value, Session) {
        let mut s = session();
        let out = run(
            &mut s,
            "sketch.draw.dimensioned",
            json!({"command":"sketch.circle.center","params":{"center":center,"radius":5},"as_drawn":true,"locate":true}),
        );
        (out["located"].clone(), s)
    };
    let (anchored, mut s) = located([0.0, 0.0]);
    assert_eq!(anchored, json!([]), "a circle on the origin is already placed");
    assert_eq!(dof(&mut s), 0);

    let (on_axis, mut s) = located([20.0, 0.0]);
    assert_eq!(on_axis.as_array().unwrap().len(), 2, "{on_axis}");
    assert_eq!(dof(&mut s), 0);
    let zero_distance = sketch(&s).constraints.iter().any(|c| match &c.kind {
        ConstraintKind::DistanceX { value, .. } | ConstraintKind::DistanceY { value, .. } => value.abs() < 1e-9,
        _ => false,
    });
    assert!(!zero_distance, "a 0 distance was placed instead of the axis");

    let (free, mut s) = located([20.0, 12.0]);
    assert_eq!(free.as_array().unwrap().len(), 2, "{free}");
    assert_eq!(dof(&mut s), 0);
    close(measure(&s, |k| matches!(k, ConstraintKind::DistanceX { .. })), 20.0);
    close(measure(&s, |k| matches!(k, ConstraintKind::DistanceY { .. })), 12.0);
}

/// The reply's own `sketch` is the sketch after everything the command did, not the creator's solve
/// from before the dimensions: a rectangle centred on the origin with both sizes has no freedom
/// left, as the dimensions' replies add up and `sketch.solve` finds.
#[test]
fn the_reply_sketch_is_the_solve_after_the_dimensions() {
    let mut s = session();
    let out = draw(&mut s, "sketch.rectangle.center", json!({"center":[0,0],"corner":[10,5]}), json!({"width":20,"height":10}));
    assert_eq!(out["sketch"], json!({"solved":true,"dof":0}), "{out}");
    assert_eq!(out["sketch"]["dof"], json!(dof(&mut s)));
}

/// `dimensions` is a map by role, so its order is not the order the sizes were placed in: a typed
/// width then the height as drawn is placed width first, though `height` sorts before `width`. The
/// reply's `sketch` is still the sketch's own solve, for every creator and with `locate` too.
#[test]
fn the_reply_sketch_matches_the_sketch_whatever_order_the_dimensions_went_in() {
    let mut s = session();
    let out = run(
        &mut s,
        "sketch.draw.dimensioned",
        json!({"command":"sketch.rectangle.center","params":{"center":[3,4],"corner":[13,9]},"dimensions":{"width":20},"as_drawn":true}),
    );
    let last_placed = out["dimensions"]["height"]["sketch"]["dof"].as_u64().unwrap();
    assert!(last_placed < out["dimensions"]["width"]["sketch"]["dof"].as_u64().unwrap(), "height is placed after width: {out}");
    assert_eq!(out["sketch"]["dof"], json!(last_placed), "{out}");
    assert_eq!(out["sketch"]["dof"], json!(dof(&mut s)));

    let creators: Vec<&str> = crate::command_specs().iter().map(|c| c.id).filter(|id| super::dimension_roles(id).is_some()).collect();
    for creator in creators {
        let params = sample(creator).unwrap_or_else(|| panic!("{creator}: add a sample drawing for it"));
        for locate in [false, true] {
            let mut s = session();
            let out = run(&mut s, "sketch.draw.dimensioned", json!({"command":creator,"params":params,"as_drawn":true,"locate":locate}));
            assert_eq!(out["sketch"]["dof"], json!(dof(&mut s)), "{creator} locate {locate}: {}", out["sketch"]);
            assert_eq!(out["sketch"]["solved"], json!(true), "{creator} locate {locate}");
        }
    }
}

/// With `locate` the reply's `sketch` counts the placement too: a rectangle that was free to move
/// ends with nothing left free, and the reply says so.
#[test]
fn the_reply_sketch_counts_what_locate_placed() {
    let mut s = session();
    let out = run(
        &mut s,
        "sketch.draw.dimensioned",
        json!({"command":"sketch.rectangle.center","params":{"center":[3,4],"corner":[13,9]},"dimensions":{"width":20,"height":10},"locate":true}),
    );
    assert_eq!(out["located"].as_array().unwrap().len(), 2, "{out}");
    assert_eq!(out["sketch"], json!({"solved":true,"dof":0}), "{out}");
    assert_eq!(dof(&mut s), 0);
    // A placement that takes nothing away (a circle on the origin) leaves the sizes' freedom as is.
    let mut s = session();
    let out = run(
        &mut s,
        "sketch.draw.dimensioned",
        json!({"command":"sketch.circle.center","params":{"center":[0,0],"radius":5},"dimensions":{"radius":5},"locate":true}),
    );
    assert_eq!(out["located"], json!([]), "{out}");
    assert_eq!(out["sketch"]["dof"], json!(dof(&mut s)));
}

/// #26227: an arc by centre, or through three points, takes a typed diameter as its size.
#[test]
fn an_arc_takes_a_typed_diameter_as_its_size() {
    let is_diameter = |k: &ConstraintKind| matches!(k, ConstraintKind::Diameter { .. });
    let mut s = session();
    let out = draw(&mut s, "sketch.arc.center_point", json!({"center":[0,0],"start":[10,0],"end":[0,10]}), json!({"diameter":"24","sweep":"90 deg"}));
    assert_eq!(out["dimensions"].as_object().unwrap().keys().collect::<Vec<_>>(), ["diameter", "sweep"]);
    close(measure(&s, is_diameter), 24.0);
    assert!(!sketch(&s).constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Radius { .. })));

    let mut s = session();
    let params = json!({"start":[0,50],"end":[50,0],"through":[50.0 - 50.0 * 0.5f64.sqrt(), 50.0 - 50.0 * 0.5f64.sqrt()]});
    draw(&mut s, "sketch.arc.three_point", params, json!({"diameter":100}));
    close(measure(&s, is_diameter), 100.0);

    let mut s = session();
    let both =
        json!({"command":"sketch.arc.center_point","params":{"center":[0,0],"start":[10,0],"end":[0,10]},"dimensions":{"radius":5,"diameter":10}});
    assert!(s.execute("sketch.draw.dimensioned", &both).is_err(), "radius and diameter are one size");

    let mut s = session();
    let asked = json!({"command":"sketch.arc.center_point","params":{"center":[0,0],"start":[10,0],"end":[0,10]},"dimensions":{"diameter":30},"as_drawn":true});
    run(&mut s, "sketch.draw.dimensioned", asked);
    close(measure(&s, is_diameter), 30.0);
    assert!(!sketch(&s).constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Radius { .. })), "a diameter stands in for the radius");
}

/// The points of the sketch's first ellipse: its centre and its major end, and every point there is.
fn ellipse_points(s: &Session) -> ([solidcraft_kernel::api::record::Vec2; 2], Vec<solidcraft_kernel::api::record::Vec2>) {
    let sk = sketch(s);
    let ends = sk.curves.iter().find_map(|c| if let solidcraft_sketch::CurveKind::Ellipse { c, m, .. } = c.kind { Some([c, m]) } else { None });
    (ends.unwrap().map(|p| sk.point(p).unwrap()), sk.points.iter().map(|p| p.pos).collect())
}

/// An ellipse with a size by a parameter keeps its centre and gets the size asked for when the
/// parameter changes: with its axes, whichever sizes the parameter drives, and back (#44794).
#[test]
fn an_ellipse_sized_by_a_parameter_keeps_its_centre() {
    use solidcraft_kernel::api::record::Vec2;
    // The centre, the half axes in the direction (3, 4)/5 or along X, whether the parameter drives the
    // minor radius too, and what it changes to.
    for (centre, a, b, slanted, both, change) in [
        ([0.0, 0.0], 5.0, 3.0, false, true, 1.0),
        ([0.0, 0.0], 14.0, 9.0, false, true, 2.5),
        ([20.0, 11.0], 14.0, 9.0, false, false, 2.5),
        ([-7.0, 4.0], 14.0, 9.0, false, true, -2.5),
        ([20.0, 11.0], 10.0, 4.0, true, true, 15.0),
    ] {
        let what = format!("{centre:?} {a} x {b} {slanted} {both} {change}");
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name":"fit","expression":"0 mm"}));
        run(&mut s, "sketch.create", json!({"plane":"XY"}));
        let along = if slanted { Vec2::new(0.6, 0.8) } else { Vec2::new(1.0, 0.0) };
        let major =
            json!([format!("{} mm + {} * fit", centre[0] + along.x * a, along.x), format!("{} mm + {} * fit", centre[1] + along.y * a, along.y),]);
        let minor = if both { json!(format!("{b} mm + fit")) } else { json!(b) };
        run(&mut s, "sketch.ellipse", json!({"center":centre,"major":major,"minor_radius":minor}));
        let c = Vec2::new(centre[0], centre[1]);
        for fit in [change, 0.0, change * 0.5] {
            let out = run(&mut s, "parameters.change", json!({"name":"fit","expression":format!("{fit} mm")}));
            assert_eq!(out["errors"], json!([]), "{what}");
            let ([centre, end], points) = ellipse_points(&s);
            let (u, v) = (along * (a + fit), Vec2::new(-along.y, along.x) * (b + if both { fit } else { 0.0 }));
            assert!(centre.dist(c) < 1e-6 && end.dist(c + u) < 1e-6, "{what} at {fit}: {centre:?} {end:?}");
            for want in [c - u, c + v, c - v] {
                assert!(points.iter().any(|p| p.dist(want) < 1e-6), "{what} at {fit}: no axis end at {want:?} in {points:?}");
            }
        }
    }
}

/// The ellipse of [`an_ellipse_sized_by_a_parameter_keeps_its_centre`] with `minor` for its minor
/// radius, about the origin, 14 mm + `fit` long.
fn fitted_ellipse(minor: Value) -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name":"fit","expression":"0 mm"}));
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.ellipse", json!({"center":[0,0],"major":["14 mm + fit",0],"minor_radius":minor}));
    s
}

fn fit(s: &mut Session, mm: f64) {
    let out = run(s, "parameters.change", json!({"name":"fit","expression":format!("{mm} mm")}));
    assert_eq!(out["errors"], json!([]), "fit {mm}");
}

/// The first ellipse is about the origin, its half axes `a` along X and `b` along Y.
fn about_origin(s: &Session, a: f64, b: f64, what: &str) {
    use solidcraft_kernel::api::record::Vec2;
    let ([centre, end], points) = ellipse_points(s);
    assert!(centre.dist(Vec2::ZERO) < 1e-6 && end.dist(Vec2::new(a, 0.0)) < 1e-6, "{what}: {centre:?} {end:?}");
    for want in [Vec2::new(-a, 0.0), Vec2::new(0.0, b), Vec2::new(0.0, -b)] {
        assert!(points.iter().any(|p| p.dist(want) < 1e-6), "{what}: no axis end at {want:?} in {points:?}");
    }
}

/// The centre stays however the sketch comes to be solved: with a dimension from the origin that
/// names the same parameter, which is applied before the design evaluates, and when another line
/// is dragged afterwards (#44794).
#[test]
fn an_ellipse_sized_by_a_parameter_stays_beside_other_geometry() {
    let mut s = fitted_ellipse(json!(9));
    let circle = run(&mut s, "sketch.circle.center", json!({"center":[40,0],"radius":3}))["curves"][0].as_str().unwrap().to_string();
    let across = json!({"entities":["origin", format!("{circle}.center")],"type":"horizontal","value":"40 mm + fit"});
    run(&mut s, "sketch.dimension", across);
    fit(&mut s, 2.5);
    about_origin(&s, 16.5, 9.0, "with a dimension by the same parameter");

    let mut s = fitted_ellipse(json!(9));
    let line = run(&mut s, "sketch.line", json!({"points":[[50,30],[70,30]]}))["curves"][0].as_str().unwrap().to_string();
    fit(&mut s, 2.5);
    about_origin(&s, 16.5, 9.0, "before the drag");
    run(&mut s, "sketch.drag", json!({"entity":format!("{line}.end"),"from":[70,30],"to":[75,40]}));
    about_origin(&s, 16.5, 9.0, "after the drag of a line");
}

/// Another ellipse whose centre has to move does not take this one along, and a line whose end was
/// put on the end of an axis follows it (#44794).
#[test]
fn an_ellipse_sized_by_a_parameter_keeps_its_centre_among_tied_ones() {
    use solidcraft_kernel::api::record::Vec2;
    let mut s = fitted_ellipse(json!("9 mm + fit"));
    run(&mut s, "sketch.ellipse", json!({"center":[0,60],"major":["14 mm + fit",60],"minor_radius":9}));
    let ends = |s: &Session| {
        let sk = sketch(s);
        let all: Vec<[usize; 2]> = sk
            .curves
            .iter()
            .filter_map(|c| if let solidcraft_sketch::CurveKind::Ellipse { c, m, .. } = c.kind { Some([c, m]) } else { None })
            .collect();
        all[1].map(|p| (sk.points[p].id.clone(), sk.points[p].pos))
    };
    let [(c, _), (m, _)] = ends(&s);
    run(&mut s, "sketch.dimension", json!({"entities":[c, m],"value":14}));
    fit(&mut s, 2.5);
    about_origin(&s, 16.5, 11.5, "beside a tied ellipse");
    let [(_, c), (_, m)] = ends(&s);
    close(c.dist(m), 14.0);
    assert!(m.dist(Vec2::new(16.5, 60.0)) < 1e-6, "{m:?}");

    let mut s = fitted_ellipse(json!("9 mm + fit"));
    let far = sketch(&s).points.iter().find(|p| p.pos.dist(Vec2::new(-14.0, 0.0)) < 1e-6).unwrap().id.clone();
    let line = run(&mut s, "sketch.line", json!({"points":[[-20,5],[-40,5]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.coincident", json!({"a":far,"b":format!("{line}.start")}));
    about_origin(&s, 14.0, 9.0, "before the change");
    fit(&mut s, 2.5);
    about_origin(&s, 16.5, 11.5, "with a line on the end of its axis");
    let sk = sketch(&s);
    let solidcraft_sketch::CurveKind::Line { a, .. } = sk.curves[sk.curve_index(&line).unwrap()].kind else { panic!("a line") };
    assert!(sk.points[a].pos.dist(Vec2::new(-16.5, 0.0)) < 1e-6, "{:?}", sk.points[a].pos);
}

/// A diameter drawn at a slant in place of the minor axis stays slanted, about the centre, with
/// its ends on the ellipse (#44794).
#[test]
fn an_ellipse_sized_by_a_parameter_keeps_a_slanted_diameter() {
    use solidcraft_sketch::{ConstraintKind as K, CurveKind};
    let mut s = fitted_ellipse(json!(9));
    let sk = sketch(&s);
    let minor =
        sk.constraints.iter().find_map(|k| if let K::Perpendicular { a, .. } = k.kind { Some(sk.curves[a].id.clone()) } else { None }).unwrap();
    run(&mut s, "sketch.delete", json!({"entities":[minor]}));
    // On x²/14² + y²/9² = 1 at 40°: (14 cos 40°, 9 sin 40°).
    let line =
        run(&mut s, "sketch.line", json!({"points":[[-10.724622, -5.785088], [10.724622, 5.785088]]}))["curves"][0].as_str().unwrap().to_string();
    let ellipse = sketch(&s).curves.iter().find(|c| matches!(c.kind, CurveKind::Ellipse { .. })).unwrap().id.clone();
    run(&mut s, "sketch.constraint.midpoint", json!({"point":format!("{ellipse}.center"),"line":line}));
    run(&mut s, "sketch.constraint.coincident", json!({"a":ellipse,"b":format!("{line}.end")}));
    fit(&mut s, 2.5);
    let ([centre, major], _) = ellipse_points(&s);
    assert!(centre.len() < 1e-6 && (major.x - 16.5).abs() < 1e-6, "{centre:?} {major:?}");
    let sk = sketch(&s);
    let CurveKind::Line { a, b } = sk.curves[sk.curve_index(&line).unwrap()].kind else { panic!("a line") };
    let (a, b) = (sk.points[a].pos, sk.points[b].pos);
    assert!((a + b).len() < 1e-6 && b.x > 8.0 && b.y > 4.0, "{a:?} {b:?}");
}

/// The parameter takes the major end through the centre to the other side: the ellipse is as long
/// there, and as wide (#44794).
#[test]
fn an_ellipse_sized_by_a_parameter_can_turn_end_for_end() {
    for past in [-28.0, -20.0] {
        let mut s = fitted_ellipse(json!(9));
        fit(&mut s, past);
        about_origin(&s, 14.0 + past, 9.0, &format!("fit {past}"));
    }
}

/// An ellipse whose half axis has a length of its own moves with its major end, as before: the
/// centre can't stay (#44794).
#[test]
fn an_ellipse_with_a_dimensioned_half_axis_follows_its_major_end() {
    use solidcraft_kernel::api::record::Vec2;
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name":"fit","expression":"0 mm"}));
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.ellipse", json!({"center":[0,0],"major":["14 mm + fit",0],"minor_radius":9}));
    let sk = sketch(&s);
    let solidcraft_sketch::CurveKind::Ellipse { c, m, .. } = sk.curves[0].kind else { panic!("an ellipse") };
    let (c, m) = (sk.points[c].id.clone(), sk.points[m].id.clone());
    run(&mut s, "sketch.dimension", json!({"entities":[c, m],"value":14}));
    assert_eq!(run(&mut s, "parameters.change", json!({"name":"fit","expression":"2 mm"}))["errors"], json!([]));
    let ([centre, end], _) = ellipse_points(&s);
    close(centre.dist(end), 14.0);
    assert!(end.dist(Vec2::new(16.0, 0.0)) < 1e-6 && centre.x > 1.0, "{centre:?} {end:?}");
}

/// A straight slot's ends, a polygon's centre and a two-point circle's ends take a coordinate typed
/// as an expression, as a line's ends and a rectangle's corners do: the shape is drawn there and
/// follows the parameter when it changes (#29886).
#[test]
fn slots_and_polygons_follow_points_typed_as_expressions() {
    let session_with_l = || {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name":"L","expression":"40 mm"}));
        run(&mut s, "parameters.add", json!({"name":"r","expression":"5 mm"}));
        run(&mut s, "sketch.create", json!({"plane":"XY"}));
        s
    };
    // The centres of the slot's two caps, first the one at the `p0` end, and its overall ends.
    let slot_at = |s: &Session, out: &Value| {
        let sk = sketch(s);
        let curves = out["curves"].as_array().unwrap();
        let centre = |k: usize| {
            let arc = sk.curve_index(curves[k].as_str().unwrap()).unwrap();
            let solidcraft_sketch::CurveKind::Arc { c, .. } = sk.curves[arc].kind else { panic!("{out}: an arc") };
            sk.point(c).unwrap()
        };
        (centre(3), centre(1))
    };
    let near = |a: Vec2, b: Vec2, what: &str| assert!(a.dist(b) < 1e-6, "{what}: {a:?} != {b:?}");
    // Tangent ends and curvature-continuous ones, whose arcs are smaller.
    for (continuity, arc, (command, mut params, ends)) in
        [("g1", 5.0), ("g2", 5.0 * arc_with_lead_ins().0)].into_iter().flat_map(|(continuity, arc)| {
            [
                ("sketch.slot.center_to_center", json!({"p0":["-L/4",0],"p1":["L/4",0],"width":"2*r"}), false),
                ("sketch.slot.overall", json!({"p0":["-L/2",0],"p1":["L/2",0],"width":"2*r"}), true),
                ("sketch.slot.center_point", json!({"center":["L/8",0],"end":["L/8 + L/4","1 mm"],"width":"2*r"}), false),
            ]
            .map(|case| (continuity, arc, case))
        })
    {
        let mut s = session_with_l();
        params["continuity"] = json!(continuity);
        let out = run(&mut s, command, params);
        // Every point it was given is fixed, the width is driven: nothing is left free.
        assert_eq!(clean_solve(&s).dof, 0, "{command}: {out}");
        for l in [40.0, 60.0] {
            assert_eq!(run(&mut s, "parameters.change", json!({"name":"L","expression":format!("{l} mm")}))["errors"], json!([]), "{command}");
            let (c0, c1) = slot_at(&s, &out);
            let (want0, want1) = match command {
                "sketch.slot.center_to_center" => (Vec2::new(-l / 4.0, 0.0), Vec2::new(l / 4.0, 0.0)),
                // The caps' centres are their radius inside the overall ends: half the width (5), or
                // what the lead-ins leave of it.
                "sketch.slot.overall" => (Vec2::new(-l / 2.0 + arc, 0.0), Vec2::new(l / 2.0 - arc, 0.0)),
                // The end's cap at `end`, the other its mirror image through `center`.
                _ => (Vec2::new(l / 8.0 - l / 4.0, -1.0), Vec2::new(l / 8.0 + l / 4.0, 1.0)),
            };
            near(c0, want0, &format!("{command} at L = {l}: the p0 cap"));
            near(c1, want1, &format!("{command} at L = {l}: the p1 cap"));
            near(point_at(&s, &out["middle"]), (want0 + want1) * 0.5, &format!("{command} at L = {l}: the middle"));
            if ends {
                // An overall end is a point of its own, on its cap and the slot's centre line.
                let sk = sketch(&s);
                for want in [Vec2::new(-l / 2.0, 0.0), Vec2::new(l / 2.0, 0.0)] {
                    assert!(sk.points.iter().any(|q| q.fixed && q.pos.dist(want) < 1e-6), "{command} at L = {l}: no end at {want:?}");
                }
            }
        }
    }
    for command in ["sketch.polygon.inscribed", "sketch.polygon.circumscribed"] {
        let mut s = session_with_l();
        let out = run(&mut s, command, json!({"center":["L/4","L/8"],"radius":10,"sides":6}));
        let support = out["support_circle"].as_str().unwrap().to_string();
        let centre = |s: &Session| {
            let sk = sketch(s);
            let solidcraft_sketch::CurveKind::Circle { c, .. } = sk.curves[sk.curve_index(&support).unwrap()].kind else { panic!("{out}: a circle") };
            sk.point(c).unwrap()
        };
        for l in [40.0, 80.0] {
            assert_eq!(run(&mut s, "parameters.change", json!({"name":"L","expression":format!("{l} mm")}))["errors"], json!([]), "{command}");
            near(centre(&s), Vec2::new(l / 4.0, l / 8.0), &format!("{command} at L = {l}: the centre"));
        }
    }
    // A two-point circle's diameter ends: the circle is fully placed, and its centre and radius
    // follow the parameter.
    let mut s = session_with_l();
    let out = run(&mut s, "sketch.circle.two_point", json!({"p0":["-L/4",0],"p1":["L/4","L/8"]}));
    assert_eq!(clean_solve(&s).dof, 0, "sketch.circle.two_point: {out}");
    let circle = out["curves"][0].as_str().unwrap().to_string();
    for l in [40.0, 80.0] {
        assert_eq!(
            run(&mut s, "parameters.change", json!({"name":"L","expression":format!("{l} mm")}))["errors"],
            json!([]),
            "sketch.circle.two_point"
        );
        let sk = sketch(&s);
        let solidcraft_sketch::CurveKind::Circle { c, r } = sk.curves[sk.curve_index(&circle).unwrap()].kind else { panic!("{out}: a circle") };
        let (a, b) = (Vec2::new(-l / 4.0, 0.0), Vec2::new(l / 4.0, l / 8.0));
        near(sk.point(c).unwrap(), (a + b) * 0.5, &format!("sketch.circle.two_point at L = {l}: the centre"));
        assert!((r - a.dist(b) / 2.0).abs() < 1e-6, "sketch.circle.two_point at L = {l}: radius {r}");
    }
    // A point typed with plain numbers ("10" names no parameter) is drawn as before: nothing is
    // placed by expressions.
    let mut s = session_with_l();
    run(&mut s, "sketch.slot.center_to_center", json!({"p0":[-10,0],"p1":["10",0],"width":4}));
    assert!(sketch(&s).points.iter().all(|q| q.exprs.is_none()));
    // An expression that can't be read is refused in its own words, before anything is drawn.
    let mut s = session_with_l();
    let error = s.execute("sketch.slot.center_to_center", &json!({"p0":["-nope/4",0],"p1":[10,0],"width":4})).unwrap_err().to_string();
    assert!(error.contains("nope"), "{error}");
}

/// A point the typed points hold, not typed itself, is not joined to a point it is first drawn
/// on: a two-point circle's centre, a circumscribed polygon's second centre and a centre-point
/// slot's far cap, each drawn on the origin, follow the parameter off it.
#[test]
fn points_held_by_typed_points_are_not_joined_to_where_they_start() {
    let mut failures = Vec::new();
    for (command, params, want) in [
        // the centre, midway between the ends, starts on the origin with L = 10
        ("sketch.circle.two_point", json!({"p0":["L - 30 mm",0],"p1":["L + 10 mm",0]}), vec![-10.0]),
        // the support circle and the circle through the corners, concentric at L - 10
        ("sketch.polygon.circumscribed", json!({"center":["L - 10 mm",0],"radius":10,"sides":6}), vec![-10.0]),
        // the far cap mirrors the end through the centre: at L - 10
        ("sketch.slot.center_point", json!({"center":["L",0],"end":["L + 10 mm",0],"width":4}), vec![-10.0, 10.0]),
    ] {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name":"L","expression":"10 mm"}));
        run(&mut s, "sketch.create", json!({"plane":"XY"}));
        run(&mut s, command, params);
        let errors = run(&mut s, "parameters.change", json!({"name":"L","expression":"15 mm"}))["errors"].clone();
        if errors != json!([]) {
            failures.push(format!("{command}: {errors}"));
            continue;
        }
        // the centres of every circle and arc the shape drew, each on the x axis
        let sk = sketch(&s);
        let mut got: Vec<f64> = sk
            .curves
            .iter()
            .filter_map(|c| match c.kind {
                solidcraft_sketch::CurveKind::Circle { c, .. } | solidcraft_sketch::CurveKind::Arc { c, .. } => sk.point(c),
                _ => None,
            })
            .map(|p| if p.y.abs() < 1e-6 { p.x } else { f64::NAN })
            .collect();
        got.sort_by(f64::total_cmp);
        got.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
        let want: Vec<f64> = want.iter().map(|x| x + 15.0).collect();
        if got.len() != want.len() || got.iter().zip(&want).any(|(g, w)| !((g - w).abs() < 1e-6)) {
            failures.push(format!("{command}: centres {got:?}, want {want:?}"));
            continue;
        }
        clean_solve(&s);
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// #35713: an Overall Slot drawn with plain coordinates keeps points at its outer ends and spans
/// its construction centre line between them through both arc centres, while Center to Center
/// Slot keeps its centre line between the arc centres with no outer end points.
#[test]
fn overall_slot_keeps_outer_end_points_and_overall_centre_line() {
    use solidcraft_kernel::api::record::Vec2;
    use solidcraft_sketch::CurveKind;

    let near = |a: Vec2, b: Vec2| (a.x - b.x).abs() < 1e-6 && (a.y - b.y).abs() < 1e-6;
    let span_sq = |a: Vec2, b: Vec2| {
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        dx * dx + dy * dy
    };

    let mut s = session();
    let out = run(&mut s, "sketch.slot.overall", json!({"p0":[10,20],"p1":[50,50],"width":10,"connect":false}));
    assert_eq!(clean_solve(&s).dof, 5, "overall slot free dof: {out}");
    let sk = sketch(&s);
    let axis = sk.curve_index(out["centre_line"].as_str().unwrap()).unwrap();
    assert!(sk.curves[axis].construction);
    let CurveKind::Line { a: ax0, b: ax1 } = sk.curves[axis].kind else { panic!("expected centre line") };
    // Exact 3-4-5 triangle: (10, 20) to (50, 50) has delta (40, 30), length 50, radius 5 ->
    // cap centres sit 5 * (0.8, 0.6) = (4, 3) inside the ends: (14, 23) and (46, 47).
    assert!(near(sk.point(ax0).unwrap(), Vec2::new(10.0, 20.0)));
    assert!(near(sk.point(ax1).unwrap(), Vec2::new(50.0, 50.0)));
    assert!(near(point_at(&s, &out["middle"]), Vec2::new(30.0, 35.0)));
    let curves = out["curves"].as_array().unwrap();
    let a1 = sk.curve_index(curves[1].as_str().unwrap()).unwrap();
    let a0 = sk.curve_index(curves[3].as_str().unwrap()).unwrap();
    let (CurveKind::Arc { c: k1, .. }, CurveKind::Arc { c: k0, .. }) = (&sk.curves[a1].kind, &sk.curves[a0].kind) else {
        panic!("expected slot cap arcs");
    };
    let (k1, k0) = (*k1, *k0);
    assert!(near(sk.point(k0).unwrap(), Vec2::new(14.0, 23.0)));
    assert!(near(sk.point(k1).unwrap(), Vec2::new(46.0, 47.0)));
    for (end, cap) in [(ax0, a0), (ax1, a1)] {
        assert!(sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Midpoint { p, l } if p == end && l == cap)));
    }

    // Dimensioning the width and centre line sets the overall length while keeping the straight sides at 80 - 10 = 70.
    let centre_line = out["centre_line"].as_str().unwrap().to_string();
    run(&mut s, "sketch.dimension", json!({"entities":[curves[1]],"type":"diameter","value":10}));
    run(&mut s, "sketch.dimension", json!({"entities":[centre_line],"value":80}));
    assert_eq!(clean_solve(&s).dof, 3);
    let sk = sketch(&s);
    assert!((span_sq(sk.point(ax0).unwrap(), sk.point(ax1).unwrap()) - 80.0 * 80.0).abs() < 1e-4);
    let l1 = sk.curve_index(curves[0].as_str().unwrap()).unwrap();
    let CurveKind::Line { a: s0, b: s1 } = sk.curves[l1].kind else { panic!("expected side line") };
    assert!((span_sq(sk.point(s0).unwrap(), sk.point(s1).unwrap()) - 70.0 * 70.0).abs() < 1e-4);

    // Undo and redo preserve the outer end points and overall centre line.
    let accepted = sketch(&s).clone();
    for _ in 0..3 {
        run(&mut s, "edit.undo", json!({}));
    }
    assert!(sketch(&s).curves.is_empty());
    for _ in 0..3 {
        run(&mut s, "edit.redo", json!({}));
    }
    assert_eq!(sketch(&s), accepted);

    // Fixing the slot outline pins both outer ends at their cap arc midpoints, so dragging an
    // outer end toward the inner intersection (10, 0) cannot flip it off (0, 0).
    let mut s = session();
    let out = run(&mut s, "sketch.slot.overall", json!({"p0":[0,0],"p1":[40,0],"width":10,"connect":false}));
    let curves = out["curves"].clone();
    run(&mut s, "sketch.constraint.fix", json!({"entities": curves}));
    let end_id = {
        let sk = sketch(&s);
        let axis = sk.curve_index(out["centre_line"].as_str().unwrap()).unwrap();
        let CurveKind::Line { a: ax0, .. } = sk.curves[axis].kind else { panic!("expected centre line") };
        sk.points[ax0].id.clone()
    };
    let _ = s.execute("sketch.drag", &json!({"entity": end_id, "from": [0, 0], "to": [10, 0]}));
    let sk = sketch(&s);
    let ax0 = sk.resolve_point(&end_id).unwrap();
    assert!(near(sk.point(ax0).unwrap(), Vec2::new(0.0, 0.0)));

    // Starting at the origin with `connect: true` makes the outer end coincident with the origin
    // (the origin is protected from merges).
    let mut s = session();
    let out = run(&mut s, "sketch.slot.overall", json!({"p0":[0,0],"p1":[40,0],"width":10}));
    let sk = sketch(&s);
    let axis = sk.curve_index(out["centre_line"].as_str().unwrap()).unwrap();
    let CurveKind::Line { a: ax0, b: ax1 } = sk.curves[axis].kind else { panic!("expected centre line") };
    assert!(near(sk.point(ax0).unwrap(), Vec2::ZERO));
    assert!(sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Coincident { p, q } if (p == 0 && q == ax0) || (p == ax0 && q == 0))));
    assert!(near(sk.point(ax1).unwrap(), Vec2::new(40.0, 0.0)));
    assert_eq!(clean_solve(&s).dof, 3);

    // Center to Center Slot keeps its construction line between the arc centres without extra end points.
    let mut s = session();
    let out = run(&mut s, "sketch.slot.center_to_center", json!({"p0":[10,0],"p1":[50,0],"width":10,"connect":false}));
    let sk = sketch(&s);
    let axis = sk.curve_index(out["centre_line"].as_str().unwrap()).unwrap();
    let CurveKind::Line { a: ax0, b: ax1 } = sk.curves[axis].kind else { panic!("expected centre line") };
    assert!(near(sk.point(ax0).unwrap(), Vec2::new(10.0, 0.0)));
    assert!(near(sk.point(ax1).unwrap(), Vec2::new(50.0, 0.0)));
    assert_eq!(out["created"]["points"].as_array().unwrap().len(), 7);
}
