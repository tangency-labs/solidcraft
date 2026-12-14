#![allow(clippy::unwrap_used, clippy::panic)]
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_doc::{Document, FeatureKind, ProfileSel};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::record::Vec2;
use solidcraft_sketch::{CurveKind, Sketch};

use crate::{Session, Snapshot};

fn run(s: &mut Session, command: &str, params: Value) -> Value {
    s.execute(command, &params).unwrap_or_else(|error| panic!("{command}: {error}"))
}
fn rounded() -> (Session, u64, String) {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"Rounded"}));
    let sketch = s.active_sketch.unwrap();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[-38,-33],"p1":[38,33]}));
    let fillet = run(&mut s, "sketch.fillet", json!({"points":["l1.start","l1.end","l2.end","l3.end"],"radius":"1 mm"}));
    (s, sketch, fillet["param"].as_str().unwrap().into())
}
fn offset(s: &mut Session, curve: &str, distance: f64) -> (String, Vec<String>) {
    let result = run(s, "sketch.offset", json!({"linked": true, "curves":[curve],"distance":distance,"side":[0,0]}));
    (result["association"].as_str().unwrap().into(), result["curves"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().into()).collect())
}
fn solved(s: &Session, id: u64) -> Sketch {
    s.model.state().sketch(id).unwrap().sketch.clone()
}
fn arc_centres(sk: &Sketch, curves: &[String]) -> Vec<(String, usize, Vec2)> {
    curves
        .iter()
        .filter_map(|id| {
            let CurveKind::Arc { c, .. } = sk.curves.get(sk.curve_index(id)?)?.kind else { return None };
            Some((id.clone(), c, sk.point(c)?))
        })
        .collect()
}
fn history(stack: &[Snapshot]) -> Vec<(String, String, Option<u64>, String)> {
    stack.iter().map(|entry| (entry.label.clone(), entry.doc.to_json(), entry.active_sketch, format!("{:?}", entry.pending_moves))).collect()
}
fn refuses_atomically(s: &mut Session, command: &str, params: Value) -> String {
    let document = s.doc.to_json();
    let undo = history(&s.undo);
    let redo = history(&s.redo);
    let active = s.active_sketch;
    let error = s.execute(command, &params).unwrap_err().to_string();
    assert_eq!(s.doc.to_json(), document);
    assert_eq!(history(&s.undo), undo);
    assert_eq!(history(&s.redo), redo);
    assert_eq!(s.active_sketch, active);
    error
}

#[test]
fn offset_guard_retired_parent_refuses_new_child_without_destroying_redo() {
    let (mut s, sketch, _) = rounded();
    let (_, outputs) = offset(&mut s, "l1", 1.4);
    assert_eq!(outputs.len(), 4);
    assert_eq!(solved(&s, sketch).offsets[0].topology.as_ref().unwrap().roles.iter().filter(|r| r.retired).count(), 4);
    run(&mut s, "sketch.point", json!({"point":[100,100]}));
    run(&mut s, "edit.undo", json!({}));
    assert!(!s.redo.is_empty());
    let error = refuses_atomically(&mut s, "sketch.offset", json!({"linked": true, "curves":[outputs[0]],"distance":0.2,"side":[0,0]}));
    assert!(error.contains("retired corner") && error.contains("break its offset association"), "{error}");
}

#[test]
fn offset_guard_live_child_follows_radius_then_retirement_is_honest() {
    let (mut s, sketch, radius) = rounded();
    let (_, parent) = offset(&mut s, "l1", 0.2);
    let (child_association, child) = offset(&mut s, &parent[0], 0.2);
    let arc_radius = |s: &Session| {
        let sk = solved(s, sketch);
        child
            .iter()
            .filter_map(|id| {
                let CurveKind::Arc { c, a, .. } = sk.curves.get(sk.curve_index(id)?)?.kind else { return None };
                Some(sk.point(c)?.dist(sk.point(a)?))
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(arc_radius(&s).len(), 4);
    assert!(arc_radius(&s).iter().all(|r| (*r - 0.6).abs() < 1e-6));
    run(&mut s, "parameters.change", json!({"name":radius,"expression":"2 mm"}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()));
    assert!(arc_radius(&s).iter().all(|r| (*r - 1.6).abs() < 1e-6));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch":sketch,"profiles":{"offset_boundaries":[child_association]},"distance":2,"operation":"new","body_name":"Child"}),
    );
    let before = s.doc.to_json();
    let undo = history(&s.undo);
    let redo = history(&s.redo);
    match s.execute("parameters.change", &json!({"name":radius,"expression":"0.1 mm"})) {
        Err(error) => {
            assert!(error.to_string().contains("offset"), "{error}");
            assert_eq!(s.doc.to_json(), before);
            assert_eq!(history(&s.undo), undo);
            assert_eq!(history(&s.redo), redo);
        }
        Ok(_) => {
            assert!(s.model.results.iter().any(|r| r.error.is_some()), "retired parent must not keep a stale successful child");
            assert!(s.world_state().unwrap().body("Child").is_none());
            let reopened = crate::session_new(Document::from_json(&s.doc.to_json()).unwrap());
            assert!(reopened.model.results.iter().any(|r| r.error.is_some()));
            assert!(reopened.world_state().unwrap().body("Child").is_none());
        }
    }
}

#[test]
fn offset_guard_partial_delete_requires_break_and_surviving_arc_centres_detach() {
    let (mut s, sketch, _) = rounded();
    let (association, outputs) = offset(&mut s, "l1", 0.2);
    let error = refuses_atomically(&mut s, "sketch.delete", json!({"entities":[outputs[0]]}));
    assert!(error.contains("break the offset association"), "{error}");
    let source = solved(&s, sketch);
    let source_ids: Vec<_> = source.curves.iter().filter(|c| !outputs.contains(&c.id)).map(|c| c.id.clone()).collect();
    let source_centres = arc_centres(&source, &source_ids);
    assert_eq!(source_centres.len(), 4);
    run(&mut s, "sketch.offset.break", json!({"curve":association}));
    let released = solved(&s, sketch);
    let independent = arc_centres(&released, &outputs);
    assert_eq!(independent.len(), 4);
    assert!(independent.iter().all(|(_, centre, _)| source_centres.iter().all(|(_, source, _)| centre != source)));
    // Released geometry is editable: anchor its new centres independently, then
    // move a source centre. Shared source nodes would block that actual move.
    let released_centres: Vec<_> = independent.iter().map(|(id, _, _)| format!("{id}.center")).collect();
    run(&mut s, "sketch.constraint.fix", json!({"entities":released_centres,"fixed":true}));
    run(&mut s, "sketch.delete", json!({"entities":[outputs[0]]}));
    let deleted = solved(&s, sketch);
    assert!(deleted.curve_index(&outputs[0]).is_none());
    let survivors = arc_centres(&deleted, &outputs);
    let (source_id, _, position) = source_centres.first().unwrap();
    let target = *position + Vec2::new(5.0, 5.0);
    run(&mut s, "sketch.move_point", json!({"point":format!("{source_id}.center"),"to":[target.x,target.y]}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()));
    let changed = solved(&s, sketch);
    for (id, _, position) in independent {
        let after = arc_centres(&changed, std::slice::from_ref(&id));
        assert_eq!(after.len(), 1);
        assert!(
            after[0].2.dist(position) < 1e-8,
            "{id}: released {position:?}, after deletion {:?}, after source move {:?}; deleted curve {}",
            survivors.iter().find(|(curve, _, _)| curve == &id),
            after[0],
            outputs[0]
        );
    }
    let moved = arc_centres(&changed, std::slice::from_ref(source_id));
    assert_eq!(moved.len(), 1);
    assert!(moved[0].2.dist(target) < 1e-8);
    assert!(moved[0].2.dist(*position) > 5.0);
}

#[test]
fn offset_guard_complete_delete_keeps_dangling_profile_loadable_without_circle_retarget() {
    let (mut s, sketch, _) = rounded();
    let (association, outputs) = offset(&mut s, "l1", 0.2);
    run(&mut s, "sketch.circle.center", json!({"center":[100,0],"radius":3,"id":"Unrelated"}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch":sketch,"profiles":{"offset_boundaries":[association]},"distance":2,"operation":"new","name":"OffsetBody","body_name":"Selected"}),
    );
    run(&mut s, "sketch.edit", json!({"sketch":sketch,"restore_marker":false}));
    run(&mut s, "sketch.delete", json!({"entities":outputs}));
    let saved = s.doc.to_json();
    let FeatureKind::Extrude { profiles: ProfileSel::OffsetBoundaries { associations }, .. } = &s.doc.find_feature("OffsetBody").unwrap().kind else {
        panic!("explicit offset identity lost")
    };
    assert_eq!(associations, &vec![association]);
    let check = |s: &Session| {
        assert!(solved(s, sketch).curve_index("Unrelated").is_some());
        assert!(s.model.results.iter().find(|r| r.id == s.doc.find_feature("OffsetBody").unwrap().id).unwrap().error.is_some());
        assert!(s.world_state().unwrap().body("Selected").is_none(), "dangling selection must never adopt the unrelated circle");
    };
    check(&s);
    let reopened = crate::session_new(Document::from_json(&saved).unwrap());
    check(&reopened);
    assert_eq!(reopened.doc.to_json(), saved);
}

/// A 4-span fit point spline `s1` and its 2 mm offset: one compact fit point spline, kept with
/// its source as a one-source chain offset. Returns the sketch and the offset's curve id.
fn compact_offset() -> (Session, u64, String) {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    let sketch = s.active_sketch.unwrap();
    run(&mut s, "sketch.spline.fit_point", json!({"points":[[0,0],[10,5],[20,-3],[30,4],[40,0]],"ids":["s1"]}));
    let result = run(&mut s, "sketch.offset", json!({"linked": true, "curves":["s1"],"distance":"2 mm","chain":true}));
    let output: String = result["curves"][0].as_str().unwrap().into();
    let sk = solved(&s, sketch);
    assert!(sk.freeform_offsets.is_empty(), "not a linked offset");
    assert_eq!(sk.freeform_chain_offsets.len(), 1, "a compact offset kept with its source");
    assert!(matches!(sk.curves[sk.curve_index(&output).unwrap()].kind, CurveKind::Spline { control: false, .. }), "a fit point spline");
    (s, sketch, output)
}

/// A place halfway along curve `id`, and its last point.
fn middle_and_end(s: &Session, sketch: u64, id: &str) -> (Vec2, Vec2) {
    let sk = solved(s, sketch);
    let poly = sk.polyline(sk.curve_index(id).unwrap());
    (poly[poly.len() / 2], *poly.last().unwrap())
}

/// The nearest and farthest that curve `output`'s points are from curve `source` (both as
/// drawn polylines).
fn gap(sk: &Sketch, source: &str, output: &str) -> (f64, f64) {
    let source = sk.polyline(sk.curve_index(source).unwrap());
    let output = sk.polyline(sk.curve_index(output).unwrap());
    let near = |q: Vec2| {
        source
            .windows(2)
            .map(|w| {
                let d = w[1] - w[0];
                let t = ((q - w[0]).dot(d) / d.dot(d)).clamp(0.0, 1.0);
                q.dist(w[0] + d * t)
            })
            .fold(f64::INFINITY, f64::min)
    };
    output.iter().fold((f64::INFINITY, 0.0_f64), |(lo, hi), q| (lo.min(near(*q)), hi.max(near(*q))))
}

/// The compact offset still runs 2 mm from its source, and is still the one curve it holds.
fn follows(s: &Session, sketch: u64, output: &str) {
    let sk = solved(s, sketch);
    assert_eq!(sk.freeform_chain_offsets.len(), 1);
    assert_eq!(sk.freeform_chain_offsets[0].outputs, vec![output.to_string()]);
    let (lo, hi) = gap(&sk, "s1", output);
    assert!((lo - 2.0).abs() < 0.02 && (hi - 2.0).abs() < 0.02, "{lo}..{hi} mm from the source");
}

/// Trim, Break and Extend refuse a compact offset's curve as they refuse a linked offset's: its
/// rebuild would put back what they cut.
#[test]
fn compact_offset_output_refuses_trim_break_and_extend() {
    let (mut s, sketch, output) = compact_offset();
    let (mid, end) = middle_and_end(&s, sketch, &output);
    for (command, params) in [
        ("sketch.trim", json!({"curve": output.as_str(), "at": [mid.x, mid.y]})),
        ("sketch.break", json!({"curve": output.as_str(), "points": [[mid.x, mid.y]]})),
        ("sketch.extend", json!({"curve": output.as_str(), "at": [end.x + 1.0, end.y]})),
    ] {
        let error = refuses_atomically(&mut s, command, params);
        assert!(error.contains("break the offset association"), "{command}: {error}");
    }
}

/// A trim path that crosses only a compact offset's curve passes it over, as it does a linked
/// offset's.
#[test]
fn compact_offset_output_is_passed_over_by_a_trim_path() {
    let (mut s, sketch, output) = compact_offset();
    let (mid, _) = middle_and_end(&s, sketch, &output);
    let _ = s.execute("sketch.trim.path", &json!({"points": [[mid.x, mid.y - 0.5], [mid.x, mid.y + 0.5]]}));
    follows(&s, sketch, &output);
}

#[test]
fn compact_offset_output_refuses_detach_point() {
    let (mut s, _, output) = compact_offset();
    let error = refuses_atomically(&mut s, "sketch.detach_point", json!({"curve": output.as_str(), "point": format!("{output}.end")}));
    assert!(error.contains("break the offset association"), "{error}");
}

#[test]
fn compact_offset_output_refuses_inserted_and_removed_points() {
    let (mut s, sketch, output) = compact_offset();
    let (mid, _) = middle_and_end(&s, sketch, &output);
    let error = refuses_atomically(&mut s, "sketch.spline.insert_point", json!({"curve": output.as_str(), "at": [mid.x, mid.y]}));
    assert!(error.contains("offset spline follows its source"), "{error}");
    let sk = solved(&s, sketch);
    let CurveKind::Spline { pts, .. } = &sk.curves[sk.curve_index(&output).unwrap()].kind else { panic!("a spline") };
    let point = sk.points[pts[pts.len() / 2]].id.clone();
    let error = refuses_atomically(&mut s, "sketch.spline.remove_point", json!({"curve": output.as_str(), "point": point}));
    assert!(error.contains("offset spline follows its source"), "{error}");
}

#[test]
fn compact_offset_output_refuses_tangent_handles() {
    let (mut s, _, output) = compact_offset();
    let error = refuses_atomically(&mut s, "sketch.spline.handles", json!({"curve": output.as_str()}));
    assert!(error.contains("no tangent handles"), "{error}");
}

/// The source of a compact offset takes and gives up points: the offset is fitted again from
/// whatever the source has become (a linked offset, one node role per source piece, refuses).
#[test]
fn compact_offset_follows_points_inserted_into_and_removed_from_its_source() {
    let (mut s, sketch, output) = compact_offset();
    run(&mut s, "sketch.spline.insert_point", json!({"curve": "s1", "at": [15, 2]}));
    follows(&s, sketch, &output);
    let sk = solved(&s, sketch);
    let CurveKind::Spline { pts, .. } = &sk.curves[sk.curve_index("s1").unwrap()].kind else { panic!("a spline") };
    assert_eq!(pts.len(), 6);
    let point = sk.points[pts[4]].id.clone();
    run(&mut s, "sketch.spline.remove_point", json!({"curve": "s1", "point": point}));
    follows(&s, sketch, &output);
}

/// Dragging a compact offset's source moves the offset with every step, as it moves a linked
/// offset: the drag solves the sketch again whenever it holds a free-form offset of either kind.
#[test]
fn compact_offset_follows_a_live_drag_of_its_source() {
    let (mut s, sketch, output) = compact_offset();
    let sk = solved(&s, sketch);
    let CurveKind::Spline { pts, .. } = &sk.curves[sk.curve_index("s1").unwrap()].kind else { panic!("a spline") };
    let point = sk.points[pts[2]].id.clone();
    let before = sk.polyline(sk.curve_index(&output).unwrap());
    run(&mut s, "sketch.drag", json!({"entity": point.as_str(), "from": [20, -3], "to": [20, 3], "live": true}));
    let dragged = s.doc.sketch(sketch).unwrap();
    assert!(dragged.points[pts[2]].pos.dist(Vec2::new(20.0, 3.0)) < 1e-6, "the source point moved");
    let after = dragged.polyline(dragged.curve_index(&output).unwrap());
    assert!(before.iter().zip(&after).any(|(a, b)| a.dist(*b) > 1.0), "the offset moved with its source");
    let (lo, hi) = gap(dragged, "s1", &output);
    assert!((lo - 2.0).abs() < 0.02 && (hi - 2.0).abs() < 0.02, "{lo}..{hi} mm from the source");
    run(&mut s, "sketch.drag_end", json!({}));
    follows(&s, sketch, &output);
}

#[test]
fn offset_guard_unfix_refuses_offset_pinned_point_until_broken() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let sketch = s.active_sketch.unwrap();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-20, -12], "p1": [20, 12]}));
    let off = run(&mut s, "sketch.offset", json!({"linked": true, "curves": ["l1"], "distance": 5, "side": [0, 25]}));
    let out_curve = off["curves"][0].as_str().unwrap().to_string();
    let sk = solved(&s, sketch);
    let CurveKind::Line { a, .. } = sk.curves[sk.curve_index(&out_curve).unwrap()].kind else { panic!("offset line") };
    let pt_id = sk.points[a].id.clone();
    assert_eq!(sk.offset_pinned_point_curve(a), Some(out_curve.as_str()));

    // Both explicit unfix and toggle Fix/Unfix refuse atomically with guidance to break the offset.
    let err = refuses_atomically(&mut s, "sketch.constraint.fix", json!({"entities": [pt_id.as_str()], "fixed": false}));
    assert!(err.contains("Break Offset Association"), "{err}");
    let toggle_err = refuses_atomically(&mut s, "sketch.constraint.fix", json!({"entities": [pt_id.as_str()]}));
    assert!(toggle_err.contains("Break Offset Association"), "{toggle_err}");

    // Breaking the offset frees its points so Fix/Unfix and constraint deletion work normally.
    run(&mut s, "sketch.offset.break", json!({"curve": out_curve.as_str()}));
    let broken = solved(&s, sketch);
    assert_eq!(broken.offset_pinned_point_curve(a), None);
    assert!(!broken.points[a].fixed);
    run(&mut s, "sketch.constraint.fix", json!({"entities": [pt_id.as_str()], "fixed": true}));
    let fixed = solved(&s, sketch);
    let fix_id = fixed.constraints.iter().find(|c| matches!(c.kind, solidcraft_sketch::ConstraintKind::Fix { p } if p == a)).unwrap().id.clone();
    run(&mut s, "sketch.delete", json!({"entities": [fix_id.as_str()]}));
    assert!(!solved(&s, sketch).point_locked(a));
}
