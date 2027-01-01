//! #617: a circle inside a square — manual Horizontal/Vertical between the circle's centre and
//! a square edge, and a distance dimension from an edge to the centre. Both must apply: the
//! engine already accepts centre refs (`c1.center`) and midpoint refs, so these pin the
//! acceptance criteria the reporter's manual tool path needed.

use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::record::Vec2;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn point(s: &Session, id: &str) -> Vec2 {
    let sk = s.model.state().sketch(s.active_sketch.unwrap()).unwrap().sketch.clone();
    sk.resolve_point(id).and_then(|p| sk.point(p)).unwrap()
}

/// A fixed 100x100 square (`l1` bottom, `l2` right edge) with a radius-10 circle `c1` at (40, 60).
fn square_with_circle() -> Session {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 100]}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["l1", "l2", "l3", "l4"]}));
    run(&mut s, "sketch.circle.center", json!({"center": [40, 60], "radius": 10, "id": "c1"}));
    s
}

#[test]
fn manual_vertical_constraint_aligns_circle_centre_with_a_square_edge() {
    let mut s = square_with_circle();
    // `l2` is the square's right edge (x = 100). Align the centre vertically with it.
    run(&mut s, "sketch.constraint.horizontal_vertical", json!({"points": ["c1.center", {"midpoint": "l2"}], "mode": "vertical"}));
    assert!((point(&s, "c1.center").x - 100.0).abs() < 1e-6, "centre x: {:?}", point(&s, "c1.center"));
    // The alignment persists through undo/redo and reopening.
    run(&mut s, "edit.undo", json!({}));
    assert!((point(&s, "c1.center").x - 40.0).abs() < 1e-6, "undo restores the centre");
    run(&mut s, "edit.redo", json!({}));
    assert!((point(&s, "c1.center").x - 100.0).abs() < 1e-6, "redo re-applies the alignment");
}

#[test]
fn manual_horizontal_constraint_aligns_circle_centre_with_a_square_edge() {
    let mut s = square_with_circle();
    // `l1` is the square's bottom edge (y = 0): align the centre horizontally with its midpoint.
    run(&mut s, "sketch.constraint.horizontal_vertical", json!({"points": ["c1.center", {"midpoint": "l1"}], "mode": "horizontal"}));
    assert!((point(&s, "c1.center").y - 0.0).abs() < 1e-6, "centre y: {:?}", point(&s, "c1.center"));
}

#[test]
fn a_dimension_from_an_edge_to_the_centre_measures_the_gap() {
    let mut s = square_with_circle();
    let d = run(&mut s, "sketch.dimension", json!({"entities": ["l2", "c1.center"]}));
    // The centre sits 60 from the right edge (x = 100).
    assert!((d["measured"].as_f64().unwrap() - 60.0).abs() < 1e-6, "{d}");
}

#[test]
fn multiple_points_align_on_both_axes_in_one_step_per_axis() {
    for n in [3, 4] {
        for horizontal_first in [false, true] {
            let mut s = crate::session();
            run(&mut s, "sketch.create", json!({"plane": "XY"}));
            let ids: Vec<String> = (0..n).map(|i| format!("pick{i}")).collect();
            for (i, id) in ids.iter().enumerate() {
                run(&mut s, "sketch.point", json!({"id": id, "point": [10 + i * 17, 12 + i * 9], "connect": false}));
            }
            let before = s.doc.to_json();
            let undo = s.undo.len();
            let mut after_first = String::new();
            for (step, horizontal) in [horizontal_first, !horizontal_first].into_iter().enumerate() {
                let cmd = if horizontal { "sketch.constraint.horizontal" } else { "sketch.constraint.vertical" };
                let r = run(&mut s, cmd, json!({"points": ids, "if_redundant": "refuse"}));
                assert_eq!(r["constraints"].as_array().unwrap().len(), n - 1);
                assert_eq!(r["constraint"], r["constraints"][0]);
                assert_eq!(r["sketch"]["dof"], 2 * n - (step + 1) * (n - 1));
                let first = point(&s, &ids[0]);
                for id in &ids[1..] {
                    let p = point(&s, id);
                    assert!((if horizontal { first.y - p.y } else { first.x - p.x }).abs() < 1e-6);
                    if step == 1 {
                        assert!(first.dist(p) < 1e-6);
                    }
                }
                assert_eq!(s.undo.len(), undo + step + 1);
                if step == 0 {
                    after_first = s.doc.to_json();
                }
            }
            let both = s.doc.to_json();
            run(&mut s, "edit.undo", json!({}));
            assert_eq!(s.doc.to_json(), after_first);
            run(&mut s, "edit.undo", json!({}));
            assert_eq!(s.doc.to_json(), before);
            run(&mut s, "edit.redo", json!({}));
            run(&mut s, "edit.redo", json!({}));
            assert_eq!(s.doc.to_json(), both);
        }
    }
}

#[test]
fn multiple_point_auto_alignment_uses_the_first_pairs_axis_for_every_point() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    for (id, at) in [("a", [10, 10]), ("b", [40, 13]), ("c", [11, 80])] {
        run(&mut s, "sketch.point", json!({"point": at, "id": id, "connect": false}));
    }
    let r = run(&mut s, "sketch.constraint.horizontal_vertical", json!({"points": ["a", "b", "c"]}));
    assert_eq!(r["sketch"]["dof"], 4);
    assert!((point(&s, "a").y - point(&s, "b").y).abs() < 1e-6);
    assert!((point(&s, "a").y - point(&s, "c").y).abs() < 1e-6);
}

#[test]
fn failure_of_a_later_alignment_restores_every_midpoint_and_earlier_pair() {
    for redundant in [false, true] {
        let mut s = crate::session();
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.line", json!({"points": [[10, 10], [30, 10]], "ids": ["fixed"], "infer": false, "connect": false}));
        run(&mut s, "sketch.line", json!({"points": [[50, 30], [70, 30]], "ids": ["free"], "infer": false, "connect": false}));
        run(&mut s, "sketch.point", json!({"point": [90, if redundant {10} else {50}], "id": "last", "connect": false}));
        run(&mut s, "sketch.constraint.fix", json!({"entities": ["fixed", "last"]}));
        s.selection = vec![
            crate::Sel::SketchMidpoint { id: "fixed".into() },
            crate::Sel::SketchMidpoint { id: "free".into() },
            crate::Sel::SketchPoint { id: "last".into() },
        ];
        let before = s.doc.to_json();
        let selection = s.selection.clone();
        let undo = s.undo.len();
        let error = s.execute(
            "sketch.constraint.horizontal_vertical",
            &json!({"points": [{"midpoint": "fixed"}, {"midpoint": "free"}, "last"], "mode": "horizontal", "if_redundant": "refuse"}),
        );
        assert!(error.is_err(), "late conflict or redundancy must refuse the entire list");
        assert_eq!(s.doc.to_json(), before);
        assert_eq!(s.selection, selection);
        assert_eq!(s.undo.len(), undo);
        let st = s.model.state();
        let sk = &st.sketch(s.active_sketch.unwrap()).unwrap().sketch;
        assert!(!sk.constraints.iter().any(|c| matches!(c.kind, solidcraft_sketch::ConstraintKind::Midpoint { .. })));
    }
}

#[test]
fn multiple_midpoints_reuse_helpers_and_survive_reopening_and_parent_edits() {
    use solidcraft_sketch::ConstraintKind;
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Aligned"}));
    for (id, a, b) in [("a", [10, 10], [30, 10]), ("b", [40, 30], [60, 30]), ("c", [70, 50], [90, 50])] {
        run(&mut s, "sketch.line", json!({"points": [a, b], "ids": [id], "infer": false, "connect": false}));
    }
    let points = json!([{"midpoint": "a"}, {"midpoint": "b"}, {"midpoint": "c"}]);
    run(&mut s, "sketch.constraint.horizontal", json!({"points": points}));
    let helpers = |s: &Session| {
        s.model
            .state()
            .sketch(s.active_sketch.unwrap())
            .unwrap()
            .sketch
            .constraints
            .iter()
            .filter_map(|c| match c.kind {
                ConstraintKind::Midpoint { p, .. } => Some(p),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let first = helpers(&s);
    assert_eq!(first.len(), 3);
    run(&mut s, "sketch.constraint.vertical", json!({"points": points}));
    assert_eq!(helpers(&s), first);
    let saved = solidcraft_io::write_design(&s.doc).unwrap();
    let mut reopened = crate::unit::session_with_doc(solidcraft_io::read_design(&saved).unwrap().into());
    run(&mut reopened, "sketch.edit", json!({"sketch": "Aligned"}));
    run(&mut reopened, "sketch.move_point", json!({"point": "b.start", "to": [50, 60]}));
    let st = reopened.model.state();
    let sk = &st.sketch(reopened.active_sketch.unwrap()).unwrap().sketch;
    let positions: Vec<_> = ["a", "b", "c"]
        .into_iter()
        .map(|id| {
            let l = sk.curve_index(id).unwrap();
            let p = sk
                .constraints
                .iter()
                .find_map(|c| match c.kind {
                    ConstraintKind::Midpoint { p, l: line } if line == l => Some(p),
                    _ => None,
                })
                .unwrap();
            let m = sk.point(p).unwrap();
            let a = sk.point(sk.resolve_point(&format!("{id}.start")).unwrap()).unwrap();
            let b = sk.point(sk.resolve_point(&format!("{id}.end")).unwrap()).unwrap();
            assert!(m.dist((a + b) * 0.5) < 1e-6);
            m
        })
        .collect();
    assert!(positions.windows(2).all(|pair| pair[0].dist(pair[1]) < 1e-6));
}

#[test]
fn invalid_later_point_and_midpoint_aliases_leave_no_partial_alignment() {
    let mut s = square_with_circle();
    run(&mut s, "sketch.point", json!({"point": "mid:l1", "id": "middle"}));
    for points in [
        json!(["c1.center", {"midpoint": "l1"}, "gone"]),
        json!(["c1.center", {"midpoint": "l1"}, "middle"]),
        json!(["c1.center", "l1.start", "c1.center"]),
    ] {
        let before = s.doc.to_json();
        let undo = s.undo.len();
        assert!(s.execute("sketch.constraint.horizontal", &json!({"points": points})).is_err());
        assert_eq!(s.doc.to_json(), before);
        assert_eq!(s.undo.len(), undo);
    }
}

#[test]
fn multiple_sheet_points_align_in_one_drawing_undo_step() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 5}));
    let drawing = run(&mut s, "drawing.create", json!({"name": "Sheet"}));
    run(&mut s, "drawing.sketch.create", json!({"owner": drawing["sheets"][0]["id"]}));
    for (id, at) in [("a", [20, 30]), ("b", [60, 45]), ("c", [90, 70])] {
        run(&mut s, "sketch.point", json!({"id": id, "point": at, "connect": false}));
    }
    let before = s.drawing("test").unwrap().to_json().unwrap();
    let undo = s.undo.len();
    let mut horizontal = String::new();
    for (step, mode) in ["horizontal", "vertical"].into_iter().enumerate() {
        let result = run(&mut s, "sketch.constraint.horizontal_vertical", json!({"points": ["a", "b", "c"], "mode": mode}));
        assert_eq!(result["constraints"].as_array().unwrap().len(), 2);
        let reading = run(&mut s, "drawing.sketch.inspect", json!({}));
        assert_eq!(reading["dof"], 6 - 2 * (step + 1));
        let points: Vec<_> = reading["points"].as_array().unwrap().iter().filter(|p| p["fixed"] == false).collect();
        assert_eq!(points.len(), 3);
        let ids: std::collections::BTreeSet<_> = points.iter().map(|p| p["id"].as_str().unwrap()).collect();
        assert_eq!(ids.len(), 3);
        for point in &points[1..] {
            assert!((point["at"][1].as_f64().unwrap() - points[0]["at"][1].as_f64().unwrap()).abs() < 1e-6);
            if step == 1 {
                assert!((point["at"][0].as_f64().unwrap() - points[0]["at"][0].as_f64().unwrap()).abs() < 1e-6);
            }
        }
        assert_eq!(s.undo.len(), undo + step + 1);
        if step == 0 {
            horizontal = s.drawing("test").unwrap().to_json().unwrap();
        }
    }
    let both = s.drawing("test").unwrap().to_json().unwrap();
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), horizontal);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);
    run(&mut s, "edit.redo", json!({}));
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), both);
}
