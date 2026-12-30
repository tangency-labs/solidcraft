//! A sketch tool's click that moves on the way (#2448): egui takes a press that moves past its
//! click distance as a drag, which the tools dropped, so a hand that moved while clicking placed
//! nothing.

use crate::scenario::Harness;
use serde_json::json;
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::sketch::CurveKind;

fn harness(command: &str) -> Harness {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.cam.distance = 120.0;
    h.settle();
    h.step(&json!({"start":command})).unwrap();
    h
}

/// Press on sketch point `at`, drift `dx` screen points right and let go.
fn moving_click(h: &mut Harness, at: [f64; 2], dx: f64) {
    let p = h.call("ui.at", json!({"sketch":at}))["result"].clone();
    let (x, y) = (p[0].as_f64().unwrap(), p[1].as_f64().unwrap());
    h.call("ui.drag", json!({"x0":x,"y0":y,"x1":x + dx,"y1":y,"steps":4}));
}

fn curves(h: &Harness) -> usize {
    let sid = h.app.session.active_sketch.unwrap();
    h.app.session.model.state().sketch(sid).unwrap().sketch.curves.len()
}

#[test]
fn line_inference_can_be_switched_off_without_losing_point_snaps() {
    use solidcraft_engine::sketch::ConstraintKind;

    let mut h = harness("sketch.line");
    h.app.run("sketch.line", json!({"points":[[-30,12],[0,-18],[30,12]],"construction":true})).unwrap();
    h.settle();
    assert!(h.app.preferences.sketch_infer_constraints);
    let toggle = json!({"click":{"handle":"sketch_palette:toggle:infer_constraints"}});
    h.step(&toggle).unwrap();
    assert!(!h.app.preferences.sketch_infer_constraints);
    let mut other = crate::SolveApp::new(solidcraft_engine::Session::default(), Default::default());
    other.load_prefs(&h.app.prefs());
    assert!(!other.preferences.sketch_infer_constraints);

    click_at(&mut h, [-29.8, 12.2]);
    click_at(&mut h, [30.2, 11.8]);
    let sk = sketch(&h);
    assert_eq!(sk.curves.len(), 3);
    assert_eq!(sk.points.len(), 4, "only the origin and three original points");
    assert_eq!(sk.resolve_point("l3.start"), sk.resolve_point("l1.start"));
    assert_eq!(sk.resolve_point("l3.end"), sk.resolve_point("l2.end"));
    assert!(sk.constraints.is_empty(), "{:?}", sk.constraints);

    h.step(&toggle).unwrap();
    click_at(&mut h, [30.0, -12.0]);
    assert!(sketch(&h).constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Vertical { .. })));
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(curves(&h), 3);
    assert!(sketch(&h).constraints.is_empty());
}

#[test]
fn line_without_inference_snaps_to_a_curve_without_keeping_the_parallel_guide() {
    use solidcraft_engine::sketch::ConstraintKind;

    let mut h = harness("sketch.line");
    h.app.run("sketch.line", json!({"points":[[0,10],[20,20]]})).unwrap();
    h.app.run("sketch.line", json!({"points":[[30,-10],[30,30]]})).unwrap();
    h.call("ui.prefs", json!({"sketch_infer_constraints":false}));
    click_at(&mut h, [0.0, 0.0]);
    click_at(&mut h, [30.1, 15.1]);
    let sk = sketch(&h);
    assert!(sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::PointOnCurve { .. })));
    assert!(!sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Parallel { .. })));
}

#[test]
fn planar_line_respects_inference_with_3d_sketch_enabled() {
    use solidcraft_engine::sketch::ConstraintKind;

    for infer in [false, true] {
        let mut h = harness("sketch.line");
        h.app.run("sketch.options", json!({"sketch_3d":true})).unwrap();
        h.app.preferences.sketch_infer_constraints = infer;
        h.call("ui.view", json!({"view":"top"}));
        h.settle();
        click_at(&mut h, [-20.0, 10.0]);
        click_at(&mut h, [20.0, 10.0]);
        let sk = sketch(&h);
        assert_eq!(sk.curves.len(), 1);
        assert_eq!(sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Horizontal { .. })), infer);
        h.step(&json!({"key":"Escape"})).unwrap();
    }
}

#[test]
fn clicks_that_move_place_their_points() {
    for (command, points, finish) in [
        ("sketch.slot.center_to_center", vec![[-20.0, 0.0], [20.0, 0.0], [0.0, 8.0]], None),
        ("sketch.line", vec![[-20.0, 0.0], [20.0, 5.0]], Some("Escape")),
        ("sketch.arc.three_point", vec![[-20.0, 0.0], [20.0, 0.0], [0.0, 10.0]], None),
        ("sketch.rectangle.three_point", vec![[-20.0, 0.0], [20.0, 0.0], [20.0, 10.0]], None),
        ("sketch.circle.three_point", vec![[-20.0, 0.0], [20.0, 0.0], [0.0, 20.0]], None),
        ("sketch.ellipse", vec![[0.0, 0.0], [25.0, 0.0], [0.0, 10.0]], None),
        ("sketch.spline.fit_point", vec![[-20.0, 0.0], [0.0, 10.0], [20.0, 0.0]], Some("right")),
    ] {
        let mut h = harness(command);
        for at in &points {
            moving_click(&mut h, *at, 12.0);
        }
        match finish {
            Some("right") => {
                let p = h.call("ui.at", json!({"sketch":points[points.len() - 1]}))["result"].clone();
                h.call("ui.click", json!({"x":p[0],"y":p[1],"button":"right"}));
            }
            Some(key) => h.step(&json!({"key":key})).unwrap(),
            None => {}
        }
        h.settle();
        assert!(curves(&h) > 0, "{command}: nothing drawn; {:?} {:?}", h.app.tool, h.app.status);
        // The points went where the button was pressed: the first one is at its spot.
        let sid = h.app.session.active_sketch.unwrap();
        let sk = h.app.session.model.state().sketch(sid).unwrap().sketch.clone();
        let first = cad_values::Vec2::new(points[0][0], points[0][1]);
        // (A three-point circle keeps only its centre: through all three, its radius is 20.)
        let through = sk.curves.iter().any(|c| matches!(c.kind, CurveKind::Circle { r, .. } if (r - 20.0).abs() < 0.5));
        assert!(sk.points.iter().any(|p| (p.pos - first).len() < 0.5) || through, "{command}: no point at {first:?}");
    }
}

#[test]
fn a_short_drag_starts_a_rectangle_circle_or_polygon_by_clicks() {
    for (command, second, count) in [
        ("sketch.rectangle.two_point", [20.0, 10.0], 4),
        ("sketch.rectangle.center", [20.0, 10.0], 6),
        ("sketch.circle.center", [15.0, 0.0], 1),
        ("sketch.polygon.inscribed", [15.0, 0.0], 7),
    ] {
        let mut h = harness(command);
        // A press that moves 12 points (past egui's click distance, short of a drawn shape) is
        // the first point, not a sliver of a shape.
        moving_click(&mut h, [0.0, 0.0], 12.0);
        h.settle();
        assert_eq!(curves(&h), 0, "{command}: a short drag drew a shape");
        assert_eq!(h.app.tool.as_ref().unwrap().pts.len(), 1, "{command}");
        moving_click(&mut h, second, 12.0);
        h.settle();
        assert_eq!(curves(&h), count, "{command}: {:?}", h.app.status);
        let sid = h.app.session.active_sketch.unwrap();
        let sk = h.app.session.model.state().sketch(sid).unwrap().sketch.clone();
        let far = cad_values::Vec2::new(second[0], second[1]);
        let circle = |c: &solidcraft_engine::sketch::Curve| matches!(c.kind, CurveKind::Circle { r, .. } if (r - far.len()).abs() < 0.5);
        let on_shape = sk.points.iter().any(|p| (p.pos - far).len() < 0.5) || sk.curves.iter().any(circle);
        assert!(on_shape, "{command}: the second click wasn't where it was pressed");
    }
}

/// Press at sketch point `from`, drag to `to` and let go.
fn drag(h: &mut Harness, from: [f64; 2], to: [f64; 2]) {
    let a = h.call("ui.at", json!({"sketch":from}))["result"].clone();
    let b = h.call("ui.at", json!({"sketch":to}))["result"].clone();
    h.call("ui.drag", json!({"x0":a[0],"y0":a[1],"x1":b[0],"y1":b[1],"steps":8}));
    h.settle();
}

/// The lines of the sketch being edited, end to end.
fn lines(h: &Harness) -> Vec<[cad_values::Vec2; 2]> {
    let sid = h.app.session.active_sketch.unwrap();
    let sk = h.app.session.model.state().sketch(sid).unwrap().sketch.clone();
    (0..sk.curves.len())
        .filter_map(|i| match sk.shape(i) {
            Some(solidcraft_engine::sketch::Shape::Line { a, b }) => Some([a, b]),
            _ => None,
        })
        .collect()
}

/// #7247: with Preferences › Sketch › Press and drag draws one line, a press, a drag and the
/// release draw one line from the press to the release and end there; the next drag starts a
/// new line, snapping to the first one's end as a click does, and a drag that ends close to
/// horizontal lines up as a click does. Clicks still chain, and a short drag is still a click.
#[test]
fn a_line_drag_draws_one_line_with_the_preference() {
    let mut h = harness("sketch.line");
    h.call("ui.prefs", json!({"line_drag_draws_one": true}));
    drag(&mut h, [-20.0, 0.0], [20.0, 10.0]);
    let drawn = lines(&h);
    assert_eq!(drawn.len(), 1, "one line: {:?}", h.app.status);
    let near = |p: cad_values::Vec2, q: [f64; 2]| (p - cad_values::Vec2::new(q[0], q[1])).len() < 0.5;
    assert!(near(drawn[0][0], [-20.0, 0.0]) && near(drawn[0][1], [20.0, 10.0]), "from the press to the release: {drawn:?}");
    let tool = h.app.tool.as_ref().expect("the Line tool stays on");
    assert_eq!((tool.cmd, tool.pts.len()), ("sketch.line", 0), "no chain goes on from the line's end");
    // The next drag starts on the first line's end (a little off it) and snaps there.
    drag(&mut h, [20.3, 10.2], [20.0, 30.0]);
    let drawn = lines(&h);
    assert_eq!(drawn.len(), 2);
    assert!((drawn[1][0] - drawn[0][1]).len() < 1e-9, "the press snapped to the end: {drawn:?}");
    let sid = h.app.session.active_sketch.unwrap();
    let sk = h.app.session.model.state().sketch(sid).unwrap().sketch.clone();
    assert!(
        sk.constraints.iter().any(|c| matches!(c.kind, solidcraft_engine::sketch::ConstraintKind::Vertical { .. })),
        "the nearly vertical drag lined up as a click does: {:?}",
        sk.constraints
    );
    assert_eq!(h.app.tool.as_ref().map(|t| t.pts.len()), Some(0));
    // A short drag is still a click: the chain starts where it was pressed, and clicks go on.
    moving_click(&mut h, [-20.0, -20.0], 12.0);
    assert_eq!(lines(&h).len(), 2, "a short drag drew nothing");
    assert_eq!(h.app.tool.as_ref().map(|t| t.pts.len()), Some(1));
    for at in [[0.0, -25.0], [20.0, -20.0]] {
        let p = h.call("ui.at", json!({"sketch":at}))["result"].clone();
        h.call("ui.click", json!({"x":p[0],"y":p[1]}));
        h.settle();
    }
    assert_eq!(lines(&h).len(), 4, "clicks chain as before");
    assert_eq!(h.app.tool.as_ref().map(|t| t.pts.len()), Some(1), "the chain is still open");
}

/// Off, as by default, a drag in the Line tool is a click that moved on the way (#2448): the
/// chain's first point goes where it is let go (a drag this long is no drift), and nothing is
/// drawn yet.
#[test]
fn without_the_preference_a_line_drag_is_a_click_where_it_is_let_go() {
    let mut h = harness("sketch.line");
    assert!(!h.app.preferences.line_drag_draws_one, "off by default");
    drag(&mut h, [-20.0, 0.0], [20.0, 10.0]);
    assert!(lines(&h).is_empty());
    let tool = h.app.tool.as_ref().unwrap();
    assert_eq!(tool.pts.len(), 1);
    assert!((tool.pts[0].0 - cad_values::Vec2::new(20.0, 10.0)).len() < 0.5, "{:?}", tool.pts);
}

/// A sketch with a line from (-30, -20) to (10, 15), for its end (10, 15) to be clicked on.
fn with_a_point(command: &str) -> Harness {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[-30, -20], [10, 15]],"connect":false,"infer":false})).unwrap();
    h.app.cam.distance = 120.0;
    h.settle();
    h.step(&json!({"start":command})).unwrap();
    h
}

/// The screen point of sketch point `at`.
fn screen(h: &mut Harness, at: [f64; 2]) -> (f64, f64) {
    let p = h.call("ui.at", json!({"sketch":at}))["result"].clone();
    (p[0].as_f64().unwrap(), p[1].as_f64().unwrap())
}

/// The point the tool's first click placed, and the sketch point it took, if any.
fn first_point(h: &Harness) -> Option<(cad_values::Vec2, Option<String>)> {
    h.app.tool.as_ref().and_then(|t| t.pts.first().cloned())
}

/// #35751: the drawing tools' first click, pressed exactly on an existing sketch point and let
/// go after the hand drifted 4 points each way (still a click to egui), 10 (a drag to egui), or
/// 16 (short of a drawn shape's drag, 24): it takes that point, as a still click does, not the
/// place it was let go. A still click where the 16-point drift lets go misses the point, so the
/// release could not have taken it.
#[test]
fn a_click_that_drifts_off_an_existing_point_still_takes_the_point() {
    let on = [10.0, 15.0];
    for command in [
        "sketch.line",
        "sketch.circle.center",
        "sketch.rectangle.two_point",
        "sketch.arc.three_point",
        "sketch.arc.center_point",
        "sketch.slot.center_to_center",
    ] {
        let mut still = with_a_point(command);
        let (x, y) = screen(&mut still, on);
        still.call("ui.click", json!({"x":x,"y":y}));
        still.settle();
        let clicked = first_point(&still).unwrap_or_else(|| panic!("{command}: a still click placed nothing"));
        assert!(clicked.0.dist(cad_values::Vec2::new(on[0], on[1])) < 1e-9, "{command}: {clicked:?}");
        assert!(clicked.1.is_some(), "{command}: a still click takes the existing point: {clicked:?}");
        let mut off = with_a_point(command);
        off.call("ui.click", json!({"x":x + 16.0,"y":y + 16.0}));
        off.settle();
        let missed = first_point(&off).unwrap_or_else(|| panic!("{command}: a still click 16 points off placed nothing"));
        assert_ne!(missed, clicked, "{command}: a click 16 points off misses the point");
        for drift in [4.0, 10.0, 16.0] {
            let mut h = with_a_point(command);
            let (x, y) = screen(&mut h, on);
            h.call("ui.drag", json!({"x0":x,"y0":y,"x1":x + drift,"y1":y + drift,"steps":4}));
            h.settle();
            assert_eq!(curves(&h), 1, "{command}, {drift}: nothing is drawn yet");
            assert_eq!(h.app.tool.as_ref().map(|t| t.pts.len()), Some(1), "{command}, {drift}: {:?}", h.app.status);
            assert_eq!(first_point(&h), Some(clicked.clone()), "{command}, drifted {drift} points: the point the press was on");
        }
    }
}

/// #35751: on empty space a drifting click places its point where it was pressed, where a still
/// click there places it, not where it was let go. Snap is off, so a few points of drift are a
/// different place, not the same grid point.
#[test]
fn a_click_that_drifts_on_empty_space_lands_where_it_was_pressed() {
    let press = [-12.0, 22.0];
    for command in ["sketch.line", "sketch.circle.center", "sketch.arc.three_point"] {
        let unsnapped = |h: &mut Harness| {
            h.app.run("sketch.options", json!({"snap": false})).unwrap();
            h.settle();
        };
        let still_at = |dx: f64, dy: f64| {
            let mut h = with_a_point(command);
            unsnapped(&mut h);
            let (x, y) = screen(&mut h, press);
            h.call("ui.click", json!({"x":x + dx,"y":y + dy}));
            h.settle();
            first_point(&h).unwrap_or_else(|| panic!("{command}: a still click placed nothing"))
        };
        let at_press = still_at(0.0, 0.0);
        for drift in [4.0, 10.0] {
            let at_release = still_at(drift, -drift);
            assert!(at_press.0.dist(at_release.0) > 1e-3, "{command}, {drift}: the two places differ");
            let mut h = with_a_point(command);
            unsnapped(&mut h);
            let (x, y) = screen(&mut h, press);
            h.call("ui.drag", json!({"x0":x,"y0":y,"x1":x + drift,"y1":y - drift,"steps":4}));
            h.settle();
            assert_eq!(first_point(&h), Some(at_press.clone()), "{command}, drifted {drift} points");
        }
    }
}

/// #35751: a long, deliberate drag from an existing point still draws from it: a circle and a
/// rectangle drawn out from it (#1630), and a line with "Press and drag draws one line" (#7247).
#[test]
fn a_long_drag_from_an_existing_point_still_draws_the_shape_from_it() {
    for (command, line_drag, drawn) in [("sketch.circle.center", false, 1), ("sketch.rectangle.two_point", false, 4), ("sketch.line", true, 1)] {
        let mut h = with_a_point(command);
        h.app.preferences.line_drag_draws_one = line_drag;
        let (x, y) = screen(&mut h, [10.0, 15.0]);
        h.call("ui.drag", json!({"x0":x,"y0":y,"x1":x + 60.0,"y1":y + 40.0,"steps":8}));
        h.settle();
        assert_eq!(curves(&h), 1 + drawn, "{command}: {:?}", h.app.status);
        let sk = sketch(&h);
        let on = cad_values::Vec2::new(10.0, 15.0);
        let from_it = (1..sk.curves.len()).any(|i| match sk.shape(i) {
            Some(solidcraft_engine::sketch::Shape::Line { a, b }) => a.dist(on) < 1e-6 || b.dist(on) < 1e-6,
            _ => matches!(sk.curves[i].kind, CurveKind::Circle { c, .. } if sk.point(c).is_some_and(|p| p.dist(on) < 1e-6)),
        });
        assert!(from_it, "{command}: drawn from the existing point: {:?}", sk.curves);
        assert_eq!(h.app.tool.as_ref().map(|t| t.pts.len()), Some(0), "{command}: the drag drew the whole shape");
    }
}

/// The preference saves, and the Sketch page's checkbox, Restore Defaults and Cancel treat it as
/// the page's own.
#[test]
fn the_line_drag_preference_saves_and_follows_the_sketch_page() {
    use crate::prefs::control;
    let mut h = Harness::new();
    h.call("ui.prefs", json!({"open": "Sketch"}));
    h.frames(4);
    crate::prefs::reveal_preference(&mut h, "prefs:line_drag_draws_one");
    h.step(&json!({"click":{"handle":"prefs:line_drag_draws_one"}})).unwrap();
    h.frames(2);
    assert!(h.app.preferences.line_drag_draws_one, "the checkbox turns it on");
    control(&mut h.app, &json!({"button": "apply"})).unwrap();
    let mut other = crate::SolveApp::new(solidcraft_engine::Session::default(), Default::default());
    other.load_prefs(&h.app.prefs());
    assert!(other.preferences.line_drag_draws_one, "saved");
    control(&mut h.app, &json!({"button": "defaults"})).unwrap();
    assert!(!h.app.preferences.line_drag_draws_one);
    control(&mut h.app, &json!({"button": "cancel"})).unwrap();
    assert!(h.app.preferences.line_drag_draws_one);
}

// ---- Press and drag on the Line chain's last point draws a tangent arc ----

/// Press on sketch point `from`, drag to `to` and let go.
fn drag_on(h: &mut Harness, from: [f64; 2], to: [f64; 2]) {
    let a = h.call("ui.at", json!({"sketch":from}))["result"].clone();
    let b = h.call("ui.at", json!({"sketch":to}))["result"].clone();
    h.call("ui.drag", json!({"x0":a[0],"y0":a[1],"x1":b[0],"y1":b[1],"steps":8}));
    h.frames(2);
}

/// The sweep of the arc last drawn, in radians, unsigned.
fn last_arc_sweep(sk: &solidcraft_engine::sketch::Sketch) -> f64 {
    let (index, _) = sk.curves.iter().enumerate().rfind(|(_, c)| matches!(c.kind, CurveKind::Arc { .. })).expect("an arc");
    match sk.shape(index) {
        Some(solidcraft_engine::sketch::Shape::Round { sweep, .. }) => sweep.abs(),
        other => panic!("not an arc: {other:?}"),
    }
}

#[test]
fn a_press_and_drag_on_the_last_point_draws_a_tangent_arc_and_goes_back_to_lines() {
    // Out of the box: no preference asks for it.
    let mut h = chain_with_a_line(false);
    let undo_before = h.app.session.undo.len();
    drag_on(&mut h, [0.0, 0.0], [10.0, 10.0]);
    assert_eq!(curves(&h), 2, "{:?}", h.app.status);
    // The line runs along +X into (0, 0): the tangent arc to (10, 10) has its centre on the
    // normal there, (0, 10), at radius 10, a quarter turn leaving along +X.
    let sk = sketch(&h);
    let (centre, radius, start, end) = last_arc(&sk);
    assert!(centre.dist(cad_values::Vec2::new(0.0, 10.0)) < 1e-6, "centre {centre:?}");
    assert!((radius - 10.0).abs() < 1e-6, "radius {radius}");
    assert!(start.dist(cad_values::Vec2::ZERO) < 1e-6 && end.dist(cad_values::Vec2::new(10.0, 10.0)) < 1e-6);
    assert!((last_arc_sweep(&sk) - std::f64::consts::FRAC_PI_2).abs() < 1e-6, "a quarter turn");
    let (line, arc) = (sk.curves.first().unwrap(), sk.curves.get(1).unwrap());
    assert_eq!(sk.resolve_point(&format!("{}.end", line.id)), sk.resolve_point(&format!("{}.start", arc.id)), "on the line's own end");
    assert!(
        sk.constraints.iter().any(|c| matches!(c.kind, solidcraft_engine::sketch::ConstraintKind::Tangent { a: 0, b: 1 })),
        "tangent to the line: {:?}",
        sk.constraints
    );
    assert_eq!(h.app.session.undo.len(), undo_before + 1, "the arc is one undo step");
    // The tool is the Line tool again, its chain on at the arc's end.
    let t = h.app.tool.as_ref().expect("the Line tool stays out");
    assert_eq!((t.cmd, t.pts.len()), ("sketch.line", 1));
    assert!(t.pts[0].0.dist(cad_values::Vec2::new(10.0, 10.0)) < 1e-6, "{:?}", t.pts);
    assert!(!crate::sketch_line_arc::in_arc_mode(t));

    // A click is a line from there.
    click_at(&mut h, [10.0, 30.0]);
    assert_eq!(curves(&h), 3, "{:?}", h.app.status);
    let sk = sketch(&h);
    let (arc, next) = (sk.curves.get(1).unwrap(), sk.curves.get(2).unwrap());
    assert!(matches!(next.kind, CurveKind::Line { .. }));
    assert_eq!(sk.resolve_point(&format!("{}.end", arc.id)), sk.resolve_point(&format!("{}.start", next.id)), "from the arc's end");

    // A drag that starts away from the last point is still a click that moved on the way (#2448).
    moving_click(&mut h, [30.0, 30.0], 12.0);
    assert_eq!(curves(&h), 4, "{:?}", h.app.status);
    assert!(matches!(sketch(&h).curves[3].kind, CurveKind::Line { .. }), "a line");
    assert_eq!(tool(&h), Some("sketch.line"));
}

/// Whether the arc `arc` leaves its as-drawn start running along `dir`: the radius there is
/// square to `dir` and the arc turns the way `dir` points, not back against it.
fn arc_leaves_along(sk: &solidcraft_engine::sketch::Sketch, arc: &str, dir: cad_values::Vec2) -> bool {
    let i = sk.curve_index(arc).unwrap();
    let curve = &sk.curves[i];
    let CurveKind::Arc { c, a, b } = curve.kind else { return false };
    let (centre, start) = (sk.point(c).unwrap(), sk.point(if curve.reversed { b } else { a }).unwrap());
    let r = start - centre;
    // Counter-clockwise the arc leaves along r turned left; drawn clockwise, along r turned right.
    let leaving = if curve.reversed { cad_values::Vec2::new(r.y, -r.x) } else { cad_values::Vec2::new(-r.y, r.x) };
    let leaving = leaving * (1.0 / r.len());
    leaving.dist(dir) < 1e-6
}

fn tangent_between(sk: &solidcraft_engine::sketch::Sketch, a: usize, b: usize) -> bool {
    sk.constraints
        .iter()
        .any(|c| matches!(c.kind, solidcraft_engine::sketch::ConstraintKind::Tangent { a: x, b: y } if (x, y) == (a, b) || (x, y) == (b, a)))
}

/// Arc after arc: each drag-arc leaves the last one's end running the way that arc ran there, so
/// the chain stays smooth. A line along +X into (0, 0); a drag to (10, 10) is the quarter turn
/// about (0, 10), reaching (10, 10) running +Y. From there a drag to (20, 20) leaves running +Y
/// and bends right: the quarter turn about (20, 10), an S with the first.
#[test]
fn arc_after_arc_each_is_tangent_to_the_one_before() {
    let mut h = chain_with_a_line(false);
    drag_on(&mut h, [0.0, 0.0], [10.0, 10.0]);
    drag_on(&mut h, [10.0, 10.0], [20.0, 20.0]);
    assert_eq!(curves(&h), 3, "{:?}", h.app.status);
    let sk = sketch(&h);
    let (first, second) = (sk.curves[1].id.clone(), sk.curves[2].id.clone());
    assert!(matches!(sk.curves[2].kind, CurveKind::Arc { .. }));
    let (centre, radius, start, end) = last_arc(&sk);
    assert!(centre.dist(cad_values::Vec2::new(20.0, 10.0)) < 1e-6 && (radius - 10.0).abs() < 1e-6, "centre {centre:?} radius {radius}");
    assert!(start.dist(cad_values::Vec2::new(10.0, 10.0)) < 1e-6 && end.dist(cad_values::Vec2::new(20.0, 20.0)) < 1e-6);
    assert!((last_arc_sweep(&sk) - std::f64::consts::FRAC_PI_2).abs() < 1e-6);
    // The same direction where they meet: the first ends running +Y, the second leaves running +Y.
    assert!(arc_leaves_along(&sk, &first, cad_values::Vec2::new(1.0, 0.0)), "the first leaves the line running +X");
    assert!(arc_leaves_along(&sk, &second, cad_values::Vec2::new(0.0, 1.0)), "the second leaves running +Y, as the first ran there");
    assert!(tangent_between(&sk, 1, 2), "tangent to the arc before it: {:?}", sk.constraints);
    let CurveKind::Arc { a, b, .. } = sk.curves[2].kind else { panic!("not an arc") };
    let drawn_start = if sk.curves[2].reversed { b } else { a };
    assert_eq!(sk.resolve_point(&format!("{first}.end")), Some(drawn_start), "on the first arc's own end");
    assert_eq!(tool(&h), Some("sketch.line"));
}

/// Line, arc, arc, line: both arcs tangent to what comes before them, a click between them a
/// line from the arc's end. A drag toward a place behind the last segment still carries on from
/// it, tangent, the long way round: never a cusp back against it.
#[test]
fn a_line_arc_arc_line_chain_stays_tangent_and_a_drag_behind_goes_the_long_way_round() {
    let mut h = chain_with_a_line(false);
    drag_on(&mut h, [0.0, 0.0], [10.0, 10.0]);
    // From (10, 10), running +Y: (0, 20) is up and to the left, the quarter turn about (0, 10)
    // continued; (20, 0) is behind and to the right.
    drag_on(&mut h, [10.0, 10.0], [20.0, 0.0]);
    assert_eq!(curves(&h), 3, "{:?}", h.app.status);
    let sk = sketch(&h);
    let second = sk.curves[2].id.clone();
    assert!(arc_leaves_along(&sk, &second, cad_values::Vec2::new(0.0, 1.0)), "it leaves running +Y, as the first arc ran there");
    assert!(tangent_between(&sk, 1, 2));
    // Leaving (10, 10) running +Y and bending right to (20, 0): centre (20, 10), radius 10, three
    // quarters round.
    let (centre, radius, _, end) = last_arc(&sk);
    assert!(centre.dist(cad_values::Vec2::new(20.0, 10.0)) < 1e-6 && (radius - 10.0).abs() < 1e-6, "centre {centre:?} radius {radius}");
    assert!(end.dist(cad_values::Vec2::new(20.0, 0.0)) < 1e-6);
    assert!((last_arc_sweep(&sk) - 3.0 * std::f64::consts::FRAC_PI_2).abs() < 1e-6, "the long way round");
    // A click is a line from its end.
    click_at(&mut h, [40.0, 0.0]);
    assert_eq!(curves(&h), 4, "{:?}", h.app.status);
    let sk = sketch(&h);
    assert!(matches!(sk.curves[3].kind, CurveKind::Line { .. }));
    assert_eq!(sk.resolve_point(&format!("{second}.end")), sk.resolve_point(&format!("{}.start", sk.curves[3].id)));
    assert!(tangent_between(&sk, 0, 1) && tangent_between(&sk, 1, 2), "{:?}", sk.constraints);
}

#[test]
fn esc_while_dragging_drops_the_arc_and_the_chain_goes_on() {
    use egui::{Event, Modifiers, PointerButton};
    let mut h = chain_with_a_line(false);
    let at = |h: &mut Harness, p: [f64; 2]| {
        let r = h.call("ui.at", json!({"sketch":p}))["result"].clone();
        egui::pos2(r[0].as_f64().unwrap() as f32, r[1].as_f64().unwrap() as f32)
    };
    let (a, b) = (at(&mut h, [0.0, 0.0]), at(&mut h, [10.0, 10.0]));
    let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    let esc = |pressed| Event::Key { key: egui::Key::Escape, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
    h.frame_with(vec![Event::PointerMoved(a)]);
    h.frame_with(vec![button(a, true)]);
    for k in 1..=6 {
        h.frame_with(vec![Event::PointerMoved(a + (b - a) * (k as f32 / 6.0))]);
    }
    assert!(h.app.tool.as_ref().is_some_and(crate::sketch_line_arc::in_arc_mode), "the arc follows the drag: {:?}", tool(&h));
    assert!(crate::sketch_line_arc::dragging(&h.app));
    h.frame_with(vec![esc(true)]);
    h.frame_with(vec![esc(false)]);
    assert!(!crate::sketch_line_arc::dragging(&h.app), "Esc dropped the arc");
    let t = h.app.tool.as_ref().expect("the Line tool stays out");
    assert_eq!((t.cmd, t.pts.len()), ("sketch.line", 1), "the chain is still on the line's end");
    // Letting go afterwards places nothing.
    h.frame_with(vec![Event::PointerMoved(b)]);
    h.frame_with(vec![button(b, false)]);
    h.frames(2);
    assert_eq!(curves(&h), 1, "{:?}", h.app.status);
    // The chain goes on from (0, 0) as lines.
    click_at(&mut h, [0.0, 20.0]);
    assert_eq!(curves(&h), 2, "{:?}", h.app.status);
    assert!(sketch(&h).curves.iter().all(|c| matches!(c.kind, CurveKind::Line { .. })));
    // A second Esc ends the chain as ever, and a third leaves the tool.
    h.step(&json!({"key":"Escape"})).unwrap();
    h.frames(2);
    assert_eq!(h.app.tool.as_ref().map(|t| (t.cmd, t.pts.len())), Some(("sketch.line", 0)));
    h.step(&json!({"key":"Escape"})).unwrap();
    h.frames(2);
    assert_eq!(tool(&h), None);
}

#[test]
fn letting_go_back_on_the_point_or_before_any_segment_draws_no_arc() {
    // Dragged out and brought back onto the point: no arc, and the chain is lines again.
    let mut h = chain_with_a_line(false);
    let a = h.call("ui.at", json!({"sketch":[0.0, 0.0]}))["result"].clone();
    let (x, y) = (a[0].as_f64().unwrap(), a[1].as_f64().unwrap());
    h.call("ui.drag", json!({"x0":x,"y0":y,"x1":x,"y1":y,"via":[[x + 40.0, y - 40.0]],"steps":6}));
    h.frames(2);
    assert_eq!(curves(&h), 1, "{:?}", h.app.status);
    assert_eq!(h.app.tool.as_ref().map(|t| (t.cmd, t.pts.len())), Some(("sketch.line", 1)));

    // The first point alone has nothing to be tangent to: a drag from it is a line, as before.
    let mut h = harness("sketch.line");
    click_at(&mut h, [-20.0, 0.0]);
    drag_on(&mut h, [-20.0, 0.0], [0.0, 10.0]);
    assert_eq!(curves(&h), 1, "{:?}", h.app.status);
    assert!(matches!(sketch(&h).curves[0].kind, CurveKind::Line { .. }));
}

#[test]
fn with_the_rest_switch_on_a_drag_in_arc_mode_keeps_drawing_arcs() {
    let mut h = chain_with_a_line(true);
    leave_and_rest(&mut h, [0.0, 0.0], REST);
    assert_eq!(tool(&h), Some("sketch.arc.tangent"));
    drag_on(&mut h, [0.0, 0.0], [10.0, 10.0]);
    assert_eq!(curves(&h), 2, "{:?}", h.app.status);
    assert_eq!(tool(&h), Some("sketch.arc.tangent"), "the chain was drawing arcs and still does");
    click_at(&mut h, [20.0, 0.0]);
    assert_eq!(curves(&h), 3, "{:?}", h.app.status);
    assert!(matches!(sketch(&h).curves[2].kind, CurveKind::Arc { .. }));
}

// ---- The Line tool's switch to tangent arcs and back (#9489) ----

/// The Line tool in a sketch with one segment drawn, (-20, 0) to (0, 0), the pointer on its end.
fn chain_with_a_line(on: bool) -> Harness {
    let mut h = harness("sketch.line");
    h.app.preferences.line_hover_tangent_arc = on;
    click_at(&mut h, [-20.0, 0.0]);
    click_at(&mut h, [0.0, 0.0]);
    assert_eq!(curves(&h), 1, "{:?}", h.app.status);
    h
}

/// [`chain_with_a_line`] with the Line tool's pen shake, which starts off, switched on.
fn chain_with_pen_shake(on: bool) -> Harness {
    let mut h = chain_with_a_line(on);
    h.app.preferences.line_pen_shake_tangent_arc = true;
    h
}

/// #10653: Tangent Arc's first click on a line between its ends is refused at once, with the
/// tool's hint as the error, and picks nothing; a click on the line's end starts the arc.
#[test]
fn a_tangent_arc_first_click_off_a_curves_end_is_refused_at_once() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[0,0],[20,0]],"connect":false,"infer":false})).unwrap();
    h.app.cam.distance = 120.0;
    h.settle();
    h.step(&json!({"start":"sketch.arc.tangent"})).unwrap();
    click_at(&mut h, [10.0, 0.0]);
    let refused = h.app.status.as_ref().is_some_and(|s| s.2 && s.0.contains("click the end of a line or arc"));
    assert!(refused, "{:?}", h.app.status);
    assert_eq!(h.app.tool.as_ref().map(|t| t.pts.len()), Some(0), "nothing picked");
    click_at(&mut h, [20.0, 0.0]);
    click_at(&mut h, [30.0, 10.0]);
    assert_eq!(curves(&h), 2, "{:?}", h.app.status);
    assert!(sketch(&h).curves.iter().any(|c| matches!(c.kind, CurveKind::Arc { .. })), "the arc from the line's end");
}

fn click_at(h: &mut Harness, at: [f64; 2]) {
    h.step(&json!({"move":{"sketch":at}})).unwrap();
    h.frames(2);
    h.step(&json!({"click":{"sketch":at}})).unwrap();
    h.frames(2);
}

/// A line in a sketch on an offset construction plane starts wherever the first click lands, also
/// well outside the square the plane is drawn as (#2145): the sketch plane runs on without end,
/// only its drawing stops. A 25 mm box, the plane 10 mm above its top face.
#[test]
fn a_line_on_an_offset_plane_starts_outside_the_square_the_plane_is_drawn_as() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 25, "width": 25, "height": 25})).unwrap();
    h.app.run("construct.plane.offset", json!({"base": {"face": [5, 5, 25]}, "offset": "10 mm", "name": "Shelf"})).unwrap();
    h.app.run("sketch.create", json!({"plane": "Shelf"})).unwrap();
    h.app.cam.distance = 190.0;
    h.settle();
    h.step(&json!({"start": "sketch.line"})).unwrap();
    let (start, end) = ([60.0, 20.0], [10.0, 5.0]);
    h.step(&json!({"move": {"sketch": start}})).unwrap();
    h.frames(2);
    assert!(h.app.viewport.hover.is_none(), "nothing is under the first click, not the plane nor the box: {:?}", h.app.viewport.hover);
    click_at(&mut h, start);
    click_at(&mut h, end);
    assert_eq!(curves(&h), 1, "{:?}", h.app.status);
    let sk = sketch(&h);
    let Some(solidcraft_engine::sketch::Shape::Line { a, b }) = sk.shape(0) else { panic!("a line: {:?}", sk.curves) };
    assert!(a.dist(cad_values::Vec2::new(start[0], start[1])) < 1e-6, "the line starts at the first click: {a:?}");
    assert!(b.dist(cad_values::Vec2::new(end[0], end[1])) < 1e-6, "{b:?}");
}

fn tool(h: &Harness) -> Option<&'static str> {
    h.app.tool.as_ref().map(|t| t.cmd)
}

/// Move off the point, back onto it, and rest there for `frames` frames at 60 Hz.
fn leave_and_rest(h: &mut Harness, on: [f64; 2], frames: usize) {
    h.step(&json!({"move":{"sketch":[on[0] + 15.0, on[1] + 15.0]}})).unwrap();
    h.frames(2);
    h.step(&json!({"move":{"sketch":on}})).unwrap();
    h.frames(frames);
}

/// A rest long enough for the switch: about half a second (it takes 0.35 s).
const REST: usize = 30;

fn sketch(h: &Harness) -> solidcraft_engine::sketch::Sketch {
    let sid = h.app.session.active_sketch.unwrap();
    h.app.session.model.state().sketch(sid).unwrap().sketch.clone()
}

/// The arc last drawn: centre, radius and where it starts and ends as drawn.
fn last_arc(sk: &solidcraft_engine::sketch::Sketch) -> (cad_values::Vec2, f64, cad_values::Vec2, cad_values::Vec2) {
    let (index, curve) = sk.curves.iter().enumerate().rfind(|(_, c)| matches!(c.kind, CurveKind::Arc { .. })).expect("an arc");
    let CurveKind::Arc { c, a, b } = curve.kind else { panic!("not an arc: {curve:?}") };
    let centre = sk.point(c).unwrap();
    // As drawn: a clockwise arc is stored the other way round.
    let (from, to) = if curve.reversed { (b, a) } else { (a, b) };
    let (start, end) = (sk.point(from).unwrap(), sk.point(to).unwrap());
    assert!(index > 0, "the arc follows a line");
    (centre, centre.dist(start), start, end)
}

#[test]
fn off_by_default_resting_on_the_last_point_does_nothing() {
    assert!(!crate::prefs::Prefs::default().line_hover_tangent_arc, "off by default");
    let mut h = chain_with_a_line(false);
    leave_and_rest(&mut h, [0.0, 0.0], REST * 2);
    assert_eq!(tool(&h), Some("sketch.line"), "the tool stays the Line tool");
    assert_eq!(crate::scenario::count_of("line_arc_mode_chip"), None, "and nothing shows at the cursor");
    // The next click is a line, as ever.
    click_at(&mut h, [0.0, 20.0]);
    assert_eq!(curves(&h), 2);
    assert!(sketch(&h).curves.iter().all(|c| matches!(c.kind, CurveKind::Line { .. })));
}

#[test]
fn a_rest_on_the_last_point_makes_the_next_click_a_tangent_arc_and_back_to_a_line() {
    let mut h = chain_with_a_line(true);
    leave_and_rest(&mut h, [0.0, 0.0], REST);
    assert_eq!(tool(&h), Some("sketch.arc.tangent"), "{:?}", h.app.status);
    assert_eq!(crate::scenario::count_of("line_arc_mode_chip"), Some(1.0), "the cursor says Tangent Arc");
    assert_eq!(h.app.tool.as_ref().and_then(crate::sketch_line_arc::shown_label), Some("Tangent Arc"), "in words, not a message id");

    // The line runs along +X into (0, 0): the tangent arc to (10, 10) has its centre on the
    // normal there, (0, 10), at radius 10, and leaves running along +X.
    click_at(&mut h, [10.0, 10.0]);
    assert_eq!(curves(&h), 2, "{:?}", h.app.status);
    let sk = sketch(&h);
    let (centre, radius, start, end) = last_arc(&sk);
    assert!(centre.dist(cad_values::Vec2::new(0.0, 10.0)) < 1e-6, "centre {centre:?}");
    assert!((radius - 10.0).abs() < 1e-6, "radius {radius}");
    assert!(start.dist(cad_values::Vec2::ZERO) < 1e-6 && end.dist(cad_values::Vec2::new(10.0, 10.0)) < 1e-6);
    let (line, arc) = (sk.curves.first().unwrap(), sk.curves.get(1).unwrap());
    let shared = sk.resolve_point(&format!("{}.end", line.id)) == sk.resolve_point(&format!("{}.start", arc.id));
    assert!(shared, "the arc starts on the line's own end");
    assert!(
        sk.constraints.iter().any(|c| matches!(c.kind, solidcraft_engine::sketch::ConstraintKind::Tangent { a: 0, b: 1 })),
        "tangent to the line: {:?}",
        sk.constraints
    );
    assert_eq!(tool(&h), Some("sketch.arc.tangent"), "it keeps drawing arcs until switched back");

    // The arc's end is the chain's point; the same gesture goes back to lines.
    leave_and_rest(&mut h, [10.0, 10.0], REST);
    assert_eq!(tool(&h), Some("sketch.line"), "{:?}", h.app.status);
    assert_eq!(crate::scenario::count_of("line_arc_mode_chip"), Some(2.0), "the cursor says Line");
    assert_eq!(h.app.tool.as_ref().and_then(crate::sketch_line_arc::shown_label), Some("Line"));
    click_at(&mut h, [10.0, 30.0]);
    assert_eq!(curves(&h), 3, "{:?}", h.app.status);
    let sk = sketch(&h);
    let (arc, line) = (sk.curves.get(1).unwrap(), sk.curves.get(2).unwrap());
    assert!(matches!(line.kind, CurveKind::Line { .. }));
    let shared = sk.resolve_point(&format!("{}.end", arc.id)) == sk.resolve_point(&format!("{}.start", line.id));
    assert!(shared, "the line starts on the arc's end");
    // And the chain goes on from there as lines.
    click_at(&mut h, [30.0, 30.0]);
    assert_eq!(curves(&h), 4);
    assert_eq!(tool(&h), Some("sketch.line"));
}

#[test]
fn a_rounded_corner_outline_closes_in_one_line_session() {
    let mut h = harness("sketch.line");
    h.app.preferences.line_hover_tangent_arc = true;
    click_at(&mut h, [-20.0, -20.0]);
    click_at(&mut h, [10.0, -20.0]);
    leave_and_rest(&mut h, [10.0, -20.0], REST);
    click_at(&mut h, [20.0, -10.0]);
    leave_and_rest(&mut h, [20.0, -10.0], REST);
    click_at(&mut h, [20.0, 20.0]);
    leave_and_rest(&mut h, [20.0, 20.0], REST);
    click_at(&mut h, [10.0, 30.0]);
    leave_and_rest(&mut h, [10.0, 30.0], REST);
    click_at(&mut h, [-20.0, 30.0]);
    leave_and_rest(&mut h, [-20.0, 30.0], REST);
    click_at(&mut h, [-30.0, 20.0]);
    leave_and_rest(&mut h, [-30.0, 20.0], REST);
    click_at(&mut h, [-30.0, -10.0]);
    leave_and_rest(&mut h, [-30.0, -10.0], REST);
    // The last arc ends on the first line's start: the outline is closed.
    click_at(&mut h, [-20.0, -20.0]);
    let sk = sketch(&h);
    assert_eq!(sk.curves.len(), 8, "{:?}", h.app.status);
    let tangents = sk.constraints.iter().filter(|c| matches!(c.kind, solidcraft_engine::sketch::ConstraintKind::Tangent { .. })).count();
    assert!(tangents >= 4, "every arc is tangent to the line before it: {tangents}");
    let first = sk.resolve_point(&format!("{}.start", sk.curves[0].id));
    let last = sk.resolve_point(&format!("{}.end", sk.curves[7].id));
    assert_eq!(first, last, "the last arc ends on the first point");
}

#[test]
fn a_pointer_that_never_left_or_keeps_moving_or_rests_elsewhere_does_not_switch() {
    // A pause straight after the click, on the point it placed.
    let mut h = chain_with_a_line(true);
    h.frames(REST * 3);
    assert_eq!(tool(&h), Some("sketch.line"), "a pause on the placed point switches nothing");

    // A little jitter there isn't leaving it either.
    h.step(&json!({"move":{"sketch":[0.5, 0.5]}})).unwrap();
    h.frames(REST * 2);
    assert_eq!(tool(&h), Some("sketch.line"), "a small wobble is not leaving");

    // Resting somewhere else.
    h.step(&json!({"move":{"sketch":[20.0, 20.0]}})).unwrap();
    h.frames(REST * 2);
    assert_eq!(tool(&h), Some("sketch.line"), "a rest elsewhere");
    h.step(&json!({"move":{"sketch":[-20.0, 0.0]}})).unwrap();
    h.frames(REST * 2);
    assert_eq!(tool(&h), Some("sketch.line"), "a rest on the line's other end");

    // Over the point, never still: each move restarts the wait.
    let p = h.call("ui.at", json!({"sketch":[0.0, 0.0]}))["result"].clone();
    let (x, y) = (p[0].as_f64().unwrap(), p[1].as_f64().unwrap());
    for i in 0..80 {
        let d = if i % 2 == 0 { 3.0 } else { -3.0 };
        h.call("ui.move", json!({"x": x + d, "y": y}));
        h.frames(1);
    }
    assert_eq!(tool(&h), Some("sketch.line"), "a moving pointer never switches");

    // Too short a rest.
    leave_and_rest(&mut h, [0.0, 0.0], 5);
    assert_eq!(tool(&h), Some("sketch.line"), "a tenth of a second is not a rest");

    // Before any segment there is no chain to switch.
    let mut h = harness("sketch.line");
    h.app.preferences.line_hover_tangent_arc = true;
    click_at(&mut h, [-20.0, 0.0]);
    leave_and_rest(&mut h, [-20.0, 0.0], REST * 2);
    assert_eq!(tool(&h), Some("sketch.line"), "the first point alone switches nothing");

    // Nor is the Tangent Arc tool itself switched by resting on its start.
    let mut h = harness("sketch.line");
    h.app.preferences.line_hover_tangent_arc = true;
    click_at(&mut h, [-20.0, 0.0]);
    click_at(&mut h, [0.0, 0.0]);
    h.step(&json!({"key":"Escape"})).unwrap();
    h.step(&json!({"start":"sketch.arc.tangent"})).unwrap();
    click_at(&mut h, [0.0, 0.0]);
    leave_and_rest(&mut h, [0.0, 0.0], REST * 2);
    assert_eq!(tool(&h), Some("sketch.arc.tangent"));
    assert!(h.app.tool.as_ref().is_some_and(|t| !crate::sketch_line_arc::in_arc_mode(t)), "that tool is no chain");
}

#[test]
fn staying_on_the_point_after_a_switch_does_not_switch_back() {
    let mut h = chain_with_a_line(true);
    leave_and_rest(&mut h, [0.0, 0.0], REST);
    assert_eq!(tool(&h), Some("sketch.arc.tangent"));
    h.frames(REST * 4);
    assert_eq!(tool(&h), Some("sketch.arc.tangent"), "the pointer has to leave first");
}

#[test]
fn esc_and_right_click_end_a_chain_drawing_arcs_as_they_end_a_line_chain() {
    for right_click in [false, true] {
        let mut h = chain_with_a_line(true);
        leave_and_rest(&mut h, [0.0, 0.0], REST);
        click_at(&mut h, [10.0, 10.0]);
        assert_eq!(tool(&h), Some("sketch.arc.tangent"));
        if right_click {
            let p = h.call("ui.at", json!({"sketch":[20.0, 20.0]}))["result"].clone();
            h.call("ui.click", json!({"x":p[0],"y":p[1],"button":"right"}));
        } else {
            h.step(&json!({"key":"Escape"})).unwrap();
        }
        h.frames(2);
        // The chain has ended and the Line tool is out, with no point placed.
        let t = h.app.tool.as_ref().expect("the Line tool stays out");
        assert_eq!((t.cmd, t.pts.len()), ("sketch.line", 0), "right click: {right_click}");
        // A click starts a new chain: a separate line, and a rest needs a segment again.
        click_at(&mut h, [30.0, 0.0]);
        click_at(&mut h, [40.0, 0.0]);
        assert_eq!(curves(&h), 3);
        // Esc twice leaves the tool, as ever.
        h.step(&json!({"key":"Escape"})).unwrap();
        h.step(&json!({"key":"Escape"})).unwrap();
        h.frames(2);
        assert_eq!(tool(&h), None);
    }
}

/// A Line chain whose last click lands on its first point has closed its outline: the chain ends
/// and the Line tool stays on, idle, as after Esc; the next click starts a new chain. An open
/// chain goes on as before.
#[test]
fn a_line_chain_that_closes_on_its_first_point_ends_the_chain_and_keeps_the_tool() {
    let mut h = harness("sketch.line");
    for at in [[-20.0, -10.0], [20.0, -10.0], [20.0, 15.0]] {
        click_at(&mut h, at);
    }
    assert_eq!((curves(&h), tool(&h)), (2, Some("sketch.line")), "an open chain goes on");
    assert_eq!(h.app.tool.as_ref().map(|t| t.pts.len()), Some(1));
    click_at(&mut h, [-20.0, -10.0]);
    assert_eq!(curves(&h), 3, "{:?}", h.app.status);
    assert_chain_ended(&h);
    let sk = sketch(&h);
    let (Some(a), Some(b)) = (sk.resolve_point(&format!("{}.start", sk.curves[0].id)), sk.resolve_point(&format!("{}.end", sk.curves[2].id))) else {
        panic!("the ends")
    };
    assert_eq!(a, b, "the last line ends on the first point");
    // The next clicks draw a new chain, not a line from the closed outline.
    click_at(&mut h, [40.0, 0.0]);
    assert_eq!((curves(&h), h.app.tool.as_ref().map(|t| t.pts.len())), (3, Some(1)), "the first click only starts a chain");
    click_at(&mut h, [50.0, 10.0]);
    assert_eq!(curves(&h), 4);
    let sk = sketch(&h);
    let solidcraft_engine::sketch::Shape::Line { a, .. } = sk.shape(3).unwrap() else { panic!("a line") };
    assert!(a.dist(cad_values::Vec2::new(40.0, 0.0)) < 1e-6, "the new chain starts where clicked: {a:?}");
}

/// The Line tool is on and idle: no point placed, so nothing follows the pointer.
fn assert_chain_ended(h: &Harness) {
    let t = h.app.tool.as_ref().expect("the Line tool stays on");
    assert_eq!((t.cmd, t.pts.len()), ("sketch.line", 0), "the closed outline ends the chain");
}

fn two_lines_to_round(end: [f64; 2]) -> Harness {
    let mut h = harness("sketch.line");
    click_at(&mut h, [-10.0, -5.0]);
    click_at(&mut h, [10.0, -5.0]);
    assert!(crate::scenario::handle_at("sketch_palette:round_last_corner").is_none());
    click_at(&mut h, end);
    h.settle();
    h
}

fn type_corner_radius(h: &mut Harness, radius: &str) {
    h.step(&json!({"click":{"handle":"dialog:Radius"}})).unwrap();
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":radius})).unwrap();
    h.frames_after_preview(4);
}

/// #41400: a quarter turn of radius 3 takes 3 mm off each leg of the 20 by 15 corner.
#[test]
fn round_last_corner_keeps_the_line_endpoint_through_undo_and_redo() {
    for (y, tangent_y) in [(10.0, -2.0), (-20.0, -8.0)] {
        let mut h = two_lines_to_round([10.0, y]);
        let end = first_point(&h).unwrap();
        let sharp = lines(&h);
        let undo = h.app.session.undo.len();
        h.step(&json!({"click":{"handle":"sketch_palette:round_last_corner"}})).unwrap();
        for r in [2.0, 3.0] {
            type_corner_radius(&mut h, &format!("{r} mm"));
            let preview = h.app.preview.sketches.first().expect("the fillet preview");
            assert!((last_arc(&preview.sketch.sketch).1 - r).abs() < 1e-6);
            assert_eq!(lines(&h), sharp);
        }
        h.step(&json!({"widget":"OK"})).unwrap();
        assert_eq!(h.app.session.undo.len(), undo + 1, "{:?}", h.app.status);
        assert_eq!(first_point(&h).as_ref(), Some(&end));
        let sk = sketch(&h);
        assert!(tangent_between(&sk, 0, 2) && tangent_between(&sk, 1, 2));
        assert!((last_arc(&sk).1 - 3.0).abs() < 1e-6);
        let legs = lines(&h);
        assert_eq!(legs[0][0], sharp[0][0]);
        assert_eq!(legs[1][1], sharp[1][1]);
        assert!((legs[0][1].x - 7.0).abs() < 1e-6 && (legs[0][1].y + 5.0).abs() < 1e-6);
        assert!((legs[1][0].x - 10.0).abs() < 1e-6 && (legs[1][0].y - tangent_y).abs() < 1e-6);
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(curves(&h), 2);
        assert_eq!(lines(&h), sharp);
        assert_eq!(first_point(&h).as_ref(), Some(&end));
        h.app.run("edit.redo", json!({})).unwrap();
        assert_eq!(first_point(&h).as_ref(), Some(&end));
        assert_eq!(lines(&h), legs);
        click_at(&mut h, [-10.0, y]);
        click_at(&mut h, [-10.0, -5.0]);
        assert_chain_ended(&h);
        let sid = h.app.session.active_sketch.unwrap();
        assert_eq!(h.app.session.model.state().sketch(sid).unwrap().profiles.len(), 1);
    }
}

#[test]
fn round_last_corner_refusals_and_escape_leave_both_lines_intact() {
    for (end, radii) in [([10.0, 10.0], &["0", "15", "16"][..]), ([25.0, -5.0], &["3"][..])] {
        let mut h = two_lines_to_round(end);
        let before = (h.app.session.doc.to_json(), h.app.session.undo.len());
        let point = first_point(&h).unwrap();
        h.step(&json!({"click":{"handle":"sketch_palette:round_last_corner"}})).unwrap();
        for radius in radii {
            type_corner_radius(&mut h, radius);
            h.step(&json!({"widget":"OK"})).unwrap();
            assert!(h.app.dialog.as_ref().is_some_and(|d| d.error.is_some()), "expected a reason for refusing {radius} at {end:?}");
            assert_eq!((h.app.session.doc.to_json(), h.app.session.undo.len()), before);
        }
        h.step(&json!({"key":"Escape"})).unwrap();
        assert!(h.app.dialog.is_none());
        assert_eq!(first_point(&h), Some(point));
        assert_eq!((h.app.session.doc.to_json(), h.app.session.undo.len()), before);
    }
}

#[test]
fn replacing_round_last_corner_gives_the_new_dialog_the_viewport() {
    let mut h = two_lines_to_round([10.0, 10.0]);
    h.step(&json!({"click":{"handle":"sketch_palette:round_last_corner"}})).unwrap();
    // Dialogs such as the export options cancel the old window before opening their own.
    crate::dialogs::cancel(&mut h.app);
    assert!(h.app.tool.is_none());
    h.step(&json!({"start":"sketch.offset"})).unwrap();
    click_at(&mut h, [0.0, -5.0]);
    assert!(!h.app.dialog.as_ref().unwrap().inputs[0].items.is_empty());
    assert_eq!(curves(&h), 2);
}

/// A line back onto the chain's start only retraces the first line: the chain goes on.
#[test]
fn a_line_back_onto_the_start_of_a_one_line_chain_keeps_the_chain() {
    let mut h = harness("sketch.line");
    for at in [[-20.0, -10.0], [20.0, -10.0], [-20.0, -10.0]] {
        click_at(&mut h, at);
    }
    assert_eq!(curves(&h), 2, "{:?}", h.app.status);
    assert_eq!(h.app.tool.as_ref().map(|t| (t.cmd, t.pts.len())), Some(("sketch.line", 1)));
}

/// A tangent arc dragged from the chain's last point and let go on its first point closes the
/// outline too, and ends the chain.
#[test]
fn a_dragged_tangent_arc_that_closes_the_chain_ends_the_chain() {
    let mut h = chain_with_a_line(false);
    click_at(&mut h, [0.0, 20.0]);
    assert_eq!(curves(&h), 2);
    drag_on(&mut h, [0.0, 20.0], [-20.0, 0.0]);
    assert_eq!(curves(&h), 3, "{:?}", h.app.status);
    assert!(matches!(sketch(&h).curves[2].kind, CurveKind::Arc { .. }));
    assert_chain_ended(&h);
}

/// The same when the closing segment is a tangent arc drawn in the Line tool (#9489).
#[test]
fn a_line_chain_closed_by_a_tangent_arc_ends_the_chain() {
    let mut h = chain_with_a_line(true);
    click_at(&mut h, [0.0, 20.0]);
    assert_eq!(curves(&h), 2);
    leave_and_rest(&mut h, [0.0, 20.0], REST);
    assert_eq!(tool(&h), Some("sketch.arc.tangent"));
    click_at(&mut h, [-20.0, 0.0]);
    assert_eq!(curves(&h), 3, "{:?}", h.app.status);
    assert_chain_ended(&h);
}

#[test]
fn undo_takes_back_one_arc_as_it_takes_back_one_segment() {
    let mut h = chain_with_a_line(true);
    let undo_before = h.app.session.undo.len();
    leave_and_rest(&mut h, [0.0, 0.0], REST);
    assert_eq!(h.app.session.undo.len(), undo_before, "switching changes nothing in the design");
    click_at(&mut h, [10.0, 10.0]);
    assert_eq!(curves(&h), 2);
    assert_eq!(h.app.session.undo.len(), undo_before + 1, "the arc is one undo step");
    h.app.run("edit.undo", json!({})).unwrap();
    h.frames(2);
    assert_eq!(curves(&h), 1, "only the arc goes");
    assert_eq!(sketch(&h).curves.first().map(|c| matches!(c.kind, CurveKind::Line { .. })), Some(true));
    // The chain goes back to the line's end, still drawing tangent arcs (#10016): the next click
    // is an arc from there. Esc ends the chain, leaving the Line tool ready for a new one.
    click_at(&mut h, [10.0, 10.0]);
    assert_eq!(curves(&h), 2, "{:?}", h.app.status);
    h.app.run("edit.undo", json!({})).unwrap();
    h.frames(2);
    h.app.run("edit.undo", json!({})).unwrap();
    h.frames(2);
    assert_eq!(curves(&h), 0);
    // Past the line too: lines again, from where the chain began.
    click_at(&mut h, [25.0, 5.0]);
    assert_eq!(h.app.tool.as_ref().map(|t| t.cmd), Some("sketch.line"), "nothing is left to be tangent to");
    assert_eq!(curves(&h), 1, "{:?}", h.app.status);
    h.step(&json!({"key":"Escape"})).unwrap();
    h.frames(2);
    assert_eq!(h.app.tool.as_ref().map(|t| (t.cmd, t.pts.len())), Some(("sketch.line", 0)));
    click_at(&mut h, [30.0, 0.0]);
    click_at(&mut h, [40.0, 0.0]);
    assert_eq!(curves(&h), 2, "{:?}", h.app.status);
}

// ---- Arcs that start the way the pointer leaves the last point (#41399) ----

/// [`chain_with_a_line`] with the option on.
fn chain_by_direction() -> Harness {
    let mut h = chain_with_a_line(false);
    h.app.preferences.line_arc_by_direction = true;
    h
}

/// What a key bound to Switch Line and Arc runs.
fn switch_kind(h: &mut Harness) {
    h.app.start("sketch.line.segment_kind");
    h.frames(2);
}

fn move_to(h: &mut Harness, at: [f64; 2]) {
    h.step(&json!({"move":{"sketch":at}})).unwrap();
    h.frames(2);
}

fn square_between(sk: &solidcraft_engine::sketch::Sketch, line: usize, arc: usize) -> bool {
    sk.constraints.iter().any(|c| matches!(c.kind, solidcraft_engine::sketch::ConstraintKind::Perpendicular { a, b } if (a, b) == (line, arc)))
}

/// The line runs along +X into (0, 0), and the arc ends 20 along and 10 to the side, so |q|^2 is
/// 500. Leaving along +X, |cross| is 10: radius 25 about (0, 25). Leaving along +Y or -Y it is 20:
/// radius 12.5 about (12.5, 0). The end alone is nearer straight on, so the first way off counts.
/// Backwards takes the square start on the pointer's side.
#[test]
fn the_way_the_pointer_leaves_the_last_point_starts_the_arc() {
    for (off, end, centre, radius, leaves) in [
        ([5.0, 0.0], [20.0, 10.0], [0.0, 25.0], 25.0, [1.0, 0.0]),
        ([0.0, 5.0], [20.0, 10.0], [12.5, 0.0], 12.5, [0.0, 1.0]),
        ([0.0, -5.0], [20.0, -10.0], [12.5, 0.0], 12.5, [0.0, -1.0]),
        ([-5.0, -1.0], [20.0, -10.0], [12.5, 0.0], 12.5, [0.0, -1.0]),
    ] {
        let mut h = chain_by_direction();
        let undo = h.app.session.undo.len();
        switch_kind(&mut h);
        assert_eq!(tool(&h), Some("sketch.arc.tangent"), "{:?}", h.app.status);
        assert_eq!(h.app.tool.as_ref().and_then(crate::sketch_line_arc::shown_label), Some("Arc"), "on the point nothing is chosen");
        move_to(&mut h, off);
        let square = leaves[0] == 0.0;
        let label = if square { "Perpendicular Arc" } else { "Tangent Arc" };
        assert_eq!(h.app.tool.as_ref().and_then(crate::sketch_line_arc::shown_label), Some(label), "{off:?}");
        click_at(&mut h, end);
        assert_eq!(curves(&h), 2, "{off:?}: {:?}", h.app.status);
        let sk = sketch(&h);
        let (c, r, start, to) = last_arc(&sk);
        assert!(c.dist(cad_values::Vec2::new(centre[0], centre[1])) < 1e-6 && (r - radius).abs() < 1e-6, "{off:?}: {c:?} {r}");
        assert!(start.dist(cad_values::Vec2::ZERO) < 1e-6 && to.dist(cad_values::Vec2::new(end[0], end[1])) < 1e-6);
        assert!(arc_leaves_along(&sk, &sk.curves[1].id, cad_values::Vec2::new(leaves[0], leaves[1])), "{off:?}");
        assert_eq!((square_between(&sk, 0, 1), tangent_between(&sk, 0, 1)), (square, !square), "{off:?}: {:?}", sk.constraints);
        assert_eq!(h.app.session.undo.len(), undo + 1, "the arc is one undo step");
        // The chain stays on arcs until switched back, and then goes on from the arc's end.
        assert_eq!(h.app.tool.as_ref().map(|t| (t.cmd, t.pts.len())), Some(("sketch.arc.tangent", 1)));
        assert_eq!(crate::scenario::count_of("line_arc_mode_chip"), Some(1.0));
        switch_kind(&mut h);
        assert_eq!(h.app.tool.as_ref().map(|t| (t.cmd, t.pts.len())), Some(("sketch.line", 1)));
        assert_eq!(crate::scenario::count_of("line_arc_mode_chip"), None, "a line needs no label");
        click_at(&mut h, [30.0, end[1]]);
        let sk = sketch(&h);
        assert_eq!(sk.curves.len(), 3, "{:?}", h.app.status);
        assert!(matches!(sk.curves[2].kind, CurveKind::Line { .. }));
        assert_eq!(sk.resolve_point(&format!("{}.end", sk.curves[1].id)), sk.resolve_point(&format!("{}.start", sk.curves[2].id)));
    }
}

/// Back on the point the choice is dropped, and a click there draws nothing.
#[test]
fn coming_back_onto_the_last_point_chooses_the_arcs_start_again() {
    let mut h = chain_by_direction();
    switch_kind(&mut h);
    move_to(&mut h, [0.0, 5.0]);
    click_at(&mut h, [0.0, 0.0]);
    assert_eq!(curves(&h), 1, "no arc without a length: {:?}", h.app.status);
    assert_eq!(tool(&h), Some("sketch.arc.tangent"), "and the arc is still to be drawn");
    move_to(&mut h, [5.0, 0.0]);
    click_at(&mut h, [20.0, 10.0]);
    let sk = sketch(&h);
    assert!(last_arc(&sk).0.dist(cad_values::Vec2::new(0.0, 25.0)) < 1e-6, "tangent this time: {:?}", last_arc(&sk));
    assert!(tangent_between(&sk, 0, 1), "{:?}", sk.constraints);
}

/// Arc stays chosen: a line, three arcs in a row with nothing pressed between them, and a line
/// after switching back. After an arc there is no square start, as nothing holds two curves
/// square: each arc is tangent, also where the pointer leaves to one side. The quarter turns are
/// about (0, 10) to (10, 10), arriving along +Y, about (20, 10) to (20, 20), arriving along +X,
/// and about (20, 30) to (30, 30).
#[test]
fn arcs_follow_one_another_until_switched_back_to_lines() {
    let mut h = chain_by_direction();
    switch_kind(&mut h);
    for (off, end, centre) in
        [([5.0, 0.0], [10.0, 10.0], [0.0, 10.0]), ([15.0, 10.0], [20.0, 20.0], [20.0, 10.0]), ([20.0, 25.0], [30.0, 30.0], [20.0, 30.0])]
    {
        move_to(&mut h, off);
        click_at(&mut h, end);
        assert_eq!(tool(&h), Some("sketch.arc.tangent"), "still arcs: {:?}", h.app.status);
        assert!(last_arc(&sketch(&h)).0.dist(cad_values::Vec2::new(centre[0], centre[1])) < 1e-6, "{:?}", last_arc(&sketch(&h)));
    }
    switch_kind(&mut h);
    click_at(&mut h, [45.0, 30.0]);
    let sk = sketch(&h);
    assert_eq!(sk.curves.len(), 5, "{:?}", h.app.status);
    assert!((0..3).all(|i| tangent_between(&sk, i, i + 1)), "{:?}", sk.constraints);
    assert!(matches!(sk.curves[4].kind, CurveKind::Line { .. }));
    assert_eq!(sk.resolve_point(&format!("{}.end", sk.curves[3].id)), sk.resolve_point(&format!("{}.start", sk.curves[4].id)));
    assert_eq!(tool(&h), Some("sketch.line"), "and lines from here on");
}

/// Undo takes back one arc and stays on arcs; the line's end is again the point to leave, here
/// square to the other side.
#[test]
fn undo_of_an_arc_by_direction_stays_on_arcs() {
    let mut h = chain_by_direction();
    switch_kind(&mut h);
    move_to(&mut h, [0.0, 5.0]);
    click_at(&mut h, [20.0, 10.0]);
    assert_eq!(curves(&h), 2, "{:?}", h.app.status);
    h.app.run("edit.undo", json!({})).unwrap();
    h.frames(2);
    assert_eq!(curves(&h), 1, "only the arc goes");
    assert_eq!(h.app.tool.as_ref().map(|t| (t.cmd, t.pts.len())), Some(("sketch.arc.tangent", 1)));
    move_to(&mut h, [0.0, 0.0]);
    move_to(&mut h, [0.0, -5.0]);
    click_at(&mut h, [20.0, -10.0]);
    let sk = sketch(&h);
    assert_eq!(sk.curves.len(), 2, "{:?}", h.app.status);
    assert!(last_arc(&sk).0.dist(cad_values::Vec2::new(12.5, 0.0)) < 1e-6 && square_between(&sk, 0, 1), "{:?}", last_arc(&sk));
}

/// Lines (-20, 0), (0, 0), (0, 20), then an arc that leaves the second square to its left, along
/// -X, onto the first point: the quarter circle of radius 20 about (0, 0). The outline is a closed
/// profile of area 100 pi, and the chain ends.
#[test]
fn a_square_arc_onto_the_first_point_closes_a_profile() {
    let mut h = chain_by_direction();
    click_at(&mut h, [0.0, 20.0]);
    switch_kind(&mut h);
    move_to(&mut h, [-5.0, 20.0]);
    click_at(&mut h, [-20.0, 0.0]);
    let sk = sketch(&h);
    assert_eq!(sk.curves.len(), 3, "{:?}", h.app.status);
    assert!(last_arc(&sk).0.len() < 1e-6 && square_between(&sk, 1, 2), "{:?} {:?}", last_arc(&sk), sk.constraints);
    assert_chain_ended(&h);
    let sid = h.app.session.active_sketch.unwrap();
    let areas: Vec<f64> = h.app.session.model.state().sketch(sid).unwrap().profiles.iter().map(|p| p.area).collect();
    assert!(areas.len() == 1 && (areas[0] - 100.0 * std::f64::consts::PI).abs() < 1e-3, "{areas:?}");
}

/// A press and drag on the last point goes by direction only with the option on. A drag to
/// (10, 20): |q|^2 is 500; tangent, |cross| is 20, radius 12.5 about (0, 12.5); leaving along +Y
/// it is 10, radius 25 about (25, 0).
#[test]
fn a_dragged_arc_goes_by_direction_only_with_the_option_on() {
    assert!(!crate::prefs::Prefs::default().line_arc_by_direction, "off by default");
    for (on, centre) in [(false, [0.0, 12.5]), (true, [25.0, 0.0])] {
        let mut h = chain_with_a_line(false);
        h.app.preferences.line_arc_by_direction = on;
        drag_on(&mut h, [0.0, 0.0], [10.0, 20.0]);
        let sk = sketch(&h);
        assert_eq!(sk.curves.len(), 2, "{:?}", h.app.status);
        assert!(last_arc(&sk).0.dist(cad_values::Vec2::new(centre[0], centre[1])) < 1e-6, "on {on}: {:?}", last_arc(&sk));
        assert_eq!((square_between(&sk, 0, 1), tangent_between(&sk, 0, 1)), (on, !on), "{:?}", sk.constraints);
        assert_eq!(tool(&h), Some("sketch.line"));
    }
}

fn label(h: &Harness) -> Option<&'static str> {
    h.app.tool.as_ref().and_then(crate::sketch_line_arc::shown_label)
}

/// A click snapped to the grid leaves the pointer beside the point it placed, here a line's end at
/// (3, 0) clicked at (3, 0.45). That bearing fixes nothing: straight ahead is still tangent. To
/// (9, 3), 6 along and 3 to the side, that is radius 45 / 6 = 7.5 about (3, 7.5).
#[test]
fn a_click_snapped_to_the_grid_does_not_fix_the_arcs_start() {
    let mut h = harness("sketch.line");
    h.app.preferences.line_arc_by_direction = true;
    // 13 mm to the top of the view: a 1 mm grid, its cells some 30 points wide.
    h.app.cam.distance *= 13.0 / h.app.cam.half_height();
    h.settle();
    click_at(&mut h, [-5.0, 0.0]);
    click_at(&mut h, [3.0, 0.45]);
    let end = h.app.tool.as_ref().and_then(|t| t.pts.first()).map(|p| p.0).expect("the chain's last point");
    assert!(end.dist(cad_values::Vec2::new(3.0, 0.0)) < 1e-6, "snapped to the grid: {end:?}");
    let (point, pointer) = (screen(&mut h, [3.0, 0.0]), screen(&mut h, [3.0, 0.45]));
    // On the point is within 8 screen points both across and down; the sketch is seen at an angle.
    let off = (point.0 - pointer.0).abs().max((point.1 - pointer.1).abs());
    assert!(off > 8.0, "the pointer is off the point: {point:?} {pointer:?}");
    switch_kind(&mut h);
    assert_eq!(label(&h), Some("Perpendicular Arc"), "for now, from where the pointer is");
    move_to(&mut h, [6.0, 0.45]);
    assert_eq!(label(&h), Some("Tangent Arc"));
    click_at(&mut h, [9.0, 3.0]);
    let sk = sketch(&h);
    assert_eq!(sk.curves.len(), 2, "{:?}", h.app.status);
    assert!(last_arc(&sk).0.dist(cad_values::Vec2::new(3.0, 7.5)) < 1e-6, "{:?}", last_arc(&sk));
    assert!(tangent_between(&sk, 0, 1), "{:?}", sk.constraints);
}

/// Arc chosen in the palette, or by the key with the pointer away from the point: the start
/// follows the pointer until it has been on the point, and a click draws what is shown. From then
/// on the way it leaves the point counts.
#[test]
fn away_from_the_point_the_arcs_start_follows_the_pointer() {
    // The palette, then into the view from above, and on to (20, 10): nearer straight ahead.
    let mut h = chain_by_direction();
    h.settle();
    let arc = crate::scenario::handle_at("sketch_palette:line_draw:arc").expect("the Draw row");
    h.call("ui.click", json!({"x": arc.x, "y": arc.y}));
    h.settle();
    move_to(&mut h, [0.0, 20.0]);
    assert_eq!(label(&h), Some("Perpendicular Arc"));
    click_at(&mut h, [20.0, 10.0]);
    let sk = sketch(&h);
    assert!(last_arc(&sk).0.dist(cad_values::Vec2::new(0.0, 25.0)) < 1e-6 && tangent_between(&sk, 0, 1), "{:?}", last_arc(&sk));

    // The key beside the point: shown square, then tangent further on; after a visit to the point
    // the same way out stays square.
    let mut h = chain_by_direction();
    move_to(&mut h, [0.0, 5.0]);
    switch_kind(&mut h);
    assert_eq!(label(&h), Some("Perpendicular Arc"));
    move_to(&mut h, [20.0, 10.0]);
    assert_eq!(label(&h), Some("Tangent Arc"));
    for at in [[0.0, 0.0], [0.0, 5.0], [20.0, 10.0]] {
        move_to(&mut h, at);
    }
    assert_eq!(label(&h), Some("Perpendicular Arc"));
    click_at(&mut h, [20.0, 10.0]);
    let sk = sketch(&h);
    assert!(last_arc(&sk).0.dist(cad_values::Vec2::new(12.5, 0.0)) < 1e-6 && square_between(&sk, 0, 1), "{:?}", last_arc(&sk));
}

/// A pan, zoom or orbit with the pointer still brings the point under it, or takes it away. That
/// neither drops a chosen start nor chooses one.
#[test]
fn moving_the_view_leaves_the_arcs_start_alone() {
    let mut h = chain_by_direction();
    switch_kind(&mut h);
    move_to(&mut h, [0.0, 5.0]);
    // Aimed at (0, -5), the view has the point where (0, 5) was: under the pointer.
    h.app.cam.target.y = -5.0;
    h.frames(3);
    assert_eq!(label(&h), Some("Perpendicular Arc"), "the point has come under the pointer");
    h.app.cam.target.y = 0.0;
    h.frames(3);
    click_at(&mut h, [20.0, 10.0]);
    assert!(square_between(&sketch(&h), 0, 1), "{:?}", h.app.status);

    for view in ["pan", "zoom", "orbit"] {
        let mut h = chain_by_direction();
        // Aimed 10 mm beside the point, which each of the three then moves on the screen.
        h.app.cam.target.x = 10.0;
        h.settle();
        switch_kind(&mut h);
        move_to(&mut h, [0.3, 0.3]);
        assert_eq!(label(&h), Some("Arc"), "{view}");
        let before = screen(&mut h, [0.0, 0.0]);
        match view {
            "pan" => h.app.cam.target.x = 20.0,
            "zoom" => h.app.cam.distance = 60.0,
            _ => h.app.cam.yaw += 1.0,
        }
        h.frames(3);
        let after = screen(&mut h, [0.0, 0.0]);
        assert!((before.0 - after.0).abs().max((before.1 - after.1).abs()) > 20.0, "{view} moves the point: {before:?} {after:?}");
        assert_eq!(label(&h), Some("Arc"), "{view}: the pointer has not moved");
        move_to(&mut h, [0.0, 5.0]);
        assert_eq!(label(&h), Some("Perpendicular Arc"), "{view}");
        move_to(&mut h, [5.0, 1.0]);
        assert_eq!(label(&h), Some("Tangent Arc"), "{view} was no way off the point, so nothing is chosen yet");
        // From the point in the new view, the way off counts.
        for at in [[0.0, 0.0], [0.0, 5.0], [5.0, 1.0]] {
            move_to(&mut h, at);
        }
        assert_eq!(label(&h), Some("Perpendicular Arc"), "{view}");
    }
}

/// Esc or a right-click ends a chain on arcs as it ends one on lines, without the arc that was
/// being drawn. The next chain starts with lines.
#[test]
fn esc_or_a_right_click_ends_the_chain_and_the_next_starts_with_lines() {
    for right_click in [false, true] {
        let mut h = chain_by_direction();
        switch_kind(&mut h);
        move_to(&mut h, [0.0, 5.0]);
        if right_click {
            let (x, y) = screen(&mut h, [20.0, 20.0]);
            h.call("ui.click", json!({"x":x,"y":y,"button":"right"}));
        } else {
            h.step(&json!({"key":"Escape"})).unwrap();
        }
        h.frames(2);
        assert_chain_ended(&h);
        assert_eq!(curves(&h), 1, "right click: {right_click}");
        click_at(&mut h, [30.0, 0.0]);
        click_at(&mut h, [40.0, 0.0]);
        let sk = sketch(&h);
        assert_eq!(sk.curves.len(), 2, "{:?}", h.app.status);
        assert!(matches!(sk.curves[1].kind, CurveKind::Line { .. }), "right click: {right_click}");
        assert_eq!(tool(&h), Some("sketch.line"));
    }
}

/// The Draw row goes away with the option, so arcs it asked for end with it, whichever way the
/// option is turned off. Arcs from a rest on the point are not the row's, and stay.
#[test]
fn turning_the_option_off_goes_back_to_lines() {
    for undo in [false, true] {
        let mut h = chain_by_direction();
        switch_kind(&mut h);
        click_at(&mut h, [20.0, 10.0]);
        if undo {
            h.app.run("edit.undo", json!({})).unwrap();
            h.frames(2);
        }
        assert_eq!(tool(&h), Some("sketch.arc.tangent"));
        h.app.preferences.line_arc_by_direction = false;
        h.frames(2);
        assert_eq!(h.app.tool.as_ref().map(|t| (t.cmd, t.pts.len())), Some(("sketch.line", 1)), "undo: {undo}");
    }
    let mut h = chain_with_a_line(true);
    h.app.preferences.line_arc_by_direction = true;
    leave_and_rest(&mut h, [0.0, 0.0], REST);
    assert_eq!(tool(&h), Some("sketch.arc.tangent"));
    h.app.preferences.line_arc_by_direction = false;
    h.frames(2);
    assert_eq!(tool(&h), Some("sketch.arc.tangent"));
}

/// With a rest on the point switching too, arcs asked for by the Draw row stay through a pause on
/// the point: coming back there chooses the start again, not lines.
#[test]
fn a_pause_on_the_point_keeps_the_arcs_the_draw_row_asked_for() {
    let mut h = chain_with_a_line(true);
    h.app.preferences.line_arc_by_direction = true;
    switch_kind(&mut h);
    leave_and_rest(&mut h, [0.0, 0.0], REST);
    assert_eq!(tool(&h), Some("sketch.arc.tangent"));
}

/// The reply says whether anything switched.
#[test]
fn the_segment_kind_reply_says_whether_it_switched() {
    let mut h = chain_by_direction();
    for (kind, switched) in [("line", false), ("arc", true), ("arc", false), ("line", true)] {
        let reply = h.app.run("sketch.line.segment_kind", json!({"kind": kind})).unwrap();
        assert_eq!(reply, json!({"kind": kind, "switched": switched}));
    }
    assert_eq!(h.app.run("sketch.line.segment_kind", json!({})).unwrap(), json!({"switched": true}));
    h.app.preferences.line_arc_by_direction = false;
    assert_eq!(h.app.run("sketch.line.segment_kind", json!({})).unwrap(), json!({"switched": false}));
}

/// Arcs that a rest on the point began are kept once the command asks for arcs, though it switches
/// nothing: the next rest doesn't go back to lines.
#[test]
fn arcs_a_rest_began_stay_once_the_command_asks_for_them() {
    for ask in [false, true] {
        let mut h = chain_with_a_line(true);
        h.app.preferences.line_arc_by_direction = true;
        leave_and_rest(&mut h, [0.0, 0.0], REST);
        assert_eq!(tool(&h), Some("sketch.arc.tangent"));
        if ask {
            let reply = h.app.run("sketch.line.segment_kind", json!({"kind": "arc"})).unwrap();
            assert_eq!(reply, json!({"kind": "arc", "switched": false}));
        }
        leave_and_rest(&mut h, [0.0, 0.0], REST);
        assert_eq!(tool(&h), Some(if ask { "sketch.arc.tangent" } else { "sketch.line" }), "asked: {ask}");
    }
}

/// With the option off, or no segment to go on from, the command says so and switches nothing.
#[test]
fn the_segment_kind_command_needs_the_option_and_a_segment() {
    let mut h = chain_with_a_line(false);
    switch_kind(&mut h);
    assert_eq!(h.app.tool.as_ref().map(|t| (t.cmd, t.pts.len())), Some(("sketch.line", 1)));
    assert!(h.app.status.as_ref().is_some_and(|s| s.0.contains("Arc start follows the pointer")), "{:?}", h.app.status);
    let mut h = harness("sketch.line");
    h.app.preferences.line_arc_by_direction = true;
    click_at(&mut h, [-20.0, 0.0]);
    switch_kind(&mut h);
    assert_eq!(h.app.tool.as_ref().map(|t| (t.cmd, t.pts.len())), Some(("sketch.line", 1)));
}

/// The command takes a key of the person's choice, which works while the length box shows the
/// cursor's value, and a second press goes back to lines.
#[test]
fn a_key_given_to_the_segment_kind_command_switches_there_and_back() {
    let mut h = chain_by_direction();
    crate::keymap::bind(&mut h.app, "sketch.line.segment_kind", "F9", false).unwrap();
    move_to(&mut h, [10.0, 5.0]);
    for next in ["sketch.arc.tangent", "sketch.line"] {
        h.step(&json!({"key":"F9"})).unwrap();
        h.frames(2);
        assert_eq!(h.app.tool.as_ref().map(|t| (t.cmd, t.pts.len())), Some((next, 1)), "{:?}", h.app.status);
    }
    // Held down, it switches once.
    let f9 = |pressed, repeat| egui::Event::Key { key: egui::Key::F9, physical_key: None, pressed, repeat, modifiers: egui::Modifiers::NONE };
    h.frame_with(vec![f9(true, false)]);
    for _ in 0..3 {
        h.frame_with(vec![f9(true, true)]);
        assert_eq!(tool(&h), Some("sketch.arc.tangent"), "a key repeat changes nothing");
    }
    h.frame_with(vec![f9(false, false)]);
    assert_eq!(curves(&h), 1);
}

/// The palette's checkbox turns the option on and is saved; its Draw row switches between lines
/// and arcs.
#[test]
fn the_palette_turns_the_option_on_and_switches_line_and_arc() {
    fn press(h: &mut Harness, handle: &str) {
        let at = crate::scenario::handle_at(handle).unwrap_or_else(|| panic!("{handle} is not shown"));
        h.call("ui.click", json!({"x": at.x, "y": at.y}));
        h.settle();
    }
    let mut h = chain_with_a_line(false);
    h.settle();
    assert!(crate::scenario::handle_at("sketch_palette:line_draw:arc").is_none(), "no row until the option is on");
    press(&mut h, "sketch_palette:toggle:line_arc_by_direction");
    assert!(h.app.preferences.line_arc_by_direction);
    let mut other = crate::SolveApp::new(solidcraft_engine::Session::default(), Default::default());
    other.load_prefs(&h.app.prefs());
    assert!(other.preferences.line_arc_by_direction, "saved");
    press(&mut h, "sketch_palette:line_draw:arc");
    assert_eq!(h.app.tool.as_ref().map(|t| (t.cmd, t.pts.len())), Some(("sketch.arc.tangent", 1)), "{:?}", h.app.status);
    press(&mut h, "sketch_palette:line_draw:line");
    assert_eq!(h.app.tool.as_ref().map(|t| (t.cmd, t.pts.len())), Some(("sketch.line", 1)), "{:?}", h.app.status);
    press(&mut h, "sketch_palette:line_draw:arc");
    move_to(&mut h, [0.0, 0.0]);
    move_to(&mut h, [0.0, 5.0]);
    click_at(&mut h, [20.0, 10.0]);
    assert!(square_between(&sketch(&h), 0, 1), "{:?}", h.app.status);
}

/// The preference saves, and the Sketch page's checkbox, Restore Defaults and Cancel treat it as
/// the page's own.
#[test]
fn the_tangent_arc_preference_saves_and_follows_the_sketch_page() {
    use crate::prefs::control;
    let mut h = Harness::new();
    h.call("ui.prefs", json!({"open": "Sketch"}));
    h.frames(4);
    crate::prefs::reveal_preference(&mut h, "prefs:line_hover_tangent_arc");
    h.step(&json!({"click":{"handle":"prefs:line_hover_tangent_arc"}})).unwrap();
    h.frames(2);
    assert!(h.app.preferences.line_hover_tangent_arc, "the checkbox turns it on");
    control(&mut h.app, &json!({"button": "apply"})).unwrap();
    let mut other = crate::SolveApp::new(solidcraft_engine::Session::default(), Default::default());
    other.load_prefs(&h.app.prefs());
    assert!(other.preferences.line_hover_tangent_arc, "saved");
    control(&mut h.app, &json!({"button": "defaults"})).unwrap();
    assert!(!h.app.preferences.line_hover_tangent_arc);
    control(&mut h.app, &json!({"button": "cancel"})).unwrap();
    assert!(h.app.preferences.line_hover_tangent_arc);
}

#[test]
fn arcs_follow_one_another_each_tangent_to_the_last_and_a_pause_after_one_switches_nothing() {
    let mut h = chain_with_a_line(true);
    leave_and_rest(&mut h, [0.0, 0.0], REST);
    click_at(&mut h, [10.0, 10.0]);
    // The pointer is on the arc's end, where it was clicked: thinking there switches nothing.
    h.frames(REST * 3);
    assert_eq!(tool(&h), Some("sketch.arc.tangent"), "a pause on the placed point switches nothing");
    // The first arc arrives at (10, 10) running along +Y, so the next one, to (20, 20), turns the
    // other way about (20, 10) at radius 10: an S.
    click_at(&mut h, [20.0, 20.0]);
    assert_eq!(curves(&h), 3, "{:?}", h.app.status);
    let sk = sketch(&h);
    let (centre, radius, start, end) = last_arc(&sk);
    assert!(centre.dist(cad_values::Vec2::new(20.0, 10.0)) < 1e-6, "centre {centre:?}");
    assert!((radius - 10.0).abs() < 1e-6, "radius {radius}");
    assert!(start.dist(cad_values::Vec2::new(10.0, 10.0)) < 1e-6 && end.dist(cad_values::Vec2::new(20.0, 20.0)) < 1e-6, "from {start:?} to {end:?}");
    assert!(
        sk.constraints.iter().any(|c| matches!(c.kind, solidcraft_engine::sketch::ConstraintKind::Tangent { a: 1, b: 2 })),
        "tangent to the arc before it: {:?}",
        sk.constraints
    );
    // After a clockwise arc the chain still goes on from its drawn end, as a line.
    leave_and_rest(&mut h, [20.0, 20.0], REST);
    assert_eq!(tool(&h), Some("sketch.line"), "{:?}", h.app.status);
    click_at(&mut h, [20.0, 40.0]);
    assert_eq!(curves(&h), 4, "{:?}", h.app.status);
    let sk = sketch(&h);
    let CurveKind::Line { a: line_start, .. } = sk.curves[3].kind else { panic!("a line: {:?}", sk.curves[3]) };
    let CurveKind::Arc { a: arc_end, .. } = sk.curves[2].kind else { panic!("an arc: {:?}", sk.curves[2]) };
    let joined = line_start == arc_end || sk.point(line_start).unwrap().dist(sk.point(arc_end).unwrap()) < 1e-6;
    assert!(joined, "the line starts where the arc ends");
}

#[test]
fn pen_strokes_draw_chain_at_the_last_end_and_start_elsewhere_without_a_bridge() {
    use crate::pencil::PlatformTaps;
    use egui::{Event, PointerButton, Pos2};
    for (pencil_mode, line_drag) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut h = harness("sketch.line");
        h.app.preferences.pencil_mode = pencil_mode;
        h.app.preferences.line_drag_draws_one = line_drag;
        let mut stroke = |from: [f64; 2], to: [f64; 2], expected: usize| {
            let screen = |h: &mut Harness, at| {
                let p = h.call("ui.at", json!({"sketch":at}))["result"].clone();
                Pos2::new(p[0].as_f64().unwrap() as f32, p[1].as_f64().unwrap() as f32)
            };
            let (a, b) = (screen(&mut h, from), screen(&mut h, to));
            let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
            h.frame_with_taps(
                vec![Event::PointerMoved(a), button(a, true)],
                PlatformTaps { pen_press: Some(a), pen_down: true, ..Default::default() },
            );
            assert_eq!(curves(&h), expected - 1, "down only places the start");
            assert_eq!(h.app.tool.as_ref().unwrap().pts.len(), 1);
            h.frame_with_taps(vec![Event::PointerMoved(b)], PlatformTaps { pen_down: true, ..Default::default() });
            assert_eq!(curves(&h), expected - 1, "drag previews without creating geometry");
            let preview = h.app.tool.as_ref().unwrap().hover.as_ref().unwrap().0;
            assert!(preview.dist(solidcraft_kernel::api::record::Vec2::new(to[0], to[1])) < 0.5);
            h.frame_with_taps(vec![button(b, false)], PlatformTaps { pen_release: Some(b), ..Default::default() });
            h.settle();
            assert_eq!(curves(&h), expected, "one stroke, one line: {:?}", h.app.status);
        };
        stroke([-25.0, -15.0], [0.0, -15.0], 1);
        stroke([0.1, -14.9], [0.0, 10.0], 2);
        stroke([20.0, 20.0], [35.0, 20.0], 3);
        let sk = sketch(&h);
        assert_eq!(sk.resolve_point("l1.end"), sk.resolve_point("l2.start"), "a nearby start snaps to the last end");
        assert_ne!(sk.resolve_point("l2.end"), sk.resolve_point("l3.start"), "a separate stroke starts its own chain");
        let drawn = lines(&h);
        assert!(drawn[2][0].dist(solidcraft_kernel::api::record::Vec2::new(20.0, 20.0)) < 0.5);
        assert!(
            sk.constraints.iter().any(|c| matches!(c.kind, solidcraft_engine::sketch::ConstraintKind::Horizontal { .. })),
            "stroke inference adds horizontal constraints"
        );
        h.app.run("edit.undo", json!({})).unwrap();
        h.settle();
        assert_eq!(curves(&h), 2, "each stroke is one undo step");
    }
}

#[test]
fn a_lost_pen_stroke_discards_its_preview() {
    use crate::pencil::PlatformTaps;
    use egui::{Event, PointerButton, Pos2};
    let mut h = harness("sketch.line");
    let p = h.call("ui.at", json!({"sketch":[-20.0, -10.0]}))["result"].clone();
    let a = Pos2::new(p[0].as_f64().unwrap() as f32, p[1].as_f64().unwrap() as f32);
    h.frame_with_taps(
        vec![Event::PointerMoved(a), Event::PointerButton { pos: a, button: PointerButton::Primary, pressed: true, modifiers: Default::default() }],
        PlatformTaps { pen_press: Some(a), pen_down: true, ..Default::default() },
    );
    h.frame_with_taps(vec![Event::WindowFocused(false), Event::PointerGone], PlatformTaps { lost: true, ..Default::default() });
    h.settle();
    assert_eq!(curves(&h), 0);
    assert!(h.app.viewport.pen_line_stroke.is_none());
    assert!(h.app.tool.as_ref().unwrap().pts.is_empty());
}

#[test]
fn a_lost_pen_contact_in_a_hidden_tile_does_not_capture_the_next_mouse_click() {
    use crate::pencil::PlatformTaps;
    use egui::{Event, PointerButton, Pos2};
    for native in [false, true] {
        let mut h = harness("sketch.line");
        let screen = |h: &mut Harness, at| {
            let p = h.call("ui.at", json!({"sketch":at}))["result"].clone();
            Pos2::new(p[0].as_f64().unwrap() as f32, p[1].as_f64().unwrap() as f32)
        };
        let (a, b) = (screen(&mut h, [-20.0, -10.0]), screen(&mut h, [20.0, 10.0]));
        let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
        h.frame_with_taps(vec![Event::PointerMoved(a), button(a, true)], PlatformTaps { pen_press: Some(a), pen_down: true, ..Default::default() });
        let owner = h.app.viewport.pen_line_stroke.as_ref().unwrap().0;
        // This owner is not painted while the contact loss and later empty frames arrive.
        h.app.viewport.pen_line_stroke.as_mut().unwrap().0 = Some(if owner == Some(u64::MAX) { u64::MAX - 1 } else { u64::MAX });
        let events = vec![Event::WindowFocused(false), Event::PointerGone];
        if native {
            h.app.raw_input_hook_with_input(
                &h.ctx,
                &mut egui::RawInput::default(),
                crate::input_sources::PointerFrame { lost: true, ..Default::default() },
            );
            h.frame_with(events);
        } else {
            h.frame_with_taps(events, PlatformTaps { lost: true, ..Default::default() });
        }
        h.frames(2);
        if let Some(stroke) = h.app.viewport.pen_line_stroke.as_mut() {
            stroke.0 = owner;
        }
        h.frame_with(vec![Event::WindowFocused(true), Event::PointerMoved(b), button(b, true)]);
        h.frame_with(vec![button(b, false)]);
        h.frames(2);
        assert_eq!(h.app.tool.as_ref().map(|t| t.pts.len()), Some(1), "mouse click starts a fresh line after a hidden contact is lost");
        assert_eq!(curves(&h), 0, "the abandoned pen start did not make a line");
        click_at(&mut h, [-10.0, 15.0]);
        assert_eq!(curves(&h), 1, "the mouse's next click completes its own line");
    }
}

#[test]
fn a_pen_stroke_replays_its_press_after_typing() {
    use crate::input_sources::{Phase, PointerEvent, PointerFrame, Source};
    use crate::pencil::PlatformTaps;
    use egui::{Event, PointerButton, Pos2};
    for native in [false, true] {
        let mut h = harness("sketch.line");
        let screen = |h: &mut Harness, at| {
            let p = h.call("ui.at", json!({"sketch":at}))["result"].clone();
            Pos2::new(p[0].as_f64().unwrap() as f32, p[1].as_f64().unwrap() as f32)
        };
        let (a, b) = (screen(&mut h, [-20.0, -10.0]), screen(&mut h, [20.0, 10.0]));
        let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
        let frame = |phase, pos| {
            let mut e = PointerEvent::new(Source::Pen, 9, phase, pos, 0.0);
            e.buttons = u16::from(phase != Phase::Up);
            e.button = (phase != Phase::Move).then_some(0);
            PointerFrame { events: vec![e], ..Default::default() }
        };
        let events = vec![Event::Text("2".into()), Event::PointerMoved(a), button(a, true)];
        if native {
            h.frame_with_input(events, frame(Phase::Down, a));
            h.frame_with_input(Vec::new(), PointerFrame::default());
        } else {
            h.frame_with_taps(events, PlatformTaps { pen_press: Some(a), pen_down: true, ..Default::default() });
            h.frame_with_taps(Vec::new(), PlatformTaps { pen_down: true, ..Default::default() });
        }
        assert!(h.app.viewport.pen_line_stroke.is_some(), "the deferred pen-down starts its stroke when it replays");
        if native {
            h.frame_with_input(vec![Event::PointerMoved(b)], frame(Phase::Move, b));
            h.frame_with_input(vec![button(b, false)], frame(Phase::Up, b));
        } else {
            h.frame_with_taps(vec![Event::PointerMoved(b)], PlatformTaps { pen_down: true, ..Default::default() });
            h.frame_with_taps(vec![button(b, false)], PlatformTaps { pen_release: Some(b), ..Default::default() });
        }
        h.settle();
        assert_eq!(curves(&h), 1, "the replayed stroke places its segment");
    }
}

#[test]
fn a_lost_pen_press_after_typing_never_replays_a_click() {
    use crate::input_sources::{Phase, PointerEvent, PointerFrame, Source};
    use egui::{Event, PointerButton, Pos2};
    for native in [false, true] {
        for released in [false, true] {
            let mut h = harness("sketch.line");
            let p = h.call("ui.at", json!({"sketch": [-20.0, -10.0]}))["result"].clone();
            let a = Pos2::new(p[0].as_f64().unwrap() as f32, p[1].as_f64().unwrap() as f32);
            let button = |pressed| Event::PointerButton { pos: a, button: PointerButton::Primary, pressed, modifiers: Default::default() };
            let mut events = vec![Event::Text("2".into()), Event::PointerMoved(a), button(true)];
            let mut down = PointerEvent::new(Source::Pen, 9, Phase::Down, a, 0.0);
            down.buttons = 1;
            down.button = Some(0);
            let mut input = PointerFrame { events: vec![down], ..Default::default() };
            if released {
                events.push(button(false));
                let mut up = PointerEvent::new(Source::Pen, 9, Phase::Up, a, 0.1);
                up.button = Some(0);
                input.push(up);
            }
            if native {
                let mut raw = egui::RawInput { events, ..Default::default() };
                h.app.raw_input_hook_with_input(&h.ctx, &mut raw, input);
            } else {
                h.frame_with_input(events, input);
            }
            assert!(h.app.viewport.pen_line_stroke.is_none());
            let lost = PointerFrame { lost: true, ..Default::default() };
            if native {
                let mut raw = egui::RawInput::default();
                h.app.raw_input_hook_with_input(&h.ctx, &mut raw, lost);
                assert!(!raw.events.iter().any(|e| matches!(e, Event::PointerButton { .. })), "a lost deferred pen press never reaches egui");
                h.frame_with(raw.events);
            } else {
                h.frame_with_input(Vec::new(), lost);
            }
            assert!(!h.ctx.input(|i| i.pointer.primary_down()), "a lost deferred pen press never reaches egui");
            assert!(h.app.pen_release.is_none());
            h.frames(2);
            assert!(h.app.tool.as_ref().unwrap().pts.is_empty(), "a lost deferred pen tap leaves no draft point");
            assert!(h.app.viewport.pen_line_stroke.is_none());
            click_at(&mut h, [20.0, 10.0]);
            assert_eq!(h.app.tool.as_ref().unwrap().pts.len(), 1, "the next mouse click starts its own line");
            assert_eq!(curves(&h), 0);
        }
    }
}

#[test]
fn a_cancelled_pen_stroke_keeps_a_finished_chain_finished() {
    use crate::pencil::PlatformTaps;
    use egui::{Event, PointerButton, Pos2};
    for continues in [false, true] {
        let mut h = harness("sketch.line");
        click_at(&mut h, [-25.0, -15.0]);
        click_at(&mut h, [0.0, -15.0]);
        assert_eq!(curves(&h), 1);
        let previous = h.app.tool.as_ref().unwrap().clone();
        let at = if continues { [0.0, -15.0] } else { [20.0, 20.0] };
        let p = h.call("ui.at", json!({"sketch":at}))["result"].clone();
        let a = Pos2::new(p[0].as_f64().unwrap() as f32, p[1].as_f64().unwrap() as f32);
        let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
        h.frame_with_taps(vec![Event::PointerMoved(a), button(a, true)], PlatformTaps { pen_press: Some(a), pen_down: true, ..Default::default() });
        h.app.viewport.pen_line_stroke.as_mut().unwrap().0 = Some(u64::MAX);
        h.frame_with_taps(vec![Event::WindowFocused(false), Event::PointerGone], PlatformTaps { lost: true, ..Default::default() });
        h.frames(2);
        let tool = h.app.tool.as_ref().unwrap();
        if continues {
            assert_eq!(tool.pts, previous.pts, "cancelling a continuation keeps the live chain");
            assert_eq!(tool.picks, previous.picks);
        } else {
            assert!(tool.pts.is_empty(), "cancelling a separate pen stroke keeps its old chain finished");
            assert!(tool.picks.is_empty());
        }
        h.frame_with(vec![Event::WindowFocused(true)]);
        click_at(&mut h, [-10.0, 15.0]);
        assert_eq!(curves(&h), if continues { 2 } else { 1 }, "the next mouse click continues only a live chain");
    }
}

#[test]
fn reported_pen_input_draws_a_segment_without_pencil_mode() {
    use crate::input_sources::{Phase, PointerEvent, PointerFrame, Source};
    use egui::{Event, PointerButton, Pos2};
    let mut h = harness("sketch.line");
    assert!(!h.app.preferences.pencil_mode);
    let screen = |h: &mut Harness, at| {
        let p = h.call("ui.at", json!({"sketch":at}))["result"].clone();
        Pos2::new(p[0].as_f64().unwrap() as f32, p[1].as_f64().unwrap() as f32)
    };
    let (a, b) = (screen(&mut h, [-20.0, -10.0]), screen(&mut h, [20.0, 10.0]));
    for (phase, pos, time) in [(Phase::Down, a, 0.0), (Phase::Move, b, 0.1), (Phase::Up, b, 0.2)] {
        let mut sample = PointerEvent::new(Source::Pen, 7, phase, pos, time);
        sample.buttons = if phase == Phase::Up { 0 } else { 1 };
        sample.button = (phase != Phase::Move).then_some(0);
        let mut events = vec![Event::PointerMoved(pos)];
        if phase != Phase::Move {
            events.push(Event::PointerButton { pos, button: PointerButton::Primary, pressed: phase == Phase::Down, modifiers: Default::default() });
        }
        if phase == Phase::Up {
            events.push(Event::PointerGone);
        }
        h.frame_with_input(events, PointerFrame { events: vec![sample], ..Default::default() });
    }
    h.settle();
    assert_eq!(curves(&h), 1, "{:?}", h.app.status);
    let line = lines(&h)[0];
    assert!(line[0].dist(solidcraft_kernel::api::record::Vec2::new(-20.0, -10.0)) < 0.5);
    assert!(line[1].dist(solidcraft_kernel::api::record::Vec2::new(20.0, 10.0)) < 0.5);
}

#[test]
fn escape_cancels_a_pen_stroke_until_the_tip_lifts() {
    use crate::pencil::PlatformTaps;
    use egui::{Event, PointerButton, Pos2};
    let mut h = harness("sketch.line");
    let screen = |h: &mut Harness, at| {
        let p = h.call("ui.at", json!({"sketch":at}))["result"].clone();
        Pos2::new(p[0].as_f64().unwrap() as f32, p[1].as_f64().unwrap() as f32)
    };
    let (a, b) = (screen(&mut h, [-20.0, -10.0]), screen(&mut h, [20.0, 10.0]));
    let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
    h.frame_with_taps(vec![Event::PointerMoved(a), button(a, true)], PlatformTaps { pen_press: Some(a), pen_down: true, ..Default::default() });
    h.frame_with_taps(vec![Event::PointerMoved(b)], PlatformTaps { pen_down: true, ..Default::default() });
    h.step(&json!({"key":"Escape"})).unwrap();
    h.frame_with_taps(vec![button(b, false)], PlatformTaps { pen_release: Some(b), ..Default::default() });
    h.settle();
    assert_eq!(curves(&h), 0, "Esc keeps the unfinished line out of the sketch");
    assert!(h.app.tool.as_ref().unwrap().pts.is_empty(), "the lift does not restart the chain");
    assert!(h.app.viewport.pen_line_stroke.is_none());
}

#[test]
fn a_pen_stroke_with_the_line_tool_belongs_to_the_one_segment_path() {
    use crate::input_sources::{Phase, PointerEvent, PointerFrame, Source};
    use egui::{Event, PointerButton, Pos2};
    let mut h = harness("sketch.line");
    let screen = |h: &mut Harness, at| {
        let p = h.call("ui.at", json!({"sketch":at}))["result"].clone();
        Pos2::new(p[0].as_f64().unwrap() as f32, p[1].as_f64().unwrap() as f32)
    };
    let (a, b) = (screen(&mut h, [-20.0, -10.0]), screen(&mut h, [20.0, 10.0]));
    for (phase, pos) in [(Phase::Down, a), (Phase::Move, b)] {
        let mut sample = PointerEvent::new(Source::Pen, 7, phase, pos, 0.0);
        sample.buttons = 1;
        sample.button = (phase == Phase::Down).then_some(0);
        let mut events = vec![Event::PointerMoved(pos)];
        if phase == Phase::Down {
            events.push(Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, modifiers: Default::default() });
        }
        h.frame_with_input(events, PointerFrame { events: vec![sample], ..Default::default() });
        assert!(h.app.viewport.pen_line_stroke.is_some(), "the one-segment path owns the stroke from pen-down");
        assert!(h.app.viewport.pen_sketch_stroke.is_none(), "drawing on a face never claims a Line tool stroke");
    }
    h.frame_with_input(vec![Event::WindowFocused(false), Event::PointerGone], PointerFrame { lost: true, ..Default::default() });
    h.settle();
    assert!(h.app.viewport.pen_line_stroke.is_none(), "a lost stroke cancels the one-segment path");
    assert!(h.app.tool.as_ref().unwrap().pts.is_empty());
    assert_eq!(curves(&h), 0);
}

fn wiggle_event(
    source: crate::input_sources::Source,
    phase: crate::input_sources::Phase,
    p: egui::Pos2,
    time: f64,
) -> crate::input_sources::PointerEvent {
    let mut e = crate::input_sources::PointerEvent::new(source, 7, phase, p, time);
    e.buttons = if matches!(phase, crate::input_sources::Phase::Up | crate::input_sources::Phase::Cancel | crate::input_sources::Phase::Leave) {
        0
    } else {
        1
    };
    e.button = matches!(phase, crate::input_sources::Phase::Down | crate::input_sources::Phase::Up).then_some(0);
    e
}

#[test]
fn pen_wiggle_ordinary_strokes_jitter_loops_and_other_sources_do_not_switch() {
    use crate::input_sources::{Phase, Source};
    let streams = [
        (vec![[0., 0.], [6., 0.], [12., 0.], [18., 0.], [24., 0.]], 0.04),
        (vec![[0., 0.], [1., 1.], [-1., -1.], [2., 0.], [-2., 0.], [1., 0.]], 0.04),
        (vec![[0., 0.], [6., 0.], [12., 1.], [11., 0.], [18., 1.], [17., 0.], [24., 1.]], 0.04),
        (vec![[0., 0.], [6., 0.], [0., 0.], [6., 0.]], 0.4),
        (vec![[0., 0.], [6., 0.], [6., 6.], [0., 6.], [0., 0.]], 0.04),
    ];
    for (points, interval) in streams {
        let mut detector = crate::sketch_line_arc::PenWiggle::default();
        for (i, [x, y]) in points.into_iter().enumerate() {
            assert!(!detector.event(&wiggle_event(
                Source::Pen,
                if i == 0 { Phase::Down } else { Phase::Move },
                egui::pos2(x, y),
                i as f64 * interval
            )));
        }
    }
    let mut circle = crate::sketch_line_arc::PenWiggle::default();
    for i in 0..=80 {
        let angle = i as f32 * std::f32::consts::TAU / 80.0;
        let p = egui::pos2(6.0 * cad_geom::det::DetMath::det_cos(angle), 6.0 * cad_geom::det::DetMath::det_sin(angle));
        assert!(
            !circle.event(&wiggle_event(Source::Pen, if i == 0 { Phase::Down } else { Phase::Move }, p, i as f64 * 0.003)),
            "a smooth circle is not a side-to-side shake: sample {i}"
        );
    }
    for source in [Source::Mouse, Source::Touch, Source::Eraser, Source::Unknown] {
        let mut detector = crate::sketch_line_arc::PenWiggle::default();
        for (i, x) in [0., 6., 0., 6.].into_iter().enumerate() {
            assert!(!detector.event(&wiggle_event(source, if i == 0 { Phase::Down } else { Phase::Move }, egui::pos2(x, 0.), i as f64 * 0.04)));
        }
    }
}

#[test]
fn pen_wiggle_broad_reported_backtracks_switch() {
    use crate::input_sources::{Phase, Source};
    for span in [20.0, 70.0, 280.0] {
        let mut detector = crate::sketch_line_arc::PenWiggle::default();
        let switches = [0.0, span, 0.0, span]
            .into_iter()
            .enumerate()
            .filter(|(i, x)| {
                detector.event(&wiggle_event(Source::Pen, if *i == 0 { Phase::Down } else { Phase::Move }, egui::pos2(*x, 0.0), *i as f64 * 0.04))
            })
            .count();
        assert_eq!(switches, 1, "broad backtracks spanning {span} points");
    }
}

#[test]
fn pen_wiggle_coalesced_samples_count_but_predictions_and_cancelled_contacts_do_not() {
    use crate::input_sources::{Phase, Sample, Source};
    let mut detector = crate::sketch_line_arc::PenWiggle::default();
    detector.event(&wiggle_event(Source::Pen, Phase::Down, egui::Pos2::ZERO, 0.0));
    let samples: Vec<_> = [6., 0., 6.]
        .into_iter()
        .enumerate()
        .map(|(i, x)| Sample { pos: egui::pos2(x, 0.), time: (i + 1) as f64 * 0.04, ..Default::default() })
        .collect();
    let mut contact = crate::sketch_line_arc::PenWiggle::default();
    let mut press = wiggle_event(Source::Pen, Phase::Down, egui::Pos2::ZERO, 0.16);
    press.coalesced = samples.clone();
    assert!(!contact.event(&press), "history before pen-down cannot be a drawing gesture");
    let mut e = wiggle_event(Source::Pen, Phase::Move, egui::Pos2::ZERO, 0.01);
    e.predicted = samples.clone();
    assert!(!detector.event(&e));
    e.coalesced = samples;
    e.sample = *e.coalesced.last().unwrap();
    assert!(detector.event(&e));
    assert!(!detector.event(&e), "replayed samples cannot toggle twice");
    assert!(!detector.event(&wiggle_event(Source::Pen, Phase::Down, egui::Pos2::ZERO, 0.0)));
    assert!(!detector.event(&e), "repainting the complete frame, including its press, cannot toggle twice");
    for phase in [Phase::Up, Phase::Cancel, Phase::Leave] {
        let mut detector = crate::sketch_line_arc::PenWiggle::default();
        for (i, x) in [0., 6., 0.].into_iter().enumerate() {
            detector.event(&wiggle_event(Source::Pen, if i == 0 { Phase::Down } else { Phase::Move }, egui::pos2(x, 0.), i as f64 * 0.04));
        }
        assert!(!detector.event(&wiggle_event(Source::Pen, phase, egui::Pos2::ZERO, 0.09)));
        assert!(!detector.event(&wiggle_event(Source::Pen, Phase::Move, egui::pos2(6., 0.), 0.12)));
    }
}

#[test]
fn an_unshaken_pen_stroke_from_the_chain_end_draws_one_line() {
    use crate::input_sources::Phase;
    let mut h = chain_with_pen_shake(false);
    let a = pen_wiggle_screen(&mut h, [0.0, 0.0]);
    let b = pen_wiggle_screen(&mut h, [20.0, 15.0]);
    pen_wiggle_frame(&mut h, Phase::Down, a, 0.0);
    assert!(h.app.viewport.pen_line_stroke.is_some(), "the one-segment path owns the stroke from pen-down");
    pen_wiggle_frame(&mut h, Phase::Move, b, 0.05);
    assert!(!crate::sketch_line_arc::dragging(&h.app), "no temporary arc drag inside the one-segment path");
    assert!(!h.app.viewport.pen_line_wiggle.switched);
    pen_wiggle_frame(&mut h, Phase::Up, b, 0.1);
    h.settle();
    assert_eq!(curves(&h), 2, "{:?}", h.app.status);
    assert!(matches!(sketch(&h).curves.last().unwrap().kind, CurveKind::Line { .. }));
    assert_eq!(tool(&h), Some("sketch.line"));
}

#[test]
fn pen_wiggle_changes_the_live_chain_and_mode_chip_then_lift_places_one_arc() {
    use crate::input_sources::{Phase, PointerFrame, Source};
    use egui::{Event, PointerButton, Pos2};
    let mut h = chain_with_pen_shake(false);
    let screen = |h: &mut Harness, at| {
        let p = h.call("ui.at", json!({"sketch":at}))["result"].clone();
        Pos2::new(p[0].as_f64().unwrap() as f32, p[1].as_f64().unwrap() as f32)
    };
    h.call("ui.resize", json!({"width":1280,"height":720}));
    h.settle();
    let a = screen(&mut h, [0., 0.]);
    let b = screen(&mut h, [20., 15.]);
    pen_wiggle_frame(&mut h, Phase::Down, a, 0.0);
    pen_wiggle_frame(&mut h, Phase::Move, b, 0.05);
    for (i, x) in [6., 0., 6.].into_iter().enumerate() {
        pen_wiggle_frame(&mut h, Phase::Move, b + egui::vec2(x, 0.), 0.1 + i as f64 * 0.05);
    }
    assert_eq!(tool(&h), Some("sketch.arc.tangent"));
    assert!(h.app.viewport.pen_line_stroke.is_some(), "the shake switches inside the one-segment stroke that owns the contact");
    assert_eq!(h.app.tool.as_ref().and_then(crate::sketch_line_arc::shown_label), Some("Tangent Arc"));
    assert_eq!(crate::scenario::count_of("line_arc_mode_chip"), Some(1.0));
    assert_eq!(curves(&h), 1, "shake changes only the draft");
    // A second deliberate shake switches back, then a third chooses the arc again.
    for (n, expected) in [(1, "Line"), (2, "Tangent Arc")] {
        for (i, x) in [0., 6., 0., 6.].into_iter().enumerate() {
            let e = wiggle_event(Source::Pen, Phase::Move, b + egui::vec2(x, 0.), n as f64 + i as f64 * 0.05);
            h.frame_with_input(vec![Event::PointerMoved(e.sample.pos)], PointerFrame { events: vec![e], ..Default::default() });
        }
        assert_eq!(h.app.tool.as_ref().and_then(crate::sketch_line_arc::shown_label), Some(expected));
        assert_eq!(crate::scenario::count_of("line_arc_mode_chip"), Some(if n == 1 { 2.0 } else { 1.0 }));
    }
    let mut e = wiggle_event(Source::Pen, Phase::Up, b, 2.3);
    e.buttons = 0;
    e.button = Some(0);
    h.frame_with_input(
        vec![Event::PointerButton { pos: b, button: PointerButton::Primary, pressed: false, modifiers: Default::default() }],
        PointerFrame { events: vec![e], ..Default::default() },
    );
    h.settle();
    assert_eq!(curves(&h), 2, "{:?}", h.app.status);
    assert!(sketch(&h).curves.iter().any(|c| matches!(c.kind, CurveKind::Arc { .. })));
    assert!(h.app.viewport.pen_line_stroke.is_none());
    let c = screen(&mut h, [35., 30.]);
    pen_wiggle_frame(&mut h, Phase::Down, b, 3.0);
    assert!(h.app.viewport.pen_line_stroke.is_some(), "the next stroke can continue in arc mode");
    pen_wiggle_frame(&mut h, Phase::Move, c, 3.05);
    pen_wiggle_frame(&mut h, Phase::Up, c, 3.1);
    h.settle();
    assert_eq!(curves(&h), 3, "{:?}", h.app.status);
    assert_eq!(sketch(&h).curves.iter().filter(|c| matches!(c.kind, CurveKind::Arc { .. })).count(), 2);
}

#[test]
fn pen_wiggle_rejects_bad_samples_buttons_and_other_contacts() {
    use crate::input_sources::{Phase, Source};
    for interrupt in ["barrel", "outside", "new_contact"] {
        let mut detector = crate::sketch_line_arc::PenWiggle::default();
        for (i, x) in [0., 6., 0.].into_iter().enumerate() {
            detector.event(&wiggle_event(Source::Pen, if i == 0 { Phase::Down } else { Phase::Move }, egui::pos2(x, 0.), i as f64 * 0.04));
        }
        let mut e = wiggle_event(Source::Pen, Phase::Move, egui::pos2(6., 0.), 0.12);
        match interrupt {
            "barrel" => e.buttons = 3,
            "outside" => e.on_canvas = false,
            _ => e.id = 8,
        }
        assert!(!detector.event(&e));
    }
    let mut detector = crate::sketch_line_arc::PenWiggle::default();
    detector.event(&wiggle_event(Source::Pen, Phase::Down, egui::Pos2::ZERO, 0.0));
    for (p, time) in [(egui::pos2(f32::NAN, 0.), 0.01), (egui::Pos2::ZERO, f64::INFINITY), (egui::pos2(6., 0.), -1.)] {
        assert!(!detector.event(&wiggle_event(Source::Pen, Phase::Move, p, time)));
    }
    assert!(!detector.event(&wiggle_event(Source::Pen, Phase::Move, egui::pos2(6., 0.), 0.05)));
    assert!(!detector.event(&wiggle_event(Source::Pen, Phase::Move, egui::Pos2::ZERO, 0.10)));
    assert!(!detector.event(&wiggle_event(Source::Pen, Phase::Move, egui::pos2(6., 0.), 0.5)), "late second reversal starts again");
}

fn pen_wiggle_frame(h: &mut Harness, phase: crate::input_sources::Phase, p: egui::Pos2, time: f64) {
    use crate::input_sources::{Phase, PointerFrame, Source};
    use egui::{Event, PointerButton};
    let mut e = wiggle_event(Source::Pen, phase, p, time);
    if phase == Phase::Up {
        e.buttons = 0;
        e.button = Some(0);
    }
    let mut events = vec![Event::PointerMoved(p)];
    if phase != Phase::Move {
        events.push(Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: phase == Phase::Down, modifiers: Default::default() });
    }
    h.frame_with_input(events, PointerFrame { events: vec![e], ..Default::default() });
}

/// Lines placed by taps: the shake comes with the pen hovering, tip up. An ELAN pen on Linux
/// shook up and down about 18 points with a turn every 80 to 100 ms; here at 125 Hz.
#[test]
fn pen_wiggle_a_shake_in_the_air_between_taps_switches() {
    use crate::input_sources::{Phase, PointerFrame, Source};
    use egui::Event;
    let hover = |h: &mut Harness, p: egui::Pos2, time: f64| {
        let mut e = wiggle_event(Source::Pen, Phase::Move, p, time);
        e.buttons = 0;
        h.frame_with_input(vec![Event::PointerMoved(p)], PointerFrame { events: vec![e], ..Default::default() });
    };
    for on in [false, true] {
        // Off is a default install.
        let mut h = if on { chain_with_pen_shake(false) } else { chain_with_a_line(false) };
        let b = pen_wiggle_screen(&mut h, [20., 15.]);
        // Moving over to where the next point goes is not a shake.
        for i in 0..40 {
            hover(&mut h, b + egui::vec2(-40. + i as f32, 0.), i as f64 * 0.008);
        }
        assert_eq!(tool(&h), Some("sketch.line"));
        for i in 0..30 {
            let phase = (i % 22) as f32 / 11.;
            let y = 18. * if phase <= 1. { phase } else { 2. - phase };
            hover(&mut h, b + egui::vec2(0., y), 0.4 + i as f64 * 0.008);
        }
        assert_eq!(tool(&h), Some(if on { "sketch.arc.tangent" } else { "sketch.line" }), "shake option {on}");
    }
}

#[test]
fn pen_wiggle_a_short_shaken_stroke_is_an_arc_even_inside_the_pen_tap_distance() {
    use crate::input_sources::Phase;
    let mut h = chain_with_pen_shake(false);
    let at = h.call("ui.at", json!({"sketch":[0.,0.]}))["result"].clone();
    let a = egui::pos2(at[0].as_f64().unwrap() as f32, at[1].as_f64().unwrap() as f32);
    let b = a + egui::vec2(0., -10.);
    pen_wiggle_frame(&mut h, Phase::Down, a, 0.0);
    pen_wiggle_frame(&mut h, Phase::Move, b, 0.05);
    for (i, x) in [6., 0., 6.].into_iter().enumerate() {
        pen_wiggle_frame(&mut h, Phase::Move, b + egui::vec2(x, 0.), 0.1 + i as f64 * 0.05);
    }
    assert_eq!(tool(&h), Some("sketch.arc.tangent"));
    assert!(h.ctx.input(|i| i.pointer.could_any_button_be_click()), "the shake stayed inside the pen tap allowance");
    pen_wiggle_frame(&mut h, Phase::Up, b, 0.25);
    h.settle();
    assert_eq!(curves(&h), 2, "{:?}", h.app.status);
    assert!(sketch(&h).curves.iter().any(|c| matches!(c.kind, CurveKind::Arc { .. })));
}

/// A shake that stays near the press, then a half-second pause to look at the arc: the pause
/// is not a held selection, so the arc stays and the lift places it.
#[test]
fn pen_wiggle_a_pause_after_a_small_shake_keeps_the_arc() {
    use crate::input_sources::Phase;
    let mut h = chain_with_pen_shake(false);
    let at = h.call("ui.at", json!({"sketch":[0.,0.]}))["result"].clone();
    let a = egui::pos2(at[0].as_f64().unwrap() as f32, at[1].as_f64().unwrap() as f32);
    let b = a + egui::vec2(0., -10.);
    pen_wiggle_frame(&mut h, Phase::Down, a, 0.0);
    pen_wiggle_frame(&mut h, Phase::Move, b, 0.05);
    for (i, x) in [6., 0., 6.].into_iter().enumerate() {
        pen_wiggle_frame(&mut h, Phase::Move, b + egui::vec2(x, 0.), 0.1 + i as f64 * 0.05);
    }
    assert_eq!(tool(&h), Some("sketch.arc.tangent"));
    h.frames(45);
    assert!(!crate::select_other::holding(&h.app), "the pause armed a held selection");
    assert_eq!(tool(&h), Some("sketch.arc.tangent"), "the pause threw the arc away");
    pen_wiggle_frame(&mut h, Phase::Up, b, 1.0);
    h.settle();
    assert_eq!(curves(&h), 2, "{:?}", h.app.status);
    assert!(sketch(&h).curves.iter().any(|c| matches!(c.kind, CurveKind::Arc { .. })));
}

#[test]
fn pen_wiggle_the_final_real_samples_on_lift_can_complete_a_shake() {
    use crate::input_sources::{Phase, Sample, Source};
    let mut detector = crate::sketch_line_arc::PenWiggle::default();
    detector.event(&wiggle_event(Source::Pen, Phase::Down, egui::Pos2::ZERO, 0.0));
    let mut lift = wiggle_event(Source::Pen, Phase::Up, egui::pos2(6., 0.), 0.15);
    lift.buttons = 0;
    lift.button = Some(0);
    lift.coalesced = vec![
        Sample { pos: egui::pos2(6., 0.), time: 0.05, ..Default::default() },
        Sample { pos: egui::pos2(0., 0.), time: 0.10, ..Default::default() },
    ];
    assert!(detector.event(&lift));
    assert!(!detector.event(&wiggle_event(Source::Pen, Phase::Move, egui::pos2(0., 0.), 0.2)), "the lift ended this contact");
}

#[test]
fn pen_wiggle_sideways_travel_does_not_supply_the_backtracking_distance() {
    use crate::input_sources::{Phase, Source};
    let mut detector = crate::sketch_line_arc::PenWiggle::default();
    for (i, [x, y]) in [[0., 0.], [6., 0.], [6., 3.], [5., -3.], [6., 3.]].into_iter().enumerate() {
        assert!(
            !detector.event(&wiggle_event(Source::Pen, if i == 0 { Phase::Down } else { Phase::Move }, egui::pos2(x, y), i as f64 * 0.04)),
            "sideways motion is not five points of reverse travel"
        );
    }
}

fn pen_wiggle_screen(h: &mut Harness, point: [f64; 2]) -> egui::Pos2 {
    let at = h.call("ui.at", json!({"sketch":point}))["result"].clone();
    egui::pos2(at[0].as_f64().unwrap() as f32, at[1].as_f64().unwrap() as f32)
}

#[test]
fn pen_wiggle_a_deferred_press_retains_its_reported_contact() {
    use crate::input_sources::{Phase, PointerFrame, Source};
    use egui::{Event, PointerButton};
    for batched in [false, true] {
        let mut h = chain_with_pen_shake(false);
        let a = pen_wiggle_screen(&mut h, [0., 0.]);
        let b = pen_wiggle_screen(&mut h, [20., 15.]);
        let mut reported = vec![wiggle_event(Source::Pen, Phase::Down, a, 0.0)];
        // A key release is part of the typing stream, without changing the live Length box.
        let mut events = vec![
            Event::Key { key: egui::Key::A, physical_key: None, pressed: false, repeat: false, modifiers: Default::default() },
            Event::PointerMoved(a),
            Event::PointerButton { pos: a, button: PointerButton::Primary, pressed: true, modifiers: Default::default() },
        ];
        if batched {
            let mut moved = wiggle_event(Source::Pen, Phase::Move, b + egui::vec2(6., 0.), 0.2);
            moved.coalesced = [(b, 0.05), (b + egui::vec2(6., 0.), 0.1), (b, 0.15)]
                .into_iter()
                .map(|(pos, time)| crate::input_sources::Sample { pos, time, ..Default::default() })
                .collect();
            reported.push(moved);
            events.push(Event::PointerMoved(b + egui::vec2(6., 0.)));
        }
        h.frame_with_input(events, PointerFrame { events: reported, ..Default::default() });
        assert!(h.app.viewport.pen_line_stroke.is_none());
        h.frame_with_input(Vec::new(), PointerFrame::default());
        assert!(h.app.viewport.pen_line_stroke.is_some());
        if !batched {
            pen_wiggle_frame(&mut h, Phase::Move, b, 0.05);
            for (i, x) in [6., 0., 6.].into_iter().enumerate() {
                pen_wiggle_frame(&mut h, Phase::Move, b + egui::vec2(x, 0.), 0.1 + i as f64 * 0.05);
            }
        }
        assert_eq!(tool(&h), Some("sketch.arc.tangent"), "the replayed press seeds this contact's shake, batched={batched}");
        pen_wiggle_frame(&mut h, Phase::Up, b, 0.3);
        h.settle();
        assert!(matches!(sketch(&h).curves.last().unwrap().kind, CurveKind::Arc { .. }));
    }
}

#[test]
fn pen_wiggle_two_shakes_in_one_frame_keep_both_switches() {
    use crate::input_sources::{Phase, PointerFrame, Source};
    use egui::Event;
    for coalesced in [false, true] {
        let mut h = chain_with_pen_shake(false);
        let a = pen_wiggle_screen(&mut h, [0., 0.]);
        let end = a + egui::vec2(20., 0.);
        pen_wiggle_frame(&mut h, Phase::Down, a, 0.0);
        let events: Vec<_> = [(6., 0.05), (0., 0.1), (6., 0.15), (0., 0.65), (6., 0.7), (0., 0.75), (20., 0.8)]
            .into_iter()
            .map(|(x, time)| wiggle_event(Source::Pen, Phase::Move, a + egui::vec2(x, 0.), time))
            .collect();
        let input = if coalesced {
            let mut event = events.last().unwrap().clone();
            event.coalesced = events.iter().map(|e| e.sample).collect();
            vec![event]
        } else {
            events
        };
        h.frame_with_input(vec![Event::PointerMoved(end)], PointerFrame { events: input, ..Default::default() });
        assert_eq!(tool(&h), Some("sketch.line"), "two shakes switch to Arc and back, coalesced={coalesced}");
        assert!(h.app.viewport.pen_line_wiggle.switched);
        pen_wiggle_frame(&mut h, Phase::Up, end, 0.85);
        h.settle();
        assert_eq!(curves(&h), 2);
        assert!(matches!(sketch(&h).curves.last().unwrap().kind, CurveKind::Line { .. }));
    }
}

#[test]
fn pen_wiggle_lost_contact_restores_the_line_chain_after_an_arc_switch() {
    use crate::input_sources::{Phase, PointerFrame};
    for hidden in [false, true] {
        let mut h = chain_with_pen_shake(false);
        let a = pen_wiggle_screen(&mut h, [0., 0.]);
        let b = pen_wiggle_screen(&mut h, [20., 15.]);
        pen_wiggle_frame(&mut h, Phase::Down, a, 0.0);
        pen_wiggle_frame(&mut h, Phase::Move, b, 0.05);
        for (i, x) in [6., 0., 6.].into_iter().enumerate() {
            pen_wiggle_frame(&mut h, Phase::Move, b + egui::vec2(x, 0.), 0.1 + i as f64 * 0.05);
        }
        assert_eq!(tool(&h), Some("sketch.arc.tangent"));
        if hidden {
            h.app.viewport.pen_line_stroke.as_mut().unwrap().0 = Some(u64::MAX);
        }
        h.frame_with_input(vec![egui::Event::WindowFocused(false), egui::Event::PointerGone], PointerFrame { lost: true, ..Default::default() });
        assert_eq!(tool(&h), Some("sketch.line"), "contact loss restores the chain before painting, hidden={hidden}");
        assert!(h.app.viewport.pen_line_stroke.is_none());
        assert_eq!(curves(&h), 1);
        h.frame_with(vec![egui::Event::WindowFocused(true)]);
        click_at(&mut h, [20., 15.]);
        assert!(matches!(sketch(&h).curves.last().unwrap().kind, CurveKind::Line { .. }));
    }
}

#[test]
fn pen_wiggle_a_typed_length_keeps_a_deliberate_line_switch_through_lift() {
    use crate::input_sources::{Phase, PointerFrame};
    let mut h = chain_with_pen_shake(true);
    leave_and_rest(&mut h, [0., 0.], REST);
    assert_eq!(tool(&h), Some("sketch.arc.tangent"));
    h.app.preferences.line_hover_tangent_arc = false;
    h.app.preferences.first_dimension_scales = false;
    let a = pen_wiggle_screen(&mut h, [0., 0.]);
    pen_wiggle_frame(&mut h, Phase::Down, a, 0.0);
    for (i, x) in [6., 0., 6.].into_iter().enumerate() {
        pen_wiggle_frame(&mut h, Phase::Move, a + egui::vec2(x, 0.), 0.05 + i as f64 * 0.05);
    }
    assert_eq!(tool(&h), Some("sketch.line"));
    h.ctx.memory_mut(|m| m.request_focus(crate::sketch_dims::box_id(0)));
    h.frame_with_input(vec![egui::Event::Text("30".into())], PointerFrame::default());
    assert!(h.app.tool.as_ref().unwrap().dims.iter().any(|b| b.label == "Length" && b.locked && b.value == "30"));
    h.frame_with_input(Vec::new(), PointerFrame::default());
    assert!(h.app.viewport.pen_line_wiggle.switched, "typing does not turn a deliberate switch into a tap");
    pen_wiggle_frame(&mut h, Phase::Up, a + egui::vec2(6., 0.), 0.3);
    h.settle();
    assert_eq!(tool(&h), Some("sketch.line"));
    assert_eq!(curves(&h), 2, "the typed Line draft is placed");
    let last = *lines(&h).last().unwrap();
    assert!((last[0].dist(last[1]) - 30.).abs() < 1e-6);
}

#[test]
fn pen_shake_option_on_switches_to_an_arc_and_off_keeps_the_line() {
    use crate::input_sources::Phase;
    for on in [true, false] {
        // Off is a default install.
        let mut h = if on { chain_with_pen_shake(false) } else { chain_with_a_line(false) };
        let a = pen_wiggle_screen(&mut h, [0., 0.]);
        let b = pen_wiggle_screen(&mut h, [20., 15.]);
        pen_wiggle_frame(&mut h, Phase::Down, a, 0.0);
        pen_wiggle_frame(&mut h, Phase::Move, b, 0.05);
        for (i, x) in [30., 0., 30.].into_iter().enumerate() {
            pen_wiggle_frame(&mut h, Phase::Move, b + egui::vec2(x, 0.), 0.1 + i as f64 * 0.05);
        }
        assert_eq!(tool(&h), Some(if on { "sketch.arc.tangent" } else { "sketch.line" }), "shake option {on}");
        pen_wiggle_frame(&mut h, Phase::Up, b + egui::vec2(30., 0.), 0.3);
        h.settle();
        assert_eq!(curves(&h), 2, "{:?}", h.app.status);
        let sk = sketch(&h);
        let placed = &sk.curves.last().unwrap().kind;
        if on {
            assert!(matches!(placed, CurveKind::Arc { .. }), "on: the shaken stroke places a tangent arc");
        } else {
            assert!(matches!(placed, CurveKind::Line { .. }), "off: the same stroke places a line, as before");
        }
    }
}

fn pen_hover_frame(h: &mut Harness, p: egui::Pos2, time: f64) {
    use crate::input_sources::{Phase, PointerFrame, Source};
    let mut e = wiggle_event(Source::Pen, Phase::Move, p, time);
    e.buttons = 0;
    h.frame_with_input(vec![egui::Event::PointerMoved(p)], PointerFrame { events: vec![e], ..Default::default() });
}

/// One shake about `p` that ends on it, the tip up or down.
fn pen_shake(h: &mut Harness, p: egui::Pos2, time: f64, hover: bool) {
    for (i, x) in [0., 12., 0., 12., 0.].into_iter().enumerate() {
        let (at, time) = (p + egui::vec2(x, 0.), time + i as f64 * 0.05);
        if hover {
            pen_hover_frame(h, at, time);
        } else {
            pen_wiggle_frame(h, crate::input_sources::Phase::Move, at, time);
        }
    }
}

/// [`chain_with_a_line`] with each of the Line tool's two options on or off.
fn chain_with_options(shake: bool, by_direction: bool) -> Harness {
    let mut h = chain_with_a_line(false);
    h.app.preferences.line_pen_shake_tangent_arc = shake;
    h.app.preferences.line_arc_by_direction = by_direction;
    h.settle();
    h
}

/// The shake next to Arc start follows the pointer, each on and off, the tip down and hovering.
/// The line runs along +X into (0, 0) and the arc ends at (10, 20), nearer sideways: by direction
/// it leaves square, radius 25 about (25, 0); else tangent, radius 12.5 about (0, 12.5).
#[test]
fn pen_shake_and_arc_by_direction_work_together_and_apart() {
    use crate::input_sources::Phase;
    for (shake, by_direction, hover) in (0..8).map(|n| (n & 1 != 0, n & 2 != 0, n & 4 != 0)) {
        for shakes in 1..=3 {
            let case = format!("shake {shake}, by direction {by_direction}, hover {hover}, shakes {shakes}");
            let mut h = chain_with_options(shake, by_direction);
            let (a, b) = (pen_wiggle_screen(&mut h, [0., 0.]), pen_wiggle_screen(&mut h, [10., 20.]));
            if !hover {
                pen_wiggle_frame(&mut h, Phase::Down, a, 0.0);
                pen_wiggle_frame(&mut h, Phase::Move, b, 0.05);
            }
            for n in 1..=shakes {
                pen_shake(&mut h, b, n as f64, hover);
                let arc = shake && n % 2 == 1;
                assert_eq!(tool(&h), Some(if arc { "sketch.arc.tangent" } else { "sketch.line" }), "{case}, after {n}");
                let says = match (shake, arc) {
                    (false, _) => None,
                    (true, false) => Some("Line"),
                    (true, true) if by_direction => Some("Perpendicular Arc"),
                    (true, true) => Some("Tangent Arc"),
                };
                assert_eq!(label(&h), says, "{case}, after {n}");
            }
            let arc = shake && shakes % 2 == 1;
            let at = shakes as f64 + 1.0;
            if hover {
                // A tap places the arc. Off the drawing it would end a chain of lines, so a line is a stroke.
                pen_wiggle_frame(&mut h, Phase::Down, if arc { b } else { a }, at);
                pen_wiggle_frame(&mut h, Phase::Move, b, at + 0.02);
            }
            pen_wiggle_frame(&mut h, Phase::Up, b, at + 0.05);
            h.settle();
            let sk = sketch(&h);
            assert_eq!(sk.curves.len(), 2, "{case}: {:?}", h.app.status);
            assert_eq!(matches!(sk.curves[1].kind, CurveKind::Arc { .. }), arc, "{case}");
            if arc {
                let centre = if by_direction { [25., 0.] } else { [0., 12.5] };
                assert!(last_arc(&sk).0.dist(cad_values::Vec2::new(centre[0], centre[1])) < 1e-6, "{case}: {:?}", last_arc(&sk));
                assert_eq!((square_between(&sk, 0, 1), tangent_between(&sk, 0, 1)), (by_direction, !by_direction), "{case}");
            }
            // It stays on what the shake chose, and Undo takes back only the segment.
            let now = Some(if arc { "sketch.arc.tangent" } else { "sketch.line" });
            assert_eq!(tool(&h), now, "{case}: after placing");
            h.app.run("edit.undo", json!({})).unwrap();
            h.frames(2);
            assert_eq!((curves(&h), tool(&h)), (1, now), "{case}: after Undo");
        }
    }
}

/// Arcs a shake asked for are the Draw row's: a pause on the point keeps them, the row goes back to
/// lines, and turning its option off ends them.
#[test]
fn pen_shake_arcs_are_the_draw_rows() {
    for turn_off in [false, true] {
        let mut h = chain_with_options(true, true);
        h.app.preferences.line_hover_tangent_arc = true;
        let b = pen_wiggle_screen(&mut h, [20., 15.]);
        pen_shake(&mut h, b, 1.0, true);
        leave_and_rest(&mut h, [0., 0.], REST);
        assert_eq!(tool(&h), Some("sketch.arc.tangent"), "a rest does not undo the shake");
        if turn_off {
            h.app.preferences.line_arc_by_direction = false;
        } else {
            let line = crate::scenario::handle_at("sketch_palette:line_draw:line").expect("the Draw row");
            h.call("ui.click", json!({"x": line.x, "y": line.y}));
        }
        h.settle();
        assert_eq!(h.app.tool.as_ref().map(|t| (t.cmd, t.pts.len())), Some(("sketch.line", 1)), "turned off {turn_off}");
    }
}

/// Shaken right over the chain's last point, where a tap leaves the pen: the shake's own swings do
/// not choose the arc's start. Going back onto the point and leaving it does.
#[test]
fn pen_shake_over_the_last_point_leaves_the_arcs_start_open() {
    let mut h = chain_with_options(true, true);
    let a = pen_wiggle_screen(&mut h, [0., 0.]);
    for i in 0..45 {
        let phase = (i % 22) as f32 / 11.;
        let y = -18. * if phase <= 1. { phase } else { 2. - phase };
        pen_hover_frame(&mut h, a + egui::vec2(0., y), 1.0 + i as f64 * 0.008);
    }
    assert_eq!(tool(&h), Some("sketch.arc.tangent"));
    let hover_to = |h: &mut Harness, at, time| {
        let p = pen_wiggle_screen(h, at);
        pen_hover_frame(h, p, time);
    };
    hover_to(&mut h, [0., 15.], 1.4);
    assert_eq!(label(&h), Some("Perpendicular Arc"));
    hover_to(&mut h, [20., 5.], 2.0);
    assert_eq!(label(&h), Some("Tangent Arc"), "nothing was chosen, so the start follows the pen");
    for (i, at) in [[0., 0.], [0., 5.], [20., 5.]].into_iter().enumerate() {
        hover_to(&mut h, at, 3.0 + i as f64);
    }
    assert_eq!(label(&h), Some("Perpendicular Arc"), "leaving the point chooses");
}

/// A stroke that goes on from an arc chain's last point leaves it the way the pen goes. To
/// (20, 10) square, that is radius 12.5 about (12.5, 0); tangent, radius 25 about (0, 25). With the
/// shake off, the pen drags an arc out as a mouse does, and gives the same arc.
#[test]
fn pen_stroke_from_the_last_point_of_an_arc_chain_goes_by_direction() {
    use crate::input_sources::Phase;
    for shake in [false, true] {
        for (off, centre) in [([0., 5.], [12.5, 0.]), ([5., 0.], [0., 25.])] {
            let mut h = chain_with_options(shake, true);
            switch_kind(&mut h);
            for (i, (phase, at)) in
                [(Phase::Down, [0., 0.]), (Phase::Move, off), (Phase::Move, [20., 10.]), (Phase::Up, [20., 10.])].into_iter().enumerate()
            {
                let p = pen_wiggle_screen(&mut h, at);
                pen_wiggle_frame(&mut h, phase, p, i as f64 * 0.1);
                if i == 2 {
                    assert_eq!((crate::sketch_line_arc::dragging(&h.app), h.app.viewport.pen_line_stroke.is_some()), (!shake, shake));
                }
            }
            h.settle();
            let sk = sketch(&h);
            assert_eq!(sk.curves.len(), 2, "shake {shake}: {:?}", h.app.status);
            assert!(last_arc(&sk).0.dist(cad_values::Vec2::new(centre[0], centre[1])) < 1e-6, "shake {shake}: {:?}", last_arc(&sk));
            assert_eq!(tool(&h), Some("sketch.arc.tangent"));
        }
    }
}

/// A locked length still refuses the switch, and a chain's first segment stays a line, with either
/// setting of the other option.
#[test]
fn pen_shake_switches_neither_a_locked_length_nor_the_first_segment() {
    use crate::input_sources::{Phase, PointerFrame};
    for by_direction in [false, true] {
        let mut h = chain_with_options(true, by_direction);
        h.app.preferences.first_dimension_scales = false;
        let (a, b) = (pen_wiggle_screen(&mut h, [0., 0.]), pen_wiggle_screen(&mut h, [20., 15.]));
        pen_wiggle_frame(&mut h, Phase::Down, a, 0.0);
        pen_wiggle_frame(&mut h, Phase::Move, b, 0.05);
        h.ctx.memory_mut(|m| m.request_focus(crate::sketch_dims::box_id(0)));
        h.frame_with_input(vec![egui::Event::Text("30".into())], PointerFrame::default());
        h.frame_with_input(Vec::new(), PointerFrame::default());
        assert!(h.app.tool.as_ref().unwrap().dims.iter().any(|b| b.locked && b.value == "30"));
        pen_shake(&mut h, b, 1.0, false);
        assert_eq!(tool(&h), Some("sketch.line"), "locked, by direction {by_direction}");

        let mut h = harness("sketch.line");
        h.app.preferences.line_pen_shake_tangent_arc = true;
        h.app.preferences.line_arc_by_direction = by_direction;
        let a = pen_wiggle_screen(&mut h, [-20., 0.]);
        pen_wiggle_frame(&mut h, Phase::Down, a, 0.0);
        pen_shake(&mut h, a + egui::vec2(80., 0.), 1.0, false);
        assert_eq!(tool(&h), Some("sketch.line"), "first segment, by direction {by_direction}");
        pen_wiggle_frame(&mut h, Phase::Up, a + egui::vec2(80., 0.), 2.0);
        h.settle();
        assert!(matches!(sketch(&h).curves[..], [ref c] if matches!(c.kind, CurveKind::Line { .. })));
    }
}
