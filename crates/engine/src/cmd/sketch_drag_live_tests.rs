//! Live drags (`sketch.drag` with `live: true`): each frame solves the sketch once, without a
//! rank analysis, and evaluates nothing after it; the gesture's end evaluates the model once.

use serde_json::Value;
use solidcore_record::Vec3;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;

use super::solve_counts;
use crate::Session;
use crate::cmd::sketch_project::refresh_count;

#[test]
fn determined_pattern_geometry_does_not_attempt_conflicting_held_solves() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5, 5], "p1": [6.5, 6.5]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": 1.5}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": 1.5}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["l1.start"]}));
    let pattern = run(
        &mut s,
        "sketch.pattern.rectangular",
        json!({"entities": ["l1", "l2", "l3", "l4"], "count": 3, "count2": 3, "spacing": 2.2, "spacing2": -2.2}),
    );
    let line = pattern["curves"][0].as_str().expect("a patterned line");
    let endpoint = format!("{line}.start");
    let before = sketch_of(&s);
    assert!(!before.curve_locked(before.curve_index(line).expect("patterned line index")));
    for entity in [line, endpoint.as_str()] {
        for live in [true, false] {
            reset(&mut s);
            let result = run(&mut s, "sketch.drag", json!({"entity": entity, "from": [5, 5], "to": [9, 12], "live": live}));
            assert_eq!(result["reached"], json!(0.0));
            assert_eq!(result["at"], json!([5.0, 5.0]));
            assert_eq!(result["sketch"]["solved"], json!(true));
            let full = usize::from(!live);
            assert_eq!(solve_counts::take(), (full, full), "no held solve for determined geometry");
            assert_eq!(sketch_of(&s), before);
        }
    }
    reset(&mut s);
    run(&mut s, "sketch.move_point", json!({"point": endpoint, "to": [9, 12]}));
    assert_eq!(solve_counts::take(), (1, 1), "move_point also skips held solves");
    assert_eq!(sketch_of(&s), before);

    // A cached determined report must not suppress an outstanding dimension edit.
    let dimension = before
        .constraints
        .iter()
        .find(|c| matches!(c.kind, solidcraft_sketch::ConstraintKind::Length { l: 0, .. }))
        .and_then(|c| c.param.as_ref())
        .expect("the first line's dimension");
    s.doc_mut().params.iter_mut().find(|p| &p.name == dimension).expect("dimension parameter").expr = "3".into();
    run(&mut s, "sketch.drag", json!({"entity": line, "from": [5, 5], "to": [9, 12], "live": true}));
    assert!((pt(&s, "l1.start").dist(pt(&s, "l1.end")) - 3.0).abs() < 1e-6);
}

/// A dimension between two lines on a wall is the angle between them: it is measured, solved
/// and given a parameter (the solver's Angle), not refused as a planar-only kind.
#[test]
fn a_dimension_between_two_lines_on_a_wall_is_their_angle() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10, "body_name": "Wall"}));
    let wall = curved_face_at(&s, [5.0, 0.0, 5.0]);
    run(&mut s, "sketch.create", json!({"plane": {"body": "Wall", "index": wall, "face": [5.0, 0.0, 5.0]}}));
    run(&mut s, "sketch.line", json!({"points": [[0.0, 1.0], [4.0, 1.0]]}));
    run(&mut s, "sketch.line", json!({"points": [[0.0, 1.0], [3.0, 4.0]]}));
    let d = run(&mut s, "sketch.dimension", json!({"entities": ["l1", "l2"]}));
    assert_eq!(d["type"], "AngularDimension", "{d}");
    assert!(d["param"].is_string(), "{d}");
    // The chart angle is 45 degrees; the wall's metric bends it a little (circumference against
    // height), so it is measured near 45 rather than exactly, and it solves.
    let measured = d["measured"].as_f64().expect("a measured angle");
    assert!((43.0..45.5).contains(&measured), "{d}");
    assert_eq!(d["sketch"]["solved"], true, "{d}");
}

/// A length dimension on one line of a wall solves: the chart line's own length is what the
/// dimension measures, so it is not refused as a conflict or as already determined (#12660).
#[test]
fn a_length_dimension_on_a_wall_line_solves() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10, "body_name": "Wall"}));
    let wall = curved_face_at(&s, [5.0, 0.0, 5.0]);
    run(&mut s, "sketch.create", json!({"plane": {"body": "Wall", "index": wall, "face": [5.0, 0.0, 5.0]}}));
    run(&mut s, "sketch.line", json!({"points": [[0.0, 1.0], [4.0, 1.0]]}));
    run(&mut s, "sketch.line", json!({"points": [[0.0, 1.0], [3.0, 4.0]]}));
    let d = run(&mut s, "sketch.dimension", json!({"entities": ["l1"]}));
    assert!(d["param"].is_string(), "{d}");
    // The drawn line is 4 chart units long; the wall's metric bends the intrinsic length a
    // little, so the dimension measures near 4 mm rather than exactly, and it solves.
    let measured = d["measured"].as_f64().expect("a measured length");
    assert!((3.5..4.6).contains(&measured), "{d}");
    assert_eq!(d["sketch"]["solved"], true, "{d}");
}

/// A sphere's whole skin is one face, and it is now named ("surface"): a sketch on it is made
/// and solves in its chart. Before the name, `strong_face_target` refused it as a face with no
/// supported stable semantic lineage.
#[test]
fn a_sketch_on_a_sphere_finds_its_one_face() {
    let mut s = Session::default();
    run(&mut s, "solid.sphere", json!({"radius": 5, "body_name": "Ball"}));
    let ball = curved_face_at(&s, [5.0, 0.0, 0.0]);
    let sketch = run(&mut s, "sketch.create", json!({"plane": {"body": "Ball", "index": ball, "face": [5.0, 0.0, 0.0]}}))["sketch"]
        .as_u64()
        .expect("a surface sketch");
    assert!(matches!(s.doc.feature(sketch).map(|f| &f.kind), Some(solidcraft_doc::FeatureKind::SurfaceSketch { .. })));
    // A line across the sphere draws and lifts back onto it.
    run(&mut s, "sketch.line", json!({"points": [[-1.0, 0.0], [1.0, 0.0]]}));
    let lines = s.model.state().surface_sketch(sketch).map(|solved| solved.lines.clone()).expect("a solved surface sketch");
    for line in &lines {
        for point in line {
            let radius = (point[0] * point[0] + point[1] * point[1] + point[2] * point[2]).sqrt();
            assert!((4.99..=5.03).contains(&radius), "off the ball: {point:?}");
        }
    }
}

/// The index of the one curved face of the first body that holds `point` (a cylinder's wall).
fn curved_face_at(s: &Session, point: [f64; 3]) -> usize {
    let state = s.model.state();
    let body = &state.bodies[0].body;
    body.faces_within(Vec3::new(point[0], point[1], point[2]), 0.5)
        .expect("the body's faces")
        .into_iter()
        .map(|(index, _)| index)
        .find(|index| body.planar_face(*index).is_none())
        .expect("the wall")
}

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

/// A dimensioned 20 x 15 rectangle from (5, 5) extruded 5 mm, its sketch being edited again;
/// returns the session and the extrude's id.
fn extruded() -> (Session, u64) {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5, 5], "p1": [25, 20]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": 20}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": 15}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5}));
    let extrude = s.doc.features.last().map(|f| f.id).expect("the extrude");
    run(&mut s, "sketch.edit", json!({"sketch": "Sketch1", "restore_marker": false}));
    (s, extrude)
}

/// Counters from here on.
fn reset(s: &mut Session) {
    s.evaluations = 0;
    solve_counts::take();
}

/// Frames moving the rectangle's corner (5, 5) (and so the whole rectangle) left by 1 mm each.
fn frames(s: &mut Session, n: usize, live: bool) -> Vec<Value> {
    (1..=n)
        .map(|k| {
            let (from, to) = ([6.0 - k as f64, 5.0], [5.0 - k as f64, 5.0]);
            run(s, "sketch.drag", json!({"entity": "l1.start", "from": from, "to": to, "live": live}))
        })
        .collect()
}

fn body_contains(s: &Session, p: Vec3) -> bool {
    s.model.state().bodies.first().expect("a body").body.classify_point(p).unwrap() == solidcraft_kernel::PointClass::Inside
}

fn pt(s: &Session, id: &str) -> solidcore_record::Vec2 {
    let sk = s.active_sketch.and_then(|i| s.doc.sketch(i).ok()).expect("sketch mode");
    sk.resolve_point(id).and_then(|i| sk.point(i)).expect("the point")
}

fn corner(s: &Session) -> solidcore_record::Vec2 {
    let id = s.active_sketch.expect("sketch mode");
    let st = s.world_state().unwrap();
    let sk = &st.sketch(id).expect("the shown sketch").sketch;
    sk.resolve_point("l1.start").and_then(|i| sk.point(i)).expect("the corner")
}

#[test]
fn a_live_frame_solves_once_and_leaves_the_features_after_the_sketch_stale() {
    let (mut s, extrude) = extruded();
    let body = s.model.state().bodies.first().expect("a body").body.clone();
    reset(&mut s);
    let r = frames(&mut s, 1, true).remove(0);
    assert_eq!(s.evaluations, 0, "a live frame evaluates no feature");
    assert_eq!(solve_counts::take(), (1, 0), "one held solve, no rank analysis");
    assert_eq!(r["reached"], json!(1.0));
    assert_eq!(r["sketch"]["solved"], json!(true));
    assert_eq!(r["sketch"]["dof"], json!(2), "the degrees of freedom from before the drag");
    // The sketch shows its new place; the extrude keeps its last result.
    assert!(corner(&s).dist(solidcore_record::Vec2::new(4.0, 5.0)) < 1e-9);
    let result = s.model.result(extrude).expect("the extrude's result");
    assert!(result.stale);
    assert!(s.model.state().bodies.first().expect("a body").body.same(&body), "the body is not rebuilt");
}

/// A frame copies the design once, to edit it: its undo step holds the design as it was, and a
/// second copy for storing the edited one would double the work on a large design.
#[test]
fn a_live_frame_copies_the_design_once_and_its_undo_step_keeps_the_design_before() {
    let (mut s, _) = extruded();
    let before = s.doc.clone();
    let undo = s.undo.len();
    crate::tests::doc_copies::take();
    frames(&mut s, 1, true);
    assert_eq!(crate::tests::doc_copies::take(), 0, "the edited design is stored, not copied again");
    assert!(corner(&s).dist(solidcore_record::Vec2::new(4.0, 5.0)) < 1e-9);
    assert_eq!(s.undo.len(), undo + 1);
    assert!(s.undo.last().is_some_and(|u| std::sync::Arc::ptr_eq(&u.doc, &before)), "undo goes back to the design before");
    run(&mut s, "edit.undo", json!({}));
    assert!(std::sync::Arc::ptr_eq(&s.doc, &before));
}

#[test]
fn the_drag_end_evaluates_once_to_the_scripted_drags_result() {
    let (mut live, extrude) = extruded();
    let (mut scripted, _) = extruded();
    frames(&mut live, 3, true);
    reset(&mut live);
    let end = run(&mut live, "sketch.drag_end", json!({}));
    assert_eq!(live.evaluations, 1, "one full evaluation at the end");
    assert_eq!(solve_counts::take(), (0, 0));
    assert_eq!(end["sketch"], json!({"solved": true, "dof": 2}));
    assert!(!live.model.is_stale());
    frames(&mut scripted, 3, false);
    assert_eq!(*live.doc, *scripted.doc, "the same design as dragging without `live`");
    let (a, b) = (live.model.state(), scripted.model.state());
    let (sa, sb) = (&a.sketches[0], &b.sketches[0]);
    assert_eq!(sa.sketch, sb.sketch);
    assert_eq!((sa.report.dof, &sa.report.point_determined), (sb.report.dof, &sb.report.point_determined));
    assert!(body_contains(&live, Vec3::new(2.5, 6.0, 2.5)) && !body_contains(&live, Vec3::new(22.5, 6.0, 2.5)), "the body followed");
    assert!(live.model.result(extrude).is_some_and(|r| !r.stale && r.error.is_none()));
    // One undo step for the gesture is the UI's business; each frame is still undoable.
    run(&mut live, "edit.undo", json!({}));
    assert!(corner(&live).dist(solidcore_record::Vec2::new(3.0, 5.0)) < 1e-9);
}

#[test]
fn an_abandoned_live_drag_is_evaluated_before_the_next_command() {
    let (mut s, extrude) = extruded();
    frames(&mut s, 2, true);
    assert!(s.model.is_stale());
    reset(&mut s);
    // A command that changes nothing still sees (and leaves) a fully evaluated model.
    run(&mut s, "sketch.solve", json!({}));
    assert_eq!(s.evaluations, 1);
    assert!(!s.model.is_stale());
    assert!(s.model.result(extrude).is_some_and(|r| !r.stale));
    assert!(body_contains(&s, Vec3::new(3.5, 6.0, 2.5)));
    // Leaving the sketch does too.
    frames(&mut s, 1, true);
    run(&mut s, "sketch.finish", json!({}));
    assert!(!s.model.is_stale());
}

#[test]
fn a_scripted_drag_still_evaluates_the_whole_model() {
    let (mut s, extrude) = extruded();
    reset(&mut s);
    let r = frames(&mut s, 1, false).remove(0);
    assert_eq!(s.evaluations, 1);
    assert_eq!(solve_counts::take(), (2, 1), "the held solve, then the sketch's own solve with its analysis");
    assert_eq!(r["sketch"], json!({"solved": true, "dof": 2}));
    assert!(!s.model.is_stale());
    assert!(s.model.result(extrude).is_some_and(|r| !r.stale));
    assert!(body_contains(&s, Vec3::new(4.5, 6.0, 2.5)));
}

#[test]
fn a_drag_reports_how_far_the_geometry_followed() {
    for live in [false, true] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.line", json!({"points": [[10, 10], [40, 10]]}));
        run(&mut s, "sketch.line", json!({"points": [[10, 30], [40, 30]]}));
        run(&mut s, "sketch.constraint.fix", json!({"entities": ["l1.start"]}));
        run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": 30}));
        // The grabbed midpoint follows a 15 mm circle around the fixed start.
        let r = run(&mut s, "sketch.drag", json!({"entity": "l1", "from": [25, 10], "to": [25, 20], "live": live}));
        let at = crate::params::vec2(&r["at"]).expect("`at`");
        let base = solidcore_record::Vec2::new(10.0, 10.0);
        let expected = base + solidcore_record::Vec2::new(15.0, 10.0).normalized().unwrap() * 15.0;
        assert!(at.dist(expected) < 1e-4, "{r}");
        assert!(at.dist((pt(&s, "l1.start") + pt(&s, "l1.end")) * 0.5) < 1e-6);
        assert!((r["reached"].as_f64().unwrap() - (at.y - 10.0) / 10.0).abs() < 1e-6);
        assert!((pt(&s, "l1.end").dist(base) - 30.0).abs() < 1e-6);
        let r = run(&mut s, "sketch.drag", json!({"entity": "l2", "from": [25, 30], "to": [25, 40]}));
        assert_eq!((&r["reached"], &r["at"]), (&json!(1.0), &json!([25.0, 40.0])), "{r}");
        let r = run(&mut s, "sketch.drag", json!({"entity": "l1.start", "from": [10, 10], "to": [0, 0], "live": true}));
        assert_eq!(r["reached"], json!(0.0));
    }
}

#[test]
fn a_live_drag_of_a_lone_sketch_shows_it_without_evaluating() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5, 5], "p1": [25, 20]}));
    reset(&mut s);
    frames(&mut s, 2, true);
    assert_eq!(s.evaluations, 0);
    assert_eq!(solve_counts::take(), (2, 0));
    // The free rectangle's corner moves alone; its profile follows.
    assert!(corner(&s).dist(solidcore_record::Vec2::new(3.0, 5.0)) < 1e-9);
    let st = s.model.state();
    let profile = st.sketches[0].profiles.first().expect("a profile");
    assert!((profile.area - 22.0 * 15.0).abs() < 1e-9, "{}", profile.area);
    run(&mut s, "sketch.drag_end", json!({}));
    assert_eq!(s.evaluations, 1);
}

/// Frames of a UI drag of `entity` grabbed at `grab`, the cursor moving by `moves` in turn: each
/// frame's `from` is the previous frame's `at`, as the viewport does.
fn ui_frames(s: &mut Session, entity: &str, grab: [f64; 2], moves: &[[f64; 2]]) {
    let (mut from, mut cursor) = (grab, grab);
    for m in moves {
        cursor = [cursor[0] + m[0], cursor[1] + m[1]];
        let r = run(s, "sketch.drag", json!({"entity": entity, "from": from, "to": cursor, "live": true}));
        let at = crate::params::vec2(&r["at"]).expect("`at`");
        from = [at.x, at.y];
    }
}

#[test]
fn the_grab_follows_the_points_that_move() {
    // With one end fixed, the free end moves twice as far as its grabbed midpoint.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[10, 10], [30, 10]]}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["l1.start"]}));
    ui_frames(&mut s, "l1", [20.0, 10.0], &[[0.0, 1.0]; 6]);
    assert!(pt(&s, "l1.end").dist(solidcore_record::Vec2::new(30.0, 22.0)) < 1e-6, "{:?}", pt(&s, "l1.end"));
    assert!(pt(&s, "l1.start").dist(solidcore_record::Vec2::new(10.0, 10.0)) < 1e-12);
}

#[test]
fn a_query_during_a_live_drag_does_not_evaluate_the_model() {
    let (mut s, _) = extruded();
    frames(&mut s, 1, true);
    reset(&mut s);
    for (id, p) in
        [("parameters.complete", json!({"prefix": "d"})), ("parameters.list", json!({})), ("expr.evaluate", json!({"expression": "d1 * 2"}))]
    {
        run(&mut s, id, p);
    }
    assert_eq!(s.evaluations, 0);
    assert!(s.model.is_stale(), "the drag goes on");
    frames(&mut s, 1, true);
    assert_eq!(s.evaluations, 0);
}

fn sketch_of(s: &Session) -> solidcraft_sketch::Sketch {
    s.active_sketch.and_then(|i| s.doc.sketch(i).ok()).cloned().expect("sketch mode")
}

#[test]
fn a_live_frame_solves_the_dimensions_current_values() {
    let (mut s, _) = extruded();
    // The bottom side's parameter now says 25 while the sketch still holds 20 mm.
    let sk = sketch_of(&s);
    let l1 = sk.curve_index("l1").expect("l1");
    let param = sk
        .constraints
        .iter()
        .find(|c| matches!(c.kind, solidcraft_sketch::ConstraintKind::Length { l, .. } if l == l1))
        .and_then(|c| c.param.clone())
        .expect("l1's dimension");
    if let Some(p) = s.doc_mut().params.iter_mut().find(|p| p.name == param) {
        p.expr = "25".into();
    }
    let r = frames(&mut s, 1, true).remove(0);
    assert_eq!(r["sketch"]["solved"], json!(true));
    let (a, b) = (pt(&s, "l1.start"), pt(&s, "l1.end"));
    assert!((a.dist(b) - 25.0).abs() < 1e-6, "l1 is {} mm", a.dist(b));
}

#[test]
fn a_live_frame_swaps_only_the_dragged_sketch() {
    let (mut s, _) = extruded();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XZ"}));
    run(&mut s, "sketch.circle.center", json!({"center": [50, 50], "radius": 4}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.edit", json!({"sketch": "Sketch1", "restore_marker": false}));
    let id = s.active_sketch.expect("sketch mode");
    let other = |s: &Session| s.model.state().sketches.iter().find(|x| x.feature != id).cloned().expect("the other sketch");
    let before = other(&s);
    frames(&mut s, 1, true);
    assert!(std::sync::Arc::ptr_eq(&before, &other(&s)), "the other sketch is shared, not copied");
    // Later frames change the state they own in place.
    let state = std::sync::Arc::as_ptr(&s.model.state());
    frames(&mut s, 1, true);
    assert_eq!(state, std::sync::Arc::as_ptr(&s.model.state()));
}

#[test]
fn letting_go_on_a_snap_or_undoing_evaluates_once() {
    let (mut s, _) = extruded();
    run(&mut s, "sketch.point", json!({"point": [-10, 5], "connect": false}));
    let point = sketch_of(&s).points.last().map(|p| p.id.clone()).expect("the point");
    frames(&mut s, 3, true);
    reset(&mut s);
    let snap = json!({"command": "sketch.constraint.coincident", "params": {"a": "l1.start", "b": point}});
    let r = run(&mut s, "sketch.drag_end", json!({ "constraint": snap }));
    assert_eq!(s.evaluations, 1, "{r}");
    assert!(r["constraint"].get("error").is_none(), "{r}");
    assert!(!s.model.is_stale());
    // Undo after an abandoned drag.
    frames(&mut s, 1, true);
    reset(&mut s);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.evaluations, 1);
    assert!(!s.model.is_stale());
    // A snap that over-constrains the sketch is not kept; the drag still ends.
    frames(&mut s, 1, true);
    let bad = json!({"command": "sketch.constraint.coincident", "params": {"a": "l1.start", "b": "l1.end"}});
    let r = run(&mut s, "sketch.drag_end", json!({ "constraint": bad }));
    assert!(r["constraint"]["error"].is_string(), "{r}");
    assert!(!s.model.is_stale());
}

#[test]
fn a_drag_with_the_rest_of_a_selection_moves_it_as_one() {
    // A vertical line and a 5 mm tail hanging off its top that keeps only its length (#2621).
    let start = || {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.line", json!({"points": [[10, 10], [10, 50], [14, 47]]}));
        run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": "l1"}));
        run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": 5}));
        run(&mut s, "sketch.circle.center", json!({"center": [40, 10], "radius": 3, "id": "c1"}));
        s
    };
    let v = solidcore_record::Vec2::new;
    for live in [false, true] {
        // Dragged alone, the line leaves the tail's free end where it was as far as it can.
        let mut s = start();
        run(&mut s, "sketch.drag", json!({"entity": "l1", "from": [10, 30], "to": [20, 20], "live": live}));
        assert!(pt(&s, "l2.end").dist(v(24.0, 37.0)) > 1.0, "{:?}", pt(&s, "l2.end"));
        // Dragged with the tail and the circle, all of it slides by the cursor's move.
        let mut s = start();
        let r = run(&mut s, "sketch.drag", json!({"entity": "l1", "with": ["l2", "c1"], "from": [10, 30], "to": [20, 20], "live": live}));
        assert_eq!((&r["reached"], &r["at"]), (&json!(1.0), &json!([20.0, 20.0])), "{r}");
        for (p, at) in [("l1.start", v(20.0, 0.0)), ("l1.end", v(20.0, 40.0)), ("l2.end", v(24.0, 37.0)), ("c1.center", v(50.0, 0.0))] {
            assert!(pt(&s, p).dist(at) < 1e-6, "{p}: {:?}", pt(&s, p));
        }
        let sk = s.doc.sketch(s.active_sketch.expect("sketch mode")).expect("the sketch");
        assert_eq!(sk.radius(sk.curve_index("c1").expect("the circle")), Some(3.0));
    }
    let mut s = start();
    for with in [json!("l2"), json!([7]), json!(["nope"])] {
        assert!(s.execute("sketch.drag", &json!({"entity": "l1", "with": with, "from": [10, 30], "to": [20, 20]})).is_err(), "{with}");
    }
}

/// A selection dragged by an ellipse's axis takes the ellipse and its other axis along, as the
/// axis dragged alone does: the whole ellipse slides by the cursor's move, keeping its size.
#[test]
fn a_selection_dragged_by_an_ellipse_axis_takes_the_ellipse_along() {
    for live in [false, true] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        let r = run(&mut s, "sketch.ellipse", json!({"center": [0, 0], "major": [20, 0], "minor_radius": 8}));
        let e = r["curves"][0].as_str().expect("the ellipse").to_string();
        run(&mut s, "sketch.line", json!({"points": [[40, -10], [40, 10]], "connect": false}));
        let sk = s.doc.sketch(s.active_sketch.expect("sketch mode")).expect("the sketch");
        let Some((Some((major, _)), _)) = sk.ellipse_axis_lines(sk.curve_index(&e).expect("the ellipse")) else { panic!("its axes") };
        let axis = sk.curves[major].id.clone();
        let line = sk.curves.last().expect("the line").id.clone();
        run(&mut s, "sketch.drag", json!({"entity": axis, "with": [line], "from": [10, 0], "to": [10, 15], "live": live}));
        let sk = s.doc.sketch(s.active_sketch.expect("sketch mode")).expect("the sketch");
        let ei = sk.curve_index(&e).expect("the ellipse");
        let solidcraft_sketch::CurveKind::Ellipse { c, m, .. } = sk.curves[ei].kind else { panic!("an ellipse") };
        let v = solidcore_record::Vec2::new;
        assert!(sk.point(c).expect("its centre").dist(v(0.0, 15.0)) < 1e-6, "live {live}: the centre follows: {:?}", sk.point(c));
        assert!(sk.point(m).expect("its major end").dist(v(20.0, 15.0)) < 1e-6, "live {live}: the major end follows: {:?}", sk.point(m));
    }
}

/// A 5 x 5 square drawn on the top face of a 30 x 20 x 10 box, the face's edges projected into
/// its sketch; returns the session and a corner of the square (its id and where it is).
fn on_a_face() -> (Session, String, solidcore_record::Vec2) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 30, "width": 20, "height": 10}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [15, 10, 10]}}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5, 5], "p1": [10, 10]}));
    let sk = sketch_of(&s);
    assert!(!sk.links.is_empty(), "the face's edges are projected");
    let corner = sk.curves.iter().find_map(|c| match c.kind {
        solidcraft_sketch::CurveKind::Line { a, .. } if c.link.is_none() => sk.points.get(a).map(|p| (p.id.clone(), p.pos)),
        _ => None,
    });
    let (id, at) = corner.expect("a drawn line");
    (s, id, at)
}

/// One live frame moving `point` from `at` by `dx`; returns where it went.
fn live_frame(s: &mut Session, point: &str, at: solidcore_record::Vec2, dx: f64) -> solidcore_record::Vec2 {
    let to = [at.x + dx, at.y];
    run(s, "sketch.drag", json!({"entity": point, "from": [at.x, at.y], "to": to, "live": true}));
    solidcore_record::Vec2::new(to[0], to[1])
}

#[test]
fn a_live_gesture_projects_a_face_sketchs_links_once() {
    // Every frame projected the face's edges again and solved the sketch once more for them,
    // which on a face with many edges made each frame take a large fraction of a second (#3222).
    let (mut s, point, mut at) = on_a_face();
    refresh_count::take();
    for _ in 0..5 {
        at = live_frame(&mut s, &point, at, 0.5);
    }
    assert_eq!(refresh_count::take(), 1, "the gesture's first frame projects the links, the rest reuse them");
    assert_eq!(pt(&s, &point), at, "the corner follows the drag");
    assert!(sketch_of(&s).links.iter().all(|l| !l.lost), "the links are kept");
    run(&mut s, "sketch.drag_end", json!({}));
    assert_eq!(pt(&s, &point), at);

    // Anything run between two frames (another command, an undo) may have changed the model the
    // links come from: the next frame projects them again.
    refresh_count::take();
    at = live_frame(&mut s, &point, at, 0.5);
    run(&mut s, "sketch.solve", json!({}));
    live_frame(&mut s, &point, at, 0.5);
    assert_eq!(refresh_count::take(), 2);
    run(&mut s, "edit.undo", json!({}));
    let at = pt(&s, &point);
    refresh_count::take();
    live_frame(&mut s, &point, at, 0.5);
    assert_eq!(refresh_count::take(), 1);
}

/// A dragged fit point of a spline whose tangent handles nobody turned keeps it the natural
/// curve: its handles follow (#6502). A turned handle stays where it was put.
#[test]
fn untouched_spline_handles_follow_a_dragged_fit_point() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let id = run(&mut s, "sketch.spline.fit_point", json!({"points": [[0, 0], [10, 8], [20, 0], [30, 6]], "connect": false}))["curves"][0]
        .as_str()
        .expect("a spline")
        .to_owned();
    run(&mut s, "sketch.spline.handles", json!({"curve": id}));
    let fit = |s: &Session| {
        let sk = sketch_of(s);
        let ci = sk.curve_index(&id).expect("the spline");
        match &sk.curves[ci].kind {
            solidcraft_sketch::CurveKind::Spline { pts, handles, .. } => (pts.clone(), handles.clone()),
            _ => panic!("a spline"),
        }
    };
    let (pts, handles) = fit(&s);
    let name = sketch_of(&s).points[pts[1]].id.clone();
    run(&mut s, "sketch.drag", json!({"entity": name, "from": [10, 8], "to": [11, 10], "live": true}));
    let sk = sketch_of(&s);
    let at: Vec<_> = pts.iter().map(|i| sk.points[*i].pos).collect();
    assert!(at[1].dist(solidcore_record::Vec2::new(11.0, 10.0)) < 1e-6, "{:?}", at[1]);
    let natural = solidcraft_sketch::fit_tangent_handles(&at, false).expect("handles");
    for (h, n) in handles.iter().zip(&natural) {
        assert!(sk.points[*h].pos.dist(*n) < 1e-6, "an untouched handle follows the curve");
    }
    // Turn the last handle; dragging a fit point now leaves every handle where it is.
    let turned = sk.points[handles[3]].id.clone();
    let from = sk.points[handles[3]].pos;
    run(&mut s, "sketch.drag", json!({"entity": turned, "from": [from.x, from.y], "to": [from.x + 2.0, from.y + 3.0]}));
    let before: Vec<_> = handles.iter().map(|h| sketch_of(&s).points[*h].pos).collect();
    run(&mut s, "sketch.drag", json!({"entity": name, "from": [11, 10], "to": [12, 11], "live": true}));
    let sk = sketch_of(&s);
    for (h, b) in handles.iter().zip(&before) {
        assert!(sk.points[*h].pos.dist(*b) < 1e-6, "a turned spline keeps its handles");
    }
}

/// #4069: dragging one member of a group, a point or a curve, live or not, moves the whole group
/// rigidly: every pair of its points keeps its distance.
#[test]
fn dragging_one_member_of_a_group_moves_the_whole_group_rigidly() {
    for (entity, live) in [("l1.start", true), ("l1.start", false), ("l3", true), ("l3", false)] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 5], "p1": [50, 25]}));
        run(&mut s, "sketch.circle.center", json!({"center": [30, 15], "radius": 5}));
        run(&mut s, "sketch.group.make", json!({"curves": ["l1", "l2", "l3", "l4", "c1"]}));
        let points = ["l1.start", "l2.start", "l3.start", "l4.start", "c1.center"];
        let spans = |s: &Session| -> Vec<f64> { points.iter().flat_map(|a| points.iter().map(move |b| pt(s, a).dist(pt(s, b)))).collect() };
        let before = spans(&s);
        let from = pt(&s, if entity == "l3" { "l3.start" } else { "l1.start" });
        let to = [from.x - 12.0, from.y + 7.0];
        let dragged = run(&mut s, "sketch.drag", json!({"entity": entity, "from": [from.x, from.y], "to": to, "live": live}));
        if live {
            run(&mut s, "sketch.drag_end", json!({}));
        }
        assert!(dragged["reached"].as_f64().unwrap() > 0.0, "{entity}: {dragged}");
        for (a, b) in spans(&s).iter().zip(&before) {
            assert!((a - b).abs() < 1e-9, "{entity}, live {live}: {a} != {b}");
        }
        let start = pt(&s, "l1.start");
        assert!((start.x - 10.0).hypot(start.y - 5.0) > 1.0, "{entity}: the group moved");
    }
}

/// A sketch on a curved face is dragged in its chart: `sketch.drag` writes chart coordinates
/// through the frame (never a plane), the lifted curves stay on the wall, and a drop that leaves
/// the face is refused rather than clamped back onto it.
#[test]
fn a_surface_sketch_point_drags_in_chart_coordinates_and_refuses_a_drop_off_the_face() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10, "body_name": "Wall"}));
    let wall = curved_face_at(&s, [5.0, 0.0, 5.0]);
    let sketch = run(&mut s, "sketch.create", json!({"plane": {"body": "Wall", "index": wall, "face": [5.0, 0.0, 5.0]}}))["sketch"]
        .as_u64()
        .expect("a surface sketch");
    assert!(matches!(s.doc.feature(sketch).map(|f| &f.kind), Some(solidcraft_doc::FeatureKind::SurfaceSketch { .. })));
    run(&mut s, "sketch.line", json!({"points": [[0.0, 1.0], [2.0, 1.0]]}));
    let before = sketch_of(&s);
    let line = before.curves.first().expect("the line").clone();
    let end_id = format!("{}.end", line.id);
    let end_before = match line.kind {
        solidcraft_sketch::CurveKind::Line { b, .. } => before.point(b).expect("the end position"),
        _ => panic!("a line"),
    };
    // Drag the end to (2, 3) in chart coordinates: its chart position follows, no plane involved.
    let d = run(&mut s, "sketch.drag", json!({"entity": end_id, "from": [end_before.x, end_before.y], "to": [2.0, 3.0], "live": true}));
    assert_eq!(d["reached"], json!(1.0), "{d}");
    let after = sketch_of(&s);
    let end_after = match after.curves.first().expect("the line").kind.clone() {
        solidcraft_sketch::CurveKind::Line { b, .. } => after.point(b).expect("the end position"),
        _ => panic!("a line"),
    };
    assert!((end_after.x - 2.0).abs() < 1e-9 && (end_after.y - 3.0).abs() < 1e-9, "{end_after:?}");
    // The lifted curve stays on the wall (radius 5, plus the 0.02 mm lift that keeps a drawn
    // curve from z-fighting the face): the drag lifted through the chart, not a plane.
    let lines = s.model.state().surface_sketch(sketch).map(|solved| solved.lines.clone()).expect("a solved surface sketch");
    for line in &lines {
        for point in line {
            let radius = (point[0] * point[0] + point[1] * point[1]).sqrt();
            assert!((5.0 - 1e-6..=5.03).contains(&radius), "off the wall: {point:?}");
        }
    }
    // A drop far past the face is refused (never clamped back onto it), and the sketch is unchanged.
    let refused = s.execute("sketch.drag", &json!({"entity": end_id, "from": [2.0, 3.0], "to": [100.0, 100.0], "live": false}));
    let message = match refused {
        Err(error) => error.to_string(),
        Ok(value) => panic!("a drop off the face must be refused: {value}"),
    };
    assert!(message.contains("leaves the face"), "{message}");
}
