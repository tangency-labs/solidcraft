//! Placement-cache changes must retain physical picking, pending positions and named joints.
use crate::Session;
use cad_geom::det::DetMath;
use cad_values::Vec3;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;
use std::sync::Arc;

fn run(session: &mut Session, command: &str, params: Value) -> Value {
    session.execute(command, &params).unwrap_or_else(|error| panic!("{command}: {error}"))
}

#[test]
fn geometry_independent_moves_do_not_evaluate_the_timeline() {
    let mut session = Session::default();
    let created = run(&mut session, "component.create", json!({"name":"Part","grounded":false}));
    let occurrence = created["occurrence"].as_u64().unwrap();
    run(&mut session, "solid.box", json!({"length":2,"width":3,"height":4,"body_name":"Block"}));
    let definitions = session.model.state();
    let before = session.evaluations;
    run(&mut session, "occurrence.move", json!({"occurrence":occurrence,"translate":[10,0,0],"capture":true}));
    assert_eq!(session.evaluations - before, 0, "a placement-independent model must not enter timeline evaluation");
    let world = session.world_state().unwrap();
    let block = world.bodies.iter().find(|b| b.source_name.as_deref() == Some("Block")).unwrap();
    assert!(block.mesh().bounds().min.dist(Vec3::new(10., 0., 0.)) < 1e-9);
    assert!(Arc::ptr_eq(&definitions, &session.model.state()));
    assert_fresh_world(&session);
    for command in ["edit.undo", "edit.redo"] {
        let before = session.evaluations;
        run(&mut session, command, json!({}));
        assert_eq!(session.evaluations, before, "{command} must share the placement reuse decision");
        assert!(Arc::ptr_eq(&definitions, &session.model.state()));
        assert_fresh_world(&session);
    }
    let mut scratch = session.scratch();
    run(&mut scratch, "occurrence.move", json!({"occurrence":occurrence,"translate":[5,0,0],"capture":true}));
    assert_eq!(scratch.evaluations, 0);
    assert!(Arc::ptr_eq(&definitions, &scratch.model.state()));
    assert_fresh_world(&scratch);
    assert!(session.world_state().unwrap().bodies[0].mesh().bounds().min.dist(Vec3::new(10., 0., 0.)) < 1e-9);
}

fn assert_fresh_world(session: &Session) {
    let mut fresh = crate::doc::Model::new();
    fresh.no_cache = true;
    fresh.evaluate(&session.doc);
    assert!(fresh.results.iter().all(|r| r.error.is_none()));
    let expected = crate::doc::world_state(&session.doc, &fresh.state()).unwrap();
    let actual = session.world_state().unwrap();
    assert_eq!(actual.bodies.len(), expected.bodies.len());
    for (a, b) in actual.bodies.iter().zip(&expected.bodies) {
        assert_eq!(a.name, b.name);
        assert_eq!(a.component, b.component);
        let (a, b) = (a.mesh(), b.mesh());
        assert_eq!(a.triangles, b.triangles);
        assert_eq!(a.tri_face, b.tri_face);
        assert_eq!(a.edge_faces, b.edge_faces);
        assert_eq!(a.positions.len(), b.positions.len());
        assert_eq!(a.normals.len(), b.normals.len());
        for (a, b) in a.positions.iter().zip(&b.positions) {
            assert!(a.dist(*b) < 1e-8);
        }
        for (a, b) in a.normals.iter().zip(&b.normals) {
            assert!(a.dist(*b) < 1e-8);
        }
    }
}

#[test]
fn geometry_independent_joint_drive_and_reach_keep_the_evaluated_model() {
    let mut session = Session::default();
    let created = run(&mut session, "component.create", json!({"name":"Rotor","grounded":false}));
    let occurrence = created["occurrence"].as_u64().unwrap();
    run(&mut session, "solid.box", json!({"length":2,"width":3,"height":4,"body_name":"Block"}));
    run(&mut session, "joint.as_built", json!({"type":"revolute","name":"Turn","a":0,"b":"Rotor","at":{"occurrence":0,"point":[0,0,0],"z":[0,0,1]}}));
    let definitions = session.model.state();
    for angle in [30_f64, -45., 90.] {
        let before = session.evaluations;
        let answer = run(&mut session, "joint.drive", json!({"joint":"Turn","value":angle,"quiet":true}));
        assert_eq!(answer["errors"], json!([]));
        assert_eq!(answer["conflicts"], json!([]));
        assert_eq!(session.evaluations, before);
        assert!(Arc::ptr_eq(&definitions, &session.model.state()));
        let m = crate::doc::joints::occurrence_world(&session.doc, occurrence);
        let expected = Vec3::new(2. * angle.to_radians().det_cos(), 2. * angle.to_radians().det_sin(), 0.);
        assert!(crate::doc::apply_point(&m, Vec3::new(2., 0., 0.)).dist(expected) < 1e-8);
        assert_fresh_world(&session);
    }
    let at = crate::doc::apply_point(&crate::doc::joints::occurrence_world(&session.doc, occurrence), Vec3::new(2., 0., 0.));
    let before = session.evaluations;
    let answer =
        run(&mut session, "joint.reach", json!({"occurrence":occurrence,"at":[at.x,at.y,at.z],"point":[2.,0.,0.],"quiet":true,"continuous":true}));
    assert_eq!(answer["reached"], true, "{answer}");
    assert_eq!(session.evaluations, before);
    assert!(Arc::ptr_eq(&definitions, &session.model.state()));
    assert_fresh_world(&session);
    for command in ["edit.undo", "edit.redo"] {
        let before = session.evaluations;
        run(&mut session, command, json!({}));
        assert_eq!(session.evaluations, before);
        assert_fresh_world(&session);
    }
}

#[test]
fn geometry_independent_fixed_sketch_extrusions_reuse_only_their_geometry() {
    let mut session = Session::default();
    let created = run(&mut session, "component.create", json!({"name":"Part","grounded":false}));
    let occurrence = created["occurrence"].as_u64().unwrap();
    run(&mut session, "sketch.create", json!({"plane":"XY"}));
    run(&mut session, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[2,3]}));
    run(&mut session, "sketch.finish", json!({}));
    run(&mut session, "solid.extrude", json!({"distance":4,"operation":"new"}));
    let definitions = session.model.state();
    let before = session.evaluations;
    run(&mut session, "occurrence.move", json!({"occurrence":occurrence,"translate":[10,0,0],"capture":true}));
    assert_eq!(session.evaluations, before);
    assert!(Arc::ptr_eq(&definitions, &session.model.state()));
    assert_fresh_world(&session);
    // An edit made directly before the move is not the model's evaluated input, even though
    // the command itself changes only placement. The proof must name the evaluated document.
    let sketch = session.doc.features.iter().find(|f| matches!(f.kind, crate::doc::FeatureKind::Sketch { .. })).unwrap().id;
    session.doc_mut().sketch_mut(sketch).unwrap().points[1].pos.x += 1.;
    let before = session.evaluations;
    run(&mut session, "occurrence.move", json!({"occurrence":occurrence,"translate":[1,0,0],"capture":true}));
    assert!(session.evaluations > before);
    assert_fresh_world(&session);
}

#[test]
fn placement_dependent_cross_component_cuts_still_evaluate_and_undo() {
    use crate::doc::{Document, FeatureKind, Model, Operation, point_expr};
    let mut document = Document::new("cross-component placement dependency");
    let plate = document.add_component(Some("Plate"), 0).unwrap();
    let tools = document.add_component(Some("Tools"), 0).unwrap();
    for occurrence in &mut document.occurrences {
        occurrence.grounded = occurrence.component == tools;
    }
    let feature = document
        .add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::ZERO),
                length: "10".into(),
                width: "10".into(),
                height: "4".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            None,
        )
        .unwrap();
    document.feature_mut(feature).unwrap().component = plate;
    let mut model = Model::new();
    model.evaluate(&document);
    let plate_body = model.state().bodies[0].name.clone();
    let feature = document
        .add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::new(4., 4., -1.)),
                length: "2".into(),
                width: "2".into(),
                height: "6".into(),
                operation: Operation::Cut,
                centred: false,
                turn: None,
            },
            None,
        )
        .unwrap();
    let feature = document.feature_mut(feature).unwrap();
    feature.component = tools;
    feature.participants = vec![plate_body.clone()];
    let mut session = Session::new(document);
    run(&mut session, "joint.as_built", json!({"type":"slider","name":"Slide","a":0,"b":"Plate","at":{"occurrence":0,"point":[0,0,0],"z":[1,0,0]}}));
    assert!((session.model.state().body(&plate_body).unwrap().measure().unwrap().volume - 384.).abs() < 1e-7);
    for (command, params, volume) in
        [("joint.drive", json!({"joint":"Slide","value":5,"quiet":true}), 392.), ("edit.undo", json!({}), 384.), ("edit.redo", json!({}), 392.)]
    {
        let before = session.evaluations;
        run(&mut session, command, params);
        assert!(session.evaluations > before, "{command} must update the cut");
        assert!((session.model.state().body(&plate_body).unwrap().measure().unwrap().volume - volume).abs() < 1e-7);
        assert_fresh_world(&session);
    }
}

#[test]
fn world_placement_cache_preserves_pending_picks_materials_scratch_and_named_joint_frames() {
    let mut session = Session::default();
    let created = run(&mut session, "component.create", json!({"name":"Part"}));
    let component = created["component"].as_u64().unwrap();
    let first = created["occurrence"].as_u64().unwrap();
    run(&mut session, "solid.box", json!({"length":2,"width":3,"height":4,"body_name":"Block","operation":"new"}));
    run(&mut session, "material.assign", json!({"bodies":["Block"],"material":"Brass"}));
    let second = run(&mut session, "occurrence.copy", json!({"occurrence":first}))["occurrence"].as_u64().unwrap();
    run(&mut session, "occurrence.move", json!({"occurrence":second,"translate":[10,20,0],"axis":[0,0,1],"angle":"90 deg","capture":false}));
    let pending = session.pending_moves.clone();
    let path = vec![second];
    let placement = session.occurrence_placement(&path).unwrap();
    let name = placement.bodies[0].world.clone();
    let world = session.world_state().unwrap();
    assert!(Arc::ptr_eq(&world, &session.world_state().unwrap()));
    let source_state = session.model.state();
    let source = source_state.body("Block").unwrap();
    let placed = world.body(&name).unwrap();
    assert_eq!(placed.source_name.as_deref(), Some("Block"));
    assert_eq!(placed.component, component);
    let bounds = placed.mesh().bounds();
    assert!(bounds.min.dist(Vec3::new(7., 20., 0.)) < 1e-9);
    assert!(bounds.max.dist(Vec3::new(10., 22., 4.)) < 1e-9);
    assert_eq!(session.doc.model_body_look(placed), session.doc.model_body_look(source));
    let source_names = crate::doc::naming::face_names(source);
    assert_eq!(source_names, crate::doc::naming::face_names(placed));
    let pick = Vec3::new(8.5, 21., 4.);
    let top = placed.body.faces(0.001).unwrap().into_iter().find(|face| face.plane_normal.is_some_and(|n| n.z > 0.99)).unwrap().index;
    run(&mut session, "select.set", json!({"items":[{"type":"face","body":name,"index":top,"point":[pick.x,pick.y,pick.z]}]}));
    assert!(matches!(&session.selection[0], crate::Sel::Face { body, index, .. } if body == &name && *index == top));
    assert!(Arc::ptr_eq(&world, &session.world_state().unwrap()), "selection changes must not discard prepared placements");
    let scratch = session.scratch();
    assert_eq!(scratch.pending_moves, pending);
    let scratch_world = scratch.world_state().unwrap();
    assert!(Arc::ptr_eq(&world, &scratch_world));
    let scratch_body = scratch_world.body(&name).unwrap();
    assert!(scratch_body.mesh().bounds().min.dist(bounds.min) < 1e-9);
    assert_eq!(crate::doc::naming::face_names(scratch_body), source_names);
    run(&mut session, "component.capture_position", json!({}));
    run(&mut session, "joint.origin", json!({"name":"Top joint","occurrence":second,"face":[pick.x,pick.y,pick.z]}));
    let joint = session.doc.assembly.origins[0].origin.clone();
    let local_frame = crate::doc::joints::resolve_origin(&session.doc, &session.model.state(), &joint).unwrap();
    let before_joint = crate::doc::mat_mul(&crate::doc::joints::occurrence_world(&session.doc, second), &local_frame);
    assert!(crate::doc::apply_point(&before_joint, Vec3::ZERO).dist(pick) < 1e-9);
    run(&mut session, "occurrence.move", json!({"occurrence":second,"translate":[5,0,0],"capture":true}));
    let moved = session.world_state().unwrap();
    assert!(!Arc::ptr_eq(&world, &moved), "a changed transform must invalidate placed meshes");
    assert!(moved.body(&name).unwrap().mesh().bounds().min.dist(bounds.min + Vec3::new(5., 0., 0.)) < 1e-9);
    assert!(world.body(&name).unwrap().mesh().bounds().min.dist(bounds.min) < 1e-9, "prior snapshots must remain immutable");
    assert_eq!(crate::doc::naming::face_names(moved.body(&name).unwrap()), source_names);
    let local_frame = crate::doc::joints::resolve_origin(&session.doc, &session.model.state(), &joint).unwrap();
    let after_joint = crate::doc::mat_mul(&crate::doc::joints::occurrence_world(&session.doc, second), &local_frame);
    assert!(crate::doc::apply_point(&after_joint, Vec3::ZERO).dist(pick + Vec3::new(5., 0., 0.)) < 1e-9);
    let reopened = Session::new(crate::doc::Document::from_json(&session.doc.to_json()).unwrap());
    assert!(reopened.world_state().unwrap().body(&name).unwrap().mesh().bounds().min.dist(bounds.min + Vec3::new(5., 0., 0.)) < 1e-9);
    assert_eq!(reopened.model.results.iter().filter(|r| r.error.is_some()).count(), 0);
}

#[test]
fn selection_visibility_section_and_view_revisions_reuse_world_geometry() {
    let mut session = Session::default();
    run(&mut session, "component.create", json!({"name":"Part"}));
    run(&mut session, "solid.box", json!({"length":2,"width":3,"height":4,"body_name":"Block","operation":"new"}));
    let world = session.world_state().unwrap();
    let revision = session.revision;
    run(&mut session, "select.set", json!({"items":[{"type":"body","name":"Block"}]}));
    assert!(session.revision > revision);
    assert!(Arc::ptr_eq(&world, &session.world_state().unwrap()));
    run(&mut session, "select.clear", json!({}));
    assert!(Arc::ptr_eq(&world, &session.world_state().unwrap()));
    run(&mut session, "browser.visibility", json!({"items":["Block"],"visible":false}));
    assert!(!session.body_visible("Block"));
    assert!(Arc::ptr_eq(&world, &session.world_state().unwrap()));
    run(&mut session, "inspect.section", json!({"plane":{"origin":[0,0,2],"normal":[0,0,1]}}));
    assert!(!session.section.is_empty());
    assert!(Arc::ptr_eq(&world, &session.world_state().unwrap()));
    session.invalidate_view(session.revision + 10);
    assert!(Arc::ptr_eq(&world, &session.world_state().unwrap()));
    assert!(Arc::ptr_eq(&world, &session.scratch().world_state().unwrap()));
}

#[test]
fn world_cache_requires_exact_design_model_pending_and_author_context() {
    let mut session = Session::default();
    let created = run(&mut session, "component.create", json!({"name":"Part"}));
    let component = created["component"].as_u64().unwrap();
    let first = created["occurrence"].as_u64().unwrap();
    run(&mut session, "solid.box", json!({"length":2,"width":3,"height":4,"body_name":"Block","operation":"new"}));
    let sketch = run(&mut session, "sketch.create", json!({"plane":"XY"}))["sketch"].as_u64().unwrap();
    run(&mut session, "sketch.finish", json!({}));
    let second = run(&mut session, "occurrence.copy", json!({"occurrence":first}))["occurrence"].as_u64().unwrap();
    let initial = session.world_state().unwrap();
    run(&mut session, "occurrence.move", json!({"occurrence":second,"translate":[10,20,0],"capture":false}));
    let pending = session.world_state().unwrap();
    assert!(!Arc::ptr_eq(&initial, &pending));
    let name = session.occurrence_placement(&[second]).unwrap().bodies[0].world.clone();
    assert!(pending.body(&name).unwrap().mesh().bounds().min.dist(Vec3::new(10., 20., 0.)) < 1e-9);
    // A joint drag's frame (#6325) places its occurrences over the pending move, for the design it
    // was worked out for only, and leaves the design and the pending move alone.
    let mut moved = crate::doc::IDENTITY;
    moved[3] = [0., 0., 30., 1.];
    session.drag_preview = Some(crate::DragPreview { design: session.doc.clone(), moves: [(second, moved)].into() });
    let dragged = session.world_state().unwrap();
    assert!(!Arc::ptr_eq(&pending, &dragged));
    assert!(dragged.body(&name).unwrap().mesh().bounds().min.dist(Vec3::new(0., 0., 30.)) < 1e-9);
    assert!(Arc::ptr_eq(&dragged, &session.world_state().unwrap()), "a frame shown twice is placed once");
    let design = session.doc.clone();
    session.drag_preview = Some(crate::DragPreview { design: Arc::new((*design).clone()), moves: [(second, moved)].into() });
    let other = session.world_state().unwrap();
    assert!(other.body(&name).unwrap().mesh().bounds().min.dist(Vec3::new(10., 20., 0.)) < 1e-9, "a frame for another design is left out");
    session.drag_preview = None;
    assert!(session.world_state().unwrap().body(&name).unwrap().mesh().bounds().min.dist(Vec3::new(10., 20., 0.)) < 1e-9);
    run(&mut session, "component.activate", json!({"component":component,"occurrence":second,"path":[second]}));
    let authored = session.world_state().unwrap();
    assert!(!Arc::ptr_eq(&pending, &authored));
    assert!(authored.sketch(sketch).unwrap().plane.origin.dist(Vec3::new(10., 20., 0.)) < 1e-9);
    let mut scratch = session.scratch();
    assert!(Arc::ptr_eq(&authored, &scratch.world_state().unwrap()));
    scratch.active_occurrence_path = Some(vec![first]);
    let scratch_world = scratch.world_state().unwrap();
    assert!(!Arc::ptr_eq(&authored, &scratch_world));
    assert!(scratch_world.sketch(sketch).unwrap().plane.origin.dist(Vec3::ZERO) < 1e-9);
    assert!(Arc::ptr_eq(&authored, &session.world_state().unwrap()), "scratch context must not replace the source cache");
    // Evaluation and placement never read appearances: an appearance edit, its undo and its redo
    // keep the evaluated model and the placed world (the cache follows the new document).
    let model = session.model.state();
    run(&mut session, "appearance.assign", json!({"bodies":["Block"],"color":"#ff0000"}));
    let painted = session.world_state().unwrap();
    assert!(Arc::ptr_eq(&authored, &painted), "an appearance edit keeps the placed world");
    assert!(Arc::ptr_eq(&model, &session.model.state()), "and the evaluated model");
    assert_ne!(session.doc.model_body_look(painted.body("Block").unwrap()), None);
    run(&mut session, "edit.undo", json!({}));
    let undone = session.world_state().unwrap();
    assert!(Arc::ptr_eq(&painted, &undone), "undoing it too");
    assert_eq!(session.doc.model_body_look(undone.body("Block").unwrap()), None);
    run(&mut session, "edit.redo", json!({}));
    let redone = session.world_state().unwrap();
    assert!(Arc::ptr_eq(&undone, &redone), "and redoing it");
    assert!(session.doc.model_body_look(redone.body("Block").unwrap()).is_some());
    let before_edit = session.world_state().unwrap();
    run(&mut session, "solid.box", json!({"length":5,"width":6,"height":7,"body_name":"Other","operation":"new"}));
    let edited = session.world_state().unwrap();
    assert!(!Arc::ptr_eq(&before_edit, &edited));
    assert!(edited.body("Other").is_some());
    session.doc = Arc::new(crate::doc::Document::from_json(&session.doc.to_json()).unwrap());
    let replaced = session.world_state().unwrap();
    assert!(!Arc::ptr_eq(&edited, &replaced), "equal contents in a different document cannot share the cache key");
    session.model = crate::doc::Model::default();
    session.model.evaluate(&session.doc);
    assert!(
        !Arc::ptr_eq(&replaced, &session.world_state().unwrap()),
        "a new evaluated model must invalidate even when the document Arc is unchanged"
    );
}

/// A drawing places nothing, so the bodies placed for a design stand for it with its drawings edited
/// (#32755): through two edits before a command ends, and when the command is taken back, none is placed
/// again. What keeps them lets go of the edited design before it changes, so the next edit of the design
/// is made in place (#7502), and its bodies are then placed where it puts them.
#[test]
fn an_edited_drawing_keeps_the_placed_bodies_and_the_next_edit_in_place() {
    use crate::tests::{WORLDS_PLACED, doc_copies};
    let mut session = Session::default();
    let part = run(&mut session, "component.create", json!({"name":"Part","grounded":false}))["occurrence"].as_u64().unwrap();
    run(&mut session, "solid.box", json!({"length":2,"width":3,"height":4,"body_name":"Block"}));
    run(&mut session, "component.activate", json!({"component":"root"}));
    run(&mut session, "occurrence.move", json!({"occurrence":part,"translate":[10,0,0],"capture":true}));
    run(&mut session, "drawing.create", json!({}));
    let rename = |session: &mut Session, name: &str| {
        let renamed = session.edit_drawing("test", |drawing| {
            drawing.name = name.into();
            Ok(())
        });
        renamed.unwrap();
    };
    let (before, world) = (session.doc.clone(), session.world_state().unwrap());
    WORLDS_PLACED.take();
    for name in ["First", "Second"] {
        rename(&mut session, name);
        assert!(Arc::ptr_eq(&world, &session.world_state().unwrap()), "{name}: the bodies were placed again");
    }
    session.doc = before;
    assert!(Arc::ptr_eq(&world, &session.world_state().unwrap()), "taken back: the bodies were placed again");
    assert_eq!(WORLDS_PLACED.take(), 0);

    rename(&mut session, "Third");
    doc_copies::take();
    let at = Arc::as_ptr(&session.doc);
    let moved = session.doc_mut().occurrences.iter_mut().find(|occurrence| occurrence.id == part).unwrap();
    moved.transform[3][0] = 25.0;
    assert_eq!((doc_copies::take(), Arc::as_ptr(&session.doc)), (0, at), "the next edit of the design is made in place");
    let block = session.world_state().unwrap().bodies.iter().find(|b| b.source_name.as_deref() == Some("Block")).unwrap().clone();
    let corner = block.mesh().bounds().min;
    let off = [corner.x - 25.0, corner.y, corner.z];
    assert!(off.iter().all(|d| d.abs() < 1e-9), "{corner:?}");
    assert_fresh_world(&session);
    assert_eq!(WORLDS_PLACED.take(), 1);
}

#[test]
fn adopted_scratch_keeps_its_warm_geometry_and_history_stages_invalidate_it() {
    let mut session = Session::default();
    run(&mut session, "component.create", json!({"name":"Part"}));
    run(&mut session, "solid.box", json!({"length":2,"width":3,"height":4,"body_name":"Block","operation":"new"}));
    let source = session.world_state().unwrap();
    let source_json = session.doc.to_json();
    let mut scratch = session.scratch();
    run(&mut scratch, "solid.box", json!({"length":5,"width":6,"height":7,"body_name":"Draft","operation":"new"}));
    let warmed = scratch.world_state().unwrap();
    assert!(!Arc::ptr_eq(&source, &warmed));
    assert_eq!(session.doc.to_json(), source_json);
    assert!(Arc::ptr_eq(&source, &session.world_state().unwrap()));
    assert!(source.body("Draft").is_none());
    let feature = warmed.body("Draft").unwrap().feature;
    session.accept_computed(scratch).unwrap();
    assert!(Arc::ptr_eq(&warmed, &session.world_state().unwrap()), "adoption/view revision must retain the worker's prepared geometry");
    session.invalidate_view(session.revision + 20);
    assert!(Arc::ptr_eq(&warmed, &session.world_state().unwrap()));
    run(&mut session, "timeline.rollback", json!({"position":1}));
    let rolled = session.world_state().unwrap();
    assert!(!Arc::ptr_eq(&warmed, &rolled));
    assert!(rolled.body("Block").is_some());
    assert!(rolled.body("Draft").is_none());
    run(&mut session, "timeline.rollback", json!({}));
    let restored = session.world_state().unwrap();
    assert!(!Arc::ptr_eq(&rolled, &restored));
    assert!(restored.body("Draft").is_some());
    run(&mut session, "timeline.suppress", json!({"feature":feature,"suppressed":true}));
    let suppressed = session.world_state().unwrap();
    assert!(!Arc::ptr_eq(&restored, &suppressed));
    assert!(suppressed.body("Draft").is_none());
    run(&mut session, "timeline.suppress", json!({"feature":feature,"suppressed":false}));
    assert!(session.world_state().unwrap().body("Draft").is_some());
}

/// A moved component's bodies keep their placed geometry and display mesh while the design
/// changes elsewhere: each new body used to transform and mesh every body of every moved
/// component again. A body that changes, or a placement that moves, is placed afresh.
#[test]
fn moved_component_bodies_are_not_placed_again_when_something_else_changes() {
    let mut session = Session::default();
    let created = run(&mut session, "component.create", json!({"name":"Wheel","grounded":false}));
    let occurrence = created["occurrence"].as_u64().unwrap();
    run(&mut session, "solid.box", json!({"length":60,"width":60,"height":5,"body_name":"Rim"}));
    run(&mut session, "component.activate", json!({"component":"root"}));
    run(&mut session, "occurrence.move", json!({"occurrence":occurrence,"translate":[100,0,0]}));
    let placed = session.world_state().unwrap();
    let rim = placed.bodies.iter().find(|b| b.source_name.as_deref() == Some("Rim")).unwrap().clone();
    let mesh = rim.mesh();
    assert!(mesh.bounds().min.dist(Vec3::new(100., 0., 0.)) < 1e-6);
    // A body added elsewhere: the rim is the same placed body, already meshed.
    run(&mut session, "solid.box", json!({"length":5,"width":6,"height":7,"body_name":"Frame"}));
    let after = session.world_state().unwrap();
    let again = after.body(&rim.name).unwrap();
    assert!(Arc::ptr_eq(&mesh, &again.mesh()), "an unchanged placed body keeps its mesh");
    assert!(again.body.same(&rim.body));
    // The placement moves: new world coordinates, reusing the definition's triangulation.
    run(&mut session, "occurrence.move", json!({"occurrence":occurrence,"translate":[0,50,0]}));
    let moved = session.world_state().unwrap();
    let moved_rim = moved.bodies.iter().find(|b| b.source_name.as_deref() == Some("Rim")).unwrap();
    assert!(!Arc::ptr_eq(&mesh, &moved_rim.mesh()));
    assert!(moved_rim.mesh().bounds().min.dist(Vec3::new(100., 50., 0.)) < 1e-6);
    // The body itself changes: placed again too, and the old snapshot is untouched.
    run(&mut session, "body.rename", json!({"body":"Frame","name":"Frame tube"}));
    let source = session.model.state().body("Rim").unwrap().clone();
    let world = session.world_state().unwrap();
    let kept = world.bodies.iter().find(|b| b.source_name.as_deref() == Some("Rim")).unwrap();
    assert!(Arc::ptr_eq(&moved_rim.mesh(), &kept.mesh()));
    assert_eq!(kept.source_transform, moved_rim.source_transform);
    assert!(source.mesh().bounds().min.dist(Vec3::ZERO) < 1e-6);
    assert!(mesh.bounds().min.dist(Vec3::new(100., 0., 0.)) < 1e-6);
}

/// Driving an unchanged definition must map its warm reference triangles, not re-tessellate
/// the placed B-rep on the first mesh read of every new pose (viewport bounds does that read).
#[test]
fn joint_drive_reuses_reference_tessellation_across_rigid_poses() {
    let mut session = Session::default();
    run(&mut session, "solid.cylinder", json!({"radius":3,"height":8,"base":[4,0,0],"body_name":"Crank"}));
    run(&mut session, "component.create", json!({"name":"Crank","parent":"root","activate":false,"grounded":false}));
    run(&mut session, "component.move_bodies", json!({"bodies":["Crank"],"component":"Crank"}));
    run(
        &mut session,
        "joint.as_built",
        json!({"type":"revolute","name":"Crank","a":0,"b":"Crank","at":{"occurrence":0,"point":[0,0,0],"z":[0,0,1]}}),
    );
    let definitions = session.model.state();
    let original = session.world_state().unwrap();
    let local = original.body("Crank").unwrap().mesh();
    let bounds = local.bounds();
    for angle in [37., 91., 37., 0.] {
        let driven = run(&mut session, "joint.drive", json!({"joint":"Crank","value":angle}));
        assert_eq!(driven["moved"], true);
        assert!(Arc::ptr_eq(&definitions, &session.model.state()));
        let world = session.world_state().unwrap();
        let body = world.body("Crank").unwrap();
        let (mesh, work) = crate::kernel::profile::capture(|| body.mesh());
        assert_eq!(work.tessellate_ms, 0., "a warm definition must not enter the kernel mesher at a new pose: {work:?}");
        assert_eq!(mesh.positions.len(), local.positions.len());
        assert_eq!(mesh.normals.len(), local.normals.len());
        assert_eq!(mesh.edges.iter().map(Vec::len).collect::<Vec<_>>(), local.edges.iter().map(Vec::len).collect::<Vec<_>>());
        assert_eq!(mesh.triangles, local.triangles);
        assert_eq!(mesh.tri_face, local.tri_face);
        assert_eq!(mesh.edge_faces, local.edge_faces);
        assert_eq!(mesh.seams, local.seams);
        assert_eq!(mesh.smooth_edges, local.smooth_edges);
        assert_eq!(mesh.sharp_edges, local.sharp_edges);
        for (p, q) in local.positions.iter().zip(&mesh.positions) {
            assert!(crate::doc::apply_point(&body.source_transform, *p).dist(*q) < 1e-8);
        }
        for (n, q) in local.normals.iter().zip(&mesh.normals) {
            assert!(crate::doc::apply_vector(&body.source_transform, *n).dist(*q) < 1e-8);
        }
        for (edge, placed) in local.edges.iter().zip(&mesh.edges) {
            for (p, q) in edge.iter().zip(placed) {
                assert!(crate::doc::apply_point(&body.source_transform, *p).dist(*q) < 1e-8);
            }
        }
    }
    assert_eq!(local.bounds(), bounds, "old snapshots stay immutable");
}

/// Commands map world body names through every body's frame: worked out once while the world
/// state is current, and again when a placement moves or a body is added.
#[test]
fn body_frames_are_kept_with_the_world_state() {
    let mut session = Session::default();
    let first = run(&mut session, "component.create", json!({"name":"Part"}))["occurrence"].as_u64().unwrap();
    run(&mut session, "solid.box", json!({"length":2,"width":3,"height":4,"body_name":"Block","operation":"new"}));
    let second = run(&mut session, "occurrence.copy", json!({"occurrence":first}))["occurrence"].as_u64().unwrap();
    let _ = session.world_state().unwrap();
    let frames = session.body_frames();
    assert!(Arc::ptr_eq(&frames, &session.body_frames()), "kept while the world state is current");
    let copy = session.occurrence_placement(&[second]).unwrap().bodies[0].world.clone();
    assert!(frames.iter().any(|(world, own, _)| *world == copy && own == "Block"), "a copy maps back to its definition");
    run(&mut session, "occurrence.move", json!({"occurrence":second,"translate":[10,0,0],"capture":false}));
    let _ = session.world_state().unwrap();
    let moved = session.body_frames();
    assert!(!Arc::ptr_eq(&frames, &moved), "a moved placement works them out again");
    let at = |frames: &crate::BodyFrames| frames.iter().find(|(world, ..)| *world == copy).map(|(_, _, m)| m[3][0]);
    assert_eq!(at(&moved), Some(10.0), "with the placement's new frame");
    assert_eq!(at(&frames), Some(0.0));
    run(&mut session, "solid.box", json!({"length":1,"width":1,"height":1,"body_name":"Other","operation":"new"}));
    let _ = session.world_state().unwrap();
    assert!(session.body_frames().iter().any(|(world, ..)| world.starts_with("Other")), "a new body is in them");
}

/// #6325: each world body's occurrence path, in the world's body order: a joint drag moves the
/// bodies under a moved occurrence as one layer, drawn without placing them again.
#[test]
fn world_bodies_know_the_occurrence_path_that_places_them() {
    let mut session = Session::default();
    run(&mut session, "solid.box", json!({"length":1,"width":1,"height":1,"body_name":"Root"}));
    let outer = run(&mut session, "component.create", json!({"name":"Outer"}))["occurrence"].as_u64().unwrap();
    run(&mut session, "solid.box", json!({"length":2,"width":3,"height":4,"body_name":"Shell","operation":"new"}));
    let inner = run(&mut session, "component.create", json!({"name":"Inner"}))["occurrence"].as_u64().unwrap();
    run(&mut session, "solid.box", json!({"length":1,"width":2,"height":1,"body_name":"Pin","operation":"new"}));
    run(&mut session, "component.activate", json!({"component":"root"}));
    let copy = run(&mut session, "occurrence.copy", json!({"occurrence":outer}))["occurrence"].as_u64().unwrap();
    let world = session.world_state().unwrap();
    let paths = crate::doc::world_body_paths(&session.doc, &session.model.state());
    assert_eq!(paths.len(), world.bodies.len());
    for (body, path) in world.bodies.iter().zip(&paths) {
        let placed = path.last().and_then(|o| session.doc.occurrences.iter().find(|x| x.id == *o)).map_or(0, |o| o.component);
        assert_eq!(placed, body.component, "{} placed by {path:?}", body.name);
    }
    for want in [vec![], vec![outer], vec![outer, inner], vec![copy], vec![copy, inner]] {
        assert!(paths.contains(&want), "{want:?} in {paths:?}");
    }
}

/// Driving a slider joint on an assembly whose stationary housing has in-place features referencing
/// faces of a moving cap (captured face-anchored sketch + auto-projected border, offset plane on
/// the moving face, To-Object extrude with pinned placements, and downstream cuts) must recompute
/// zero timeline features while moving the cap and its rigidly attached group accurately.
#[test]
fn in_place_features_referencing_moving_part_faces_recompute_zero_features_on_joint_drive() {
    let mut session = Session::default();
    let housing = run(&mut session, "component.create", json!({"name":"Housing","grounded":true}));
    let housing_comp = housing["component"].as_u64().unwrap();
    let housing_occ = housing["occurrence"].as_u64().unwrap();
    run(&mut session, "solid.box", json!({"corner":[-20,-20,0],"length":40,"width":40,"height":20,"body_name":"HousingBody"}));

    run(&mut session, "component.activate", json!({"component":"root"}));
    let cap = run(&mut session, "component.create", json!({"name":"Cap","grounded":false}));
    let cap_occ = cap["occurrence"].as_u64().unwrap();
    run(&mut session, "solid.box", json!({"corner":[-20,-20,40],"length":40,"width":40,"height":10,"body_name":"CapBody"}));

    // Attach several rigid follower parts to the moving cap to mirror a multi-body rigid group.
    let mut follower_occs = Vec::new();
    for i in 0..5 {
        run(&mut session, "component.activate", json!({"component":"root"}));
        let f = run(&mut session, "component.create", json!({"name":format!("Follower{i}"),"grounded":false}));
        let f_occ = f["occurrence"].as_u64().unwrap();
        let x = -16.0 + i as f64 * 8.0;
        run(&mut session, "solid.box", json!({"corner":[x,0,50],"length":4,"width":4,"height":6,"body_name":format!("FollowerBody{i}")}));
        follower_occs.push((i, f_occ));
    }

    // Create in-place features on Housing referencing faces of the moving Cap.
    run(&mut session, "component.activate", json!({"component":housing_comp,"occurrence":housing_occ,"path":[housing_occ]}));
    // 1. Face-anchored sketch on Cap's top face (with auto_face border link) + new lug body on Housing.
    let on_cap = run(&mut session, "sketch.create", json!({"plane":{"face":[0,-10,50]},"name":"OnCapFace"}))["sketch"].as_u64().unwrap();
    run(&mut session, "sketch.rectangle.two_point", json!({"p0":[-4,-4],"p1":[4,4]}));
    run(&mut session, "sketch.finish", json!({}));
    run(&mut session, "solid.extrude", json!({"sketch":on_cap,"distance":5,"operation":"new","body_name":"HousingLug"}));
    // 2. Construction plane offset from Cap's top face.
    run(&mut session, "construct.plane.offset", json!({"base":{"face":[0,-10,50]},"offset":5,"name":"CapRefPlane"}));
    // 3. To-Object extrude from Housing's XY plane up to Cap's underside at z = 40 (`picked_placements`).
    let to_cap = run(&mut session, "sketch.create", json!({"plane":"XY","name":"UpToCap"}))["sketch"].as_u64().unwrap();
    run(&mut session, "sketch.rectangle.two_point", json!({"p0":[6,6],"p1":[14,14]}));
    run(&mut session, "sketch.finish", json!({}));
    run(&mut session, "solid.extrude", json!({"sketch":to_cap,"to":[10,10,40],"operation":"join"}));
    // 4. Chain of downstream housing cuts after the cross-component references.
    for k in 0..6 {
        let x = -15.0 + k as f64 * 5.0;
        run(&mut session, "solid.box", json!({"corner":[x,-15,2],"length":3,"width":3,"height":6,"operation":"cut"}));
    }

    // Slider joint between Housing and Cap + rigid joints locking the follower group to Cap.
    run(&mut session, "component.activate", json!({"component":"root"}));
    run(
        &mut session,
        "joint.as_built",
        json!({"type":"slider","name":"Stroke","a":"Housing","b":"Cap","at":{"occurrence":"Housing","point":[0,0,0],"z":[0,0,1]}}),
    );
    for &(i, _) in &follower_occs {
        run(&mut session, "joint.as_built", json!({"type":"rigid","name":format!("Lock{i}"),"a":"Cap","b":format!("Follower{i}")}));
    }
    assert!(session.model.results.iter().all(|r| r.error.is_none()), "{:?}", session.model.results);
    let housing_volume = session.model.state().body("HousingBody").unwrap().measure().unwrap().volume;

    // Verify both the live session and a reopened session (loaded from saved model cache via `adopt`).
    let saved_json = session.doc.to_json();
    let saved_model = session.model.saved(&session.doc).unwrap();
    let reopened_doc = crate::doc::Document::from_json(&saved_json).unwrap();
    let mut reopened = Session::opened(reopened_doc, Some(&saved_model));
    assert_eq!(reopened.model.last_recomputed, 0, "saved model cache must adopt without recomputing");

    for target in [&mut session, &mut reopened] {
        let definitions = target.model.state();
        for stroke in [-20.0_f64, -100.0, -250.0, 0.0] {
            let answer = run(target, "joint.drive", json!({"joint":"Stroke","value":stroke,"quiet":true}));
            assert_eq!(answer["moved"], true, "stroke {stroke}: {answer}");
            assert_eq!(answer["errors"], json!([]), "stroke {stroke}: {answer}");
            assert_eq!(answer["conflicts"], json!([]), "stroke {stroke}: {answer}");
            assert_eq!(target.model.last_recomputed, 0, "joint.drive to {stroke} must recompute zero features");
            assert!(Arc::ptr_eq(&definitions, &target.model.state()), "joint.drive to {stroke} must keep the evaluated model state");
            let cap_z = crate::doc::apply_point(&crate::doc::joints::occurrence_world(&target.doc, cap_occ), Vec3::ZERO).z;
            assert!((cap_z - stroke).abs() < 1e-6, "cap at z={cap_z}, expected {stroke}");
            for &(_, f_occ) in &follower_occs {
                let fz = crate::doc::apply_point(&crate::doc::joints::occurrence_world(&target.doc, f_occ), Vec3::ZERO).z;
                assert!((fz - stroke).abs() < 1e-6, "follower {f_occ} at z={fz}, expected {stroke}");
            }
            let vol = target.model.state().body("HousingBody").unwrap().measure().unwrap().volume;
            assert!((vol - housing_volume).abs() < 1e-6, "housing volume drifted at stroke {stroke}: {vol} vs {housing_volume}");
            assert_fresh_world(target);
        }
    }
}

#[cfg(feature = "solidcore")]
#[test]
fn world_cache_releases_superseded_placed_kernel_forms_and_preserves_active_bodies() {
    let mut session = Session::default();
    let comp_a = run(&mut session, "component.create", json!({"name":"CompA","grounded":false}));
    let occ_a = comp_a["occurrence"].as_u64().unwrap();
    run(&mut session, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"BoxA","operation":"new"}));
    run(&mut session, "occurrence.move", json!({"occurrence":occ_a,"translate":[20,0,0],"capture":true}));

    run(&mut session, "component.activate", json!({"component":"root"}));
    let comp_b = run(&mut session, "component.create", json!({"name":"CompB","grounded":false}));
    let occ_b = comp_b["occurrence"].as_u64().unwrap();
    run(&mut session, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"BoxB","operation":"new"}));
    run(&mut session, "occurrence.move", json!({"occurrence":occ_b,"translate":[60,0,0],"capture":true}));

    let world1 = session.world_state().unwrap();
    let placed_a1 = world1.bodies.iter().find(|b| b.source_name.as_deref() == Some("BoxA")).unwrap().clone();
    let placed_b1 = world1.bodies.iter().find(|b| b.source_name.as_deref() == Some("BoxB")).unwrap().clone();

    // Materialize both SMLib and solidcore-ops kernel forms on the active placed copies.
    assert!(placed_a1.body.smlib_refusal().is_none());
    assert!(placed_a1.body.nearest_face(Vec3::new(25.0, 5.0, 15.0)).is_some());
    assert!(placed_b1.body.smlib_refusal().is_none());
    assert!(placed_b1.body.nearest_face(Vec3::new(65.0, 5.0, 15.0)).is_some());
    assert!(placed_a1.body.holds_kernel_form());
    assert!(placed_b1.body.holds_kernel_form());

    // Calling `release_left` while `world1` is active must keep active placed kernel forms intact.
    session.release_left();
    assert!(placed_a1.body.holds_kernel_form(), "active placed BoxA must keep kernel forms");
    assert!(placed_b1.body.holds_kernel_form(), "active placed BoxB must keep kernel forms");

    // Moving CompA supersedes placed_a1 while reusing placed_b1 in the new world state.
    run(&mut session, "occurrence.move", json!({"occurrence":occ_a,"translate":[40,0,0],"capture":true}));
    let world2 = session.world_state().unwrap();
    session.release_left();
    assert!(!placed_a1.body.holds_kernel_form(), "superseded placed BoxA must release kernel forms");
    assert!(placed_b1.body.holds_kernel_form(), "active reused placed BoxB must keep kernel forms");
    let placed_b2 = world2.bodies.iter().find(|b| b.source_name.as_deref() == Some("BoxB")).unwrap();
    assert!(placed_b2.body.holds_kernel_form());

    // Invalidating the model supersedes the cached world before the next `world_state()` call.
    run(&mut session, "solid.box", json!({"corner":[0,0,10],"length":4,"width":4,"height":4,"operation":"join"}));
    session.release_left();
    assert!(!placed_b1.body.holds_kernel_form(), "stale WorldCache placed BoxB must release kernel forms on release_left");

    // Background tab release drops active model and WorldCache kernel forms while keeping the cached world intact.
    let world3 = session.world_state().unwrap();
    let active_b = world3.bodies.iter().find(|b| b.source_name.as_deref() == Some("BoxB")).unwrap().clone();
    assert!(active_b.body.smlib_refusal().is_none());
    assert!(active_b.body.holds_kernel_form());
    let forms = session.release_background_forms();
    assert!(!forms.is_empty(), "the caller gets the forms, to free where it likes");
    assert!(!active_b.body.holds_kernel_form(), "background release must drop active WorldCache kernel forms");
    assert!(Arc::ptr_eq(&world3, &session.world_state().unwrap()), "background release must preserve the cached world state");
    assert!(active_b.measure().unwrap().volume > 0.0, "kernel forms must rebuild transparently on next use");
}

#[test]
fn joined_forty_mm_extrude_cap_takes_a_following_sketch_in_a_part() {
    let mut session = Session::default();
    run(&mut session, "component.create", json!({"name":"Part"}));
    run(&mut session, "solid.box", json!({"length":20,"width":10,"height":5,"body_name":"Body1"}));
    run(&mut session, "sketch.create", json!({"plane":"XY","name":"Sketch1"}));
    run(&mut session, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[20,10]}));
    run(&mut session, "sketch.finish", json!({}));
    run(&mut session, "solid.extrude", json!({"distance":40,"operation":"join","targets":["Body1"]}));
    // Untapered positive 40 mm join, as in #9050. Its cap is z=40,
    // normal +Z, regardless of how the join labels its provenance.
    // The sole body's cap contains this interior point. A point-only pick avoids assuming
    // a face index after the join; an explicit body pick would require that index too.
    let created = run(&mut session, "sketch.create", json!({"plane":{"face":[10,5,40]},"name":"Sketch3"}));
    assert_eq!(created["attachment"], "exact_face");
    run(&mut session, "sketch.finish", json!({}));
    let id = created["sketch"].as_u64().unwrap();
    let state = session.model.state();
    let plane = &state.sketch(id).unwrap().plane;
    assert!((plane.origin.z - 40.).abs() < 1e-7);
    assert!(plane.normal().dot(Vec3::new(0., 0., 1.)) > 1. - 1e-9);
}

/// Parts A, B and C side by side. B's boss runs from z 0 to the point `to`, and a part D follows it.
/// Returns the occurrences of A, B and C.
fn boss_to_object(session: &mut Session, to: [f64; 3]) -> [u64; 3] {
    let mut occurrences = [0; 3];
    for (i, name) in ["A", "B", "C"].into_iter().enumerate() {
        run(session, "component.activate", json!({"component":"root"}));
        occurrences[i] = run(session, "component.create", json!({"name":name,"grounded":false}))["occurrence"].as_u64().unwrap();
        run(session, "solid.box", json!({"corner":[40.0 * i as f64,0,20],"length":20,"width":20,"height":10,"body_name":format!("Block{name}")}));
    }
    run(session, "component.activate", json!({"component":"B"}));
    let sketch = run(session, "sketch.create", json!({"plane":"XY"}))["sketch"].as_u64().unwrap();
    run(session, "sketch.rectangle.two_point", json!({"p0":[45,5],"p1":[55,15]}));
    run(session, "sketch.finish", json!({}));
    run(session, "solid.extrude", json!({"sketch":sketch,"to":to,"operation":"new","body_name":"Boss","name":"Boss"}));
    run(session, "component.activate", json!({"component":"root"}));
    run(session, "component.create", json!({"name":"D","grounded":false}));
    run(session, "solid.box", json!({"corner":[120,0,0],"length":5,"width":5,"height":5}));
    run(session, "component.activate", json!({"component":"root"}));
    occurrences
}

/// Moves `occurrence` by `by`; the number of features computed again. The result is what a fresh
/// evaluation gives.
fn recomputed_by_move(session: &mut Session, occurrence: u64, by: [f64; 3]) -> usize {
    run(session, "occurrence.move", json!({"occurrence":occurrence,"translate":by}));
    assert_fresh_world(session);
    session.model.last_recomputed
}

fn boss_height(session: &Session) -> f64 {
    session.model.state().body("Boss").unwrap().measure().unwrap().volume / 100.0
}

#[test]
fn moving_a_part_keeps_a_to_object_extrude_that_ends_elsewhere() {
    // The boss ends on its own part's block, then on C's.
    for (to, also_unread) in [([50., 10., 20.], 2), ([90., 10., 20.], 0)] {
        let mut session = Session::default();
        let parts = boss_to_object(&mut session, to);
        assert!((boss_height(&session) - 20.0).abs() < 1e-9);
        assert_eq!(recomputed_by_move(&mut session, parts[0], [0., -50., 3.]), 0, "to {to:?}: A moved");
        assert!((boss_height(&session) - 20.0).abs() < 1e-9);
        // A comes to lie at the picked point: the boss still ends on the face it names.
        let onto = [to[0] - 10., 50., -5.];
        assert_eq!(recomputed_by_move(&mut session, parts[0], onto), 0, "to {to:?}: A moved onto the pick");
        assert!((boss_height(&session) - 20.0).abs() < 1e-9);
        assert_eq!(recomputed_by_move(&mut session, parts[also_unread], [0., 200., 0.]), 0, "to {to:?}: another part moved");
    }
}

#[test]
fn moving_the_target_or_the_part_of_a_to_object_extrude_rebuilds_it() {
    let mut session = Session::default();
    let [_, own, target] = boss_to_object(&mut session, [90., 10., 20.]);
    assert!(recomputed_by_move(&mut session, target, [0., 0., 5.]) > 0);
    assert!((boss_height(&session) - 25.0).abs() < 1e-9);
    assert!(recomputed_by_move(&mut session, own, [0., 0., 10.]) > 0);
    assert!((boss_height(&session) - 15.0).abs() < 1e-9);
}

#[test]
fn a_to_object_pick_found_by_its_point_follows_a_part_moved_there() {
    let mut session = Session::default();
    let [a, _, target] = boss_to_object(&mut session, [90., 10., 20.]);
    session.doc_mut().features.iter_mut().find(|f| f.name == "Boss").unwrap().face_names.clear();
    // The target leaves the picked point and A's underside comes to it, a little lower.
    recomputed_by_move(&mut session, target, [0., 100., 0.]);
    assert!(recomputed_by_move(&mut session, a, [80., 0., -0.25]) > 0);
    assert!(recomputed_by_move(&mut session, a, [0., 0., 0.25]) > 0, "a point pick reads every part");
}

#[test]
fn a_pattern_of_a_to_object_extrude_is_right_after_an_unrelated_move() {
    let mut session = Session::default();
    let [a, _, target] = boss_to_object(&mut session, [90., 10., 20.]);
    run(&mut session, "component.activate", json!({"component":"B"}));
    run(&mut session, "solid.pattern.rectangular", json!({"features":["Boss"],"dir1":[0,1,0],"count1":2,"spacing1":30}));
    run(&mut session, "component.activate", json!({"component":"root"}));
    assert!(session.model.results.iter().all(|r| r.error.is_none()), "{:?}", session.model.results);
    recomputed_by_move(&mut session, a, [80., 30., -5.]);
    recomputed_by_move(&mut session, target, [0., 0., 5.]);
    assert!((boss_height(&session) - 25.0).abs() < 1e-9);
}
