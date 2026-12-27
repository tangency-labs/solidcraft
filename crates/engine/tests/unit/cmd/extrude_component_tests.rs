//! `solid.extrude`'s New Component operation, made and edited, and Extrude Cut.

use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params).unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// Two separate rectangles on XY, 20 × 10 and 10 × 10, and a parameter `h` of 5 mm.
fn two_profiles() -> Session {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "h", "expression": "5 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [40, 0], "p1": [50, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    s
}

/// One 20 × 10 rectangle on XY.
fn one_profile() -> Session {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    s
}

fn volume(s: &Session, body: &str) -> f64 {
    solidcraft_kernel::measure(&s.world_state().unwrap().body(body).unwrap().body).unwrap().volume
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

fn component_of(s: &Session, body: &str) -> u64 {
    let state = s.model.state();
    s.doc.model_body_component(state.body(body).unwrap())
}

fn component_name(s: &Session, id: u64) -> String {
    s.doc.components.iter().find(|c| c.id == id).map(|c| c.name.clone()).unwrap_or_default()
}

fn errors(s: &Session) -> Vec<String> {
    s.doc.features.iter().filter_map(|f| s.model.result(f.id).and_then(|r| r.error.clone())).collect()
}

fn redefine(s: &mut Session, feature: &str, params: Value) -> crate::Result<Value> {
    s.execute("timeline.redefine", &json!({"feature": feature, "command": "solid.extrude", "params": params}))
}

#[test]
fn new_component_holds_every_new_body_follows_parameters_and_reopens() {
    let mut s = two_profiles();
    let before = s.doc.clone();
    let undo = s.undo.len();
    let r = run(&mut s, "solid.extrude", json!({"distance": "h", "operation": "new_component", "component_name": "Brackets", "name": "E"}));
    let component = r["component"].as_u64().unwrap();
    assert_eq!(component_name(&s, component), "Brackets");
    assert_eq!(s.doc.components.len(), before.components.len() + 1);
    assert_eq!(s.active_component, 0, "the active component stays");
    assert_eq!(s.undo.len(), undo + 1, "one step to undo");
    assert_eq!(s.doc.find_feature("E").unwrap().component, component);
    for (body, expected) in [("Body1", 20.0 * 10.0 * 5.0), ("Body2", 10.0 * 10.0 * 5.0)] {
        assert_eq!(component_of(&s, body), component);
        assert!(close(volume(&s, body), expected), "{body}: {}", volume(&s, body));
    }

    run(&mut s, "parameters.change", json!({"name": "h", "expression": "9 mm"}));
    assert!(close(volume(&s, "Body1"), 1800.0) && close(volume(&s, "Body2"), 900.0));
    assert_eq!(component_of(&s, "Body2"), component);

    let reopened = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(component_of(&reopened, "Body1"), component);
    assert!(close(volume(&reopened, "Body1"), 1800.0));
    assert_eq!(reopened.doc.component_started_by(reopened.doc.find_feature("E").unwrap().id), Some(component));

    run(&mut s, "timeline.suppress", json!({"feature": "E"}));
    assert_eq!(errors(&s), Vec::<String>::new(), "suppressing leaves no step behind that fails");
    assert!(s.model.state().bodies.is_empty());

    for _ in 0..3 {
        run(&mut s, "edit.undo", json!({}));
    }
    assert_eq!(*s.doc, *before);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(component_of(&s, "Body1"), component);
}

#[test]
fn new_component_gets_a_default_name_and_goes_under_the_active_component() {
    let mut s = one_profile();
    let owner = run(&mut s, "component.create", json!({"name": "Owner", "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": owner["occurrence"], "translate": [100, 0, 0]}));
    let owner = owner["component"].as_u64().unwrap();
    let r = run(&mut s, "solid.extrude", json!({"sketch": "Sketch1", "distance": 5, "operation": "New Component"}));
    let component = r["component"].as_u64().unwrap();
    assert!(component_name(&s, component).starts_with("Component"), "{}", component_name(&s, component));
    assert_eq!(s.doc.components.iter().find(|c| c.id == component).unwrap().parent, owner);
    assert_eq!(s.active_component, owner);
    assert_eq!(component_of(&s, "Body1"), component);
    // The sketch is the root's, so the body stands where it was drawn.
    let bbox = solidcraft_kernel::measure(&s.world_state().unwrap().body("Body1").unwrap().body).unwrap().bbox;
    assert!(close(bbox.min.x, 0.0) && close(bbox.max.x, 20.0), "{bbox:?}");
}

#[test]
fn refused_new_component_calls_leave_nothing_behind() {
    let mut s = one_profile();
    for params in [
        json!({"distance": 0, "operation": "new_component"}),
        json!({"distance": 5, "operation": "join", "new_component": true}),
        json!({"distance": 5, "operation": "new_component", "new_component": false}),
        json!({"distance": 5, "component_name": "Loose"}),
    ] {
        let before = s.doc.to_json();
        assert!(s.execute("solid.extrude", &params).is_err(), "{params}");
        assert_eq!(s.doc.to_json(), before, "{params}");
        assert_eq!(s.active_component, 0, "{params}");
    }
}

#[test]
fn editing_new_body_to_new_component_and_back_keeps_later_features() {
    let mut s = one_profile();
    run(&mut s, "solid.extrude", json!({"distance": 5, "name": "E"}));
    run(&mut s, "solid.fillet", json!({"body": "Body1", "edges": [[20, 10, 2.5]], "radius": 1, "name": "Round"}));
    let rounded = volume(&s, "Body1");
    let before = s.doc.clone();

    redefine(&mut s, "E", json!({"distance": 5, "operation": "new_component", "component_name": "Part"})).unwrap();
    let component = s.doc.find_component("Part").unwrap();
    assert_eq!(component_of(&s, "Body1"), component);
    assert!(close(volume(&s, "Body1"), rounded));
    assert_eq!(errors(&s), Vec::<String>::new());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(*s.doc, *before);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(component_of(&s, "Body1"), component);

    // An edit that keeps New Component keeps the component, and may rename it.
    redefine(&mut s, "E", json!({"distance": 7, "operation": "new_component", "component_name": "Renamed"})).unwrap();
    assert_eq!(s.doc.find_component("Renamed"), Some(component));
    assert_eq!(component_of(&s, "Body1"), component);
    // So does an edit that says nothing about components, as scripts written before this do.
    redefine(&mut s, "E", json!({"distance": 5, "operation": "new"})).unwrap();
    assert_eq!(component_of(&s, "Body1"), component);

    redefine(&mut s, "E", json!({"distance": 5, "operation": "new", "new_component": false})).unwrap();
    assert_eq!(component_of(&s, "Body1"), 0);
    assert!(!s.doc.components.iter().any(|c| c.id == component), "the emptied component goes");
    assert!(close(volume(&s, "Body1"), rounded));
    assert_eq!(errors(&s), Vec::<String>::new());
}

#[test]
fn editing_to_new_component_is_refused_when_a_later_feature_would_change() {
    let mut s = one_profile();
    run(&mut s, "solid.extrude", json!({"distance": 5, "name": "E"}));
    // A cut that names no bodies works on the active component's.
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 20, "corner": [2, 2, -5], "operation": "cut", "name": "Slot"}));
    let before = s.doc.to_json();
    let error = redefine(&mut s, "E", json!({"distance": 5, "operation": "new_component"})).unwrap_err().to_string();
    assert!(error.contains("Slot"), "{error}");
    assert_eq!(s.doc.to_json(), before);
    assert!(close(volume(&s, "Body1"), 1000.0 - 4.0 * 4.0 * 5.0));
}

#[test]
fn leaving_a_moved_component_is_refused() {
    let mut s = one_profile();
    let component = run(&mut s, "solid.extrude", json!({"distance": 5, "operation": "new_component", "name": "E"}))["component"].as_u64().unwrap();
    let occurrence = s.doc.occurrence_of(component).unwrap().id;
    // A design's first part is grounded when it is made.
    run(&mut s, "occurrence.ground", json!({"occurrence": occurrence, "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "translate": [0, 0, 100], "capture": true}));
    let before = s.doc.to_json();
    let error = redefine(&mut s, "E", json!({"distance": 5, "operation": "new", "new_component": false})).unwrap_err().to_string();
    assert!(error.contains("moved"), "{error}");
    assert_eq!(s.doc.to_json(), before);
}

/// The refusal says which Operation keeps a Box in its moved component, and that edit applies (#33755).
#[test]
fn leaving_a_moved_component_names_the_operation_that_keeps_a_box_in_it() {
    let mut s = crate::session();
    let shape = |length: f64, extra: Value| {
        let mut p = json!({"length": length, "width": 20, "height": 5, "corner": [40, 0, 0]});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        p
    };
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 5, "new_component": true}));
    let component =
        run(&mut s, "solid.box", shape(20.0, json!({"new_component": true, "name": "Second", "body_name": "Part"})))["component"].as_u64().unwrap();
    let occurrence = s.doc.occurrence_of(component).unwrap().id;
    run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "translate": [50, 0, 0]}));
    run(&mut s, "component.capture_position", json!({}));
    let before = s.doc.to_json();
    let error =
        redefine_with(&mut s, "solid.box", "Second", shape(20.0, json!({"operation": "new", "new_component": false}))).unwrap_err().to_string();
    assert!(error.contains("choose New Component as the Operation"), "{error}");
    assert_eq!(s.doc.to_json(), before);

    redefine_with(&mut s, "solid.box", "Second", shape(30.0, json!({"operation": "new_component"}))).unwrap();
    assert_eq!(component_of(&s, "Part"), component);
    assert!(close(volume(&s, "Part"), 30.0 * 20.0 * 5.0));
    let bbox = solidcraft_kernel::measure(&s.world_state().unwrap().body("Part").unwrap().body).unwrap().bbox;
    assert!(close(bbox.min.x, 90.0) && close(bbox.max.x, 120.0), "{bbox:?}");
}

#[test]
fn editing_new_component_to_join_joins_in_the_parent() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 5, "corner": [-10, 0, 0], "body_name": "Base"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    let component = run(&mut s, "solid.extrude", json!({"distance": 5, "operation": "new_component", "name": "E"}))["component"].as_u64().unwrap();
    redefine(&mut s, "E", json!({"distance": 5, "operation": "join", "targets": ["Base"], "new_component": false})).unwrap();
    assert_eq!(s.doc.find_feature("E").unwrap().component, 0);
    assert!(!s.doc.components.iter().any(|c| c.id == component));
    assert_eq!(s.model.state().bodies.len(), 1);
    assert!(close(volume(&s, "Base"), 500.0 + 1000.0), "{}", volume(&s, "Base"));
}

#[test]
fn a_component_that_holds_something_else_is_kept() {
    let mut s = one_profile();
    let component = run(&mut s, "solid.extrude", json!({"distance": 5, "operation": "new_component", "name": "E"}))["component"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component": component}));
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [50, 0, 0], "body_name": "Extra"}));
    redefine(&mut s, "E", json!({"distance": 5, "operation": "new", "new_component": false})).unwrap();
    assert!(s.doc.components.iter().any(|c| c.id == component));
    assert_eq!(component_of(&s, "Extra"), component);
    assert_eq!(component_of(&s, "Body1"), 0);
}

#[test]
fn a_component_made_by_hand_is_not_taken_for_new_component() {
    let mut s = one_profile();
    let component = run(&mut s, "component.create", json!({"name": "Hand", "activate": true}))["component"].as_u64().unwrap();
    run(&mut s, "solid.extrude", json!({"sketch": "Sketch1", "distance": 5, "name": "E"}));
    assert_eq!(s.doc.component_started_by(s.doc.find_feature("E").unwrap().id), None);
    // Changing its operation leaves it where it is.
    redefine(&mut s, "E", json!({"sketch": "Sketch1", "distance": 5, "operation": "new", "new_component": false})).unwrap();
    assert_eq!(s.doc.find_feature("E").unwrap().component, component);
}

#[test]
fn a_step_added_before_the_extrude_keeps_it_new_component() {
    let mut s = one_profile();
    let component = run(&mut s, "solid.extrude", json!({"distance": 5, "operation": "new_component", "name": "E"}))["component"].as_u64().unwrap();
    run(&mut s, "timeline.rollback", json!({"position": 1}));
    run(&mut s, "component.activate", json!({"component": component}));
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [50, 0, 0], "body_name": "Early"}));
    run(&mut s, "timeline.rollback", json!({"position": "end"}));
    let id = s.doc.find_feature("E").unwrap().id;
    assert_eq!(s.doc.component_started_by(id), Some(component));
    redefine(&mut s, "E", json!({"distance": 5, "operation": "new", "new_component": false})).unwrap();
    assert_eq!(s.doc.find_feature("E").unwrap().component, 0);
}

#[test]
fn leaving_keeps_a_component_that_a_joint_origin_is_on() {
    let mut s = one_profile();
    let component = run(&mut s, "solid.extrude", json!({"distance": 5, "operation": "new_component", "name": "E"}))["component"].as_u64().unwrap();
    let occurrence = s.doc.occurrence_of(component).unwrap().id;
    run(&mut s, "joint.origin", json!({"name": "Mount", "occurrence": occurrence, "point": [0, 0, 0]}));
    redefine(&mut s, "E", json!({"distance": 5, "operation": "new", "new_component": false})).unwrap();
    assert!(s.doc.components.iter().any(|c| c.id == component));
    assert_eq!(s.doc.assembly.origins.len(), 1);
}

#[test]
fn a_later_step_that_changes_only_until_a_removal_still_refuses_the_move() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 5, "corner": [100, 0, 0], "body_name": "Base"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5, "name": "E", "body_name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 20, "corner": [2, 2, -5], "operation": "cut", "name": "Slot"}));
    run(&mut s, "solid.remove", json!({"bodies": ["Plate"], "name": "Gone"}));
    let before = s.doc.to_json();
    let error = redefine(&mut s, "E", json!({"distance": 5, "operation": "new_component"})).unwrap_err().to_string();
    assert!(error.contains("Slot"), "{error}");
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn leaving_a_turned_component_is_refused_when_only_the_turn_differs() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0], [20, 5], [5, 5], [5, 10], [0, 10]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    let component = run(&mut s, "solid.extrude", json!({"distance": 5, "operation": "new_component", "name": "E"}))["component"].as_u64().unwrap();
    let occurrence = s.doc.occurrence_of(component).unwrap().id;
    let body = |s: &Session| solidcraft_kernel::measure(&s.world_state().unwrap().body("Body1").unwrap().body).unwrap();
    let drawn = body(&s);
    run(&mut s, "occurrence.ground", json!({"occurrence": occurrence, "grounded": false}));
    // Half a turn about the middle of the L's box: same volume, area and box.
    run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "axis": [0, 0, 1], "angle": "180 deg", "capture": true}));
    let turned = body(&s).bbox;
    let shift = [drawn.bbox.min.x - turned.min.x, drawn.bbox.min.y - turned.min.y, 0.0];
    run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "translate": shift, "capture": true}));
    let turned = body(&s);
    assert!(close(turned.bbox.min.x, drawn.bbox.min.x) && close(turned.bbox.max.y, drawn.bbox.max.y), "{:?}", turned.bbox);
    assert!((turned.centroid.x - drawn.centroid.x).abs() > 1.0);
    let before = s.doc.to_json();
    let error = redefine(&mut s, "E", json!({"distance": 5, "operation": "new", "new_component": false})).unwrap_err().to_string();
    assert!(error.contains("moved"), "{error}");
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn leaving_a_turned_round_part_is_refused_though_it_measures_the_same() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5}));
    run(&mut s, "sketch.finish", json!({}));
    let component = run(&mut s, "solid.extrude", json!({"distance": 5, "operation": "new_component", "name": "E"}))["component"].as_u64().unwrap();
    let occurrence = s.doc.occurrence_of(component).unwrap().id;
    run(&mut s, "occurrence.ground", json!({"occurrence": occurrence, "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "axis": [0, 0, 1], "angle": "90 deg", "capture": true}));
    let before = s.doc.to_json();
    let error = redefine(&mut s, "E", json!({"distance": 5, "operation": "new", "new_component": false})).unwrap_err().to_string();
    assert!(error.contains("turned"), "{error}");
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn leaving_a_component_that_a_history_step_turned_and_turned_back_is_refused() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    // A round part measures the same after any quarter turn, so only the history shows it.
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5}));
    run(&mut s, "sketch.finish", json!({}));
    let component = run(&mut s, "solid.extrude", json!({"distance": 5, "operation": "new_component", "name": "E"}))["component"].as_u64().unwrap();
    let occurrence = s.doc.occurrence_of(component).unwrap().id;
    run(&mut s, "occurrence.ground", json!({"occurrence": occurrence, "grounded": false}));
    for angle in ["90 deg", "-90 deg"] {
        run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "axis": [0, 0, 1], "angle": angle, "capture": false}));
        run(&mut s, "component.capture_position", json!({}));
    }
    assert_eq!(s.doc.features.iter().filter(|f| matches!(f.kind, solidcraft_doc::FeatureKind::CapturePosition { .. })).count(), 2);
    // It ends where it began, so only the history shows the turn.
    assert_eq!(s.doc.occurrence_of(component).unwrap().transform.iter().flatten().filter(|x| x.abs() > 1e-9).count(), 4);
    let before = s.doc.to_json();
    let error = redefine(&mut s, "E", json!({"distance": 5, "operation": "new", "new_component": false})).unwrap_err().to_string();
    assert!(error.contains("history"), "{error}");
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn a_moved_part_inside_the_component_does_not_keep_the_extrude_in_it() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5}));
    run(&mut s, "sketch.finish", json!({}));
    let outer = run(&mut s, "solid.extrude", json!({"distance": 5, "operation": "new_component", "name": "E"}))["component"].as_u64().unwrap();
    let outer_occurrence = s.doc.occurrence_of(outer).unwrap().id;
    let inner = run(&mut s, "component.create", json!({"name": "Inner", "parent": outer, "activate": false, "grounded": false}));
    let inner_occurrence = inner["occurrence"].as_u64().unwrap();
    run(
        &mut s,
        "occurrence.move",
        json!({"occurrence": inner_occurrence, "path": [outer_occurrence, inner_occurrence], "translate": [20, 0, 0], "capture": false}),
    );
    run(&mut s, "component.capture_position", json!({}));
    let step = s.doc.features.iter().find_map(|f| match &f.kind {
        solidcraft_doc::FeatureKind::CapturePosition { moves, .. } => Some(moves.clone()),
        _ => None,
    });
    let moves = step.unwrap();
    assert!(moves.iter().all(|m| m.occurrence == inner_occurrence));
    assert!(
        moves.iter().any(|m| m.path.as_ref().is_some_and(|path| path.contains(&outer_occurrence))),
        "the move names the outer placement in its path"
    );
    // Only the inner part moved, so the outer component is still where its parent has it.
    redefine(&mut s, "E", json!({"distance": 5, "operation": "new", "new_component": false})).unwrap();
    assert_eq!(s.doc.find_feature("E").unwrap().component, 0);
    assert!(s.doc.components.iter().any(|c| c.id == outer), "the outer component stays because it holds the inner one");
}

/// A 10 × 10 square on XY from x = 10 to 20, turned about the sketch's y axis: a ring of volume
/// π × (20² − 10²) × 10.
fn ring_sketch() -> Session {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 0], "p1": [20, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    s
}

const RING: f64 = std::f64::consts::PI * 300.0 * 10.0;

fn redefine_revolve(s: &mut Session, feature: &str, params: Value) -> crate::Result<Value> {
    s.execute("timeline.redefine", &json!({"feature": feature, "command": "solid.revolve", "params": params}))
}

#[test]
fn a_revolve_in_a_new_component_follows_the_component_save_and_undo() {
    let mut s = ring_sketch();
    let before = s.doc.clone();
    let undo = s.undo.len();
    let r = run(&mut s, "solid.revolve", json!({"axis": "y", "operation": "new_component", "component_name": "Ring", "name": "R"}));
    let component = r["component"].as_u64().unwrap();
    assert_eq!(component_name(&s, component), "Ring");
    assert_eq!(s.active_component, 0, "the active component stays");
    assert_eq!(s.undo.len(), undo + 1, "one step to undo");
    assert_eq!(s.doc.find_feature("R").unwrap().component, component);
    assert_eq!(component_of(&s, "Body1"), component);
    assert!((volume(&s, "Body1") - RING).abs() < 1.0, "{}", volume(&s, "Body1"));

    let reopened = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(component_of(&reopened, "Body1"), component);
    assert_eq!(reopened.doc.component_started_by(reopened.doc.find_feature("R").unwrap().id), Some(component));

    run(&mut s, "timeline.suppress", json!({"feature": "R"}));
    assert_eq!(errors(&s), Vec::<String>::new());
    assert!(s.model.state().bodies.is_empty());
    for _ in 0..2 {
        run(&mut s, "edit.undo", json!({}));
    }
    assert_eq!(*s.doc, *before);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(component_of(&s, "Body1"), component);
}

#[test]
fn a_revolve_goes_between_new_body_and_new_component_and_back() {
    let mut s = ring_sketch();
    run(&mut s, "solid.revolve", json!({"axis": "y", "name": "R"}));
    let before = s.doc.clone();

    redefine_revolve(&mut s, "R", json!({"axis": "y", "operation": "new_component", "component_name": "Ring"})).unwrap();
    let component = s.doc.find_component("Ring").unwrap();
    assert_eq!(component_of(&s, "Body1"), component);
    assert!((volume(&s, "Body1") - RING).abs() < 1.0);
    assert_eq!(s.doc.component_started_by(s.doc.find_feature("R").unwrap().id), Some(component));

    redefine_revolve(&mut s, "R", json!({"axis": "y", "operation": "new_component", "component_name": "Washer"})).unwrap();
    assert_eq!(component_name(&s, component), "Washer");

    redefine_revolve(&mut s, "R", json!({"axis": "y", "operation": "new", "new_component": false})).unwrap();
    assert_eq!(component_of(&s, "Body1"), 0);
    assert_eq!(s.doc.components.len(), before.components.len(), "the emptied component is gone");
    assert!((volume(&s, "Body1") - RING).abs() < 1.0);
    assert_eq!(errors(&s), Vec::<String>::new());
}

#[test]
fn refused_revolve_new_component_calls_leave_nothing_behind() {
    let mut s = ring_sketch();
    for params in [
        json!({"axis": "y", "operation": "join", "new_component": true}),
        json!({"axis": "y", "operation": "new_component", "new_component": false}),
        json!({"axis": "y", "component_name": "Loose"}),
        json!({"axis": "y", "angle": "0 deg", "operation": "new_component"}),
    ] {
        let before = s.doc.to_json();
        assert!(s.execute("solid.revolve", &params).is_err(), "{params}");
        assert_eq!(s.doc.to_json(), before, "{params}");
        assert_eq!(s.active_component, 0, "{params}");
    }
}

#[test]
fn a_revolve_that_joins_becomes_a_new_body_in_a_new_component() {
    let mut s = ring_sketch();
    run(&mut s, "solid.extrude", json!({"distance": 5, "name": "E"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [12, 0], "p1": [18, 3]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "Sketch2", "axis": "y", "operation": "new", "name": "J"}));
    let bodies = s.model.state().bodies.len();
    redefine_revolve(&mut s, "J", json!({"axis": "y", "sketch": "Sketch2", "operation": "new_component", "component_name": "Hub"})).unwrap();
    let component = s.doc.find_component("Hub").unwrap();
    assert_eq!(s.model.state().bodies.len(), bodies);
    assert_eq!(s.doc.component_started_by(s.doc.find_feature("J").unwrap().id), Some(component));
    assert_eq!(errors(&s), Vec::<String>::new());
}

#[test]
fn a_new_component_made_behind_the_history_marker_still_reopens_as_new_component() {
    let mut s = one_profile();
    run(&mut s, "solid.extrude", json!({"distance": 3, "operation": "new", "body_name": "Later"}));
    run(&mut s, "timeline.rollback", json!({"position": 1}));
    let component = run(&mut s, "solid.extrude", json!({"distance": 5, "operation": "new_component", "name": "E"}))["component"].as_u64().unwrap();
    run(&mut s, "timeline.rollback", json!({"position": "end"}));
    let id = s.doc.find_feature("E").unwrap().id;
    assert_eq!(s.doc.component_started_by(id), Some(component));
    redefine(&mut s, "E", json!({"distance": 5, "operation": "new", "new_component": false})).unwrap();
    assert_eq!(s.doc.find_feature("E").unwrap().component, 0);
}

/// A 4 × 4 square on XY and a 3D path straight up from its middle: a sweep of it is 4 × 4 × 20.
fn sweep_setup() -> Session {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Profile"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [4, 4]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    let curve = run(&mut s, "sketch.line3d", json!({"points": [[2, 2, 0], [2, 2, 20]]}))["curves"][0].as_str().unwrap().to_string();
    assert_eq!(curve, PATH_CURVE);
    run(&mut s, "sketch.finish", json!({}));
    s
}

fn sweep_params(extra: Value) -> Value {
    let wire = "Path";
    let mut p = json!({"sketch": "Profile", "path_sketch": wire, "path": [PATH_CURVE], "name": "W"});
    if let (Some(base), Some(more)) = (p.as_object_mut(), extra.as_object()) {
        base.extend(more.clone());
    }
    p
}

/// The id of the one curve of the sweep path.
const PATH_CURVE: &str = "w1";
const SWEPT: f64 = 4.0 * 4.0 * 20.0;
const LOFTED: f64 = 4.0 * 4.0 * 10.0;

fn loft_setup() -> Session {
    let mut s = crate::session();
    for (name, z) in [("Start", 0), ("End", 10)] {
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": z, "name": name}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [4, 4]}));
        run(&mut s, "sketch.finish", json!({}));
    }
    s
}

fn loft_params(extra: Value) -> Value {
    let mut p = json!({"sections": [{"sketch": "Start"}, {"sketch": "End"}], "name": "L"});
    if let (Some(base), Some(more)) = (p.as_object_mut(), extra.as_object()) {
        base.extend(more.clone());
    }
    p
}

fn redefine_with(s: &mut Session, command: &str, feature: &str, params: Value) -> crate::Result<Value> {
    s.execute("timeline.redefine", &json!({"feature": feature, "command": command, "params": params}))
}

/// What a feature that makes one body does with New Component, for Sweep and Loft alike:
/// it follows the component through save, undo and suppress, and the edit moves it between
/// New Body and New Component and back.
fn new_component_round_trip(mut s: Session, command: &str, params: &dyn Fn(Value) -> Value, feature: &str, body: &str, volume_of_body: f64) {
    let before = s.doc.clone();
    let undo = s.undo.len();
    let r = run(&mut s, command, params(json!({"operation": "new_component", "component_name": "Part"})));
    let component = r["component"].as_u64().unwrap();
    assert_eq!(component_name(&s, component), "Part");
    assert_eq!(s.active_component, 0, "the active component stays");
    assert_eq!(s.undo.len(), undo + 1, "one step to undo");
    assert_eq!(s.doc.find_feature(feature).unwrap().component, component);
    assert_eq!(component_of(&s, body), component);
    assert!((volume(&s, body) - volume_of_body).abs() < 1.0, "{}", volume(&s, body));

    let reopened = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(component_of(&reopened, body), component);
    assert_eq!(reopened.doc.component_started_by(reopened.doc.find_feature(feature).unwrap().id), Some(component));

    run(&mut s, "timeline.suppress", json!({"feature": feature}));
    assert_eq!(errors(&s), Vec::<String>::new());
    assert!(s.model.state().body(body).is_none(), "suppressed, the feature makes no body");
    run(&mut s, "edit.undo", json!({}));

    redefine_with(&mut s, command, feature, params(json!({"operation": "new_component", "component_name": "Renamed"}))).unwrap();
    assert_eq!(component_name(&s, component), "Renamed");

    redefine_with(&mut s, command, feature, params(json!({"operation": "new", "new_component": false}))).unwrap();
    assert_eq!(component_of(&s, body), 0);
    assert_eq!(s.doc.components.len(), before.components.len(), "the emptied component is gone");
    assert!((volume(&s, body) - volume_of_body).abs() < 1.0);

    redefine_with(&mut s, command, feature, params(json!({"operation": "new_component", "component_name": "Again"}))).unwrap();
    let again = s.doc.find_component("Again").unwrap();
    assert_eq!(component_of(&s, body), again);
    assert_eq!(errors(&s), Vec::<String>::new());
}

#[test]
fn a_sweep_in_a_new_component_follows_the_component_and_goes_between_the_operations() {
    new_component_round_trip(sweep_setup(), "solid.sweep", &sweep_params, "W", "Body1", SWEPT);
}

#[test]
fn a_loft_in_a_new_component_follows_the_component_and_goes_between_the_operations() {
    new_component_round_trip(loft_setup(), "solid.loft", &loft_params, "L", "Body1", LOFTED);
}

#[test]
fn a_sweep_or_loft_that_joins_or_cuts_refuses_new_component_true() {
    let mut s = loft_setup();
    let err = s.execute("solid.loft", &loft_params(json!({"operation": "join", "new_component": true}))).unwrap_err();
    assert!(err.to_string().contains("new_component"), "{err}");
    assert!(s.doc.features.iter().all(|f| !matches!(f.kind, solidcraft_doc::FeatureKind::Loft { .. })));
    let mut s = sweep_setup();
    let err = s.execute("solid.sweep", &sweep_params(json!({"operation": "cut", "new_component": true}))).unwrap_err();
    assert!(err.to_string().contains("new_component"), "{err}");
}

/// The volume of the body a plain (New Body) `command` makes from `shape`.
fn plain_volume(command: &str, shape: &Value) -> f64 {
    let mut s = crate::session();
    let mut params = shape.clone();
    if let Some(map) = params.as_object_mut() {
        map.insert("body_name".into(), json!("Part"));
    }
    run(&mut s, command, params);
    volume(&s, "Part")
}

fn primitive(shape: Value) -> impl Fn(Value) -> Value {
    move |extra: Value| {
        let mut p = shape.clone();
        if let (Some(base), Some(more)) = (p.as_object_mut(), extra.as_object()) {
            base.extend(more.clone());
        }
        p
    }
}

#[test]
fn each_primitive_in_a_new_component_follows_the_component_and_goes_between_the_operations() {
    use std::f64::consts::PI;
    let cases = [
        ("solid.box", json!({"length": 10, "width": 10, "height": 10}), 1000.0),
        ("solid.cylinder", json!({"radius": 5, "height": 10}), PI * 25.0 * 10.0),
        ("solid.sphere", json!({"radius": 5}), 4.0 / 3.0 * PI * 125.0),
        ("solid.torus", json!({"major": 10, "minor": 2}), 2.0 * PI * PI * 10.0 * 4.0),
        ("solid.cone", json!({"radius": 5, "height": 10}), PI * 25.0 * 10.0 / 3.0),
        ("solid.coil", json!({"diameter": 40, "revolutions": 2, "pitch": 8, "section_size": 4}), f64::NAN),
        // The coil's and the wedge's volumes are read from a plain one made the same way.
        ("solid.wedge", json!({"length": 10, "width": 10, "height": 10, "top_x_min": 0, "top_x_max": 10, "top_z_min": 0, "top_z_max": 5}), f64::NAN),
    ];
    for (command, shape, volume) in cases {
        let volume = if volume.is_nan() { plain_volume(command, &shape) } else { volume };
        let mut shape = shape;
        if let Some(map) = shape.as_object_mut() {
            map.insert("name".into(), json!("P"));
            map.insert("body_name".into(), json!("Part"));
        }
        let params = primitive(shape);
        new_component_round_trip(crate::session(), command, &params, "P", "Part", volume);
    }
}

#[test]
fn a_primitive_that_joins_refuses_new_component_true() {
    let mut s = crate::session();
    let err = s.execute("solid.box", &json!({"length": 1, "width": 1, "height": 1, "operation": "join", "new_component": true})).unwrap_err();
    assert!(err.to_string().contains("new_component"), "{err}");
    assert!(s.doc.features.is_empty());
}

#[test]
fn a_pipe_in_a_new_component_follows_the_component_and_goes_between_the_operations() {
    let pipe = |extra: Value| {
        let mut p = json!({"path_sketch": "Path", "path": [PATH_CURVE], "diameter": 4, "name": "P"});
        if let (Some(base), Some(more)) = (p.as_object_mut(), extra.as_object()) {
            base.extend(more.clone());
        }
        p
    };
    new_component_round_trip(sweep_setup(), "solid.pipe", &pipe, "P", "Body1", std::f64::consts::PI * 4.0 * 20.0);
}

/// A surface 20 by 10 that Thicken makes 2 thick.
fn sheet_setup() -> Session {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0]], "ids": ["l1"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "S", "curves": ["l1"], "distance": 10, "body_name": "Sheet"}));
    s
}

fn thicken_params(extra: Value) -> Value {
    let mut p = json!({"bodies": ["Sheet"], "thickness": 2, "name": "T", "body_name": "Slab"});
    if let (Some(base), Some(more)) = (p.as_object_mut(), extra.as_object()) {
        base.extend(more.clone());
    }
    p
}

#[test]
fn a_thicken_in_a_new_component_follows_the_component_and_goes_between_the_operations() {
    new_component_round_trip(sheet_setup(), "surface.thicken", &thicken_params, "T", "Slab", 20.0 * 10.0 * 2.0);
}

/// Two boxes 20 mm across that overlap by 10 mm: their lens is 10 by 20 by 20.
fn lens_setup() -> Session {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "A"}));
    run(&mut s, "solid.box", json!({"corner": [10, 0, 0], "length": 20, "width": 20, "height": 20, "body_name": "B"}));
    s
}

fn fill_params(extra: Value) -> Value {
    let mut p = json!({"tools": ["A", "B"], "cells": [[15, 10, 10]], "name": "F", "body_name": "Lens"});
    if let (Some(base), Some(more)) = (p.as_object_mut(), extra.as_object()) {
        base.extend(more.clone());
    }
    p
}

#[test]
fn a_boundary_fill_in_a_new_component_follows_the_component_and_goes_between_the_operations() {
    new_component_round_trip(lens_setup(), "solid.boundary_fill", &fill_params, "F", "Lens", 10.0 * 20.0 * 20.0);
}

#[test]
fn a_pipe_thicken_or_fill_that_joins_refuses_new_component_true() {
    let mut s = lens_setup();
    let err = s.execute("solid.boundary_fill", &fill_params(json!({"operation": "join", "new_component": true}))).unwrap_err();
    assert!(err.to_string().contains("new_component"), "{err}");
    assert!(s.doc.features.iter().all(|f| !matches!(f.kind, solidcraft_doc::FeatureKind::BoundaryFill { .. })));
    let mut s = sheet_setup();
    let err = s.execute("surface.thicken", &thicken_params(json!({"operation": "cut", "new_component": true}))).unwrap_err();
    assert!(err.to_string().contains("new_component"), "{err}");
}

fn finish_form(s: &mut Session, params: Value) -> Value {
    run(s, "form.prototype.create", json!({"size": 10, "segments": [1, 1, 1]}));
    run(s, "form.prototype.commit", params)
}

#[test]
fn finish_form_can_start_a_new_component_and_an_edit_can_leave_and_return() {
    let mut s = crate::session();
    let made = finish_form(&mut s, json!({"tolerance": 0.05, "operation": "new_component", "component_name": "Grip", "name": "F"}));
    let component = made["component"].as_u64().unwrap();
    assert_eq!(component_name(&s, component), "Grip");
    assert_eq!(s.active_component, 0, "the active component stays");
    assert_eq!(s.doc.find_feature("F").unwrap().component, component);
    let feature = s.doc.find_feature("F").unwrap().id;
    assert_eq!(s.doc.component_started_by(feature), Some(component));
    let body = s.model.state().bodies[0].name.clone();
    assert_eq!(component_of(&s, &body), component);

    let reopened = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(reopened.doc.component_started_by(feature), Some(component));

    // Saying nothing about the component keeps it.
    run(&mut s, "form.edit", json!({"feature": feature}));
    run(&mut s, "form.prototype.commit", json!({}));
    assert_eq!(s.doc.component_started_by(feature), Some(component));

    run(&mut s, "form.edit", json!({"feature": feature}));
    run(&mut s, "form.prototype.commit", json!({"new_component": false}));
    assert_eq!(s.doc.feature(feature).unwrap().component, 0);
    assert!(s.doc.components.iter().all(|c| c.id != component));

    run(&mut s, "form.edit", json!({"feature": feature}));
    run(&mut s, "form.prototype.finish_options", json!({"operation": "new_component"}));
    run(&mut s, "form.prototype.commit", json!({}));
    assert!(s.doc.component_started_by(feature).is_some(), "the staged choice applies");
    assert!(errors(&s).is_empty(), "{:?}", errors(&s));
}

#[test]
fn a_refused_new_component_finish_keeps_the_form_open_and_the_design_unchanged() {
    let mut s = crate::session();
    run(&mut s, "form.prototype.create", json!({"size": 10, "segments": [1, 1, 1]}));
    let before = s.doc.clone();
    for params in [json!({"operation": "join", "new_component": true}), json!({"component_name": "X"})] {
        assert!(s.execute("form.prototype.commit", &params).is_err(), "{params}");
        assert_eq!(s.doc.components.len(), before.components.len());
        assert_eq!(s.doc.features.len(), before.features.len());
        assert!(s.forms_prototype.is_some());
    }
}

#[test]
fn editing_a_new_component_form_to_join_joins_in_the_parent() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "body_name": "Base"}));
    let made = finish_form(&mut s, json!({"tolerance": 0.05, "new_component": true, "name": "F"}));
    let component = made["component"].as_u64().unwrap();
    let feature = s.doc.find_feature("F").unwrap().id;
    run(&mut s, "form.edit", json!({"feature": feature}));
    run(&mut s, "form.prototype.commit", json!({"operation": "join", "new_component": false, "targets": ["Base"]}));
    assert_eq!(s.doc.feature(feature).unwrap().component, 0);
    assert!(s.doc.components.iter().all(|c| c.id != component));
    assert!(errors(&s).is_empty(), "{:?}", errors(&s));
}

/// Extrude Cut (#9507) is Extrude with its operation set to Cut: the hole, the body and the feature
/// are the ones `solid.extrude` makes with `operation: "cut"`, also on a body in a moved component,
/// and the feature is edited as an Extrude. The block is 40 x 30 x 10 mm and the hole 20 x 10.
#[test]
fn extrude_cut_is_extrude_with_its_operation_set_to_cut() {
    let made = |command: &str, params: Value| {
        let mut s = one_profile();
        run(&mut s, "solid.box", json!({"corner": [-10, -10, 0], "length": 40, "width": 30, "height": 10, "body_name": "Block"}));
        run(&mut s, "solid.move", json!({"bodies": ["Block"], "translate": [0, 0, -4]}));
        run(&mut s, command, params);
        assert_eq!(errors(&s), Vec::<String>::new(), "{command}");
        s
    };
    let cut = made("solid.extrude_cut", json!({"distance": 3, "targets": ["Block"]}));
    let extrude = made("solid.extrude", json!({"distance": 3, "targets": ["Block"], "operation": "cut"}));
    assert!(close(volume(&cut, "Block"), 40.0 * 30.0 * 10.0 - 20.0 * 10.0 * 3.0), "{}", volume(&cut, "Block"));
    assert!(close(volume(&cut, "Block"), volume(&extrude, "Block")));
    let last = |s: &Session| serde_json::to_value(&s.doc.features.last().unwrap().kind).unwrap();
    assert_eq!(last(&cut), last(&extrude));
}

/// An operation given to Extrude Cut must be `cut`. Another one is refused and changes nothing, so
/// a script that asked for a join never gets a hole.
#[test]
fn extrude_cut_refuses_another_operation_and_leaves_the_design_alone() {
    let mut s = one_profile();
    run(&mut s, "solid.box", json!({"corner": [-10, -10, 0], "length": 40, "width": 30, "height": 10, "body_name": "Block"}));
    let before = s.doc.clone();
    for operation in ["join", "new", "intersect"] {
        let refused = s.execute("solid.extrude_cut", &json!({"distance": 3, "operation": operation})).unwrap_err().to_string();
        assert!(refused.contains("always cut") && refused.contains("solid.extrude"), "{operation}: {refused}");
        assert_eq!(s.doc, before, "{operation}");
    }
    run(&mut s, "solid.extrude_cut", json!({"distance": 3, "operation": "Cut"}));
    assert!(close(volume(&s, "Block"), 40.0 * 30.0 * 10.0 - 20.0 * 10.0 * 3.0));
}

/// Refused for its operation, an Extrude Cut has begun no edit: the sketch that is being drawn stays
/// open, and can be cut with afterwards.
#[test]
fn an_extrude_cut_refused_for_its_operation_leaves_the_sketch_open() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Block"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5, 5], "p1": [25, 15]}));
    let open = s.active_sketch;
    assert!(open.is_some());
    assert!(s.execute("solid.extrude_cut", &json!({"distance": 3, "operation": "join"})).is_err());
    assert_eq!(s.active_sketch, open);
    run(&mut s, "solid.extrude_cut", json!({"distance": 3}));
    assert!(close(volume(&s, "Block"), 40.0 * 30.0 * 10.0 - 20.0 * 10.0 * 3.0), "{}", volume(&s, "Block"));
}

/// Redefined by Extrude Cut's name, an Extrude keeps what it keeps by its own: a symmetric distance
/// stored as the distance on each side (as older designs have it) stays that. 2 mm on each side of
/// z = 5 leave a slot 4 mm high.
#[test]
fn an_extrude_redefined_as_an_extrude_cut_keeps_its_distance_per_side() {
    let redefined = |command: &str| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Block"}));
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 5], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5, 5], "p1": [25, 15]}));
        run(&mut s, "sketch.finish", json!({}));
        let cut = json!({"distance": 1, "direction": "symmetric", "convention": "legacy_per_side", "operation": "cut", "name": "Slot"});
        run(&mut s, "solid.extrude", cut);
        let params = json!({"distance": 2, "direction": "symmetric", "operation": "cut"});
        run(&mut s, "timeline.redefine", json!({"feature": "Slot", "command": command, "params": params}));
        assert_eq!(errors(&s), Vec::<String>::new(), "{command}");
        volume(&s, "Block")
    };
    for command in ["solid.extrude", "solid.extrude_cut"] {
        let left = redefined(command);
        assert!(close(left, 40.0 * 30.0 * 10.0 - 20.0 * 10.0 * 4.0), "{command}: {left}");
    }
}
