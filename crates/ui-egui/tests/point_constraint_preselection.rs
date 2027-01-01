use cad_values::{Vec2, Vec3};
use serde_json::json;
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::{Sel, sketch::ConstraintKind};
use solidcraft_ui_egui::scenario::Harness;

fn setup() -> Harness {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[10,10],[30,10]],"infer":false,"connect":false})).unwrap();
    h.app.run("sketch.point", json!({"point":[20,20],"id":"a"})).unwrap();
    h.app.run("sketch.point", json!({"point":[25,30],"id":"b"})).unwrap();
    h.call("ui.view", json!({"view":"top"}));
    h
}

#[test]
fn clicked_point_constraint_preselection_applies_and_undoes_once() {
    // Pick the edge away from its selectable MID; the point/edge constraint is unchanged.
    let cases: [(&str, &[[i32; 2]]); 7] = [
        ("coincident", &[[20, 20], [25, 30]]),
        ("coincident", &[[20, 20], [15, 10]]),
        ("coincident", &[[15, 10], [20, 20]]),
        ("midpoint", &[[20, 20], [15, 10]]),
        ("midpoint", &[[15, 10], [20, 20]]),
        ("symmetry", &[[15, 10], [20, 20], [25, 30]]),
        ("symmetry", &[[20, 20], [15, 10], [25, 30]]),
    ];
    crate::support::run_parallel(&cases, |&(command, picks)| {
        let mut h = setup();
        for (index, pick) in picks.iter().enumerate() {
            h.step(&json!({"click":{"sketch":pick},"shift":index>0})).unwrap();
        }
        assert_eq!(h.app.session.selection.len(), picks.len(), "{command}");
        let before = h.app.session.doc.to_json();
        let undo = h.app.session.undo.len();
        h.step(&json!({"start":format!("sketch.constraint.{command}")})).unwrap();
        assert!(!h.app.status.as_ref().is_some_and(|(_, _, error)| *error), "{command}: {:?}", h.app.status);
        assert!(h.app.tool.is_none());
        assert!(h.app.session.selection.is_empty());
        assert_eq!(h.app.session.undo.len(), undo + 1);
        let state = h.app.session.world_state().unwrap();
        let sk = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
        assert!(sk.constraints.iter().any(|c| match command {
            "coincident" => matches!(c.kind, ConstraintKind::Coincident { .. } | ConstraintKind::PointOnCurve { .. }),
            "midpoint" => matches!(c.kind, ConstraintKind::Midpoint { .. }),
            _ => matches!(c.kind, ConstraintKind::Symmetric { .. }),
        }));
        let point = |id| sk.point(sk.resolve_point(id).unwrap()).unwrap();
        let a = point("a");
        let b = point("b");
        let start = point("l1.start");
        let end = point("l1.end");
        let axis = (end - start).normalized().unwrap();
        match command {
            "midpoint" => assert!(a.dist((start + end) * 0.5) < 1e-6),
            "symmetry" => {
                assert!(((a + b) * 0.5 - start).cross(axis).abs() < 1e-6);
                assert!((b - a).dot(axis).abs() < 1e-6);
            }
            _ if picks.contains(&[15, 10]) => assert!((a - start).cross(axis).abs() < 1e-6),
            _ => assert!(a.dist(b) < 1e-6),
        }
        let after = h.app.session.doc.to_json();
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.to_json(), before);
        h.app.run("edit.redo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.to_json(), after);
    });
}

#[test]
fn rejected_and_ambiguous_preselection_preserve_document_and_selection() {
    let mut h = setup();
    h.app.run("sketch.constraint.fix", json!({"entities":["a","b"]})).unwrap();
    h.app.session.selection = vec![Sel::SketchPoint { id: "a".into() }, Sel::SketchPoint { id: "b".into() }];
    let selection = h.app.session.selection.clone();
    let before = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    h.step(&json!({"start":"sketch.constraint.coincident"})).unwrap();
    assert!(h.app.status.as_ref().is_some_and(|(_, _, error)| *error));
    assert_eq!(h.app.session.selection, selection);
    assert_eq!(h.app.session.doc.to_json(), before);
    assert_eq!(h.app.session.undo.len(), undo);
    for command in ["coincident", "midpoint", "symmetry"] {
        h.app.session.selection = vec![Sel::SketchPoint { id: "a".into() }];
        h.step(&json!({"start":format!("sketch.constraint.{command}")})).unwrap();
        assert_eq!(h.app.tool.as_ref().unwrap().picks, vec!["a"]);
        assert!(h.app.session.selection.is_empty());
        assert_eq!(h.app.session.doc.to_json(), before);
        h.step(&json!({"key":"Escape"})).unwrap();
    }
    // Seeded single point completes the constraint on one click and unselects the operator.
    let mut h = setup();
    h.app.session.selection = vec![Sel::SketchPoint { id: "a".into() }];
    h.step(&json!({"start": "sketch.constraint.coincident"})).unwrap();
    assert_eq!(h.app.tool.as_ref().unwrap().picks, vec!["a"]);
    h.step(&json!({"click": {"sketch": [25, 30]}})).unwrap();
    assert!(!h.app.status.as_ref().is_some_and(|(_, _, error)| *error), "{:?}", h.app.status);
    assert!(h.app.tool.is_none(), "preselected coincident should exit tool once applied");

    // Incompatible / over-limit selection is unselected and enters tool-first picking empty.
    let mut h = setup();
    let doc_before = h.app.session.doc.to_json();
    let over = vec![Sel::SketchPoint { id: "a".into() }, Sel::SketchPoint { id: "b".into() }, Sel::Axis { name: "X".into(), feature: None }];
    h.app.session.selection = over;
    h.step(&json!({"start":"sketch.constraint.coincident"})).unwrap();
    assert!(h.app.tool.as_ref().unwrap().picks.is_empty());
    assert!(h.app.session.selection.is_empty());
    assert_eq!(h.app.session.doc.to_json(), doc_before);
}

// MidPoint centres one line on another when the tool picks two lines.
fn two_lines() -> Harness {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[0,0],[60,0]],"infer":false,"connect":false})).unwrap();
    h.app.run("sketch.line", json!({"points":[[5,-10],[25,-10]],"infer":false,"connect":false})).unwrap();
    h.call("ui.view", json!({"view":"top"}));
    h
}

fn line_ends(h: &Harness, id: &str) -> (Vec2, Vec2) {
    let state = h.app.session.world_state().unwrap();
    let sk = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
    let p = |end: &str| sk.point(sk.resolve_point(&format!("{id}.{end}")).unwrap()).unwrap();
    (p("start"), p("end"))
}

fn assert_centred(h: &Harness, undo: usize) {
    assert!(!h.app.status.as_ref().is_some_and(|(_, _, error)| *error), "{:?}", h.app.status);
    assert_eq!(h.app.session.undo.len(), undo + 1);
    let (a, b) = line_ends(h, "l1");
    assert_eq!((a, b), (Vec2::new(0.0, 0.0), Vec2::new(60.0, 0.0)), "the first line stays");
    let (c, d) = line_ends(h, "l2");
    assert!(((a + b) * 0.5).dist((c + d) * 0.5) < 1e-6);
    assert!((c.dist(d) - 20.0).abs() < 1e-6);
}

#[test]
fn midpoint_tool_clicking_two_lines_centres_them() {
    let mut h = two_lines();
    let undo = h.app.session.undo.len();
    h.step(&json!({"start":"sketch.constraint.midpoint"})).unwrap();
    h.step(&json!({"click":{"sketch":[45,0]}})).unwrap();
    h.step(&json!({"click":{"sketch":[10,-10]}})).unwrap();
    assert_centred(&h, undo);
}

#[test]
fn midpoint_tool_takes_two_preselected_lines() {
    let mut h = two_lines();
    h.step(&json!({"click":{"sketch":[45,0]}})).unwrap();
    h.step(&json!({"click":{"sketch":[10,-10]},"shift":true})).unwrap();
    assert_eq!(h.app.session.selection.len(), 2);
    let undo = h.app.session.undo.len();
    h.step(&json!({"start":"sketch.constraint.midpoint"})).unwrap();
    assert!(h.app.tool.is_none());
    assert_centred(&h, undo);
}

fn midpoint_ids(h: &Harness) -> Vec<String> {
    let state = h.app.session.world_state().unwrap();
    let sk = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
    sk.constraints.iter().filter(|c| matches!(c.kind, ConstraintKind::Midpoint { .. })).map(|c| c.id.clone()).collect()
}

fn point_count(h: &Harness) -> usize {
    let state = h.app.session.world_state().unwrap();
    state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch.points.len()
}

/// Centre l2 on l1 with the MidPoint tool, then click its glyph and press Delete.
fn centre_then_delete_glyph(h: &mut Harness) {
    h.step(&json!({"start":"sketch.constraint.midpoint"})).unwrap();
    h.step(&json!({"click":{"sketch":[45,0]}})).unwrap();
    h.step(&json!({"click":{"sketch":[10,-10]}})).unwrap();
    h.step(&json!({"key":"Escape"})).unwrap();
    let ids = midpoint_ids(h);
    assert!(ids.len() >= 2, "one point at the middle of both lines");
    let glyphs: Vec<_> = solidcraft_ui_egui::sketch_tools::glyph_positions().into_iter().filter(|(id, _)| ids.contains(id)).collect();
    assert_eq!(glyphs.len(), 1, "one MidPoint glyph for both lines: {glyphs:?}");
    let at = glyphs[0].1;
    h.step(&json!({"click":[at.x, at.y]})).unwrap();
    h.step(&json!({"key":"Delete"})).unwrap();
    for _ in 0..20 {
        if midpoint_ids(h).is_empty() {
            break;
        }
        h.frames(1);
    }
    assert!(midpoint_ids(h).is_empty(), "deleting the glyph removes both constraints: {:?}", midpoint_ids(h));
}

#[test]
fn centred_lines_show_one_midpoint_glyph_that_deletes_both_constraints_and_their_point() {
    let mut h = two_lines();
    let points = point_count(&h);
    centre_then_delete_glyph(&mut h);
    assert_eq!(point_count(&h), points, "the point that only tied the midpoints goes too");
}

#[test]
fn deleting_the_shared_midpoint_glyph_keeps_a_point_another_line_uses() {
    let mut h = two_lines();
    // l3 starts at the midpoint of l2: centring reuses that point, and deleting keeps it.
    h.app.run("sketch.line", json!({"points":["mid:l2",[15,-30]],"infer":false,"connect":false})).unwrap();
    let points = point_count(&h);
    centre_then_delete_glyph(&mut h);
    assert_eq!(point_count(&h), points);
}

#[test]
fn external_edge_and_vertex_preselection_applies_and_undoes_once() {
    let setup_on_box = || -> (Harness, Sel, Sel) {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20, "name": "Box"})).unwrap();
        h.app.run("sketch.create", json!({"plane": "XY", "offset": 20})).unwrap();
        h.app.run("sketch.line", json!({"points": [[5, 5], [15, 9]], "ids": ["l1"], "infer": false, "connect": false})).unwrap();
        h.app.run("sketch.point", json!({"point": [10, 18], "id": "p1"})).unwrap();
        h.app.run("sketch.point", json!({"point": [14, 10], "id": "p2"})).unwrap();
        h.call("ui.view", json!({"view": "top"}));
        let top_edge = Sel::Edge { body: "Box".into(), index: 0, point: Vec3::new(20.0, 30.0, 20.0) };
        let corner = Sel::Vertex { body: "Box".into(), point: Vec3::new(40.0, 30.0, 20.0) };
        (h, top_edge, corner)
    };

    // Complete preselection with an external edge or vertex applies immediately in one undo step
    // instead of falling through to the empty pick tool (#25898).
    let edge0 = Sel::Edge { body: "Box".into(), index: 0, point: Vec3::new(20.0, 30.0, 20.0) };
    let corner0 = Sel::Vertex { body: "Box".into(), point: Vec3::new(40.0, 30.0, 20.0) };
    enum Task {
        Complete(&'static str, Vec<Sel>),
        PartialEdge,
        PartialVertex,
        Incompatible,
    }
    let tasks = [
        Task::Complete("sketch.constraint.coincident", vec![Sel::SketchPoint { id: "p1".into() }, edge0.clone()]),
        Task::Complete("sketch.constraint.coincident", vec![edge0.clone(), Sel::SketchPoint { id: "p1".into() }]),
        Task::Complete("sketch.constraint.parallel", vec![Sel::SketchCurve { id: "l1".into(), sketch: None }, edge0.clone()]),
        Task::Complete("sketch.constraint.equal", vec![Sel::SketchCurve { id: "l1".into(), sketch: None }, edge0.clone()]),
        Task::Complete("sketch.constraint.horizontal", vec![Sel::SketchPoint { id: "p1".into() }, corner0]),
        Task::Complete("sketch.constraint.symmetry", vec![edge0, Sel::SketchPoint { id: "p1".into() }, Sel::SketchPoint { id: "p2".into() }]),
        Task::PartialEdge,
        Task::PartialVertex,
        Task::Incompatible,
    ];
    crate::support::run_parallel(&tasks, |task| match task {
        Task::Complete(command, selection) => {
            let (mut h, _, _) = setup_on_box();
            h.app.session.selection = selection.clone();
            let before = h.app.session.doc.to_json();
            let undo = h.app.session.undo.len();
            h.step(&json!({"start": command})).unwrap();
            assert!(!h.app.status.as_ref().is_some_and(|(_, _, error)| *error), "{command}: {:?}", h.app.status);
            assert!(h.app.tool.is_none(), "{command} should apply preselected external entity at once");
            assert!(h.app.session.selection.is_empty());
            assert_eq!(h.app.session.undo.len(), undo + 1, "{command} must project and constrain in one undo step");
            let state = h.app.session.world_state().unwrap();
            let sk = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
            assert!(!sk.links.is_empty(), "{command} should have projected the external reference");
            assert!(!sk.constraints.is_empty(), "{command} should have added the constraint");
            let after = h.app.session.doc.to_json();
            h.app.run("edit.undo", json!({})).unwrap();
            assert_eq!(h.app.session.doc.to_json(), before, "{command} undo must remove projection and constraint together");
            h.app.run("edit.redo", json!({})).unwrap();
            assert_eq!(h.app.session.doc.to_json(), after);
        }
        Task::PartialEdge => {
            // Partial preselection of a single external edge seeds the constraint pick tool so one sketch
            // click completes the constraint and exits the tool.
            let (mut h, edge, _) = setup_on_box();
            let undo = h.app.session.undo.len();
            h.app.session.selection = vec![edge];
            h.step(&json!({"start": "sketch.constraint.coincident"})).unwrap();
            assert_eq!(h.app.tool.as_ref().unwrap().picks.len(), 1);
            assert!(h.app.session.selection.is_empty());
            h.step(&json!({"click": {"sketch": [10, 18]}})).unwrap();
            assert!(!h.app.status.as_ref().is_some_and(|(_, _, error)| *error), "{:?}", h.app.status);
            assert!(h.app.tool.is_none(), "preselected external edge should exit tool once applied");
            assert_eq!(h.app.session.undo.len(), undo + 1);
            let state = h.app.session.world_state().unwrap();
            let sk = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
            let p1 = sk.point(sk.resolve_point("p1").unwrap()).unwrap();
            assert!((p1.y - 30.0).abs() < 1e-6, "p1 should lie on the projected top edge y=30: {p1:?}");
        }
        Task::PartialVertex => {
            // Partial preselection of a single external vertex seeds Horizontal/Vertical.
            let (mut h, _, corner) = setup_on_box();
            let undo = h.app.session.undo.len();
            h.app.session.selection = vec![corner];
            h.step(&json!({"start": "sketch.constraint.horizontal"})).unwrap();
            assert_eq!(h.app.tool.as_ref().unwrap().point_picks.len(), 1);
            h.step(&json!({"click": {"sketch": [10, 18]}})).unwrap();
            assert!(!h.app.status.as_ref().is_some_and(|(_, _, error)| *error), "{:?}", h.app.status);
            assert!(h.app.tool.is_none());
            assert_eq!(h.app.session.undo.len(), undo + 1);
            let state = h.app.session.world_state().unwrap();
            let sk = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
            let p1 = sk.point(sk.resolve_point("p1").unwrap()).unwrap();
            assert!((p1.y - 30.0).abs() < 1e-6, "p1 should align horizontally with corner y=30: {p1:?}");
        }
        Task::Incompatible => {
            // An incompatible external sketch curve (e.g. a circle for Parallel) is not seeded; and if an
            // incompatible model edge (e.g. a cylinder rim) is seeded into Parallel and rejected on the
            // next click, the bad seed is cleared so the user is not stuck.
            let mut h = Harness::new();
            h.app.run("solid.cylinder", json!({"radius": 10, "height": 20, "name": "Cyl"})).unwrap();
            h.app.run("sketch.create", json!({"plane": "XY", "offset": 20})).unwrap();
            let earlier = h.app.session.active_sketch.unwrap();
            h.app.run("sketch.circle.center", json!({"center": [25, 0], "radius": 5, "ids": ["ext_c"]})).unwrap();
            h.app.run("sketch.finish", json!({})).unwrap();
            h.app.run("sketch.create", json!({"plane": "XY", "offset": 20})).unwrap();
            h.app.run("sketch.line", json!({"points": [[0, 0], [10, 4]], "ids": ["l1"], "infer": false, "connect": false})).unwrap();
            h.call("ui.view", json!({"view": "top"}));

            h.app.session.selection = vec![Sel::ExternalSketchCurve { sketch: earlier, id: "ext_c".into() }];
            h.step(&json!({"start": "sketch.constraint.parallel"})).unwrap();
            assert!(h.app.tool.as_ref().unwrap().picks.is_empty(), "non-line external sketch curve must not seed Parallel");
            h.step(&json!({"key": "Escape"})).unwrap();

            h.app.session.selection = vec![Sel::Edge { body: "Cyl".into(), index: 0, point: Vec3::new(10.0, 0.0, 20.0) }];
            h.step(&json!({"start": "sketch.constraint.parallel"})).unwrap();
            assert_eq!(h.app.tool.as_ref().unwrap().picks.len(), 1);
            h.step(&json!({"click": {"sketch": [5, 2]}})).unwrap();
            assert!(h.app.status.as_ref().is_some_and(|(_, _, error)| *error));
            assert!(h.app.tool.as_ref().unwrap().picks.is_empty(), "failed external model edge seed must clear instead of staying trapped");
        }
    });
}

/// A selected line middle starts Coincident as its first pick, and the next line clicked takes
/// that middle onto it; the middle and a line selected together go to Coincident at once (#26244).
#[test]
fn a_selected_line_middle_is_coincidents_point() {
    let two = || {
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.line", json!({"points":[[10,10],[30,10]],"infer":false,"connect":false})).unwrap();
        h.app.run("sketch.line", json!({"points":[[35,15],[35,40]],"infer":false,"connect":false})).unwrap();
        h.call("ui.view", json!({"view":"top"}));
        h
    };
    let check = |h: &Harness| {
        assert!(!h.app.status.as_ref().is_some_and(|(_, _, error)| *error), "{:?}", h.app.status);
        let state = h.app.session.world_state().unwrap();
        let sk = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
        assert!(!sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Collinear { .. })));
        let p = sk.constraints.iter().find_map(|c| match c.kind {
            ConstraintKind::Midpoint { p, l: 0 } => Some(p),
            _ => None,
        });
        let p = sk.point(p.expect("l1's middle is a point")).unwrap();
        let (c, d) = (sk.point(sk.resolve_point("l2.start").unwrap()).unwrap(), sk.point(sk.resolve_point("l2.end").unwrap()).unwrap());
        assert!((p - c).cross((d - c).normalized().unwrap()).abs() < 1e-6, "l1's middle is on l2");
    };
    // Middle first, then the tool, then the line.
    let mut h = two();
    h.app.session.selection = vec![Sel::SketchMidpoint { id: "l1".into() }];
    h.step(&json!({"start":"sketch.constraint.coincident"})).unwrap();
    assert_eq!(h.app.tool.as_ref().unwrap().picks, vec![json!({"midpoint":"l1"}).to_string()]);
    h.step(&json!({"click":{"sketch":[35,20]}})).unwrap();
    check(&h);
    // The middle and the line selected, then the tool.
    let mut h = two();
    h.app.session.selection = vec![Sel::SketchMidpoint { id: "l1".into() }, Sel::SketchCurve { id: "l2".into(), sketch: None }];
    h.step(&json!({"start":"sketch.constraint.coincident"})).unwrap();
    check(&h);
    // The line first, the middle second.
    let mut h = two();
    h.app.session.selection = vec![Sel::SketchCurve { id: "l2".into(), sketch: None }, Sel::SketchMidpoint { id: "l1".into() }];
    h.step(&json!({"start":"sketch.constraint.coincident"})).unwrap();
    check(&h);
}
