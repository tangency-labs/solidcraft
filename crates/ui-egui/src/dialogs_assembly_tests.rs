use cad_geom::det;
use cad_geom::det::DetMath;

#[test]
fn secondary_alignment_panel_is_available_for_joint_creation() {
    let mut app = two_boxes();
    app.start("joint.create");
    let dialog = app.dialog.as_ref().expect("joint creation dialog");
    assert_eq!(dialog.inputs.len(), 4, "two primary origins and two optional secondary alignments");
}

use serde_json::json;
use solidcraft_engine::Session;

use super::*;
use crate::Services;
use crate::dialogs::{apply_commands, edge_sel, face_sel, preview_commands};

#[test]
fn coderabbit_review_alignment_accepts_circular_edges_without_a_cylindrical_wall() {
    let mut app = two_boxes();
    app.run("component.activate", json!({"component":"B"})).unwrap();
    app.run("solid.cone", json!({"radius":5,"top_radius":2,"height":10,"base":[40,10,20],"operation":"new"})).unwrap();
    app.run("component.activate", json!({"component":"root"})).unwrap();
    let state = app.session.model.state();
    let body = state.body("Body3").unwrap();
    let record = body.body.try_record().unwrap();
    let index = record
        .edges
        .iter()
        .position(|edge| {
            matches!(edge.curve, solidcraft_kernel::api::record::brep::Curve::Circle { .. })
                && edge.uses.iter().all(|u| {
                    !matches!(
                        solidcraft_engine::kernel::face_surface(&body.body, u.face as usize),
                        Some(solidcraft_engine::kernel::FaceSurface::Cylinder { .. })
                    )
                })
        })
        .expect("the cone has an exact circular edge without a cylindrical wall");
    let point = body.mesh().edges[index][0];
    let edge = Sel::Edge { body: "Body3".into(), index, point };
    let reference = alignment_pick(&app.session, &edge, true).expect("an exact circular edge remains selectable without a cylinder");
    assert_eq!(reference["reference"]["type"], "edge");
    app.start("joint.create");
    let mut dialog = app.dialog.take().unwrap();
    for point in [Vec3::new(20.0, 10.0, 5.0), Vec3::new(50.0, 10.0, 5.0)] {
        dialog.pick(&app.session, face_sel(&app.session, point).unwrap());
    }
    let Kind::Assembly(Asm::Joint(form)) = &dialog.kind else { panic!() };
    dialog.active = form.alignment_order.iter().position(|side| *side == 1).unwrap() + 2;
    assert!(alignment_accepts(&app.session, &dialog, &edge));
    dialog.pick(&app.session, edge);
    let commands = apply_commands(&app, &dialog).unwrap();
    assert_eq!(commands[0].1["b_alignment"]["reference"]["type"], "edge");
    app.session.scratch().execute(&commands[0].0, &commands[0].1).unwrap();
}

#[test]
fn coderabbit_review_alignment_resolves_component_origin_datums_and_rejects_nested_paths() {
    let mut app = two_boxes();
    let occurrence = app.session.doc.occurrences.iter().find(|o| o.name == "B:1").unwrap().id;
    for (selection, kind, field, item) in [
        (Sel::Axis { name: format!("o:{occurrence}/origin/X"), feature: None }, "origin_axis", "axis", "X"),
        (Sel::Plane { name: format!("o:{occurrence}/origin/YZ"), feature: None }, "origin_plane", "plane", "YZ"),
    ] {
        let reference =
            alignment_pick(&app.session, &selection, false).expect("a top-level component origin datum is a persistent alignment reference");
        assert_eq!(reference["occurrence"], occurrence);
        assert_eq!(reference["reference"]["type"], kind);
        assert_eq!(reference["reference"][field], item);
        app.start("joint.create");
        let mut dialog = app.dialog.take().unwrap();
        for point in [Vec3::new(10.0, 10.0, 10.0), Vec3::new(40.0, 10.0, 0.0)] {
            dialog.pick(&app.session, face_sel(&app.session, point).unwrap());
        }
        let Kind::Assembly(Asm::Joint(form)) = &dialog.kind else { panic!() };
        dialog.active = form.alignment_order.iter().position(|side| *side == 1).unwrap() + 2;
        assert!(alignment_accepts(&app.session, &dialog, &selection));
        dialog.pick(&app.session, selection);
        let commands = apply_commands(&app, &dialog).unwrap();
        assert_eq!(commands[0].1["b_alignment"]["reference"]["type"], kind);
        assert_eq!(commands[0].1["b_alignment"]["occurrence"], occurrence);
        app.session.scratch().execute(&commands[0].0, &commands[0].1).unwrap();
    }
    let parent = app.session.doc.occurrences.iter().find(|o| o.name == "A:1").unwrap().id;
    for selection in [
        Sel::Axis { name: format!("o:{parent}/{occurrence}/origin/X"), feature: None },
        Sel::Plane { name: format!("o:{parent}/{occurrence}/origin/YZ"), feature: None },
    ] {
        assert!(alignment_pick(&app.session, &selection, false).is_err(), "nested datums remain outside the supported scope");
    }
    assert_eq!(alignment_pick(&app.session, &Sel::Axis { name: "X".into(), feature: None }, false).unwrap()["occurrence"], 0);
    assert_eq!(alignment_pick(&app.session, &Sel::Plane { name: "YZ".into(), feature: None }, false).unwrap()["occurrence"], 0);
}

#[test]
fn coderabbit_review_no_cylinder_circle_marker_uses_edge_axis() {
    let mut app = two_boxes();
    app.run("component.activate", json!({"component":"B"})).unwrap();
    app.run("solid.cone", json!({"radius":5,"top_radius":2,"height":10,"base":[40,15,20],"operation":"new"})).unwrap();
    app.run("component.activate", json!({"component":"root"})).unwrap();
    let state = app.session.model.state();
    let body = state.body("Body3").unwrap();
    let record = body.body.try_record().unwrap();
    let index = record
        .edges
        .iter()
        .position(|edge| {
            matches!(edge.curve, solidcraft_kernel::api::record::brep::Curve::Circle { .. })
                && edge.uses.iter().all(|u| {
                    !matches!(
                        solidcraft_engine::kernel::face_surface(&body.body, u.face as usize),
                        Some(solidcraft_engine::kernel::FaceSurface::Cylinder { .. })
                    )
                })
        })
        .expect("the cone has an exact circular edge without a cylindrical wall");
    let point = body.mesh().edges[index][0];
    let edge = Sel::Edge { body: "Body3".into(), index, point };
    app.start("joint.create");
    let mut dialog = app.dialog.take().unwrap();
    for point in [Vec3::new(20.0, 10.0, 5.0), Vec3::new(50.0, 10.0, 5.0)] {
        dialog.pick(&app.session, face_sel(&app.session, point).unwrap());
    }
    let Kind::Assembly(Asm::Joint(form)) = &dialog.kind else { panic!() };
    dialog.active = form.alignment_order.iter().position(|side| *side == 1).unwrap() + 2;
    assert!(alignment_accepts(&app.session, &dialog, &edge));
    let mut confirmed = dialog.clone();
    confirmed.pick(&app.session, edge);
    let commands = apply_commands(&app, &confirmed).unwrap();
    assert_eq!(commands[0].1["b_alignment"]["reference"]["type"], "edge");
    app.session.scratch().execute(&commands[0].0, &commands[0].1).unwrap();
    app.dialog = Some(dialog);
    let marker = review_alignment_marker(&mut app, crate::viewport::Hit::Edge { body: "Body3".into(), index, mid: point, point })
        .expect("the accepted circular edge has graphical feedback");
    assert!(marker.z.x.abs() < 1e-6, "the cone's edge axis is along Z: {:?}", marker.z);
    assert!(marker.z.y.abs() < 1e-6, "the marker must not point toward the displaced circle centre: {:?}", marker.z);
    assert!((marker.z.z.abs() - 1.0).abs() < 1e-6, "the cone's edge axis is along Z: {:?}", marker.z);
}

#[test]
fn coderabbit_review_alignment_hover_cache_tracks_rollback() {
    let mut h = crate::scenario::Harness::new();
    *h.app = two_boxes();
    h.app.start("joint.create");
    h.app.dialog.as_mut().unwrap().active = 2;
    h.frames(2);
    let projection = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    let pointer = egui::pos2(700.0, 400.0);
    let first = Some((
        crate::viewport::Hit::Face { body: "Body2".into(), index: 3, point: Vec3::ZERO },
        Some(Sel::Face { body: "Body2".into(), index: 3, point: Vec3::ZERO }),
    ));
    let authored = Some((
        crate::viewport::Hit::Face { body: "Body1".into(), index: 4, point: Vec3::ZERO },
        Some(Sel::Face { body: "Body1".into(), index: 4, point: Vec3::ZERO }),
    ));
    assert_eq!(crate::viewport::stable_alignment_hover(&mut h.app, &projection, Some(pointer), first.clone()), first);
    assert_eq!(
        crate::viewport::stable_alignment_hover(&mut h.app, &projection, Some(pointer), None),
        first,
        "the unchanged pose keeps the stable candidate"
    );
    h.app.preview.rolled_back = true;
    assert_eq!(
        crate::viewport::stable_alignment_hover(&mut h.app, &projection, Some(pointer), authored.clone()),
        authored,
        "rollback must discard the candidate from the preview pose"
    );
    assert_eq!(crate::viewport::stable_alignment_hover(&mut h.app, &projection, Some(pointer), None), authored);
    h.app.preview.rolled_back = false;
    assert!(
        crate::viewport::stable_alignment_hover(&mut h.app, &projection, Some(pointer), None).is_none(),
        "returning to the preview must discard an authored-pose candidate"
    );
}

#[test]
fn secondary_alignment_edit_primary_replacement_uses_the_new_occurrence() {
    let mut app = two_boxes();
    app.start("joint.create");
    let mut d = app.dialog.take().unwrap();
    for p in [Vec3::new(10.0, 10.0, 10.0), Vec3::new(40.0, 10.0, 0.0)] {
        d.pick(&app.session, face_sel(&app.session, p).unwrap());
    }
    crate::dialogs::run_dialog(&mut app, &d).unwrap();
    let id = app.session.doc.assembly.joints[0].id;
    app.run("component.create", json!({"name":"C"})).unwrap();
    app.run("solid.box", json!({"length":20,"width":20,"height":10,"corner":[80,0,0]})).unwrap();
    app.run("component.activate", json!({"component":"root"})).unwrap();
    let mut edit = edit_joint(&app, id).unwrap();
    assert_eq!(edit.inputs.len(), 4);
    assert!(alignment_side(&edit.kind, 0).is_none(), "primary rows stay primary while editing");
    let a = edit.inputs[0].items.clone();
    edit.active = 1;
    edit.pick(&app.session, face_sel(&app.session, Vec3::new(90.0, 10.0, 0.0)).unwrap());
    assert_eq!(edit.inputs[0].items, a);
    edit.active = 2;
    let candidate = face_sel(&app.session, Vec3::new(90.0, 20.0, 5.0)).unwrap();
    assert!(alignment_accepts(&app.session, &edit, &candidate));
    edit.pick(&app.session, candidate);
    let params = apply_commands(&app, &edit).unwrap()[0].1.clone();
    assert_eq!(params["b"]["occurrence"], params["b_alignment"]["occurrence"]);
    app.run("joint.edit", params).unwrap();
    let joint = &app.session.doc.assembly.joints[0];
    assert_ne!(joint.a.occurrence, joint.b.occurrence);
}

#[test]
fn secondary_alignment_edit_woken_face_point_maps_back_from_the_preview() {
    let mut app = two_boxes();
    app.start("joint.create");
    let mut d = app.dialog.take().unwrap();
    for p in [Vec3::new(10.0, 10.0, 10.0), Vec3::new(40.0, 10.0, 0.0)] {
        d.pick(&app.session, face_sel(&app.session, p).unwrap());
    }
    crate::dialogs::run_dialog(&mut app, &d).unwrap();
    let id = app.session.doc.assembly.joints[0].id;
    let Sel::Face { body, index, point } = face_sel(&app.session, Vec3::new(10.0, 10.0, 20.0)).unwrap() else { panic!() };
    app.dialog = edit_joint(&app, id);
    if let Kind::Assembly(Asm::Joint(f)) = &mut app.dialog.as_mut().unwrap().kind {
        f.angle = "27 deg".into();
        f.flip = true;
    }
    settle_alignment_update(&mut app, &egui::Context::default());
    let interaction = app.preview.interaction.as_ref().unwrap();
    let back = interaction.to_document[&body];
    let shown = solidcraft_engine::doc::mat_inverse(&back).unwrap();
    let face = Sel::Face { body: body.clone(), index, point: solidcraft_engine::doc::apply_point(&shown, point) };
    let mut scratch = app.session.scratch();
    scratch.doc = interaction.document.clone();
    let (snap, source) = solidcraft_engine::snap::snap_points_from(&scratch, &face)
        .into_iter()
        .find(|(p, from)| p.kind == solidcraft_engine::snap::SnapKind::End && from.face.is_some())
        .unwrap();
    let expected = solidcraft_engine::doc::apply_point(&back, snap.at);
    assert!(expected.dist(snap.at) > 1e-3, "the preview actually moves the selected point");
    app.viewport.woken.item = Some(face);
    app.dialog.as_mut().unwrap().active = 1;
    let hit = crate::viewport::Hit::Vertex { body: body.clone(), point: snap.at };
    crate::viewport::dialog_pick(&mut app, &hit, Sel::Vertex { body, point: snap.at });
    let dialog = app.dialog.as_ref().unwrap();
    let Sel::Vertex { point, .. } = dialog.inputs[1].items[0] else { panic!() };
    assert!(point.dist(expected) < 1e-6, "primary picks are authored in the document pose while editing");
    let (_, _, from) = dialog.inputs[1].from_face.first().expect("preserve the face, corner and edge association");
    assert!(from.face.unwrap().dist(solidcraft_engine::doc::apply_point(&back, source.face.unwrap())) < 1e-6);
    assert!(from.edge.unwrap().dist(solidcraft_engine::doc::apply_point(&back, source.edge.unwrap())) < 1e-6);
}

/// Components A (grounded) and B: a 20 x 20 x 10 box each, B 30 mm along X.
fn two_boxes() -> SolveApp {
    let mut s = solidcraft_engine_app::session();
    crate::test_support::grounded_boxes(&[("A", 0), ("B", 30)], |id, p| s.execute(id, &p).unwrap());
    SolveApp::new(s, Services::default())
}

// Two attachments at R50 about the hinge, 100 mm apart at rest. Only the
// second moves. All the UI steps use the engine's strict command contracts.
fn cable_on_boxes() -> (SolveApp, u64) {
    let mut app = two_boxes();
    app.home.open = false;
    let joint = app
        .run(
            "joint.create",
            json!({
                "name":"Hinge", "type":"revolute", "flip":true,
                "a":{"occurrence":"A:1", "point":[0,0,0], "z":[0,-1,0]},
                "b":{"occurrence":"B:1", "point":[0,0,0], "z":[0,-1,0]}
            }),
        )
        .unwrap()["joint"]
        .as_u64()
        .unwrap();
    app.session.param_check = solidcraft_engine::schema::ParamCheck::Strict;
    app.start("route.create");
    let (a, b) = (occ(&app, "A"), occ(&app, "B"));
    let draft = app.cable_route.as_mut().unwrap();
    draft.pick_point(vec![a], "A:1".into(), Vec3::new(-50.0, 0.0, 0.0));
    draft.pick_point(vec![b], "B:1".into(), Vec3::new(50.0, 0.0, 0.0));
    assert_eq!(draft.cut_length, 110.0);
    (app, joint)
}

#[test]
fn cable_route_checks_the_released_shape_and_commits_the_body_in_one_undo() {
    let (mut app, joint) = cable_on_boxes();
    let (before, undo) = (app.session.doc.clone(), app.session.undo.len());
    let ctx = egui::Context::default();
    let tick = |app: &mut SolveApp| crate::cable_route::tick(app, &ctx);
    tick(&mut app);
    let d = app.cable_route.as_mut().unwrap();
    assert!(d.can_apply(), "{:?}", d.error);
    let line = &d.spans[0];
    assert!(line[line.len() / 2].z > 0.0);
    let point = Vec3::new(0.0, 0.0, -18.0);
    d.drag_span(crate::cable_route::Pull { span: 0, fraction: 0.5, point });
    tick(&mut app);
    let d = app.cable_route.as_mut().unwrap();
    assert!(!d.can_apply() && d.report.is_none());
    assert!(d.spans[0].iter().any(|p| p.dist(point) < 1e-6));
    d.release();
    d.min_bend_radius = Some(100.0);
    tick(&mut app);
    let d = app.cable_route.as_mut().unwrap();
    assert!(d.can_apply(), "{:?}", d.error);
    let line = &d.spans[0];
    let bottom = line[line.len() / 2];
    assert!(bottom.z < 0.0 && bottom.dist(point) > 1e-3);
    assert_eq!(d.anchors.len(), 2);
    assert!(!d.risks.is_empty(), "a bend below R100 is flagged, not silently reshaped");
    d.motion_source = crate::cable_route::MotionSource::Joint(joint);
    d.from = 0.0;
    d.to = 120.0;
    d.samples = 13;
    d.check_motion();
    tick(&mut app);
    let d = app.cable_route.as_mut().unwrap();
    let report = d.motion.as_ref().unwrap_or_else(|| panic!("{:?} {:?}", d.error, d.motion_error));
    assert_eq!(report["shape"]["followed_accepted"], true);
    assert_eq!(report["routed_mm"], json!(vec![110.0; 13]));
    assert!((report["lengths_mm"][12].as_f64().unwrap() - 50.0).abs() < 1e-6);
    assert_eq!(app.session.doc, before);
    assert_eq!(app.session.undo.len(), undo);
    d.apply();
    tick(&mut app);
    assert!(app.cable_route.is_none(), "{:?}", app.cable_route.as_ref().and_then(|d| d.error.as_ref()));
    assert_eq!(app.session.undo.len(), undo + 1);
    assert_eq!(app.session.doc.features.len(), before.features.len() + 1);
    let installed = app.session.doc.cable_routes[0].clone();
    assert_eq!(installed.anchors.len(), 2);
    let line = &installed.accepted.as_ref().unwrap().spans[0].points;
    assert!(line[line.len() / 2].dist(bottom) < 1e-6);
    app.run("edit.undo", json!({})).unwrap();
    assert!(app.session.doc.cable_routes.is_empty());
    assert_eq!(app.session.doc.features.len(), before.features.len());
    app.run("edit.redo", json!({})).unwrap();
    assert_eq!(app.session.doc.cable_routes[0], installed);
    crate::cable_route::open(&mut app, Some(installed.id));
    let body = app.cable_route.as_ref().unwrap().replaced_bodies[0].clone();
    assert!(!app.body_visible(&body) && app.session.body_visible(&body));
    app.cable_route.as_mut().unwrap().drag_anchor(0, Vec3::new(-45.0, 0.0, 5.0));
    tick(&mut app);
    crate::cable_route::cancel(&mut app);
    assert!(app.body_visible(&body));
    assert_eq!(app.session.doc.cable_routes[0], installed);
    crate::cable_route::open(&mut app, Some(installed.id));
    let d = app.cable_route.as_mut().unwrap();
    assert!(d.has_body);
    assert_eq!(d.min_bend_radius, Some(100.0));
    d.min_bend_radius = None;
    tick(&mut app);
    app.cable_route.as_mut().unwrap().apply();
    tick(&mut app);
    assert!(app.cable_route.is_none());
    assert_eq!(app.session.doc.features.len(), before.features.len() + 1);
    let edited = &app.session.doc.cable_routes[0];
    assert_eq!(edited.accepted, installed.accepted);
    assert_eq!(edited.min_bend_radius, None);
}

#[test]
fn cable_route_rename_keeps_an_unspecified_diameter_and_an_unsupported_edit_keeps_the_draft() {
    let mut app = two_boxes();
    app.home.open = false;
    let anchors = json!([{"occurrence":[], "point":[0,0,30]}, {"occurrence":[], "point":[50,0,30]}]);
    let path = app.run("route.create", json!({"name":"Path","anchors":anchors})).unwrap()["route"].as_u64().unwrap();
    let flat =
        app.run("route.create", json!({"name":"Ribbon","anchors":anchors,"section":{"kind":"ribbon","width":4,"thickness":1}})).unwrap()["route"]
            .as_u64()
            .unwrap();
    let ctx = egui::Context::default();
    crate::dialogs_assembly::open_cable_route(&mut app, Some(path));
    let d = app.cable_route.as_mut().unwrap();
    assert_eq!(d.od, None);
    d.name = "Power".into();
    crate::dialogs_assembly::open_cable_route(&mut app, Some(flat));
    crate::cable_route::tick(&mut app, &ctx);
    let d = app.cable_route.as_mut().unwrap();
    assert_eq!(d.route, Some(path));
    assert!(d.can_apply(), "{:?}", d.error);
    d.apply();
    crate::cable_route::tick(&mut app, &ctx);
    let edited = &app.session.doc.cable_routes[0];
    assert_eq!(edited.name, "Power");
    assert_eq!(edited.od, None);
}

#[test]
fn cable_route_refused_inside_a_component_keeps_the_open_dialog() {
    let mut app = SolveApp::new(solidcraft_engine_app::session(), Services::default());
    app.home.open = false;
    let anchors = json!([{"occurrence":[], "point":[0,0,30]}, {"occurrence":[], "point":[50,0,30]}]);
    let id = app.run("route.create", json!({"anchors":anchors})).unwrap()["route"].as_u64().unwrap();
    app.run("component.create", json!({"name":"Part", "activate":true})).unwrap();
    app.start("component.create");
    let Kind::Assembly(Asm::NewComponent { name, .. }) = &mut app.dialog.as_mut().unwrap().kind else { panic!() };
    *name = "Bracket".into();

    let check = |app: &mut SolveApp| {
        assert!(app.cable_route.is_none());
        let Kind::Assembly(Asm::NewComponent { name, .. }) = &app.dialog.as_ref().unwrap().kind else { panic!() };
        assert_eq!(name, "Bracket");
        let (text, _, error) = app.status.take().unwrap();
        assert!(error);
        assert_eq!(text, tr!(app, "cable.placed"));
    };
    app.start("route.create");
    check(&mut app);
    open_cable_route(&mut app, Some(id));
    check(&mut app);
}

#[test]
fn cable_route_keeps_its_draft_until_cancel_when_an_open_rebuild_finishes() {
    use crate::extrude_edit_tests::{design_saved_by_another_build, open_before_rebuild};

    let mut h = open_before_rebuild(&design_saved_by_another_build());
    crate::cable_route::open(&mut h.app, None);
    let draft = h.app.cable_route.as_mut().unwrap();
    draft.pick_point(Vec::new(), "root".into(), Vec3::new(0.0, 0.0, 15.0));
    let (ended, end) = std::sync::mpsc::channel();
    h.app.session.on_recheck_end(std::sync::Arc::new(move || {
        let _ = ended.send(());
    }));
    h.app.session.begin_recheck();
    end.recv_timeout(std::time::Duration::from_secs(120)).unwrap();

    // Outlast both the last pointer move and the idle delay with a finished rebuild waiting.
    h.frames(240);
    assert_eq!(h.app.cable_route.as_ref().unwrap().anchors.len(), 1);
    assert!(h.app.session.rechecking());
    // Even saving to the same path would take the rebuild under the draft.
    let save = h.app.run("file.save", json!({}));
    h.frames(2);
    assert!(h.app.cable_route.is_some(), "save lost the picked anchor: {save:?}");
    assert_eq!(save.unwrap_err(), crate::tr!(h.app, "ui.cable.finish_first"));
    assert_eq!(h.app.cable_route.as_ref().unwrap().anchors.len(), 1);
    assert!(h.app.session.rechecking());
    crate::cable_route::cancel(&mut h.app);
    h.frames(120);
    assert!(!h.app.session.rechecking());
    assert!(h.app.session.doc.cable_routes.is_empty() && !h.app.session.is_dirty());
    h.app.run("file.save", json!({})).unwrap();
}

#[test]
fn cable_route_checks_a_study_by_id_without_leaving_the_model_at_its_tightest_pose() {
    use crate::cable_route::MotionSource;

    let (mut app, joint) = cable_on_boxes();
    crate::cable_route::escape(&mut app);
    app.run("motion.study", json!({"name":"Fold", "steps":2})).unwrap();
    let keys = json!([{"joint":joint, "points":[[0,0],[2,120],[4,0]]}]);
    let study = app.run("motion.study", json!({"name":"Fold", "steps":4, "keys":keys})).unwrap()["study"].as_u64().unwrap();
    let (before, undo) = (app.session.doc.clone(), app.session.undo.len());
    let (a, b) = (occ(&app, "A"), occ(&app, "B"));
    app.start("route.create");
    let d = app.cable_route.as_mut().unwrap();
    d.pick_point(vec![a], "A:1".into(), Vec3::new(-50.0, 0.0, 0.0));
    d.pick_point(vec![b], "B:1".into(), Vec3::new(50.0, 0.0, 0.0));
    let ctx = egui::Context::default();
    crate::cable_route::tick(&mut app, &ctx);
    let d = app.cable_route.as_mut().unwrap();
    d.motion_source = MotionSource::Study(study);
    d.study_samples = 5;
    d.check_motion();
    crate::cable_route::tick(&mut app, &ctx);
    let d = app.cable_route.as_mut().unwrap();
    let report = d.motion.as_ref().unwrap_or_else(|| panic!("{:?} {:?}", d.error, d.motion_error));
    assert_eq!(report["samples"], 5);
    assert_eq!(report["shape"]["followed_accepted"], true);
    // Two R50 attachments: the chord is 100 cos(angle/2), not the fixed 110 mm cut.
    for (sample, reach) in [(0, 100.0), (2, 50.0), (4, 100.0)] {
        assert!((report["lengths_mm"][sample].as_f64().unwrap() - reach).abs() < 1e-6);
    }
    d.motion_source = MotionSource::Current;
    crate::cable_route::tick(&mut app, &ctx);
    assert!(app.cable_route.as_ref().unwrap().motion.is_none());
    assert_eq!(app.session.doc, before);
    assert_eq!(app.session.undo.len(), undo);
}

#[test]
fn cable_route_rejects_an_old_motion_read_and_a_late_apply() {
    let (mut app, joint) = cable_on_boxes();
    let (before, undo) = (app.session.doc.clone(), app.session.undo.len());
    let ctx = egui::Context::default();
    let tick = |app: &mut SolveApp| crate::cable_route::tick(app, &ctx);
    // Synchronous worker, but leave its reply in the channel until the following
    // input has changed, as when a native job finishes just before cancellation.
    let leave_reply = |app: &mut SolveApp| {
        let mut d = app.cable_route.take().unwrap();
        d.start_if_needed(app, &ctx);
        assert!(d.busy);
        app.cable_route = Some(d);
    };
    tick(&mut app);
    let d = app.cable_route.as_mut().unwrap();
    d.motion_source = crate::cable_route::MotionSource::Joint(joint);
    d.samples = 3;
    d.check_motion();
    leave_reply(&mut app);
    app.cable_route.as_mut().unwrap().to = 50.0;
    tick(&mut app);
    tick(&mut app);
    let d = app.cable_route.as_mut().unwrap();
    assert!(d.motion.is_none() && d.motion_error.is_none() && d.can_apply());
    d.apply();
    leave_reply(&mut app);
    app.cable_route.as_mut().unwrap().cut_length = 112.0;
    tick(&mut app);
    tick(&mut app);
    let d = app.cable_route.as_mut().unwrap();
    assert_eq!(d.length_mm, Some(112.0));
    assert!(d.can_apply() && !d.applying);
    d.apply();
    leave_reply(&mut app);
    crate::cable_route::escape(&mut app);
    tick(&mut app);
    assert!(app.cable_route.is_none());
    assert_eq!(app.session.doc, before);
    assert_eq!(app.session.undo.len(), undo);
}

#[test]
fn cable_route_regrabs_the_release_and_can_drop_just_a_failed_pull() {
    let (mut app, _) = cable_on_boxes();
    let ctx = egui::Context::default();
    let tick = |app: &mut SolveApp| crate::cable_route::tick(app, &ctx);
    app.cable_route.as_mut().unwrap().body = false;
    tick(&mut app);
    for z in [-18.0, 18.0] {
        let d = app.cable_route.as_mut().unwrap();
        d.drag_span(crate::cable_route::Pull { span: 0, fraction: 0.5, point: Vec3::new(0.0, 0.0, z) });
        tick(&mut app);
        let d = app.cable_route.as_mut().unwrap();
        assert!(d.report.is_none() && d.error.is_none(), "{:?}", d.error);
        d.release();
        tick(&mut app);
        let d = app.cable_route.as_ref().unwrap();
        assert!(d.can_apply(), "{:?}", d.error);
        assert!(d.spans[0][d.spans[0].len() / 2].z * z > 0.0);
    }
    let d = app.cable_route.as_mut().unwrap();
    assert_eq!(d.pulls.len(), 2);
    let expected = d.spans[0].clone();
    d.drag_span(crate::cable_route::Pull { span: 0, fraction: 0.5, point: Vec3::new(0.0, 0.0, -30.0) });
    d.release();
    tick(&mut app);
    let d = app.cable_route.as_mut().unwrap();
    assert!(d.error.is_some() && !d.can_apply());
    d.undo_pull();
    tick(&mut app);
    let d = app.cable_route.as_mut().unwrap();
    assert!(d.can_apply(), "{:?}", d.error);
    assert_eq!(d.spans[0], expected);
    d.apply();
    tick(&mut app);
    let route = &app.session.doc.cable_routes[0];
    assert_eq!(route.anchors.len(), 2);
    // The accepted points are a seed, not a frozen result. The committed route
    // must draw the same re-solved line we saw before Apply.
    assert!(route.accepted.is_some());
    assert_eq!(app.session.shown_routes()[0].1, expected);
    app.run("edit.undo", json!({})).unwrap();
    assert!(app.session.doc.cable_routes.is_empty());
}

#[test]
fn cable_route_tries_a_guide_without_placing_it_and_checks_the_picked_part() {
    let mut s = solidcraft_engine_app::session();
    s.execute("component.create", &json!({"name":"Bracket","activate":true,"grounded":true})).unwrap();
    s.execute("solid.box", &json!({"corner":[100,0,0],"length":40,"width":30,"height":20,"body_name":"Block"})).unwrap();
    s.execute("solid.fillet", &json!({"edges":[[140,0,10]],"radius":8,"body":"Block"})).unwrap();
    s.execute("component.activate", &json!({"component":"root"})).unwrap();
    let mut app = SolveApp::new(s, Services::default());
    let part = occ(&app, "Bracket");
    let undo = app.session.undo.len();
    app.session.param_check = solidcraft_engine::schema::ParamCheck::Strict;
    crate::cable_route::open(&mut app, None);
    let ctx = egui::Context::default();
    let tick = |app: &mut SolveApp| crate::cable_route::tick(app, &ctx);
    let d = app.cable_route.as_mut().unwrap();
    d.body = false;
    for point in [Vec3::new(120.0, -2.0, 10.0), Vec3::new(160.0, 25.0, 10.0)] {
        d.pick_point(Vec::new(), "root".into(), point);
    }
    let previous = std::mem::replace(&mut d.cut_length, 56.0);
    d.length_edited(previous);
    let edge = Vec3::new(140.0, 8.0, 10.0);
    d.pick = crate::cable_route::Pick::Guide;
    d.hover_edge(Some(edge));
    tick(&mut app);
    let d = app.cable_route.as_mut().unwrap();
    assert!(d.guide.is_none() && d.hover.is_some() && !d.can_apply(), "{:?}", d.error);
    d.pick_edge(edge);
    tick(&mut app);
    let d = app.cable_route.as_mut().unwrap();
    assert!(d.can_apply(), "{:?}", d.error);
    assert_eq!(d.guide.as_ref().unwrap()["radius"], 8.0);
    assert!(d.spans[0].iter().all(|p| cad_geom::det::hypot(p.x - 132.0, p.y - 8.0) >= 10.0 - 1e-6));
    d.against = vec![part];
    d.check_motion();
    tick(&mut app);
    let d = app.cable_route.as_mut().unwrap();
    let motion = d.motion.as_ref().unwrap_or_else(|| panic!("{:?}", d.motion_error));
    assert_eq!(motion["solved_interference"]["samples"].as_array().unwrap().len(), 1);
    assert!(app.session.doc.cable_routes.is_empty());
    d.apply();
    tick(&mut app);
    assert_eq!(app.session.doc.cable_routes[0].support.as_ref().unwrap().occurrence, [part]);
    assert_eq!(app.session.undo.len(), undo + 1);
    app.run("edit.undo", json!({})).unwrap();
    assert!(app.session.doc.cable_routes.is_empty());
}

#[test]
fn cable_route_refuses_short_stock_and_a_failed_body_without_leaving_a_route() {
    let (mut app, _) = cable_on_boxes();
    let (before, undo) = (app.session.doc.clone(), app.session.undo.len());
    let ctx = egui::Context::default();
    let tick = |app: &mut SolveApp| crate::cable_route::tick(app, &ctx);
    let d = app.cable_route.as_mut().unwrap();
    let previous = std::mem::replace(&mut d.cut_length, 95.0);
    d.length_edited(previous);
    tick(&mut app);
    let d = app.cable_route.as_mut().unwrap();
    assert!(!d.can_apply() && d.spans.is_empty());
    assert!(d.error.as_deref().is_some_and(|e| e.contains("5 mm too short")), "{:?}", d.error);
    d.flexible = false;
    d.pick = crate::cable_route::Pick::Point;
    d.pick_point(Vec::new(), "root".into(), Vec3::new(0.0, 0.0, 50.0));
    tick(&mut app);
    let d = app.cable_route.as_mut().unwrap();
    assert!(d.can_apply(), "the sharp path itself is valid: {:?}", d.error);
    let line = d.spans.clone();
    d.apply();
    tick(&mut app);
    tick(&mut app);
    let d = app.cable_route.as_mut().unwrap();
    assert!(d.error.as_deref().is_some_and(|e| e.contains("without rounding")), "{:?}", d.error);
    assert!(d.error.as_deref().unwrap().contains("Could not build the cable body"));
    assert!(d.report.is_some() && !line.is_empty() && d.spans == line);
    assert!(!d.can_apply() && !d.applying && !d.busy);
    assert_eq!(app.session.doc, before);
    assert_eq!(app.session.undo.len(), undo);
    d.anchors[1].round = true;
    d.anchors[1].radius = Some(8.0);
    tick(&mut app);
    assert!(app.cable_route.as_ref().unwrap().can_apply());
    crate::cable_route::cancel(&mut app);
    assert_eq!(app.session.doc, before);
    assert_eq!(app.session.undo.len(), undo);
}

#[test]
fn cable_route_only_pins_on_request_and_keeps_the_grabbed_material_split() {
    let (mut app, _) = cable_on_boxes();
    let ctx = egui::Context::default();
    let tick = |app: &mut SolveApp| crate::cable_route::tick(app, &ctx);
    tick(&mut app);
    // The grip is 40% along the material but not 40% along the chord. A
    // reallocation by chord lengths would silently move cable through the pin.
    let point = Vec3::new(-12.0, 0.0, -12.0);
    let d = app.cable_route.as_mut().unwrap();
    d.drag_span(crate::cable_route::Pull { span: 0, fraction: 0.4, point });
    d.release();
    tick(&mut app);
    let d = app.cable_route.as_mut().unwrap();
    assert!(d.can_apply(), "{:?}", d.error);
    assert_eq!(d.anchors.len(), 2);
    d.pin();
    assert_eq!(d.anchors.len(), 3);
    assert_eq!(d.anchors[1].point, Some(point));
    assert!(d.anchors[1].path.is_empty() && d.pulls.is_empty());
    tick(&mut app);
    let d = app.cable_route.as_mut().unwrap();
    assert!(d.can_apply(), "{:?}", d.error);
    for (span, length) in d.spans.iter().zip([44.0, 66.0]) {
        assert!((span.windows(2).map(|p| p[0].dist(p[1])).sum::<f64>() - length).abs() < 1e-6);
    }
    d.drag_anchor(1, Vec3::new(0.0, 0.0, 40.0));
    tick(&mut app);
    let d = app.cable_route.as_mut().unwrap();
    assert!(!d.can_apply());
    d.cancel_drag();
    assert_eq!(d.anchors[1].point, Some(point));
    d.remove(1);
    tick(&mut app);
    let d = app.cable_route.as_ref().unwrap();
    assert_eq!(d.anchors.len(), 2);
    assert_eq!(d.length_mm, Some(110.0));
    assert!(app.session.doc.cable_routes.is_empty());
}

fn cable_harness() -> crate::scenario::Harness {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.session.param_check = solidcraft_engine::schema::ParamCheck::Strict;
    h
}

fn apply_cable(h: &mut crate::scenario::Harness) {
    crate::cable_route::tick(&mut h.app, &h.ctx);
    let d = h.app.cable_route.as_mut().unwrap();
    assert!(d.can_apply(), "{:?}", d.error);
    d.apply();
    crate::cable_route::tick(&mut h.app, &h.ctx);
    assert!(h.app.cable_route.is_none(), "{:?}", h.app.cable_route.as_ref().and_then(|d| d.error.as_ref()));
}

#[test]
fn cable_route_edits_only_the_branch_anchors_and_keeps_the_split_and_stock() {
    use crate::cable_route::Pick;

    let mut h = cable_harness();
    let at = |x: i32| json!({"occurrence": [], "point": [x, 0, 0]});
    let trunk = h.app.run("route.create", json!({"anchors": [at(-100), at(-50)]})).unwrap()["route"].as_u64().unwrap();
    let params = json!({"from": {"route": trunk, "anchor": 1}, "anchors": [at(50)], "lengths": [110], "od": 4});
    let id = h.app.run("route.create", params).unwrap()["route"].as_u64().unwrap();
    let before = h.app.session.doc.clone();
    assert!(!route_menu_items(&h.app, trunk).iter().find(|item| item.id == "route.delete").unwrap().enabled);
    open_cable_route(&mut h.app, Some(id));
    let d = h.app.cable_route.as_mut().unwrap();
    let points = |d: &crate::cable_route::CableDraft| d.anchors.iter().map(|a| a.point.unwrap().x).collect::<Vec<_>>();
    assert_eq!(points(d), [-50.0, 50.0]);
    d.remove(0);
    d.drag_anchor(0, Vec3::new(-40.0, 0.0, 0.0));
    assert!(!d.dragging);
    d.pick = Pick::Replace(0);
    d.pick_point(Vec::new(), "root".into(), Vec3::new(-30.0, 0.0, 0.0));
    assert_eq!(points(d), [-50.0, 50.0]);
    d.pick = Pick::Point;
    d.pick_point(Vec::new(), "root".into(), Vec3::new(0.0, 0.0, 0.0));
    d.anchors[1].slides = true;
    apply_cable(&mut h);
    let routes = &h.app.session.doc.cable_routes;
    assert_eq!(routes[0], before.cable_routes[0]);
    assert_eq!(routes[1].from, before.cable_routes[1].from);
    assert_eq!(routes[1].anchors.len(), 2);
    assert!(routes[1].anchors[0].slides);
    assert_eq!(routes[1].lengths.as_deref(), Some([55.0, 55.0].as_slice()));
    open_cable_route(&mut h.app, Some(id));
    assert_eq!(points(h.app.cable_route.as_ref().unwrap()), [-50.0, 0.0, 50.0]);
}

#[test]
fn cable_route_restoring_the_cut_recovers_draft_pulls_and_pins() {
    let mut h = cable_harness();
    crate::cable_route::open(&mut h.app, None);
    let d = h.app.cable_route.as_mut().unwrap();
    d.body = false;
    for x in [-50.0, 50.0] {
        d.pick_point(Vec::new(), "root".into(), Vec3::new(x, 0.0, 0.0));
    }
    d.drag_span(crate::cable_route::Pull { span: 0, fraction: 0.4, point: Vec3::new(-12.0, 0.0, -6.0) });
    d.release();
    crate::cable_route::tick(&mut h.app, &h.ctx);
    let round_trip = |h: &mut crate::scenario::Harness| {
        for length in [111.0, 110.0] {
            let d = h.app.cable_route.as_mut().unwrap();
            let previous = std::mem::replace(&mut d.cut_length, length);
            d.length_edited(previous);
            crate::cable_route::tick(&mut h.app, &h.ctx);
        }
    };
    let line = h.app.cable_route.as_ref().unwrap().spans.clone();
    round_trip(&mut h);
    let d = h.app.cable_route.as_mut().unwrap();
    assert_eq!(d.pulls.len(), 1);
    assert_eq!(d.spans, line);
    d.pin();
    round_trip(&mut h);
    apply_cable(&mut h);
    assert_eq!(h.app.session.doc.cable_routes[0].lengths.as_deref(), Some([44.0, 66.0].as_slice()));
}

#[test]
fn cable_route_metadata_and_no_op_do_not_install_an_existing_cable() {
    let mut h = cable_harness();
    let anchors = json!([{"occurrence":[],"point":[-50,0,0]}, {"occurrence":[],"point":[50,0,0]}]);
    let id = h.app.run("route.create", json!({"anchors":anchors,"od":4,"lengths":[110]})).unwrap()["route"].as_u64().unwrap();
    h.app.run("route.body", json!({"route":id})).unwrap();
    let before = h.app.session.doc.clone();
    let undo = h.app.session.undo.len();
    crate::cable_route::open(&mut h.app, Some(id));
    apply_cable(&mut h);
    assert!(h.app.session.doc.cable_routes[0].accepted.is_none());
    assert_eq!(h.app.session.doc, before);
    assert_eq!(h.app.session.undo.len(), undo);

    crate::cable_route::open(&mut h.app, Some(id));
    let d = h.app.cable_route.as_mut().unwrap();
    d.name = "Power".into();
    d.min_bend_radius = Some(20.0);
    d.check_motion();
    crate::cable_route::tick(&mut h.app, &h.ctx);
    let d = h.app.cable_route.as_ref().unwrap();
    for report in [&d.report, &d.motion] {
        assert_ne!(report.as_ref().unwrap()["shape"]["followed_accepted"], true);
    }
    apply_cable(&mut h);
    let mut expected = before.cable_routes[0].clone();
    expected.name = "Power".into();
    expected.min_bend_radius = Some(20.0);
    assert_eq!(h.app.session.doc.cable_routes[0], expected);
    assert_eq!(h.app.session.undo.len(), undo + 1);
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.cable_routes, before.cable_routes);
    h.app.run("edit.redo", json!({})).unwrap();
    let reopened = solidcraft_engine::doc::Document::from_json(&h.app.session.doc.to_json()).unwrap();
    assert_eq!(reopened.cable_routes[0], expected);

    // A deliberate release, unlike a check, does pick an installation.
    crate::cable_route::open(&mut h.app, Some(id));
    let d = h.app.cable_route.as_mut().unwrap();
    d.drag_span(crate::cable_route::Pull { span: 0, fraction: 0.5, point: Vec3::new(0.0, 0.0, -18.0) });
    d.release();
    apply_cable(&mut h);
    let span = &h.app.session.doc.cable_routes[0].accepted.as_ref().unwrap().spans[0];
    assert!(span.points[span.points.len() / 2].z < 0.0);
}

#[test]
fn cable_route_both_reports_check_the_installed_bends() {
    let mut h = cable_harness();
    // The fitted torus is tighter than R20 here; the discrete estimate is not.
    let anchors = [0, 100].map(|x| json!({"occurrence":[],"point":[x,0,0],"direction":[1,0,0]}));
    let id = h.app.run("route.create", json!({"anchors":anchors,"od":4,"cut_length":120,"min_bend_radius":20})).unwrap()["route"].as_u64().unwrap();
    crate::cable_route::open(&mut h.app, Some(id));
    h.app.cable_route.as_mut().unwrap().check_motion();
    crate::cable_route::tick(&mut h.app, &h.ctx);
    let d = h.app.cable_route.as_ref().unwrap();
    for report in [&d.report, &d.motion] {
        assert_eq!(report.as_ref().unwrap()["shape"]["poses_below_radius"], 1);
    }
    assert!(!d.risks.is_empty());
}

#[test]
fn cable_route_inserting_after_a_pin_cannot_borrow_from_the_other_side() {
    let mut h = cable_harness();
    crate::cable_route::open(&mut h.app, None);
    let d = h.app.cable_route.as_mut().unwrap();
    d.body = false;
    for x in [-50.0, 50.0] {
        d.pick_point(Vec::new(), "root".into(), Vec3::new(x, 0.0, 0.0));
    }
    d.drag_span(crate::cable_route::Pull { span: 0, fraction: 0.4, point: Vec3::new(-12.0, 0.0, -12.0) });
    d.release();
    crate::cable_route::tick(&mut h.app, &h.ctx);
    let d = h.app.cable_route.as_mut().unwrap();
    d.pin();
    assert_eq!(d.anchors.len(), 3);
    // 40% of 110 is tied off. Each new chord on the right needs sqrt(1141) > 33.
    d.pick = crate::cable_route::Pick::Point;
    d.pick_point(Vec::new(), "root".into(), Vec3::new(19.0, 12.0, -6.0));
    crate::cable_route::tick(&mut h.app, &h.ctx);
    let short = crate::tr!(h.app, "ui.cable.short_section");
    let d = h.app.cable_route.as_mut().unwrap();
    assert!(!d.can_apply() && !d.busy && d.report.is_none());
    assert_eq!(d.error.as_deref(), Some(short));
    assert!(h.app.session.doc.cable_routes.is_empty());
    // Back within reach, both chords are equal and the 66 mm split equally.
    d.drag_anchor(2, Vec3::new(19.0, 4.0, -6.0));
    d.release();
    crate::cable_route::tick(&mut h.app, &h.ctx);
    let d = h.app.cable_route.as_mut().unwrap();
    assert!(d.can_apply(), "{:?}", d.error);
    // Now tied: moving 2 mm right needs more than 33 mm to its left, even
    // though both chords together would still fit within 66 mm.
    d.drag_anchor(2, Vec3::new(21.0, 4.0, -6.0));
    crate::cable_route::tick(&mut h.app, &h.ctx);
    let d = h.app.cable_route.as_mut().unwrap();
    assert!(!d.can_apply() && d.error.is_some());
    d.cancel_drag();
    apply_cable(&mut h);
    let route = &h.app.session.doc.cable_routes[0];
    assert!(route.accepted.is_some());
    for (actual, expected) in route.lengths.as_ref().unwrap().iter().zip([44.0, 33.0, 33.0]) {
        assert!((actual - expected).abs() < 1e-9);
    }
}

#[test]
fn cable_route_restoring_the_cut_keeps_the_ties_for_the_next_pick() {
    let mut h = cable_harness();
    let anchors = [0, 10, 40].map(|x| json!({"occurrence":[],"point":[x,0,0]}));
    let id = h.app.run("route.create", json!({"anchors":anchors,"lengths":[15,30]})).unwrap()["route"].as_u64().unwrap();
    crate::cable_route::open(&mut h.app, Some(id));
    for length in [46.0, 45.0] {
        let d = h.app.cable_route.as_mut().unwrap();
        let previous = std::mem::replace(&mut d.cut_length, length);
        d.length_edited(previous);
        assert!(!d.can_apply() && d.report.is_none() && d.spans.is_empty());
        crate::cable_route::tick(&mut h.app, &h.ctx);
    }
    let d = h.app.cable_route.as_mut().unwrap();
    d.pick = crate::cable_route::Pick::Point;
    d.pick_point(Vec::new(), "root".into(), Vec3::new(25.0, 0.0, 0.0));
    apply_cable(&mut h);
    // The new anchor bisects the taut 30 mm span. All 5 mm of slack stay before the tie.
    assert_eq!(h.app.session.doc.cable_routes[0].lengths.as_deref(), Some([15.0, 15.0, 15.0].as_slice()));
}

#[test]
fn cable_route_returning_to_a_decimal_cut_after_a_temporary_pick_keeps_the_installation() {
    let mut h = cable_harness();
    let anchors = [0, 10, 40].map(|x| json!({"occurrence":[],"point":[x,0,0]}));
    let id = h.app.run("route.create", json!({"anchors":anchors,"lengths":[15.2,30.4]})).unwrap()["route"].as_u64().unwrap();
    h.app.run("route.accept", json!({"route":id})).unwrap();
    let before = h.app.session.doc.clone();
    for remove_first in [true, false] {
        crate::cable_route::open(&mut h.app, Some(id));
        let d = h.app.cable_route.as_mut().unwrap();
        let previous = std::mem::replace(&mut d.cut_length, 46.0);
        d.length_edited(previous);
        d.pick = crate::cable_route::Pick::Point;
        d.pick_point(Vec::new(), "root".into(), Vec3::new(25.0, 0.0, 0.0));
        if remove_first {
            d.remove(2);
        }
        // 15.2 + 30.4 rounds one ULP below 45.6.
        d.cut_length = 45.6;
        d.length_edited(46.0);
        if !remove_first {
            d.remove(2);
        }
        apply_cable(&mut h);
        assert_eq!(h.app.session.doc, before);
    }
}

#[test]
fn cable_route_saved_stock_survives_removal_while_a_check_is_pending() {
    let mut h = cable_harness();
    let anchors = [0, 10, 20, 30].map(|x| json!({"occurrence":[],"point":[x,0,0]}));
    let id = h.app.run("route.create", json!({"anchors":anchors,"lengths":[12,12,15]})).unwrap()["route"].as_u64().unwrap();
    crate::cable_route::open(&mut h.app, Some(id));
    crate::cable_route::tick(&mut h.app, &h.ctx);
    let mut d = h.app.cable_route.take().unwrap();
    assert!(d.can_apply(), "{:?}", d.error);
    d.check_motion();
    d.start_if_needed(&h.app, &h.ctx); // Leave the synchronous reply in its channel.
    assert!(d.busy);
    d.remove(1);
    h.app.cable_route = Some(d);
    crate::cable_route::tick(&mut h.app, &h.ctx); // Discard the old reply.
    apply_cable(&mut h);
    assert_eq!(h.app.session.doc.cable_routes[0].lengths.as_deref(), Some([24.0, 15.0].as_slice()));
    h.app.run("edit.undo", json!({})).unwrap();
    crate::cable_route::open(&mut h.app, Some(id));
    let d = h.app.cable_route.as_mut().unwrap();
    d.remove(0);
    assert_eq!(d.cut_length, 27.0);
    apply_cable(&mut h);
    assert_eq!(h.app.session.doc.cable_routes[0].lengths.as_deref(), Some([12.0, 15.0].as_slice()));
}

#[test]
fn cable_route_insert_shares_saved_stock_only_through_sliding_eyes() {
    let mut h = cable_harness();
    let anchors = [0, 10, 20, 50].map(|x| json!({"occurrence":[],"point":[x,0,0],"slides":x==20}));
    // 20 + 20 reaches from the tie at x=10 through the eye to x=50, even
    // though the nominal stock of the last span alone would be 10 mm short.
    let id = h.app.run("route.create", json!({"anchors":anchors,"lengths":[13,20,20]})).unwrap()["route"].as_u64().unwrap();
    crate::cable_route::open(&mut h.app, Some(id));
    let d = h.app.cable_route.as_mut().unwrap();
    d.pick = crate::cable_route::Pick::Point;
    d.pick_point(Vec::new(), "root".into(), Vec3::new(30.0, 0.0, 0.0));
    apply_cable(&mut h);
    let route = &h.app.session.doc.cable_routes[0];
    assert!(route.anchors[2].slides);
    let lengths = route.lengths.as_ref().unwrap();
    assert_eq!(lengths[0], 13.0);
    assert_eq!(lengths[1] + lengths[2], 20.0);
    assert_eq!(lengths[3], 20.0);
}

#[test]
fn cable_route_inserts_clips_until_stopped_but_replaces_only_once() {
    use crate::cable_route::{CableDraft, Pick};
    use solidcraft_engine::schema::route_check::MAX_ANCHORS;

    let mut d = CableDraft::default();
    let pick = |d: &mut CableDraft, x| d.pick_point(Vec::new(), "root".into(), Vec3::new(x, 0.0, 0.0));
    pick(&mut d, 0.0);
    pick(&mut d, 100.0);
    assert_eq!(d.pick, Pick::None);
    d.pick = Pick::Point;
    for x in 1..=5 {
        pick(&mut d, f64::from(x));
    }
    assert_eq!(d.anchors.iter().map(|a| a.point.unwrap().x).collect::<Vec<_>>(), [0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 100.0]);
    d.pick = Pick::Replace(3);
    pick(&mut d, 3.5);
    assert_eq!(d.pick, Pick::None);
    assert_eq!(d.anchors[3].point.unwrap().x, 3.5);
    d.pick = Pick::Point;
    for x in 6..=MAX_ANCHORS {
        pick(&mut d, x as f64);
    }
    assert_eq!(d.pick, Pick::None);
    assert_eq!(d.anchors.len(), MAX_ANCHORS);
    assert_eq!(d.anchors.last().unwrap().point.unwrap().x, 100.0);
    assert_eq!(d.cut_length, 110.0);
}

#[test]
fn cable_route_new_unpinned_picks_keep_sharing_the_whole_cut() {
    let mut h = cable_harness();
    crate::cable_route::open(&mut h.app, None);
    let d = h.app.cable_route.as_mut().unwrap();
    d.body = false;
    for x in [0.0, 100.0, 40.0, 80.0] {
        d.pick = crate::cable_route::Pick::Point;
        d.pick_point(Vec::new(), "root".into(), Vec3::new(x, 0.0, 0.0));
    }
    crate::cable_route::tick(&mut h.app, &h.ctx);
    let d = h.app.cable_route.as_mut().unwrap();
    d.remove(1);
    crate::cable_route::tick(&mut h.app, &h.ctx);
    let d = h.app.cable_route.as_mut().unwrap();
    // The last 20 mm chord becomes two 14.14 mm chords. The whole 110 mm
    // cut reaches, but freezing the last preview's 22 mm here would not.
    d.pick = crate::cable_route::Pick::Point;
    d.pick_point(Vec::new(), "root".into(), Vec3::new(90.0, 10.0, 0.0));
    apply_cable(&mut h);
    let lengths = h.app.session.doc.cable_routes[0].lengths.as_ref().unwrap();
    assert!((lengths.iter().sum::<f64>() - 110.0).abs() < 1e-9);
    assert!(lengths[1] + lengths[2] > 28.0);
}

#[test]
fn cable_route_rebinding_a_broken_corner_keeps_its_round_and_radius() {
    let mut h = cable_harness();
    *h.app = two_boxes();
    let anchors = json!([{"occurrence":[],"point":[0,0,0]}, {"occurrence":"B:1","point":[40,0,0],"round":true,"radius":8},
                         {"occurrence":[],"point":[40,40,0]}]);
    let id = h.app.run("route.create", json!({"anchors":anchors})).unwrap()["route"].as_u64().unwrap();
    h.app.run("component.delete", json!({"component":"B"})).unwrap();
    crate::cable_route::open(&mut h.app, Some(id));
    let d = h.app.cable_route.as_mut().unwrap();
    assert!(d.anchors[1].point.is_none());
    d.pick = crate::cable_route::Pick::Replace(1);
    d.pick_point(Vec::new(), "root".into(), Vec3::new(40.0, 0.0, 0.0));
    crate::cable_route::tick(&mut h.app, &h.ctx);
    let d = h.app.cable_route.as_ref().unwrap();
    // Two 32 mm legs and one quarter-circle of radius 8 mm.
    assert!((d.length_mm.unwrap() - (64.0 + 4.0 * std::f64::consts::PI)).abs() < 1e-9);
    apply_cable(&mut h);
    let corner = &h.app.session.doc.cable_routes[0].anchors[1];
    assert!(corner.round && corner.radius == Some(8.0));
}

#[test]
fn cable_route_rebinding_a_broken_eye_requires_a_new_world_direction() {
    let mut h = cable_harness();
    *h.app = two_boxes();
    let anchors = json!([{"occurrence":[],"point":[0,0,0]}, {"occurrence":"B:1","point":[40,0,0],"slides":true,"radius":8,"direction":[1,0,0]},
                         {"occurrence":[],"point":[80,0,0]}]);
    let id = h.app.run("route.create", json!({"anchors":anchors,"lengths":[40,40]})).unwrap()["route"].as_u64().unwrap();
    h.app.run("component.delete", json!({"component":"B"})).unwrap();
    crate::cable_route::open(&mut h.app, Some(id));
    let d = h.app.cable_route.as_mut().unwrap();
    d.pick = crate::cable_route::Pick::Replace(1);
    d.pick_point(Vec::new(), "root".into(), Vec3::new(40.0, 0.0, 0.0));
    crate::cable_route::tick(&mut h.app, &h.ctx);
    let d = h.app.cable_route.as_mut().unwrap();
    assert!(!d.can_apply() && d.error.as_ref().is_some_and(|e| e.contains("direction")), "{:?}", d.error);
    d.anchors[1].direction = Some([1.0, 0.0, 0.0]);
    apply_cable(&mut h);
    let eye = &h.app.session.doc.cable_routes[0].anchors[1];
    assert!(eye.slides && eye.direction == Some(Vec3::X));
    assert_eq!(eye.radius, Some(8.0));
}

fn round_plates() -> SolveApp {
    let mut s = solidcraft_engine_app::session();
    for (name, x) in [("A", 0), ("B", 150)] {
        s.execute("component.activate", &json!({"component":"root"})).unwrap();
        s.execute("component.create", &json!({"name":name})).unwrap();
        s.execute("solid.box", &json!({"length":100,"width":80,"height":10,"corner":[x,0,0]})).unwrap();
        for (a, b) in [(20, 20), (80, 20), (20, 60), (80, 60)] {
            s.execute("solid.hole", &json!({"position":[x+a,b,10],"diameter":6})).unwrap();
        }
    }
    s.execute("component.activate", &json!({"component":"root"})).unwrap();
    s.execute("occurrence.ground", &json!({"occurrence":"A:1","grounded":true})).unwrap();
    SolveApp::new(s, Services::default())
}

fn rim(s: &Session, body: &str, center: Vec3) -> (crate::viewport::Hit, Sel) {
    let st = s.world_state().unwrap();
    let b = st.body(body).unwrap();
    let mesh = b.mesh();
    let index = mesh.edges.iter().position(|e| circle_of(e).is_some_and(|(c, _)| c.dist(center) < 1e-6)).unwrap();
    let point = mesh.edges[index][0];
    (crate::viewport::Hit::Edge { body: body.into(), index, mid: point, point }, Sel::Edge { body: body.into(), index, point })
}

#[test]
fn secondary_alignment_hover_option_is_available_in_joint_and_resets_on_open() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    let before = h.app.session.doc.to_json();
    h.app.start("joint.create");
    h.frames(3);
    let enabled = |app: &SolveApp| {
        let Kind::Assembly(Asm::Joint(form)) = &app.dialog.as_ref().unwrap().kind else { panic!("expected a Joint dialog") };
        form.preview_alignment_on_hover
    };
    let click = json!({"click":{"handle":"dialog:dialog.preview_alignment_on_hover"}});
    assert!(enabled(&h.app));
    h.step(&click).unwrap();
    assert!(!enabled(&h.app));
    h.step(&click).unwrap();
    assert!(enabled(&h.app));
    h.step(&click).unwrap();
    h.step(&json!({"key":"Escape"})).unwrap();
    assert!(h.app.dialog.is_none());
    h.app.start("joint.create");
    assert!(enabled(&h.app));
    assert!(serde_json::to_value(&h.app.preferences).unwrap().get("joint_auto_alignment").is_none());
    assert_eq!(h.app.session.doc.to_json(), before);
    assert!(h.app.session.undo.is_empty());
}

#[test]
fn secondary_alignment_hover_option_disables_automatic_rim_alignment_but_keeps_explicit_picks() {
    let mut app = round_plates();
    app.start("joint.create");
    let mut d = app.dialog.take().unwrap();
    for p in [Vec3::new(23.0, 20.0, 9.0), Vec3::new(173.0, 20.0, 9.0)] {
        d.pick(&app.session, face_sel(&app.session, p).unwrap());
    }
    let (_, moving) = rim(&app.session, "Body2", Vec3::new(230.0, 20.0, 10.0));
    d.pick(&app.session, moving);
    let ctx = egui::Context::default();
    app.dialog = Some(d.clone());
    settle_alignment_update(&mut app, &ctx);
    let confirmed_pose = app.preview.interaction.as_ref().unwrap().to_document["Body2"];
    // Current main's default round frame may already match a particular counterpart.
    // Choose a different valid counterpart so this test measures an actual transient change.
    let alternatives: Vec<_> = [Vec3::new(80.0, 20.0, 10.0), Vec3::new(20.0, 60.0, 10.0), Vec3::new(80.0, 60.0, 10.0)]
        .into_iter()
        .map(|p| rim(&app.session, "Body1", p))
        .collect();
    let (hit, fixed) = alternatives
        .into_iter()
        .find(|(hit, _)| {
            app.viewport.hover = Some(hit.clone());
            alignment_hover_commands(&app, app.dialog.as_ref().unwrap())
                .and_then(|commands| world_preview(&app.session, &commands, Colors::from_tokens(&Tokens::get())))
                .and_then(Result::ok)
                .and_then(|b| b.interaction)
                .is_some_and(|i| i.to_document["Body2"] != confirmed_pose)
        })
        .expect("a counterpart that turns the part");
    app.viewport.hover = Some(hit);
    settle_alignment_update(&mut app, &ctx);
    assert_ne!(app.preview.interaction.as_ref().unwrap().to_document["Body2"], confirmed_pose);
    let before = apply_commands(&app, &d).unwrap();
    let doc = app.session.doc.clone();
    assert!(alignment_hover_commands(&app, &d).is_some());
    let Kind::Assembly(Asm::Joint(form)) = &mut d.kind else { panic!("expected a Joint dialog") };
    form.preview_alignment_on_hover = false;
    app.dialog = Some(d.clone());
    assert!(alignment_hover_commands(&app, &d).is_none());
    settle_alignment_update(&mut app, &ctx);
    assert_eq!(app.preview.interaction.as_ref().unwrap().to_document["Body2"], confirmed_pose);
    assert_eq!(apply_commands(&app, &d).unwrap(), before);
    assert!(d.inputs[3].items.is_empty());
    d.pick(&app.session, fixed);
    let confirmed = apply_commands(&app, &d).unwrap();
    assert_eq!(confirmed[0].1["a_alignment"]["reference"]["type"], "circle_center");
    app.session.scratch().execute(&confirmed[0].0, &confirmed[0].1).unwrap();
    assert_eq!(app.session.doc, doc);
}

#[test]
fn secondary_alignment_primary_pick_preference_defaults_off_and_persists_transactions() {
    let old: crate::prefs::Prefs = serde_json::from_value(json!({})).unwrap();
    assert_eq!(serde_json::to_value(old).unwrap()["joint_moving_first"], false);
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.call("ui.prefs", json!({"open":"Design"}));
    h.app.prefs_window.shell.filter = "selection order".into();
    h.frames(5);
    crate::prefs::reveal_preference(&mut h, "prefs:joint_moving_first");
    h.step(&json!({"click":{"handle":"prefs:joint_moving_first"}})).unwrap();
    assert_eq!(serde_json::to_value(&h.app.preferences).unwrap()["joint_moving_first"], true);
    let mut restored = SolveApp::new(Session::default(), Default::default());
    restored.load_prefs(&h.app.prefs());
    assert_eq!(serde_json::to_value(&restored.preferences).unwrap()["joint_moving_first"], false);
    h.call("ui.prefs", json!({"button":"cancel"}));
    assert_eq!(serde_json::to_value(&h.app.preferences).unwrap()["joint_moving_first"], false);
    h.call("ui.prefs", json!({"open":"Design","joint_moving_first":true}));
    h.call("ui.prefs", json!({"button":"apply"}));
    restored.load_prefs(&h.app.prefs());
    assert_eq!(serde_json::to_value(&restored.preferences).unwrap()["joint_moving_first"], true);
    h.call("ui.prefs", json!({"button":"defaults"}));
    assert_eq!(serde_json::to_value(&h.app.preferences).unwrap()["joint_moving_first"], false);
    h.call("ui.prefs", json!({"button":"cancel"}));
    assert_eq!(serde_json::to_value(&h.app.preferences).unwrap()["joint_moving_first"], true);
}

#[test]
fn secondary_alignment_primary_pick_preference_normalizes_both_sequences_and_snapshots_the_dialog() {
    for moving_first in [false, true] {
        let mut app = round_plates();
        let mut settings = serde_json::to_value(&app.preferences).unwrap();
        settings["joint_moving_first"] = json!(moving_first);
        app.preferences = serde_json::from_value(settings).unwrap();
        app.start("joint.create");
        let mut d = app.dialog.take().unwrap();
        assert_eq!(d.inputs[0].label, "Component 1");
        assert_eq!(d.inputs[1].label, "Component 2");
        let (_, a) = rim(&app.session, "Body1", Vec3::new(20.0, 20.0, 10.0));
        let (_, b) = rim(&app.session, "Body2", Vec3::new(170.0, 20.0, 0.0));
        let picks = if moving_first { [b, a] } else { [a, b] };
        d.pick(&app.session, picks[0].clone());
        assert_eq!(d.active, 1);
        let mut settings = serde_json::to_value(&app.preferences).unwrap();
        settings["joint_moving_first"] = json!(!moving_first);
        app.preferences = serde_json::from_value(settings).unwrap();
        d.pick(&app.session, picks[1].clone());
        assert_eq!(d.active, 2);
        let p = apply_commands(&app, &d).unwrap()[0].1.clone();
        assert_eq!(p["a"]["occurrence"], occ(&app, "A"));
        assert_eq!(p["b"]["occurrence"], occ(&app, "B"));
        let (_, moving) = rim(&app.session, "Body2", Vec3::new(230.0, 20.0, 10.0));
        d.pick(&app.session, moving);
        let p = apply_commands(&app, &d).unwrap()[0].1.clone();
        assert!(p["b_alignment"]["reference"]["name"].is_string());
        crate::dialogs::run_dialog(&mut app, &d).unwrap();
        let before = app.session.doc.clone();
        let edit = edit_joint(&app, before.assembly.joints[0].id).unwrap();
        let commands = apply_commands(&app, &edit).unwrap();
        let mut scratch = app.session.scratch();
        scratch.execute(&commands[0].0, &commands[0].1).unwrap();
        assert_eq!(scratch.doc.assembly.joints, before.assembly.joints);
    }
}

#[test]
fn secondary_alignment_primary_hole_rim_clicks_persist_round_origins_before_alignment() {
    for reverse in [false, true] {
        let mut app = round_plates();
        app.start("joint.create");
        let mut d = app.dialog.take().unwrap();
        let (_, a) = rim(&app.session, "Body1", Vec3::new(20.0, 20.0, 10.0));
        let (_, b) = rim(&app.session, "Body2", Vec3::new(170.0, 20.0, 0.0));
        let picks = if reverse { [b, a] } else { [a, b] };
        for pick in picks {
            d.pick(&app.session, pick);
        }
        let commands = apply_commands(&app, &d).unwrap();
        let mut base = app.session.scratch();
        base.execute(&commands[0].0, &commands[0].1).unwrap();
        let before = format!("{:?}", base.doc.assembly.joints[0]);
        let primary_picks = [d.inputs[0].items.clone(), d.inputs[1].items.clone()];
        let (_, moving) = rim(&app.session, "Body2", Vec3::new(230.0, 20.0, 10.0));
        d.pick(&app.session, moving);
        assert_eq!([d.inputs[0].items.clone(), d.inputs[1].items.clone()], primary_picks, "a secondary click must not replace either primary pick");
        let commands = apply_commands(&app, &d).unwrap();
        let mut preview = app.session.scratch();
        let result = preview.execute(&commands[0].0, &commands[0].1);
        assert!(result.is_ok(), "primary rim origins: {before}; alignment: {result:?}");
        let joint = &preview.doc.assembly.joints[0];
        for origin in [&joint.a, &joint.b] {
            assert!(matches!(&origin.snap, solidcraft_engine::doc::joints::Snap::CircleCenter { face: Some(_), end: Some(_), .. }), "{origin:?}");
        }
        let moving_side = usize::from(!reverse);
        assert_eq!(alignment_side(&d.kind, 2), Some(moving_side));
        assert!(commands[0].1[if reverse { "a" } else { "b" }].get("circle").is_some(), "the persisted round identity above is authoritative");
    }
}

#[test]
fn secondary_alignment_nonround_primary_edge_disables_alignment_before_secondary_picking() {
    let mut app = two_boxes();
    app.start("joint.create");
    let mut d = app.dialog.take().unwrap();
    let st = app.session.world_state().unwrap();
    let mesh = st.body("Body1").unwrap().mesh();
    let index = mesh.edges.iter().position(|e| circle_of(e).is_none()).unwrap();
    let point = mesh.edges[index][0];
    d.pick(&app.session, Sel::Edge { body: "Body1".into(), index, point });
    d.pick(&app.session, face_sel(&app.session, Vec3::new(40.0, 10.0, 0.0)).unwrap());
    let base = apply_commands(&app, &d).unwrap();
    app.session.scratch().execute(&base[0].0, &base[0].1).unwrap();
    assert!(!alignment_input_available(&d, 2));
    assert!(!alignment_input_available(&d, 3));
    let Kind::Assembly(Asm::Joint(f)) = &d.kind else { panic!() };
    assert!(f.alignment_origin_problem.is_some(), "explain the limitation before the first secondary pick");
    d.active = 2;
    let secondary = face_sel(&app.session, Vec3::new(40.0, 20.0, 5.0)).unwrap();
    assert!(!alignment_accepts(&app.session, &d, &secondary));
    d.pick(&app.session, secondary);
    assert!(d.inputs[2].items.is_empty());
}

#[test]
fn secondary_alignment_round_origins_start_with_the_actual_moving_occurrence_in_either_pick_order() {
    for reverse in [false, true] {
        let mut app = round_plates();
        app.start("joint.create");
        let mut d = app.dialog.take().unwrap();
        let mut picks = [Vec3::new(23.0, 20.0, 9.0), Vec3::new(173.0, 20.0, 9.0)];
        if reverse {
            picks.reverse();
        }
        for p in picks {
            d.pick(&app.session, face_sel(&app.session, p).unwrap());
        }
        assert_eq!(alignment_side(&d.kind, 2), Some(if reverse { 0 } else { 1 }));
        let (moving, _) = rim(&app.session, "Body2", Vec3::new(230.0, 20.0, 10.0));
        let (fixed, _) = rim(&app.session, "Body1", Vec3::new(80.0, 20.0, 10.0));
        assert!(d.candidate(&app.session, &moving).is_some());
        assert!(d.candidate(&app.session, &fixed).is_none());
        assert!(!alignment_input_available(&d, 3), "the fixed component is second");
        app.dialog = Some(d.clone());
        app.viewport.hover = Some(moving);
        assert!(alignment_hover_commands(&app, &d).is_none(), "no confirmed alignment: highlight only");
    }
}

#[test]
fn secondary_alignment_order_uses_measured_preview_motion_without_an_explicit_ground() {
    for reverse in [false, true] {
        let mut app = round_plates();
        app.run("occurrence.ground", json!({"occurrence":"A:1","grounded":false})).unwrap();
        app.start("joint.create");
        let mut d = app.dialog.take().unwrap();
        let mut picks = [Vec3::new(23.0, 20.0, 9.0), Vec3::new(173.0, 20.0, 9.0)];
        if reverse {
            picks.reverse();
        }
        for p in picks {
            d.pick(&app.session, face_sel(&app.session, p).unwrap());
        }
        app.dialog = Some(d);
        settle_alignment_update(&mut app, &egui::Context::default());
        let view = app.preview.interaction.as_ref().unwrap();
        let a = !solidcraft_engine::doc::is_identity(&view.to_document["Body1"]);
        let b = !solidcraft_engine::doc::is_identity(&view.to_document["Body2"]);
        assert_ne!(a, b, "this fixture has exactly one actual moving body");
        let expected = if a { usize::from(reverse) } else { usize::from(!reverse) };
        let d = app.dialog.as_ref().unwrap();
        assert_eq!(alignment_side(&d.kind, 2), Some(expected));
        assert!(alignment_input_available(d, 2));
        let d = app.dialog.take().unwrap();
        crate::dialogs::run_dialog(&mut app, &d).unwrap();
        app.dialog = edit_joint(&app, app.session.doc.assembly.joints[0].id);
        settle_alignment_update(&mut app, &egui::Context::default());
        let edit = app.dialog.as_ref().unwrap();
        assert_eq!(alignment_side(&edit.kind, 2), Some(expected));
        assert!(alignment_input_available(edit, 0), "an already solved floating joint reuses the solver's actual fixed root");
    }
}

#[test]
fn secondary_alignment_round_origins_zero_then_one_confirmed_hover_leave_and_click() {
    let mut app = round_plates();
    app.start("joint.create");
    let mut d = app.dialog.take().unwrap();
    for p in [Vec3::new(23.0, 20.0, 9.0), Vec3::new(173.0, 20.0, 9.0)] {
        d.pick(&app.session, face_sel(&app.session, p).unwrap());
    }
    let (moving, sel) = rim(&app.session, "Body2", Vec3::new(230.0, 20.0, 10.0));
    app.dialog = Some(d);
    let ctx = egui::Context::default();
    settle_alignment_update(&mut app, &ctx);
    let zero = app.preview.interaction.as_ref().unwrap().to_document["Body2"];
    app.viewport.hover = Some(moving.clone());
    settle_alignment_update(&mut app, &ctx);
    assert_eq!(app.preview.interaction.as_ref().unwrap().to_document["Body2"], zero);
    assert!(app.dialog.as_ref().unwrap().inputs[2].items.is_empty());
    let mut d = app.dialog.take().unwrap();
    d.pick(&app.session, sel);
    let params = apply_commands(&app, &d).unwrap()[0].1.clone();
    assert_eq!(params["b_alignment"]["reference"]["type"], "circle_center");
    assert!(params.get("a_alignment").is_none());
    app.dialog = Some(d);
    app.viewport.hover = None;
    settle_alignment_update(&mut app, &ctx);
    let authored = app.preview.interaction.as_ref().unwrap().to_document["Body2"];
    let doc = app.session.doc.clone();
    let candidates: Vec<_> = [Vec3::new(80.0, 20.0, 10.0), Vec3::new(20.0, 60.0, 10.0)].into_iter().map(|p| rim(&app.session, "Body1", p)).collect();
    let (hit, sel) = candidates
        .into_iter()
        .find(|(hit, _)| {
            app.viewport.hover = Some(hit.clone());
            alignment_hover_commands(&app, app.dialog.as_ref().unwrap())
                .and_then(|c| world_preview(&app.session, &c, crate::preview::Colors::from_tokens(&solidcraft_theme::Tokens::get())))
                .and_then(Result::ok)
                .and_then(|b| b.interaction)
                .is_some_and(|i| i.to_document["Body2"] != authored)
        })
        .unwrap();
    app.viewport.hover = Some(hit.clone());
    settle_alignment_update(&mut app, &ctx);
    assert_ne!(app.preview.interaction.as_ref().unwrap().to_document["Body2"], authored);
    assert!(app.dialog.as_ref().unwrap().inputs[3].items.is_empty());
    assert_eq!(app.session.doc, doc);
    app.viewport.hover = None;
    settle_alignment_update(&mut app, &ctx);
    assert_eq!(app.preview.interaction.as_ref().unwrap().to_document["Body2"], authored);
    crate::viewport::dialog_pick(&mut app, &hit, sel);
    settle_alignment_update(&mut app, &ctx);
    assert_eq!(app.dialog.as_ref().unwrap().inputs[3].items.len(), 1);
    assert_eq!(app.session.doc, doc);
    let d = app.dialog.take().unwrap();
    crate::dialogs::run_dialog(&mut app, &d).unwrap();
    let edit = edit_joint(&app, app.session.doc.assembly.joints[0].id).unwrap();
    assert_eq!(alignment_side(&edit.kind, 2), Some(1));
    assert_eq!(stored_alignment(&edit.kind, 2).unwrap()["reference"]["type"], "circle_center");
}

#[test]
fn secondary_alignment_circle_centers_are_automatic_without_technical_mode_widgets() {
    let mut h = crate::scenario::Harness::new();
    *h.app = round_plates();
    h.app.start("joint.create");
    let mut d = h.app.dialog.take().unwrap();
    for p in [Vec3::new(23.0, 20.0, 9.0), Vec3::new(173.0, 20.0, 9.0)] {
        d.pick(&h.app.session, face_sel(&h.app.session, p).unwrap());
    }
    h.app.dialog = Some(d);
    h.frames(3);
    let (hit, _) = rim(&h.app.session, "Body2", Vec3::new(230.0, 20.0, 10.0));
    assert!(h.step(&json!({"click":{"handle":"dialog:circle-axis:1"}})).is_err(), "Axis mode must not be offered");
    assert!(h.step(&json!({"click":{"handle":"dialog:circle-center:1"}})).is_err(), "Center is automatic, not a mode control");
    assert!(h.app.dialog.as_ref().unwrap().candidate(&h.app.session, &hit).is_some());
    let (same, _) = rim(&h.app.session, "Body2", Vec3::new(170.0, 20.0, 10.0));
    assert!(h.app.dialog.as_ref().unwrap().candidate(&h.app.session, &same).is_none(), "coincident center cannot define clocking");
}

#[test]
fn secondary_alignment_cylinder_face_keeps_directional_reference_compatibility() {
    let mut app = two_boxes();
    app.run("component.activate", json!({"component":"A"})).unwrap();
    app.run("parameters.change", json!({"name":"holeDiameter","expression":"6 mm"})).unwrap();
    app.run("solid.hole", json!({"position":[10,10,10],"diameter":"holeDiameter"})).unwrap();
    app.run("component.activate", json!({"component":"root"})).unwrap();
    app.start("joint.create");
    let mut d = app.dialog.take().unwrap();
    for p in [Vec3::new(20.0, 10.0, 5.0), Vec3::new(30.0, 10.0, 5.0)] {
        d.pick(&app.session, face_sel(&app.session, p).unwrap());
    }
    d.pick(&app.session, face_sel(&app.session, Vec3::new(40.0, 20.0, 5.0)).unwrap());
    d.active = 3;
    let Sel::Face { body, index, point } = face_sel(&app.session, Vec3::new(13.0, 10.0, 9.0)).unwrap() else { panic!() };
    let hit = crate::viewport::Hit::Face { body, index, point };
    let sel = d.candidate(&app.session, &hit).unwrap();
    let snap = snap_of(&app.session, &sel).unwrap();
    assert_eq!(snap.kind, SnapKind::CircleCenter);
    assert!(snap.at.dist(Vec3::new(10.0, 10.0, 10.0)) < 1e-6);
    d.pick(&app.session, sel);
    let commands = apply_commands(&app, &d).unwrap();
    assert_eq!(commands[0].1["a_alignment"]["reference"]["type"], "cylinder");
    crate::dialogs::run_dialog(&mut app, &d).unwrap();
    app.run("parameters.change", json!({"name":"holeDiameter","expression":"8 mm"})).unwrap();
    let saved = serde_json::to_value(&*app.session.doc).unwrap();
    let loaded: solidcraft_engine::doc::Document = serde_json::from_value(saved).unwrap();
    assert_eq!(loaded.assembly.joints, app.session.doc.assembly.joints);
    let edit = edit_joint(&app, app.session.doc.assembly.joints[0].id).unwrap();
    assert_eq!(stored_alignment(&edit.kind, 3).unwrap()["reference"]["type"], "cylinder");
}

#[test]
fn secondary_alignment_wrong_occurrence_hover_and_click_are_ignored() {
    let mut app = two_boxes();
    app.start("joint.create");
    let mut d = app.dialog.take().unwrap();
    for p in [Vec3::new(10.0, 10.0, 10.0), Vec3::new(40.0, 10.0, 0.0), Vec3::new(40.0, 20.0, 5.0)] {
        d.pick(&app.session, face_sel(&app.session, p).unwrap());
    }
    d.active = 2;
    let before = apply_commands(&app, &d).unwrap();
    let wrong = face_sel(&app.session, Vec3::new(20.0, 10.0, 5.0)).unwrap();
    let Sel::Face { body, index, point } = &wrong else { panic!() };
    let hit = crate::viewport::Hit::Face { body: body.clone(), index: *index, point: *point };
    assert!(d.candidate(&app.session, &hit).is_none());
    d.pick(&app.session, wrong);
    assert_eq!(apply_commands(&app, &d).unwrap(), before);
    app.dialog = Some(d.clone());
    app.viewport.hover = Some(hit);
    assert!(alignment_hover_commands(&app, &d).is_none());
    app.session.scratch().execute(&before[0].0, &before[0].1).unwrap();
    // Same definition, different occurrence is still the wrong path.
    app.run("occurrence.copy", json!({"component":app.session.doc.find_component("B").unwrap(),"translate":[70,0,0]})).unwrap();
    let wrong = face_sel(&app.session, Vec3::new(120.0, 10.0, 5.0)).unwrap();
    let saved = d.inputs[2].items.clone();
    d.pick(&app.session, wrong);
    assert_eq!(d.inputs[2].items, saved);
}

#[test]
fn secondary_alignment_filter_covers_construction_sketch_and_nested_occurrences() {
    let mut app = two_boxes();
    let mut features = Vec::new();
    let mut curves = Vec::new();
    for component in ["A", "B"] {
        app.run("component.activate", json!({"component":component})).unwrap();
        app.run("construct.axis.two_points", json!({"a":{"point":[0,0,0]},"b":{"point":[0,1,0]},"name":format!("{component}Axis")})).unwrap();
        app.run(
            "construct.plane.three_points",
            json!({"a":{"point":[0,0,0]},"b":{"point":[0,1,0]},"c":{"point":[0,0,1]},"name":format!("{component}Plane")}),
        )
        .unwrap();
        app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        features.push(app.session.active_sketch.unwrap());
        app.run("sketch.line", json!({"points":[[0,0],[0,10]]})).unwrap();
        let sketch = *features.last().unwrap();
        curves.push(app.session.model.state().sketch(sketch).unwrap().sketch.curves[0].id.clone());
        app.run("sketch.finish", json!({})).unwrap();
    }
    app.run("component.activate", json!({"component":"root"})).unwrap();
    app.start("joint.create");
    let mut d = app.dialog.take().unwrap();
    for p in [Vec3::new(10.0, 10.0, 10.0), Vec3::new(40.0, 10.0, 0.0)] {
        d.pick(&app.session, face_sel(&app.session, p).unwrap());
    }
    d.pick(&app.session, face_sel(&app.session, Vec3::new(40.0, 20.0, 5.0)).unwrap());
    for (side, good, bad) in [(2, "B", "A"), (3, "A", "B")] {
        d.active = side;
        for sel in [
            Sel::Axis { name: format!("{good}Axis"), feature: None },
            Sel::Plane { name: format!("{good}Plane"), feature: None },
            Sel::ExternalSketchCurve { sketch: features[3 - side], id: curves[3 - side].clone() },
        ] {
            assert!(
                alignment_accepts(&app.session, &d, &sel),
                "side {side}, selection {sel:?}, form {:?}, owner {:?}, frame {:?}, projection {}",
                d.kind,
                alignment_occurrence(&app.session, &sel),
                primary_alignment_frame(&app.session, &d, 3 - side),
                alignment_projection_valid(&app.session, &d, &sel, 3 - side)
            );
        }
        for sel in [
            Sel::Axis { name: format!("{bad}Axis"), feature: None },
            Sel::Plane { name: format!("{bad}Plane"), feature: None },
            Sel::ExternalSketchCurve { sketch: features[side - 2], id: curves[side - 2].clone() },
            Sel::Axis { name: "X".into(), feature: None },
        ] {
            assert!(!alignment_accepts(&app.session, &d, &sel));
        }
    }
    // A pick with an id is the construction it names, though an older design calls it after an
    // origin axis or plane.
    for (name, origin, axis) in [("BAxis", "X", true), ("BPlane", "XY", false)] {
        let id = app.session.doc.find_feature(name).unwrap().id;
        app.session.doc_mut().features.iter_mut().find(|f| f.id == id).unwrap().name = origin.into();
        let sel = if axis { Sel::Axis { name: origin.into(), feature: Some(id) } } else { Sel::Plane { name: origin.into(), feature: Some(id) } };
        let pick = alignment_pick(&app.session, &sel, false).unwrap();
        assert_eq!(pick["reference"], json!({"type": if axis { "construction" } else { "construction_plane" }, "feature": id}));
        assert_eq!(pick["occurrence"], json!(occ(&app, "B")));
    }
    d.active = 2;
    let a = occ(&app, "A");
    let b = occ(&app, "B");
    app.session.doc_mut().occurrences.iter_mut().find(|o| o.id == b).unwrap().parent = a;
    assert!(!alignment_accepts(&app.session, &d, &Sel::Axis { name: "BAxis".into(), feature: None }));
}

fn settle_alignment_preview(h: &mut crate::scenario::Harness) {
    h.frames(3);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while h.app.preview.busy {
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(std::time::Duration::from_millis(1));
        h.frame();
    }
}

#[test]
fn secondary_alignment_feedback_picks_the_solved_geometry() {
    let mut h = crate::scenario::Harness::new();
    *h.app = two_boxes();
    h.app.start("joint.create");
    let mut d = h.app.dialog.take().unwrap();
    for p in [Vec3::new(10.0, 10.0, 10.0), Vec3::new(40.0, 10.0, 0.0)] {
        d.pick(&h.app.session, face_sel(&h.app.session, p).unwrap());
    }
    h.app.dialog = Some(d);
    settle_alignment_preview(&mut h);
    assert!(h.app.preview.active);
    h.call("ui.view", json!({"view":"top"}));
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    let at = proj.to_screen(Vec3::new(10.0, 10.0, 20.0)).unwrap();
    let hits = crate::viewport::pick_all(&h.app, &proj, at);
    assert!(
        hits.iter().any(|hit| matches!(hit, crate::viewport::Hit::Face {body, ..} if body == "Body2")),
        "the moved part must be pickable at its solved pose: {hits:?}"
    );
    h.app.set_origin_shown(false);
    h.app.viewport.hover = hits.into_iter().find(|hit| matches!(hit, crate::viewport::Hit::Face { body, .. } if body == "Body2"));
    let lit = crate::viewport::build_highlight(&h.app).merged();
    assert!(!lit.tris.is_empty(), "the picked face must also be highlighted");
    for vertex in lit.tris.as_chunks::<{ crate::gpu::TRI_SIZE }>().0 {
        let x = f32::from_le_bytes(vertex[..4].try_into().unwrap());
        assert!((-0.01..=20.01).contains(&x), "feedback must follow the solved pose, not Body2's original x=30..50: {x}");
    }
    assert!(h.app.session.doc.assembly.joints.is_empty());
}

#[test]
fn secondary_alignment_feedback_invalid_first_pick_keeps_the_last_pose() {
    let mut h = crate::scenario::Harness::new();
    *h.app = two_boxes();
    h.app.start("joint.create");
    let mut d = h.app.dialog.take().unwrap();
    for p in [Vec3::new(10.0, 10.0, 10.0), Vec3::new(40.0, 10.0, 0.0)] {
        d.pick(&h.app.session, face_sel(&h.app.session, p).unwrap());
    }
    h.app.dialog = Some(d);
    settle_alignment_preview(&mut h);
    let key = h.app.preview.key;
    let invalid = face_sel(&h.app.session, Vec3::new(40.0, 10.0, 0.0)).unwrap();
    h.app.dialog.as_mut().unwrap().pick(&h.app.session, invalid);
    settle_alignment_preview(&mut h);
    assert!(h.app.preview.active, "an invalid/partial secondary pick must not return the part to its original pose");
    assert_eq!(h.app.preview.key, key);
    assert!(h.app.preview.error.is_none(), "a rejected candidate cannot create an authored error");
    assert!(h.app.dialog.as_ref().unwrap().inputs[2].items.is_empty());
    assert!(h.app.session.doc.assembly.joints.is_empty());
}

#[test]
fn secondary_alignment_preview_toggle_clears_and_restores_pickable_pose() {
    let mut app = two_boxes();
    app.start("joint.create");
    let mut d = app.dialog.take().unwrap();
    for p in [Vec3::new(10.0, 10.0, 10.0), Vec3::new(40.0, 10.0, 0.0)] {
        d.pick(&app.session, face_sel(&app.session, p).unwrap());
    }
    app.dialog = Some(d);
    let ctx = egui::Context::default();
    settle_alignment_update(&mut app, &ctx);
    assert!(app.preview.active && app.preview.interaction.is_some());
    let doc = app.session.doc.clone();
    app.dialog.as_mut().unwrap().preview_enabled = false;
    crate::preview::update(&mut app, &ctx);
    assert!(!app.preview.active, "the upstream preview toggle must hide the retained joint pose");
    assert!(app.preview.interaction.is_none(), "disabled preview must stop picking solved geometry");
    app.dialog.as_mut().unwrap().preview_enabled = true;
    settle_alignment_update(&mut app, &ctx);
    assert!(app.preview.active && app.preview.interaction.is_some());
    assert_eq!(app.session.doc, doc);
}

fn settle_alignment_update(app: &mut SolveApp, ctx: &egui::Context) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        crate::preview::update(app, ctx);
        if !app.preview.busy {
            break;
        }
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

#[test]
fn secondary_alignment_feedback_hover_is_temporary_and_invalid_hover_restores_authored_pose() {
    let mut app = two_boxes();
    app.start("joint.create");
    let mut d = app.dialog.take().unwrap();
    for p in [Vec3::new(10.0, 10.0, 10.0), Vec3::new(40.0, 10.0, 0.0), Vec3::new(40.0, 20.0, 5.0)] {
        d.pick(&app.session, face_sel(&app.session, p).unwrap());
    }
    let candidate = face_sel(&app.session, Vec3::new(20.0, 10.0, 5.0)).unwrap();
    let Sel::Face { body, index, .. } = &candidate else { panic!() };
    let hit = crate::viewport::Hit::Face { body: body.clone(), index: *index, point: Vec3::new(20.0, 10.0, 5.0) };
    app.dialog = Some(d);
    let ctx = egui::Context::default();
    settle_alignment_update(&mut app, &ctx);
    let authored = app.preview.interaction.as_ref().unwrap().to_document["Body2"];
    let doc = app.session.doc.clone();
    app.viewport.hover = Some(hit.clone());
    settle_alignment_update(&mut app, &ctx);
    assert_ne!(app.preview.interaction.as_ref().unwrap().to_document["Body2"], authored);
    assert!(app.dialog.as_ref().unwrap().inputs[3].items.is_empty());
    assert_eq!(app.session.doc, doc);
    let Sel::Face { index: parallel, .. } = face_sel(&app.session, Vec3::new(10.0, 10.0, 10.0)).unwrap() else { panic!() };
    app.viewport.hover = Some(crate::viewport::Hit::Face { body: body.clone(), index: parallel, point: Vec3::new(10.0, 10.0, 10.0) });
    settle_alignment_update(&mut app, &ctx);
    assert_eq!(app.preview.interaction.as_ref().unwrap().to_document["Body2"], authored);
    assert!(app.preview.error.is_none(), "invalid hover cannot become an authored error");
    app.viewport.hover = Some(hit.clone());
    settle_alignment_update(&mut app, &ctx);
    crate::viewport::dialog_pick(&mut app, &hit, candidate);
    app.viewport.hover = None;
    settle_alignment_update(&mut app, &ctx);
    assert_eq!(app.dialog.as_ref().unwrap().inputs[3].items.len(), 1);
    assert_ne!(app.preview.interaction.as_ref().unwrap().to_document["Body2"], authored);
    assert_eq!(app.session.doc, doc);
    app.dialog = None;
    settle_alignment_update(&mut app, &ctx);
    assert!(!app.preview.active);
    assert!(app.preview.interaction.is_none());
}

#[test]
fn secondary_alignment_feedback_primary_repick_maps_from_preview_to_author_frame() {
    let mut app = two_boxes();
    app.start("joint.create");
    let mut d = app.dialog.take().unwrap();
    for p in [Vec3::new(10.0, 10.0, 10.0), Vec3::new(40.0, 10.0, 0.0)] {
        d.pick(&app.session, face_sel(&app.session, p).unwrap());
    }
    let old = d.inputs[1].items[0].clone();
    app.dialog = Some(d);
    let ctx = egui::Context::default();
    settle_alignment_update(&mut app, &ctx);
    let key = app.preview.key;
    app.dialog.as_mut().unwrap().active = 3;
    settle_alignment_update(&mut app, &ctx);
    assert_eq!(app.preview.key, key, "arming an alignment input does not reset the pose");
    app.dialog.as_mut().unwrap().active = 1;
    let Sel::Face { body, index, .. } = old else { panic!() };
    let point = Vec3::new(10.0, 10.0, 10.0);
    let hit = crate::viewport::Hit::Face { body: body.clone(), index, point };
    crate::viewport::dialog_pick(&mut app, &hit, Sel::Face { body, index, point });
    let Sel::Face { point, .. } = &app.dialog.as_ref().unwrap().inputs[1].items[0] else { panic!() };
    assert!(point.dist(Vec3::new(40.0, 10.0, 0.0)) < 1e-6);
    settle_alignment_update(&mut app, &ctx);
    assert!(app.preview.error.is_none());
}

#[test]
fn secondary_alignment_circle_hover_survives_preview_and_small_motion_until_real_leave() {
    let mut h = crate::scenario::Harness::new();
    *h.app = round_plates();
    h.app.start("joint.create");
    let mut d = h.app.dialog.take().unwrap();
    for p in [Vec3::new(23.0, 20.0, 9.0), Vec3::new(173.0, 20.0, 9.0)] {
        d.pick(&h.app.session, face_sel(&h.app.session, p).unwrap());
    }
    let (_, moving) = rim(&h.app.session, "Body2", Vec3::new(230.0, 20.0, 10.0));
    d.pick(&h.app.session, moving);
    let (hit, selected) = rim(&h.app.session, "Body1", Vec3::new(80.0, 20.0, 10.0));
    let Sel::Edge { point, .. } = &selected else { panic!() };
    h.app.dialog = Some(d);
    h.frames(3);
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    let at = proj.to_screen(*point).unwrap();
    let candidate = Some((hit.clone(), Some(selected.clone())));
    assert_eq!(crate::viewport::stable_alignment_hover(&mut h.app, &proj, Some(at), candidate.clone()), candidate);
    h.app.viewport.hover = Some(hit);
    settle_alignment_update(&mut h.app, &egui::Context::default());
    for _ in 0..8 {
        assert_eq!(crate::viewport::stable_alignment_hover(&mut h.app, &proj, Some(at + egui::vec2(0.5, 0.5)), None), candidate);
    }
    let kept = crate::viewport::stable_alignment_hover(&mut h.app, &proj, Some(at + egui::vec2(0.5, 0.5)), None).unwrap().1.unwrap();
    let mut d = h.app.dialog.take().unwrap();
    d.pick(&h.app.session, kept);
    let p = apply_commands(&h.app, &d).unwrap()[0].1.clone();
    assert_eq!(p["a_alignment"]["reference"]["type"], "circle_center");
    h.app.dialog = Some(d);
    assert!(crate::viewport::stable_alignment_hover(&mut h.app, &proj, Some(at + egui::vec2(100.0, 100.0)), None).is_none());
}

#[test]
fn secondary_alignment_feedback_stationary_hover_keeps_identity_until_pointer_moves() {
    let mut h = crate::scenario::Harness::new();
    *h.app = two_boxes();
    h.app.start("joint.create");
    h.app.dialog.as_mut().unwrap().active = 2;
    h.frames(2);
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    let at = egui::pos2(700.0, 400.0);
    let first = Some((
        crate::viewport::Hit::Face { body: "Body2".into(), index: 3, point: Vec3::ZERO },
        Some(Sel::Face { body: "Body2".into(), index: 3, point: Vec3::ZERO }),
    ));
    let kept = crate::viewport::stable_alignment_hover(&mut h.app, &proj, Some(at), first.clone());
    assert_eq!(kept, first);
    assert_eq!(
        crate::viewport::stable_alignment_hover(&mut h.app, &proj, Some(at), None),
        first,
        "moving geometry must not erase a stationary candidate"
    );
    assert!(crate::viewport::stable_alignment_hover(&mut h.app, &proj, Some(at + egui::vec2(2.0, 0.0)), None).is_none());
    assert!(crate::viewport::stable_alignment_hover(&mut h.app, &proj, None, None).is_none());
}

#[test]
fn secondary_alignment_feedback_accepts_named_edge_and_tracks_sketch_namespace() {
    let mut app = two_boxes();
    app.start("joint.create");
    let mut d = app.dialog.take().unwrap();
    for p in [Vec3::new(10.0, 10.0, 10.0), Vec3::new(40.0, 10.0, 0.0)] {
        d.pick(&app.session, face_sel(&app.session, p).unwrap());
    }
    let point = Vec3::new(40.0, 0.0, 0.0);
    let Sel::Edge { index, .. } = edge_sel(&app.session, point).unwrap() else { panic!() };
    let hit = crate::viewport::Hit::Edge { body: "Body2".into(), index, mid: point, point };
    let selection = d.candidate(&app.session, &hit).unwrap();
    d.pick(&app.session, selection);
    let commands = apply_commands(&app, &d).unwrap();
    assert_eq!(commands[0].1["b_alignment"]["reference"]["type"], "edge");
    app.session.scratch().execute(&commands[0].0, &commands[0].1).unwrap();
    d.active = 2;
    let hit = crate::viewport::Hit::SketchCurve { sketch: 99, id: "l1".into(), straight: true, point: Vec3::ZERO, ink_frame: None };
    assert!(d.candidate(&app.session, &hit).is_none(), "a missing sketch has no matching occurrence");
}

#[test]
fn secondary_alignment_feedback_construction_picking_uses_the_preview_placement() {
    let mut app = two_boxes();
    app.run("component.activate", json!({"component":"B"})).unwrap();
    app.run("construct.axis.two_points", json!({"a":{"point":[40,10,0]},"b":{"point":[40,20,0]},"name":"MovingAxis"})).unwrap();
    app.run("construct.plane.three_points", json!({"a":{"point":[40,10,0]},"b":{"point":[40,20,0]},"c":{"point":[40,10,5]},"name":"MovingPlane"}))
        .unwrap();
    app.run("component.activate", json!({"component":"root"})).unwrap();
    app.start("joint.create");
    let mut d = app.dialog.take().unwrap();
    for p in [Vec3::new(10.0, 10.0, 10.0), Vec3::new(40.0, 10.0, 0.0)] {
        d.pick(&app.session, face_sel(&app.session, p).unwrap());
    }
    app.dialog = Some(d);
    settle_alignment_update(&mut app, &egui::Context::default());
    let (_, a, b) = crate::viewport::construction_axis_segments(&app).into_iter().find(|(name, ..)| name == "MovingAxis").unwrap();
    for point in [a, b] {
        assert!((point.x - 10.0).abs() < 1e-6 && (point.z - 10.0).abs() < 1e-6, "{point:?}");
    }
    // At this fixed orthographic view the displayed square reaches 14.4 mm from the
    // solved plane origin (10,10,10). Compare its corners with independent fixture data.
    app.cam.distance = 200.0;
    app.cam.fov = 0.0;
    let (_, _, quad) = crate::viewport::construction_quads(&app).into_iter().find(|(name, ..)| name == "MovingPlane").unwrap();
    let expected = [Vec3::new(10.0, -4.4, -4.4), Vec3::new(10.0, 24.4, -4.4), Vec3::new(10.0, 24.4, 24.4), Vec3::new(10.0, -4.4, 24.4)];
    let mut remaining = [true; 4];
    for actual in quad {
        let index = expected
            .iter()
            .enumerate()
            .find_map(|(index, expected)| {
                (remaining[index]
                    && (actual.x - expected.x).abs() < 1e-6
                    && (actual.y - expected.y).abs() < 1e-6
                    && (actual.z - expected.z).abs() < 1e-6)
                    .then_some(index)
            })
            .unwrap_or_else(|| panic!("unexpected or repeated plane corner: {actual:?}"));
        remaining[index] = false;
    }
    assert!(remaining.into_iter().all(|unmatched| !unmatched), "all independent fixture corners must be present");
}

#[test]
fn secondary_alignment_dialog_preview_edit_clear_and_cancel_keep_references() {
    let mut app = two_boxes();
    app.run("parameters.add", json!({"name": "jointTurn", "expression": "17 deg"})).unwrap();
    app.start("joint.create");
    let mut d = app.dialog.clone().unwrap();
    assert_eq!(d.inputs.len(), 4);
    for p in [Vec3::new(10.0, 10.0, 10.0), Vec3::new(40.0, 10.0, 0.0), Vec3::new(40.0, 20.0, 5.0), Vec3::new(20.0, 10.0, 5.0)] {
        d.pick(&app.session, face_sel(&app.session, p).unwrap());
    }
    if let Kind::Assembly(Asm::Joint(f)) = &mut d.kind {
        f.angle = "jointTurn".into();
        f.reverse_alignment[0] = true;
    }
    let commands = apply_commands(&app, &d).unwrap();
    assert!(commands[0].1["a_alignment"]["face"].is_string());
    assert_eq!(commands[0].1["a_alignment"]["reverse"], true);
    let before = serde_json::to_value(&*app.session.doc).unwrap();
    app.session.scratch().execute(&commands[0].0, &commands[0].1).unwrap();
    assert_eq!(serde_json::to_value(&*app.session.doc).unwrap(), before, "preview/cancel cannot change the document");
    for (id, p) in commands {
        app.run(&id, p).unwrap();
    }
    let old = app.session.doc.assembly.joints[0].clone();
    let mut edit = edit_joint(&app, old.id).unwrap();
    assert_eq!(edit.inputs.len(), 4);
    assert_eq!(stored_alignment(&edit.kind, 3).unwrap()["face"], apply_commands(&app, &d).unwrap()[0].1["a_alignment"]["face"]);
    let params = apply_commands(&app, &edit).unwrap()[0].1.clone();
    assert!(params.get("angle").is_none(), "an unchanged expression stays in the saved joint, following the current Edit Joint contract");
    assert_eq!(params["a_alignment"]["reverse"], true);
    clear_alignment(&mut edit.kind, 3);
    let params = apply_commands(&app, &edit).unwrap()[0].1.clone();
    assert_eq!(params["a_alignment"], Value::Null);
    assert!(params["b_alignment"]["face"].is_string());
    app.run("joint.edit", params).unwrap();
    assert_eq!(app.session.doc.assembly.joints[0].exprs.angle.as_deref(), Some("jointTurn"));
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(app.session.doc.assembly.joints[0], old);
}

#[test]
fn secondary_alignment_refuses_other_occurrences_and_static_offset_origins() {
    let mut app = two_boxes();
    app.start("joint.create");
    let mut d = app.dialog.clone().unwrap();
    d.pick(&app.session, face_sel(&app.session, Vec3::new(10.0, 10.0, 10.0)).unwrap());
    d.pick(&app.session, face_sel(&app.session, Vec3::new(40.0, 10.0, 0.0)).unwrap());
    // The moving B is first; picking fixed A here is ignored.
    d.pick(&app.session, face_sel(&app.session, Vec3::new(20.0, 10.0, 5.0)).unwrap());
    let p = apply_commands(&app, &d).unwrap()[0].1.clone();
    assert!(d.inputs[2].items.is_empty());
    assert!(p.get("b_alignment").is_none());
    app.session.scratch().execute("joint.create", &p).unwrap();
    d.active = 2;
    d.pick(&app.session, face_sel(&app.session, Vec3::new(40.0, 20.0, 5.0)).unwrap());
    if let Kind::Assembly(Asm::Joint(f)) = &mut d.kind {
        f.offset[0] = "2 mm".into();
    }
    assert!(apply_commands(&app, &d).unwrap_err().contains("Offset X"));
    // Upstream occurrence picking now preserves B:2 instead of aliasing it to B:1.
    // Reject a reference on fixed A, then prove an alignment and the joint keep B:2.
    app.dialog = None;
    let component = app.session.doc.find_component("B").unwrap();
    let copied = app.run("occurrence.copy", json!({"component": component, "translate": [70, 0, 0]})).unwrap()["occurrence"].as_u64().unwrap();
    app.start("joint.create");
    let mut d = app.dialog.clone().unwrap();
    d.pick(&app.session, face_sel(&app.session, Vec3::new(10.0, 10.0, 10.0)).unwrap());
    d.pick(&app.session, face_sel(&app.session, Vec3::new(110.0, 10.0, 0.0)).unwrap());
    d.active = 2;
    d.pick(&app.session, face_sel(&app.session, Vec3::new(20.0, 10.0, 5.0)).unwrap());
    assert!(d.inputs[3].items.is_empty(), "only the first alignment is supplied");
    assert!(d.inputs[2].items.is_empty());
    assert!(alignment_input_available(&d, 2), "the correctly resolved copied occurrence supports alignment");
    let params = apply_commands(&app, &d).unwrap()[0].1.clone();
    assert_eq!(params["b"]["occurrence"], copied, "do not silently joint the first instance");
    d.pick(&app.session, face_sel(&app.session, Vec3::new(110.0, 20.0, 5.0)).unwrap());
    let params = apply_commands(&app, &d).unwrap()[0].1.clone();
    assert!(params["b_alignment"]["face"].is_string());
    let mut scratch = app.session.scratch();
    scratch.execute("joint.create", &params).unwrap();
    assert_eq!(scratch.doc.assembly.joints.last().unwrap().b.occurrence, copied);
}

#[test]
fn secondary_alignment_single_inversion_keeps_component_flip_and_clear_saved_references() {
    let mut h = crate::scenario::Harness::new();
    *h.app = two_boxes();
    h.app.start("joint.create");
    let mut d = h.app.dialog.take().unwrap();
    for p in [Vec3::new(10.0, 10.0, 10.0), Vec3::new(40.0, 10.0, 0.0), Vec3::new(40.0, 20.0, 5.0), Vec3::new(20.0, 10.0, 5.0)] {
        d.pick(&h.app.session, face_sel(&h.app.session, p).unwrap());
    }
    h.app.dialog = Some(d);
    h.frames(3);
    let before = h.app.session.doc.clone();
    h.step(&json!({"click":{"handle":"dialog:invert-alignment"}})).unwrap();
    h.frames(3);
    let p = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap()[0].1.clone();
    assert_eq!(p["b_alignment"]["reverse"], true);
    assert_eq!(p["a_alignment"]["reverse"], false);
    assert_eq!(p["flip"], false);
    assert!(h.step(&json!({"click":{"handle":"dialog:invert-alignment:2"}})).is_err());
    let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    h.step(&json!({"key":"Escape"})).unwrap();
    h.frames(2);
    assert_eq!(h.app.session.doc, before);
    for (id, p) in commands {
        h.app.run(&id, p).unwrap();
    }
    let id = h.app.session.doc.assembly.joints[0].id;
    h.app.dialog = edit_joint(&h.app, id);
    h.frames(3);
    h.step(&json!({"click":{"handle":"dialog:clear:dialog.alignment_1_optional"}})).unwrap();
    h.frames(3);
    let p = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap()[0].1.clone();
    assert_eq!(p["b_alignment"], Value::Null);
    assert!(p["a_alignment"]["face"].is_string());
}

/// Edit Feature of a Cell Grid with an anchor, in a moved or turned component, sends the anchor
/// it was saved with: OK on an unchanged form took the typed point (`10 mm`) for a new pick and
/// mapped it into the component a second time, so the cells moved and the volume changed.
#[test]
fn edit_cell_grid_anchor_in_a_moved_component_keeps_its_place() {
    for (placing, matrix) in
        [("moved", json!({"translate": [40, 15, 5]})), ("turned", json!({"matrix": [[0, -1, 0, 10], [1, 0, 0, 20], [0, 0, 1, 3]]}))]
    {
        let mut h = crate::scenario::Harness::new();
        h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
        h.app.run("solid.box", json!({"length": 60, "width": 40, "height": 20, "body_name": "PB"})).unwrap();
        h.app.run("sketch.create", json!({"plane": "XY", "name": "Field"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0": [5, 5], "p1": [55, 35]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        let id = h
            .app
            .run("solid.cell_grid", json!({"sketch": "Field", "shape": "hexagon", "size": 6, "web": 1.5, "anchor": [10, 12, 0], "through_all": true}))
            .unwrap()["feature"]
            .as_u64()
            .unwrap();
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        let part = occ(&h.app, "Part");
        let mut mv = matrix.clone();
        mv["occurrence"] = json!(part);
        h.app.run("occurrence.move", mv).unwrap();
        h.app.run("component.activate", json!({"component": "Part"})).unwrap();
        let shown = |app: &SolveApp| {
            let state = app.session.world_state().unwrap();
            let volumes: Vec<_> =
                state.bodies.iter().map(|b| format!("{}: {:.3}", b.name, solidcraft_engine::doc::kernel::measure(&b.body).unwrap().volume)).collect();
            (serde_json::to_value(&app.session.doc.feature(id).unwrap().kind).unwrap().get("anchor").cloned(), volumes)
        };
        let before = shown(&h.app);
        h.app.edit_feature(id);
        let d = h.app.dialog.take().unwrap();
        crate::dialogs::run_dialog(&mut h.app, &d).unwrap_or_else(|e| panic!("{placing}: {e}"));
        assert_eq!(shown(&h.app), before, "{placing}: after an unchanged OK");
    }
}

fn occ(app: &SolveApp, name: &str) -> u64 {
    let c = app.session.doc.find_component(name).unwrap();
    app.session.doc.occurrence_of(c).unwrap().id
}

/// Two face picks make a joint between the components that own them; offsets across the face
/// turn component 1's origin into a frame; limits follow the type.
#[test]
fn joint_from_two_snaps() {
    let mut app = two_boxes();
    app.start("joint.create");
    let mut d = app.dialog.clone().unwrap();
    let (fa, fb) = (face_sel(&app.session, Vec3::new(10.0, 10.0, 10.0)).unwrap(), face_sel(&app.session, Vec3::new(40.0, 10.0, 0.0)).unwrap());
    assert!(apply_commands(&app, &d).is_err(), "no snaps yet");
    d.pick(&app.session, fa);
    assert_eq!(d.active, 1, "component 2 is next");
    d.pick(&app.session, fb);
    if let Kind::Assembly(Asm::Joint(f)) = &mut d.kind {
        f.kind = 1;
        f.fit_limits(&solidcraft_engine::doc::Document::default());
        f.limits[0] = (true, "-45 deg".into(), "45 deg".into());
    }
    let c = apply_commands(&app, &d).unwrap();
    let (id, p) = &c[0];
    assert_eq!(id, "joint.create");
    assert_eq!(p["type"], "revolute");
    assert_eq!(p["a"]["occurrence"], occ(&app, "A"));
    assert_eq!(p["b"]["occurrence"], occ(&app, "B"));
    assert!(p["a"]["face"].is_array() && p["b"]["face"].is_array(), "{p}");
    assert_eq!(p["limits"], json!([["-45 deg", "45 deg"]]));
    // The bottom face of B snaps at its centre, z down.
    let sb = snap_of(&app.session, &d.inputs[1].items[0]).unwrap();
    assert!(sb.at.dist(Vec3::new(40.0, 10.0, 0.0)) < 1e-6 && sb.z.dist(-Vec3::Z) < 1e-9, "{sb:?}");
    // Offset X keeps component 1's origin on its face (#23822): A's top face has its frame x
    // along world Y and y along -X, so world X is the joint's own y, kept as typed.
    if let Kind::Assembly(Asm::Joint(f)) = &mut d.kind {
        f.offset[0] = "5 mm".into();
    }
    let p = apply_commands(&app, &d).unwrap()[0].1.clone();
    assert!(p["a"]["face"].is_array() && p["a"].get("frame").is_none(), "{p}");
    assert_eq!((&p["offset_x"], &p["offset_y"]), (&json!(0.0), &json!("5 mm")), "{p}");
    // OK makes it.
    for (id, p) in apply_commands(&app, &d).unwrap() {
        app.run(&id, p).unwrap();
    }
    assert_eq!(app.session.doc.assembly.joints.len(), 1);
}

/// Reopening a joint restores all three offsets, and Cancel and Undo preserve the original joint.
#[test]
fn editing_a_joint_keeps_all_three_offsets() {
    let mut app = two_boxes();
    app.start("joint.create");
    let mut dialog = app.dialog.take().unwrap();
    for point in [Vec3::new(10.0, 10.0, 10.0), Vec3::new(40.0, 10.0, 0.0)] {
        dialog.pick(&app.session, face_sel(&app.session, point).unwrap());
    }
    let Kind::Assembly(Asm::Joint(form)) = &mut dialog.kind else { panic!("joint form") };
    form.offset = ["10 mm".into(), "30 mm".into(), "30 mm".into()];
    for (id, params) in apply_commands(&app, &dialog).unwrap() {
        app.run(&id, params).unwrap();
    }
    let joint = app.session.doc.assembly.joints[0].id;
    let edited = edit_joint(&app, joint).unwrap();
    let Kind::Assembly(Asm::Joint(form)) = &edited.kind else { panic!("joint form") };
    for (text, expected) in form.offset.iter().zip([10.0, 30.0, 30.0]) {
        let actual = crate::length_input::eval(&app.session.doc, text, ValueKind::Length).unwrap();
        assert!((actual - expected).abs() < 1e-9, "reopened offset {text}, expected {expected}");
    }

    let before = app.session.doc.clone();
    let mut harness = crate::scenario::Harness::new();
    *harness.app = app;
    harness.app.home.open = false;
    harness.app.dialog = Some(edited);
    harness.settle();
    for name in ["Offset X", "Offset Y", "Offset Z"] {
        assert!(crate::scenario::handle_at(&format!("dialog:{name}")).is_some(), "{name} is editable");
    }
    harness.step(&json!({"click":{"handle":"dialog:Offset X"}})).unwrap();
    harness.step(&json!({"key":"A","cmd":true})).unwrap();
    harness.step(&json!({"text":"20 mm"})).unwrap();
    harness.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();
    harness.settle();
    assert_eq!(harness.app.session.doc, before, "Cancel preserves the joint");

    // Even if a prior joint had its Position section folded, Edit Joint opens the saved
    // offsets again. The user can still fold it while editing.
    harness.app.dialog = edit_joint(&harness.app, joint);
    harness.settle();
    harness.step(&json!({"click":{"handle":"dialog:section:Position"}})).unwrap();
    harness.frames(2);
    assert!(crate::scenario::handle_at("dialog:Offset X").is_none(), "Position still folds on click");
    crate::dialogs::cancel(&mut harness.app);
    harness.app.dialog = edit_joint(&harness.app, joint);
    harness.settle();
    for name in ["Offset X", "Offset Y", "Offset Z"] {
        assert!(crate::scenario::handle_at(&format!("dialog:{name}")).is_some(), "{name} reopens automatically");
    }
    for (name, value) in [("Offset X", "20 mm"), ("Offset Y", "40 mm")] {
        harness.step(&json!({"click":{"handle":format!("dialog:{name}")}})).unwrap();
        harness.step(&json!({"key":"A","cmd":true})).unwrap();
        harness.step(&json!({"text":value})).unwrap();
    }
    harness.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    harness.settle();
    let changed = &harness.app.session.doc.assembly.joints[0];
    // World X 20 and Y 40 on A's top face, whose frame x is world Y and y is -X (#23822).
    assert_eq!(changed.offset_xy, [-40.0, 20.0]);
    assert_eq!(changed.offset, 30.0);
    harness.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(harness.app.session.doc, before, "Undo restores all offsets and the saved attachment");
}

#[test]
fn typing_negative_joint_offset_keeps_focus_until_committed() {
    let mut app = two_boxes();
    app.start("joint.create");
    let mut d = app.dialog.take().unwrap();
    for point in [Vec3::new(10.0, 10.0, 10.0), Vec3::new(40.0, 10.0, 0.0)] {
        d.pick(&app.session, face_sel(&app.session, point).unwrap());
    }
    for (id, p) in apply_commands(&app, &d).unwrap() {
        app.run(&id, p).unwrap();
    }
    let joint = app.session.doc.assembly.joints[0].id;
    let mut h = crate::scenario::Harness::new();
    *h.app = app;
    h.app.home.open = false;
    h.app.dialog = edit_joint(&h.app, joint);
    h.settle();
    h.step(&json!({"click":{"handle":"dialog:Offset Y"}})).unwrap();
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"-"})).unwrap();
    h.frames(3);
    assert!(pending_offset(&h.app, &h.ctx));
    // Keep in place disables the offset controls; even a stale focused editor
    // must not defer validation of the remaining fields.
    let d = h.app.dialog.as_ref().unwrap();
    let Kind::Assembly(Asm::Joint(f)) = &d.kind else { panic!("joint form") };
    let mut kept = (**f).clone();
    kept.keep_in_place = true;
    assert!(!pending_offset_form(&h.app, &h.ctx, &kept));
    assert!(h.app.preview.error.is_none(), "a partial offset must not produce a preview refusal");
    assert!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).is_err(), "an unfinished value cannot be applied");
    h.step(&json!({"text":"71.20"})).unwrap();
    h.frames(3);
    let d = h.app.dialog.as_ref().unwrap();
    let Kind::Assembly(Asm::Joint(f)) = &d.kind else { panic!("joint form") };
    assert!((crate::length_input::eval(&h.app.session.doc, &f.offset[1], ValueKind::Length).unwrap() + 71.2).abs() < 1e-9);
    assert!(!pending_offset(&h.app, &h.ctx));
    assert!(apply_commands(&h.app, d).is_ok());
    h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none());
}

/// Creation also has a command-derived warning above the form (#24762).
#[test]
fn creating_a_joint_defers_the_offset_warning_until_the_editor_commits() {
    let mut h = crate::scenario::Harness::new();
    *h.app = two_boxes();
    h.app.home.open = false;
    h.app.start("joint.create");
    let mut d = h.app.dialog.take().unwrap();
    for point in [Vec3::new(10.0, 10.0, 10.0), Vec3::new(40.0, 10.0, 0.0)] {
        d.pick(&h.app.session, face_sel(&h.app.session, point).unwrap());
    }
    let Kind::Assembly(Asm::Joint(f)) = &mut d.kind else { panic!("joint form") };
    f.show_position = true;
    h.app.dialog = Some(d);
    h.call("ui.resize", json!({"width":1600,"height":1000}));
    h.settle();
    h.step(&json!({"click":{"handle":"dialog:Offset Y"}})).unwrap();
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    let editor = h.ctx.memory(|m| m.focused()).expect("offset editor has focus");
    h.step(&json!({"text":"-"})).unwrap();
    h.frames(3);
    let d = h.app.dialog.as_ref().unwrap();
    let Kind::Assembly(k) = &d.kind else { panic!("joint form") };
    let error = joint_problem(&h.app, k, &d.inputs, false).expect("a committed incomplete offset would be refused").0;
    let status = format!("dialog:status:{error}");
    assert!(pending_offset(&h.app, &h.ctx));
    assert_eq!(h.ctx.memory(|m| m.focused()), Some(editor));
    assert!(h.app.preview.error.is_none());
    assert!(crate::scenario::rect_of(&status).is_none(), "the creation warning must stay hidden while typing");
    assert!(apply_commands(&h.app, d).is_err(), "a draft cannot be committed");
    h.step(&json!({"text":"71.20"})).unwrap();
    h.frames(3);
    assert_eq!(h.ctx.memory(|m| m.focused()), Some(editor));
    let d = h.app.dialog.as_ref().unwrap();
    let Kind::Assembly(Asm::Joint(f)) = &d.kind else { panic!("joint form") };
    assert!((crate::length_input::eval(&h.app.session.doc, &f.offset[1], ValueKind::Length).unwrap() + 71.2).abs() < 1e-9);
    assert!(apply_commands(&h.app, d).is_ok());
    // A later incomplete edit must become a normal warning on blur.
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"-"})).unwrap();
    h.frames(2);
    h.step(&json!({"click":{"handle":"dialog:Name"}})).unwrap();
    h.frames(3);
    assert!(!pending_offset(&h.app, &h.ctx));
    assert!(crate::scenario::rect_of(&status).is_some(), "the committed invalid offset must be reported");
}

/// Editing a zero offset uses the saved attachment axes of the rotated component.
#[test]
fn editing_zero_offsets_uses_the_saved_rotated_attachment_axes() {
    let mut app = two_boxes();
    let a = occ(&app, "A");
    app.run("occurrence.ground", json!({"occurrence":a, "grounded":false})).unwrap();
    app.run("occurrence.move", json!({"occurrence":a, "axis":[0,0,1], "angle":"90 deg", "origin":[0,0,0]})).unwrap();
    app.run("occurrence.ground", json!({"occurrence":a, "grounded":true})).unwrap();
    app.start("joint.create");
    let mut dialog = app.dialog.take().unwrap();
    for point in [Vec3::new(-10.0, 10.0, 10.0), Vec3::new(40.0, 10.0, 0.0)] {
        dialog.pick(&app.session, face_sel(&app.session, point).unwrap());
    }
    for (id, params) in apply_commands(&app, &dialog).unwrap() {
        app.run(&id, params).unwrap();
    }
    let saved = app.session.doc.assembly.joints[0].clone();
    let mut edited = edit_joint(&app, saved.id).unwrap();
    let Kind::Assembly(Asm::Joint(form)) = &mut edited.kind else { panic!("joint form") };
    form.offset[0] = "12 mm".into();
    let commands = apply_commands(&app, &edited).unwrap();
    assert!(commands[0].1.get("a").is_none(), "editing an offset retains the attachment");
    for (id, params) in commands {
        app.run(&id, params).unwrap();
    }
    assert_eq!(app.session.doc.assembly.joints[0].a, saved.a);
    let b = app.session.doc.occurrence_of(app.session.doc.find_component("B").unwrap()).unwrap();
    // The saved top-face frame has local X along +Y; A's 90-degree turn puts it along world -X.
    let bottom = solidcraft_engine::doc::apply_point(&b.transform, Vec3::new(40.0, 10.0, 0.0));
    assert!(bottom.dist(Vec3::new(-22.0, 10.0, 10.0)) < 1e-6, "{bottom:?}");
}

/// A joint origin can be the design origin or a sketch point, not just faces, edges and vertices
/// (#10290). The origin snaps to the world origin with z up; a sketch point snaps to its world
/// position with the sketch plane's normal as z, and both make a joint.
#[test]
fn joint_origin_can_be_the_origin_or_a_sketch_point() {
    let mut app = two_boxes();
    // A sketch point on B's top face, at world (35, 5, 10).
    app.session.execute("component.activate", &json!({"component": "B"})).unwrap();
    app.session
        .execute("sketch.create", &json!({"plane": {"origin": [30.0, 0.0, 10.0], "x_dir": [1.0, 0.0, 0.0], "y_dir": [0.0, 1.0, 0.0]}, "name": "S"}))
        .unwrap();
    app.session.execute("sketch.point", &json!({"point": [5.0, 5.0], "id": "q"})).unwrap();
    app.session.execute("sketch.finish", &json!({})).unwrap();
    let sketch = app.session.doc.find_feature("S").unwrap().id;

    // The two picks a joint origin input now accepts.
    let origin = Sel::Vertex { body: String::new(), point: Vec3::ZERO };
    let sketch_point = Sel::SketchPoint { id: format!("{sketch}:q") };
    let so = |s: &Sel| snap_of(&app.session, s).expect("a snap for the pick");
    let o = so(&origin);
    let sp = so(&sketch_point);
    assert!(o.at.dist(Vec3::ZERO) < 1e-6, "the world origin snaps to the origin: {o:?}");
    assert!(o.z.dist(Vec3::Z) < 1e-9, "the origin's z is up: {o:?}");
    assert!(sp.at.dist(Vec3::new(35.0, 5.0, 10.0)) < 1e-6, "the sketch point snaps to its world position: {sp:?}");
    assert!(sp.z.dist(Vec3::Z) < 1e-9, "the sketch point's z is the plane normal: {sp:?}");

    // And a joint can be made from them.
    app.start("joint.create");
    let mut d = app.dialog.clone().unwrap();
    d.pick(&app.session, origin);
    d.pick(&app.session, sketch_point);
    if let Kind::Assembly(Asm::Joint(f)) = &mut d.kind {
        f.kind = 1;
        f.fit_limits(&app.session.doc);
    }
    for (id, p) in apply_commands(&app, &d).unwrap() {
        app.run(&id, p).unwrap();
    }
    assert_eq!(app.session.doc.assembly.joints.len(), 1, "a joint was made from the origin and the sketch point");
}
/// A part placed more than once shows its sketches on every copy, not only on the one they are
/// edited at, and a sketch point picked on a copy holds that copy: before, the pick named no copy
/// and the joint took the first copy, also when the one picked lay right on top of it.
#[test]
fn a_sketch_point_picked_on_another_copy_of_a_part_holds_that_copy() {
    let mut app = two_boxes();
    // A sketch point on B's top face, at world (35, 5, 10).
    app.session.execute("component.activate", &json!({"component": "B"})).unwrap();
    app.session
        .execute("sketch.create", &json!({"plane": {"origin": [30.0, 0.0, 10.0], "x_dir": [1.0, 0.0, 0.0], "y_dir": [0.0, 1.0, 0.0]}, "name": "S"}))
        .unwrap();
    app.session.execute("sketch.point", &json!({"point": [5.0, 5.0], "id": "q"})).unwrap();
    app.session.execute("sketch.finish", &json!({})).unwrap();
    app.session.execute("component.activate", &json!({"component": "root"})).unwrap();
    let sketch = app.session.doc.find_feature("S").unwrap().id;
    let part = app.session.doc.find_component("B").unwrap();
    let first = app.session.doc.occurrence_of(part).unwrap().id;
    // One copy right on top of the first, one 40 mm along Y.
    let on_top = app.run("occurrence.copy", json!({"occurrence": first})).unwrap()["occurrence"].as_u64().unwrap();
    let moved = app.run("occurrence.copy", json!({"occurrence": first, "translate": [0, 40, 0]})).unwrap()["occurrence"].as_u64().unwrap();

    // The sketch is drawn at the first copy and at both others.
    let world = app.session.world_state().unwrap();
    let paths: Vec<Vec<u64>> = world.sketch_copies.get(&sketch).expect("the sketch's other placements").iter().map(|c| c.path.clone()).collect();
    assert_eq!(paths, [vec![on_top], vec![moved]]);
    let (at, z) = world.placed_sketch_point(sketch, &[moved], "q").unwrap();
    assert!(at.dist(Vec3::new(35.0, 45.0, 10.0)) < 1e-9 && z.dist(Vec3::Z) < 1e-9, "{at:?} {z:?}");

    // A pick of the sketch where it is edited holds the first copy; one on the copy on top of it,
    // at the same place, holds that copy.
    let own = snap_of(&app.session, &Sel::SketchPoint { id: format!("{sketch}:q") }).unwrap();
    assert_eq!(own.param["occurrence"], first);
    let top = snap_of(&app.session, &Sel::PlacedSketchPoint { sketch, id: "q".into(), path: vec![on_top] }).unwrap();
    assert!(top.at.dist(Vec3::new(35.0, 5.0, 10.0)) < 1e-9, "{top:?}");
    assert_eq!((top.param["occurrence"].clone(), top.param["path"].clone()), (json!(on_top), json!([on_top])));

    // In a joint's origin input the view picks the point on the moved copy, where it is drawn.
    app.start("joint.create");
    let proj = crate::viewport::projection(&app, egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0)));
    let screen = proj.to_screen(Vec3::new(35.0, 45.0, 10.0)).unwrap();
    let hits = crate::viewport::pick(&app, &proj, screen);
    let Some(crate::viewport::Hit::PlacedSketchPoint { path, .. }) = hits.first() else { panic!("the copy's point is picked: {hits:?}") };
    assert_eq!(*path, [moved]);
    let pick = app.dialog.as_ref().unwrap().candidate(&app.session, &hits[0]).expect("the joint's origin takes it");
    assert_eq!(pick, Sel::PlacedSketchPoint { sketch, id: "q".into(), path: vec![moved] });

    // And the joint it makes moves that copy, the point onto the world origin, and no other copy.
    let mut d = app.dialog.clone().unwrap();
    d.pick(&app.session, Sel::Vertex { body: String::new(), point: Vec3::ZERO });
    d.pick(&app.session, pick);
    for (id, p) in apply_commands(&app, &d).unwrap() {
        app.run(&id, p).unwrap();
    }
    assert_eq!(app.session.doc.assembly.joints.len(), 1);
    let transform = |o: u64| app.session.doc.occurrences.iter().find(|x| x.id == o).unwrap().transform;
    let q = solidcraft_engine::doc::apply_point(&transform(moved), Vec3::new(35.0, 5.0, 10.0));
    assert!(q.dist(Vec3::ZERO) < 1e-6, "the moved copy's point is on the origin: {q:?}");
    for o in [first, on_top] {
        assert!(solidcraft_engine::doc::is_identity(&transform(o)), "copy {o} stays");
    }

    // Edited at the moved copy, the sketch is drawn there, and at the two others as copies.
    app.session.execute("component.activate", &json!({"component": part, "occurrence": moved, "path": [moved]})).unwrap();
    let world = app.session.world_state().unwrap();
    let paths: Vec<Vec<u64>> = world.sketch_copies.get(&sketch).unwrap().iter().map(|c| c.path.clone()).collect();
    assert_eq!(paths, [vec![first], vec![on_top]]);
    let drawn = world.sketch(sketch).unwrap();
    let q = drawn.plane.to_world(drawn.sketch.point(drawn.sketch.resolve_point("q").unwrap()).unwrap());
    assert!(q.dist(Vec3::ZERO) < 1e-6, "{q:?}");
    let (at, _) = world.placed_sketch_point(sketch, &[first], "q").unwrap();
    assert!(at.dist(Vec3::new(35.0, 5.0, 10.0)) < 1e-6, "{at:?}");
}

/// Snapping a joint origin to a sketch circle's centre in the UI stores a persistent
/// `Snap::SketchPoint` reference rather than baking a static world point, so the joined
/// component follows parameter changes (#21815).
#[test]
fn joint_snapped_to_sketch_circle_center_follows_parameter_change() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    app.run("parameters.add", json!({"name": "h", "expression": "100", "unit": "mm"})).unwrap();
    app.run("component.create", json!({"name": "Post", "parent": "root", "activate": true, "grounded": true})).unwrap();
    app.run(
        "solid.box",
        json!({"length": 20, "width": 20, "height": "h", "corner": [0, 0, 0], "operation": "new", "body_name": "PostBody", "name": "PostBox"}),
    )
    .unwrap();
    app.run("sketch.create", json!({"plane": "YZ", "offset": 20, "name": "HoleSketch"})).unwrap();
    app.run("sketch.circle.center", json!({"center": [10, 90], "radius": 3})).unwrap();
    app.run("sketch.dimension", json!({"entities": ["c1"], "type": "diameter", "value": "6"})).unwrap();
    app.run("sketch.dimension", json!({"entities": ["origin", "c1.center"], "type": "horizontal", "value": "10"})).unwrap();
    app.run("sketch.dimension", json!({"entities": ["origin", "c1.center"], "type": "vertical", "value": "h - 10"})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    app.run("component.create", json!({"name": "Beam", "parent": "root", "activate": true, "grounded": false})).unwrap();
    app.run(
        "solid.box",
        json!({"length": 50, "width": 20, "height": 20, "corner": [20, 0, 80], "operation": "new", "body_name": "BeamBody", "name": "BeamBox"}),
    )
    .unwrap();
    app.run("component.activate", json!({"component": 0})).unwrap();

    let sketch = app.session.doc.find_feature("HoleSketch").unwrap().id;
    let snap = snap_of(&app.session, &Sel::SketchPoint { id: format!("{sketch}:c1.center") }).unwrap();
    assert_eq!(snap.param["sketch"], json!(sketch));
    assert_eq!(snap.param["point"], json!("c1.center"));

    let beam_face = {
        let st = app.session.world_state().unwrap();
        let b = st.body("BeamBody").expect("BeamBody");
        let faces = b.joint_faces().unwrap();
        let f = faces.iter().find(|f| f.centroid.dist(Vec3::new(20.0, 10.0, 90.0)) < 1e-6).expect("Beam -X face");
        Sel::Face { body: "BeamBody".into(), index: f.index, point: f.centroid }
    };
    app.start("joint.create");
    let mut d = app.dialog.clone().unwrap();
    d.pick(&app.session, Sel::SketchPoint { id: format!("{sketch}:c1.center") });
    d.pick(&app.session, beam_face);
    for (id, p) in apply_commands(&app, &d).unwrap() {
        app.run(&id, p).unwrap();
    }
    assert_eq!(app.session.doc.assembly.joints.len(), 1);
    assert!(
        matches!(&app.session.doc.assembly.joints[0].a.snap, solidcraft_engine::doc::joints::Snap::SketchPoint { sketch: s, point, .. } if *s == sketch && point == "c1.center"),
        "{:?}",
        app.session.doc.assembly.joints[0].a.snap
    );

    // Changing h from 100 mm to 60 mm moves c1.center to [20, 10, 50] and pulls Beam:1 down by 40 mm.
    app.run("parameters.change", json!({"name": "h", "expression": "60"})).unwrap();
    let beam_occ = app.session.doc.occurrences.iter().find(|o| o.name == "Beam:1").unwrap().id;
    let t = solidcraft_engine::doc::joints::occurrence_world(&app.session.doc, beam_occ);
    let com = solidcraft_engine::doc::apply_point(&t, Vec3::new(45.0, 10.0, 90.0));
    assert!(com.dist(Vec3::new(45.0, 10.0, 50.0)) < 1e-6, "Beam:1 COM should follow h -> 60 mm: {com:?}");

    // Nonzero lateral offsets (Offset X / Offset Y) must also keep the persistent sketch reference.
    app.run("joint.delete", json!({"joint": app.session.doc.assembly.joints[0].id})).unwrap();
    app.run("parameters.change", json!({"name": "h", "expression": "100"})).unwrap();
    let beam_face2 = {
        let st = app.session.world_state().unwrap();
        let b = st.body("BeamBody").expect("BeamBody");
        let faces = b.joint_faces().unwrap();
        let f = faces.iter().find(|f| f.plane_normal.is_some_and(|n| n.x < -0.9)).expect("Beam -X face");
        Sel::Face { body: "BeamBody".into(), index: f.index, point: f.centroid }
    };
    app.start("joint.create");
    let mut d = app.dialog.clone().unwrap();
    d.pick(&app.session, Sel::SketchPoint { id: format!("{sketch}:c1.center") });
    d.pick(&app.session, beam_face2);
    if let crate::dialogs::Kind::Assembly(Asm::Joint(f)) = &mut d.kind {
        f.offset[0] = "5".into();
        f.offset[1] = "2".into();
    }
    for (id, p) in apply_commands(&app, &d).unwrap() {
        app.run(&id, p).unwrap();
    }
    assert!(
        matches!(&app.session.doc.assembly.joints[0].a.snap, solidcraft_engine::doc::joints::Snap::SketchPoint { sketch: s, point, .. } if *s == sketch && point == "c1.center"),
        "nonzero lateral offset must keep Snap::SketchPoint: {:?}",
        app.session.doc.assembly.joints[0].a.snap
    );
    let before_t = solidcraft_engine::doc::joints::occurrence_world(&app.session.doc, beam_occ);
    let before_com = solidcraft_engine::doc::apply_point(&before_t, Vec3::new(45.0, 10.0, 90.0));
    app.run("parameters.change", json!({"name": "h", "expression": "60"})).unwrap();
    let after_t = solidcraft_engine::doc::joints::occurrence_world(&app.session.doc, beam_occ);
    let after_com = solidcraft_engine::doc::apply_point(&after_t, Vec3::new(45.0, 10.0, 90.0));
    assert!(
        (after_com - before_com).dist(Vec3::new(0.0, 0.0, -40.0)) < 1e-6,
        "offset sketch joint should follow h -> 60 mm by -40 mm in Z: before={before_com:?}, after={after_com:?}"
    );
}

#[test]
fn revolute_joint_uses_the_picked_straight_edges() {
    let mut app = two_boxes();
    app.start("joint.create");
    let mut d = app.dialog.clone().unwrap();
    for point in [Vec3::new(20.0, 10.0, 10.0), Vec3::new(30.0, 10.0, 10.0)] {
        let edge = edge_sel(&app.session, point).unwrap();
        let snap = snap_of(&app.session, &edge).unwrap();
        assert_eq!(snap.kind, SnapKind::EdgeMid);
        assert!(snap.at.dist(point) < 1e-9, "{snap:?}");
        assert!(snap.z.cross(Vec3::Y).len() < 1e-9, "the selected edge runs along Y: {snap:?}");
        d.pick(&app.session, edge);
    }
    if let Kind::Assembly(Asm::Joint(f)) = &mut d.kind {
        f.kind = 1;
        f.fit_limits(&app.session.doc);
    }
    for (id, p) in apply_commands(&app, &d).unwrap() {
        app.run(&id, p).unwrap();
    }
    let a = app.session.doc.find_component("A").unwrap();
    let b = app.session.doc.find_component("B").unwrap();
    let ground = app.session.doc.occurrence_of(a).unwrap().transform;
    let placed = |app: &SolveApp, p| solidcraft_engine::doc::apply_point(&app.session.doc.occurrence_of(b).unwrap().transform, p);
    let ends = [Vec3::new(30.0, 0.0, 10.0), Vec3::new(30.0, 20.0, 10.0)];
    let before = ends.map(|p| placed(&app, p));
    let off_axis = Vec3::new(50.0, 10.0, 10.0);
    let off_before = placed(&app, off_axis);
    let joint = app.session.doc.assembly.joints[0].id;
    app.run("joint.drive", json!({"joint": joint, "values": ["90 deg"]})).unwrap();
    for (p, at) in ends.into_iter().zip(before) {
        assert!(placed(&app, p).dist(at) < 1e-6, "both ends of the hinge edge must stay put");
    }
    assert!((placed(&app, off_axis).dist(off_before) - 20.0 * 2.0_f64.sqrt()).abs() < 1e-6, "the box makes a quarter turn");
    assert_eq!(app.session.doc.occurrence_of(a).unwrap().transform, ground);
}

/// Two arms (a 100 x 20 x `T` plate with a hole 10 mm in from each end), B jointed by its
/// bottom to A's top at a round edge, a straight edge or a corner picked in the dialog: when the
/// arm is made thicker, B sits on A's new top. (These picks were kept as points where they were
/// picked, so B stayed at the old top, sunk into A.)
#[test]
fn arms_jointed_at_edges_and_corners_follow_a_thicker_arm() {
    let picks: [(&str, Vec3, Vec3, bool); 3] = [
        ("round edge", Vec3::new(13.0, 0.0, 5.0), Vec3::new(93.0, 60.0, 0.0), false),
        ("straight edge", Vec3::new(50.0, 10.0, 5.0), Vec3::new(50.0, 70.0, 0.0), false),
        ("corner", Vec3::new(100.0, 10.0, 5.0), Vec3::new(100.0, 70.0, 0.0), true),
    ];
    for (what, pa, pb, corner) in picks {
        let mut s = solidcraft_engine_app::session();
        s.execute("parameters.add", &json!({"name": "T", "expression": "5 mm"})).unwrap();
        s.execute("component.create", &json!({"name": "Arm"})).unwrap();
        s.execute("solid.box", &json!({"length": 100, "width": 20, "height": "T", "corner": [0, -10, 0]})).unwrap();
        for x in [10, 90] {
            s.execute("solid.cylinder", &json!({"diameter": 6, "height": 100, "base": [x, 0, -50], "operation": "cut"})).unwrap();
        }
        s.execute("component.activate", &json!({"component": "root"})).unwrap();
        let mut app = SolveApp::new(s, Services::default());
        let a = occ(&app, "Arm");
        app.run("occurrence.ground", json!({"occurrence": a, "grounded": true})).unwrap();
        let b = app.run("occurrence.copy", json!({"occurrence": a, "translate": [0, 60, 0]})).unwrap()["occurrence"].as_u64().unwrap();
        app.start("joint.create");
        let mut d = app.dialog.clone().unwrap();
        for p in [pa, pb] {
            let edge = edge_sel(&app.session, p).unwrap();
            let sel = match (&edge, corner) {
                (Sel::Edge { body, .. }, true) => Sel::Vertex { body: body.clone(), point: p },
                _ => edge,
            };
            d.pick(&app.session, sel);
        }
        if let Kind::Assembly(Asm::Joint(f)) = &mut d.kind {
            f.kind = 1;
            f.fit_limits(&app.session.doc);
        }
        for (id, p) in apply_commands(&app, &d).unwrap() {
            app.run(&id, p).unwrap();
        }
        let world = |app: &SolveApp, o: u64, p: Vec3| {
            solidcraft_engine::doc::apply_point(&solidcraft_engine::doc::joints::occurrence_world(&app.session.doc, o), p)
        };
        // The spots: a round edge's centre, else the pick; B's in the arm's own coordinates.
        let spot = |p: Vec3| if what == "round edge" { Vec3::new(p.x - 3.0, p.y, p.z) } else { p };
        let (spot_a, spot_b) = (spot(pa), spot(pb) - Vec3::new(0.0, 60.0, 0.0));
        assert!(world(&app, b, spot_b).dist(spot_a) < 1e-6, "{what}: as made, B's spot is at {:?}", world(&app, b, spot_b));
        app.run("parameters.change", json!({"name": "T", "expression": "12 mm"})).unwrap();
        let top = spot_a + Vec3::new(0.0, 0.0, 7.0);
        assert!(world(&app, b, spot_b).dist(top) < 1e-6, "{what}: B's spot is at {:?}, not on A's new top at {top:?}", world(&app, b, spot_b));
    }
}

/// The preview moves B where the joint puts it and plays the motion while animating.
#[test]
fn joint_and_drive_preview_on_the_placed_model() {
    let mut app = two_boxes();
    app.start("joint.create");
    let mut d = app.dialog.clone().unwrap();
    d.pick(&app.session, face_sel(&app.session, Vec3::new(10.0, 10.0, 10.0)).unwrap());
    d.pick(&app.session, face_sel(&app.session, Vec3::new(40.0, 10.0, 0.0)).unwrap());
    let colors = crate::preview::Colors {
        body: [1, 1, 1, 255],
        added: [2, 2, 2, 255],
        new_body: [2, 2, 2, 255],
        removed: [3, 3, 3, 100],
        lost: [5, 5, 5, 100],
        selected: [7, 7, 7, 255],
        mirrored: [6, 6, 6, 100],
        edge: [0, 0, 0, 255],
        ghost: true,
        tint_new: true,
        cut_tint: true,
        replaced_ghost: true,
        glass_new: false,
        style: 0,
        wire_edge: [0, 0, 0, 255],
        hidden_edge: [0, 0, 0, 255],
    };
    let cmds = preview_commands(&app, &d).unwrap();
    let b = world_preview(&app.session, &cmds, colors).unwrap().unwrap();
    assert_eq!(b.replaced, vec!["Body2".to_string()], "B moves");
    assert!(app.session.doc.assembly.joints.is_empty(), "the preview changes nothing");
    if let Kind::Assembly(Asm::Joint(f)) = &mut d.kind {
        f.kind = 1;
        f.animate = true;
        f.phase = 0.25;
    }
    let cmds = preview_commands(&app, &d).unwrap();
    assert_eq!(cmds[0].1["values"], json!(["90 deg"]), "a quarter turn into the animation");
    assert!(apply_commands(&app, &d).unwrap()[0].1.get("values").is_none(), "OK makes the joint at rest");
    // Drive: the dialog's value turns the joint, the preview shows it.
    for (id, p) in apply_commands(&app, &d).unwrap() {
        app.run(&id, p).unwrap();
    }
    app.start("joint.drive");
    let mut d = app.dialog.clone().unwrap();
    if let Kind::Assembly(Asm::Drive { values, .. }) = &mut d.kind {
        assert_eq!(values, &vec!["0 deg".to_string()]);
        values[0] = "30 deg".into();
    }
    let cmds = apply_commands(&app, &d).unwrap();
    assert_eq!(cmds[0].0, "joint.drive");
    let b = world_preview(&app.session, &cmds, colors).unwrap().unwrap();
    assert_eq!(b.replaced, vec!["Body2".to_string()]);
    // The moved part's old place is the ghost, unless Show ghost is off (#5905).
    assert!(!b.scene.ghost.is_empty());
    let hidden = world_preview(&app.session, &cmds, crate::preview::Colors { ghost: false, ..colors }).unwrap().unwrap();
    assert!(hidden.scene.ghost.is_empty());
    assert_eq!(hidden.replaced, b.replaced, "the moved part is still shown where it goes");
    assert_eq!(hidden.scene.tris, b.scene.tris);
    // Features preview as before while nothing is placed away from its frame, and on the
    // placed model once something is (B moved by its joint).
    assert!(world_preview(&two_boxes().session, &[("solid.extrude".into(), json!({}))], colors).is_none());
    assert!(world_preview(&app.session, &[("solid.extrude".into(), json!({}))], colors).is_some());
}

/// Edit Joint changes type, alignment and limits of the joint in place.
#[test]
fn edit_joint_runs_edit_and_limits() {
    let mut app = two_boxes();
    let (a, b) = (occ(&app, "A"), occ(&app, "B"));
    app.run("joint.create", json!({"type": "slider", "a": {"occurrence": a, "face": [10, 10, 10]}, "b": {"occurrence": b, "face": [40, 10, 0]}}))
        .unwrap();
    let id = app.session.doc.assembly.joints[0].id;
    let mut d = edit_joint(&app, id).unwrap();
    assert_eq!(d.inputs.len(), 4, "primary sides remain first, followed by optional alignments");
    if let Kind::Assembly(Asm::Joint(f)) = &mut d.kind {
        assert_eq!(TYPES[f.kind], "slider");
        f.limits[0] = (true, "0 mm".into(), "15 mm".into());
        f.offset[2] = "2 mm".into();
    }
    let c = apply_commands(&app, &d).unwrap();
    assert_eq!(c.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["joint.edit", "joint.limits"]);
    for (id, p) in c {
        app.run(&id, p).unwrap();
    }
    let j = &app.session.doc.assembly.joints[0];
    assert_eq!(j.limits[0], Some((0.0, 15.0)));
    assert!((j.offset - 2.0).abs() < 1e-12);
}

/// Edit Joint's Name shows the automatic name of the type picked, and OK gives it to the joint; a
/// name typed in the field, or given to the joint before, stays (#36080).
#[test]
fn edit_joint_shows_and_applies_the_automatic_name_of_the_picked_type() {
    let mut app = two_boxes();
    let (a, b) = (occ(&app, "A"), occ(&app, "B"));
    app.run("joint.create", json!({"type": "rigid", "a": {"occurrence": a, "face": [10, 10, 10]}, "b": {"occurrence": b, "face": [40, 10, 0]}}))
        .unwrap();
    let id = app.session.doc.assembly.joints[0].id;
    // A deleted joint left the first number free: back at its own type, the joint keeps its own.
    app.run("joint.edit", json!({"joint": id, "name": "Rigid Joint3"})).unwrap();
    let at = |name: &str| TYPES.iter().position(|t| *t == name).unwrap();
    let mut d = edit_joint(&app, id).unwrap();
    let Kind::Assembly(Asm::Joint(f)) = &mut d.kind else { panic!("Edit Joint") };
    let doc = &app.session.doc;
    for (kind, name) in
        [("slider", "Slider Joint1"), ("rigid", "Rigid Joint3"), ("pin_slot", "Pin_slot Joint1"), ("cylindrical", "Cylindrical Joint1")]
    {
        f.select_kind(at(kind), doc);
        assert_eq!(f.name, name);
    }
    let mut typed = f.clone();
    typed.name = "Piston".into();
    typed.select_kind(at("slider"), doc);
    assert_eq!(typed.name, "Piston");
    // Left empty, the field hints at the name OK gives.
    typed.name.clear();
    assert_eq!(typed.unnamed(doc), "Slider Joint1");
    typed.select_kind(at("rigid"), doc);
    assert_eq!(typed.unnamed(doc), "Rigid Joint3");
    // Another joint takes the name shown while the dialog is open: OK gives the next one.
    let mut other = app.session.doc.assembly.joints[0].clone();
    (other.id, other.name, other.suppressed) = (id + 1000, "Cylindrical Joint1".into(), true);
    app.session.doc_mut().assembly.joints.push(other);
    for (id, p) in apply_commands(&app, &d).unwrap() {
        app.run(&id, p).unwrap();
    }
    let j = &app.session.doc.assembly.joints[0];
    assert_eq!((j.kind, j.name.as_str()), (JointKind::Cylindrical, "Cylindrical Joint2"));

    app.run("joint.edit", json!({"joint": id, "name": "Piston"})).unwrap();
    let mut d = edit_joint(&app, id).unwrap();
    let Kind::Assembly(Asm::Joint(f)) = &mut d.kind else { panic!("Edit Joint") };
    f.select_kind(at("slider"), &app.session.doc);
    assert_eq!(f.name, "Piston");
    f.name.clear();
    assert_eq!(f.unnamed(&app.session.doc), "Piston");
}

/// Edit Joint sends the joint's name with every edit: a joint whose own name is over 128
/// characters (joint.create takes any) can still be edited from the dialog, its name kept.
#[test]
fn edit_joint_edits_a_joint_with_a_long_name() {
    let mut app = two_boxes();
    let (a, b) = (occ(&app, "A"), occ(&app, "B"));
    let long = "x".repeat(200);
    app.run(
        "joint.create",
        json!({"type": "slider", "name": long, "a": {"occurrence": a, "face": [10, 10, 10]}, "b": {"occurrence": b, "face": [40, 10, 0]}}),
    )
    .unwrap();
    let id = app.session.doc.assembly.joints[0].id;
    let mut d = edit_joint(&app, id).unwrap();
    if let Kind::Assembly(Asm::Joint(f)) = &mut d.kind {
        f.offset[2] = "2 mm".into();
    }
    let c = apply_commands(&app, &d).unwrap();
    assert!(c.iter().any(|(id, p)| id == "joint.edit" && p["name"] == json!(long)), "the dialog sends the name: {c:?}");
    for (id, p) in c {
        app.run(&id, p).unwrap();
    }
    let j = &app.session.doc.assembly.joints[0];
    assert!((j.offset - 2.0).abs() < 1e-12, "the edit went through");
    assert_eq!(j.name, long);
}

/// An old edge pick saved as point/z keeps its face-normal axis when reopened and edited.
#[test]
fn editing_a_saved_joint_keeps_its_explicit_axis() {
    let mut app = two_boxes();
    app.run(
        "joint.create",
        json!({"type": "revolute",
        "a": {"occurrence": occ(&app, "A"), "point": [20, 10, 10], "z": [0, 0, 1]},
        "b": {"occurrence": occ(&app, "B"), "point": [30, 10, 10], "z": [0, 0, 1]}}),
    )
    .unwrap();
    let joint = app.session.doc.assembly.joints[0].clone();
    let saved = app.session.doc.to_json();
    app = SolveApp::new(Session::new(solidcraft_engine::doc::format::read(&saved).unwrap()), Services::default());
    let mut d = edit_joint(&app, joint.id).unwrap();
    if let Kind::Assembly(Asm::Joint(f)) = &mut d.kind {
        f.flip = true;
    }
    for (id, p) in apply_commands(&app, &d).unwrap() {
        app.run(&id, p).unwrap();
    }
    let edited = &app.session.doc.assembly.joints[0];
    assert!(edited.flip);
    assert_eq!(edited.a, joint.a);
    assert_eq!(edited.b, joint.b);
}

/// Edit Joint shows an offset typed as an expression as that expression, and OK keeps it; the
/// dialog's plain numbers keep no expression.
#[test]
fn edit_joint_keeps_an_offset_typed_as_an_expression() {
    let mut app = two_boxes();
    let (a, b) = (occ(&app, "A"), occ(&app, "B"));
    app.run("parameters.add", json!({"name": "gap", "expression": "3 mm"})).unwrap();
    let (fa, fb) = (json!({"occurrence": a, "face": [10, 10, 10]}), json!({"occurrence": b, "face": [40, 10, 0]}));
    app.run("joint.create", json!({"type": "rigid", "a": fa, "b": fb, "offset_x": "gap * 2", "offset_y": "-gap", "offset": "gap", "angle": "0 deg"}))
        .unwrap();
    let id = app.session.doc.assembly.joints[0].id;
    let mut d = edit_joint(&app, id).unwrap();
    if let Kind::Assembly(Asm::Joint(f)) = &mut d.kind {
        // A's top face has its frame x along world Y and y along -X: Offset X (world X) is the
        // joint's y and Offset Y is minus its x, each still the expression (#23822).
        assert_eq!(f.offset[0], "-gap");
        assert_eq!(f.offset[1], "-(gap * 2)");
        assert_eq!(f.offset[2], "gap");
        f.flip = true;
    }
    for (id, p) in apply_commands(&app, &d).unwrap() {
        app.run(&id, p).unwrap();
    }
    let j = &app.session.doc.assembly.joints[0];
    assert!(j.flip);
    assert_eq!(
        (j.exprs.offset_x.as_deref(), j.exprs.offset_y.as_deref(), j.exprs.offset.as_deref(), j.exprs.angle.as_deref()),
        (Some("gap * 2"), Some("-gap"), Some("gap"), None)
    );
}

/// Creating a joint on a face with a parameter-backed lateral offset that evaluates to zero keeps
/// the face reference (rather than freezing to a fixed frame) and still follows later changes.
#[test]
fn zero_valued_lateral_offset_expression_keeps_face_reference() {
    let mut app = two_boxes();
    app.run("parameters.add", json!({"name": "dx", "expression": "0 mm"})).unwrap();
    app.start("joint.create");
    let mut d = app.dialog.take().unwrap();
    for point in [Vec3::new(10.0, 10.0, 10.0), Vec3::new(40.0, 10.0, 0.0)] {
        d.pick(&app.session, face_sel(&app.session, point).unwrap());
    }
    let Kind::Assembly(Asm::Joint(f)) = &mut d.kind else { panic!("joint form") };
    f.offset[0] = "dx".into();
    let cmds = apply_commands(&app, &d).unwrap();
    assert!(cmds[0].1["a"].get("face").is_some(), "zero-valued expression keeps face reference: {}", cmds[0].1);
    // Offset X (world X) is the joint's own y on A's top face (#23822).
    assert_eq!((&cmds[0].1["offset_x"], &cmds[0].1["offset_y"]), (&json!(0.0), &json!("dx")));
    for (id, p) in cmds {
        app.run(&id, p).unwrap();
    }
    assert_eq!(app.session.doc.assembly.joints[0].exprs.offset_y.as_deref(), Some("dx"));
    app.run("parameters.change", json!({"name": "dx", "expression": "15 mm"})).unwrap();
    assert_eq!(app.session.doc.assembly.joints[0].offset_xy, [0.0, 15.0]);
}

/// Edit Joint shows both sides pre-filled, each on its own component. OK sends no side while
/// they are as they were; picking one side again sends only that side, and the joint keeps its
/// other side.
#[test]
fn edit_joint_shows_both_sides_and_a_repick_sends_only_that_side() {
    let mut app = two_boxes();
    let (a, b) = (occ(&app, "A"), occ(&app, "B"));
    app.run("joint.create", json!({"type": "rigid", "a": {"occurrence": a, "face": [10, 10, 10]}, "b": {"occurrence": b, "face": [40, 10, 0]}}))
        .unwrap();
    let before = app.session.doc.assembly.joints[0].clone();
    let mut d = edit_joint(&app, before.id).unwrap();
    assert_eq!(d.inputs.len(), 4);
    for (input, occurrence) in d.inputs.iter().zip([a, b]) {
        let Some(Sel::Face { body, .. }) = input.items.first() else { panic!("no side pick: {:?}", input.items) };
        assert_eq!(occurrence_of_body(&app.session, body), Some(occurrence), "{body}");
    }
    let c = apply_commands(&app, &d).unwrap();
    assert!(c[0].1.get("a").is_none() && c[0].1.get("b").is_none(), "{}", c[0].1);
    // B's top face, where B now sits on A: side b alone is picked again, and the angle the
    // dialog opened on is not sent (a side moved turns B as joint.create would).
    d.active = 1;
    d.pick(&app.session, face_sel(&app.session, Vec3::new(10.0, 10.0, 20.0)).unwrap());
    let c = apply_commands(&app, &d).unwrap();
    assert_eq!(c[0].0, "joint.edit");
    assert!(c[0].1.get("a").is_none() && c[0].1.get("angle").is_none(), "{}", c[0].1);
    assert_eq!(c[0].1["b"]["occurrence"], json!(b));
    // An angle the user types is sent.
    if let Kind::Assembly(Asm::Joint(f)) = &mut d.kind {
        f.angle = "45 deg".into();
    }
    let c = apply_commands(&app, &d).unwrap();
    assert_eq!(c[0].1["angle"], json!("45 deg"), "{}", c[0].1);
    for (id, p) in c {
        app.run(&id, p).unwrap();
    }
    assert!((app.session.doc.assembly.joints[0].angle.to_degrees() - 45.0).abs() < 1e-9);
    let after = app.session.doc.assembly.joints[0].clone();
    assert_eq!(after.a, before.a);
    assert_eq!(after.b.occurrence, b);
    assert_ne!(after.b, before.b);
}

/// A joint whose side can't be found any more says so in Edit Joint: that the joint is in error,
/// why, and which side to pick again (#32614). The line goes once that side is picked again, and
/// a joint that holds shows none.
#[test]
fn edit_joint_names_the_side_of_a_joint_in_error_until_it_is_picked_again() {
    for lost in ["A", "B"] {
        let mut h = crate::scenario::Harness::new();
        *h.app = two_boxes();
        h.app.home.open = false;
        // Each part gets a pad of its own, and the hinge stands on the pads.
        for (part, corner) in [("A", [2, 2, 9]), ("B", [32, 2, -2])] {
            h.app.run("component.activate", json!({"component": part})).unwrap();
            let pad = json!({"length": 6, "width": 6, "height": 3, "corner": corner, "operation": "join", "name": format!("Pad {part}")});
            h.app.run("solid.box", pad).unwrap();
        }
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        let (a, b) = (occ(&h.app, "A"), occ(&h.app, "B"));
        let hinge = json!({"type": "revolute", "name": "Hinge",
            "a": {"occurrence": a, "face": [5, 5, 12]}, "b": {"occurrence": b, "face": [35, 5, -2]}});
        h.app.run("joint.create", hinge).unwrap();
        let id = h.app.session.doc.assembly.joints[0].id;
        let errors = |h: &crate::scenario::Harness| -> Vec<String> {
            harness_text(h).into_iter().filter(|t| t.starts_with("Hinge is in error") || t.starts_with("Hinge doesn't hold")).collect()
        };
        h.app.dialog = edit_joint(&h.app, id);
        h.settle();
        assert_eq!(errors(&h), [""; 0], "the joint holds");

        h.app.dialog = None;
        h.app.run("timeline.suppress", json!({"feature": format!("Pad {lost}")})).unwrap();
        h.app.dialog = edit_joint(&h.app, id);
        h.settle();
        let shown = errors(&h);
        let (side, other) = if lost == "A" { ("Component 1", "Component 2") } else { ("Component 2", "Component 1") };
        let [line] = shown.as_slice() else { panic!("one line for the lost side on {lost}: {shown:?}") };
        assert!(line.contains(&format!("Pick {side} again")) && !line.contains(other), "{line}");
        assert!(line.contains("no longer exists"), "it says why: {line}");

        // The face that is there now, picked where the dialog shows the side.
        let z = if lost == "A" { 10.0 } else { 14.0 };
        let face = face_sel(&h.app.session, Vec3::new(5.0, 5.0, z)).unwrap();
        let Sel::Face { body, .. } = &face else { panic!("{face:?}") };
        assert_eq!(occurrence_of_body(&h.app.session, body), Some(occ(&h.app, lost)), "{face:?}");
        let mut d = h.app.dialog.take().unwrap();
        d.active = usize::from(lost == "B");
        d.pick(&h.app.session, face);
        h.app.dialog = Some(d);
        h.settle();
        assert_eq!(errors(&h), [""; 0], "{side} is picked again");
        for (id, p) in apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap() {
            h.app.run(&id, p).unwrap();
        }
        assert!(h.app.session.joint_issues().is_empty(), "{:?}", h.app.session.joint_issues());
    }
}

/// A side whose alignment face is gone names that alignment, not the component, which is still
/// found (#32614). Another face for the component leaves the line, as the joint still has the lost
/// alignment; another alignment, or none, takes it away, and the joint holds again.
#[test]
fn edit_joint_names_a_lost_alignment_until_it_is_picked_again_or_cleared() {
    let mut h = crate::scenario::Harness::new();
    *h.app = two_boxes();
    h.app.home.open = false;
    // Too short for the whole form: the preview's own refusal, last in it, must not scroll the
    // line out of view.
    h.call("ui.resize", json!({"width": 1280, "height": 720}));
    h.app.run("component.activate", json!({"component": "A"})).unwrap();
    h.app.run("solid.box", json!({"length": 6, "width": 6, "height": 3, "corner": [2, 2, 9], "operation": "join", "name": "Pad"})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app.start("joint.create");
    let mut d = h.app.dialog.take().unwrap();
    // The top of A and the bottom of B, then B's side and the side of A's pad as alignments.
    for p in [Vec3::new(15.0, 15.0, 10.0), Vec3::new(40.0, 10.0, 0.0), Vec3::new(40.0, 20.0, 5.0), Vec3::new(8.0, 5.0, 11.5)] {
        d.pick(&h.app.session, face_sel(&h.app.session, p).unwrap());
    }
    for (id, p) in apply_commands(&h.app, &d).unwrap() {
        h.app.run(&id, p).unwrap();
    }
    let id = h.app.session.doc.assembly.joints[0].id;
    // The line must be inside the dialog's visible fields, not only drawn: the text is collected
    // whether or not it is scrolled out of view.
    let in_view = |when: &str| {
        let viewport = crate::scenario::rect_of("dialog:body:viewport").expect("the dialog's fields");
        let line = crate::scenario::rect_of("dialog:joint_error_0").expect("the line");
        assert!(viewport.contains_rect(line), "{when}: {line:?} out of {viewport:?}");
    };
    // Edit Joint open and scrolled to its end when the alignment is lost: the line, above, is
    // brought into view.
    h.app.dialog = edit_joint(&h.app, id);
    h.settle();
    let viewport = crate::scenario::rect_of("dialog:body:viewport").expect("the dialog's fields");
    h.call("ui.scroll", json!({"x": viewport.center().x, "y": viewport.center().y, "delta": -100_000}));
    h.frames(40);
    assert!(crate::scenario::count_of("dialog:body:scroll_y").is_some_and(|y| y > 0.0), "the form is taller than the dialog");
    h.app.run("timeline.suppress", json!({"feature": "Pad"})).unwrap();
    assert!(h.app.session.joint_issues().errors.contains_key(&id), "the lost alignment leaves the joint out");
    h.settle();
    h.frames(30);
    in_view("lost while open and scrolled down");
    let errors = |h: &crate::scenario::Harness| -> Vec<String> { harness_text(h).into_iter().filter(|t| t.contains(" is in error")).collect() };
    let names_the_alignment = |shown: Vec<String>, when: &str| {
        let [line] = shown.as_slice() else { panic!("{when}: one line: {shown:?}") };
        assert!(line.contains("Pick Alignment") && !line.contains("Component"), "{when}: {line}");
        in_view(when);
    };
    // Open Edit Joint, then change it with `change`, which gets the row A's alignment is in.
    let open = |h: &mut crate::scenario::Harness, change: &dyn Fn(&Session, &mut Dialog, usize)| {
        h.app.dialog = None;
        h.settle();
        h.app.dialog = edit_joint(&h.app, id);
        h.settle();
        names_the_alignment(errors(h), "opened");
        let mut d = h.app.dialog.take().unwrap();
        let row = (2..4).find(|row| alignment_side(&d.kind, *row) == Some(0)).unwrap();
        change(&h.app.session, &mut d, row);
        h.app.dialog = Some(d);
        h.settle();
    };
    open(&mut h, &|s, d, _| {
        d.active = 0;
        d.pick(s, face_sel(s, Vec3::new(0.0, 10.0, 5.0)).unwrap());
    });
    names_the_alignment(errors(&h), "another face of A");
    let fixes: [&dyn Fn(&Session, &mut Dialog, usize); 2] = [&|_, d, row| clear_alignment(&mut d.kind, row), &|s, d, row| {
        d.active = row;
        d.pick(s, face_sel(s, Vec3::new(20.0, 10.0, 5.0)).unwrap());
    }];
    for (i, fix) in fixes.into_iter().enumerate() {
        open(&mut h, fix);
        assert_eq!(errors(&h), [""; 0], "fix {i}");
        for (id, p) in apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap() {
            h.app.run(&id, p).unwrap();
        }
        assert!(h.app.session.joint_issues().is_empty(), "fix {i}: {:?}", h.app.session.joint_issues());
        h.app.dialog = None;
        h.app.run("edit.undo", json!({})).unwrap();
    }
}

/// An alignment the joint has can be picked again in its row, also the second one on its own and
/// when neither part is held: Edit Joint asks for it when it is lost (#32614).
#[test]
fn edit_joint_lets_a_saved_alignment_be_picked_again_in_its_row() {
    for free in [false, true] {
        let mut app = two_boxes();
        let (a, b) = (occ(&app, "A"), occ(&app, "B"));
        if free {
            app.run("occurrence.ground", json!({"occurrence": a, "grounded": false})).unwrap();
            app.run("occurrence.ground", json!({"occurrence": b, "grounded": false})).unwrap();
        }
        let side = face_sel(&app.session, Vec3::new(20.0, 10.0, 5.0)).unwrap();
        let alignment = alignment_pick(&app.session, &side, false).unwrap();
        let joint = json!({"type": "rigid", "a": {"occurrence": a, "face": [10, 10, 10]}, "b": {"occurrence": b, "face": [40, 10, 0]},
            "a_alignment": alignment});
        app.run("joint.create", joint).unwrap();
        app.dialog = edit_joint(&app, app.session.doc.assembly.joints[0].id);
        update_alignment_order(&mut app);
        let d = app.dialog.as_ref().unwrap();
        let row = (2..4).find(|row| alignment_side(&d.kind, *row) == Some(0)).unwrap();
        assert!(alignment_input_available(d, row), "free {free}: the row of the saved alignment");
    }
}

/// A side lost while an offset is half typed is named at once, though the preview waits for the
/// offset to be finished (#32614).
#[test]
fn edit_joint_names_a_side_lost_while_an_offset_is_half_typed() {
    let mut h = crate::scenario::Harness::new();
    *h.app = two_boxes();
    h.app.home.open = false;
    h.app.run("component.activate", json!({"component": "B"})).unwrap();
    h.app.run("solid.box", json!({"length": 6, "width": 6, "height": 3, "corner": [32, 2, -2], "operation": "join", "name": "Pad"})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    let (a, b) = (occ(&h.app, "A"), occ(&h.app, "B"));
    let glue = json!({"type": "rigid", "name": "Glue", "a": {"occurrence": a, "face": [10, 10, 10]}, "b": {"occurrence": b, "face": [35, 5, -2]}});
    h.app.run("joint.create", glue).unwrap();
    h.app.dialog = edit_joint(&h.app, h.app.session.doc.assembly.joints[0].id);
    h.settle();
    h.step(&json!({"click":{"handle":"dialog:Offset Y"}})).unwrap();
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"-"})).unwrap();
    h.frames(3);
    assert!(pending_offset(&h.app, &h.ctx));
    h.app.run("timeline.suppress", json!({"feature": "Pad"})).unwrap();
    h.frames(3);
    assert!(pending_offset(&h.app, &h.ctx), "the offset is still half typed");
    let text = harness_text(&h);
    assert!(text.iter().any(|t| t.starts_with("Glue is in error. Pick Component 2 again")), "{text:?}");
}

/// A joint in error over something other than a side (here an offset whose parameter is gone)
/// gives the solver's reason and asks for no pick (#32614).
#[test]
fn edit_joint_says_why_a_joint_is_in_error_when_both_sides_are_found() {
    let mut h = crate::scenario::Harness::new();
    *h.app = two_boxes();
    h.app.home.open = false;
    let (a, b) = (occ(&h.app, "A"), occ(&h.app, "B"));
    let glue = json!({"type": "rigid", "name": "Glue", "a": {"occurrence": a, "face": [10, 10, 10]}, "b": {"occurrence": b, "face": [40, 10, 0]}});
    h.app.run("joint.create", glue).unwrap();
    h.app.session.doc_mut().assembly.joints[0].exprs.offset = Some("gone * 2".into());
    h.app.session.refresh();
    let id = h.app.session.doc.assembly.joints[0].id;
    let why = h.app.session.joint_issues().errors.get(&id).cloned().expect("the solve leaves the joint out");
    h.app.dialog = edit_joint(&h.app, id);
    h.settle();
    let text = harness_text(&h);
    assert!(text.contains(&format!("Glue doesn't hold: {why}")), "{text:?}");
    assert!(!text.iter().any(|t| t.starts_with("Glue is in error")), "{text:?}");
}

/// Point and frame origins have no face pick, but Edit Joint must still identify their
/// components (#7749). Showing those components must not replace either stored origin.
#[test]
fn edit_joint_shows_components_for_point_and_frame_origins() {
    for command in ["joint.create", "joint.as_built", "joint.rigid_group"] {
        let mut app = two_boxes();
        let (a, b) = (occ(&app, "A"), occ(&app, "B"));
        let params = match command {
            "joint.create" => json!({"type": "rigid", "flip": true,
                "a": {"occurrence": a, "point": [10, 10, 10], "z": [0, 0, 1]},
                "b": {"occurrence": b, "point": [40, 10, 10], "z": [0, 0, 1]}}),
            "joint.as_built" => json!({"type": "rigid", "a": a, "b": b}),
            _ => json!({"occurrences": [a, b]}),
        };
        app.run(command, params).unwrap();
        let before = app.session.doc.assembly.joints[0].clone();
        let mut d = edit_joint(&app, before.id).unwrap();
        for (input, (id, name)) in d.inputs.iter().zip([(a, "A:1"), (b, "B:1")]) {
            let item = input.items.first().expect("the stored component is shown");
            assert_eq!(item, &Sel::Occurrence { path: vec![id] }, "{command}");
            assert_eq!(crate::dialogs::selection_label(&app.session, app.preferences.origin_plane_names, &d, input, item), name);
        }
        let commands = apply_commands(&app, &d).unwrap();
        assert!(commands[0].1.get("a").is_none() && commands[0].1.get("b").is_none(), "{commands:?}");
        for (id, params) in commands {
            app.run(&id, params).unwrap();
        }
        let after = &app.session.doc.assembly.joints[0];
        assert_eq!((&after.a, &after.b), (&before.a, &before.b), "{command}");

        // Replacing just B with a face still edits only B, preserving A's point/frame.
        let body = app
            .session
            .world_state()
            .unwrap()
            .bodies
            .iter()
            .find(|body| occurrence_of_body(&app.session, &body.name) == Some(b))
            .unwrap()
            .name
            .clone();
        let picked = Sel::Face { body, index: 0, point: Vec3::new(40.0, 10.0, 10.0) };
        d.active = 1;
        d.pick(&app.session, picked);
        let commands = apply_commands(&app, &d).unwrap();
        assert!(commands[0].1.get("a").is_none(), "{commands:?}");
        assert_eq!(commands[0].1["b"]["occurrence"], b);
    }
}

#[test]
fn edit_joint_component_labels_keep_the_nested_instance_and_root() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    let parent = app.run("component.create", json!({"name": "Assembly", "activate": false})).unwrap()["occurrence"].as_u64().unwrap();
    let first =
        app.run("component.create", json!({"name": "Part", "parent": "Assembly", "activate": false})).unwrap()["occurrence"].as_u64().unwrap();
    let second = app.run("occurrence.copy", json!({"occurrence": first})).unwrap()["occurrence"].as_u64().unwrap();
    let origin = |id| json!({"occurrence": id, "frame": {"origin": [0, 0, 0], "z": [0, 0, 1], "x": [1, 0, 0]}});
    app.run("joint.create", json!({"type": "rigid", "flip": true, "a": origin(0), "b": origin(second)})).unwrap();
    let before = app.session.doc.assembly.joints[0].clone();
    let mut d = edit_joint(&app, before.id).unwrap();
    for (input, (path, label)) in d.inputs.iter().zip([(vec![], app.session.doc.name.as_str()), (vec![parent, second], "Part:2")]) {
        let item = input.items.first().expect("the stored component is shown");
        assert_eq!(item, &Sel::Occurrence { path });
        assert_eq!(crate::dialogs::selection_label(&app.session, app.preferences.origin_plane_names, &d, input, item), label);
    }
    for (id, params) in apply_commands(&app, &d).unwrap() {
        app.run(&id, params).unwrap();
    }
    let after = &app.session.doc.assembly.joints[0];
    assert_eq!((&after.a, &after.b), (&before.a, &before.b));
    d.inputs[1].items.clear();
    assert!(apply_commands(&app, &d).is_err(), "clearing a side still requires a replacement origin");
}

/// A side on a hole's wall shows the wall, a cylinder, not the plate's face beside the hole: the
/// face its snap names is the one the pre-fill takes, however near the other face's plane lies.
#[test]
fn a_hole_side_shows_its_wall_not_the_plate_beside_it() {
    let mut s = solidcraft_engine_app::session();
    s.execute("component.create", &json!({"name": "Plate"})).unwrap();
    s.execute("solid.box", &json!({"length": 40, "width": 40, "height": 10, "corner": [0, 0, 0]})).unwrap();
    s.execute("solid.cylinder", &json!({"diameter": 10, "height": 20, "base": [20, 20, -5], "operation": "cut"})).unwrap();
    s.execute("component.create", &json!({"name": "Peg"})).unwrap();
    s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [60, 0, 0]})).unwrap();
    s.execute("component.activate", &json!({"component": "root"})).unwrap();
    let mut app = SolveApp::new(s, Services::default());
    let (plate, peg) = (occ(&app, "Plate"), occ(&app, "Peg"));
    app.run("occurrence.ground", json!({"occurrence": plate, "grounded": true})).unwrap();
    app.run(
        "joint.create",
        json!({"type": "rigid", "a": {"occurrence": plate, "circle": [25, 20, 8]}, "b": {"occurrence": peg, "face": [65, 5, 0]}}),
    )
    .unwrap();
    let joint = app.session.doc.assembly.joints[0].clone();
    assert!(matches!(joint.a.snap, solidcraft_engine::doc::joints::Snap::CircleCenter { face: Some(_), .. }), "{:?}", joint.a.snap);
    let d = edit_joint(&app, joint.id).unwrap();
    let item = d.inputs[0].items.first().unwrap_or_else(|| panic!("no pre-fill for the hole side"));
    let snap = snap_of(&app.session, item).unwrap();
    assert_eq!(snap.kind, SnapKind::CircleCenter, "the pre-fill is the plate's face, not the hole's wall: {item:?}");
}

/// The Joint dialog's frames (glyphs, OK's check, preview, rows) reuse each pick's snap: once
/// measured, they mesh nothing until the world changes, and then the snap follows it.
#[test]
fn a_picked_snap_is_measured_once_not_every_frame() {
    let mut s = solidcraft_engine_app::session();
    s.execute("component.create", &json!({"name": "Plate"})).unwrap();
    s.execute("solid.box", &json!({"length": 40, "width": 40, "height": 10, "corner": [0, 0, 0]})).unwrap();
    s.execute("solid.cylinder", &json!({"diameter": 10, "height": 20, "base": [20, 20, -5], "operation": "cut"})).unwrap();
    s.execute("component.create", &json!({"name": "Peg"})).unwrap();
    s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [60, 0, 0]})).unwrap();
    s.execute("component.activate", &json!({"component": "root"})).unwrap();
    let mut h = crate::scenario::Harness::new();
    *h.app = SolveApp::new(s, Services::default());
    let (plate, peg) = (occ(&h.app, "Plate"), occ(&h.app, "Peg"));
    h.app.run("occurrence.ground", json!({"occurrence": plate, "grounded": true})).unwrap();
    h.app.start("joint.create");
    let mut d = h.app.dialog.clone().unwrap();
    let wall = face_sel(&h.app.session, Vec3::new(25.0, 20.0, 5.0)).unwrap();
    let bottom = face_sel(&h.app.session, Vec3::new(65.0, 5.0, 0.0)).unwrap();
    d.pick(&h.app.session, wall.clone());
    d.pick(&h.app.session, bottom.clone());
    h.app.dialog = Some(d);
    let settle = |h: &mut crate::scenario::Harness| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        h.frames(2);
        while h.app.preview.busy {
            assert!(std::time::Instant::now() < deadline, "the joint preview did not finish");
            std::thread::sleep(std::time::Duration::from_millis(1));
            h.frame();
        }
        h.frames(2);
    };
    settle(&mut h);
    assert!(h.app.preview.active && h.app.preview.error.is_none(), "{:?}", h.app.preview.error);
    let hole = snap_of(&h.app.session, &wall).unwrap();
    assert_eq!(hole.kind, SnapKind::CircleCenter);
    assert!(Vec3::new(hole.at.x, hole.at.y, 0.0).dist(Vec3::new(20.0, 20.0, 0.0)) < 1e-6, "{hole:?}");
    let face = snap_of(&h.app.session, &bottom).unwrap();
    assert!(face.at.dist(Vec3::new(65.0, 5.0, 0.0)) < 1e-9 && face.z.dist(-Vec3::Z) < 1e-9, "{face:?}");
    let cmds = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    let ((), work) = solidcraft_engine::kernel::profile::capture(|| {
        for _ in 0..3 {
            h.frame();
            apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
            preview_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        }
    });
    assert_eq!(work.tessellate_ms, 0.0, "the frames after the picks measured them again: {work:?}");
    assert_eq!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap(), cmds);
    for (sel, fresh) in [(&wall, &hole), (&bottom, &face)] {
        let kept = picked_snap(&h.app, sel).unwrap();
        assert!(kept.at.dist(fresh.at) < 1e-9 && kept.z.dist(fresh.z) < 1e-9 && kept.param == fresh.param, "{kept:?} {fresh:?}");
    }
    // A moved Peg is a new world: its face is measured again where it went.
    h.app.run("occurrence.move", json!({"occurrence": peg, "translate": [0, 30, 0], "capture": false})).unwrap();
    settle(&mut h);
    let moved = picked_snap(&h.app, &bottom).unwrap();
    assert!(moved.at.dist(Vec3::new(65.0, 35.0, 0.0)) < 1e-9, "{moved:?}");
    assert!(picked_snap(&h.app, &wall).unwrap().at.dist(hole.at) < 1e-9, "the grounded Plate stays");
}

/// Make an as-built joint, undo it, and play another one (#43084): the new joint takes an id past
/// the undone one, and that is the joint the preview moves.
#[test]
fn as_built_animation_moves_the_new_joint_after_an_undo() {
    let mut app = two_boxes();
    let play = |app: &mut SolveApp| {
        app.session.selection = vec![Sel::Body { name: "Body1".into() }, Sel::Body { name: "Body2".into() }];
        app.start("joint.as_built");
        let mut d = app.dialog.take().unwrap();
        let Kind::Assembly(Asm::Joint(f)) = &mut d.kind else { panic!("expected joint dialog") };
        f.kind = 1;
        f.animate = true;
        f.phase = 0.25;
        preview_commands(app, &d).unwrap()
    };
    let first = play(&mut app);
    let (made, params) = &first[0];
    app.run(made, params.clone()).unwrap();
    let undone = app.session.doc.assembly.joints[0].id;
    app.run("edit.undo", json!({})).unwrap();
    assert!(app.session.doc.assembly.joints.is_empty());

    let cmds = play(&mut app);
    let mut preview = app.session.scratch();
    for (command, params) in &cmds {
        preview.execute(command, params).unwrap_or_else(|e| panic!("{command} {params}: {e}"));
    }
    let joint = &preview.doc.assembly.joints[0];
    assert!(joint.id > undone, "an undone id is not given out again");
    assert!((joint.values[0] - std::f64::consts::FRAC_PI_2).abs() < 1e-9, "a quarter turn: {:?}", joint.values);
}

#[test]
fn as_built_animation_drives_the_new_shared_id_and_handles_exhaustion() {
    let mut app = two_boxes();
    app.session.doc_mut().next_id = 500;
    app.session.selection = vec![Sel::Body { name: "Body1".into() }, Sel::Body { name: "Body2".into() }];
    app.start("joint.as_built");
    let mut d = app.dialog.take().unwrap();
    let Kind::Assembly(Asm::Joint(f)) = &mut d.kind else { panic!("expected joint dialog") };
    f.kind = 1;
    f.animate = true;
    f.phase = 0.25;
    let cmds = preview_commands(&app, &d).unwrap();
    assert_eq!(cmds[1].0, "joint.drive");
    assert_eq!(cmds[1].1["joint"], 500);
    let mut preview = app.session.scratch();
    for (command, params) in &cmds {
        preview.execute(command, params).unwrap();
    }
    let joint = &preview.doc.assembly.joints[0];
    assert_eq!(joint.id, 500);
    assert!((joint.values[0] - std::f64::consts::FRAC_PI_2).abs() < 1e-9);
    assert_eq!(app.session.doc.next_id, 500, "a preview must not reserve live ids");

    app.session.doc_mut().next_id = u64::MAX;
    let cmds = preview_commands(&app, &d).unwrap();
    let result = app.session.scratch().execute(&cmds[0].0, &cmds[0].1);
    assert!(result.is_err() && !matches!(result, Err(solidcraft_engine::EngineError::Internal(..))), "{result:?}");

    // A programmatic document can also contain the largest possible joint id. The old
    // preview added one to that id without checking, before the engine's panic guard.
    let mut largest = joint.clone();
    largest.id = u64::MAX;
    app.session.doc_mut().assembly.joints.push(largest);
    let cmds = preview_commands(&app, &d).unwrap();
    assert_eq!(cmds.len(), 1, "an exhausted preview must not invent a drive target");
    let result = app.session.scratch().execute(&cmds[0].0, &cmds[0].1);
    assert!(result.is_err() && !matches!(result, Err(solidcraft_engine::EngineError::Internal(..))), "{result:?}");
}

/// #41247: a joint plays while a minimum above the maximum is typed. The refusal stays on screen
/// instead of coming and going with every step of the motion, and the joint plays on once the
/// limits are right.
#[test]
fn a_playing_joint_stands_still_while_its_limits_are_refused() {
    fn form(h: &mut crate::scenario::Harness) -> &mut JointForm {
        match &mut h.app.dialog.as_mut().unwrap().kind {
            Kind::Assembly(Asm::Joint(f)) => f,
            other => panic!("expected a joint dialog, not {other:?}"),
        }
    }
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.session = std::mem::take(&mut two_boxes().session);
    h.app.session.selection = vec![Sel::Body { name: "Body1".into() }, Sel::Body { name: "Body2".into() }];
    h.app.start("joint.as_built");
    form(&mut h).kind = 1;
    h.frames(2);
    form(&mut h).animate = true;
    // The steps of a second of frames, and in how many of them a refusal shows.
    let watch = |h: &mut crate::scenario::Harness| {
        let (mut steps, mut refused) = (std::collections::BTreeSet::new(), 0);
        for _ in 0..60 {
            h.frames_after_preview(1);
            steps.insert((form(h).phase * 48.0).round() as i64);
            refused += usize::from(h.app.preview.error.is_some());
        }
        (steps.len(), refused)
    };
    let (steps, refused) = watch(&mut h);
    assert!(steps > 10 && refused == 0, "it plays: {steps} steps, refused in {refused} frames");
    form(&mut h).limits[0] = (true, "180 deg".into(), "90 deg".into());
    h.frames_after_preview(4);
    let error = h.app.preview.error.clone().expect("a minimum above the maximum is refused");
    assert!(error.contains("minimum"), "{error}");
    assert_eq!(watch(&mut h), (1, 60), "one step, its refusal shown in every frame");
    form(&mut h).limits[0].2 = "270 deg".into();
    h.frames_after_preview(4);
    let (steps, refused) = watch(&mut h);
    assert!(steps > 10 && refused == 0, "it plays on: {steps} steps, refused in {refused} frames");
}

/// Two boxes as separate bodies of the design (Body1, Body2), no component, and the New Component
/// window opened on `picked` with the Name `name` and Activate `activate`.
fn new_component_window(picked: &[&str], name: &str, activate: bool) -> (SolveApp, crate::dialogs::Dialog) {
    let mut app = SolveApp::new(Session::default(), Services::default());
    for x in [0, 40] {
        app.run("solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [x, 0, 0], "operation": "new"})).unwrap();
    }
    app.session.selection = picked.iter().map(|body| Sel::Body { name: body.to_string() }).collect();
    app.start("component.create");
    let mut d = app.dialog.take().unwrap();
    let Kind::Assembly(Asm::NewComponent { name: typed, activate: active }) = &mut d.kind else { panic!("expected New Component") };
    *typed = name.into();
    *active = activate;
    (app, d)
}

/// New Component with bodies picked makes ONE component with the typed name, moves the bodies
/// into it and activates it (#21840), as one undo step whose History is one folder named after
/// the component.
#[test]
fn new_component_with_bodies_picked_puts_them_in_one_named_component() {
    let (mut app, d) = new_component_window(&["Body1", "Body2"], "Holder", true);
    let (before, undo) = (app.session.doc.to_json(), app.session.undo.len());
    crate::dialogs::run_dialog(&mut app, &d).unwrap();
    let doc = &app.session.doc;
    assert_eq!(doc.components.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Holder"]);
    let holder = occ(&app, "Holder");
    for body in ["Body1", "Body2"] {
        assert_eq!(occurrence_of_body(&app.session, body), Some(holder), "{body} is in Holder");
    }
    assert_eq!(app.session.active_component, doc.find_component("Holder").unwrap(), "Activate made it active");
    assert_eq!(app.session.undo.len(), undo + 1, "one undo step");
    let folders: Vec<_> = doc.timeline_groups.iter().map(|g| (g.name.as_str(), g.features.len())).collect();
    assert_eq!(folders, [("Holder", 2)], "the two moves are one History folder");

    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(app.session.doc.to_json(), before, "one Undo takes it all back");
    assert_eq!(app.session.active_component, 0);
    app.run("edit.redo", json!({})).unwrap();
    let holder = occ(&app, "Holder");
    for body in ["Body1", "Body2"] {
        assert_eq!(occurrence_of_body(&app.session, body), Some(holder), "Redo puts {body} back in Holder");
    }
}

/// With the default name and Activate off, one picked body goes into a new component that is not
/// made active, and its move is one History item.
#[test]
fn new_component_with_a_body_picked_and_activate_off_keeps_the_active_component() {
    let (mut app, d) = new_component_window(&["Body2"], "", false);
    let undo = app.session.undo.len();
    crate::dialogs::run_dialog(&mut app, &d).unwrap();
    let doc = &app.session.doc;
    assert_eq!(doc.components.len(), 1, "{:?}", doc.components);
    let made = &doc.components[0].name;
    assert_eq!(made, "Component1", "the default name the window shows");
    assert_eq!(occurrence_of_body(&app.session, "Body2"), Some(occ(&app, made)));
    assert_eq!(occurrence_of_body(&app.session, "Body1"), Some(0), "the body not picked stays in the design");
    assert_eq!(app.session.active_component, 0, "Activate off");
    assert_eq!(app.session.undo.len(), undo + 1);
    assert!(doc.timeline_groups.is_empty(), "one move needs no folder");
}

#[test]
fn new_component_moves_a_body_from_the_picked_nested_placement() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Root"})).unwrap();
    let parent = app.run("component.create", json!({"name": "Assembly", "activate": true})).unwrap()["occurrence"].as_u64().unwrap();
    let child = app.run("component.create", json!({"name": "Part", "activate": true})).unwrap()["occurrence"].as_u64().unwrap();
    app.run("solid.box", json!({"length": 20, "width": 10, "height": 10, "body_name": "Nested"})).unwrap();
    let copy = app.run("occurrence.copy", json!({"occurrence": parent, "translate": [100, 0, 0]})).unwrap()["occurrence"].as_u64().unwrap();
    app.run("component.activate", json!({"component": 0})).unwrap();
    let picked = app
        .session
        .doc
        .body_frames_with_source(&app.session.model.state())
        .into_iter()
        .find(|(_, name, _, path, _)| name == "Nested" && path == &[copy, child])
        .unwrap()
        .0;
    assert_ne!(picked, "Nested", "the chosen copy has a qualified world name");
    let min_x = |app: &SolveApp, name: &str| app.session.world_state().unwrap().body(name).unwrap().body.exact_bounds().unwrap().min.x;
    let picked_x = min_x(&app, &picked);
    assert!((picked_x - min_x(&app, "Nested") - 100.0).abs() < 1e-6);
    app.session.selection = vec![Sel::Body { name: "Root".into() }, Sel::Body { name: picked.clone() }];
    app.start("component.create");
    let mut dialog = app.dialog.take().unwrap();
    let Kind::Assembly(Asm::NewComponent { name, .. }) = &mut dialog.kind else { panic!("expected New Component") };
    *name = "Holder".into();
    let before = app.session.doc.to_json();
    let undo = app.session.undo.len();

    crate::dialogs::run_dialog(&mut app, &dialog).unwrap();

    let holder = occ(&app, "Holder");
    assert_eq!(occurrence_of_body(&app.session, "Root"), Some(holder));
    assert_eq!(occurrence_of_body(&app.session, "Nested"), Some(holder));
    assert!((min_x(&app, "Nested") - picked_x).abs() < 1e-6, "the moved body keeps the picked pose");
    assert_eq!(app.session.undo.len(), undo + 1);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(app.session.doc.to_json(), before);

    let redo = app.session.redo.len();
    dialog.inputs[0].items = vec![Sel::Body { name: "Nested".into() }, Sel::Body { name: picked.clone() }];
    let error = crate::dialogs::run_dialog(&mut app, &dialog).unwrap_err();
    assert!(error.contains("only one placement"), "{error}");
    assert_eq!(app.session.doc.to_json(), before);

    // The first transfer succeeds, then the later group is refused. The whole creation rolls back.
    dialog.inputs[0].items = vec![Sel::Body { name: picked }, Sel::Body { name: "Missing".into() }];
    let error = crate::dialogs::run_dialog(&mut app, &dialog).unwrap_err();
    assert!(error.contains("no body `Missing`"), "{error}");
    assert_eq!(app.session.doc.to_json(), before);
    assert_eq!((app.session.undo.len(), app.session.redo.len()), (undo, redo));
}

/// The design's own row picked in the Browser picks no body for New Component: the new
/// component is made empty, and a body in another component stays there (#31308). A picked
/// component's own row still starts the window with its bodies.
#[test]
fn new_component_with_the_design_row_selected_takes_no_body() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    app.run("component.create", json!({"name": "PlaceHolder", "activate": true})).unwrap();
    app.run("solid.box", json!({"length": 20, "width": 20, "height": 10, "body_name": "Body1"})).unwrap();
    app.run("component.activate", json!({"component": 0})).unwrap();
    let holder = occ(&app, "PlaceHolder");
    // A click on the design's row picks component 0, as the Browser does.
    app.tree.picked_components = vec![0];
    app.start("component.create");
    let mut d = app.dialog.take().unwrap();
    assert!(d.inputs[0].items.is_empty(), "the window starts with no body: {:?}", d.inputs[0].items);
    let Kind::Assembly(Asm::NewComponent { name, .. }) = &mut d.kind else { panic!("expected New Component") };
    *name = "Frame".into();
    crate::dialogs::run_dialog(&mut app, &d).unwrap();
    assert_eq!(occurrence_of_body(&app.session, "Body1"), Some(holder), "Body1 stays in PlaceHolder");
    assert!(app.session.doc.find_component("Frame").is_some());

    app.tree.picked_components = vec![app.session.doc.find_component("PlaceHolder").unwrap()];
    app.start("component.create");
    let d = app.dialog.take().unwrap();
    assert_eq!(d.inputs[0].items, [Sel::Body { name: "Body1".into() }], "PlaceHolder's row offers its body");
}

/// A move the engine refuses leaves no empty component and no undo step behind, and the window
/// gets the reason.
#[test]
fn new_component_whose_move_is_refused_leaves_nothing_behind() {
    let (mut app, d) = new_component_window(&["Body1", "Nope"], "Holder", true);
    let (before, undo) = (app.session.doc.to_json(), app.session.undo.len());
    let redo = app.session.redo.len();
    assert!(crate::dialogs::run_dialog(&mut app, &d).is_err());
    assert_eq!(app.session.doc.to_json(), before);
    assert_eq!((app.session.undo.len(), app.session.redo.len()), (undo, redo));
    assert_eq!(app.session.active_component, 0);
}

/// A refused move inside an active component, with a body selected and a step to redo, leaves
/// the design, the undo and redo steps, the active component and the selection as they were.
#[test]
fn new_component_refused_inside_a_component_keeps_redo_the_active_component_and_the_selection() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    app.run("component.create", json!({"name": "Inner", "activate": true})).unwrap();
    app.run("solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [0, 0, 0], "operation": "new"})).unwrap();
    app.run("solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [40, 0, 0], "operation": "new"})).unwrap();
    app.run("edit.undo", json!({})).unwrap();
    app.session.selection = vec![Sel::Body { name: "Body1".into() }];
    app.start("component.create");
    let mut d = app.dialog.take().unwrap();
    d.inputs[0].items.push(Sel::Body { name: "Nope".into() });
    let labels = |steps: &[solidcraft_engine::Snapshot]| steps.iter().map(|step| step.label.clone()).collect::<Vec<_>>();
    let state = |app: &SolveApp| {
        let s = &app.session;
        (s.doc.to_json(), labels(&s.undo), labels(&s.redo), s.active_component, s.active_occurrence_path.clone(), s.selection.clone())
    };
    let before = state(&app);
    assert!(!before.2.is_empty(), "a step to redo");
    assert_ne!(before.3, 0, "inside Inner");
    assert!(crate::dialogs::run_dialog(&mut app, &d).is_err());
    let after = state(&app);
    assert!(after.0 == before.0, "the design is as it was");
    assert_eq!(after.1, before.1, "the undo steps");
    assert_eq!(after.2, before.2, "the redo steps");
    assert_eq!((after.3, &after.4), (before.3, &before.4), "the active component");
    assert_eq!(after.5, before.5, "the selection");
    app.run("edit.redo", json!({})).unwrap();
    assert!(app.session.model.state().body("Body2").is_some(), "Redo still brings the second box back");
}

/// As-built joints and rigid groups take components from body picks; New Component with no
/// bodies picked makes an empty component (with bodies it moves them into the one it makes).
#[test]
fn component_picks_become_occurrences() {
    let mut app = two_boxes();
    app.session.selection = vec![Sel::Body { name: "Body1".into() }, Sel::Body { name: "Body2".into() }];
    app.start("joint.as_built");
    let d = app.dialog.clone().unwrap();
    let c = apply_commands(&app, &d).unwrap();
    assert_eq!(c[0].1["a"], occ(&app, "A"));
    assert_eq!(c[0].1["b"], occ(&app, "B"));
    app.session.selection = vec![Sel::Body { name: "Body1".into() }, Sel::Body { name: "Body2".into() }];
    app.start("joint.rigid_group");
    let c = apply_commands(&app, app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(c[0].1["occurrences"], json!([occ(&app, "A"), occ(&app, "B")]));
    app.dialog = None;
    app.start("component.create");
    let c = apply_commands(&app, app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(c[0].0, "component.create");
}

/// Once the first instance of a component has a joint, a face picked on a further instance still
/// joints that instance at the face picked, and the preview moves it (#5406, #5653).
#[test]
fn joint_on_a_further_instance_after_the_first_is_jointed() {
    let mut app = two_boxes();
    let run_dialog = |app: &mut SolveApp, picks: [Vec3; 2]| {
        app.start("joint.create");
        let mut d = app.dialog.take().unwrap();
        for p in picks {
            d.pick(&app.session, face_sel(&app.session, p).unwrap());
        }
        d
    };
    // B:1's bottom on A's top: B:1 sits on A, 10 to 20 high.
    let d = run_dialog(&mut app, [Vec3::new(10.0, 10.0, 10.0), Vec3::new(40.0, 10.0, 0.0)]);
    for (id, p) in apply_commands(&app, &d).unwrap() {
        app.run(&id, p).unwrap();
    }
    let first = occ(&app, "B");
    let component = app.session.doc.find_component("B").unwrap();
    let copy = app.run("occurrence.copy", json!({"component": component, "translate": [0, 40, 0]})).unwrap()["occurrence"].as_u64().unwrap();
    assert_ne!(copy, first);
    // Component 1 is the copy's bottom, component 2 A's +X side, as in the report.
    let bottom = Vec3::new(10.0, 50.0, 10.0);
    let pick = face_sel(&app.session, bottom).unwrap();
    assert!(matches!(&pick, Sel::Face { body, .. } if body.contains("B:2")), "{pick:?}");
    let d = run_dialog(&mut app, [bottom, Vec3::new(20.0, 10.0, 5.0)]);
    let Kind::Assembly(k) = &d.kind else { panic!("{:?}", d.kind) };
    assert_eq!(joint_problem(&app, k, &d.inputs, false), None);
    let preview = preview_commands(&app, &d).unwrap();
    let params = &preview[0].1;
    let side_on_copy = |p: &Value| ["a", "b"].into_iter().find(|s| p[*s]["occurrence"] == copy);
    assert!(side_on_copy(params).is_some(), "the copy is a side: {params}");
    assert!(["a", "b"].iter().all(|s| params[*s]["occurrence"] != first), "B:1 is not a side: {params}");
    for (id, p) in apply_commands(&app, &d).unwrap() {
        app.run(&id, p).unwrap();
    }
    let joint = app.session.doc.assembly.joints.last().unwrap();
    let side = if joint.a.occurrence == copy { &joint.a } else { &joint.b };
    assert_eq!(side.occurrence, copy, "{joint:?}");
    let solve = app.run("joint.solve", json!({})).unwrap();
    assert_eq!(solve["conflicts"], json!([]), "{solve}");
    assert_eq!(solve["errors"], json!([]), "{solve}");
    // The copy moved: its bottom now lies on A's +X side, at x = 20.
    let frames = app.session.doc.body_frames(&app.session.model.state());
    let body = frames.iter().find(|f| f.2.last() == Some(&copy)).map(|f| f.0.clone()).unwrap();
    let bb = app.run("inspect.measure", json!({})).unwrap();
    let measured = bb["bodies"].as_array().unwrap().iter().find(|b| b["name"] == body.as_str()).unwrap();
    let min_x = measured["bbox"]["min"][0].as_f64().unwrap();
    assert!((min_x - 20.0).abs() < 1e-6, "{bb}");
}

/// A body of a further instance of a component belongs to that instance, not the first (#3857).
#[test]
fn body_of_a_further_instance_is_its_own_occurrence() {
    let mut app = two_boxes();
    let copy = app.session.execute("occurrence.copy", &json!({"component": "B", "translate": [0, 40, 0]})).unwrap()["occurrence"].as_u64().unwrap();
    let first = occ(&app, "B");
    assert_ne!(copy, first);
    let frames = app.session.doc.body_frames(&app.session.model.state());
    let of = |o: u64| frames.iter().find(|f| f.2.last() == Some(&o)).map(|f| f.0.clone()).unwrap();
    assert_eq!(occurrence_of_body(&app.session, &of(first)), Some(first));
    assert_eq!(occurrence_of_body(&app.session, &of(copy)), Some(copy));
}

/// Round edges snap to their centre; straight ones are not circles.
#[test]
fn circles_from_edge_polylines() {
    let pts: Vec<Vec3> = (0..=24)
        .map(|i| f64::from(i) / 24.0 * std::f64::consts::TAU)
        .map(|t| Vec3::new(5.0 + 3.0 * t.det_cos(), 2.0 + 3.0 * t.det_sin(), 7.0))
        .collect();
    let (c, n) = circle_of(&pts).unwrap();
    assert!(c.dist(Vec3::new(5.0, 2.0, 7.0)) < 1e-9 && n.cross(Vec3::Z).len() < 1e-9);
    let line: Vec<Vec3> = (0..10).map(|i| Vec3::new(f64::from(i), 0.0, 0.0)).collect();
    assert!(circle_of(&line).is_none());
}

/// A moved component's edge axis is measured in the displayed world frame.
#[test]
fn straight_edge_snap_follows_a_rotated_occurrence() {
    let mut app = two_boxes();
    let b = app.session.doc.find_component("B").unwrap();
    app.run("occurrence.move", json!({"occurrence": occ(&app, "B"), "axis": [1, 2, 3], "angle": "37 deg", "translate": [50, 20, 10]})).unwrap();
    let transform = app.session.doc.occurrence_of(b).unwrap().transform;
    let mid = solidcraft_engine::doc::apply_point(&transform, Vec3::new(30.0, 10.0, 10.0));
    let axis = solidcraft_engine::doc::apply_vector(&transform, Vec3::Y);
    let st = crate::open_meshing::session_world(&app.session);
    let mesh = st.body("Body2").unwrap().mesh();
    let index = mesh.edges.iter().position(|e| polyline_mid(e).dist(mid) < 1e-6).unwrap();
    let snap = snap_of(&app.session, &Sel::Edge { body: "Body2".into(), index, point: mid }).unwrap();
    assert!(snap.at.dist(mid) < 1e-6);
    assert!(snap.z.cross(axis).len() < 1e-9, "{snap:?}");
    assert_eq!(snap.param["occurrence"], occ(&app, "B"));
}

/// Only finite straight polylines supply an axis; reversing their samples keeps its direction.
#[test]
fn straight_edge_axes_reject_curves_and_degenerate_samples() {
    for dir in [Vec3::X, Vec3::Y, Vec3::Z, Vec3::new(-2.0, 3.0, 1.0)] {
        let mut pts = vec![Vec3::ZERO, dir * 0.5, dir];
        let axis = straight_edge_axis(&pts).unwrap();
        assert!(axis.cross(dir).len() < 1e-9);
        assert!((axis.len() - 1.0).abs() < 1e-9);
        pts.reverse();
        assert_eq!(straight_edge_axis(&pts), Some(axis));
    }
    for pts in [
        vec![],
        vec![Vec3::X],
        vec![Vec3::X, Vec3::X],
        vec![Vec3::ZERO, Vec3::Y, Vec3::X],
        vec![Vec3::ZERO, Vec3::new(f64::NAN, 0.0, 0.0), Vec3::X],
        vec![Vec3::ZERO, Vec3::X * f64::INFINITY],
    ] {
        assert!(straight_edge_axis(&pts).is_none(), "{pts:?}");
    }
}

/// The centre of the first text shape reading `text` in a frame's output.
fn text_at(out: &egui::FullOutput, text: &str) -> Option<egui::Pos2> {
    out.shapes.iter().find_map(|c| match &c.shape {
        egui::Shape::Text(t) if t.galley.text() == text => Some(t.pos + t.galley.rect.center().to_vec2()),
        _ => None,
    })
}

/// #42511: Apply makes the joint and keeps the window open for the next pair, one undo step each.
/// The type stays; what was set for the pair just joined does not go into the next joint. Editing
/// a joint has no Apply.
#[test]
fn apply_makes_a_joint_and_the_window_waits_for_the_next_pair() {
    let mut h = crate::scenario::Harness::new();
    *h.app = two_boxes();
    let steps = h.app.session.undo.len();
    let pick = |h: &mut crate::scenario::Harness, at: [Vec3; 2]| {
        let mut d = h.app.dialog.take().unwrap();
        for p in at {
            d.pick(&h.app.session, face_sel(&h.app.session, p).unwrap());
        }
        h.app.dialog = Some(d);
    };
    h.app.start("joint.create");
    pick(&mut h, [Vec3::new(10.0, 10.0, 10.0), Vec3::new(40.0, 10.0, 0.0)]);
    let Kind::Assembly(Asm::Joint(f)) = &mut h.app.dialog.as_mut().unwrap().kind else { panic!("the Joint window") };
    let doc = h.app.session.doc.clone();
    f.select_kind(1, &doc);
    (f.name, f.flip, f.angle, f.capture_position) = ("Hinge".into(), true, "30 deg".into(), false);
    f.limits[0].0 = true;
    h.settle();
    assert!(h.widget("Done").is_some() && h.widget("OK").is_none(), "a window with Apply ends the run with Done");
    h.step(&json!({"click": {"handle": "dialog:apply"}})).unwrap();
    h.settle();

    let joints = &h.app.session.doc.assembly.joints;
    assert_eq!(joints.iter().map(|j| (j.name.as_str(), j.kind)).collect::<Vec<_>>(), [("Hinge", JointKind::Revolute)]);
    assert_eq!(h.app.session.undo.len(), steps + 1, "one undo step");
    let d = h.app.dialog.as_ref().expect("Apply keeps the window open");
    assert!(d.inputs.iter().all(|i| i.items.is_empty()) && d.active == 0, "the next joint starts with no picks");
    assert!(!h.app.preview.active, "the preview of the joint just made is gone");
    assert_eq!(h.app.preview.error, None, "nothing is wrong before the next pick");
    let Kind::Assembly(Asm::Joint(f)) = &d.kind else { panic!("still the Joint window") };
    assert_eq!((f.kind, f.capture_position), (1, false), "the type and the options stay");
    assert_eq!((f.name.as_str(), f.flip, f.angle.as_str(), f.limits[0].0), ("", false, "0 deg", false), "the last pair's own values do not");

    let first = h.app.session.doc.assembly.joints[0].id;
    crate::dialogs::cancel(&mut h.app);
    h.settle();
    assert_eq!(h.app.session.doc.assembly.joints.len(), 1, "Cancel keeps the joint already made");
    h.app.dialog = edit_joint(&h.app, first);
    h.settle();
    assert!(h.widget("OK").is_some() && h.widget("Done").is_none(), "Edit Joint has no Apply");
}

/// OK pressed while the animated preview is computing and released once it is not (the busy
/// spinner coming and going between the two frames) still applies the joint.
#[test]
fn ok_click_survives_a_busy_preview() {
    let mut app = two_boxes();
    app.start("joint.create");
    let mut d = app.dialog.take().unwrap();
    d.pick(&app.session, face_sel(&app.session, Vec3::new(10.0, 10.0, 10.0)).unwrap());
    d.pick(&app.session, face_sel(&app.session, Vec3::new(40.0, 10.0, 0.0)).unwrap());
    if let Kind::Assembly(Asm::Joint(f)) = &mut d.kind {
        f.kind = 1;
        f.animate = true;
    }
    app.dialog = Some(d);
    let ctx = crate::fonts::test_context();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0));
    let frame = |app: &mut SolveApp, busy: bool, events: Vec<egui::Event>| {
        app.preview.busy = busy;
        let input = egui::RawInput { screen_rect: Some(screen), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| crate::dialogs::show(app, ui.ctx()));
        // Nothing is painted: drop the texture changes (an unapplied delta panics on drop).
        out.textures_delta.clear();
        out
    };
    frame(&mut app, false, vec![]);
    let out = frame(&mut app, false, vec![]);
    let ok = text_at(&out, "Done").expect("a Done button");
    let button = |pressed| egui::Event::PointerButton { pos: ok, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    frame(&mut app, true, vec![egui::Event::PointerMoved(ok)]);
    frame(&mut app, true, vec![button(true)]);
    frame(&mut app, false, vec![button(false)]);
    assert_eq!(app.session.doc.assembly.joints.len(), 1, "the click applied the joint");
    assert!(app.dialog.is_none());
}

/// #1239: two parts as bodies of one component (a multi-body STEP import). Picks on both used to
/// make no joint with nothing said, so no option seemed to do anything. The dialog now says why
/// under the picks and offers Create Components from Bodies, after which the same picks join.
#[test]
fn picks_on_one_component_say_why_and_offer_components() {
    let mut s = solidcraft_engine_app::session();
    s.execute("solid.box", &json!({"length": 20, "width": 20, "height": 10})).unwrap();
    s.execute("solid.box", &json!({"length": 20, "width": 20, "height": 10, "corner": [30, 0, 0]})).unwrap();
    let mut app = SolveApp::new(s, Services::default());
    let bodies = vec!["Body1".to_string(), "Body2".to_string()];
    // As-built: two bodies of one component are one component.
    app.session.selection = vec![Sel::Body { name: "Body1".into() }, Sel::Body { name: "Body2".into() }];
    app.start("joint.as_built");
    let d = app.dialog.take().unwrap();
    let Kind::Assembly(k) = &d.kind else { panic!("{:?}", d.kind) };
    assert_eq!(joint_problem(&app, k, &d.inputs, false).map(|p| p.1), Some(bodies.clone()));
    // Two faces of one body: pick another part (nothing to part).
    app.session.selection.clear();
    app.start("joint.create");
    let mut d = app.dialog.take().unwrap();
    d.pick(&app.session, face_sel(&app.session, Vec3::new(10.0, 10.0, 10.0)).unwrap());
    d.pick(&app.session, face_sel(&app.session, Vec3::new(10.0, 10.0, 0.0)).unwrap());
    let Kind::Assembly(k) = &d.kind else { panic!("{:?}", d.kind) };
    assert_eq!(joint_problem(&app, k, &d.inputs, false).map(|p| p.1), Some(vec![]));
    // A face of each body.
    app.start("joint.create");
    let mut d = app.dialog.take().unwrap();
    d.pick(&app.session, face_sel(&app.session, Vec3::new(10.0, 10.0, 10.0)).unwrap());
    d.pick(&app.session, face_sel(&app.session, Vec3::new(40.0, 10.0, 0.0)).unwrap());
    assert!(apply_commands(&app, &d).is_err(), "one component: no joint");
    app.dialog = Some(d);
    let ctx = crate::fonts::test_context();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0));
    let frame = |app: &mut SolveApp, events: Vec<egui::Event>| {
        let input = egui::RawInput { screen_rect: Some(screen), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| crate::dialogs::show(app, ui.ctx()));
        // Nothing is painted: drop the texture changes (an unapplied delta panics on drop).
        out.textures_delta.clear();
        out
    };
    // The auto-sized dialog takes a few frames to settle its width.
    for _ in 0..3 {
        frame(&mut app, vec![]);
    }
    let out = frame(&mut app, vec![]);
    let why = tr!("joint.one_component", bodies = "Body1, Body2");
    assert!(text_at(&out, &why).is_some(), "the dialog says why");
    let at = text_at(&out, solidcraft_ui_text::tr_by_id("cmd.component_from_bodies")).expect("and offers the way out");
    let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    frame(&mut app, vec![egui::Event::PointerMoved(at)]);
    frame(&mut app, vec![button(true)]);
    frame(&mut app, vec![button(false)]);
    assert!(bodies.iter().all(|b| app.session.doc.find_component(b).is_some()), "each body has a component");
    let d = app.dialog.as_ref().expect("the dialog stays open");
    let c = apply_commands(&app, d).unwrap();
    assert_eq!((c[0].1["a"]["occurrence"].clone(), c[0].1["b"]["occurrence"].clone()), (json!(occ(&app, "Body1")), json!(occ(&app, "Body2"))));
    let out = frame(&mut app, vec![]);
    assert!(text_at(&out, &why).is_none(), "nothing left to say");
}

/// #12867: a joint between two grounded parts moves neither. The Joint dialog says so under the
/// picks and offers to unground the second part; after that the note is gone. A joint made
/// between them anyway says the same in Messages, as an error.
#[test]
fn picks_on_two_grounded_parts_say_the_joint_moves_neither_and_offer_to_unground_one() {
    let mut s = solidcraft_engine_app::session();
    for (name, x) in [("A", 0), ("B", 20)] {
        s.execute("component.activate", &json!({"component": "root"})).unwrap();
        s.execute("component.create", &json!({"name": name})).unwrap();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]})).unwrap();
    }
    s.execute("component.activate", &json!({"component": "root"})).unwrap();
    let mut app = SolveApp::new(s, Services::default());
    for name in ["A", "B"] {
        let o = occ(&app, name);
        app.run("occurrence.ground", json!({"occurrence": o, "grounded": true})).unwrap();
    }
    let why = tr!("joint.moves_neither", joint = "Rigid1", a = "A:1", b = "B:1");

    // Made anyway (as a script or the dialog's OK would): Messages says why, as an error.
    app.messages.clear();
    let r = app
        .run(
            "joint.create",
            json!({"type": "rigid", "name": "Rigid1", "a": {"occurrence": "A", "face": [5, 5, 10]}, "b": {"occurrence": "B", "face": [25, 5, 10]}}),
        )
        .unwrap();
    assert!(r["conflicts"].as_array().is_some_and(|c| c.len() == 1), "{r}");
    assert!(app.messages.iter().any(|m| m.text == why && m.error), "{:?}", app.messages.iter().map(|m| &m.text).collect::<Vec<_>>());
    app.run("edit.undo", json!({})).unwrap();

    app.start("joint.create");
    let mut d = app.dialog.take().unwrap();
    d.pick(&app.session, face_sel(&app.session, Vec3::new(5.0, 5.0, 10.0)).unwrap());
    d.pick(&app.session, face_sel(&app.session, Vec3::new(25.0, 5.0, 10.0)).unwrap());
    let Kind::Assembly(Asm::Joint(f)) = &d.kind else { panic!("{:?}", d.kind) };
    // The dialog names the joint it would make (its default name).
    let why = tr!("joint.moves_neither", joint = "Rigid Joint1", a = "A:1", b = "B:1");
    let held = grounded_sides(&app, f, &d.inputs).expect("both picks are grounded");
    assert_eq!((held.why.as_str(), held.occurrence, held.name.as_str()), (why.as_str(), occ(&app, "B"), "B:1"));
    app.dialog = Some(d);
    let ctx = crate::fonts::test_context();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0));
    let frame = |app: &mut SolveApp, events: Vec<egui::Event>| {
        let input = egui::RawInput { screen_rect: Some(screen), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| crate::dialogs::show(app, ui.ctx()));
        // Nothing is painted: drop the texture changes (an unapplied delta panics on drop).
        out.textures_delta.clear();
        out
    };
    // The auto-sized dialog takes a few frames to settle its width.
    for _ in 0..3 {
        frame(&mut app, vec![]);
    }
    let out = frame(&mut app, vec![]);
    assert!(text_at(&out, &why).is_some(), "the dialog says why");
    let label = tr!("joint.unground_part", occurrence = "B:1");
    let at = text_at(&out, &label).expect("and offers to unground the second part");
    let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    frame(&mut app, vec![egui::Event::PointerMoved(at)]);
    frame(&mut app, vec![button(true)]);
    frame(&mut app, vec![button(false)]);
    let b = occ(&app, "B");
    assert!(app.session.doc.occurrences.iter().any(|o| o.id == b && !o.grounded), "B is ungrounded");
    assert!(app.dialog.is_some(), "the dialog stays open");
    let out = frame(&mut app, vec![]);
    assert!(text_at(&out, &why).is_none(), "nothing left to say");
}

/// #12867: the Joint dialog's note covers every pick a joint takes, not only faces: a grounded
/// component's plane or axis is a side on that part. The root's own bodies never move, so a
/// grounded part picked against them gets the note too, and the button ungrounds the part,
/// whichever was picked first. Editing a joint that doesn't hold says why in Messages too.
#[test]
fn grounded_note_covers_datum_picks_the_root_and_edits() {
    let mut s = solidcraft_engine_app::session();
    for (name, x) in [("A", 0), ("B", 20)] {
        s.execute("component.activate", &json!({"component": "root"})).unwrap();
        s.execute("component.create", &json!({"name": name})).unwrap();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]})).unwrap();
    }
    // A body of the root's own, away from both parts.
    s.execute("component.activate", &json!({"component": "root"})).unwrap();
    s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [0, 40, 0]})).unwrap();
    let mut app = SolveApp::new(s, Services::default());
    for name in ["A", "B"] {
        let o = occ(&app, name);
        app.run("occurrence.ground", json!({"occurrence": o, "grounded": true})).unwrap();
    }
    let note = |app: &mut SolveApp, a: Sel, b: Sel| {
        app.start("joint.create");
        let mut d = app.dialog.take().unwrap();
        d.pick(&app.session, a);
        d.pick(&app.session, b);
        let Kind::Assembly(Asm::Joint(f)) = &d.kind else { panic!("{:?}", d.kind) };
        let held = grounded_sides(app, f, &d.inputs);
        app.dialog = None;
        held
    };
    let face = |app: &SolveApp, x: f64, y: f64| face_sel(&app.session, Vec3::new(x, y, 10.0)).unwrap();
    let both = tr!("joint.moves_neither", joint = "Rigid Joint1", a = "A:1", b = "B:1");

    // A component plane or axis of a grounded part is a side on that part, as a face is.
    for (a, b) in [
        (Sel::Plane { name: "A/XY".into(), feature: None }, face(&app, 25.0, 5.0)),
        (face(&app, 5.0, 5.0), Sel::Axis { name: "B/Z".into(), feature: None }),
        (Sel::Plane { name: "A/XZ".into(), feature: None }, Sel::Axis { name: "B/X".into(), feature: None }),
    ] {
        let held = note(&mut app, a.clone(), b.clone()).unwrap_or_else(|| panic!("{a:?} and {b:?} are both on grounded parts"));
        assert_eq!((held.why.as_str(), held.occurrence), (both.as_str(), occ(&app, "B")), "{a:?}, {b:?}");
    }

    // The root against a grounded part, in either order: the button frees the part.
    let root_note = tr!("joint.moves_neither_root", joint = "Rigid Joint1", occurrence = "B:1");
    for (a, b) in [(face(&app, 5.0, 45.0), face(&app, 25.0, 5.0)), (face(&app, 25.0, 5.0), face(&app, 5.0, 45.0))] {
        let held = note(&mut app, a, b).expect("the root never moves");
        assert_eq!((held.why.as_str(), held.occurrence, held.name.as_str()), (root_note.as_str(), occ(&app, "B"), "B:1"));
    }
    // A part that can move gets no note.
    let a = occ(&app, "A");
    app.run("occurrence.ground", json!({"occurrence": a, "grounded": false})).unwrap();
    let (root_face, a_face, b_face) = (face(&app, 5.0, 45.0), face(&app, 5.0, 5.0), face(&app, 25.0, 5.0));
    assert_eq!(note(&mut app, root_face, a_face), None);
    assert_eq!(note(&mut app, Sel::Plane { name: "A/XY".into(), feature: None }, b_face), None);
    app.run("occurrence.ground", json!({"occurrence": a, "grounded": true})).unwrap();

    // An edit that leaves the joint not holding says why in Messages, as a new joint does.
    let texts = |app: &SolveApp| app.messages.iter().filter(|m| m.error).map(|m| m.text.clone()).collect::<Vec<_>>();
    app.run(
        "joint.create",
        json!({"type": "rigid", "name": "Rigid1", "a": {"occurrence": "A", "face": [5, 5, 10]}, "b": {"occurrence": "B", "face": [25, 5, 10]}}),
    )
    .unwrap();
    app.messages.clear();
    let r = app.run("joint.edit", json!({"joint": "Rigid1", "offset": 2})).unwrap();
    assert!(r["joint"].as_u64().is_some(), "the edit names its joint: {r}");
    let why = tr!("joint.moves_neither", joint = "Rigid1", a = "A:1", b = "B:1");
    assert!(texts(&app).contains(&why), "{:?}", texts(&app));
}

/// Stand with two bodies and Umbrella with one, both placed at the top level, which is active.
fn stand_and_umbrella() -> (crate::scenario::Harness, u64, u64) {
    let mut h = crate::scenario::Harness::new();
    let component = |h: &mut crate::scenario::Harness, name: &str, corners: &[[f64; 3]]| {
        let occ = h.app.run("component.create", json!({ "name": name })).unwrap()["occurrence"].as_u64().unwrap();
        for c in corners {
            h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": c})).unwrap();
        }
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        occ
    };
    let stand = component(&mut h, "Stand", &[[0.0, 0.0, 0.0], [20.0, 0.0, 0.0]]);
    let umbrella = component(&mut h, "Umbrella", &[[0.0, 40.0, 0.0]]);
    h.app.preferences.browser_components_open = true;
    h.frames(3);
    (h, stand, umbrella)
}

fn click_row(h: &mut crate::scenario::Harness, occurrence: u64) {
    click_row_at(h, &[occurrence]);
}

/// The same row clicked again, after egui's double-click time, so it is a second click.
fn click_row_again(h: &mut crate::scenario::Harness, path: &[u64]) {
    h.frames(30);
    click_row_at(h, path);
}

fn click_row_at(h: &mut crate::scenario::Harness, path: &[u64]) {
    let at = h.call("ui.at", json!({"occurrence": path, "control": "row"}));
    assert_eq!(at["ok"], true, "{at}");
    let clicked = h.call("ui.click", json!({"x": at["result"][0], "y": at["result"][1]}));
    assert_eq!(clicked["ok"], true, "{clicked}");
    h.frames(2);
}

/// The one-component hint As-Built would show now, if any.
fn as_built_hint(h: &crate::scenario::Harness) -> Option<Vec<String>> {
    let d = h.app.dialog.as_ref().expect("As-Built is open");
    let Kind::Assembly(k) = &d.kind else { panic!("{:?}", d.kind) };
    joint_problem(&h.app, k, &d.inputs, false).map(|p| p.1)
}

/// #21842: a component with two bodies picked by its Browser row, or selected when As-Built
/// starts, is one component: Components stays active with no hint to split it, and the second
/// component's row then moves on to Position with the two components as a and b.
#[test]
fn as_built_takes_a_two_body_component_as_one() {
    for preselected in [false, true] {
        let (mut h, stand, umbrella) = stand_and_umbrella();
        if preselected {
            h.app.session.selection = vec![Sel::Occurrence { path: vec![stand] }];
        }
        h.app.start("joint.as_built");
        h.frames(2);
        if !preselected {
            click_row(&mut h, stand);
        }
        let d = h.app.dialog.as_ref().unwrap();
        assert_eq!(d.inputs[0].items.len(), 2, "both of Stand's bodies");
        assert_eq!(d.active, 0, "one component: Components stays active (preselected {preselected})");
        assert_eq!(as_built_hint(&h), None, "nothing to split (preselected {preselected})");
        click_row(&mut h, umbrella);
        let d = h.app.dialog.as_ref().unwrap();
        assert_eq!(d.active, 1, "two components: Position is next");
        let c = apply_commands(&h.app, d).unwrap();
        assert_eq!(c[0].0, "joint.as_built");
        assert_eq!((c[0].1["a"].clone(), c[0].1["b"].clone()), (json!(stand), json!(umbrella)));
    }
}

/// Component Outer holding sub-component Inner, and component Other beside them.
fn outer_inner_other() -> (crate::scenario::Harness, u64, u64, u64) {
    outer_inner_other_with(true)
}

/// As [`outer_inner_other`]; without `outer_body` Outer holds Inner and no body of its own.
fn outer_inner_other_with(outer_body: bool) -> (crate::scenario::Harness, u64, u64, u64) {
    let mut h = crate::scenario::Harness::new();
    let component = |h: &mut crate::scenario::Harness, name: &str, corner: Option<[f64; 3]>| {
        let occ = h.app.run("component.create", json!({ "name": name })).unwrap()["occurrence"].as_u64().unwrap();
        if let Some(corner) = corner {
            h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": corner, "operation": "new_body"})).unwrap();
        }
        occ
    };
    let outer = component(&mut h, "Outer", outer_body.then_some([0.0, 0.0, 0.0]));
    let inner = component(&mut h, "Inner", Some([0.0, 0.0, 10.0]));
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    let other = component(&mut h, "Other", Some([40.0, 0.0, 0.0]));
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app.preferences.browser_components_open = true;
    h.frames(3);
    let held = if outer_body { 2 } else { 1 };
    assert_eq!(h.app.session.occurrence_bodies(&[outer], true).unwrap().len(), held, "Outer holds Inner's body too");
    assert_eq!(h.app.session.occurrence_bodies(&[outer, inner], true).unwrap().len(), 1);
    (h, outer, inner, other)
}

/// A component that holds a sub-component, picked by its Browser row or selected when As-Built
/// starts, is one component: the body its sub-component places counts as the picked component,
/// so Components waits for the second one. The sub-component picked by its own row is itself, also
/// before or after Outer's row; a body picked in the canvas counts as its own component.
#[test]
fn as_built_takes_a_component_with_a_sub_component_as_one() {
    for preselected in [false, true] {
        let (mut h, outer, _, other) = outer_inner_other();
        if preselected {
            h.app.session.selection = vec![Sel::Occurrence { path: vec![outer] }];
        }
        h.app.start("joint.as_built");
        h.frames(2);
        if !preselected {
            click_row(&mut h, outer);
        }
        let d = h.app.dialog.as_ref().unwrap();
        assert_eq!(d.inputs[0].items.len(), 2, "Outer's body and Inner's");
        assert_eq!(d.active, 0, "one component: Components stays active (preselected {preselected})");
        assert_eq!(as_built_hint(&h), None, "nothing to split (preselected {preselected})");
        assert_eq!(apply_commands(&h.app, d).unwrap_err(), "select two components", "preselected {preselected}");
        click_row(&mut h, other);
        let d = h.app.dialog.as_ref().unwrap();
        assert_eq!(d.active, 1, "two components: Position is next");
        let c = apply_commands(&h.app, d).unwrap();
        assert_eq!((c[0].1["a"].clone(), c[0].1["b"].clone()), (json!(outer), json!(other)));
    }
    let (mut h, outer, inner, other) = outer_inner_other();
    h.app.start("joint.as_built");
    h.frames(2);
    click_row_at(&mut h, &[outer, inner]);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items.len(), 1, "Inner's body alone");
    click_row(&mut h, other);
    let d = h.app.dialog.as_ref().unwrap();
    let c = apply_commands(&h.app, d).unwrap();
    assert_eq!((c[0].1["a"].clone(), c[0].1["b"].clone()), (json!(inner), json!(other)), "the sub-component by its own row");

    // Outer by its row, then Inner by its own: Inner is the second component, not a click that
    // takes its body out again.
    let (mut h, outer, inner, _) = outer_inner_other();
    h.app.start("joint.as_built");
    h.frames(2);
    click_row(&mut h, outer);
    click_row_at(&mut h, &[outer, inner]);
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!((d.inputs[0].items.len(), d.active), (2, 1), "Inner's body stays, Position is next");
    let c = apply_commands(&h.app, d).unwrap();
    assert_eq!((c[0].1["a"].clone(), c[0].1["b"].clone()), (json!(outer), json!(inner)), "Outer, then Inner by its own row");

    // #30313: Inner1's body picked in the canvas, then Outer's row (Outer also holds Inner2):
    // Outer, one component, so Components stays active; not Outer and Inner2.
    let (mut h, outer, inner1, _) = outer_two_inners();
    let i1 = h.app.session.occurrence_bodies(&[outer, inner1], true).unwrap()[0].clone();
    h.app.start("joint.as_built");
    h.frames(2);
    let mut d = h.app.dialog.take().unwrap();
    d.pick(&h.app.session, Sel::Body { name: i1 });
    h.app.dialog = Some(d);
    h.frames(2);
    click_row(&mut h, outer);
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!((d.inputs[0].items.len(), d.active), (3, 0), "Outer's three bodies, one component");
    assert_eq!(apply_commands(&h.app, d).unwrap_err(), "select two components", "one component, not three");

    // The other order: Inner by its own row, then Outer by its row, are two components too.
    let (mut h, outer, inner, _) = outer_inner_other();
    h.app.start("joint.as_built");
    h.frames(2);
    click_row_at(&mut h, &[outer, inner]);
    click_row(&mut h, outer);
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!((d.inputs[0].items.len(), d.active), (2, 1), "both bodies, Position is next");
    let c = apply_commands(&h.app, d).unwrap();
    assert_eq!((c[0].1["a"].clone(), c[0].1["b"].clone()), (json!(inner), json!(outer)), "Inner, then Outer by its row");

    // Outer by its row, then a body of Other picked in the canvas.
    let (mut h, outer, _, other) = outer_inner_other();
    h.app.start("joint.as_built");
    h.frames(2);
    click_row(&mut h, outer);
    let body = h.app.session.occurrence_bodies(&[other], true).unwrap()[0].clone();
    let mut d = h.app.dialog.take().unwrap();
    d.pick(&h.app.session, Sel::Body { name: body });
    h.app.dialog = Some(d);
    h.frames(2);
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.active, 1, "two components: Position is next");
    let c = apply_commands(&h.app, d).unwrap();
    assert_eq!((c[0].1["a"].clone(), c[0].1["b"].clone()), (json!(outer), json!(other)), "with a body picked in the canvas");

    // Outer with no body of its own: its row and Inner's hold the same body, and are still two
    // components, in the order clicked.
    for outer_first in [true, false] {
        let (mut h, outer, inner, other) = outer_inner_other_with(false);
        h.app.start("joint.as_built");
        h.frames(2);
        let (first, second) = if outer_first { (vec![outer], vec![outer, inner]) } else { (vec![outer, inner], vec![outer]) };
        click_row_at(&mut h, &first);
        let d = h.app.dialog.as_ref().unwrap();
        assert_eq!(d.active, 0, "one component so far (Outer first {outer_first})");
        click_row_at(&mut h, &second);
        let d = h.app.dialog.as_ref().unwrap();
        assert_eq!((d.inputs[0].items.len(), d.active), (1, 1), "Inner's one body, Position is next (Outer first {outer_first})");
        let c = apply_commands(&h.app, d).unwrap();
        let want = if outer_first { (json!(outer), json!(inner)) } else { (json!(inner), json!(outer)) };
        assert_eq!((c[0].1["a"].clone(), c[0].1["b"].clone()), want, "Outer with no body (Outer first {outer_first})");
        if outer_first {
            // Position is active, so Other's row is not a third component, and picks no position.
            click_row(&mut h, other);
            let d = h.app.dialog.as_ref().unwrap();
            assert_eq!((d.inputs[0].items.len(), d.active, d.inputs[1].items.len()), (1, 1, 0), "Other's row changes nothing");
            let c = apply_commands(&h.app, d).unwrap();
            assert_eq!((c[0].1["a"].clone(), c[0].1["b"].clone()), (json!(outer), json!(inner)), "Other's row leaves the two components");
        }
    }
}

/// #23704: As-Built takes exactly two components. Three selected when it starts keep Components
/// active, with OK refused, until one is taken out there; two selected join at once and one waits
/// for the second.
#[test]
fn as_built_with_three_components_selected_stays_on_components() {
    let setup = || {
        let mut h = crate::scenario::Harness::new();
        let mut occs = Vec::new();
        for (name, x) in [("A", 0.0), ("B", 40.0), ("C", 80.0)] {
            occs.push(h.app.run("component.create", json!({ "name": name })).unwrap()["occurrence"].as_u64().unwrap());
            h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [x, 0.0, 0.0], "operation": "new_body"})).unwrap();
            h.app.run("component.activate", json!({"component": "root"})).unwrap();
        }
        h.app.preferences.browser_components_open = true;
        h.frames(3);
        (h, occs)
    };
    let start_with = |h: &mut crate::scenario::Harness, picked: &[u64]| {
        h.app.session.selection = picked.iter().map(|o| Sel::Occurrence { path: vec![*o] }).collect();
        h.app.start("joint.as_built");
        h.frames(2);
    };

    let (mut h, occs) = setup();
    start_with(&mut h, &occs);
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!((d.inputs[0].items.len(), d.active), (3, 0), "three components: Components stays active");
    assert_eq!(apply_commands(&h.app, d).unwrap_err(), "select two components");
    // Taking C out there leaves two: Position is next and OK joins A and B.
    click_row(&mut h, occs[2]);
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!((d.inputs[0].items.len(), d.active), (2, 1), "two components left: Position is next");
    let c = apply_commands(&h.app, d).unwrap();
    assert_eq!((c[0].1["a"].clone(), c[0].1["b"].clone()), (json!(occs[0]), json!(occs[1])));

    let (mut h, occs) = setup();
    start_with(&mut h, &occs[..2]);
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.active, 1, "two components selected: Position is next");
    let c = apply_commands(&h.app, d).unwrap();
    assert_eq!((c[0].1["a"].clone(), c[0].1["b"].clone()), (json!(occs[0]), json!(occs[1])));

    let (mut h, occs) = setup();
    start_with(&mut h, &occs[..1]);
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!((d.inputs[0].items.len(), d.active), (1, 0), "one component: Components waits for the second");
}

/// Both grounded: Outer, which holds a sub-component, picked by its row, and Other make a joint
/// that moves neither, as OK counts them; Outer alone is one component, with nothing to say yet.
#[test]
fn as_built_grounded_note_counts_a_component_with_a_sub_component_as_one() {
    let (mut h, outer, _, other) = outer_inner_other();
    for o in [outer, other] {
        h.app.run("occurrence.ground", json!({"occurrence": o, "grounded": true})).unwrap();
    }
    h.frames(2);
    h.app.start("joint.as_built");
    h.frames(2);
    click_row(&mut h, outer);
    let held = |h: &crate::scenario::Harness| {
        let d = h.app.dialog.as_ref().unwrap();
        let Kind::Assembly(Asm::Joint(f)) = &d.kind else { panic!("{:?}", d.kind) };
        grounded_sides(&h.app, f, &d.inputs).map(|g| g.occurrence)
    };
    assert_eq!(held(&h), None, "Outer alone");
    click_row(&mut h, other);
    assert_eq!(held(&h), Some(other), "two grounded components: the note, and Unground frees the second");
}

/// #21842: the hint stays for its own case, the bodies of one component picked one by one, and a
/// whole-component pick stops hiding it once Components no longer holds that pick or the window
/// opens again.
#[test]
fn as_built_hint_stays_for_bodies_picked_one_by_one() {
    let (mut h, stand, _) = stand_and_umbrella();
    let bodies = h.app.session.occurrence_bodies(&[stand], true).unwrap();
    let pick_bodies = |h: &mut crate::scenario::Harness, names: &[String]| {
        let mut d = h.app.dialog.take().unwrap();
        for name in names {
            d.pick(&h.app.session, Sel::Body { name: name.clone() });
        }
        h.app.dialog = Some(d);
        h.frames(2);
    };
    h.app.start("joint.as_built");
    h.frames(2);
    pick_bodies(&mut h, &bodies);
    assert_eq!(as_built_hint(&h), Some(bodies.clone()), "picked one by one: the hint");
    assert_eq!(h.app.dialog.as_ref().unwrap().active, 0, "still one component");
    // Components cleared, then the same bodies one by one.
    h.app.dialog.as_mut().unwrap().inputs[0].items.clear();
    h.frames(2);
    click_row(&mut h, stand);
    assert_eq!(as_built_hint(&h), None);
    h.app.dialog.as_mut().unwrap().inputs[0].items.clear();
    h.frames(2);
    pick_bodies(&mut h, &bodies);
    assert_eq!(as_built_hint(&h), Some(bodies.clone()), "after a clear");
    // One body taken out and picked again.
    h.app.dialog.as_mut().unwrap().inputs[0].items.clear();
    h.frames(2);
    click_row(&mut h, stand);
    pick_bodies(&mut h, &bodies[..1]);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items.len(), 1, "the pick took it out");
    pick_bodies(&mut h, &bodies[..1]);
    assert_eq!(as_built_hint(&h), Some(vec![bodies[1].clone(), bodies[0].clone()]), "after a body went out (in pick order)");
    // A new window: the bodies selected before it opens.
    h.app.dialog = None;
    h.app.session.selection = bodies.iter().map(|name| Sel::Body { name: name.clone() }).collect();
    h.app.start("joint.as_built");
    h.frames(2);
    assert_eq!(as_built_hint(&h), Some(bodies.clone()), "a new window");
}

#[test]
fn rigid_group_bodies_in_one_component_explain_how_to_separate_them() {
    for component in [None, Some("Part")] {
        let mut s = solidcraft_engine_app::session();
        if let Some(name) = component {
            s.execute("component.create", &json!({"name": name})).unwrap();
        }
        for x in [0, 30, 60, 90, 120] {
            s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]})).unwrap();
        }
        let mut app = SolveApp::new(s, Services::default());
        app.session.selection = (1..=5).map(|i| Sel::Body { name: format!("Body{i}") }).collect();
        app.start("joint.rigid_group");
        let d = app.dialog.take().unwrap();
        assert_eq!(
            apply_commands(&app, &d).unwrap_err(),
            "These 5 bodies are all in one component (or in the design itself): use Create Components from Bodies first."
        );
        app.run("component.from_bodies", json!({"bodies": ["Body1", "Body2", "Body3", "Body4", "Body5"]})).unwrap();
        assert_eq!(apply_commands(&app, &d).unwrap()[0].1["occurrences"].as_array().unwrap().len(), 5);
    }
}

#[test]
fn rigid_group_preserves_two_instances_of_one_component() {
    let mut s = solidcraft_engine_app::session();
    let first = s.execute("component.create", &json!({"name": "Part"})).unwrap()["occurrence"].as_u64().unwrap();
    s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
    let second = s.execute("occurrence.copy", &json!({"occurrence": first, "translate": [30, 0, 0]})).unwrap()["occurrence"].as_u64().unwrap();
    s.selection = [first, second].into_iter().map(|id| Sel::Body { name: s.occurrence_bodies(&[id], false).unwrap()[0].clone() }).collect();
    let mut app = SolveApp::new(s, Services::default());
    app.start("joint.rigid_group");
    let d = app.dialog.take().unwrap();
    let commands = apply_commands(&app, &d).unwrap();
    assert_eq!(commands, vec![("joint.rigid_group".into(), json!({"occurrences": [first, second]}))]);
    crate::dialogs::run_dialog(&mut app, &d).unwrap();
    assert_eq!(app.session.doc.assembly.joints.len(), 1);
}

/// #23189: Rigid Group counts a component picked whole (its Browser row, or selected when the
/// window opens) as that component, as As-Built does: Outer, which holds sub-component Inner, is
/// one component, and OK waits for a second. Inner's own row adds Inner on purpose, before or
/// after Outer's; a body picked in the canvas counts as its own component.
#[test]
fn rigid_group_takes_a_component_with_a_sub_component_as_one() {
    let group = |h: &crate::scenario::Harness| apply_commands(&h.app, h.app.dialog.as_ref().unwrap());
    let want = |occurrences: [u64; 2]| Ok(vec![("joint.rigid_group".to_string(), json!({ "occurrences": occurrences }))]);
    let select = Err("Select two or more components.".to_string());
    for preselected in [false, true] {
        let (mut h, outer, _, other) = outer_inner_other();
        if preselected {
            h.app.session.selection = vec![Sel::Occurrence { path: vec![outer] }];
        }
        h.app.start("joint.rigid_group");
        h.frames(2);
        if !preselected {
            click_row(&mut h, outer);
        }
        assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items.len(), 2, "Outer's body and Inner's (preselected {preselected})");
        assert_eq!(group(&h), select, "one component (preselected {preselected})");
        click_row(&mut h, other);
        assert_eq!(group(&h), want([outer, other]), "Outer and Other (preselected {preselected})");
    }

    // Outer by its row, then Inner by its own: Inner is a second component, not a click that takes
    // its body out again. The other order too.
    for outer_first in [true, false] {
        let (mut h, outer, inner, _) = outer_inner_other();
        h.app.start("joint.rigid_group");
        h.frames(2);
        let (first, second) = if outer_first { (vec![outer], vec![outer, inner]) } else { (vec![outer, inner], vec![outer]) };
        click_row_at(&mut h, &first);
        click_row_at(&mut h, &second);
        assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items.len(), 2, "both bodies (Outer first {outer_first})");
        let order = if outer_first { [outer, inner] } else { [inner, outer] };
        assert_eq!(group(&h), want(order), "in the order clicked (Outer first {outer_first})");
    }

    // Outer by its row, then a body of Other picked in the canvas.
    let (mut h, outer, _, other) = outer_inner_other();
    h.app.start("joint.rigid_group");
    h.frames(2);
    click_row(&mut h, outer);
    let body = h.app.session.occurrence_bodies(&[other], true).unwrap()[0].clone();
    let mut d = h.app.dialog.take().unwrap();
    d.pick(&h.app.session, Sel::Body { name: body });
    h.app.dialog = Some(d);
    h.frames(2);
    assert_eq!(group(&h), want([outer, other]), "with a body picked in the canvas");

    // Outer by its row, then Outer's own body taken out in the canvas: what is left is Inner's
    // body, which counts as Inner again, not as the whole pick that no longer holds.
    let (mut h, outer, inner, other) = outer_inner_other();
    h.app.start("joint.rigid_group");
    h.frames(2);
    click_row(&mut h, outer);
    let own = h.app.session.occurrence_bodies(&[outer], false).unwrap()[0].clone();
    let mut d = h.app.dialog.take().unwrap();
    d.pick(&h.app.session, Sel::Body { name: own });
    h.app.dialog = Some(d);
    h.frames(2);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items.len(), 1, "Inner's body alone");
    click_row(&mut h, other);
    assert_eq!(group(&h), want([inner, other]), "Outer's body taken out");

    // Outer with no body of its own: its row alone is one component, and its row and Inner's,
    // which hold the same body, are two, in the order clicked.
    let (mut h, outer, _, other) = outer_inner_other_with(false);
    h.app.start("joint.rigid_group");
    h.frames(2);
    click_row(&mut h, outer);
    assert_eq!(group(&h), select, "Outer with no body alone");
    click_row(&mut h, other);
    assert_eq!(group(&h), want([outer, other]), "Outer with no body, then Other");
    for outer_first in [true, false] {
        let (mut h, outer, inner, _) = outer_inner_other_with(false);
        h.app.start("joint.rigid_group");
        h.frames(2);
        let (first, second) = if outer_first { (vec![outer], vec![outer, inner]) } else { (vec![outer, inner], vec![outer]) };
        click_row_at(&mut h, &first);
        click_row_at(&mut h, &second);
        assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items.len(), 1, "Inner's one body (Outer first {outer_first})");
        let order = if outer_first { [outer, inner] } else { [inner, outer] };
        assert_eq!(group(&h), want(order), "Outer with no body and Inner (Outer first {outer_first})");
    }
}

/// Component Outer with a body of its own, holding sub-components Inner1 and Inner2 (a body
/// each): the Browser shows all three rows.
fn outer_two_inners() -> (crate::scenario::Harness, u64, u64, u64) {
    let mut h = crate::scenario::Harness::new();
    let component = |h: &mut crate::scenario::Harness, name: &str, corner: [f64; 3]| {
        let occ = h.app.run("component.create", json!({ "name": name })).unwrap()["occurrence"].as_u64().unwrap();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": corner, "operation": "new_body"})).unwrap();
        occ
    };
    let outer = component(&mut h, "Outer", [0.0, 0.0, 0.0]);
    let inner1 = component(&mut h, "Inner1", [0.0, 0.0, 10.0]);
    h.app.run("component.activate", json!({"component": "Outer"})).unwrap();
    let inner2 = component(&mut h, "Inner2", [20.0, 0.0, 10.0]);
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app.preferences.browser_components_open = true;
    h.frames(3);
    assert_eq!(h.app.session.occurrence_bodies(&[outer], true).unwrap().len(), 3, "Outer holds both sub-components' bodies");
    (h, outer, inner1, inner2)
}

/// #30313: in Rigid Group a second click on a component's Browser row takes out only what that
/// row added. Outer, Inner1, Outer leaves Inner1; Outer, Inner1, Inner1 leaves Outer; Inner1's
/// body picked in the view and then Outer's row is Outer. None of them groups Outer with
/// Inner2, which was never picked.
#[test]
fn rigid_group_second_row_click_takes_out_only_that_row() {
    let group = |h: &crate::scenario::Harness| apply_commands(&h.app, h.app.dialog.as_ref().unwrap());
    let want = |occurrences: [u64; 2]| Ok(vec![("joint.rigid_group".to_string(), json!({ "occurrences": occurrences }))]);
    let select = Err("Select two or more components.".to_string());
    let items = |h: &crate::scenario::Harness| h.app.dialog.as_ref().unwrap().inputs[0].items.len();

    // Rows Outer, Inner1, Outer: Inner1's body stays, as Inner1.
    let (mut h, outer, inner1, _) = outer_two_inners();
    let i1 = h.app.session.occurrence_bodies(&[outer, inner1], true).unwrap()[0].clone();
    h.app.start("joint.rigid_group");
    h.frames(2);
    click_row(&mut h, outer);
    click_row_at(&mut h, &[outer, inner1]);
    click_row(&mut h, outer);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, vec![Sel::Body { name: i1.clone() }], "Inner1's body is left");
    assert_eq!(group(&h), select, "Inner1 alone is one component");

    // Rows Outer, Inner1, Inner1: Outer is left whole.
    let (mut h, outer, inner1, _) = outer_two_inners();
    h.app.start("joint.rigid_group");
    h.frames(2);
    click_row(&mut h, outer);
    click_row_at(&mut h, &[outer, inner1]);
    click_row_again(&mut h, &[outer, inner1]);
    assert_eq!(items(&h), 3, "Outer's three bodies");
    assert_eq!(group(&h), select, "Outer alone, not Outer with Inner2");

    // Inner1's body picked in the view, then Outer's row: Outer, with Inner1's body kept.
    let (mut h, outer, inner1, _) = outer_two_inners();
    let i1 = h.app.session.occurrence_bodies(&[outer, inner1], true).unwrap()[0].clone();
    h.app.start("joint.rigid_group");
    h.frames(2);
    let mut d = h.app.dialog.take().unwrap();
    d.pick(&h.app.session, Sel::Body { name: i1.clone() });
    h.app.dialog = Some(d);
    h.frames(2);
    click_row(&mut h, outer);
    assert!(h.app.dialog.as_ref().unwrap().inputs[0].items.contains(&Sel::Body { name: i1 }), "Inner1's body is kept");
    assert_eq!(items(&h), 3, "Outer's three bodies");
    assert_eq!(group(&h), select, "Outer alone, not Outer with Inner2");

    // Inner1's body in the view, Outer's row, Outer's row again: Outer's row added only Outer's
    // body and Inner2's, so Inner1's body is left.
    let (mut h, outer, inner1, _) = outer_two_inners();
    let i1 = h.app.session.occurrence_bodies(&[outer, inner1], true).unwrap()[0].clone();
    h.app.start("joint.rigid_group");
    h.frames(2);
    let mut d = h.app.dialog.take().unwrap();
    d.pick(&h.app.session, Sel::Body { name: i1.clone() });
    h.app.dialog = Some(d);
    h.frames(2);
    click_row(&mut h, outer);
    click_row_again(&mut h, &[outer]);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, vec![Sel::Body { name: i1 }], "the view's pick is left");

    // Rows Outer, Inner1, Outer, Outer: Inner1 is left, then Outer comes back as a second component.
    let (mut h, outer, inner1, _) = outer_two_inners();
    h.app.start("joint.rigid_group");
    h.frames(2);
    click_row(&mut h, outer);
    click_row_at(&mut h, &[outer, inner1]);
    click_row(&mut h, outer);
    click_row_again(&mut h, &[outer]);
    assert_eq!(group(&h), want([inner1, outer]), "Inner1, then Outer again");

    // Outer with no body of its own: rows Outer, Inner, Outer leave Inner; rows Outer, Inner,
    // Inner leave Outer. Both hold the one body.
    for outer_again in [true, false] {
        let (mut h, outer, inner, other) = outer_inner_other_with(false);
        h.app.start("joint.rigid_group");
        h.frames(2);
        click_row(&mut h, outer);
        click_row_at(&mut h, &[outer, inner]);
        if outer_again {
            click_row(&mut h, outer);
        } else {
            click_row_again(&mut h, &[outer, inner]);
        }
        assert_eq!(items(&h), 1, "the one body stays (Outer again {outer_again})");
        click_row(&mut h, other);
        let left = if outer_again { inner } else { outer };
        assert_eq!(group(&h), want([left, other]), "the other row's pick is left (Outer again {outer_again})");
    }

    // A component's row twice: in, then out. Its body picked in the view first, then its row: out.
    let (mut h, _, _, other) = outer_inner_other();
    h.app.start("joint.rigid_group");
    h.frames(2);
    click_row(&mut h, other);
    assert_eq!(items(&h), 1, "Other's body in");
    click_row_again(&mut h, &[other]);
    assert_eq!(items(&h), 0, "and out again");
    let body = h.app.session.occurrence_bodies(&[other], true).unwrap()[0].clone();
    let mut d = h.app.dialog.take().unwrap();
    d.pick(&h.app.session, Sel::Body { name: body });
    h.app.dialog = Some(d);
    h.frames(2);
    click_row_again(&mut h, &[other]);
    assert_eq!(items(&h), 0, "a row whose bodies are all picked takes them out");

    // A two-body component: one body in the view, then its row adds the other and counts the
    // component whole; its row again takes out only the body it added.
    let (mut h, stand, _) = stand_and_umbrella();
    let bodies = h.app.session.occurrence_bodies(&[stand], true).unwrap();
    h.app.start("joint.rigid_group");
    h.frames(2);
    let mut d = h.app.dialog.take().unwrap();
    d.pick(&h.app.session, Sel::Body { name: bodies[0].clone() });
    h.app.dialog = Some(d);
    h.frames(2);
    click_row(&mut h, stand);
    assert_eq!(items(&h), 2, "both of Stand's bodies");
    assert_eq!(group(&h), select, "Stand is one component");
    click_row_again(&mut h, &[stand]);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, vec![Sel::Body { name: bodies[0].clone() }], "the view's pick is left");

    // A body a row's second click leaves in because another row holds it goes with that row:
    // rows Outer, Inner1, Outer, Inner1 leave nothing, and so do rows Inner1, Outer, Inner1, Outer.
    for outer_first in [true, false] {
        let (mut h, outer, inner1, _) = outer_two_inners();
        h.app.start("joint.rigid_group");
        h.frames(2);
        let (a, b) = if outer_first { (vec![outer], vec![outer, inner1]) } else { (vec![outer, inner1], vec![outer]) };
        click_row_at(&mut h, &a);
        click_row_at(&mut h, &b);
        click_row_at(&mut h, &a);
        click_row_at(&mut h, &b);
        assert_eq!(items(&h), 0, "both rows clicked in and out (Outer first {outer_first})");
    }

    // Outer selected when the window opens counts as Outer's row: Inner1's row, then Outer's, leave
    // Inner1, as the rows alone do.
    let (mut h, outer, inner1, _) = outer_two_inners();
    let i1 = h.app.session.occurrence_bodies(&[outer, inner1], true).unwrap()[0].clone();
    h.app.session.selection = vec![Sel::Occurrence { path: vec![outer] }];
    h.app.start("joint.rigid_group");
    h.frames(2);
    assert_eq!(items(&h), 3, "Outer's three bodies from the selection");
    click_row_at(&mut h, &[outer, inner1]);
    click_row(&mut h, outer);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, vec![Sel::Body { name: i1 }], "Inner1's body is left");

    // Rows Outer, Inner1, then Inner2's body taken out in the view, then Inner1's row again:
    // Inner1 goes out, and Outer's own body is not grouped with it.
    let (mut h, outer, inner1, inner2) = outer_two_inners();
    let i2 = h.app.session.occurrence_bodies(&[outer, inner2], true).unwrap()[0].clone();
    h.app.start("joint.rigid_group");
    h.frames(2);
    click_row(&mut h, outer);
    click_row_at(&mut h, &[outer, inner1]);
    let mut d = h.app.dialog.take().unwrap();
    d.pick(&h.app.session, Sel::Body { name: i2 });
    h.app.dialog = Some(d);
    h.frames(2);
    assert_eq!(items(&h), 2, "Outer's body and Inner1's");
    assert_eq!(group(&h), want([outer, inner1]), "Outer's body with Inner1");
    click_row_again(&mut h, &[outer, inner1]);
    assert_eq!(group(&h), select, "Inner1 out, not Outer still grouped with Inner1");
}

/// #30313: a Browser row click in Rigid Group that only counts a component whole, or only stops
/// counting it, picks nothing into Components and still goes back with Undo, before the design.
#[test]
fn rigid_group_row_clicks_that_change_only_whole_picks_go_back_with_undo() {
    let group = |h: &crate::scenario::Harness| apply_commands(&h.app, h.app.dialog.as_ref().unwrap());
    let want = |occurrences: [u64; 2]| Ok(vec![("joint.rigid_group".to_string(), json!({ "occurrences": occurrences }))]);
    let select = Err("Select two or more components.".to_string());
    let key = |h: &mut crate::scenario::Harness, key: &str| {
        h.step(&json!({"key": key, "cmd": true})).unwrap();
        h.frames(4);
    };
    let (mut h, outer, inner1, _) = outer_two_inners();
    let depth = h.app.session.undo.len();
    h.app.start("joint.rigid_group");
    h.frames(2);
    click_row(&mut h, outer);
    click_row_at(&mut h, &[outer, inner1]);
    assert_eq!(group(&h), want([outer, inner1]), "Outer and Inner1");
    click_row_again(&mut h, &[outer, inner1]);
    assert_eq!(group(&h), select, "Inner1 no longer counted");
    key(&mut h, "Z");
    assert_eq!(group(&h), want([outer, inner1]), "Undo counts Inner1 again");
    key(&mut h, "Z");
    assert_eq!(group(&h), select, "Undo takes back Inner1's first click");
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items.len(), 3, "Outer's bodies stay");
    key(&mut h, "Z");
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items.len(), 0, "and Outer's click");
    assert_eq!(h.app.session.undo.len(), depth, "the design is left as it was");
}

/// Two top faces mate face to face: B ends up upside down on A, not inside it;
/// Flip turns it back over (into A).
#[test]
fn face_snaps_mate_face_to_face() {
    let mut app = two_boxes();
    app.start("joint.create");
    let mut d = app.dialog.clone().unwrap();
    d.pick(&app.session, face_sel(&app.session, Vec3::new(10.0, 10.0, 10.0)).unwrap());
    d.pick(&app.session, face_sel(&app.session, Vec3::new(40.0, 10.0, 10.0)).unwrap());
    let c = apply_commands(&app, &d).unwrap();
    assert_eq!(c[0].1["flip"], false, "mating is the engine's default; no flip");
    for (id, p) in c {
        app.run(&id, p).unwrap();
    }
    let st = app.session.world_state().unwrap();
    let b = st.body("Body2").unwrap().mesh().bounds();
    assert!((b.min.z - 10.0).abs() < 1e-6 && (b.max.z - 20.0).abs() < 1e-6, "{b:?}");
    // Edit Joint shows the mate unflipped; Flip puts B back into A's volume.
    let id = app.session.doc.assembly.joints[0].id;
    let mut e = edit_joint(&app, id).unwrap();
    if let Kind::Assembly(Asm::Joint(f)) = &mut e.kind {
        assert!(!f.flip);
        f.flip = true;
    }
    for (id, p) in apply_commands(&app, &e).unwrap() {
        app.run(&id, p).unwrap();
    }
    let b = app.session.world_state().unwrap().body("Body2").unwrap().mesh().bounds();
    assert!((b.max.z - 10.0).abs() < 1e-6, "{b:?}");
}

/// Drive Joints takes the keyboard: typing a value and Enter drives the joint.
#[test]
fn drive_value_takes_the_keyboard() {
    let mut app = two_boxes();
    let (a, b) = (occ(&app, "A"), occ(&app, "B"));
    app.run("joint.create", json!({"type": "revolute", "a": {"occurrence": a, "face": [10, 10, 10]}, "b": {"occurrence": b, "face": [40, 10, 0]}}))
        .unwrap();
    app.start("joint.drive");
    let ctx = crate::fonts::test_context();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0));
    let frame = |app: &mut SolveApp, events: Vec<egui::Event>| {
        let input = egui::RawInput { screen_rect: Some(screen), events, ..Default::default() };
        // Nothing renders here: drop the frame's texture changes deliberately.
        ctx.run_ui(input, |ui| crate::dialogs::show(app, ui.ctx())).textures_delta.clear();
    };
    frame(&mut app, vec![]);
    frame(&mut app, vec![]);
    frame(&mut app, vec![egui::Event::Text("90".into())]);
    let key = |pressed| egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
    frame(&mut app, vec![key(true), key(false)]);
    frame(&mut app, vec![]);
    let j = &app.session.doc.assembly.joints[0];
    assert!((j.values[0] - 90f64.to_radians()).abs() < 1e-9, "{:?}", j.values);
    assert!(app.dialog.is_none());
}

/// A real slider drag updates the requested pose while the pointer is still down.
/// Previewing and cancelling must leave the saved joint and occurrence positions alone.
#[test]
fn drive_slider_previews_intermediate_positions_before_release() {
    let mut h = crate::scenario::Harness::new();
    *h.app = two_boxes();
    let (a, b) = (occ(&h.app, "A"), occ(&h.app, "B"));
    h.app
        .run(
            "joint.create",
            json!({"type": "revolute", "a": {"occurrence": a, "face": [10, 10, 10]},
        "b": {"occurrence": b, "face": [40, 10, 0]}, "limits": [[-90, 90]]}),
        )
        .unwrap();
    let before = h.app.session.doc.clone();
    h.app.start("joint.drive");
    h.frames(4);
    let bounds = h
        .output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .find_map(|(_, n)| (n.role() == egui::accesskit::Role::Slider).then(|| n.bounds()).flatten())
        .expect("drive slider");
    let at = |fraction: f64| egui::pos2((bounds.x0 + fraction * (bounds.x1 - bounds.x0)) as f32, ((bounds.y0 + bounds.y1) / 2.0) as f32);
    let start = at(0.25);
    h.app.synthetic.extend([
        egui::Event::PointerMoved(start),
        egui::Event::PointerButton { pos: start, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() },
    ]);
    h.frames(3);
    let first = preview_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    h.app.synthetic.push(egui::Event::PointerMoved(at(0.75)));
    h.frames(3);
    let second = preview_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_ne!(first, second, "the held slider requests a new pose before release");
    assert!(h.ctx.input(|i| i.pointer.primary_down()));
    // The preview runs on a worker thread; on a machine busy with other test binaries it can
    // take several seconds, so wait as long as the other preview tests do (#1549).
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while h.app.preview.busy {
        assert!(std::time::Instant::now() < deadline, "held-slider preview did not finish");
        std::thread::sleep(std::time::Duration::from_millis(1));
        h.frame();
    }
    assert!(h.app.preview.active, "the viewport shows the pose before release");
    assert!(h.app.preview.error.is_none());
    assert_eq!(h.app.preview.replaced, ["Body2"]);
    assert_eq!(h.app.session.doc, before);
    h.app.synthetic.push(egui::Event::PointerButton {
        pos: at(0.75),
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: Default::default(),
    });
    h.frames(3);
    h.step(&json!({"key": "Escape"})).unwrap();
    assert!(h.app.dialog.is_none());
    assert!(!h.app.preview.active);
    assert_eq!(h.app.session.doc, before, "cancel leaves the joint at its original angle");
}

#[test]
fn tool_form_drive_scrub_cancel_restores_the_original_expression() {
    use crate::{module_host::Describe, ui_intent::ModuleId};
    let mut h = crate::scenario::Harness::new();
    *h.app = two_boxes();
    h.app.home.open = false;
    let (a, b) = (occ(&h.app, "A"), occ(&h.app, "B"));
    h.app
        .run(
            "joint.create",
            json!({"type":"revolute","a":{"occurrence":a,"face":[10,10,10]},"b":{"occurrence":b,"face":[40,10,0]},
                "limits":[["-45 deg","45 deg"]]}),
        )
        .unwrap();
    h.app.start("joint.drive");
    let Some(Dialog { kind: Kind::Assembly(Asm::Drive { values, .. }), .. }) = h.app.dialog.as_mut() else { panic!("drive dialog") };
    values[0] = "1 rad".to_owned();
    h.frames(3);
    let view = h.app.describe_modules(&h.ctx, Describe { module: Some(ModuleId::new("tool").unwrap()), all: false }).unwrap();
    let panel = &view["modules"][0];
    let node = panel["root"]["kind"]["group"]["children"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"].as_str().is_some_and(|id| id.ends_with("_slider")))
        .unwrap();
    let set = |h: &mut crate::scenario::Harness, phase| {
        let p = json!({"node":node["id"],"instance":panel["instance"],"act":{"set":{"number":12.34}},"phase":phase});
        let (tx, rx) = std::sync::mpsc::channel();
        h.app.post_module_intents(&h.ctx, &p, tx).unwrap();
        h.frames(3);
        assert_eq!(rx.try_recv().unwrap()["result"]["results"][0]["outcome"], "handled");
    };
    let value = |h: &crate::scenario::Harness| {
        let Some(Dialog { kind: Kind::Assembly(Asm::Drive { values, .. }), .. }) = h.app.dialog.as_ref() else { panic!("drive dialog") };
        values[0].clone()
    };
    // The source is about 57.3 degrees, outside the slider's admissible edits.
    assert_eq!(value(&h), "1 rad");
    set(&mut h, "live");
    assert_eq!(value(&h), "12.3 deg");
    set(&mut h, "cancel");
    assert_eq!(value(&h), "1 rad");
}

/// Dragging the slider rewrites the value box, which keeps its focus (a drag is not a click) and
/// its selection: the rewritten text must not open the parameter suggestions over the slider.
#[test]
fn slider_drag_does_not_open_suggestions_over_the_slider() {
    let mut h = crate::scenario::Harness::new();
    *h.app = two_boxes();
    for name in ["depth", "drop"] {
        h.app.run("parameters.add", json!({"name": name, "expression": "5 mm"})).unwrap();
    }
    let (a, b) = (occ(&h.app, "A"), occ(&h.app, "B"));
    h.app
        .run(
            "joint.create",
            json!({"type": "revolute", "a": {"occurrence": a, "face": [10, 10, 10]},
        "b": {"occurrence": b, "face": [40, 10, 0]}, "limits": [[-90, 90]]}),
        )
        .unwrap();
    h.app.start("joint.drive");
    h.frames(4);
    let editor = egui::Id::unique("sc_drive_value");
    let bounds = h
        .output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .find_map(|(_, n)| (n.role() == egui::accesskit::Role::Slider).then(|| n.bounds()).flatten())
        .expect("drive slider");
    let at = |fraction: f64| egui::pos2((bounds.x0 + fraction * (bounds.x1 - bounds.x0)) as f32, ((bounds.y0 + bounds.y1) / 2.0) as f32);
    h.app.synthetic.extend([
        egui::Event::PointerMoved(at(0.3)),
        egui::Event::PointerButton { pos: at(0.3), button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() },
    ]);
    // Past 0 deg the selection left from "0 deg" ends after the "d" of "6.0 deg": a word.
    for step in 0..=10 {
        h.app.synthetic.push(egui::Event::PointerMoved(at(0.3 + 0.023 * step as f64)));
        h.frames(2);
        assert!(!crate::expression_complete::showing(&h.ctx, editor), "suggestions opened during the drag (step {step})");
    }
    h.app.synthetic.push(egui::Event::PointerButton {
        pos: at(0.53),
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: Default::default(),
    });
    h.frames(3);
    assert!(h.ctx.memory(|m| m.has_focus(editor)), "the value box kept its focus through the drag");
    assert!(!crate::expression_complete::showing(&h.ctx, editor), "suggestions opened after the drag");
    let Some(Dialog { kind: Kind::Assembly(Asm::Drive { values, .. }), .. }) = h.app.dialog.as_ref() else { panic!("drive dialog") };
    assert_eq!(values[0].get(3..5), Some(" d"), "the caret ends after a \"d\": {values:?}");
}

/// Named joint origins are drawn where their component is: a drive of the occurrence, or a free
/// move not captured yet, carries them along.
#[test]
fn joint_origins_follow_their_component() {
    let mut app = two_boxes();
    app.session.execute("joint.origin", &json!({"name": "Top of B", "face": [40, 10, 10]})).unwrap();
    let at = |app: &SolveApp| {
        let v = origins_world(&app.session);
        let (_, m) = v.iter().find(|(n, _)| n == "Top of B").unwrap();
        solidcraft_engine::doc::apply_point(m, Vec3::ZERO)
    };
    assert!(at(&app).dist(Vec3::new(40.0, 10.0, 10.0)) < 1e-6, "{:?}", at(&app));
    let b = occ(&app, "B");
    app.session.execute("occurrence.move", &json!({"occurrence": b, "translate": [0, 0, 15]})).unwrap();
    assert!(at(&app).dist(Vec3::new(40.0, 10.0, 25.0)) < 1e-6, "{:?}", at(&app));
    // A drag not captured yet.
    let mut m = app.session.doc.occurrence_of(app.session.doc.find_component("B").unwrap()).unwrap().transform;
    m[3][0] += 5.0;
    app.session.pending_moves.insert(b, m);
    assert!(at(&app).dist(Vec3::new(45.0, 10.0, 25.0)) < 1e-6, "{:?}", at(&app));
}

#[test]
fn dragging_an_aligned_joint_reuses_its_face_frame() {
    let mut app = two_boxes();
    let s = &mut app.session;
    s.execute("component.activate", &json!({"component": "B"})).unwrap();
    let axis = s.execute("construct.axis.two_points", &json!({"a":{"point":[0,0,0]},"b":{"point":[1,0,0]},"name":"Alignment"})).unwrap();
    s.execute("component.activate", &json!({"component": "root"})).unwrap();
    s.execute(
        "joint.create",
        &json!({
            "type":"revolute", "a":{"occurrence":"B:1","face":[40,10,10]}, "b":{"occurrence":"A:1","face":[10,10,0]},
            "a_alignment":{"reference":{"type":"construction","feature":axis["feature"]}}
        }),
    )
    .unwrap();
    let occurrence = s.doc.occurrence_of(s.doc.find_component("B").unwrap()).unwrap();
    let (id, base) = (occurrence.id, occurrence.transform);
    let frame = joint_frames_world(s)[0].1;
    let state = s.model.state();
    let resolved = state.origin_resolutions();
    for dx in [1.0, 2.0, 3.0] {
        let mut pose = base;
        pose[3][0] += dx;
        s.drag_preview = Some(solidcraft_engine::DragPreview { design: s.doc.clone(), moves: [(id, pose)].into() });
        assert!((joint_frames_world(s)[0].1[3][0] - frame[3][0] - dx).abs() < 1e-8);
        assert_eq!(state.origin_resolutions(), resolved, "the alignment and face are fixed on the moving part");
    }
}

#[test]
fn joint_origin_markers_belong_to_the_displayed_design() {
    let mut first = two_boxes();
    let mut second = two_boxes();
    for (app, name) in [(&mut first, "First origin"), (&mut second, "Second origin")] {
        app.session.execute("joint.origin", &json!({"name": name, "face": [40, 10, 10]})).unwrap();
    }
    assert_eq!(first.session.revision, second.session.revision);
    assert_eq!(origins_world(&first.session)[0].0, "First origin");
    assert_eq!(origins_world(&second.session)[0].0, "Second origin");
}

#[test]
fn a_drag_moves_the_picked_copy_and_its_datum_through_pending_placements() {
    use solidcraft_engine::doc::construct::{DatumItem, DatumRef};
    use solidcraft_engine::doc::joints::NamedOrigin;
    use solidcraft_engine::doc::{Document, PlaneRef, apply_point, rigid};

    let translation = |x, z| rigid(Vec3::new(x, 0.0, z), Vec3::ZERO, Vec3::Z, 0.0);
    let mut doc = Document::new("Assembly");
    let assembly = doc.add_component(Some("Assembly"), 0).unwrap();
    let leaf = doc.add_component(Some("Part"), assembly).unwrap();
    let inner = doc.occurrence_of(leaf).unwrap().id;
    let copy = doc.add_occurrence(assembly, 0, translation(0.0, 20.0)).unwrap();
    let part_point = JointOrigin { occurrence: copy, inside: vec![inner], snap: Snap::Point { point: Vec3::X, z: None, x: None, slot_faces: None } };
    let plane = PlaneRef::Datum { datum: DatumRef { path: vec![copy, inner], item: DatumItem::XY } };
    let root_datum = JointOrigin::new(0, Snap::Plane { plane: Box::new(plane), pick: None, x: None });
    for (name, origin) in [("On the part", part_point), ("Datum on the copy", root_datum)] {
        doc.assembly.origins.push(NamedOrigin { name: name.into(), origin, export_frame: false });
    }
    let mut s = solidcraft_engine_app::session_new(doc);
    let check = |s: &Session, x, z| {
        let points: Vec<_> = origins_world(s).iter().map(|(_, m)| apply_point(m, Vec3::ZERO)).collect();
        assert_eq!(points, [Vec3::new(x + 1.0, 0.0, z), Vec3::new(x, 0.0, z)]);
    };
    check(&s, 0.0, 20.0);
    s.pending_moves.insert(copy, translation(0.0, 25.0));
    s.drag_preview = Some(solidcraft_engine::DragPreview {
        design: s.doc.clone(),
        moves: [(copy, translation(0.0, 30.0)), (inner, translation(7.0, 0.0))].into(),
    });
    check(&s, 7.0, 30.0);
    s.drag_preview = None;
    check(&s, 0.0, 25.0);
    s.pending_moves.clear();
    check(&s, 0.0, 20.0);
}

/// A named joint origin on a hidden occurrence draws no triad; nor does one in a hidden Joints
/// folder (the design's or the placement's). Showing it again brings the triad back.
#[test]
fn joint_origin_triads_follow_occurrence_visibility() {
    let mut app = two_boxes();
    app.session.execute("joint.origin", &json!({"name": "Top of B", "face": [40, 10, 10]})).unwrap();
    assert!(origin_drawn(&app.session, "Top of B"));
    let b = occ(&app, "B");
    app.session.execute("browser.visibility", &json!({"paths": [[b]], "visible": false})).unwrap();
    assert!(!origin_drawn(&app.session, "Top of B"), "a hidden occurrence still draws its origin triad");
    app.session.execute("browser.visibility", &json!({"paths": [[b]], "visible": true})).unwrap();
    assert!(origin_drawn(&app.session, "Top of B"));
    app.session.visibility.hidden_folders.push(format!("o:{b}/joints"));
    assert!(!origin_drawn(&app.session, "Top of B"), "the placement's hidden Joints folder");
    app.session.visibility.hidden_folders.clear();
    app.session.visibility.hidden_folders.push("c0/joints".into());
    assert!(!origin_drawn(&app.session, "Top of B"), "the design's hidden Joints folder");
    app.session.visibility.hidden_folders.clear();
    // On a copy, the triad follows that copy, not the component's first placement.
    app.session.execute("occurrence.copy", &json!({"component": "B", "translate": [0, 40, 0]})).unwrap();
    app.session.execute("joint.origin", &json!({"name": "Top of copy", "face": [40, 50, 10]})).unwrap();
    let copy = app.session.doc.occurrences.iter().find(|o| o.component == app.session.doc.find_component("B").unwrap() && o.id != b).unwrap().id;
    assert_eq!(app.session.doc.assembly.origins.iter().find(|o| o.name == "Top of copy").unwrap().origin.occurrence, copy);
    app.session.execute("browser.visibility", &json!({"paths": [[b]], "visible": false})).unwrap();
    assert!(origin_drawn(&app.session, "Top of copy"), "hiding the first placement hides the copy's triad");
    app.session.execute("browser.visibility", &json!({"paths": [[b]], "visible": true})).unwrap();
    app.session.execute("browser.visibility", &json!({"paths": [[copy]], "visible": false})).unwrap();
    assert!(!origin_drawn(&app.session, "Top of copy"), "a hidden copy still draws its origin triad");
    assert!(origin_drawn(&app.session, "Top of B"));
}

/// #32080: Edit Feature on a pattern of picked faces whose body is in a component moved since it
/// was made selects the faces where they are shown, whether the pattern was made in that component
/// or in the root. Before, the picks of the component's own were placed twice and found no face.
#[test]
fn edit_feature_on_a_face_pattern_in_a_moved_component_selects_its_faces() {
    for active in ["Part", "root"] {
        let mut s = solidcraft_engine_app::session();
        s.execute("component.create", &json!({"name":"Part","grounded":false})).unwrap();
        s.execute("solid.box", &json!({"length":120,"width":120,"height":10,"center":[0,0,5],"body_name":"Plate"})).unwrap();
        s.execute("sketch.create", &json!({"plane":"XY","offset":10})).unwrap();
        s.execute("sketch.rectangle.center", &json!({"center":[40,0],"corner":[50,5]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("solid.extrude", &json!({"distance":4,"direction":"reverse","operation":"cut","name":"Pocket"})).unwrap();
        s.execute("occurrence.move", &json!({"occurrence":"Part:1","translate":[200,0,0]})).unwrap();
        s.execute("component.activate", &json!({"component":active})).unwrap();
        let faces = json!([[240, 0, 6], [230, 0, 8], [250, 0, 8], [240, -5, 8], [240, 5, 8]]);
        let made = s.execute("solid.pattern.rectangular", &json!({"faces":faces,"dir1":[0,1,0],"count1":2,"spacing1":30})).unwrap();
        let id = made["feature"].as_u64().unwrap();
        // Moved again since: the faces are 30 further along y.
        s.execute("occurrence.move", &json!({"occurrence":"Part:1","translate":[0,30,0]})).unwrap();
        let app = SolveApp::new(s, Services::default());
        let d = crate::dialogs::for_feature(&app, id, None).unwrap();
        assert!(d.pattern_uses_faces(), "{active}");
        let items = &d.inputs[0].items;
        assert_eq!(items.len(), 5, "{active}: {items:?}");
        for item in items {
            let Sel::Face { body, point, .. } = item else { panic!("{active}: {item:?}") };
            assert_eq!(body, "Plate", "{active}");
            assert!((point.x - 240.0).abs() < 11.0 && (point.y - 30.0).abs() < 6.0, "{active}: {point:?} is not on the pocket where it is shown");
        }
        let commands = apply_commands(&app, &d).unwrap();
        assert_eq!(commands.last().and_then(|(_, p)| p["params"]["faces"].as_array()).map(Vec::len), Some(5), "{active}: {commands:?}");
    }
}

/// The same for a pattern made in a component on the faces of a body outside it: the picks are in
/// that body's frame, not the component's, so the component moving does not move them.
#[test]
fn edit_feature_on_a_face_pattern_made_in_a_moved_component_on_a_root_body_selects_its_faces() {
    let mut s = solidcraft_engine_app::session();
    s.execute("solid.box", &json!({"length":120,"width":120,"height":10,"center":[0,0,5],"body_name":"Slab"})).unwrap();
    s.execute("sketch.create", &json!({"plane":"XY","offset":10})).unwrap();
    s.execute("sketch.rectangle.center", &json!({"center":[40,0],"corner":[50,5]})).unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();
    s.execute("solid.extrude", &json!({"distance":4,"direction":"reverse","operation":"cut","name":"Pocket"})).unwrap();
    s.execute("component.create", &json!({"name":"Part","grounded":false})).unwrap();
    s.execute("solid.box", &json!({"length":10,"width":10,"height":10,"corner":[300,0,0],"body_name":"Peg"})).unwrap();
    s.execute("occurrence.move", &json!({"occurrence":"Part:1","translate":[0,100,0]})).unwrap();
    let faces = json!([[40, 0, 6], [30, 0, 8], [50, 0, 8], [40, -5, 8], [40, 5, 8]]);
    let made = s.execute("solid.pattern.rectangular", &json!({"faces":faces,"dir1":[0,1,0],"count1":2,"spacing1":30})).unwrap();
    let id = made["feature"].as_u64().unwrap();
    s.execute("occurrence.move", &json!({"occurrence":"Part:1","translate":[0,30,0]})).unwrap();
    let app = SolveApp::new(s, Services::default());
    let d = crate::dialogs::for_feature(&app, id, None).unwrap();
    let items = &d.inputs[0].items;
    assert_eq!(items.len(), 5, "{items:?}");
    for item in items {
        let Sel::Face { body, point, .. } = item else { panic!("{item:?}") };
        assert_eq!(body, "Slab");
        assert!((point.x - 40.0).abs() < 11.0 && point.y.abs() < 6.0, "{point:?} is not on the pocket of the root body");
    }
}

/// Edit Feature on a moved component: the dialog shows the feature's picks where the
/// component is (its stored points are in the component's frame).
#[test]
fn edit_feature_on_a_moved_component_refills_in_the_world() {
    let mut app = two_boxes();
    let b = occ(&app, "B");
    app.session.execute("occurrence.move", &json!({"occurrence": b, "translate": [0, 0, 15]})).unwrap();
    let r = app.session.execute("solid.fillet", &json!({"edges": [[40, 0, 25]], "radius": 2})).unwrap();
    let id = r["feature"].as_u64().unwrap();
    let d = crate::dialogs::for_feature(&app, id, None).unwrap();
    let items: Vec<Sel> = d.inputs.iter().flat_map(|i| i.items.clone()).collect();
    let Some(Sel::Edge { body, point, .. }) = items.first() else { panic!("{items:?}") };
    assert_eq!(body, "Body2");
    assert!(point.dist(Vec3::new(40.0, 0.0, 25.0)) < 1e-6, "{point:?}");
}

/// A pattern made in one moved component on the faces of a body in another moved component: the
/// picks are placed by that body's frame, not the pattern's component's and not left as saved, so
/// with the body's component away from the origin both mistakes find no face.
#[test]
fn edit_feature_on_a_face_pattern_on_a_body_in_another_moved_component_selects_its_faces() {
    let mut s = solidcraft_engine_app::session();
    s.execute("component.create", &json!({"name":"D","grounded":false})).unwrap();
    s.execute("solid.box", &json!({"length":120,"width":120,"height":10,"center":[0,0,5],"body_name":"Slab"})).unwrap();
    s.execute("sketch.create", &json!({"plane":"XY","offset":10})).unwrap();
    s.execute("sketch.rectangle.center", &json!({"center":[40,0],"corner":[50,5]})).unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();
    s.execute("solid.extrude", &json!({"distance":4,"direction":"reverse","operation":"cut","name":"Pocket"})).unwrap();
    s.execute("component.activate", &json!({"component":"root"})).unwrap();
    s.execute("component.create", &json!({"name":"Part","grounded":false})).unwrap();
    s.execute("solid.box", &json!({"length":10,"width":10,"height":10,"corner":[600,0,0],"body_name":"Peg"})).unwrap();
    s.execute("occurrence.move", &json!({"occurrence":"D:1","translate":[300,0,0]})).unwrap();
    s.execute("occurrence.move", &json!({"occurrence":"Part:1","translate":[0,100,0]})).unwrap();
    let faces = json!([[340, 0, 6], [330, 0, 8], [350, 0, 8], [340, -5, 8], [340, 5, 8]]);
    let made = s.execute("solid.pattern.rectangular", &json!({"faces":faces,"dir1":[0,1,0],"count1":2,"spacing1":30})).unwrap();
    let id = made["feature"].as_u64().unwrap();
    // Both components move again: the pocket is at (340, 50) now.
    s.execute("occurrence.move", &json!({"occurrence":"Part:1","translate":[0,30,0]})).unwrap();
    s.execute("occurrence.move", &json!({"occurrence":"D:1","translate":[0,50,0]})).unwrap();
    let app = SolveApp::new(s, Services::default());
    let d = crate::dialogs::for_feature(&app, id, None).unwrap();
    let items = &d.inputs[0].items;
    assert_eq!(items.len(), 5, "{items:?}");
    for item in items {
        let Sel::Face { body, point, .. } = item else { panic!("{item:?}") };
        assert_eq!(body, "Slab");
        assert!((point.x - 340.0).abs() < 11.0 && (point.y - 50.0).abs() < 6.0, "{point:?} is not on the pocket where it is shown");
    }
    let commands = apply_commands(&app, &d).unwrap();
    assert_eq!(commands.last().and_then(|(_, p)| p["params"]["faces"].as_array()).map(Vec::len), Some(5), "{commands:?}");
}

/// Edit Feature of a face feature in a moved component shows its faces on the feature's own
/// body and rebuilds unchanged (#15903). Its points are stored in the component's frame: placed
/// through the frame of a root body that stands at the component's own origin, they lie on that
/// body too, and OK then sent a point on no face of the feature's body ("no face at …") or moved
/// the feature onto the root body: a Delete Face of the chamfer took the root body's (#44854).
#[test]
fn edit_face_features_in_a_moved_component_refill_on_their_own_body() {
    let cases = [
        ("solid.offset_face", json!({"faces": [[3, 43, 10]], "distance": 1, "body": "Inner"}), Vec3::new(3.0, 43.0, 10.0)),
        ("solid.replace_face", json!({"faces": [[3, 43, 10]], "target": "Lid", "body": "Inner"}), Vec3::new(3.0, 43.0, 10.0)),
        ("face.delete", json!({"faces": [[11.8, 52.4, 5]], "body": "Inner"}), Vec3::new(11.8, 52.4, 5.0)),
        // Flat, so the point is exactly as near to both bodies' faces and the first body made won.
        ("face.delete", json!({"faces": [[18, 58, 2.5]], "body": "Inner"}), Vec3::new(18.0, 58.0, 2.5)),
    ];
    for (command, params, picked) in cases {
        // The same box, with a hole and a chamfer, in the root and in component Part, which then
        // moves 40 mm along Y.
        let mut h = crate::scenario::Harness::new();
        for (component, body) in [("root", "Outer"), ("Part", "Inner")] {
            if component != "root" {
                h.app.run("component.create", json!({"name": component})).unwrap();
            }
            h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10, "body_name": body})).unwrap();
            h.app.run("solid.cylinder", json!({"base": [10, 10, -1], "radius": 3, "height": 12, "body_name": "Drill"})).unwrap();
            h.app.run("solid.combine", json!({"target": body, "tools": ["Drill"], "operation": "cut"})).unwrap();
            h.app.run("solid.chamfer", json!({"edges": [[20, 20, 5]], "distance": 4, "body": body})).unwrap();
        }
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        let part = occ(&h.app, "Part");
        h.app.run("occurrence.ground", json!({"occurrence": part, "grounded": false})).unwrap();
        h.app.run("occurrence.move", json!({"occurrence": part, "translate": [0, 40, 0]})).unwrap();
        h.app.run("component.activate", json!({"component": "Part"})).unwrap();
        // Replace Face's target: a plane that Edit Feature shows again as it was.
        h.app.run("construct.plane.offset", json!({"base": "XY", "offset": 12, "name": "Lid"})).unwrap();
        let id = h.app.run(command, params).unwrap()["feature"].as_u64().unwrap();
        let volumes = |h: &crate::scenario::Harness| {
            let world = h.app.session.world_state().unwrap();
            world.bodies.iter().map(|b| (b.name.clone(), b.volume().unwrap())).collect::<Vec<_>>()
        };
        let before = volumes(&h);
        h.app.edit_feature(id);
        h.frames(1);
        let items: Vec<Sel> = h.app.dialog.as_ref().unwrap().inputs.first().unwrap().items.clone();
        let [Sel::Face { body, point, .. }] = items.as_slice() else { panic!("{command}: {items:?}") };
        assert_eq!(body, "Inner", "{command}: {point:?}");
        assert!(point.dist(picked) < 1e-6, "{command}: {point:?}");
        h.step(&json!({"key": "Enter"})).unwrap();
        h.frames(2);
        assert!(h.app.dialog.is_none(), "{command}: OK rebuilds the unchanged feature");
        let feature = h.app.session.execute("timeline.inspect", &json!({"feature": id})).unwrap();
        assert!(feature["error"].is_null(), "{command}: {feature}");
        assert_eq!(feature["definition"]["body"], "Inner", "{command}: the feature stays on its body");
        for ((name, was), (_, now)) in before.iter().zip(volumes(&h)) {
            assert!((was - now).abs() < 1e-6, "{command}: {name} was {was} mm³ and is {now} mm³");
        }
    }
}

/// Edit Feature on a Delete Face, and OK with nothing changed, leaves every body as it was after an
/// earlier feature changed the face: split in two while a tool kept beside the body has a face of
/// the saved name, no longer reaching up to the saved point, or on a piece cut off its body (#44854).
#[test]
fn edit_delete_face_keeps_a_face_that_was_split_or_moved() {
    let block = json!({"length": 40, "width": 40, "height": 20, "body_name": "Block"});
    let split = [
        ("solid.box", block.clone()),
        ("solid.box", json!({"corner": [10, 10, -5], "length": 20, "width": 20, "height": 30, "operation": "new", "body_name": "Tool"})),
        ("solid.chamfer", json!({"edges": [[10, 10, 10]], "distance": 5, "body": "Tool"})),
        ("solid.combine", json!({"target": "Block", "tools": ["Tool"], "operation": "cut", "keep_tools": true})),
        ("solid.box", json!({"corner": [-5, -5, 8], "length": 8, "width": 8, "height": 4, "operation": "new", "body_name": "Slot", "name": "Slot"})),
        ("solid.combine", json!({"target": "Block", "tools": ["Slot"], "operation": "cut"})),
        ("face.delete", json!({"faces": [[12.5, 12.5, 16]], "body": "Block"})),
    ];
    let mut block = block;
    block["name"] = json!("Base");
    let lower = [
        ("solid.box", block),
        ("solid.chamfer", json!({"edges": [[0, 0, 10]], "distance": 5, "body": "Block"})),
        ("face.delete", json!({"faces": [[2.5, 2.5, 16]], "body": "Block"})),
    ];
    let apart = [
        ("solid.box", json!({"length": 40, "width": 40, "height": 20, "body_name": "Block"})),
        ("solid.chamfer", json!({"edges": [[40, 40, 10]], "distance": 5, "body": "Block"})),
        ("solid.box", json!({"corner": [18, -5, -5], "length": 4, "width": 25, "height": 30, "operation": "new", "body_name": "Saw", "name": "Saw"})),
        ("solid.combine", json!({"target": "Block", "tools": ["Saw"], "operation": "cut"})),
        ("face.delete", json!({"faces": [[37.5, 37.5, 10]], "body": "Block"})),
    ];
    // The slot grows across the pocket's chamfer; the box gets lower than the pick on its chamfer;
    // the saw cuts the block in two.
    let cases = [
        (split.as_slice(), "Slot", json!({"length": 25, "width": 25}), "Block"),
        (lower.as_slice(), "Base", json!({"height": 10}), "Block"),
        (apart.as_slice(), "Saw", json!({"width": 60}), "Block (1)"),
    ];
    for (design, feature, change, on) in cases {
        let mut h = crate::scenario::Harness::new();
        let mut last = Value::Null;
        for (command, params) in design {
            last = h.app.run(command, params.clone()).unwrap();
        }
        let id = last["feature"].as_u64().unwrap();
        h.app.run("timeline.edit", json!({"feature": feature, "set": change})).unwrap();
        let volumes = |h: &crate::scenario::Harness| {
            let world = h.app.session.world_state().unwrap();
            world.bodies.iter().map(|b| (b.name.clone(), b.volume().unwrap())).collect::<Vec<_>>()
        };
        let before = volumes(&h);
        h.app.edit_feature(id);
        h.frames(1);
        let items: Vec<Sel> = h.app.dialog.as_ref().unwrap().inputs.first().unwrap().items.clone();
        assert!(matches!(items.as_slice(), [Sel::Face { body, .. }] if body == on), "{feature}: {items:?}");
        h.step(&json!({"key": "Enter"})).unwrap();
        h.frames(2);
        assert!(h.app.dialog.is_none(), "{feature}: OK rebuilds the unchanged feature: {:?}", h.app.dialog.as_ref().map(|d| &d.error));
        let after = volumes(&h);
        assert_eq!(before.len(), after.len(), "{feature}: {before:?} {after:?}");
        for ((name, was), (_, now)) in before.iter().zip(after) {
            assert!((was - now).abs() < 1e-6, "{feature}: {name} was {was} mm³ and is {now} mm³");
        }
    }
}

/// A Delete Face whose body is gone opens with no face picked, not with a face of that name on
/// another body, which OK then deleted (#44854).
#[test]
fn edit_delete_face_without_its_body_picks_no_other_bodys_face() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 40, "height": 20, "body_name": "Block", "name": "Base"})).unwrap();
    let tool = json!({"corner": [10, 10, -5], "length": 20, "width": 20, "height": 30, "operation": "new", "body_name": "Tool"});
    h.app.run("solid.box", tool).unwrap();
    h.app.run("solid.chamfer", json!({"edges": [[10, 10, 10]], "distance": 5, "body": "Tool"})).unwrap();
    h.app.run("solid.combine", json!({"target": "Block", "tools": ["Tool"], "operation": "cut", "keep_tools": true})).unwrap();
    let id = h.app.run("face.delete", json!({"faces": [[12.5, 12.5, 16]], "body": "Block"})).unwrap()["feature"].as_u64().unwrap();
    h.app.run("timeline.suppress", json!({"feature": "Base"})).unwrap();
    h.app.edit_feature(id);
    h.frames(1);
    let items = &h.app.dialog.as_ref().unwrap().inputs.first().unwrap().items;
    assert!(items.is_empty(), "{items:?}");
}

/// Edit Feature of a circular pattern about an edge, in a moved or turned component, finds the
/// edge again where it is shown: the saved axis was looked up at a point already in the world and
/// placed a second time, so OK on an unchanged form picked another edge and turned the copies
/// about it, where the pattern had put them before.
#[test]
fn edit_circular_pattern_about_an_edge_in_a_moved_component_keeps_its_axis() {
    for (placing, matrix) in
        [("moved", json!({"translate": [40, 15, 5]})), ("turned", json!({"matrix": [[0, -1, 0, 10], [1, 0, 0, 20], [0, 0, 1, 3]]}))]
    {
        let mut h = crate::scenario::Harness::new();
        h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
        h.app.run("solid.box", json!({"length": 60, "width": 40, "height": 20, "body_name": "PB"})).unwrap();
        h.app
            .run("solid.box", json!({"corner": [100, 0, 0], "length": 20, "width": 20, "height": 20, "body_name": "B2", "operation": "new"}))
            .unwrap();
        let id = h.app.run("solid.pattern.circular", json!({"bodies": ["B2"], "axis": {"edge": [60, 0, 10]}, "count": 3})).unwrap()["feature"]
            .as_u64()
            .unwrap();
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        let part = occ(&h.app, "Part");
        let mut mv = matrix.clone();
        mv["occurrence"] = json!(part);
        h.app.run("occurrence.move", mv).unwrap();
        h.app.run("component.activate", json!({"component": "Part"})).unwrap();
        let shown = |app: &SolveApp| {
            let state = app.session.world_state().unwrap();
            let bounds: Vec<_> = state.bodies.iter().map(|b| format!("{}: {:?}", b.name, b.mesh().bounds())).collect();
            bounds
        };
        let before = shown(&h.app);
        h.app.edit_feature(id);
        let d = h.app.dialog.take().unwrap();
        crate::dialogs::run_dialog(&mut h.app, &d).unwrap_or_else(|e| panic!("{placing}: {e}"));
        assert_eq!(shown(&h.app), before, "{placing}: after an unchanged OK");
    }
}

/// Edit Feature of a turn about a picked edge, in a moved or turned component, keeps the edge it
/// follows: OK on an unchanged form turned the body about the component's origin instead.
#[test]
fn edit_move_about_an_edge_in_a_moved_component_keeps_the_edge() {
    for (placing, matrix) in
        [("moved", json!({"translate": [40, 15, 5]})), ("turned", json!({"matrix": [[0, -1, 0, 10], [1, 0, 0, 20], [0, 0, 1, 3]]}))]
    {
        let mut h = crate::scenario::Harness::new();
        h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
        h.app.run("solid.box", json!({"length": 60, "width": 40, "height": 20, "body_name": "PB"})).unwrap();
        h.app
            .run("solid.box", json!({"corner": [100, 0, 0], "length": 20, "width": 20, "height": 20, "body_name": "B2", "operation": "new"}))
            .unwrap();
        let id =
            h.app.run("solid.move", json!({"bodies": ["B2"], "about": {"edge": [110, 0, 0], "body": "B2"}, "axis": [0, 0, 1], "angle": 25})).unwrap()
                ["feature"]
                .as_u64()
                .unwrap();
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        let part = occ(&h.app, "Part");
        let mut mv = matrix.clone();
        mv["occurrence"] = json!(part);
        h.app.run("occurrence.move", mv).unwrap();
        h.app.run("component.activate", json!({"component": "Part"})).unwrap();
        let shown = |app: &SolveApp| {
            let state = app.session.world_state().unwrap();
            let bounds: Vec<_> = state.bodies.iter().map(|b| format!("{}: {:?}", b.name, b.mesh().bounds())).collect();
            let kind = serde_json::to_value(&app.session.doc.feature(id).unwrap().kind).unwrap();
            (kind["rotate_about"].clone(), bounds)
        };
        let before = shown(&h.app);
        h.app.edit_feature(id);
        let d = h.app.dialog.take().unwrap();
        crate::dialogs::run_dialog(&mut h.app, &d).unwrap_or_else(|e| panic!("{placing}: {e}"));
        assert_eq!(shown(&h.app), before, "{placing}: after an unchanged OK");
    }
}

/// Edit Feature of a Cone, or of a Scale about a fixed point, in a moved component sends the
/// placement it was saved with, as a Cylinder's does: OK on an unchanged form left a cone and the
/// scaled body where the component's move had put them a second time.
#[test]
fn edit_cone_and_scale_in_a_moved_component_keep_their_saved_placement() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
    h.app.run("solid.box", json!({"length": 60, "width": 40, "height": 20, "body_name": "PB"})).unwrap();
    let cone = h
        .app
        .run(
            "solid.cone",
            json!({"base": [100, 10, 0], "axis": [0, 1, 1], "radius": 5, "top_radius": 2, "height": 10, "operation": "new", "body_name": "Cn"}),
        )
        .unwrap();
    let scale = h.app.run("solid.scale", json!({"bodies": ["PB"], "factor": 1.5, "origin": [5, 5, 5]})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    let part = occ(&h.app, "Part");
    h.app.run("occurrence.move", json!({"occurrence": part, "translate": [40, 15, 5]})).unwrap();
    h.app.run("component.activate", json!({"component": "Part"})).unwrap();
    let placement = |app: &SolveApp, id: u64| {
        let f = app.session.doc.feature(id).unwrap();
        let state = app.session.world_state().unwrap();
        let bounds: Vec<_> = state.bodies.iter().map(|b| format!("{}: {:?}", b.name, b.mesh().bounds())).collect();
        (serde_json::to_value(&f.kind).unwrap(), bounds)
    };
    let mut problems = vec![];
    for (command, id) in [("solid.cone", cone["feature"].as_u64().unwrap()), ("solid.scale", scale["feature"].as_u64().unwrap())] {
        let before = placement(&h.app, id);
        h.app.edit_feature(id);
        let d = h.app.dialog.take().unwrap_or_else(|| panic!("{command}: no form"));
        crate::dialogs::run_dialog(&mut h.app, &d).unwrap_or_else(|e| panic!("{command}: {e}"));
        let after = placement(&h.app, id);
        for key in ["base", "axis", "origin"] {
            if before.0.get(key) != after.0.get(key) {
                problems.push(format!("{command}: {key} {:?} became {:?}", before.0.get(key), after.0.get(key)));
            }
        }
        if before.1 != after.1 {
            problems.push(format!("{command}: the bodies {:?} became {:?}", before.1, after.1));
        }
    }
    assert!(problems.is_empty(), "an unchanged OK changed the placement: {problems:#?}");
}

/// Edit Feature of a Fold or a Jog given by two points, on a sheet in a moved or turned component,
/// sends the two points it was saved with: OK on an unchanged form mapped them a second time, off
/// the sheet, and was refused ("the fold line must lie on a flat face of the sheet").
#[test]
fn edit_fold_and_jog_by_points_in_a_moved_component_keep_their_line() {
    for (placing, matrix) in
        [("moved", json!({"translate": [40, 15, 5]})), ("turned", json!({"matrix": [[0, -1, 0, 10], [1, 0, 0, 20], [0, 0, 1, 3]]}))]
    {
        for (command, params) in [
            ("sheet.fold", json!({"points": [[50, 0, 0], [50, 60, 0]], "angle": 45})),
            ("sheet.jog", json!({"points": [[50, 0, 0], [50, 60, 0]], "offset": 20})),
        ] {
            let mut h = crate::scenario::Harness::new();
            h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
            h.app.run("sketch.create", json!({"plane": "XY", "name": "Base"})).unwrap();
            h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]})).unwrap();
            h.app.run("sketch.finish", json!({})).unwrap();
            h.app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
            let id = h.app.run(command, params).unwrap()["feature"].as_u64().unwrap();
            h.app.run("component.activate", json!({"component": "root"})).unwrap();
            let part = occ(&h.app, "Part");
            let mut mv = matrix.clone();
            mv["occurrence"] = json!(part);
            h.app.run("occurrence.move", mv).unwrap();
            h.app.run("component.activate", json!({"component": "Part"})).unwrap();
            let shown = |app: &SolveApp| {
                let state = app.session.world_state().unwrap();
                let bounds: Vec<_> = state.bodies.iter().map(|b| format!("{:?}", b.mesh().bounds())).collect();
                (serde_json::to_value(&app.session.doc.feature(id).unwrap().kind).unwrap().get("a").cloned(), bounds)
            };
            let before = shown(&h.app);
            h.app.edit_feature(id);
            let d = h.app.dialog.take().unwrap();
            crate::dialogs::run_dialog(&mut h.app, &d).unwrap_or_else(|e| panic!("{command}, {placing}: {e}"));
            assert_eq!(shown(&h.app), before, "{command}, {placing}: after an unchanged OK");
        }
    }
}

/// A crank-rocker four-bar (crank 20, coupler 50, rocker 40, ground pivots 45 apart), built as
/// it stands with the crank at 90°: joints Crank, Crank pin, Rocker pin, Rocker.
fn four_bar() -> SolveApp {
    let mut s = solidcraft_engine_app::session();
    let (p0, o4) = ([0.0, 20.0], [45.0, 0.0]);
    // The rocker pin: where the coupler (50 from the crank pin) meets the rocker (40 from O4).
    let (dx, dy) = (o4[0] - p0[0], o4[1] - p0[1]);
    let l = det::hypot(dx, dy);
    let a = (2500.0 - 1600.0 + l * l) / (2.0 * l);
    let h = (2500.0 - a * a).sqrt();
    let q0 = [p0[0] + dx * a / l - dy * h / l, p0[1] + dy * a / l + dx * h / l];
    for (name, at) in [("Ground", [0.0, 0.0]), ("Crank", p0), ("Coupler", q0), ("Rocker", o4)] {
        s.execute("component.activate", &json!({"component": "root"})).unwrap();
        s.execute("component.create", &json!({ "name": name })).unwrap();
        s.execute("solid.box", &json!({"length": 2, "width": 2, "height": 2, "corner": [at[0], at[1], -5]})).unwrap();
    }
    s.execute("component.activate", &json!({"component": "root"})).unwrap();
    s.execute("occurrence.ground", &json!({"occurrence": "Ground:1", "grounded": true})).unwrap();
    for (name, a, b, p) in [
        ("Crank", "Ground", "Crank", [0.0, 0.0]),
        ("Crank pin", "Crank", "Coupler", p0),
        ("Rocker pin", "Coupler", "Rocker", q0),
        ("Rocker", "Ground", "Rocker", o4),
    ] {
        let at = |o: &str| json!({"occurrence": o, "point": [p[0], p[1], 0], "z": [0, 0, 1]});
        s.execute("joint.create", &json!({"type": "revolute", "a": at(a), "b": at(b), "flip": true, "name": name})).unwrap();
    }
    SolveApp::new(s, Services::default())
}

/// Drive Joints says where a drive stopped short and why: the preview names the loop that can't
/// close further, OK says it on the status line, and a drive within reach says nothing.
#[test]
fn drive_says_where_a_loop_stopped_it() {
    let mut app = four_bar();
    let colors = crate::preview::Colors {
        body: [1, 1, 1, 255],
        added: [2, 2, 2, 255],
        new_body: [2, 2, 2, 255],
        removed: [3, 3, 3, 100],
        lost: [5, 5, 5, 100],
        selected: [7, 7, 7, 255],
        mirrored: [6, 6, 6, 100],
        edge: [0, 0, 0, 255],
        ghost: true,
        tint_new: true,
        cut_tint: true,
        replaced_ghost: true,
        glass_new: false,
        style: 0,
        wire_edge: [0, 0, 0, 255],
        hidden_edge: [0, 0, 0, 255],
    };
    let rocker = app.session.doc.assembly.joints.iter().position(|j| j.name == "Rocker").unwrap();
    let mut d = drive_joint(&app, app.session.doc.assembly.joints[rocker].id).unwrap();
    let ask = |d: &mut Dialog, v: &str| {
        if let Kind::Assembly(Asm::Drive { values, .. }) = &mut d.kind {
            values[0] = v.into();
        }
    };
    // Within its swing: no stop.
    ask(&mut d, "20 deg");
    let b = world_preview(&app.session, &apply_commands(&app, &d).unwrap(), colors).unwrap().unwrap();
    assert!(b.stopped.is_none());
    // Past its toggle position (about +50.4° from where it stands).
    ask(&mut d, "100 deg");
    let b = world_preview(&app.session, &apply_commands(&app, &d).unwrap(), colors).unwrap().unwrap();
    let why = b.stopped.as_ref().and_then(drive_stop).unwrap();
    assert!(why.starts_with("Stopped at 50.") && why.contains("can't close any further"), "{why}");
    // OK drives it there and says so.
    crate::dialogs::run_dialog(&mut app, &d).unwrap();
    let (status, _, error) = app.status.clone().unwrap();
    assert!(status == why && !error, "{status}");
}

/// A contact set stops a drive too: the message names the parts that would pass through each other.
#[test]
fn drive_says_which_parts_a_contact_set_stopped() {
    let mut app = two_boxes();
    let at = |o: &str| json!({"occurrence": o, "point": [30, 10, 5], "z": [1, 0, 0]});
    app.run("joint.create", json!({"type": "slider", "a": at("A"), "b": at("B"), "flip": true, "name": "Rail"})).unwrap();
    app.run("contact.create", json!({"occurrences": ["A:1", "B:1"]})).unwrap();
    let r = app.run("joint.drive", json!({"joint": "Rail", "value": -20})).unwrap();
    let why = drive_stop(&r).unwrap();
    assert!(why.starts_with("Stopped at -1") && why.contains("A:1") && why.contains("B:1") && why.contains("would pass through"), "{why}");
}

/// A drive of a joint in error moves nothing and says what is wrong with it, as `joint.drive`
/// words it (#32602); a drive that moved something, or has no reason, says nothing.
#[test]
fn drive_says_why_a_joint_in_error_moved_nothing() {
    let why = "the face of Base no longer exists";
    assert_eq!(drive_stop(&json!({"moved": false, "reason": why})).as_deref(), Some(why));
    assert_eq!(drive_stop(&json!({"moved": true, "reason": why})), None);
    assert_eq!(drive_stop(&json!({"moved": false})), None);
}

/// The issue's case driven for real: a hinge on a face of B's Foot, whose Foot is then
/// suppressed, so the hinge's face is gone and the joint is in error. Driving it moves nothing,
/// its reply's `reason` is the joint's own error, and the dialog's stop line says that same text.
#[test]
fn driving_a_joint_whose_face_is_gone_moves_nothing_and_says_why() {
    let mut s = Session::default();
    let run = |s: &mut Session, c: &str, p: serde_json::Value| s.execute(c, &p).unwrap_or_else(|e| panic!("{c}: {e}"));
    for (name, x) in [("A", 0), ("B", 20)] {
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": name, "grounded": false}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]}));
    }
    run(&mut s, "solid.box", json!({"length": 6, "width": 6, "height": 3, "corner": [22, 2, -2], "operation": "join", "name": "Foot"}));
    let a = s.doc.occurrence_of(s.doc.find_component("A").unwrap()).unwrap().id;
    run(&mut s, "occurrence.ground", json!({"occurrence": a, "grounded": true}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let hinge =
        json!({"type": "revolute", "name": "Hinge", "a": {"occurrence": "A", "face": [5, 5, 10]}, "b": {"occurrence": "B", "face": [25, 5, -2]}});
    run(&mut s, "joint.create", hinge);
    let moving = run(&mut s, "joint.drive", json!({"joint": "Hinge", "value": 30}));
    assert_eq!(drive_stop(&moving), None, "a hinge that turns says nothing: {moving}");
    run(&mut s, "timeline.suppress", json!({"feature": "Foot"}));
    let reply = run(&mut s, "joint.drive", json!({"joint": "Hinge", "value": 60}));
    assert_eq!(reply["moved"], json!(false), "{reply}");
    let reason = reply["reason"].as_str().unwrap_or_else(|| panic!("a reason: {reply}"));
    assert!(reason.contains("no longer exists"), "the joint's error: {reply}");
    assert_eq!(drive_stop(&reply).as_deref(), Some(reason), "the dialog says the same: {reply}");
}

/// A drive whose joint is joined to nothing grounded moves nothing: the preview row and the
/// status line name the part that floats.
#[test]
fn drive_says_when_its_joint_is_joined_to_nothing_grounded() {
    let mut app = two_boxes();
    for (name, x) in [("C", 100), ("D", 130)] {
        app.run("component.activate", json!({"component": "root"})).unwrap();
        app.run("component.create", json!({ "name": name })).unwrap();
        app.run("solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [x, 0, 0]})).unwrap();
    }
    let at = |o: &str, x: f64| json!({"occurrence": o, "point": [x, 10, 5], "z": [1, 0, 0]});
    app.run("joint.create", json!({"type": "slider", "a": at("A", 30.0), "b": at("B", 30.0), "flip": true, "name": "Rail"})).unwrap();
    app.run("joint.create", json!({"type": "revolute", "a": at("C", 130.0), "b": at("D", 130.0), "flip": true, "name": "Turn"})).unwrap();
    let turn = app.session.doc.assembly.joints.iter().find(|j| j.name == "Turn").unwrap().id;
    let mut d = drive_joint(&app, turn).unwrap();
    if let Kind::Assembly(Asm::Drive { values, .. }) = &mut d.kind {
        values[0] = "45 deg".into();
    }
    let colors = crate::preview::Colors {
        body: [1, 1, 1, 255],
        added: [2, 2, 2, 255],
        new_body: [2, 2, 2, 255],
        removed: [3, 3, 3, 100],
        lost: [5, 5, 5, 100],
        selected: [7, 7, 7, 255],
        mirrored: [6, 6, 6, 100],
        edge: [0, 0, 0, 255],
        ghost: true,
        tint_new: true,
        cut_tint: true,
        replaced_ghost: true,
        glass_new: false,
        style: 0,
        wire_edge: [0, 0, 0, 255],
        hidden_edge: [0, 0, 0, 255],
    };
    let b = world_preview(&app.session, &apply_commands(&app, &d).unwrap(), colors).unwrap().unwrap();
    let why = b.stopped.as_ref().and_then(drive_stop).unwrap();
    assert!(why.starts_with("Moves nothing") && why.contains("C:1"), "{why}");
    crate::dialogs::run_dialog(&mut app, &d).unwrap();
    assert_eq!(app.status.clone().map(|(status, _, error)| (status, error)), Some((why, false)));
}

/// Drive Joints opens on the joint picked in the browser; with none picked, on the first joint
/// that moves.
#[test]
fn drive_opens_on_the_picked_joint() {
    let mut app = four_bar();
    let drive_on = |app: &mut SolveApp| {
        app.dialog = None;
        app.start("joint.drive");
        match &app.dialog.as_ref().unwrap().kind {
            Kind::Assembly(Asm::Drive { joint, .. }) => app.session.doc.assembly.joints[*joint].name.clone(),
            k => panic!("{k:?}"),
        }
    };
    assert_eq!(drive_on(&mut app), "Crank");
    let rocker = app.session.doc.assembly.joints.iter().find(|j| j.name == "Rocker").unwrap().id;
    pick_joint(&mut app, rocker, false);
    assert_eq!(drive_on(&mut app), "Rocker");
    // A rigid joint picked: it opens on that one, to say why it can't drive it (#6981).
    app.run("joint.as_built", json!({"type": "rigid", "a": "Ground", "b": "Crank", "name": "Lock"})).unwrap();
    let lock = app.session.doc.assembly.joints.iter().find(|j| j.name == "Lock").unwrap().id;
    pick_joint(&mut app, lock, false);
    assert_eq!(drive_on(&mut app), "Lock");
    // Motion Trace still starts on a joint that moves.
    app.dialog = None;
    app.start("motion.trace");
    match &app.dialog.as_ref().unwrap().kind {
        Kind::Assembly(Asm::Trace(f)) => assert_eq!(app.session.doc.assembly.joints[f.joint].name, "Crank"),
        k => panic!("{k:?}"),
    }
}

/// Drive Joints in a design whose only joint is rigid (#6981): it opens on that joint and says it
/// holds its parts still and how to let them move, runs no drive (no preview error, no Create
/// Issue, OK off), and its Edit Joint button turns the dialog into Edit Joint on that joint.
#[test]
fn drive_on_a_rigid_joint_says_why_and_offers_edit_joint() {
    let mut h = crate::scenario::Harness::new();
    *h.app = two_boxes();
    let at = |o: &str| json!({"occurrence": o, "point": [25, 10, 5], "z": [1, 0, 0]});
    h.app.run("joint.create", json!({"type": "rigid", "a": at("A"), "b": at("B"), "name": "Glue"})).unwrap();
    let glue = h.app.session.doc.assembly.joints[0].id;
    h.app.start("joint.drive");
    h.frames(4);
    let d = h.app.dialog.clone().unwrap();
    let e = apply_commands(&h.app, &d).unwrap_err();
    assert!(e.contains("Glue") && e.contains("holds its parts still") && e.contains("Revolute") && e.contains("Edit Joint"), "{e}");
    assert!(h.app.preview.error.is_none(), "no drive is previewed");
    assert!(crate::scenario::handle_at("dialog:create_issue").is_none(), "no Create Issue for a rigid joint");
    h.step(&json!({"click": {"handle": "drive:edit_joint"}})).unwrap();
    h.frames(2);
    match &h.app.dialog.as_ref().unwrap().kind {
        Kind::Assembly(Asm::Joint(f)) => assert_eq!(f.editing, Some(glue)),
        k => panic!("{k:?}"),
    }
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs.len(), 4, "the entry point opens a complete edit form");
}

#[test]
fn secondary_alignment_review_drive_entry_restores_all_four_inputs() {
    let mut h = crate::scenario::Harness::new();
    *h.app = two_boxes();
    h.app.start("joint.create");
    let mut d = h.app.dialog.take().unwrap();
    for p in [Vec3::new(10.0, 10.0, 10.0), Vec3::new(40.0, 10.0, 0.0), Vec3::new(40.0, 20.0, 5.0), Vec3::new(20.0, 10.0, 5.0)] {
        d.pick(&h.app.session, face_sel(&h.app.session, p).unwrap());
    }
    crate::dialogs::run_dialog(&mut h.app, &d).unwrap();
    let before = h.app.session.doc.clone();
    h.app.start("joint.drive");
    h.frames(4);
    h.step(&json!({"click":{"handle":"drive:edit_joint"}})).unwrap();
    h.frames(2);
    let edit = h.app.dialog.as_ref().unwrap();
    assert_eq!(edit.inputs.len(), 4, "Drive's Edit Joint must transfer the selection inputs as well as the form kind");
    assert!(edit.inputs.iter().take(2).all(|input| !input.items.is_empty()));
    // Reopened alignment fields display their persisted identity rather than a transient Sel.
    assert!(stored_alignment(&edit.kind, 2).is_some());
    assert!(stored_alignment(&edit.kind, 3).is_some());
    assert!(crate::scenario::handle_at("dialog:clear:dialog.alignment_1_optional").is_some());
    assert!(crate::scenario::handle_at("dialog:clear:dialog.alignment_2_optional").is_some());
    let commands = apply_commands(&h.app, edit).unwrap();
    assert_eq!(commands[0].0, "joint.edit");
    let mut scratch = h.app.session.scratch();
    scratch.execute(&commands[0].0, &commands[0].1).unwrap();
    assert_eq!(scratch.doc.assembly.joints, before.assembly.joints);
}

/// Edit Joint from the Drive Joints dialog opens with the joint's two sides, so its offsets can
/// be edited and the edit confirmed (#17196).
#[test]
fn edit_joint_from_drive_joints_keeps_its_two_sides() {
    let mut h = crate::scenario::Harness::new();
    *h.app = two_boxes();
    let at = |o: &str| json!({"occurrence": o, "point": [25, 10, 5], "z": [1, 0, 0]});
    h.app.run("joint.create", json!({"type": "rigid", "a": at("A"), "b": at("B"), "name": "Glue"})).unwrap();
    let glue = h.app.session.doc.assembly.joints[0].id;
    h.app.start("joint.drive");
    h.frames(4);
    h.step(&json!({"click": {"handle": "drive:edit_joint"}})).unwrap();
    h.frames(2);
    let mut d = h.app.dialog.clone().unwrap();
    let Kind::Assembly(Asm::Joint(f)) = &mut d.kind else { panic!("joint form") };
    f.offset[0] = "20 mm".into();
    // The edit can be confirmed: the dialog has the joint's two sides, so nothing is asked for
    // again (without them OK was off and asked for component 1's joint origin).
    let commands = apply_commands(&h.app, &d).unwrap();
    assert_eq!(commands[0].0, "joint.edit");
    assert_eq!(commands[0].1["joint"], json!(glue));
    // Component 1's origin faces +X, so Offset X goes along world Z, which is the joint's -x (#23822).
    assert_eq!((&commands[0].1["offset_x"], &commands[0].1["offset_y"]), (&json!("-(20 mm)"), &json!(0.0)));
    // The two sides are the first two inputs; the Joint dialog holds the alignment references
    // after them, so the sides are read by their place and not by the count of the inputs.
    assert!(d.inputs.len() >= 2, "the Edit Joint dialog keeps its two sides");
    assert_eq!(d.inputs[0].label, "Component 1");
    assert_eq!(d.inputs[1].label, "Component 2");
    assert_eq!(d.inputs[0].items.len(), 1, "the first side keeps its pick");
    assert_eq!(d.inputs[1].items.len(), 1, "the second side keeps its pick");
}

/// A rigid joint has nothing to drive: Drive Joints won't start on it.
#[test]
fn drive_preset_refuses_a_rigid_joint() {
    let mut app = two_boxes();
    let at = |o: &str| json!({"occurrence": o, "point": [25, 10, 5], "z": [1, 0, 0]});
    app.run("joint.create", json!({"type": "rigid", "a": at("A"), "b": at("B"), "name": "Glue"})).unwrap();
    let mut k = Asm::Drive { joint: 0, values: Vec::new(), focus: true, drafts: Default::default() };
    let e = preset(&app.session, &mut k, &json!({"joint": "Glue"})).unwrap_err();
    assert!(e.contains("rigid"), "{e}");
}

fn harness_text(h: &crate::scenario::Harness) -> Vec<String> {
    let mut text = Vec::new();
    for c in &h.shapes {
        crate::test_support::each_shape(&c.shape, &mut |s| {
            if let egui::Shape::Text(t) = s {
                text.push(t.galley.text().to_string());
            }
        });
    }
    text
}

/// Drive Joints filters out 0-DOF and suppressed joints, while still opening on a picked or
/// right-clicked constrained joint to explain why it cannot be driven.
#[test]
fn drive_filters_fully_constrained_joints_and_explains_when_picked() {
    let mut h = crate::scenario::Harness::new();
    *h.app = two_boxes();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app.run("component.create", json!({"name": "C"})).unwrap();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [60, 0, 0]})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    let at = |o: &str, x: f64| json!({"occurrence": o, "point": [x, 10, 5], "z": [1, 0, 0]});
    h.app.run("joint.create", json!({"type": "revolute", "a": at("A", 25.0), "b": at("B", 25.0), "name": "Hinge"})).unwrap();
    h.app.run("joint.create", json!({"type": "rigid", "a": at("A", 25.0), "b": at("B", 25.0), "name": "Lock"})).unwrap();
    h.app.run("joint.create", json!({"type": "slider", "a": at("A", 40.0), "b": at("C", 40.0), "name": "Rail"})).unwrap();
    let hinge = h.app.session.doc.assembly.joints.iter().find(|j| j.name == "Hinge").unwrap().id;
    let rail = h.app.session.doc.assembly.joints.iter().find(|j| j.name == "Rail").unwrap().id;

    assert_eq!(drivable(&h.app.session), [2], "only Rail can move");
    h.app.start("joint.drive");
    match &h.app.dialog.as_ref().unwrap().kind {
        Kind::Assembly(Asm::Drive { joint, .. }) => assert_eq!(h.app.session.doc.assembly.joints[*joint].id, rail),
        k => panic!("{k:?}"),
    }
    let mut k = Asm::Drive { joint: 2, values: Vec::new(), focus: true, drafts: Default::default() };
    let err = preset(&h.app.session, &mut k, &json!({"joint": "Hinge"})).unwrap_err();
    assert!(err.contains("fully constrained"), "{err}");

    // Picking or right-clicking the 0-DOF Hinge opens on it with a notice and Edit Joint button.
    pick_joint(&mut h.app, hinge, false);
    h.app.start("joint.drive");
    h.frames(4);
    let d = h.app.dialog.clone().unwrap();
    let err = apply_commands(&h.app, &d).unwrap_err();
    assert!(err.contains("Hinge") && err.contains("fully constrained"), "{err}");
    assert!(h.app.preview.error.is_none(), "no drive is previewed");
    assert!(crate::scenario::handle_at("dialog:create_issue").is_none());
    let text = harness_text(&h);
    assert!(text.iter().any(|t| t.contains("fully constrained")), "{text:?}");
    h.step(&json!({"click": {"handle": "drive:edit_joint"}})).unwrap();
    h.frames(2);
    match &h.app.dialog.as_ref().unwrap().kind {
        Kind::Assembly(Asm::Joint(f)) => assert_eq!(f.editing, Some(hinge)),
        k => panic!("{k:?}"),
    }

    // Opening on a 0-DOF tagged constraint via drive_joint offers Edit Constraint.
    h.app.dialog = None;
    h.app.tree.picked_joints.clear();
    h.app
        .run("assembly.constraint.create", json!({"type": "mate", "a": {"occurrence": "A:1", "face": [10, 10, 10]}, "b": {"occurrence": "B:1", "face": [40, 10, 10]}, "name": "MateAB"}))
        .unwrap();
    let mate = h.app.session.doc.assembly.joints.iter().find(|j| j.name == "MateAB").unwrap().id;
    h.app.dialog = drive_joint(&h.app, mate);
    h.frames(4);
    let err = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap_err();
    assert!(err.contains("MateAB") && err.contains("fully constrained"), "{err}");
    h.step(&json!({"click": {"handle": "drive:edit_joint"}})).unwrap();
    h.frames(2);
    assert!(matches!(&h.app.dialog.as_ref().unwrap().kind, Kind::Assembly(Asm::Constrain(_))));
}

/// A joint between two parts inside a flexible subassembly has both sides on the subassembly's
/// occurrence: Drive Joints lists it and drives it, as `joint.drive` does (#26333).
#[test]
fn drive_lists_a_joint_inside_a_flexible_subassembly() {
    let dir = std::env::temp_dir().join(format!("solidcraft-drive-flexible-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (base, arm, hinge) = (dir.join("base.sc"), dir.join("arm.sc"), dir.join("hinge.sc"));
    for (path, size) in [(&base, [40, 20, 5]), (&arm, [30, 4, 4])] {
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length": size[0], "width": size[1], "height": size[2], "corner": [0, 0, 0]})).unwrap();
        s.execute("file.save", &json!({"path": path})).unwrap();
    }
    let mut s = solidcraft_engine_app::session();
    s.execute("component.insert_design", &json!({"path": base, "structure": true})).unwrap();
    s.execute("component.insert_design", &json!({"path": arm, "translate": [0, 8, 5], "structure": true})).unwrap();
    let at = |part: &str| json!({"occurrence": part, "point": [0, 10, 7], "z": [0, 0, 1]});
    s.execute("joint.create", &json!({"type": "revolute", "name": "Hinge", "limits": [[-90, 90]], "a": at("base"), "b": at("arm")})).unwrap();
    s.execute("file.save", &json!({"path": hinge})).unwrap();

    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.run("component.insert_design", json!({"path": hinge, "structure": true})).unwrap();
    h.app.run("component.link_mode", json!({"component": "hinge", "flexible": true})).unwrap();
    let joint = h.app.session.doc.assembly.joints.first().cloned().unwrap();
    assert_eq!((joint.name.as_str(), joint.a.occurrence), ("Hinge", joint.b.occurrence), "both sides on the subassembly");
    assert_ne!(joint.a.part(), joint.b.part());

    assert_eq!(drivable(&h.app.session), [0]);
    let mut k = Asm::Drive { joint: 0, values: Vec::new(), focus: true, drafts: Default::default() };
    preset(&h.app.session, &mut k, &json!({"joint": "Hinge", "values": [45]})).unwrap();
    h.app.start("joint.drive");
    h.frames(4);
    let d = h.app.dialog.clone().unwrap();
    match &d.kind {
        Kind::Assembly(Asm::Drive { joint, .. }) => assert_eq!(*joint, 0),
        k => panic!("{k:?}"),
    }
    let commands = apply_commands(&h.app, &d).unwrap();
    assert!(commands.iter().any(|(id, _)| id == "joint.drive"), "{commands:?}");
    let text = harness_text(&h);
    assert!(!text.iter().any(|t| t.contains("fully constrained")), "{text:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A window on a design with `unit.sc` inserted flexible: a slider "Slide" from a grounded Base to
/// a Block, limits 0 to 40 mm. Gives the joint's id too.
fn flexible_slider(name: &str) -> (crate::scenario::Harness, u64) {
    let dir = std::env::temp_dir().join(format!("solidcraft-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let unit = dir.join("unit.sc");
    let mut s = solidcraft_engine_app::session();
    for (part, size, z) in [("Base", [60, 20, 10], 0), ("Block", [20, 20, 10], 10)] {
        s.execute("component.create", &json!({"name": part})).unwrap();
        s.execute("solid.box", &json!({"length": size[0], "width": size[1], "height": size[2], "corner": [0, 0, z]})).unwrap();
        s.execute("component.activate", &json!({"component": "root"})).unwrap();
    }
    s.execute("occurrence.ground", &json!({"occurrence": "Base:1", "grounded": true})).unwrap();
    let at = |part: &str| json!({"occurrence": part, "point": [10, 10, 10], "z": [1, 0, 0]});
    let joint = json!({"type": "slider", "name": "Slide", "limits": [[0, 40]], "flip": false, "a": at("Base:1"), "b": at("Block:1")});
    s.execute("joint.create", &joint).unwrap();
    s.execute("file.save", &json!({"path": unit})).unwrap();

    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.run("component.insert_design", json!({"path": unit, "flexible": true})).unwrap();
    let id = h.app.session.doc.assembly.joints[0].id;
    let _ = std::fs::remove_dir_all(&dir);
    (h, id)
}

/// The open Edit Joint window's form.
fn joint_form(h: &mut crate::scenario::Harness) -> &mut JointForm {
    match &mut h.app.dialog.as_mut().unwrap().kind {
        Kind::Assembly(Asm::Joint(f)) => f,
        other => panic!("expected a joint dialog, not {other:?}"),
    }
}

/// #45568: Animate Joint plays a joint that a flexible subassembly has from its linked design, as
/// `joint.drive` moves it. It showed the refusal of `joint.edit` instead, and nothing moved. Stop
/// puts the part back, and OK with nothing changed closes the window and leaves the design as it was.
#[test]
fn animate_joint_plays_a_joint_of_a_flexible_linked_subassembly() {
    let (mut h, id) = flexible_slider("animate-linked");
    let (before, undo) = (h.app.session.doc.to_json(), h.app.session.undo.len());
    let items = crate::context_menu::items(&h.app, &crate::context_menu::Target::Joint { id });
    let animate = items.iter().find(|i| i.id == "ui.animateJoint").unwrap();
    crate::context_menu::run_item(&mut h.app, animate, Pos2::ZERO);
    assert!(joint_form(&mut h).animate);
    let mut steps = std::collections::BTreeSet::new();
    for _ in 0..60 {
        h.frames_after_preview(1);
        assert_eq!(h.app.preview.error, None);
        steps.insert((joint_form(&mut h).phase * 48.0).round() as i64);
    }
    assert!(steps.len() > 10, "it plays: {} steps", steps.len());

    // A round starts at the joint's minimum and is at its maximum halfway: the Block goes there.
    let at = |s: &Session| {
        let world = s.world_state().unwrap();
        world.bodies.iter().map(|b| b.mesh_bounds().min.x).collect::<Vec<_>>()
    };
    let rest = at(&h.app.session);
    for (phase, along) in [(0.0, 0.0), (0.5, 40.0)] {
        joint_form(&mut h).phase = phase;
        let cmds = preview_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        assert_eq!(cmds.iter().map(|(c, _)| c.as_str()).collect::<Vec<_>>(), ["joint.drive"], "{cmds:?}");
        let mut played = h.app.session.scratch();
        played.execute(&cmds[0].0, &cmds[0].1).unwrap();
        let moved = at(&played);
        assert!((moved[0] - rest[0]).abs() < 1e-6 && (moved[1] - rest[1] - along).abs() < 1e-6, "{phase}: {rest:?} {moved:?}");
    }

    joint_form(&mut h).animate = false;
    h.frames_after_preview(3);
    assert!(h.app.preview.error.is_none() && !h.app.preview.active, "stopped: the part is back, nothing is refused");
    h.step(&json!({"click": {"handle": "dialog:OK"}})).unwrap();
    h.frames_after_preview(4);
    assert!(h.app.dialog.is_none(), "OK closes it");
    assert_eq!((h.app.session.doc.to_json(), h.app.session.undo.len()), (before, undo), "nothing was changed");
}

/// The linked design keeps the joint's own settings: one changed in Edit Joint is refused with the
/// way to change it, also while the motion plays, and put back the joint plays on.
#[test]
fn a_setting_changed_on_a_linked_designs_joint_is_still_refused() {
    let (mut h, id) = flexible_slider("edit-linked");
    h.app.dialog = animate_joint(&h.app, id);
    h.frames_after_preview(4);
    assert_eq!(h.app.preview.error, None);
    let changes: [(&str, fn(&mut JointForm) -> &mut String, &str); 4] = [
        ("Maximum", |f| &mut f.limits[0].2, "30 mm"),
        ("Offset X", |f| &mut f.offset[0], "5 mm"),
        ("Offset Z", |f| &mut f.offset[2], "5 mm"),
        ("Name", |f| &mut f.name, "Rail"),
    ];
    for (what, field, value) in changes {
        let was = std::mem::replace(field(joint_form(&mut h)), value.into());
        h.frames_after_preview(6);
        let error = h.app.preview.error.clone().unwrap_or_default();
        assert!(error.contains("change it in that design"), "{what}: {error}");
        *field(joint_form(&mut h)) = was;
        h.frames_after_preview(6);
        assert_eq!(h.app.preview.error, None, "{what} put back");
    }
    // Find Limits fills in limits for the joint to keep, so it is refused as well.
    let inputs = h.app.dialog.as_ref().unwrap().inputs.clone();
    let mut form = joint_form(&mut h).clone();
    find_limits(&h.app, &mut form, id, &inputs);
    let note = form.found_note.unwrap_or_default();
    assert!(note.contains("change it in that design"), "{note}");
}

/// When every joint is fully constrained (and none is picked), Drive Joints reports that nothing
/// can be driven; when a suppressed joint is picked, it says it is suppressed.
#[test]
fn drive_reports_all_constrained_and_suppressed_joints() {
    let mut h = crate::scenario::Harness::new();
    *h.app = two_boxes();
    let at = |o: &str| json!({"occurrence": o, "point": [25, 10, 5], "z": [1, 0, 0]});
    h.app.run("joint.create", json!({"type": "revolute", "a": at("A"), "b": at("B"), "name": "Hinge"})).unwrap();
    h.app.run("joint.create", json!({"type": "rigid", "a": at("A"), "b": at("B"), "name": "Lock"})).unwrap();
    assert!(drivable(&h.app.session).is_empty());

    h.app.start("joint.drive");
    h.frames(4);
    let err = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap_err();
    assert!(err.contains("fully constrained"), "{err}");
    let text = harness_text(&h);
    assert!(text.iter().any(|t| t.contains("All joints are fully constrained")), "{text:?}");

    h.app.dialog = None;
    let hinge = h.app.session.doc.assembly.joints[0].id;
    h.app.run("joint.edit", json!({"joint": hinge, "suppressed": true})).unwrap();
    let mut k = Asm::Drive { joint: 0, values: Vec::new(), focus: true, drafts: Default::default() };
    let err = preset(&h.app.session, &mut k, &json!({"joint": "Hinge"})).unwrap_err();
    assert!(err.contains("suppressed"), "{err}");

    pick_joint(&mut h.app, hinge, false);
    h.app.start("joint.drive");
    h.frames(4);
    let err = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap_err();
    assert!(err.contains("Hinge") && err.contains("suppressed"), "{err}");
    assert!(crate::scenario::handle_at("drive:edit_joint").is_none());
}

/// Motion Trace on the four-bar: a pick on the coupler and the first joint (the crank) driven a
/// turn give the trace's parameters, and OK keeps the path as a 3D sketch spline. A pick on the
/// coupler where an exploded view shows it traces from where the coupler is placed.
#[test]
fn motion_trace_keeps_the_picked_point_path() {
    let mut app = four_bar();
    let coupler = occ(&app, "Coupler");
    let top = |app: &SolveApp| {
        let b = occurrence_bounds(&app.session, &[coupler]);
        Vec3::new((b.min.x + b.max.x) / 2.0, (b.min.y + b.max.y) / 2.0, b.max.z)
    };
    let placed = top(&app);
    app.start("motion.trace");
    let mut d = app.dialog.clone().unwrap();
    assert!(apply_commands(&app, &d).is_err(), "no point yet");
    d.pick(&app.session, face_sel(&app.session, placed).unwrap());
    let c = apply_commands(&app, &d).unwrap();
    let (id, p) = &c[0];
    assert_eq!(id, "motion.trace.keep");
    let crank = app.session.doc.assembly.joints.iter().find(|j| j.name == "Crank").unwrap().id;
    assert_eq!((&p["occurrence"], &p["joint"], &p["from"], &p["to"]), (&json!([coupler]), &json!(crank), &json!("0 deg"), &json!("360 deg")), "{p}");
    let at = |p: &Value| Vec3::new(p["point"][0].as_f64().unwrap(), p["point"][1].as_f64().unwrap(), p["point"][2].as_f64().unwrap());
    assert!(at(p).dist(placed) < 1e-6, "{p}");
    let mut scratch = app.session.scratch();
    scratch.param_check = solidcraft_engine::schema::ParamCheck::Strict;
    let preview = scratch.execute("motion.trace", &super::trace::preview_params(p.clone())).unwrap();
    assert!(preview["samples"] == 100 && preview["stopped_at"].is_null(), "{preview}");
    crate::dialogs::run_dialog(&mut app, &d).unwrap();
    let sketch = app.session.doc.find_feature("Motion Trace1").unwrap().id;
    let wire = app.session.doc.sketch(sketch).unwrap().wires[0].clone();
    assert_eq!(wire.fit.len(), 100);
    assert_eq!(wire.fit.first(), wire.fit.last(), "a full turn closes the spline");
    // Exploded: the coupler shows away from its placement; the pick maps back to it.
    app.run("explode.create", json!({"name": "Apart", "scale": 1})).unwrap();
    app.run("explode.show", json!({"view": "Apart"})).unwrap();
    let shown = top(&app);
    assert!(shown.dist(placed) > 1.0, "the exploded view moves the coupler");
    app.start("motion.trace");
    let mut d = app.dialog.clone().unwrap();
    d.pick(&app.session, face_sel(&app.session, shown).unwrap());
    let p = apply_commands(&app, &d).unwrap()[0].1.clone();
    assert!(at(&p).dist(placed) < 1e-6, "{p}");
    // The preview is drawn moved with the coupler: it starts at the point picked where it shows.
    let start = app.session.scratch().execute("motion.trace", &p).unwrap()["points"][0].clone();
    let (_, _, seen, put) = trace::placement(&app.session, &d.inputs).unwrap();
    let drawn = {
        use solidcraft_engine::doc::{apply_point, mat_inverse};
        apply_point(&seen, apply_point(&mat_inverse(&put).unwrap(), at(&json!({"point": start}))))
    };
    assert!(drawn.dist(shown) < 1e-6, "{drawn:?} wants {shown:?}");
    // The dialog retained the picked face, rather than its old coordinates. Resizing that
    // part raises its top face and the whole saved trajectory by the same amount.
    let component = app.session.doc.find_component("Coupler").unwrap();
    let height = app
        .session
        .doc
        .features
        .iter()
        .find(|f| f.component == component && matches!(f.kind, solidcraft_engine::doc::FeatureKind::Box { .. }))
        .unwrap()
        .param_names[2]
        .clone();
    app.run("parameters.change", json!({"name":height,"expression":"4 mm"})).unwrap();
    let updated = &app.session.doc.sketch(sketch).unwrap().wires[0].fit;
    assert!(updated.len() == wire.fit.len() && updated.iter().zip(&wire.fit).all(|(a, b)| (*a - *b - Vec3::new(0.0, 0.0, 2.0)).len() < 1e-6));
}

#[test]
fn inch_joint_offsets_limits_and_drive_values_keep_their_units() {
    let mut app = two_boxes();
    app.run("document.units", json!({"units":"in"})).unwrap();
    app.start("joint.create");
    let mut d = app.dialog.clone().unwrap();
    d.pick(&app.session, face_sel(&app.session, Vec3::new(10.0, 10.0, 10.0)).unwrap());
    d.pick(&app.session, face_sel(&app.session, Vec3::new(40.0, 10.0, 0.0)).unwrap());
    let Kind::Assembly(Asm::Joint(f)) = &mut d.kind else { panic!("no joint") };
    f.kind = TYPES.iter().position(|t| *t == "slider").unwrap();
    f.fit_limits(&app.session.doc);
    assert_eq!((f.limits[0].1.as_str(), f.limits[0].2.as_str()), ("0 in", "20 in"));
    f.offset[0] = "0.25".into();
    f.offset[2] = "2 mm".into();
    f.limits[0] = (true, "0".into(), "0.5".into());
    let (_, p) = apply_commands(&app, &d).unwrap().remove(0);
    assert_eq!(p["offset"], json!("2 mm"));
    assert_eq!(p["limits"], json!([["0 in", "0.5 in"]]));
    assert!(p["a"]["face"].is_array(), "{p}");
    // Offset X (world X) is the joint's own y on A's top face (#23822).
    assert_eq!((&p["offset_x"], &p["offset_y"]), (&json!(0.0), &json!("0.25 in")));
    app.run("joint.create", p).unwrap();
    let joint = app.session.doc.assembly.joints[0].id;
    app.start("joint.drive");
    let mut d = app.dialog.clone().unwrap();
    let Kind::Assembly(Asm::Drive { values, .. }) = &mut d.kind else { panic!("no drive") };
    values[0] = "0.25".into();
    let (_, p) = apply_commands(&app, &d).unwrap().remove(0);
    assert_eq!(p["values"], json!(["0.25 in"]));
    app.run("joint.drive", p).unwrap();
    let actual = app.session.doc.assembly.joints.iter().find(|j| j.id == joint).unwrap().values[0];
    assert!((actual - 6.35).abs() < 1e-9, "{actual}");
    let edit = edit_joint(&app, joint).unwrap();
    let Kind::Assembly(Asm::Joint(f)) = edit.kind else { panic!("no edit") };
    assert_eq!(f.offset[0], "0.25 in");
    assert_eq!((f.limits[0].1.as_str(), f.limits[0].2.as_str()), ("0 in", "0.5 in"));
}

/// Move history along starts off; ticked, OK asks for it, and the box's own feature goes into the
/// new component with no body transfer (#37135).
#[test]
fn components_from_bodies_dialog_moves_the_history_along() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Block"})).unwrap();
    h.step(&json!({"start":"component.from_bodies"})).unwrap();
    h.step(&json!({"widget":solidcraft_ui_text::tr_by_id("ui.select_all")})).unwrap();
    h.step(&json!({"widget":solidcraft_ui_text::tr_by_id("ui.components_from_bodies_history")})).unwrap();
    let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands, vec![("component.from_bodies".into(), json!({"bodies":["Block"],"history":true}))]);
    h.step(&json!({"key":"Enter"})).unwrap();
    h.frames(4);
    assert!(h.app.dialog.is_none());
    let doc = &h.app.session.doc;
    assert_eq!(doc.features.len(), 1, "no body transfer");
    assert_eq!(doc.features[0].component, doc.components.last().unwrap().id);
}

/// The Assemble ribbon must open a body picker, without executing the JSON command yet.
#[test]
fn components_from_bodies_dialog_select_all_cancel_and_ok() {
    let mut h = crate::scenario::Harness::new();
    for x in [0, 30] {
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"corner":[x,0,0]})).unwrap();
    }
    let before = h.app.session.doc.clone();
    let names: Vec<_> = h.app.session.model.state().bodies.iter().map(|body| body.name.to_string()).collect();
    h.step(&json!({"start":"component.from_bodies"})).unwrap();
    let d = h.app.dialog.as_ref().expect("From Bodies opens a dialog");
    assert!(matches!(d.kind, Kind::Assembly(Asm::FromBodies { history: false })));
    assert!(apply_commands(&h.app, d).is_err(), "OK requires at least one body");
    assert_eq!(h.app.session.doc, before);
    h.step(&json!({"widget":solidcraft_ui_text::tr_by_id("ui.select_all")})).unwrap();
    let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands, vec![("component.from_bodies".into(), json!({"bodies":names}))]);
    if let Ok(path) = std::env::var("SOLIDCRAFT_COMPONENTS_DIALOG_EVIDENCE") {
        let ctx = crate::fonts::test_context();
        let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 720.0));
        let mut textures = Default::default();
        for frame in 0..6 {
            let mut output = ctx.run_ui(egui::RawInput { screen_rect: Some(bounds), ..Default::default() }, |ui| {
                h.app.logic(ui.ctx());
                h.app.ui(ui);
            });
            crate::ui_kit::test_textures_update(&mut textures, &output.textures_delta);
            output.textures_delta.clear();
            if frame == 5 {
                crate::ui_kit::test_raster(&ctx, output.shapes, output.pixels_per_point, bounds, &textures).save(&path).unwrap();
            }
        }
    }
    h.step(&json!({"widget":"Cancel"})).unwrap();
    assert!(h.app.dialog.is_none());
    assert_eq!(h.app.session.doc, before, "Cancel makes no components");
    // Existing body picks seed the same standard multi-selection input.
    h.app.session.selection = vec![Sel::Body { name: names[0].clone() }];
    h.step(&json!({"start":"component.from_bodies"})).unwrap();
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs[0].items.body_names(), vec![names[0].clone()]);
    h.step(&json!({"widget":solidcraft_ui_text::tr_by_id("ui.select_all")})).unwrap();
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none());
    for name in &names {
        let component = h.app.session.doc.find_component(name).expect("one component per body");
        assert_eq!(h.app.session.doc.model_body_component(h.app.session.model.state().body(name).unwrap()), component);
    }
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.doc, before, "the dialog applies one undoable command");
}

/// Edit Joint's Find Limits on a door hinged at the origin with a block in its way: clicked in
/// the Limits section, it fills both limits from where the door meets the block each way round
/// (rounded toward the door's value, so they stay clear), says what stopped each side under the
/// row, and OK keeps them. The design is not changed until then.
#[test]
fn find_limits_fills_the_limits_from_where_the_door_meets_the_block() {
    let mut s = solidcraft_engine_app::session();
    for (name, corner, size) in [("Door", [0, 0, 0], [100, 4, 50]), ("Block", [60, 30, 0], [20, 20, 50])] {
        for (id, p) in [
            ("component.activate", json!({"component": "root"})),
            ("component.create", json!({"name": name, "grounded": false})),
            ("solid.box", json!({"length": size[0], "width": size[1], "height": size[2], "corner": corner})),
        ] {
            s.execute(id, &p).unwrap();
        }
    }
    let hinge = json!({"type": "revolute", "a": {"occurrence": 0, "point": [0, 0, 0]}, "b": {"occurrence": "Door", "point": [0, 0, 0]}, "flip": true, "name": "Hinge"});
    s.execute("joint.create", &hinge).unwrap();
    let mut app = SolveApp::new(s, Services::default());
    let id = app.session.doc.assembly.joints[0].id;
    app.dialog = edit_joint(&app, id);
    let before = app.session.doc.clone();
    let ctx = crate::fonts::test_context();
    // Tall enough for the whole form: with the Snap points rows, Find Limits is below 1000 points.
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1600.0));
    let frame = |app: &mut SolveApp, events: Vec<egui::Event>| {
        let input = egui::RawInput { screen_rect: Some(screen), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| crate::dialogs::show(app, ui.ctx()));
        // Nothing is painted: drop the texture changes (an unapplied delta panics on drop).
        out.textures_delta.clear();
        out
    };
    let click = |app: &mut SolveApp, text: &str| {
        // The auto-sized dialog takes a few frames to settle.
        for _ in 0..3 {
            frame(app, vec![]);
        }
        let out = frame(app, vec![]);
        let at = text_at(&out, text).unwrap_or_else(|| panic!("no `{text}` to click"));
        let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        frame(app, vec![egui::Event::PointerMoved(at)]);
        frame(app, vec![button(true)]);
        frame(app, vec![button(false)]);
    };
    click(&mut app, &solidcraft_ui_text::tr_label("Limits").to_uppercase());
    click(&mut app, solidcraft_ui_text::tr_by_id("joint.find_limits"));
    assert_eq!(*app.session.doc, *before, "nothing changes until OK");
    let Some(Kind::Assembly(Asm::Joint(f))) = app.dialog.as_ref().map(|d| &d.kind) else { panic!("the dialog stays open") };
    // The door's face 4 mm off its hinge line meets the block's corner (80, 30) opening, and the
    // face through its hinge line the corner (60, 50) a turn back the other way.
    let max = (30f64.det_atan2(80.0) - (4.0 / 80f64.det_hypot(30.0)).det_asin()).to_degrees();
    let min = 50f64.det_atan2(60.0).to_degrees() - 360.0;
    let (lo, hi) = (((min * 10.0) - 1e-6).ceil() / 10.0, ((max * 10.0) + 1e-6).floor() / 10.0);
    assert_eq!(f.limits[0], (true, num(lo, "deg"), num(hi, "deg")), "{:?}", f.found);
    assert!(f.found[0].contains("Door:1") && f.found[0].contains("Block:1") && f.found[0].lines().count() == 2, "{:?}", f.found);
    assert!(f.found_note.is_none(), "{:?}", f.found_note);
    let d = app.dialog.as_ref().unwrap();
    for (id, p) in apply_commands(&app, d).unwrap() {
        app.run(&id, p).unwrap();
    }
    let (a, b) = app.session.doc.assembly.joints[0].limits[0].unwrap();
    assert!((a.to_degrees() - lo).abs() < 1e-9 && (b.to_degrees() - hi).abs() < 1e-9, "{a} {b}");
}

/// A side whose search ran out of work says how far it was checked and leaves its field as it was:
/// the last value checked clear is no limit.
#[test]
fn an_unfinished_limit_is_named_and_not_filled_in() {
    let mut app = two_boxes();
    let (a, b) = (occ(&app, "A"), occ(&app, "B"));
    app.run("joint.create", json!({"type": "slider", "a": {"occurrence": a, "face": [20, 10, 5]}, "b": {"occurrence": b, "face": [30, 10, 5]}}))
        .unwrap();
    let doc = app.session.doc.clone();
    app.dialog = edit_joint(&app, doc.assembly.joints[0].id);
    let Some(Kind::Assembly(Asm::Joint(f))) = app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("the joint's dialog") };
    let before = f.limits.clone();
    let unfinished = json!({"values": [{"index": 0, "value": 0, "min": -3, "max": 4, "min_by": "budget", "max_by": "budget"}]});
    fill_limits(&doc, f, Ok(unfinished));
    assert_eq!(f.limits, before, "the last checked values are not joint limits");
    let lines: Vec<&str> = f.found[0].lines().collect();
    assert!(lines.len() == 2 && lines[0].contains("-3") && lines[1].contains('4'), "{:?}", f.found);
    // The side that was found is filled in beside one that was not; the row is not ticked.
    let half = json!({"values": [{"index": 0, "value": 0, "min": -3, "max": 4, "min_by": "budget", "max_by": {"a": "A:1", "b": "B:1"}}]});
    fill_limits(&doc, f, Ok(half));
    let (on, lo, hi) = &f.limits[0];
    assert!(on == &before[0].0 && lo == &before[0].1 && hi.starts_with('4'), "{:?}", f.limits);
}

/// The search runs on the joint as the dialog has it, not as saved: a door edited to swing the
/// other way (flipped) before Find Limits gets that door's limits, which OK then applies with it.
/// A slider whose way out is free leaves that side's field as it was and the row unticked.
#[test]
fn find_limits_searches_the_joint_as_edited_and_leaves_a_free_side() {
    let mut app = two_boxes();
    let (a, b) = (occ(&app, "A"), occ(&app, "B"));
    app.run("joint.create", json!({"type": "slider", "a": {"occurrence": a, "face": [20, 10, 5]}, "b": {"occurrence": b, "face": [30, 10, 5]}}))
        .unwrap();
    let id = app.session.doc.assembly.joints[0].id;
    let mut d = edit_joint(&app, id).unwrap();
    let Kind::Assembly(Asm::Joint(f)) = &mut d.kind else { panic!("no edit") };
    let untouched = f.limits[0].clone();
    // With the sides as the dialog opened on them (Edit Joint's side picks).
    assert_eq!(d.inputs.len(), 4);
    find_limits(&app, f, id, &d.inputs);
    // B slides into A one way (they touch face to face already: it can't go further) and away
    // from it the other, where nothing is in its way.
    assert_eq!(f.limits[0].0, untouched.0, "one side found: the row stays as it was: {:?}", f.found);
    assert!(f.limits[0].1 == untouched.1 || f.limits[0].2 == untouched.2, "{:?} {:?}", f.limits, f.found);
    assert!(
        f.found[0].contains(solidcraft_ui_text::tr_label("Minimum")) && f.found[0].contains(solidcraft_ui_text::tr_label("Maximum")),
        "{:?}",
        f.found
    );
    assert!(f.found_note.is_none(), "{:?}", f.found_note);
    // Edited after the search, the joint is no longer the one searched (its notes then go).
    let searched = f.searched.clone().expect("what was searched");
    assert!(searched.current(&app, f, &d.inputs));
    f.flip = !f.flip;
    assert!(!searched.current(&app, f, &d.inputs), "a flipped joint is not the one searched");
    f.flip = !f.flip;
    // A form that can't be applied says why instead.
    f.offset[2] = "nonsense".into();
    find_limits(&app, f, id, &d.inputs);
    assert!(f.found_note.is_some() && f.found.is_empty(), "{:?}", f.found_note);
}

/// Compute in Interference intersects and meshes each overlap on the kernel's workers. On the
/// window thread (a 1 MiB stack on Windows) the kernel ran out of stack and the app closed
/// (#11483); here the dialog's own thread has 64 KiB.
#[test]
fn interference_meshes_each_overlap_on_the_kernels_stack() {
    let mut s = solidcraft_engine_app::session();
    crate::test_support::grounded_boxes(&[("A", 0), ("B", 10)], |id, p| s.execute(id, &p).unwrap());
    let r = s.execute("inspect.clearance", &json!({"clearance": 0, "nearest": 1})).unwrap();
    assert_eq!(r["overlaps"].as_array().map(Vec::len), Some(1), "{r}");
    let st = s.world_state().unwrap();
    let meshes = std::thread::Builder::new().stack_size(64 << 10).spawn(move || overlap_meshes(&st, &r)).unwrap().join().unwrap();
    // A's 0..20 and B's 10..30 along X share 10..20.
    let b = meshes.first().map(Mesh::bounds).expect("the shared volume");
    assert_eq!(meshes.len(), 1);
    let near = |p: Vec3, q: [f64; 3]| (p.x - q[0]).abs() < 1e-6 && (p.y - q[1]).abs() < 1e-6 && (p.z - q[2]).abs() < 1e-6;
    assert!(near(b.min, [10.0, 0.0, 0.0]) && near(b.max, [20.0, 20.0, 10.0]), "{b:?}");
}

/// With the app running commands off the window thread, Compute in Interference checks on a
/// thread of its own (a slow pair froze the window until the app was closed, #11483): the
/// overlap and its shared volume arrive in a later frame, and a check of a design changed
/// meanwhile is dropped.
#[test]
fn interference_checks_off_the_window_thread_and_drops_a_check_of_a_changed_design() {
    let mut s = solidcraft_engine_app::session();
    crate::test_support::grounded_boxes(&[("A", 0), ("B", 10)], |id, p| s.execute(id, &p).unwrap());
    let mut app = SolveApp::new(s, Services::default());
    app.apply_off_thread = Some(std::time::Duration::ZERO);
    app.start("inspect.interference");
    let ctx = crate::fonts::test_context();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0));
    let state = |app: &SolveApp| match app.dialog.as_ref().map(|d| &d.kind) {
        Some(Kind::Assembly(Asm::Interference { result, overlaps, check, .. })) => (result.clone(), overlaps.len(), check.is_some()),
        _ => panic!("the dialog stays open"),
    };
    // Compute as its button starts it, then frames until its reply is read.
    let compute = |app: &mut SolveApp, change: bool| {
        let c = interference(app, &[], "0");
        if let Some(Kind::Assembly(Asm::Interference { result, overlaps, check, .. })) = app.dialog.as_mut().map(|d| &mut d.kind) {
            (*result, *overlaps, *check) = (None, Vec::new(), Some(c));
        }
        if change {
            app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [100, 0, 0]})).unwrap();
        }
        for _ in 0..3000 {
            let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ui| crate::dialogs::show(app, ui.ctx()));
            out.textures_delta.clear();
            if !state(app).2 {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the check never came back");
    };
    compute(&mut app, false);
    let (result, overlaps, _) = state(&app);
    let result = result.expect("the check's reply");
    assert_eq!(result["overlaps"].as_array().map(Vec::len), Some(1), "{result}");
    assert_eq!(overlaps, 1, "the shared volume, drawn in red");
    compute(&mut app, true);
    assert_eq!(state(&app), (None, 0, false), "a check of the design before the change is dropped");
}

/// The shared volume Interference draws is made on the design's own kernel, on its thread and on the
/// window's: the probe meets its two boxes, which the program's solidcore cannot read.
#[test]
fn interference_draws_the_overlap_of_a_design_on_a_kernel_of_its_own() {
    use solidcraft_engine::doc::kernel_stamp::RunsOn;
    use solidcraft_engine::kernel::held_kernel::WorkKernel;
    let mut s = solidcraft_engine_app::session();
    let probe = WorkKernel::only(std::sync::Arc::new(solidcraft_kernel_probe::ProbeKernel));
    std::sync::Arc::make_mut(&mut s.doc).runs_on = RunsOn::only(probe);
    crate::test_support::grounded_boxes(&[("A", 0), ("B", 10)], |id, p| s.execute(id, &p).unwrap());
    let mut app = SolveApp::new(s, Services::default());
    for off_thread in [None, Some(std::time::Duration::ZERO)] {
        app.apply_off_thread = off_thread;
        let check = interference(&app, &[], "0");
        let answer = (0..3000).find_map(|_| {
            let answer = check.reply.lock().unwrap().take();
            if answer.is_none() {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            answer
        });
        let (reply, meshes) = answer.expect("the check's reply");
        assert_eq!(reply["overlaps"].as_array().map(Vec::len), Some(1), "{off_thread:?}: {reply}");
        // A's 0..20 and B's 10..30 along X share 10..20.
        let shared: Vec<_> = meshes.iter().map(Mesh::bounds).map(|b| (b.min.x, b.max.x)).collect();
        assert_eq!(shared, [(10.0, 20.0)], "{off_thread:?}");
    }
}

/// Socket Reach (#21884) on the issue's example: Compute checks off the window thread, then the
/// dialog lists the rib that blocks a 19 mm socket over a bolt head and shows the socket's space
/// and the rib's part of it; without the rib the socket is clear and only its space is shown.
#[test]
fn socket_reach_lists_the_rib_in_the_sockets_way_and_shows_its_space() {
    let mut s = solidcraft_engine_app::session();
    s.execute("solid.box", &json!({"corner": [0, 0, 0], "length": 100, "width": 60, "height": 5, "body_name": "Plate"})).unwrap();
    s.execute("solid.cylinder", &json!({"base": [30, 30, 5], "radius": 6.5, "height": 5, "operation": "new", "body_name": "Head"})).unwrap();
    s.execute("solid.box", &json!({"corner": [42, 0, 5], "length": 5, "width": 60, "height": 40, "operation": "new", "body_name": "Wall"})).unwrap();
    let mut app = SolveApp::new(s, Services::default());
    app.apply_off_thread = Some(std::time::Duration::ZERO);
    let ctx = crate::fonts::test_context();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0));
    let check = |app: &mut SolveApp| -> (Value, usize) {
        app.start("inspect.socket_reach");
        let d = app.dialog.as_mut().expect("the dialog opens");
        if let Some(input) = d.inputs.first_mut() {
            input.items = vec![Sel::Edge { body: "Head".into(), index: 0, point: Vec3::new(36.5, 30.0, 10.0) }];
        }
        let c = socket_reach(app, app.dialog.as_ref().map_or(&[][..], |d| &d.inputs[..]), "19", "30", false);
        if let Some(Kind::Assembly(Asm::SocketReach { diameter, length, flip, result, shown, asked, check, .. })) =
            app.dialog.as_mut().map(|d| &mut d.kind)
        {
            (*result, *shown, *check) = (None, Vec::new(), Some(c));
            *asked = (diameter.clone(), length.clone(), *flip);
        }
        for _ in 0..3000 {
            let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ui| crate::dialogs::show(app, ui.ctx()));
            out.textures_delta.clear();
            match app.dialog.as_ref().map(|d| &d.kind) {
                Some(Kind::Assembly(Asm::SocketReach { result: Some(r), shown, check: None, .. })) => return (r.clone(), shown.len()),
                Some(Kind::Assembly(Asm::SocketReach { .. })) => std::thread::sleep(std::time::Duration::from_millis(10)),
                _ => panic!("the dialog stays open"),
            }
        }
        panic!("the check never came back");
    };
    let (clear, shown) = check(&mut app);
    assert_eq!(clear["clear"], json!(true), "{clear}");
    assert_eq!(shown, 1, "the socket's space only");
    // The result is for a 19 mm socket: a wider one makes it stale, and it goes with its shape.
    if let Some(Kind::Assembly(Asm::SocketReach { diameter, .. })) = app.dialog.as_mut().map(|d| &mut d.kind) {
        *diameter = "40".into();
    }
    let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ui| crate::dialogs::show(&mut app, ui.ctx()));
    out.textures_delta.clear();
    assert!(
        matches!(app.dialog.as_ref().map(|d| &d.kind), Some(Kind::Assembly(Asm::SocketReach { result: None, shown, .. })) if shown.is_empty()),
        "a result for another diameter is dropped"
    );
    app.dialog = None;
    app.run("solid.box", json!({"corner": [39, 26, 5], "length": 3, "width": 8, "height": 40, "operation": "new", "body_name": "Rib"})).unwrap();
    let (blocked, shown) = check(&mut app);
    assert_eq!(blocked["blocked"][0]["body"], json!("Rib"), "{blocked}");
    assert_eq!(shown, 2, "the socket's space and the rib's part of it");
}

/// A result shown goes with its shapes when the design changes under it (a rib added by a script
/// or an agent): the dialog never shows the socket clear beside a design where it is blocked.
#[test]
fn socket_reach_drops_its_result_when_the_design_changes() {
    let mut s = solidcraft_engine_app::session();
    s.execute("solid.box", &json!({"corner": [0, 0, 0], "length": 100, "width": 60, "height": 5, "body_name": "Plate"})).unwrap();
    s.execute("solid.cylinder", &json!({"base": [30, 30, 5], "radius": 6.5, "height": 5, "operation": "new", "body_name": "Head"})).unwrap();
    let mut app = SolveApp::new(s, Services::default());
    app.apply_off_thread = Some(std::time::Duration::ZERO);
    let ctx = crate::fonts::test_context();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0));
    app.start("inspect.socket_reach");
    if let Some(input) = app.dialog.as_mut().and_then(|d| d.inputs.first_mut()) {
        input.items = vec![Sel::Edge { body: "Head".into(), index: 0, point: Vec3::new(36.5, 30.0, 10.0) }];
    }
    let c = socket_reach(&app, app.dialog.as_ref().map_or(&[][..], |d| &d.inputs[..]), "19", "30", false);
    if let Some(Kind::Assembly(Asm::SocketReach { diameter, length, flip, result, shown, asked, check, .. })) =
        app.dialog.as_mut().map(|d| &mut d.kind)
    {
        (*result, *shown, *check) = (None, Vec::new(), Some(c));
        *asked = (diameter.clone(), length.clone(), *flip);
    }
    let mut done = false;
    for _ in 0..3000 {
        let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ui| crate::dialogs::show(&mut app, ui.ctx()));
        out.textures_delta.clear();
        if matches!(app.dialog.as_ref().map(|d| &d.kind), Some(Kind::Assembly(Asm::SocketReach { result: Some(_), check: None, .. }))) {
            done = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(done, "the check never came back");
    app.run("solid.box", json!({"corner": [39, 26, 5], "length": 3, "width": 8, "height": 40, "operation": "new", "body_name": "Rib"})).unwrap();
    let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ui| crate::dialogs::show(&mut app, ui.ctx()));
    out.textures_delta.clear();
    assert!(
        matches!(app.dialog.as_ref().map(|d| &d.kind), Some(Kind::Assembly(Asm::SocketReach { result: None, shown, .. })) if shown.is_empty()),
        "the clear result was for the design before the rib"
    );
}

/// The Joint dialog over two boxes, Component 1 taking a pick, in the harness (a real viewport).
fn joint_picking_component_1() -> crate::scenario::Harness {
    let mut h = crate::scenario::Harness::new();
    *h.app = two_boxes();
    h.app.cam.distance = 160.0;
    h.settle();
    h.app.start("joint.create");
    h
}

/// #40808: a right-click on a part while the Joint window is open offers to hide or isolate it, and
/// one beside the parts to show everything again. The window and its picks stay as they are.
#[test]
fn a_right_click_hides_a_part_while_the_joint_window_is_open() {
    use crate::context_menu::{Target, items, run_item};
    let mut h = joint_picking_component_1();
    h.step(&json!({ "click": { "world": [40, 10, 10] } })).unwrap();
    let picks = |h: &crate::scenario::Harness| h.app.dialog.as_ref().unwrap().inputs.iter().map(|i| i.items.clone()).collect::<Vec<_>>();
    let picked = picks(&h);
    assert_eq!(picked.iter().map(Vec::len).sum::<usize>(), 1, "{picked:?}");
    let right_click = |h: &mut crate::scenario::Harness, at: [f64; 3]| {
        h.step(&json!({ "click": { "world": at }, "button": "right" })).unwrap();
        assert!(h.app.viewport.context_menu.is_some(), "a menu at {at:?}");
        let Target::JointPart { body } = h.app.menu.target.clone() else { panic!("{:?}", h.app.menu.target) };
        (body, items(&h.app, &h.app.menu.target))
    };
    let run = |h: &mut crate::scenario::Harness, menu: &[crate::ui_kit::Item], label: &str| {
        let item = menu.iter().find(|i| i.label == label && i.enabled).unwrap_or_else(|| panic!("no {label} in {menu:?}")).clone();
        crate::context_menu::close(&mut h.app);
        run_item(&mut h.app, &item, egui::pos2(0.0, 0.0));
        h.settle();
    };
    let hidden = |h: &crate::scenario::Harness| h.app.session.visibility.hidden_bodies.len();

    let (body, menu) = right_click(&mut h, [10.0, 10.0, 10.0]);
    assert_eq!(menu.iter().map(|i| i.label.as_str()).collect::<Vec<_>>(), ["Show/Hide", "Isolate"]);
    run(&mut h, &menu, "Show/Hide");
    assert!(h.app.session.visibility.hidden_bodies.contains(body.as_ref().expect("the part under the pointer")));
    assert_eq!(picks(&h), picked, "the window keeps its picks");

    // Where the hidden part was there is nothing now.
    let (none, menu) = right_click(&mut h, [10.0, 10.0, 10.0]);
    assert_eq!(none, None);
    run(&mut h, &menu, "Show All");
    assert_eq!(hidden(&h), 0);

    // Show All is offered too when only a joint origin or a weld symbol is hidden.
    let show_all = |h: &crate::scenario::Harness| {
        let menu = items(&h.app, &Target::JointPart { body: None });
        menu.iter().find(|i| i.label == "Show All").unwrap().enabled
    };
    assert!(!show_all(&h));
    h.app.session.visibility.hidden_joint_origins.push("Pin".into());
    assert!(show_all(&h));
    h.app.session.visibility.hidden_joint_origins.clear();
    h.app.session.visibility.hidden_weld_symbols.push(1);
    assert!(show_all(&h));
    h.app.session.visibility.hidden_weld_symbols.clear();

    // On the cut a section makes through the part, the menu is about that part too.
    h.app.run("inspect.section", json!({ "plane": "XY", "at": 5 })).unwrap();
    h.settle();
    let (cut, menu) = right_click(&mut h, [10.0, 10.0, 5.0]);
    assert_eq!(cut, body);
    assert_eq!(menu.iter().map(|i| i.label.as_str()).collect::<Vec<_>>(), ["Show/Hide", "Isolate"]);
    crate::context_menu::close(&mut h.app);
    h.app.run("inspect.section", json!({ "clear": true })).unwrap();
    h.settle();

    let (_, menu) = right_click(&mut h, [40.0, 10.0, 10.0]);
    run(&mut h, &menu, "Isolate");
    let (_, menu) = right_click(&mut h, [40.0, 10.0, 10.0]);
    run(&mut h, &menu, "Exit Isolation");
    let (body, _) = right_click(&mut h, [10.0, 10.0, 10.0]);
    assert!(body.is_some(), "the other part is back");
    crate::context_menu::close(&mut h.app);
    assert_eq!(picks(&h), picked);

    // With Right-click confirms on, the right-click goes to the window as before.
    h.app.preferences.right_click_confirms = true;
    h.step(&json!({ "click": { "world": [10, 10, 10] }, "button": "right" })).unwrap();
    assert!(h.app.viewport.context_menu.is_none());
}

/// Hovering an edge in a joint input wakes the points of the face beside it (#11227, #11476): the
/// edge's middle, clicked from past the edge's own reach, lies on that face, with the face's
/// normal as z rather than the edge's direction, kept by the edge's and the face's names.
#[test]
fn a_woken_middle_lies_on_the_face_beside_its_edge() {
    let mut h = joint_picking_component_1();
    h.step(&json!({ "move": { "world": [15, 0, 10] } })).unwrap();
    let middle = Vec3::new(10.0, 0.0, 10.0);
    let woken: Vec<Vec3> = h.app.viewport.woken.points.iter().map(|p| p.at).collect();
    for p in [middle, Vec3::new(0.0, 0.0, 10.0), Vec3::new(20.0, 0.0, 10.0)] {
        assert!(woken.iter().any(|w| w.dist(p) < 1e-6), "{p:?} in {woken:?}");
    }
    assert!(matches!(h.app.viewport.woken.item, Some(Sel::Face { .. })), "the face beside the edge: {:?}", h.app.viewport.woken.item);
    let at = h.call("ui.at", json!({ "world": [10, 0, 10] }))["result"].clone();
    let below = json!([at[0].as_f64().unwrap(), at[1].as_f64().unwrap() + 12.0]);
    h.step(&json!({ "click": below })).unwrap();
    let d = h.app.dialog.as_ref().unwrap();
    let picked = d.inputs[0].items.clone();
    assert!(matches!(picked.as_slice(), [Sel::Vertex { body, point }] if body == "Body1" && point.dist(middle) < 1e-6), "{picked:?}");
    let got = snap_in(&h.app, &d.inputs[0], &picked[0]).unwrap();
    assert_eq!(got.kind, SnapKind::EdgeMid);
    assert!(got.z.dist(-Vec3::Y) < 1e-9 || got.z.dist(Vec3::Z) < 1e-9, "the front or the top face's normal: {got:?}");
    assert!(got.param["edge"].is_array() && got.param["on"].is_array() && got.param.get("z").is_none(), "{}", got.param);
}

/// With only Faces in the selection filter, a joint origin clicked right on an edge is the face
/// there, not the edge or a woken point on it, and no points wake (#18255). Unfiltered, the same
/// click takes the edge's middle.
#[test]
fn a_faces_only_filter_keeps_joint_origins_on_faces() {
    let mut h = joint_picking_component_1();
    let middle = Vec3::new(10.0, 0.0, 10.0);
    let at = h.call("ui.at", json!({ "world": [10, 0, 10] }))["result"].clone();
    h.step(&json!({ "move": { "world": [10, 0, 10] } })).unwrap();
    h.step(&json!({ "click": at })).unwrap();
    let picked = h.app.dialog.as_ref().unwrap().inputs[0].items.clone();
    assert!(matches!(picked.as_slice(), [Sel::Edge { .. } | Sel::Vertex { .. }]), "unfiltered, the edge: {picked:?}");

    let mut h = joint_picking_component_1();
    h.app.ui.pick_off = vec!["edges".into(), "vertices".into()];
    h.step(&json!({ "move": { "world": [10, 0, 10] } })).unwrap();
    assert!(h.app.viewport.woken.points.is_empty(), "no points wake: {:?}", h.app.viewport.woken.points);
    h.step(&json!({ "click": at })).unwrap();
    let d = h.app.dialog.as_ref().unwrap();
    let picked = d.inputs[0].items.clone();
    assert!(matches!(picked.as_slice(), [Sel::Face { body, .. }] if body == "Body1"), "the face at the edge: {picked:?}");
    let got = snap_in(&h.app, &d.inputs[0], &picked[0]).unwrap();
    assert_eq!(got.kind, SnapKind::FaceCenter);
    assert_ne!(got.at, middle, "the face's centre, not the edge's middle: {got:?}");
}

/// A woken point that is not its item's own snap (a straight edge's end) stays a point, and a
/// face's centre is the face; with no woken item a vertex is a vertex, as before.
#[test]
fn woken_points_stand_for_their_item_only_where_its_snap_is() {
    let mut app = two_boxes();
    app.start("joint.create");
    let edge = edge_sel(&app.session, Vec3::new(10.0, 0.0, 10.0)).unwrap();
    let corner = Sel::Vertex { body: "Body1".into(), point: Vec3::new(0.0, 0.0, 10.0) };
    assert_eq!(woken_pick(&app, true, corner.clone()), corner, "nothing woken");
    app.viewport.woken = crate::snap_wake::Woken {
        item: Some(edge.clone()),
        points: solidcraft_engine::snap::snap_points(&app.session, &edge),
        revision: app.session.revision,
        ..Default::default()
    };
    assert_eq!(woken_pick(&app, true, corner.clone()), corner, "an end stays a point");
    assert_eq!(woken_pick(&app, true, Sel::Vertex { body: "Body1".into(), point: Vec3::new(10.0, 0.0, 10.0) }), edge);
    // Another body's point at the same place stays that body's.
    let other = Sel::Vertex { body: "Body2".into(), point: Vec3::new(10.0, 0.0, 10.0) };
    assert_eq!(woken_pick(&app, true, other.clone()), other, "a point of another body");
    // The dialog the caller has decides, not the app's: one whose input doesn't take snaps keeps
    // the point.
    let mut moved = app.dialog.clone().unwrap();
    assert!(takes_snaps(&moved));
    moved.inputs[0].accept = FACES;
    assert!(!takes_snaps(&moved));
    let mid = Sel::Vertex { body: "Body1".into(), point: Vec3::new(10.0, 0.0, 10.0) };
    assert_eq!(woken_pick(&app, takes_snaps(&moved), mid.clone()), mid);
    let face = face_sel(&app.session, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    app.viewport.woken = crate::snap_wake::Woken {
        item: Some(face.clone()),
        points: solidcraft_engine::snap::snap_points(&app.session, &face),
        revision: app.session.revision,
        ..Default::default()
    };
    assert_eq!(woken_pick(&app, true, Sel::Vertex { body: "Body1".into(), point: Vec3::new(10.0, 10.0, 10.0) }), face);
}

/// A face of the rim's own body crossed on the way to its centre adds its centre to the rim's
/// points; that centre, picked, is the face, and the rim's middle is still the rim.
#[test]
fn a_crossed_faces_centre_is_the_face() {
    let mut app = two_boxes();
    app.start("joint.create");
    let edge = edge_sel(&app.session, Vec3::new(10.0, 0.0, 10.0)).unwrap();
    let face = face_sel(&app.session, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let mut points = solidcraft_engine::snap::snap_points(&app.session, &edge);
    points.extend(solidcraft_engine::snap::snap_points(&app.session, &face));
    // `..Default::default()` keeps this compiling once #11810 adds `kept_over`.
    #[allow(clippy::needless_update)]
    let woken =
        crate::snap_wake::Woken { item: Some(edge.clone()), face: Some(face.clone()), points, revision: app.session.revision, ..Default::default() };
    app.viewport.woken = woken;
    assert_eq!(woken_pick(&app, true, Sel::Vertex { body: "Body1".into(), point: Vec3::new(10.0, 10.0, 10.0) }), face);
    assert_eq!(woken_pick(&app, true, Sel::Vertex { body: "Body1".into(), point: Vec3::new(10.0, 0.0, 10.0) }), edge);
}

#[test]
fn joint_dialog_applies_custom_name_or_falls_back_to_type_default() {
    // 1. Empty name field: commands() generates payload without "name", backend creates "Rigid Joint1"
    let mut app = two_boxes();
    app.start("joint.create");
    let mut d = app.dialog.clone().unwrap();
    d.pick(&app.session, face_sel(&app.session, Vec3::new(10.0, 10.0, 10.0)).unwrap());
    d.pick(&app.session, face_sel(&app.session, Vec3::new(40.0, 10.0, 0.0)).unwrap());
    let cmds = apply_commands(&app, &d).unwrap();
    assert_eq!(cmds[0].0, "joint.create");
    assert!(cmds[0].1.get("name").is_none());
    for (id, p) in cmds {
        let r = app.run(&id, p).unwrap();
        assert_eq!(r["name"], "Rigid Joint1");
    }

    // 2. Custom name in f.name: reset to fresh boxes so B is at its initial coordinates
    let mut app = two_boxes();
    app.start("joint.create");
    let mut d = app.dialog.clone().unwrap();
    d.pick(&app.session, face_sel(&app.session, Vec3::new(10.0, 10.0, 10.0)).unwrap());
    d.pick(&app.session, face_sel(&app.session, Vec3::new(40.0, 10.0, 0.0)).unwrap());
    if let Kind::Assembly(Asm::Joint(f)) = &mut d.kind {
        f.name = "MyCustomJoint".into();
    }
    let cmds = apply_commands(&app, &d).unwrap();
    assert_eq!(cmds[0].1["name"], "MyCustomJoint");
    for (id, p) in cmds {
        let r = app.run(&id, p).unwrap();
        assert_eq!(r["name"], "MyCustomJoint");
    }
}

/// An imported assembly makes a joint per placed part: with "Group joints in the History" on, from
/// the second joint the timeline shows them as one grouped button with their count, and clicking
/// it shows (and hides) each one.
/// Two parts, A and B, held by one rigid joint, "Held", with "Group joints in the History" on.
fn one_held_joint(h: &mut crate::scenario::Harness) {
    assert_eq!(h.call("ui.prefs", json!({"history_group_joints": true}))["ok"], true);
    for (name, x) in [("A", 0), ("B", 30)] {
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        h.app.run("component.create", json!({ "name": name })).unwrap();
        h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [x, 0, 0]})).unwrap();
    }
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    let at = |o: &str| json!({"occurrence": o, "point": [30, 10, 5], "z": [1, 0, 0]});
    h.app.run("joint.create", json!({"type": "rigid", "a": at("A"), "b": at("B"), "name": "Held"})).unwrap();
    h.frames(2);
}

/// Copies of the first joint, enough for the History to group them.
fn joints_enough_to_group(h: &mut crate::scenario::Harness) {
    let first = h.app.session.doc.assembly.joints[0].clone();
    for i in 1..=JOINT_GROUP_MIN as u64 {
        let mut copy = first.clone();
        copy.id = first.id + i;
        copy.name = format!("Held {i}");
        h.app.session.doc_mut().assembly.joints.push(copy);
    }
    h.frames(2);
}

#[test]
fn many_joints_start_grouped_in_the_timeline() {
    let mut h = crate::scenario::Harness::new();
    one_held_joint(&mut h);
    assert!(crate::scenario::handle_at("timeline:joints").is_none(), "one joint shows on its own");
    joints_enough_to_group(&mut h);
    assert_eq!(h.app.session.doc.assembly.joints.len(), 2);
    assert!(!joints_open(&h.app, JOINT_GROUP_MIN + 1, JointRun::Loose), "a second joint starts them grouped");
    let group = crate::scenario::handle_at("timeline:joints").expect("the grouped joints button");
    assert_eq!(h.call("ui.click", json!({"x": group.x, "y": group.y}))["ok"], true);
    assert!(joints_open(&h.app, JOINT_GROUP_MIN + 1, JointRun::Loose), "clicking the group shows each joint");
    let group = crate::scenario::handle_at("timeline:joints").expect("the grouped joints button");
    assert_eq!(h.call("ui.click", json!({"x": group.x, "y": group.y}))["ok"], true);
    assert!(!joints_open(&h.app, JOINT_GROUP_MIN + 1, JointRun::Loose), "clicking it again groups them");
}

/// A Browser search filters the Browser's rows, not the History's: grouped joints stay grouped
/// while it runs, and a click on the group opens them in the History's own fold, which is still
/// open once the search ends.
#[test]
fn grouped_joints_keep_their_fold_while_the_browser_searches() {
    let mut h = crate::scenario::Harness::new();
    one_held_joint(&mut h);
    joints_enough_to_group(&mut h);
    h.app.tree.search.show();
    h.app.tree.search.text = "Held".to_string();
    h.frames(2);
    assert!(h.app.tree.search.on());
    assert!(!joints_open(&h.app, JOINT_GROUP_MIN + 1, JointRun::Loose), "a search leaves the group as it was");
    let group = crate::scenario::handle_at("timeline:joints").expect("the grouped joints button");
    assert_eq!(h.call("ui.click", json!({"x": group.x, "y": group.y}))["ok"], true);
    assert!(joints_open(&h.app, JOINT_GROUP_MIN + 1, JointRun::Loose), "the click opens the History's own fold");
    h.app.tree.search.clear();
    h.frames(2);
    assert!(joints_open(&h.app, JOINT_GROUP_MIN + 1, JointRun::Loose), "and it is still open after the search");
}

/// With "Group joints in the History" off, as it is by default, the History shows each joint as it
/// always has: no grouped button, a tile for every joint, and the left History's JOINTS header
/// without a count. Turned on, the joints group; turned off again, they show one by one.
#[test]
fn joints_show_one_by_one_when_their_grouping_is_off() {
    let mut h = crate::scenario::Harness::new();
    for (name, x) in [("A", 0), ("B", 30)] {
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        h.app.run("component.create", json!({ "name": name })).unwrap();
        h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [x, 0, 0]})).unwrap();
    }
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    let at = |o: &str| json!({"occurrence": o, "point": [30, 10, 5], "z": [1, 0, 0]});
    for name in ["Held", "Held again"] {
        h.app.run("joint.create", json!({"type": "rigid", "a": at("A"), "b": at("B"), "name": name})).unwrap();
    }
    h.frames(2);
    assert!(!h.app.preferences.history_group_joints, "grouping is off by default");
    assert!(joints_open(&h.app, 2, JointRun::Loose), "each joint shows");
    assert!(crate::scenario::handle_at("timeline:joints").is_none(), "no grouped button");
    for name in ["Held", "Held again"] {
        assert!(crate::scenario::handle_at(&format!("timeline-joint:{name}")).is_some(), "{name} has its own tile");
    }
    assert_eq!(h.call("ui.prefs", json!({"history_group_joints": true}))["ok"], true);
    h.frames(2);
    assert!(!joints_open(&h.app, 2, JointRun::Loose), "turned on, the two joints group");
    assert!(crate::scenario::handle_at("timeline:joints").is_some(), "the grouped button appears");
    assert!(crate::scenario::handle_at("timeline-joint:Held").is_none());
    assert_eq!(h.call("ui.prefs", json!({"history_group_joints": false}))["ok"], true);
    h.frames(2);
    assert!(joints_open(&h.app, 2, JointRun::Loose), "turned off again, each joint shows");
    assert!(crate::scenario::handle_at("timeline:joints").is_none(), "and the grouped button goes");
    assert!(crate::scenario::handle_at("timeline-joint:Held").is_some());
}

/// The joints after the History bar's features belong to the whole design. Without the bar's
/// groups, as by default, they stay while the bar shows only the edited component, as they always
/// have; with the groups, a bar that shows one component leaves them out.
#[test]
fn joints_stay_in_the_history_bar_showing_one_component_without_its_groups() {
    let mut h = crate::scenario::Harness::new();
    for (name, x) in [("A", 0), ("B", 30)] {
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        h.app.run("component.create", json!({ "name": name })).unwrap();
        h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [x, 0, 0]})).unwrap();
    }
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    let at = |o: &str| json!({"occurrence": o, "point": [30, 10, 5], "z": [1, 0, 0]});
    h.app.run("joint.create", json!({"type": "rigid", "a": at("A"), "b": at("B"), "name": "Held"})).unwrap();
    h.app.run("component.activate", json!({"component": "A"})).unwrap();
    h.frames(2);
    assert!(!h.app.preferences.history_bar_groups, "the bar's groups are off by default");
    assert!(crate::timeline_scope::shown(&h.app).is_some(), "the bar shows the edited component");
    assert!(crate::scenario::handle_at("timeline-joint:Held").is_some(), "the design's joint still shows");
    assert_eq!(h.call("ui.prefs", json!({"history_bar_groups": true}))["ok"], true);
    h.frames(2);
    assert!(crate::scenario::handle_at("timeline-joint:Held").is_none(), "with the groups, one component's bar leaves it out");
}

/// The grouped joints' arrow has a well of its own at the button's end: it lights up only under
/// the pointer, and clicking it shows and hides the joints like the rest of the button.
#[test]
fn the_grouped_joints_arrow_lights_up_under_the_pointer() {
    let mut h = crate::scenario::Harness::new();
    assert_eq!(h.call("ui.prefs", json!({"history_group_joints": true}))["ok"], true);
    for (name, x) in [("A", 0), ("B", 30)] {
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        h.app.run("component.create", json!({ "name": name })).unwrap();
        h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [x, 0, 0]})).unwrap();
    }
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    let at = |o: &str| json!({"occurrence": o, "point": [30, 10, 5], "z": [1, 0, 0]});
    h.app.run("joint.create", json!({"type": "rigid", "a": at("A"), "b": at("B"), "name": "Held"})).unwrap();
    let first = h.app.session.doc.assembly.joints[0].clone();
    // Thousands of joints, as an imported assembly makes: the count is four digits wide.
    for i in 1..=1200u64 {
        let mut copy = first.clone();
        copy.id = first.id + i;
        copy.name = format!("Held {i}");
        h.app.session.doc_mut().assembly.joints.push(copy);
    }
    h.frames(2);
    let arrow = crate::scenario::rect_of("timeline:joints_arrow").expect("the arrow's well");
    let group = crate::scenario::handle_at("timeline:joints").expect("the grouped joints button");
    assert!(arrow.left() > group.x, "the arrow sits at the button's right end");
    let hot = |h: &mut crate::scenario::Harness, x: f32, y: f32| {
        h.call("ui.move", json!({"x": x, "y": y}));
        h.frames(1);
        crate::scenario::count_of("timeline:joints_arrow_hot")
    };
    assert_eq!(hot(&mut h, arrow.center().x, arrow.center().y), Some(1.0), "the well lights up under the pointer");
    let icon_x = arrow.left() - 2.0 * (arrow.left() - group.x) + 6.0;
    assert_eq!(hot(&mut h, icon_x, arrow.center().y), Some(0.0), "not over the icon or the count");
    assert_eq!(h.call("ui.click", json!({"x": arrow.center().x, "y": arrow.center().y}))["ok"], true);
    assert!(joints_open(&h.app, 1201, JointRun::Loose), "clicking the arrow shows each joint");
    let arrow = crate::scenario::rect_of("timeline:joints_arrow").expect("the arrow's well");
    assert_eq!(h.call("ui.click", json!({"x": arrow.center().x, "y": arrow.center().y}))["ok"], true);
    assert!(!joints_open(&h.app, 1201, JointRun::Loose), "and groups them again");
}

/// Box A with a Ø4 hole through it along y at x = 6, z = 5 (off the front face's centre), the Joint dialog picking Component 1,
/// and A's front face (y = 0, its normal -y) hovered, so its points are woken (#11476).
fn joint_over_a_front_face() -> (SolveApp, String) {
    let mut app = two_boxes();
    app.run("component.activate", json!({"component": "A"})).unwrap();
    app.run("solid.cylinder", json!({"radius": 2, "height": 30, "base": [6, -5, 5], "axis": [0, 1, 0], "operation": "cut"})).unwrap();
    app.run("component.activate", json!({"component": "root"})).unwrap();
    app.start("joint.create");
    let front = face_sel(&app.session, Vec3::new(3.0, 0.0, 8.0)).unwrap();
    let Sel::Face { body, .. } = &front else { panic!("the front is a face pick") };
    let body = body.clone();
    let points = solidcraft_engine::snap::snap_points(&app.session, &front);
    app.viewport.woken = crate::snap_wake::Woken { item: Some(front), points, revision: app.session.revision, ..Default::default() };
    (app, body)
}

fn v3(x: &serde_json::Value) -> Vec3 {
    Vec3::new(x[0].as_f64().unwrap(), x[1].as_f64().unwrap(), x[2].as_f64().unwrap())
}

/// A corner of the hovered face, picked into a joint input, lies on the face (#11476): its z is
/// the face's outward normal, not the part's +Z, and the face, edge and corner are kept by name.
#[test]
fn a_faces_corner_picked_from_the_face_lies_on_it() {
    let (mut app, body) = joint_over_a_front_face();
    let at = Vec3::new(20.0, 0.0, 0.0);
    let corner = Sel::Vertex { body: body.clone(), point: at };
    crate::viewport::dialog_pick(&mut app, &crate::viewport::Hit::Vertex { body, point: at }, corner.clone());
    let mut d = app.dialog.clone().unwrap();
    assert_eq!(d.inputs[0].items, std::slice::from_ref(&corner));
    let snap = snap_in(&app, &d.inputs[0], &corner).unwrap();
    assert!(snap.z.dist(-Vec3::Y) < 1e-9, "{snap:?}");
    assert!(snap.param.get("z").is_none() && snap.param["on"].is_array() && v3(&snap.param["corner"]).dist(at) < 1e-9, "{}", snap.param);
    // B's bottom face as Component 2; OK makes a joint whose A side sits on the corner, z out of the front face.
    d.pick(&app.session, face_sel(&app.session, Vec3::new(40.0, 10.0, 0.0)).unwrap());
    for (id, p) in apply_commands(&app, &d).unwrap() {
        app.run(&id, p).unwrap();
    }
    let j = app.session.execute("joint.inspect", &json!({})).unwrap();
    let a = &j["joints"][0]["a"];
    assert_eq!(a["resolves"], true, "{j}");
    assert!(v3(&a["frame"]["origin"]).dist(at) < 1e-6 && v3(&a["frame"]["z"]).dist(-Vec3::Y) < 1e-9, "{j}");
}

fn joint_over_slot(z: f64) -> (SolveApp, String, Vec3) {
    slot_picker(two_boxes(), z, "joint.create")
}

fn slot_picker(mut app: SolveApp, z: f64, command: &str) -> (SolveApp, String, Vec3) {
    for (name, expression) in [("slot_start", "4 mm"), ("slot_end", "14 mm"), ("slot_y", "6 mm"), ("slot_d", "4 mm")] {
        app.run("parameters.add", json!({"name":name,"expression":expression})).unwrap();
    }
    app.run("component.activate", json!({"component":"A"})).unwrap();
    app.run("sketch.create", json!({"plane":"XY","offset":10})).unwrap();
    app.run("sketch.slot.center_to_center", json!({"p0":["slot_start","slot_y"],"p1":["slot_end","slot_y"],"width":"slot_d"})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    app.run("solid.extrude", json!({"distance":10,"direction":"negative","operation":"cut","profiles":"all"})).unwrap();
    app.run("component.activate", json!({"component":"root"})).unwrap();
    app.start(command);
    let Some(Sel::Face { body, index, point }) = face_sel(&app.session, Vec3::new(3.0, 15.0, z)) else { panic!("A's rim face") };
    let hit = crate::viewport::Hit::Face { body: body.clone(), index, point };
    app.viewport.hover = Some(hit.clone());
    crate::snap_wake::update(&mut app, &[hit], false, None);
    let at = Vec3::new(9.0, 6.0, z);
    let proj = crate::viewport::projection(&app, egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0)));
    let hits = crate::snap_wake::hits(&app, &proj, proj.to_screen(at).unwrap());
    let Some((_, crate::viewport::Hit::Vertex { point, .. }, solidcraft_engine::snap::SnapKind::Middle)) = hits.first() else {
        panic!("the slot middle should be the nearest pick: {hits:?}");
    };
    assert!(point.dist(at) < 1e-9);
    (app, body, *point)
}

#[test]
fn joint_slot_middle_follows_the_sketch_when_the_length_changes() {
    let (mut app, body, point) = joint_over_slot(10.0);
    let pick = woken_pick(&app, true, Sel::Vertex { body: body.clone(), point });
    assert!(matches!(pick, Sel::SketchPoint { .. }), "{pick:?}");
    crate::viewport::dialog_pick(&mut app, &crate::viewport::Hit::Vertex { body, point }, pick);
    let mut d = app.dialog.clone().unwrap();
    d.pick(&app.session, face_sel(&app.session, Vec3::new(40.0, 10.0, 0.0)).unwrap());
    for (id, p) in apply_commands(&app, &d).unwrap() {
        app.run(&id, p).unwrap();
    }
    app.run("parameters.change", json!({"name":"slot_end","expression":"16 mm"})).unwrap();
    let joint = app.session.execute("joint.inspect", &json!({})).unwrap();
    let a = &joint["joints"][0]["a"];
    assert_eq!(a["snap"]["type"], "sketch_point", "{joint}");
    assert_eq!(a["component_name"], "A", "{joint}");
    assert!(v3(&a["frame"]["origin"]).dist(Vec3::new(10.0, 6.0, 10.0)) < 1e-6, "{joint}");
}

/// On the far rim, the sketch point would put the joint on the wrong side of the plate.
#[test]
fn joint_slot_middle_picks_the_rim_normal_and_stays_on_its_component() {
    let (mut app, body, picked) = joint_over_slot(0.0);
    let at = Vec3::new(9.0, 6.0, 0.0);
    let sel = Sel::Vertex { body: body.clone(), point: picked };
    assert_eq!(woken_pick(&app, true, sel.clone()), sel);
    assert!(face_point_source(&app, false, &sel).is_none());
    assert!(app.viewport.woken.slot(&Sel::Vertex { body: "other".into(), point: picked }).is_none());
    let hovered = snap_hovered(&app, &sel).unwrap();
    assert!(hovered.z.dist(-Vec3::Z) < 1e-9 && v3(&hovered.param["point"]).dist(at) < 1e-9, "{hovered:?}");
    crate::viewport::dialog_pick(&mut app, &crate::viewport::Hit::Vertex { body, point: picked }, sel.clone());
    let mut d = app.dialog.clone().unwrap();
    let snap = snap_in(&app, &d.inputs[0], &sel).unwrap();
    assert_eq!(snap.param, hovered.param);
    d.pick(&app.session, face_sel(&app.session, Vec3::new(40.0, 10.0, 10.0)).unwrap());
    for (id, p) in apply_commands(&app, &d).unwrap() {
        app.run(&id, p).unwrap();
    }
    let joint = app.session.execute("joint.inspect", &json!({})).unwrap();
    let a = &joint["joints"][0]["a"];
    assert_eq!(a["resolves"], true, "{joint}");
    assert!(v3(&a["frame"]["origin"]).dist(at) < 1e-6 && v3(&a["frame"]["z"]).dist(-Vec3::Z) < 1e-9, "{joint}");

    // Only the far end moves, from 14 to 16. The middle moves from 9 to 10 on the bottom rim.
    let saved = app.session.doc.to_json();
    let mut reopened = Session::new(solidcraft_engine::doc::Document::from_json(&saved).unwrap());
    reopened.execute("parameters.change", &json!({"name":"slot_end","expression":"16 mm"})).unwrap();
    let joint = reopened.execute("joint.inspect", &json!({})).unwrap();
    let a = &joint["joints"][0]["a"];
    assert_eq!(a["resolves"], true, "{joint}");
    assert_eq!(a["component_name"], "A", "{joint}");
    assert!(v3(&a["frame"]["origin"]).dist(Vec3::new(10.0, 6.0, 0.0)) < 1e-6, "{joint}");
    assert!(v3(&a["frame"]["z"]).dist(-Vec3::Z) < 1e-9, "{joint}");
    assert_eq!(a["snap"]["slot_faces"].as_array().unwrap().len(), 3);
}

#[test]
fn joint_slot_middle_switches_to_the_hovered_copy_at_the_same_place() {
    let (mut app, body, point) = joint_over_slot(0.0);
    let Some(Sel::Face { index, point: on, .. }) = app.viewport.woken.item.clone() else { panic!("rim face") };
    app.dialog = None;
    let copy = app.run("occurrence.copy", json!({"occurrence":"A:1"})).unwrap()["occurrence"].as_u64().unwrap();
    let world = app.session.world_state().unwrap();
    let other = world.bodies.iter().find(|b| placement_of_body(&app.session, &b.name) == Some(vec![copy])).unwrap().name.clone();
    app.start("joint.origin");
    for name in [body, other.clone()] {
        let hit = crate::viewport::Hit::Face { body: name, index, point: on };
        app.viewport.hover = Some(hit.clone());
        crate::snap_wake::update(&mut app, &[hit], false, None);
    }
    let sel = Sel::Vertex { body: other, point };
    let picked = snap_hovered(&app, &sel).unwrap();
    assert_eq!(picked.param["occurrence"], copy);
    assert!(picked.param["slot_faces"].is_array(), "{picked:?}");
}

/// A pin placed by a named Joint Origin on the underside must travel with the opening.
#[test]
fn joint_slot_middle_moves_a_pin_with_a_named_origin_on_the_back() {
    let mut app = SolveApp::new(solidcraft_engine_app::session(), Services::default());
    for (id, params) in [
        ("component.create", json!({"name":"A","grounded":true})),
        ("solid.box", json!({"length":20,"width":20,"height":10,"body_name":"Plate"})),
        ("component.activate", json!({"component":"root"})),
        ("component.create", json!({"name":"Pin","grounded":false})),
        ("solid.cylinder", json!({"radius":1.5,"height":5,"base":[40,10,0],"body_name":"PinBody"})),
        ("component.activate", json!({"component":"root"})),
    ] {
        app.run(id, params).unwrap();
    }
    let (mut app, body, point) = slot_picker(app, 0.0, "joint.origin");
    let sel = woken_pick(&app, true, Sel::Vertex { body: body.clone(), point });
    crate::viewport::dialog_pick(&mut app, &crate::viewport::Hit::Vertex { body, point }, sel);
    let d = app.dialog.take().unwrap();
    for (id, p) in apply_commands(&app, &d).unwrap() {
        app.run(&id, p).unwrap();
    }
    let name = app.session.doc.assembly.origins[0].name.clone();
    app.run("joint.create", json!({"type":"rigid","a":name,"b":{"occurrence":"Pin","circle":[40,10,5]},"flip":false})).unwrap();
    for (end, mid) in [(14, 9.0), (16, 10.0), (10, 7.0)] {
        if end != 14 {
            app.run("parameters.change", json!({"name":"slot_end","expression":format!("{end} mm")})).unwrap();
        }
        let joint = app.session.execute("joint.inspect", &json!({})).unwrap();
        for side in ["a", "b"] {
            let frame = &joint["joints"][0][side]["frame"];
            assert!(v3(&frame["origin"]).dist(Vec3::new(mid, 6.0, 0.0)) < 1e-6, "{joint}");
        }
        assert!(v3(&joint["joints"][0]["a"]["frame"]["z"]).dist(-Vec3::Z) < 1e-9, "{joint}");
        if let Some(dir) = std::env::var_os("SOLIDCRAFT_SLOT_EVIDENCE") {
            use solidcraft_engine::view::{Guides, home_camera, scene_with_guides};
            let path = std::path::Path::new(&dir);
            let mut cam = home_camera(&app.session).unwrap().looking_from(Vec3::new(0.18, -0.42, -1.0));
            cam.target = Vec3::new(10.0, 9.0, 3.0);
            cam.distance = 38.0;
            let guides = Guides { grid: false, axes: false, ..Default::default() };
            let mut scene = scene_with_guides(&app.session, &cam, &[], guides).unwrap();
            if let Some(pin) = scene.meshes.get_mut(1) {
                pin.color = solidcraft_viewport::Rgb(30, 132, 210);
            }
            let png = solidcraft_viewport::render_png(&scene, &cam, 1280, 720).unwrap();
            std::fs::write(path.join(format!("slot-{end}.png")), png).unwrap();
            std::fs::write(path.join(format!("slot-{end}.json")), serde_json::to_vec_pretty(&joint).unwrap()).unwrap();
            app.session.execute("file.save", &json!({"path":path.join(format!("slot-{end}.sc"))})).unwrap();
        }
    }
}

/// A hole's centre offered by the face it opens onto is a `circle` origin with the face's
/// normal, also for the hover glyph, which is drawn while the overlay holds the dialog apart from
/// the app (#11476); a point the face doesn't offer, or a face not woken, stays as before.
#[test]
fn a_holes_centre_from_its_face_keeps_the_faces_normal() {
    let (mut app, body) = joint_over_a_front_face();
    let centre = Sel::Vertex { body: body.clone(), point: Vec3::new(6.0, 0.0, 5.0) };
    let d = app.dialog.take();
    let hovered = snap_hovered(&app, &centre).unwrap();
    app.dialog = d;
    assert_eq!(hovered.kind, SnapKind::CircleCenter);
    assert!(hovered.z.dist(-Vec3::Y) < 1e-9 && v3(&hovered.param["circle"]).dist(Vec3::new(6.0, 0.0, 5.0)) < 1e-9, "{hovered:?}");

    let elsewhere = Sel::Vertex { body, point: Vec3::new(14.0, 0.0, 5.0) };
    assert!(face_point_source(&app, true, &elsewhere).is_none(), "not one of the face's points");
    assert!(face_point_source(&app, false, &centre).is_none(), "an input that takes no joint origins");
    app.viewport.woken = crate::snap_wake::Woken::default();
    assert!(face_point_source(&app, true, &centre).is_none(), "no face woken");
}

/// An edge of the woken face, hovered or picked in a joint input, is the face's point on it: the
/// edge's middle, with the face's normal as z rather than the edge's direction (#11476). With no
/// face woken an edge keeps its own direction, so a revolute joint on it turns about it (#5457).
#[test]
fn a_woken_faces_edge_takes_the_faces_normal() {
    let (mut app, body) = joint_over_a_front_face();
    let edge = edge_sel(&app.session, Vec3::new(20.0, 0.0, 7.0)).unwrap();
    let picked = woken_pick(&app, true, edge.clone());
    assert_eq!(picked, Sel::Vertex { body, point: Vec3::new(20.0, 0.0, 5.0) });
    let d = app.dialog.take();
    let hovered = snap_hovered(&app, &picked).unwrap();
    app.dialog = d;
    assert_eq!(hovered.kind, SnapKind::EdgeMid);
    assert!(hovered.z.dist(-Vec3::Y) < 1e-9, "{hovered:?}");
    assert_eq!(woken_pick(&app, false, edge.clone()), edge, "an input that takes no joint origins");

    app.viewport.woken = crate::snap_wake::Woken::default();
    assert_eq!(woken_pick(&app, true, edge.clone()), edge);
    let own = snap_of(&app.session, &edge).unwrap();
    assert!(own.z.cross(Vec3::Z).len() < 1e-9, "along the edge: {own:?}");
}

/// In a joint origin input an edge under the pointer wakes the points of the face beside it that
/// the pointer is over, and that face is lit while the pointer is on the edge or one of its points
/// (#11476): the face a pick there lies on.
#[test]
fn an_edge_in_a_joint_input_wakes_and_lights_the_face_beside_it() {
    let mut app = two_boxes();
    app.start("joint.create");
    let Some(Sel::Face { body, index, point }) = face_sel(&app.session, Vec3::new(10.0, 0.0, 5.0)) else { panic!("A's front face") };
    let Some(Sel::Edge { index: edge, point: on_edge, .. }) = edge_sel(&app.session, Vec3::new(20.0, 0.0, 7.0)) else { panic!("its right edge") };
    let edge_hit = crate::viewport::Hit::Edge { body: body.clone(), index: edge, mid: Vec3::new(20.0, 0.0, 5.0), point: on_edge };
    let face_hit = crate::viewport::Hit::Face { body: body.clone(), index, point };
    app.viewport.hover = Some(edge_hit.clone());
    crate::snap_wake::update(&mut app, &[edge_hit, face_hit], false, None);
    assert!(matches!(&app.viewport.woken.item, Some(Sel::Face { index: i, .. }) if *i == index), "{:?}", app.viewport.woken.item);
    let corner = Vec3::new(20.0, 0.0, 0.0);
    assert!(app.viewport.woken.points.iter().any(|p| p.at.dist(corner) < 1e-9), "the face's corners: {:?}", app.viewport.woken.points);
    assert!(matches!(crate::snap_wake::lit_face(&app), Some(crate::viewport::Hit::Face { index: i, .. }) if i == index));
    app.viewport.hover = Some(crate::viewport::Hit::Vertex { body, point: corner });
    assert!(crate::snap_wake::lit_face(&app).is_some(), "lit while on its corner");
}

/// A pick on a part in a sub-assembly placed twice sends the placement it was made on: on the
/// second copy the origin is on that copy, inside the part; on the first it is stored as before
/// (#11426).
#[test]
fn joint_origin_picked_on_a_repeated_sub_assembly_is_on_that_copy() {
    let mut s = solidcraft_engine_app::session();
    for (id, p) in [
        ("component.create", json!({"name": "Board", "parent": "root"})),
        ("component.create", json!({"name": "Header", "parent": "Board"})),
        ("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Pin"})),
        ("component.activate", json!({"component": "root"})),
        // Header turned and moved in Board: its top's centre at (-5, 25, 10).
        ("occurrence.move", json!({"occurrence": "Header:1", "axis": [0, 0, 1], "angle": "90 deg", "origin": [0, 0, 0]})),
        ("occurrence.move", json!({"occurrence": "Header:1", "translate": [0, 20, 0]})),
        ("occurrence.copy", json!({"component": "Board", "translate": [100, 0, 0]})),
    ] {
        s.execute(id, &p).unwrap();
    }
    let mut app = SolveApp::new(s, Services::default());
    let board = app.session.doc.find_component("Board").unwrap();
    let boards: Vec<u64> = app.session.doc.occurrences.iter().filter(|o| o.component == board).map(|o| o.id).collect();
    let header = occ(&app, "Header");
    for (x, board, body, stored) in
        [(95.0, boards[1], "Pin (Board:2/Header:1)", (boards[1], vec![header])), (-5.0, boards[0], "Pin", (header, vec![]))]
    {
        app.start("joint.origin");
        let mut d = app.dialog.clone().unwrap();
        let top = face_sel(&app.session, Vec3::new(x, 25.0, 10.0)).unwrap();
        assert!(matches!(&top, Sel::Face { body: b, .. } if b == body), "{top:?}");
        d.pick(&app.session, top);
        let commands = apply_commands(&app, &d).unwrap();
        assert_eq!(commands[0].1["path"], json!([board, header]), "{commands:?}");
        for (id, p) in commands {
            app.run(&id, p).unwrap();
        }
        let o = &app.session.doc.assembly.origins.last().unwrap().origin;
        assert_eq!((o.occurrence, o.inside.clone()), stored, "{body}: {o:?}");
    }
    // The same part in two copies is two sides of a joint, not "one component".
    app.start("joint.create");
    let mut d = app.dialog.take().unwrap();
    for x in [-5.0, 95.0] {
        d.pick(&app.session, face_sel(&app.session, Vec3::new(x, 25.0, 10.0)).unwrap());
    }
    let Kind::Assembly(k) = &d.kind else { panic!("{:?}", d.kind) };
    assert_eq!(joint_problem(&app, k, &d.inputs, false), None);
    // Edit Joint shows a side on the second copy on that copy's part.
    app.run("component.create", json!({"name": "Probe", "parent": "root", "grounded": false})).unwrap();
    app.run("solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [50, -30, 0]})).unwrap();
    app.run("component.activate", json!({"component": "root"})).unwrap();
    let on_copy = app.session.doc.assembly.origins[0].name.clone();
    app.run("joint.create", json!({"type": "rigid", "a": on_copy, "b": {"occurrence": "Probe", "face": [51, -29, 0]}})).unwrap();
    let d = edit_joint(&app, app.session.doc.assembly.joints[0].id).unwrap();
    let Some(Sel::Face { body, .. }) = d.inputs[0].items.first() else { panic!("no side pick: {:?}", d.inputs[0].items) };
    assert_eq!(body, "Pin (Board:2/Header:1)");
}

/// The Joint and Edit Joint dialogs take origin planes and axes as joint sides, keep them on
/// edit, refuse sketch curves as sides, and leave Measure's sketch-curve picks alone.
#[test]
fn joint_dialog_picks_origin_plane_and_axis() {
    let mut app = two_boxes();

    // 1. Pick origin plane XY in the Joint dialog.
    app.start("joint.create");
    let mut d = app.dialog.clone().unwrap();
    let plane_sel = Sel::Plane { name: "XY".into(), feature: None };
    let snap_plane = snap_of(&app.session, &plane_sel).expect("snap for XY plane");
    assert_eq!(snap_plane.kind, SnapKind::FaceCenter);
    assert_eq!(snap_plane.z, Vec3::Z);
    d.pick(&app.session, plane_sel);
    d.pick(&app.session, face_sel(&app.session, Vec3::new(40.0, 10.0, 0.0)).unwrap());
    let cmds = apply_commands(&app, &d).expect("joint between plane and component B");
    assert_eq!(cmds[0].0, "joint.create");
    assert_eq!(cmds[0].1["a"]["plane"], "XY");
    assert_eq!(cmds[0].1["b"]["occurrence"], occ(&app, "B"));
    for (cmd, params) in cmds {
        app.run(&cmd, params).unwrap();
    }
    assert_eq!(app.session.doc.assembly.joints.len(), 1);

    // 2. Pick origin axis Z in the Joint dialog, on a fresh scene: the first joint carried B
    //    onto the XY plane (a solve captures the pose into B's occurrence), so B no longer
    //    sits where it was placed and the old world face pick would find nothing.
    let mut app = two_boxes();
    app.start("joint.create");
    let mut d = app.dialog.clone().unwrap();
    let axis_sel = Sel::Axis { name: "Z".into(), feature: None };
    let snap_axis = snap_of(&app.session, &axis_sel).expect("snap for Z axis");
    assert_eq!(snap_axis.kind, SnapKind::EdgeMid);
    assert_eq!(snap_axis.z, Vec3::Z);
    d.pick(&app.session, axis_sel);
    d.pick(&app.session, face_sel(&app.session, Vec3::new(40.0, 10.0, 0.0)).unwrap());
    let cmds = apply_commands(&app, &d).expect("joint between axis and component B");
    assert_eq!(cmds[0].0, "joint.create");
    assert_eq!(cmds[0].1["a"]["axis"], "Z");
    assert_eq!(cmds[0].1["b"]["occurrence"], occ(&app, "B"));
    for (cmd, params) in cmds {
        app.run(&cmd, params).unwrap();
    }
    assert_eq!(app.session.doc.assembly.joints.len(), 1);
}

#[test]
fn edit_joint_preserves_plane_and_axis_sides() {
    let mut app = two_boxes();

    // 1. Create a joint using a construction plane and verify Edit Joint pre-fills Sel::Plane.
    let wp = app.run("construct.plane.offset", json!({"base": "XY", "offset": 5, "name": "WorkPlane"})).unwrap();
    let feat_id = wp["feature"].as_u64().unwrap();
    let j_plane = app
        .run(
            "joint.create",
            json!({
                "type": "planar",
                "a": {"plane": {"type": "construction", "feature": feat_id}},
                "b": {"occurrence": occ(&app, "B"), "face": [40, 10, 0]}
            }),
        )
        .unwrap();
    let plane_joint_id = j_plane["joint"].as_u64().unwrap();
    let edit_plane = edit_joint(&app, plane_joint_id).unwrap();
    assert_eq!(edit_plane.inputs[0].items, vec![Sel::Plane { name: "WorkPlane".into(), feature: None }]);
    let cmds = apply_commands(&app, &edit_plane).unwrap();
    assert!(cmds[0].1.get("a").is_none() && cmds[0].1.get("b").is_none(), "unchanged sides are not re-sent");
    app.run("joint.delete", json!({"joint": plane_joint_id})).unwrap();

    // 2. Create a joint using a construction axis and verify Edit Joint pre-fills Sel::Axis.
    app.run(
        "construct.axis.two_points",
        json!({
            "a": {"point": [0, 0, 0]},
            "b": {"point": [0, 0, 50]},
            "name": "WorkAxis"
        }),
    )
    .unwrap();
    let j_axis = app
        .run(
            "joint.create",
            json!({
                "type": "revolute",
                "a": {"axis": "WorkAxis"},
                "b": {"occurrence": occ(&app, "B"), "face": [40, 10, 0]}
            }),
        )
        .unwrap();
    let axis_joint_id = j_axis["joint"].as_u64().unwrap();
    let edit_axis = edit_joint(&app, axis_joint_id).unwrap();
    assert_eq!(edit_axis.inputs[0].items, vec![Sel::Axis { name: "WorkAxis".into(), feature: None }]);
    let cmds = apply_commands(&app, &edit_axis).unwrap();
    assert!(cmds[0].1.get("a").is_none() && cmds[0].1.get("b").is_none(), "unchanged sides are not re-sent");
}

#[test]
fn joint_sides_refuse_sketch_curves() {
    let mut app = two_boxes();
    app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    app.run("sketch.line", json!({"points": [[0, 0], [10, 0]]})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();

    app.start("joint.create");
    let mut d = app.dialog.clone().unwrap();
    assert_eq!(d.inputs[0].accept, crate::dialogs_assembly::SNAPS);

    let sketch_sel = Sel::SketchCurve { id: "l1".into(), sketch: None };
    d.pick(&app.session, sketch_sel);
    assert!(d.inputs[0].items.is_empty(), "straight sketch curve must be rejected by SNAPS input");
}

/// Measure's items take more than the joint-origin kinds (sketch curves among them), so the
/// joint-origin rejection must leave them alone: a sketch curve stays pickable in Measure.
#[test]
fn measure_still_takes_sketch_curve_picks() {
    let mut app = two_boxes();
    app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    app.run("sketch.line", json!({"points": [[0, 0], [10, 0]]})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();

    app.start("inspect.measure");
    let mut d = app.dialog.clone().unwrap();
    assert_ne!(d.inputs[0].accept, crate::dialogs_assembly::SNAPS);
    assert!(!d.inputs[0].rejects(&Sel::SketchCurve { id: "l1".into(), sketch: None }));

    let sketch_sel = Sel::SketchCurve { id: "l1".into(), sketch: None };
    d.pick(&app.session, sketch_sel.clone());
    assert_eq!(d.inputs[0].items, vec![sketch_sel], "Measure takes a sketch curve");
}

/// Constraint rules keep their existing controls until explicitly converted to a plain joint.
#[test]
fn lateral_offset_controls_do_not_change_assembly_constraint_rules() {
    let mut harness = crate::scenario::Harness::new();
    *harness.app = two_boxes();
    harness.app.home.open = false;
    harness
        .app
        .run(
            "assembly.constraint.create",
            json!({"type":"concentric",
        "a":{"occurrence":"A","axis":"Z"},"b":{"occurrence":"B","axis":"Z"}}),
        )
        .unwrap();
    let joint = harness.app.session.doc.assembly.joints[0].id;
    harness.app.dialog = edit_joint(&harness.app, joint);
    harness.settle();
    assert!(crate::scenario::handle_at("dialog:Offset Z").is_some(), "Position opens on an existing constraint");
    for name in ["Offset X", "Offset Y"] {
        assert!(crate::scenario::handle_at(&format!("dialog:{name}")).is_none());
    }
    let Kind::Assembly(Asm::Joint(form)) = &mut harness.app.dialog.as_mut().unwrap().kind else { panic!("joint form") };
    let original_kind = form.kind;
    form.kind = 0;
    form.offset[0] = "missing_parameter".into();
    harness.settle();
    for name in ["Offset X", "Offset Y"] {
        assert!(crate::scenario::handle_at(&format!("dialog:{name}")).is_some());
    }
    let Kind::Assembly(Asm::Joint(form)) = &mut harness.app.dialog.as_mut().unwrap().kind else { panic!("joint form") };
    form.kind = original_kind;
    harness.settle();
    let commands = apply_commands(&harness.app, harness.app.dialog.as_ref().unwrap()).unwrap();
    assert!(commands[0].1.get("offset_x").is_none() && commands[0].1.get("offset_y").is_none());
    harness.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    harness.settle();
    assert!(harness.app.dialog.is_none(), "hidden lateral text must not block OK");
    assert!(harness.app.session.doc.assembly.joints[0].constraint.is_some());
    harness.app.dialog = edit_joint(&harness.app, joint);
    let Kind::Assembly(Asm::Joint(form)) = &mut harness.app.dialog.as_mut().unwrap().kind else { panic!("joint form") };
    form.kind = 0;
    form.offset[0] = "12 mm".into();
    harness.settle();
    harness.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    harness.settle();
    assert_eq!(harness.app.session.doc.assembly.joints[0].constraint, None);
    // Offset X goes along world X, which is the joint's own y on A's top face (#23822).
    assert_eq!(harness.app.session.doc.assembly.joints[0].offset_xy, [0.0, 12.0]);
}

/// A joint origin clicked inside a face, a few points from its edge, is the face: an edge is taken
/// only within `JOINT_EDGE_REACH` of the pointer, not the 6 points other picks use (#18255).
#[test]
fn a_joint_origin_a_few_points_inside_a_face_is_the_face() {
    let pick_at = |dy: f64| {
        let mut h = joint_picking_component_1();
        let at = h.call("ui.at", json!({ "world": [15, 0, 10] }))["result"].clone();
        let p = json!([at[0].as_f64().unwrap(), at[1].as_f64().unwrap() + dy]);
        h.step(&json!({ "move": p })).unwrap();
        h.step(&json!({ "click": p })).unwrap();
        h.app.dialog.as_ref().unwrap().inputs[0].items.clone()
    };
    let near = pick_at(1.5);
    assert!(matches!(near.as_slice(), [Sel::Edge { .. } | Sel::Vertex { .. }]), "right on the edge: {near:?}");
    let inside = pick_at(4.5);
    assert!(matches!(inside.as_slice(), [Sel::Face { body, .. }] if body == "Body1"), "inside the face: {inside:?}");
}

/// #39869: where no face can be meant, a joint origin takes an edge from past `JOINT_EDGE_REACH`, as
/// other inputs do: inside a face with Faces unchecked, and on the empty side of an outline edge.
#[test]
fn a_joint_origin_takes_an_edge_from_the_normal_reach_where_no_face_can_be_meant() {
    for (what, edge, dy, off) in [("Faces unchecked", [15, 0, 10], 4.5, vec!["faces".to_string()]), ("empty space", [5, 20, 10], -4.5, vec![])] {
        let mut h = joint_picking_component_1();
        h.app.ui.pick_off = off;
        let at = h.call("ui.at", json!({ "world": edge }))["result"].clone();
        let p = json!([at[0].as_f64().unwrap(), at[1].as_f64().unwrap() + dy]);
        h.step(&json!({ "move": p })).unwrap();
        h.step(&json!({ "click": p })).unwrap();
        let picked = &h.app.dialog.as_ref().unwrap().inputs[0].items;
        assert!(matches!(picked.as_slice(), [Sel::Edge { .. } | Sel::Vertex { .. }]), "{what}: {picked:?}");
    }
}

#[test]
fn secondary_alignment_review_primary_hover_uses_the_displayed_pose_once() {
    let mut app = round_plates();
    app.start("joint.create");
    let mut d = app.dialog.take().unwrap();
    for p in [Vec3::new(50.0, 40.0, 10.0), Vec3::new(200.0, 40.0, 0.0)] {
        d.pick(&app.session, face_sel(&app.session, p).unwrap());
    }
    if let Kind::Assembly(Asm::Joint(f)) = &mut d.kind {
        f.angle = "27 deg".into();
        f.flip = true;
    }
    app.dialog = Some(d);
    settle_alignment_update(&mut app, &egui::Context::default());
    let shown = solidcraft_engine::doc::mat_inverse(&app.preview.interaction.as_ref().unwrap().to_document["Body2"]).unwrap();
    let point = solidcraft_engine::doc::apply_point(&shown, Vec3::new(150.0, 0.0, 0.0));
    let vertex = Sel::Vertex { body: "Body2".into(), point };
    let snap = snap_hovered(&app, &vertex).unwrap();
    assert!(snap.at.dist(point) < 1e-6, "a raw hovered vertex is already in the shown pose: {:?} != {:?}", snap.at, point);
    let expected_z = solidcraft_engine::doc::apply_vector(&shown, Vec3::Z);
    assert!(snap.z.dist(expected_z) < 1e-6);
    // Both curved and flat faces must resolve in the same pose as the pointer.
    for original in [Vec3::new(173.0, 20.0, 5.0), Vec3::new(200.0, 40.0, 10.0)] {
        let authored = face_sel(&app.session, original).unwrap();
        let expected = snap_of(&app.session, &authored).unwrap();
        let Sel::Face { body, index, point } = authored else { panic!() };
        let hovered = Sel::Face { body, index, point: solidcraft_engine::doc::apply_point(&shown, point) };
        let actual = snap_hovered(&app, &hovered).expect("the hovered face retains its marker");
        assert!(actual.at.dist(solidcraft_engine::doc::apply_point(&shown, expected.at)) < 1e-6);
        assert!(actual.z.dist(solidcraft_engine::doc::apply_vector(&shown, expected.z)) < 1e-6);
    }
}

fn review_alignment_marker(app: &mut SolveApp, hit: crate::viewport::Hit) -> Option<SnapPt> {
    app.viewport.hover = Some(hit);
    let mut d = app.dialog.take().unwrap();
    let ctx = egui::Context::default();
    ctx.run_ui(Default::default(), |ui| {
        let painter = ui.ctx().layer_painter(egui::LayerId::background());
        let proj = crate::viewport::Proj {
            cam: app.cam,
            vp: app.cam.view_proj(1.0, 100.0),
            rect: egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(720.0, 720.0)),
            bounds: None,
        };
        overlay(app, &painter, &proj, &mut d);
    })
    .drop_without_applying_deltas();
    let result = match &d.kind {
        Kind::Assembly(Asm::Joint(f)) => f.hover.as_ref().and_then(|(_, s)| s.clone()),
        _ => None,
    };
    app.dialog = Some(d);
    result
}

#[test]
fn secondary_alignment_review_helper_markers_follow_their_occurrence_without_a_body_map() {
    let mut app = two_boxes();
    app.run("component.activate", json!({"component":"B"})).unwrap();
    app.run("construct.axis.two_points", json!({"a":{"point":[40,10,0]},"b":{"point":[40,20,0]},"name":"MovingAxis"})).unwrap();
    app.run("construct.plane.three_points", json!({"a":{"point":[40,10,0]},"b":{"point":[40,20,0]},"c":{"point":[40,10,5]},"name":"MovingPlane"}))
        .unwrap();
    app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    let sketch = app.session.active_sketch.unwrap();
    app.run("sketch.line", json!({"points":[[40,10],[40,20]]})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    app.run("component.activate", json!({"component":"root"})).unwrap();
    app.start("joint.create");
    let mut d = app.dialog.take().unwrap();
    for p in [Vec3::new(10.0, 10.0, 10.0), Vec3::new(40.0, 10.0, 0.0)] {
        d.pick(&app.session, face_sel(&app.session, p).unwrap());
    }
    if let Kind::Assembly(Asm::Joint(f)) = &mut d.kind {
        f.angle = "27 deg".into();
        f.flip = true;
    }
    d.active = 2;
    app.dialog = Some(d);
    settle_alignment_update(&mut app, &egui::Context::default());
    let shown = solidcraft_engine::doc::mat_inverse(&app.preview.interaction.as_ref().unwrap().to_document["Body2"]).unwrap();
    app.preview.interaction.as_mut().unwrap().to_document.clear();
    let before = app.session.doc.clone();
    for (hit, at, z) in [
        (crate::viewport::Hit::Axis { name: "MovingAxis".into(), feature: None }, Vec3::new(40.0, 10.0, 0.0), Vec3::Y),
        (crate::viewport::Hit::Plane { name: "MovingPlane".into(), point: Vec3::ZERO, feature: None }, Vec3::new(40.0, 10.0, 0.0), Vec3::X),
        (
            crate::viewport::Hit::SketchCurve { sketch, id: "l1".into(), straight: true, point: Vec3::ZERO, ink_frame: None },
            Vec3::new(40.0, 15.0, 0.0),
            Vec3::Y,
        ),
    ] {
        let marker = review_alignment_marker(&mut app, hit).expect("a valid helper has an alignment marker");
        let expected = solidcraft_engine::doc::apply_point(&shown, at);
        assert!(marker.at.dist(expected) < 1e-6, "helper feedback must follow its occurrence: {:?} != {:?}", marker.at, expected);
        assert!(marker.z.dist(solidcraft_engine::doc::apply_vector(&shown, z)) < 1e-6);
    }
    assert_eq!(app.session.doc, before);
}

/// Edit Joint shows a limit typed as an expression as that expression, and OK keeps it (#20242).
#[test]
fn edit_joint_keeps_a_limit_typed_as_an_expression() {
    let mut app = two_boxes();
    let (a, b) = (occ(&app, "A"), occ(&app, "B"));
    app.run("parameters.add", json!({"name": "stop", "expression": "8 mm"})).unwrap();
    let (fa, fb) = (json!({"occurrence": a, "face": [10, 10, 10]}), json!({"occurrence": b, "face": [40, 10, 0]}));
    app.run("joint.create", json!({"type": "slider", "a": fa, "b": fb, "limits": [[0, "stop"]]})).unwrap();
    let id = app.session.doc.assembly.joints[0].id;
    let mut d = edit_joint(&app, id).unwrap();
    if let Kind::Assembly(Asm::Joint(f)) = &mut d.kind {
        let (on, _, hi) = &f.limits[0];
        assert!(*on);
        assert_eq!(hi, "stop");
        f.flip = true;
    }
    for (id, p) in apply_commands(&app, &d).unwrap() {
        app.run(&id, p).unwrap();
    }
    assert_eq!(app.session.doc.assembly.joints[0].exprs.limit(0), [None, Some("stop")]);
    app.run("parameters.change", json!({"name": "stop", "expression": "12 mm"})).unwrap();
    assert_eq!(app.session.doc.assembly.joints[0].limits[0], Some((0.0, 12.0)));
}

#[test]
fn the_edit_dialog_sets_and_shows_a_joints_dynamics() {
    let mut app = two_boxes();
    let (a, b) = (occ(&app, "A"), occ(&app, "B"));
    app.run(
        "joint.create",
        json!({"type": "revolute", "a": {"occurrence": a, "face": [10, 10, 10]}, "b": {"occurrence": b, "face": [40, 10, 0]}, "name": "J"}),
    )
    .unwrap();
    let id = app.session.doc.assembly.joints[0].id;
    let mut d = edit_joint(&app, id).unwrap();
    if let Kind::Assembly(Asm::Joint(f)) = &mut d.kind {
        f.dynamics[0][0] = "12.5".into();
        // A decimal comma is a number too, as in the length fields (#1347).
        f.dynamics[0][2] = "0,1".into();
    }
    for (id, p) in apply_commands(&app, &d).unwrap() {
        app.run(&id, p).unwrap();
    }
    let saved = app.session.doc.assembly.joints[0].dynamics[0].unwrap();
    assert_eq!((saved.effort, saved.damping), (Some(12.5), Some(0.1)));
    let mut d = edit_joint(&app, id).unwrap();
    if let Kind::Assembly(Asm::Joint(f)) = &mut d.kind {
        assert_eq!(f.dynamics[0][0], "12.5");
        f.dynamics[0] = Default::default();
    }
    for (id, p) in apply_commands(&app, &d).unwrap() {
        app.run(&id, p).unwrap();
    }
    assert!(app.session.doc.assembly.joints[0].dynamics.is_empty());
}

/// The armature and drive `joint.dynamics` saves have no fields in Edit Joint, so OK keeps
/// them, whatever it changes of the fields it shows.
#[test]
fn the_edit_dialog_keeps_a_joints_armature_and_drive() {
    let mut app = two_boxes();
    let (a, b) = (occ(&app, "A"), occ(&app, "B"));
    app.run(
        "joint.create",
        json!({"type": "revolute", "a": {"occurrence": a, "face": [10, 10, 10]}, "b": {"occurrence": b, "face": [40, 10, 0]}, "name": "J"}),
    )
    .unwrap();
    app.run("joint.dynamics", json!({"joint": "J", "armature": 0.002, "drive_stiffness": 6.0, "drive_damping": 0.1, "drive_target": 0.2})).unwrap();
    let id = app.session.doc.assembly.joints[0].id;
    for effort in ["", "3"] {
        let mut d = edit_joint(&app, id).unwrap();
        if let Kind::Assembly(Asm::Joint(f)) = &mut d.kind {
            f.dynamics[0][0] = effort.into();
        }
        for (id, p) in apply_commands(&app, &d).unwrap() {
            app.run(&id, p).unwrap();
        }
        let saved = app.session.doc.assembly.joints[0].dynamics[0].unwrap();
        assert_eq!(saved.armature, Some(0.002), "{effort}");
        let drive = saved.drive.unwrap_or_else(|| panic!("the drive is gone ({effort})"));
        assert_eq!((drive.stiffness, drive.damping, drive.target), (6.0, 0.1, 0.2));
    }
}

/// A joint changed to another type in Edit Joint keeps the armature and the drive of a value both
/// types have, wherever it is among them, and loses those of a value the new type has not: a drive
/// in N m/rad is never saved as one in N/m.
#[test]
fn a_joints_drive_goes_with_the_value_it_drives_when_the_type_changes() {
    // The type, the value driven, the new type, and the value that has the drive after it.
    for (from, index, to, kept) in [
        ("revolute", 0, "slider", None),
        ("slider", 0, "revolute", None),
        ("slider", 0, "cylindrical", Some(1)),
        ("revolute", 0, "cylindrical", Some(0)),
        ("cylindrical", 1, "slider", Some(0)),
    ] {
        let mut app = two_boxes();
        let (a, b) = (occ(&app, "A"), occ(&app, "B"));
        app.run(
            "joint.create",
            json!({"type": from, "a": {"occurrence": a, "face": [10, 10, 10]}, "b": {"occurrence": b, "face": [40, 10, 0]}, "name": "J"}),
        )
        .unwrap();
        let dynamics = json!({"joint": "J", "index": index, "armature": 0.002, "drive_stiffness": 6.0, "drive_damping": 0.1, "drive_target": 0.2});
        app.run("joint.dynamics", dynamics).unwrap();
        let id = app.session.doc.assembly.joints[0].id;
        let mut d = edit_joint(&app, id).unwrap();
        if let Kind::Assembly(Asm::Joint(f)) = &mut d.kind {
            f.select_kind(TYPES.iter().position(|t| *t == to).unwrap(), &app.session.doc);
        }
        for (id, p) in apply_commands(&app, &d).unwrap() {
            app.run(&id, p).unwrap();
        }
        let joint = &app.session.doc.assembly.joints[0];
        assert_eq!(joint.kind, JointKind::parse(to).unwrap());
        let driven: Vec<usize> = joint.dynamics.iter().enumerate().filter(|(_, d)| d.is_some()).map(|(i, _)| i).collect();
        assert_eq!(driven, kept.into_iter().collect::<Vec<_>>(), "{from} to {to}: {:?}", joint.dynamics);
        for d in joint.dynamics.iter().flatten() {
            assert_eq!(d.armature, Some(0.002), "{from} to {to}");
            assert_eq!(d.drive.map(|d| (d.stiffness, d.damping, d.target)), Some((6.0, 0.1, 0.2)), "{from} to {to}");
        }
    }
}

#[test]
fn find_limits_leaves_the_dynamics_out() {
    let mut app = two_boxes();
    let (a, b) = (occ(&app, "A"), occ(&app, "B"));
    app.run(
        "joint.create",
        json!({"type": "revolute", "a": {"occurrence": a, "face": [10, 10, 10]}, "b": {"occurrence": b, "face": [40, 10, 0]}, "name": "J"}),
    )
    .unwrap();
    let id = app.session.doc.assembly.joints[0].id;
    let mut d = edit_joint(&app, id).unwrap();
    let Kind::Assembly(Asm::Joint(f)) = &mut d.kind else { panic!("not a joint") };
    f.dynamics[0][0] = "lots".into();
    let commands = edit_commands(&app, f, &d.inputs).unwrap();
    assert!(commands.iter().all(|(c, _)| c != "joint.dynamics" && c != "joint.limits"), "{commands:?}");
}

#[test]
fn a_mistyped_dynamics_value_is_refused_with_a_message() {
    let mut app = two_boxes();
    let (a, b) = (occ(&app, "A"), occ(&app, "B"));
    app.run(
        "joint.create",
        json!({"type": "revolute", "a": {"occurrence": a, "face": [10, 10, 10]}, "b": {"occurrence": b, "face": [40, 10, 0]}, "name": "J"}),
    )
    .unwrap();
    let id = app.session.doc.assembly.joints[0].id;
    let mut d = edit_joint(&app, id).unwrap();
    for typed in ["lots", "nan", "inf", "-inf"] {
        if let Kind::Assembly(Asm::Joint(f)) = &mut d.kind {
            f.dynamics[0][0] = typed.into();
        }
        assert!(apply_commands(&app, &d).is_err(), "{typed}");
    }
}

/// #22615: Joint Origin dialog's Between Two Faces mode picks two planar faces and an optional
/// snap reference, creating a persistent `Snap::BetweenFaces` with `snap: Some(_)`.
#[test]
fn joint_origin_dialog_between_two_faces_mode_with_snap() {
    let mut app = two_boxes();
    app.start("joint.origin");
    let mut d = app.dialog.take().unwrap();
    let Kind::Assembly(Asm::JointOrigin { between_faces, name, .. }) = &mut d.kind else {
        panic!("not JointOrigin");
    };
    *between_faces = true;
    *name = "MidA".into();
    sync_joint_origin_inputs(&app, true, &mut d.inputs, &mut d.active);
    assert_eq!(d.inputs.len(), 3);
    assert_eq!(d.inputs[0].accept, PLANAR_FACES);
    assert_eq!(d.inputs[1].accept, PLANAR_FACES);
    assert_eq!(d.inputs[2].accept, SNAPS);

    // Pick left face (x = 0) and right face (x = 20) of A, plus top face (z = 10) as snap.
    d.inputs[0].items.push(face_sel(&app.session, Vec3::new(0.0, 10.0, 5.0)).unwrap());
    d.inputs[1].items.push(face_sel(&app.session, Vec3::new(20.0, 10.0, 5.0)).unwrap());
    d.inputs[2].items.push(face_sel(&app.session, Vec3::new(10.0, 10.0, 10.0)).unwrap());

    let cmds = apply_commands(&app, &d).unwrap();
    assert_eq!(cmds[0].0, "joint.origin");
    assert!(cmds[0].1["faces"].is_array(), "{cmds:?}");
    assert!(cmds[0].1["snap"].is_object(), "{cmds:?}");
    for (id, p) in cmds {
        app.run(&id, p).unwrap();
    }
    let made = app.session.doc.assembly.origins.iter().find(|o| o.name == "MidA").unwrap();
    assert!(matches!(made.origin.snap, Snap::BetweenFaces { snap: Some(_), .. }), "{:?}", made.origin.snap);
    let m = app.session.doc.origin_world(&app.session.model.state(), &made.origin).unwrap();
    let at = solidcraft_engine::doc::apply_point(&m, Vec3::ZERO);
    assert!(at.dist(Vec3::new(10.0, 10.0, 10.0)) < 1e-6, "{at:?}");
}

/// #22615: Joint dialog's Between Two Faces side mode creates a joint with `faces` + `snap`, and
/// Edit Joint reloads both faces and the snap while preserving the origin on offset-only edits.
#[test]
fn joint_dialog_between_two_faces_create_and_edit_roundtrip() {
    let mut app = two_boxes();
    app.start("joint.create");
    let mut d = app.dialog.take().unwrap();
    if let Kind::Assembly(Asm::Joint(f)) = &mut d.kind {
        let was = f.between_faces;
        f.between_faces[0] = true;
        sync_joint_side_inputs(&app, was, f, &mut d.inputs, &mut d.active);
        assert_eq!(f.alignment_base(), 4);
    }
    assert_eq!(d.inputs.len(), 6);
    // Side 1 (A): x = 0 and x = 20 faces + top face snap; Side 2 (B): bottom face at z = 0.
    d.inputs[0].items.push(face_sel(&app.session, Vec3::new(0.0, 10.0, 5.0)).unwrap());
    d.inputs[1].items.push(face_sel(&app.session, Vec3::new(20.0, 10.0, 5.0)).unwrap());
    d.inputs[2].items.push(face_sel(&app.session, Vec3::new(10.0, 10.0, 10.0)).unwrap());
    d.inputs[3].items.push(face_sel(&app.session, Vec3::new(40.0, 10.0, 0.0)).unwrap());

    let cmds = apply_commands(&app, &d).unwrap();
    assert_eq!(cmds[0].0, "joint.create");
    assert!(cmds[0].1["a"]["faces"].is_array(), "{cmds:?}");
    assert!(cmds[0].1["a"]["snap"].is_object(), "{cmds:?}");
    for (id, p) in cmds {
        app.run(&id, p).unwrap();
    }
    let id = app.session.doc.assembly.joints[0].id;
    let mut edit = edit_joint(&app, id).unwrap();
    let Kind::Assembly(Asm::Joint(f)) = &mut edit.kind else { panic!("not Joint") };
    assert_eq!(f.between_faces, [true, false]);
    assert_eq!(edit.inputs.len(), 6);
    assert_eq!(edit.inputs[0].items.len(), 1);
    assert_eq!(edit.inputs[1].items.len(), 1);
    assert_eq!(edit.inputs[2].items.len(), 1);
    // Changing only offset does not resend `a`, preserving the saved BetweenFaces origin.
    f.offset[2] = "5 mm".into();
    let edit_cmds = apply_commands(&app, &edit).unwrap();
    assert_eq!(edit_cmds[0].0, "joint.edit");
    assert!(edit_cmds[0].1.get("a").is_none(), "{edit_cmds:?}");
    assert_eq!(edit_cmds[0].1["offset"], json!("5 mm"));
}

/// A 20 x 20 x 10 mm part B in the component Group, turned a quarter round, beside the grounded A.
fn boxes_with_a_group() -> SolveApp {
    let mut app = two_boxes();
    for (id, p) in [
        ("component.create", json!({"name": "Group"})),
        ("component.create", json!({"name": "C"})),
        ("solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [60, 0, 0]})),
        ("component.activate", json!({"component": "root"})),
    ] {
        app.run(id, p).unwrap();
    }
    let group = occ(&app, "Group");
    app.run("occurrence.move", json!({"occurrence": group, "axis": [0, 0, 1], "angle": "90 deg"})).unwrap();
    app
}

/// What the Joint Origin dialog saves for `picks` on one part, Between Two Faces for more than one.
fn saved_origin(app: &mut SolveApp, picks: Vec<Sel>) -> JointOrigin {
    app.start("joint.origin");
    let mut d = app.dialog.take().unwrap();
    let between = picks.len() > 1;
    if let Kind::Assembly(Asm::JointOrigin { between_faces, .. }) = &mut d.kind {
        *between_faces = between;
    }
    sync_joint_origin_inputs(app, between, &mut d.inputs, &mut d.active);
    for (input, pick) in d.inputs.iter_mut().zip(picks) {
        input.items.push(pick);
    }
    for (id, p) in apply_commands(app, &d).unwrap() {
        app.run(&id, p).unwrap();
    }
    app.session.doc.assembly.origins.last().unwrap().origin.clone()
}

/// #32223: a pick on a part a shown exploded view has moved is taken where the design has the
/// part: the joint origin is the one the same pick gives without the view.
#[test]
fn a_joint_origin_picked_on_an_exploded_part_is_where_the_part_is() {
    let exploded = |part: &'static str, by: [i32; 3]| {
        move |app: &mut SolveApp| {
            let o = occ(app, part);
            app.run("explode.create", json!({"name": "Apart", "moves": [{"occurrence": o, "translate": by}]})).unwrap();
            app.run("explode.show", json!({"view": "Apart"})).unwrap();
        }
    };
    let ways: [(&str, &str, Box<dyn Fn(&mut SolveApp)>); 3] = [
        ("exploded", "B", Box::new(exploded("B", [25, 0, 0]))),
        ("in an exploded group", "C", Box::new(exploded("Group", [0, 35, 0]))),
        ("exploded in a turned group", "C", Box::new(exploded("C", [0, 35, 0]))),
    ];
    for (way, part, show) in &ways {
        let mut placed = boxes_with_a_group();
        let mut shown = boxes_with_a_group();
        show(&mut shown);
        let body = |app: &SolveApp| {
            let o = occ(app, part);
            let st = app.session.world_state().unwrap();
            let name = st.bodies.iter().find(|b| placement_of_body(&app.session, &b.name).is_some_and(|p| p.last() == Some(&o)));
            st.body(&name.unwrap().name).unwrap().clone()
        };
        let (here, there) = (body(&placed), body(&shown));
        // The same faces, edge and corner of the part, at the points each app shows them at.
        let face = |b: &solidcraft_engine::doc::ModelBody, index: usize| {
            let point = b.joint_faces().unwrap().iter().find(|f| f.index == index).unwrap().centroid;
            Sel::Face { body: b.name.clone(), index, point }
        };
        let edge = |b: &solidcraft_engine::doc::ModelBody| Sel::Edge { body: b.name.clone(), index: 0, point: polyline_mid(&b.mesh().edges[0]) };
        let corner = |b: &solidcraft_engine::doc::ModelBody| Sel::Vertex { body: b.name.clone(), point: b.mesh().edges[0][0] };
        let normal = |index: usize| here.joint_faces().unwrap().iter().find(|f| f.index == index).unwrap().plane_normal.unwrap();
        let opposite = (1..6).find(|i| normal(*i).dot(normal(0)) < -0.9).unwrap();
        let side = (1..6).find(|i| normal(*i).dot(normal(0)).abs() < 0.1).unwrap();
        let picks: [(&str, Vec<Sel>, Vec<Sel>); 5] = [
            ("two faces", vec![face(&here, 0), face(&here, opposite)], vec![face(&there, 0), face(&there, opposite)]),
            (
                "two faces and a snap",
                vec![face(&here, 0), face(&here, opposite), face(&here, side)],
                vec![face(&there, 0), face(&there, opposite), face(&there, side)],
            ),
            ("a face", vec![face(&here, 0)], vec![face(&there, 0)]),
            ("an edge", vec![edge(&here)], vec![edge(&there)]),
            ("a corner", vec![corner(&here)], vec![corner(&there)]),
        ];
        for (what, on_placed, on_shown) in picks {
            let expected = saved_origin(&mut placed, on_placed);
            let saved = saved_origin(&mut shown, on_shown);
            let at = |app: &SolveApp, o: &JointOrigin| app.session.doc.origin_world(&app.session.model.state(), o).unwrap();
            let (e, s) = (at(&placed, &expected), at(&shown, &saved));
            assert!(e.iter().flatten().zip(s.iter().flatten()).all(|(x, y)| (x - y).abs() < 1e-6), "{what}, {way}: {s:?} wants {e:?}");
            let named = |o: &JointOrigin| format!("{:?}", side_pick(&placed, o).map(|sel| body_of(&sel).map(str::to_string)));
            assert_eq!(named(&saved), named(&expected), "{what}, {way}: kept by the same item of the part");
        }
    }
}

/// #32223: with an exploded view shown, Between Two Faces in the Joint dialog takes the faces
/// where they show, draws its marker between them there, and Edit Joint shows them there again,
/// so one face can be picked anew.
#[test]
fn joint_between_two_faces_of_an_exploded_part_is_made_and_edited_where_it_shows() {
    let mut app = two_boxes();
    let b = occ(&app, "B");
    app.run("explode.create", json!({"name": "Apart", "moves": [{"occurrence": b, "translate": [25, 0, 0]}]})).unwrap();
    app.run("explode.show", json!({"view": "Apart"})).unwrap();
    app.start("joint.create");
    let mut d = app.dialog.take().unwrap();
    if let Kind::Assembly(Asm::Joint(f)) = &mut d.kind {
        let was = f.between_faces;
        f.between_faces[0] = true;
        sync_joint_side_inputs(&app, was, f, &mut d.inputs, &mut d.active);
    }
    // B is at x = 30 to 50 and shows at x = 55 to 75.
    d.inputs[0].items.push(face_sel(&app.session, Vec3::new(55.0, 10.0, 5.0)).unwrap());
    d.inputs[1].items.push(face_sel(&app.session, Vec3::new(75.0, 10.0, 5.0)).unwrap());
    d.inputs[3].items.push(face_sel(&app.session, Vec3::new(10.0, 10.0, 10.0)).unwrap());
    let param = between_faces_param(&app, &d.inputs, 0).unwrap();
    assert_eq!(param["faces"], json!([[30.0, 10.0, 5.0], [50.0, 10.0, 5.0]]));
    let marker = between_faces_snap_pt(&app, &param).unwrap().at;
    assert!(marker.dist(Vec3::new(65.0, 10.0, 5.0)) < 1e-6, "the marker is on the part as shown: {marker:?}");
    for (id, p) in apply_commands(&app, &d).unwrap() {
        app.run(&id, p).unwrap();
    }
    let joint = app.session.doc.assembly.joints[0].clone();
    let mut edit = edit_joint(&app, joint.id).unwrap();
    let world = app.session.world_state().unwrap();
    for (i, input) in edit.inputs[..2].iter().enumerate() {
        let Some(Sel::Face { body, index, point }) = input.items.first() else { panic!("face {i}: {:?}", input.items) };
        let off = face_dist(&world.body(body).unwrap().mesh(), *index, *point).unwrap();
        assert!(off < 1e-6, "face {i} is picked {off} mm off the part as shown");
    }
    // Pick the second face anew: the first, as the dialog loaded it, is sent with it.
    if let Some(Sel::Face { point, .. }) = edit.inputs[1].items.first_mut() {
        *point += Vec3::new(0.0, 2.0, 0.0);
    }
    let commands = apply_commands(&app, &edit).unwrap();
    assert!(commands[0].1["a"]["faces"].is_array(), "{commands:?}");
    for (id, p) in commands {
        app.run(&id, p).unwrap();
    }
    let names = |o: &JointOrigin| match &o.snap {
        Snap::BetweenFaces { a, b, .. } => [a.face.clone(), b.face.clone()],
        other => panic!("{other:?}"),
    };
    assert_eq!(names(&app.session.doc.assembly.joints[0].a), names(&joint.a));
}

/// #32223: a face picked on the preview of a joint that turns an exploded part goes back to where
/// that part shows without the preview, as the picks made before it are.
#[test]
fn a_pick_on_a_joints_preview_goes_back_to_where_the_exploded_part_shows() {
    let mut app = two_boxes();
    let b = occ(&app, "B");
    app.run("explode.create", json!({"name": "Apart", "moves": [{"occurrence": b, "translate": [25, 0, 0]}]})).unwrap();
    app.run("explode.show", json!({"view": "Apart"})).unwrap();
    app.start("joint.create");
    let mut d = app.dialog.take().unwrap();
    for p in [Vec3::new(65.0, 10.0, 0.0), Vec3::new(10.0, 10.0, 10.0)] {
        d.pick(&app.session, face_sel(&app.session, p).unwrap());
    }
    if let Kind::Assembly(Asm::Joint(f)) = &mut d.kind {
        f.angle = "90 deg".into();
    }
    app.dialog = Some(d);
    settle_alignment_update(&mut app, &egui::Context::default());
    let interaction = app.preview.interaction.as_ref().unwrap();
    let world = app.session.world_state().unwrap();
    let mut turned = false;
    for body in &interaction.state.bodies {
        let to_shown = interaction.to_document[&body.name];
        turned |= to_shown[0][0].abs() < 0.5;
        let before = world.body(&body.name).unwrap().joint_faces().unwrap();
        for face in body.joint_faces().unwrap().iter() {
            let want = before.iter().find(|f| f.index == face.index).unwrap().centroid;
            let got = solidcraft_engine::doc::apply_point(&to_shown, face.centroid);
            assert!(got.dist(want) < 1e-6, "face {} of {}: {got:?} wants {want:?}", face.index, body.name);
        }
    }
    assert!(turned, "the joint turns the part");
}

/// #29708: with Between Two Faces on both sides, each face pick goes on to the next face; the
/// optional snaps are left for the user to click, and a pick there stays where it is asked for.
#[test]
fn joint_between_two_faces_picks_go_face_to_face_past_the_optional_snaps() {
    let mut app = two_boxes();
    app.start("joint.create");
    let mut d = app.dialog.take().unwrap();
    if let Kind::Assembly(Asm::Joint(f)) = &mut d.kind {
        let was = f.between_faces;
        f.between_faces = [true, true];
        sync_joint_side_inputs(&app, was, f, &mut d.inputs, &mut d.active);
    }
    let label = |d: &Dialog| d.inputs[d.active].label;
    assert_eq!(label(&d), "joint.side_1_face_1");
    d.pick(&app.session, face_sel(&app.session, Vec3::new(0.0, 10.0, 5.0)).unwrap());
    assert_eq!(label(&d), "joint.side_1_face_2");
    d.pick(&app.session, face_sel(&app.session, Vec3::new(20.0, 10.0, 5.0)).unwrap());
    assert_eq!(label(&d), "joint.side_2_face_1", "the snap is skipped");
    d.pick(&app.session, face_sel(&app.session, Vec3::new(40.0, 10.0, 0.0)).unwrap());
    assert_eq!(label(&d), "joint.side_2_face_2");
    // A snap is still taken when its field is chosen.
    d.active = d.inputs.iter().position(|i| i.label == "joint.side_1_snap").unwrap();
    d.pick(&app.session, face_sel(&app.session, Vec3::new(10.0, 10.0, 10.0)).unwrap());
    assert_eq!(d.inputs.iter().find(|i| i.label == "joint.side_1_snap").map(|i| i.items.len()), Some(1));
    assert_eq!(label(&d), "joint.side_2_face_2", "on to the face still empty");
}

/// A 20 mm cube jointed face to face onto a grounded 100 x 100 x 10 plate (the case in #23822).
fn cube_on_plate() -> SolveApp {
    let mut s = solidcraft_engine_app::session();
    for (name, size, corner, grounded) in [("Base", [100, 100, 10], [0, 0, 0], true), ("Block", [20, 20, 20], [200, 0, 0], false)] {
        s.execute("component.activate", &json!({"component": "root"})).unwrap();
        s.execute("component.create", &json!({"name": name, "activate": true, "grounded": grounded})).unwrap();
        s.execute("solid.box", &json!({"length": size[0], "width": size[1], "height": size[2], "corner": corner})).unwrap();
    }
    s.execute("component.activate", &json!({"component": "root"})).unwrap();
    SolveApp::new(s, Services::default())
}

/// Offset X and Offset Y in the Joint dialog move the part along world X and Y: on a cube
/// jointed onto a plate, Offset X = 10 mm puts the cube 10 mm along +X, not along Y (#23822).
#[test]
fn joint_offset_x_and_y_move_the_part_along_world_x_and_y() {
    for (offset, expected) in [(["0", "0"], [50.0, 50.0]), (["10 mm", "0"], [60.0, 50.0]), (["0", "10 mm"], [50.0, 60.0])] {
        let mut app = cube_on_plate();
        app.start("joint.create");
        let mut d = app.dialog.clone().unwrap();
        // Component 1: the cube's bottom face; component 2: the plate's top face.
        for at in [Vec3::new(210.0, 10.0, 0.0), Vec3::new(50.0, 50.0, 10.0)] {
            d.pick(&app.session, face_sel(&app.session, at).unwrap());
        }
        let Kind::Assembly(Asm::Joint(f)) = &mut d.kind else { panic!("joint form") };
        f.kind = 0; // rigid
        f.offset[0] = offset[0].into();
        f.offset[1] = offset[1].into();
        for (id, p) in apply_commands(&app, &d).unwrap() {
            app.run(&id, p).unwrap();
        }
        let b = occurrence_bounds(&app.session, &[occ(&app, "Block")]);
        let centre = [(b.min.x + b.max.x) / 2.0, (b.min.y + b.max.y) / 2.0];
        assert!(
            (centre[0] - expected[0]).abs() < 1e-6 && (centre[1] - expected[1]).abs() < 1e-6 && (b.min.z - 10.0).abs() < 1e-6,
            "Offset X {}, Offset Y {}: the cube's centre is at x {:.3}, y {:.3} (bottom z {:.3}), expected x {}, y {} on the plate",
            offset[0],
            offset[1],
            centre[0],
            centre[1],
            b.min.z,
            expected[0],
            expected[1]
        );
    }
}

/// Edit Joint shows a joint's lateral offsets along world X and Y as they were typed, sends
/// nothing for them when they are left as shown, and moves the part along world X when Offset X
/// changes (#23822).
#[test]
fn edit_joint_shows_and_sends_offsets_along_world_x_and_y() {
    let mut app = cube_on_plate();
    app.start("joint.create");
    let mut d = app.dialog.clone().unwrap();
    for at in [Vec3::new(210.0, 10.0, 0.0), Vec3::new(50.0, 50.0, 10.0)] {
        d.pick(&app.session, face_sel(&app.session, at).unwrap());
    }
    let Kind::Assembly(Asm::Joint(f)) = &mut d.kind else { panic!("joint form") };
    f.offset[0] = "10 mm".into();
    for (id, p) in apply_commands(&app, &d).unwrap() {
        app.run(&id, p).unwrap();
    }
    let joint = &app.session.doc.assembly.joints[0];
    assert!(matches!(joint.a.snap, Snap::FaceCenter { .. }), "component 1 stays on its face: {:?}", joint.a.snap);
    let id = joint.id;
    let mut edit = edit_joint(&app, id).unwrap();
    let Kind::Assembly(Asm::Joint(f)) = &mut edit.kind else { panic!("joint form") };
    let value = |t: &str| crate::length_input::eval(&app.session.doc, t, ValueKind::Length).unwrap();
    assert!((value(&f.offset[0]) - 10.0).abs() < 1e-9 && value(&f.offset[1]).abs() < 1e-9, "shown {:?}", f.offset);
    let p = apply_commands(&app, &edit).unwrap()[0].1.clone();
    assert!(p.get("offset_x").is_none() && p.get("offset_y").is_none(), "offsets left as shown aren't sent: {p}");
    let Kind::Assembly(Asm::Joint(f)) = &mut edit.kind else { panic!("joint form") };
    f.offset[0] = "25 mm".into();
    for (id, p) in apply_commands(&app, &edit).unwrap() {
        app.run(&id, p).unwrap();
    }
    let b = occurrence_bounds(&app.session, &[occ(&app, "Block")]);
    let centre = [(b.min.x + b.max.x) / 2.0, (b.min.y + b.max.y) / 2.0];
    assert!((centre[0] - 75.0).abs() < 1e-6 && (centre[1] - 50.0).abs() < 1e-6, "the cube's centre is at {centre:?}");
}

/// On a part turned 45 degrees about Z, each of the joint's axes mixes world X and Y: an offset
/// typed as an expression is sent as that mix of expressions, worth the mapped value, so the
/// joint still follows its parameter (#23822).
#[test]
fn offsets_typed_as_expressions_stay_expressions_on_a_turned_part() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    app.run("parameters.add", json!({"name": "gap", "expression": "4 mm"})).unwrap();
    let h = std::f64::consts::FRAC_1_SQRT_2;
    let turned = [[h, h, 0.0, 0.0], [-h, h, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let m = offset_map(&turned, 1.0).unwrap();
    let sent = frame_offsets(&m, ["gap", "0 mm"], [4.0, 0.0]);
    for (r, value) in sent.iter().enumerate() {
        let text = value.as_str().unwrap_or_else(|| panic!("an expression, not {value}"));
        assert!(text.contains("gap"), "{text}");
        let worth = crate::length_input::eval(&app.session.doc, text, ValueKind::Length).unwrap();
        assert!((worth - m[r][0] * 4.0).abs() < 1e-9, "{text} is {worth}");
    }
    // Plain numbers still go as values, and a swap of world axes keeps the text as typed.
    assert_eq!(frame_offsets(&m, ["4 mm", "0"], [4.0, 0.0])[0], json!(m[0][0] * 4.0));
    let up = [[0.0, 1.0, 0.0, 0.0], [-1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    assert_eq!(frame_offsets(&offset_map(&up, 1.0).unwrap(), ["gap", "0"], [4.0, 0.0]), [json!(0.0), json!("gap")]);
}

#[test]
fn joint_kind_changes_keep_limits_for_each_type() {
    let app = two_boxes();
    let doc = &app.session.doc;
    let mut form = JointForm::new(false, doc);
    let rotary = TYPES.iter().position(|name| *name == "revolute").unwrap();
    let linear = TYPES.iter().position(|name| *name == "slider").unwrap();
    form.select_kind(rotary, doc);
    form.fit_limits(doc);
    form.limits[0] = (true, "25 deg".into(), "64 deg".into());
    form.select_kind(linear, doc);
    form.fit_limits(doc);
    assert_ne!(form.limits[0].1, "25 deg", "an angle limit is not a length limit");
    form.limits[0] = (true, "7 mm".into(), "45 mm".into());
    form.select_kind(rotary, doc);
    assert_eq!(form.limits[0], (true, "25 deg".into(), "64 deg".into()));
    form.select_kind(linear, doc);
    assert_eq!(form.limits[0], (true, "7 mm".into(), "45 mm".into()));
}

/// Owner, 2026-12-17: changing a tool's mode keeps the value typed. A Cylindrical joint has a
/// Revolute's angle and a Slider's distance: the limits typed for those stay when the type
/// changes to Cylindrical; a value of another kind (an angle and a length) never crosses.
#[test]
fn joint_kind_changes_keep_the_limits_of_a_value_both_types_have() {
    let app = two_boxes();
    let doc = &app.session.doc;
    let mut form = JointForm::new(false, doc);
    let at = |name: &str| TYPES.iter().position(|t| *t == name).unwrap();
    form.select_kind(at("revolute"), doc);
    form.fit_limits(doc);
    form.limits[0] = (true, "25 deg".into(), "64 deg".into());
    form.select_kind(at("cylindrical"), doc);
    assert_eq!(form.limits[0], (true, "25 deg".into(), "64 deg".into()), "Cylindrical's angle");
    assert!(!form.limits[1].0, "its distance was never limited");
    form.select_kind(at("slider"), doc);
    form.fit_limits(doc);
    assert!(!form.limits[0].0 && form.limits[0].1 != "25 deg", "no angle on a slider's distance");
    form.limits[0] = (true, "7 mm".into(), "45 mm".into());
    form.select_kind(at("cylindrical"), doc);
    assert_eq!(form.limits, [(true, "25 deg".into(), "64 deg".into()), (true, "7 mm".into(), "45 mm".into())]);
}

#[test]
fn edit_joint_keep_in_place_defaults_off_and_emits_keep_in_place_when_enabled() {
    let mut app = cube_on_plate();
    app.start("joint.create");
    let mut d = app.dialog.clone().unwrap();
    for at in [Vec3::new(210.0, 10.0, 0.0), Vec3::new(50.0, 50.0, 10.0)] {
        d.pick(&app.session, face_sel(&app.session, at).unwrap());
    }
    for (id, p) in apply_commands(&app, &d).unwrap() {
        app.run(&id, p).unwrap();
    }
    let joint_id = app.session.doc.assembly.joints[0].id;
    let block_occ = occ(&app, "Block");
    let before_world = solidcraft_engine::doc::joints::occurrence_world(&app.session.doc, block_occ);

    let mut edit = edit_joint(&app, joint_id).unwrap();
    let Kind::Assembly(Asm::Joint(f)) = &edit.kind else { panic!("joint form") };
    assert!(!f.keep_in_place, "keep_in_place must default to off");
    let default_cmds = apply_commands(&app, &edit).unwrap();
    assert_eq!(default_cmds[0].0, "joint.edit");
    assert!(default_cmds[0].1.get("keep_in_place").is_none(), "keep_in_place is omitted when unchecked: {}", default_cmds[0].1);

    // Re-pick Component 1 (side a) to Block's top face with keep_in_place enabled.
    let top_sel = face_sel(&app.session, Vec3::new(50.0, 50.0, 30.0)).unwrap();
    edit.inputs[0].items = vec![top_sel];
    let Kind::Assembly(Asm::Joint(f)) = &mut edit.kind else { panic!("joint form") };
    f.keep_in_place = true;
    let keep_cmds = apply_commands(&app, &edit).unwrap();
    assert_eq!(keep_cmds[0].0, "joint.edit");
    let params = &keep_cmds[0].1;
    assert_eq!(params["keep_in_place"], json!(true), "{params}");
    for conflicting in ["offset", "offset_x", "offset_y", "angle", "flip"] {
        assert!(params.get(conflicting).is_none(), "conflicting {conflicting} must not be emitted with keep_in_place: {params}");
    }

    for (id, p) in keep_cmds {
        app.run(&id, p).unwrap();
    }
    let after_world = solidcraft_engine::doc::joints::occurrence_world(&app.session.doc, block_occ);
    let (dt, da) = solidcraft_engine::doc::joints::transform_mismatch(&before_world, &after_world);
    assert!(dt < 1e-6 && da < 1e-8, "Block moved by ({dt}, {da})");
}

/// Reverse Direction in the Joint dialog turns a revolute joint the other way (#33564): sent when
/// ticked, shown again by Edit Joint, and sent there only when changed. Other types don't have it.
#[test]
fn the_joint_dialog_reverses_a_revolute_joint() {
    let mut app = cube_on_plate();
    app.start("joint.create");
    let mut d = app.dialog.clone().unwrap();
    for at in [Vec3::new(210.0, 10.0, 0.0), Vec3::new(50.0, 50.0, 10.0)] {
        d.pick(&app.session, face_sel(&app.session, at).unwrap());
    }
    let type_of = |name: &str| TYPES.iter().position(|t| *t == name).unwrap();
    let doc = app.session.doc.clone();
    let set = |d: &mut Dialog, kind: &str, reverse: bool| {
        let Kind::Assembly(Asm::Joint(f)) = &mut d.kind else { panic!("joint form") };
        f.select_kind(type_of(kind), &doc);
        f.reverse = reverse;
    };
    set(&mut d, "slider", true);
    assert!(apply_commands(&app, &d).unwrap()[0].1.get("reverse").is_none(), "a slider has no direction to reverse");
    set(&mut d, "revolute", false);
    assert!(apply_commands(&app, &d).unwrap()[0].1.get("reverse").is_none());
    set(&mut d, "revolute", true);
    for (id, p) in apply_commands(&app, &d).unwrap() {
        app.run(&id, p).unwrap();
    }
    assert!(app.session.doc.assembly.joints[0].reverse);
    let id = app.session.doc.assembly.joints[0].id;
    let mut edit = edit_joint(&app, id).unwrap();
    assert!(apply_commands(&app, &edit).unwrap()[0].1.get("reverse").is_none(), "unchanged");
    let Kind::Assembly(Asm::Joint(f)) = &mut edit.kind else { panic!("joint form") };
    assert!(std::mem::replace(&mut f.reverse, false), "Edit Joint shows it");
    for (id, p) in apply_commands(&app, &edit).unwrap() {
        app.run(&id, p).unwrap();
    }
    assert!(!app.session.doc.assembly.joints[0].reverse);
}

/// Reverse Direction turns the joint's own X and Y, not the offsets the window shows: they still
/// place the part along world X and Y once it is ticked in Edit Joint (#33564).
#[test]
fn reversing_a_joint_keeps_its_offsets_along_world_x_and_y() {
    let mut app = cube_on_plate();
    app.start("joint.create");
    let mut d = app.dialog.clone().unwrap();
    for at in [Vec3::new(210.0, 10.0, 0.0), Vec3::new(50.0, 50.0, 10.0)] {
        d.pick(&app.session, face_sel(&app.session, at).unwrap());
    }
    let doc = app.session.doc.clone();
    let Kind::Assembly(Asm::Joint(f)) = &mut d.kind else { panic!("joint form") };
    f.select_kind(TYPES.iter().position(|t| *t == "revolute").unwrap(), &doc);
    f.offset[..2].clone_from_slice(&["10 mm".into(), "4 mm".into()]);
    for (id, p) in apply_commands(&app, &d).unwrap() {
        app.run(&id, p).unwrap();
    }
    // At an angle, side A's axes turn with the direction.
    let hinge = app.session.doc.assembly.joints[0].name.clone();
    app.run("joint.drive", json!({"joint": hinge, "value": 30})).unwrap();
    let centre = |app: &SolveApp| {
        let b = occurrence_bounds(&app.session, &[occ(app, "Block")]);
        [(b.min.x + b.max.x) / 2.0, (b.min.y + b.max.y) / 2.0, b.min.z]
    };
    let before = centre(&app);
    for reverse in [true, false] {
        let mut edit = edit_joint(&app, app.session.doc.assembly.joints[0].id).unwrap();
        let Kind::Assembly(Asm::Joint(f)) = &mut edit.kind else { panic!("joint form") };
        f.reverse = reverse;
        for (id, p) in apply_commands(&app, &edit).unwrap() {
            app.run(&id, p).unwrap();
        }
        assert_eq!(app.session.doc.assembly.joints[0].reverse, reverse);
        let after = centre(&app);
        assert!(before.iter().zip(after).all(|(a, b)| (a - b).abs() < 1e-6), "{reverse}: {before:?} {after:?}");
    }
}

/// Hovering a filled single-pick field in Edit Joint (such as Component 1 whose body/face label is
/// truncated in the narrow control column) shows the full picked label in the hover tooltip and
/// highlights that face in the viewport without triggering transient alignment preview (#25363).
#[test]
fn joint_dialog_hover_shows_full_face_label_and_highlights_face() {
    let mut h = crate::scenario::Harness::new();
    let c1 = h.app.run("component.create", json!({"name": "OuterHousing"})).unwrap()["component"].as_u64().unwrap();
    h.app.run("component.activate", json!({"component": c1})).unwrap();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "OuterHousingBody"})).unwrap();
    let c2 = h.app.run("component.create", json!({"name": "MotorBracket"})).unwrap()["component"].as_u64().unwrap();
    h.app.run("component.activate", json!({"component": c2})).unwrap();
    h.app.run("solid.box", json!({"corner": [60, 0, 0], "length": 30, "width": 25, "height": 15, "body_name": "MotorBracketBody"})).unwrap();
    h.app.run("component.activate", json!({"component": 0})).unwrap();
    let face1 = face_sel(&h.app.session, Vec3::new(20.0, 15.0, 20.0)).expect("OuterHousingBody top face");
    let face2 = face_sel(&h.app.session, Vec3::new(75.0, 12.5, 15.0)).expect("MotorBracketBody top face");
    h.app.start("joint.create");
    let mut d = h.app.dialog.clone().unwrap();
    d.pick(&h.app.session, face1.clone());
    d.pick(&h.app.session, face2);
    for (id, p) in apply_commands(&h.app, &d).unwrap() {
        h.app.run(&id, p).unwrap();
    }
    let joint_id = h.app.session.doc.assembly.joints[0].id;
    h.app.dialog = edit_joint(&h.app, joint_id);
    h.ctx.global_style_mut(|style| style.interaction.tooltip_delay = 0.0);
    h.frames(3);

    let full_label = {
        let d = h.app.dialog.as_ref().unwrap();
        let item = d.inputs[0].items.first().expect("Component 1 face pick");
        crate::dialogs::selection_label(&h.app.session, h.app.preferences.origin_plane_names, d, &d.inputs[0], item)
    };
    assert!(full_label.starts_with("OuterHousingBody"), "expected long face label, got {full_label}");

    // The narrow chip clips the long body/face label.
    let mut elided_in_chip = false;
    for shape in &h.shapes {
        crate::test_support::each_shape(&shape.shape, &mut |shape| {
            if let egui::Shape::Text(text) = shape {
                elided_in_chip |= text.galley.text() == full_label && text.galley.elided;
            }
        });
    }
    assert!(elided_in_chip, "Component 1 label should be elided in the narrow dialog field: {full_label}");

    // Hover over the text portion of Component 1 (left of the Clear button).
    let rect = crate::scenario::rect_of("dialog:field:Component 1").expect("Component 1 field rect");
    let hover_at = egui::pos2(rect.left() + 16.0, rect.center().y);
    h.frame_with(vec![egui::Event::PointerMoved(hover_at)]);
    h.frames(4);

    let mut full_in_tooltip = false;
    let mut painted = Vec::new();
    for shape in &h.shapes {
        crate::test_support::each_shape(&shape.shape, &mut |shape| {
            if let egui::Shape::Text(text) = shape {
                let shown = text.galley.text();
                if shown.contains("OuterHousing") || shown.contains("click") {
                    painted.push((shown.to_string(), text.galley.elided));
                }
                full_in_tooltip |= shown.starts_with(&full_label) && shown.contains('\n') && !text.galley.elided;
            }
        });
    }
    assert!(
        full_in_tooltip,
        "hovering Component 1 must paint the full untruncated label `{full_label}` in its tooltip; rect={rect:?}, hover_at={hover_at:?}, list_hover={:?}, painted={painted:?}",
        h.app.dialog.as_ref().unwrap().list_hover
    );

    let expected_pick = h.app.dialog.as_ref().unwrap().inputs[0].items[0].clone();
    assert_eq!(h.app.dialog.as_ref().unwrap().list_hover, Some((0, expected_pick)), "hovering Component 1 must light up its face in the viewport");

    // While hovering a dialog selection field, alignment hover preview must stay off.
    if let Some(d) = h.app.dialog.as_mut() {
        d.active = 2;
        if let Kind::Assembly(Asm::Joint(f)) = &mut d.kind {
            f.preview_alignment_on_hover = true;
        }
    }
    assert!(alignment_hover_commands(&h.app, h.app.dialog.as_ref().unwrap()).is_none());

    // Moving the pointer off the chip clears the viewport highlight.
    h.frame_with(vec![egui::Event::PointerMoved(egui::pos2(20.0, 20.0))]);
    h.frames(2);
    assert_eq!(h.app.dialog.as_ref().unwrap().list_hover, None);
}

/// #26225: the results copy as CSV, a name with a comma or a formula's start kept as text.
#[test]
fn interference_results_copy_as_csv() {
    let r = json!({
        "overlaps": [{"a": "Plate, top", "b": "=Pin", "volume_mm3": 8.5, "center": [1.0, 2.0, 3.0]}],
        "near": [{"a": "A", "b": "B", "distance_mm": 0.25, "from": [4.0, 5.0, 6.0]}],
        "unchecked": [{"a": "Scan", "b": null, "reason": "mesh body: not checked"}],
    });
    let text = interference_csv(&r).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 4, "{text}");
    assert!(lines[1].starts_with(r#""interferes","Plate, top","'=Pin","8.5","","1","2","3""#), "{text}");
    assert!(lines[2].starts_with(r#""too close","A","B","","0.25","4","5","6""#), "{text}");
    assert!(lines[3].contains("mesh body: not checked"), "{text}");
    assert!(interference_csv(&json!({"overlaps": [], "near": [], "unchecked": []})).is_none());
}

/// Edit Feature of a circular pattern about a straight edge keeps the reference to that edge: OK
/// on an unchanged form sent the edge as a fixed line, so the pattern no longer followed the edge
/// when it moved.
#[test]
fn edit_circular_pattern_about_a_straight_edge_keeps_its_edge_reference() {
    // The edge picked at its middle and away from it.
    for height in [10, 5] {
        for (placing, matrix) in [
            ("unplaced", None),
            ("moved", Some(json!({"translate": [40, 15, 5]}))),
            ("turned", Some(json!({"matrix": [[0, -1, 0, 10], [1, 0, 0, 20], [0, 0, 1, 3]]}))),
        ] {
            let mut h = crate::scenario::Harness::new();
            h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
            for (corner, name) in [([0, 0, 0], "PB"), ([100, 0, 0], "B2")] {
                h.app
                    .run("solid.box", json!({"corner": corner, "length": 60, "width": 40, "height": 20, "body_name": name, "operation": "new"}))
                    .unwrap();
            }
            let id =
                h.app.run("solid.pattern.circular", json!({"bodies": ["B2"], "axis": {"edge": [60, 0, height]}, "count": 3})).unwrap()["feature"]
                    .as_u64()
                    .unwrap();
            if let Some(mut mv) = matrix {
                h.app.run("component.activate", json!({"component": "root"})).unwrap();
                mv["occurrence"] = json!(occ(&h.app, "Part"));
                h.app.run("occurrence.move", mv).unwrap();
                h.app.run("component.activate", json!({"component": "Part"})).unwrap();
            }
            let saved = |app: &SolveApp| {
                let axis_ref = match &app.session.doc.feature(id).unwrap().kind {
                    solidcraft_engine::doc::FeatureKind::Pattern {
                        faces: _,
                        faces_body: _,
                        pattern: solidcraft_engine::doc::PatternKind::Circular { axis_ref, .. },
                        ..
                    } => axis_ref.clone(),
                    other => panic!("{other:?}"),
                };
                let state = app.session.world_state().unwrap();
                let bounds: Vec<_> = state.bodies.iter().map(|b| format!("{}: {:?}", b.name, b.mesh().bounds())).collect();
                (axis_ref, bounds)
            };
            let before = saved(&h.app);
            assert!(before.0.is_some(), "{placing}, height {height}: made with a reference to the edge");
            h.app.edit_feature(id);
            let d = h.app.dialog.take().unwrap_or_else(|| panic!("{placing}, height {height}: no dialog"));
            crate::dialogs::run_dialog(&mut h.app, &d).unwrap_or_else(|e| panic!("{placing}, height {height}: {e}"));
            assert_eq!(saved(&h.app), before, "{placing}, height {height}: the pattern still follows the edge");
        }
    }
}

/// #26225: the window's own button, after a check that found an overlap.
#[test]
fn interference_window_copies_its_results() {
    let mut h = crate::scenario::Harness::new();
    for name in ["One", "Two"] {
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"operation":"new","body_name":name})).unwrap();
    }
    h.app.start("inspect.interference");
    h.settle();
    h.step(&json!({"widget": "Compute"})).unwrap();
    h.settle();
    h.step(&json!({"widget": "Copy as CSV"})).unwrap();
    h.settle();
    assert_eq!(h.app.status.as_ref().map(|(text, ..)| text.as_str()), Some("Interference results copied as CSV"));
}

/// Edit Feature of a surface command (or a Pipe along edges) that keeps the faces or edges it was
/// picked on, in a moved or turned component: OK on an unchanged form took the shown points for
/// points of the component. Offset, Extend, Untrim, Blend, Patch, Fillet, Chamfer and Pipe were
/// refused ("no face of PB at [70, 35, 25]"), and Unstitch and Reverse Normal kept the shown
/// points as their picks. Ruled, Match, Fair, Morph and Surface Sweep went the same way, and
/// Ruled and Morph also keep a direction, which is stored in the component's frame. So did the stored points the form shows no pick for: a Blend's seam and
/// align points, a Patch's point off the faces and an Extend's up-to point off its target.
/// Surface Loft and Boundary Surface on edges were refused, or went to another edge (#40102).
/// Surface Extrude to a point, Rib, Web and the planes along a path, tangent and in the middle did
/// it too (#40140).
#[test]
fn edit_surface_picks_in_a_moved_component_keep_their_saved_points() {
    fn sketch(h: &mut crate::scenario::Harness, name: &str, plane: Value, p0: [i32; 2], p1: [i32; 2]) {
        h.app.run("sketch.create", json!({"plane": plane, "name": name})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0": p0, "p1": p1})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
    }
    fn line(h: &mut crate::scenario::Harness, name: &str, plane: &str, points: [[i32; 2]; 2]) {
        h.app.run("sketch.create", json!({"plane": plane, "name": name})).unwrap();
        h.app.run("sketch.line", json!({"points": points, "ids": ["a"]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
    }
    fn patch(h: &mut crate::scenario::Harness, name: &str, plane: Value, p0: [i32; 2], p1: [i32; 2], body: &str) {
        sketch(h, name, plane, p0, p1);
        h.app.run("surface.patch", json!({"sketch": name, "body_name": body})).unwrap();
    }
    let block = |h: &mut crate::scenario::Harness| {
        h.app.run("solid.box", json!({"length": 60, "width": 40, "height": 20, "body_name": "PB"})).unwrap();
    };
    type Make = Box<dyn Fn(&mut crate::scenario::Harness) -> u64>;
    let run = |command: &'static str, params: Value| -> Make {
        Box::new(move |h| h.app.run(command, params.clone()).unwrap()["feature"].as_u64().unwrap())
    };
    fn two_sheets(h: &mut crate::scenario::Harness) {
        patch(h, "S", json!("XY"), [0, 0], [40, 40], "Srf");
        patch(h, "U", json!("XY"), [50, 0], [90, 40], "Srf3");
    }
    fn blend(h: &mut crate::scenario::Harness, key: &str, points: Value) -> u64 {
        two_sheets(h);
        let mut p = json!({"from": {"body": "Srf", "edges": [[40, 20, 0]]}, "to": {"body": "Srf3", "edges": [[50, 20, 0]]}});
        p[key] = points;
        h.app.run("surface.blend", p).unwrap()["feature"].as_u64().unwrap()
    }
    fn rib(h: &mut crate::scenario::Harness, command: &'static str) -> u64 {
        h.app.run("sketch.create", json!({"plane": {"origin": [0, 20, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "R"})).unwrap();
        h.app.run("sketch.line", json!({"points": [[0, 30], [60, 30]], "ids": ["a"]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run(command, json!({"sketch": "R", "curves": ["a"], "thickness": 3, "draft": "2 deg", "pull": [0, 0, 1]})).unwrap()["feature"]
            .as_u64()
            .unwrap()
    }
    let cases: Vec<(&str, Make)> = vec![
        (
            "surface.extrude to a point in the air",
            Box::new(|h| {
                sketch(h, "S", json!("XY"), [0, 0], [40, 40]);
                h.app.run("surface.extrude", json!({"sketch": "S", "profiles": [0], "to": [20, 15, 30]})).unwrap()["feature"].as_u64().unwrap()
            }),
        ),
        (
            "surface.extrude to a face",
            Box::new(move |h| {
                block(h);
                sketch(h, "S", json!("XY"), [5, 5], [15, 15]);
                h.app.run("surface.extrude", json!({"sketch": "S", "profiles": [0], "to": [30, 20, 20]})).unwrap()["feature"].as_u64().unwrap()
            }),
        ),
        (
            "solid.rib",
            Box::new(move |h| {
                block(h);
                rib(h, "solid.rib")
            }),
        ),
        (
            "solid.web",
            Box::new(move |h| {
                block(h);
                rib(h, "solid.web")
            }),
        ),
        (
            "construct.plane.tangent",
            Box::new(move |h| {
                h.app.run("solid.cylinder", json!({"base": [10, 10, 0], "diameter": 20, "height": 20, "body_name": "Cyl"})).unwrap();
                run("construct.plane.tangent", json!({"face": {"face": [20, 10, 10]}, "at": [20, 10, 10]}))(h)
            }),
        ),
        (
            "construct.plane.midplane",
            Box::new(move |h| {
                block(h);
                run("construct.plane.midplane", json!({"a": {"face": [0, 20, 10]}, "b": {"face": [60, 20, 10]}}))(h)
            }),
        ),
        (
            "construct.plane.along_path",
            Box::new(move |h| {
                block(h);
                run("construct.plane.along_path", json!({"path": {"edge": [30, 40, 20]}, "t": 0.25}))(h)
            }),
        ),
        (
            "construct.point.along_path",
            Box::new(move |h| {
                block(h);
                run("construct.point.along_path", json!({"path": {"edge": [30, 40, 20]}, "t": 0.25}))(h)
            }),
        ),
        ("surface.blend seam", Box::new(|h| blend(h, "seam", json!([[40, 10, 0], [50, 10, 0]])))),
        ("surface.blend align", Box::new(|h| blend(h, "align", json!([[45, 20, 0], [45, 20, 0]])))),
        (
            "surface.patch point",
            Box::new(move |h| {
                block(h);
                run("surface.patch", json!({"edges": [[30, 0, 20], [60, 20, 20], [30, 40, 20], [0, 20, 20]], "body": "PB", "points": [[30, 20, 25]]}))(
                    h,
                )
            }),
        ),
        (
            "surface.extend up_to",
            Box::new(|h| {
                patch(h, "S", json!("XY"), [10, 0], [40, 40], "Srf");
                patch(h, "W", json!("YZ"), [-50, -50], [50, 50], "Wall");
                h.app
                    .run("surface.extend", json!({"body": "Srf", "edges": [[10, 20, 0]], "up_to": {"body": "Wall", "point": [2, 20, 0]}}))
                    .unwrap()["feature"]
                    .as_u64()
                    .unwrap()
            }),
        ),
        (
            "surface.untrim",
            Box::new(|h| {
                h.app.run("sketch.create", json!({"plane": "XY", "name": "S"})).unwrap();
                h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 40]})).unwrap();
                h.app.run("sketch.circle.center", json!({"center": [20, 20], "diameter": 10})).unwrap();
                h.app.run("sketch.finish", json!({})).unwrap();
                h.app.run("surface.patch", json!({"sketch": "S", "profiles": [0], "body_name": "Srf"})).unwrap();
                h.app.run("surface.untrim", json!({"face": {"body": "Srf", "point": [5, 5, 0]}})).unwrap()["feature"].as_u64().unwrap()
            }),
        ),
        (
            "surface.chamfer",
            Box::new(|h| {
                patch(h, "S", json!("XY"), [0, 0], [40, 40], "Srf");
                patch(h, "T", json!("XZ"), [0, 0], [40, 30], "Srf2");
                h.app
                    .run(
                        "surface.chamfer",
                        json!({"a": {"body": "Srf", "point": [20, 20, 0]}, "b": {"body": "Srf2", "point": [20, 0, -15]}, "distance": 4}),
                    )
                    .unwrap()["feature"]
                    .as_u64()
                    .unwrap()
            }),
        ),
        (
            "surface.offset",
            Box::new(move |h| {
                block(h);
                h.app.run("surface.offset", json!({"faces": [[30, 20, 20]], "body": "PB", "distance": 3, "name": "Off"})).unwrap()["feature"]
                    .as_u64()
                    .unwrap()
            }),
        ),
        (
            "surface.unstitch",
            Box::new(move |h| {
                block(h);
                h.app.run("surface.unstitch", json!({"body": "PB", "faces": [[30, 20, 20]]})).unwrap()["feature"].as_u64().unwrap()
            }),
        ),
        (
            "surface.reverse_normal",
            Box::new(|h| {
                patch(h, "S", json!("XY"), [0, 0], [40, 40], "Srf");
                h.app.run("surface.reverse_normal", json!({"body": "Srf", "faces": [[20, 20, 0]]})).unwrap()["feature"].as_u64().unwrap()
            }),
        ),
        (
            "surface.extend",
            Box::new(|h| {
                patch(h, "S", json!("XY"), [0, 0], [40, 40], "Srf");
                h.app.run("surface.extend", json!({"body": "Srf", "edges": [[40, 20, 0]], "distance": 5})).unwrap()["feature"].as_u64().unwrap()
            }),
        ),
        (
            "surface.patch",
            Box::new(move |h| {
                block(h);
                run("surface.patch", json!({"edges": [[30, 0, 20], [60, 20, 20], [30, 40, 20], [0, 20, 20]], "body": "PB"}))(h)
            }),
        ),
        (
            "surface.blend",
            Box::new(|h| {
                patch(h, "S", json!("XY"), [0, 0], [40, 40], "Srf");
                patch(h, "U", json!("XY"), [50, 0], [90, 40], "Srf3");
                h.app
                    .run("surface.blend", json!({"from": {"body": "Srf", "edges": [[40, 20, 0]]}, "to": {"body": "Srf3", "edges": [[50, 20, 0]]}}))
                    .unwrap()["feature"]
                    .as_u64()
                    .unwrap()
            }),
        ),
        (
            "surface.loft",
            Box::new(move |h| {
                block(h);
                let side = |z: i32| json!({"body": "PB", "edges": [[30, 0, z]]});
                run("surface.loft", json!({"sections": [side(20), side(0)]}))(h)
            }),
        ),
        (
            "surface.boundary",
            Box::new(move |h| {
                block(h);
                let side = |z: i32| json!({"body": "PB", "edges": [[30, 0, z]]});
                run("surface.boundary", json!({"u": [side(20), side(0)]}))(h)
            }),
        ),
        (
            "surface.fillet",
            Box::new(|h| {
                patch(h, "S", json!("XY"), [0, 0], [40, 40], "Srf");
                patch(h, "T", json!("XZ"), [0, 0], [40, 30], "Srf2");
                h.app
                    .run(
                        "surface.fillet",
                        json!({"a": {"body": "Srf", "point": [20, 20, 0]}, "b": {"body": "Srf2", "point": [20, 0, -15]}, "radius": 4}),
                    )
                    .unwrap()["feature"]
                    .as_u64()
                    .unwrap()
            }),
        ),
        (
            "surface.ruled face",
            Box::new(move |h| {
                block(h);
                let rim = json!([[30, 0, 20], [60, 20, 20], [30, 40, 20], [0, 20, 20]]);
                run("surface.ruled", json!({"body": "PB", "edges": rim, "distance": 2, "mode": "tangent", "face": [30, 20, 20]}))(h)
            }),
        ),
        (
            "surface.ruled direction",
            Box::new(move |h| {
                block(h);
                run("surface.ruled", json!({"body": "PB", "edges": [[30, 0, 20]], "distance": 2, "mode": "direction", "direction": [0, -1, 1]}))(h)
            }),
        ),
        (
            "surface.match",
            Box::new(move |h| {
                two_sheets(h);
                run("surface.match", json!({"body": "Srf3", "faces": [[70, 20, 0]], "target": "Srf", "edges": [[40, 20, 0]], "order": "g1"}))(h)
            }),
        ),
        (
            "surface.fair",
            Box::new(move |h| {
                h.app.run("solid.box", json!({"length": 28, "width": 28, "height": 20, "corner": [-14, -14, 0], "body_name": "Saddle"})).unwrap();
                h.app
                    .run(
                        "solid.cylinder",
                        json!({"radius": 40, "height": 120, "base": [0, -60, 50], "axis": "Y", "operation": "cut", "targets": ["Saddle"]}),
                    )
                    .unwrap();
                // Where the cylinder's underside is at x.
                let z = |x: f64| 50.0 - (1600.0 - x * x).sqrt();
                let rim = json!([[14, 0, z(14.0)], [0, 14, z(0.0)], [-14, 0, z(-14.0)], [0, -14, z(0.0)]]);
                h.app.run("surface.patch", json!({"edges": rim, "body": "Saddle", "body_name": "Shell"})).unwrap();
                run("surface.fair", json!({"body": "Shell", "faces": [[14, 0, z(14.0)]], "tolerance": 1.0, "iterations": 3}))(h)
            }),
        ),
        (
            "surface.morph",
            Box::new(move |h| {
                patch(h, "S", json!("XY"), [0, 0], [10, 10], "Base");
                h.app.run("construct.plane.offset", json!({"base": "XY", "offset": 2, "name": "Low"})).unwrap();
                h.app.run("construct.plane.offset", json!({"base": "XY", "offset": 5, "name": "High"})).unwrap();
                patch(h, "T", json!("Low"), [2, 2], [8, 8], "Target");
                patch(h, "C", json!("High"), [0, 0], [10, 10], "Control");
                run(
                    "surface.morph",
                    json!({"body": "Target", "faces": [[5, 5, 2]], "base": "Base", "base_face": [5, 5, 0], "control": "Control",
                        "control_face": [5, 5, 5], "projection": "direction", "direction": [0.25, 0, 1]}),
                )(h)
            }),
        ),
        (
            "surface.sweep edges",
            Box::new(move |h| {
                block(h);
                line(h, "Prof", "YZ", [[0, 0], [0, 2]]);
                run("surface.sweep", json!({"sketch": "Prof", "curves": ["a"], "path_body": "PB", "path_edges": [[30, 0, 20]], "body_name": "Swept"}))(
                    h,
                )
            }),
        ),
        (
            "surface.sweep direction",
            Box::new(move |h| {
                line(h, "Prof", "XY", [[0, 0], [2, 0]]);
                line(h, "Path", "XZ", [[0, 0], [0, 30]]);
                let params =
                    json!({"sketch": "Prof", "curves": ["a"], "path_sketch": "Path", "path": ["a"], "orientation": [0, 1, 1], "body_name": "Swept"});
                run("surface.sweep", params)(h)
            }),
        ),
        (
            "solid.pipe",
            Box::new(move |h| {
                block(h);
                run(
                    "solid.pipe",
                    json!({"path_body": "PB", "path_edges": [[30, 0, 20], [60, 20, 20]], "diameter": 2, "operation": "new", "body_name": "Tube"}),
                )(h)
            }),
        ),
    ];
    let mut failed = Vec::new();
    for (command, make) in &cases {
        for (placing, matrix) in [
            ("moved", json!({"translate": [40, 15, 5]})),
            ("turned", json!({"matrix": [[0, -1, 0, 10], [0.8660254037844386, 0, -0.5, 20], [0.5, 0, 0.8660254037844386, 3]]})),
        ] {
            let mut h = crate::scenario::Harness::new();
            h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
            let id = make(&mut h);
            h.app.run("component.activate", json!({"component": "root"})).unwrap();
            let mut mv = matrix.clone();
            mv["occurrence"] = json!(occ(&h.app, "Part"));
            h.app.run("occurrence.move", mv).unwrap();
            let shown = |app: &SolveApp| {
                let state = app.session.world_state().unwrap();
                let volumes: Vec<_> = state
                    .bodies
                    .iter()
                    .map(|b| format!("{}: {:.3}", b.name, solidcraft_engine::doc::kernel::measure(&b.body).map_or(f64::NAN, |m| m.volume)))
                    .collect();
                // Numbers to a millionth (a turned component's points come back with float dust),
                // and a length typed bare or in mm alike (the form writes `2 mm` for a saved `2`).
                fn rounded(v: &mut Value) {
                    match v {
                        Value::String(text) => *v = json!(text.trim_end_matches(" mm")),
                        Value::Number(n) => *v = json!((n.as_f64().unwrap_or(0.0) * 1e6).round() / 1e6),
                        Value::Array(items) => items.iter_mut().for_each(rounded),
                        Value::Object(fields) => fields.values_mut().for_each(rounded),
                        _ => {}
                    }
                }
                let mut kind = serde_json::to_value(&app.session.doc.feature(id).unwrap().kind).unwrap();
                rounded(&mut kind);
                (kind, volumes)
            };
            let before = shown(&h.app);
            h.app.edit_feature(id);
            let d = h.app.dialog.take().unwrap_or_else(|| panic!("{command}: no dialog"));
            match crate::dialogs::run_dialog(&mut h.app, &d) {
                Err(e) => failed.push(format!("{command} {placing}: {e}")),
                Ok(_) => {
                    let after = shown(&h.app);
                    if after != before {
                        failed.push(format!("{command} {placing}: {before:?} became {after:?}"));
                    }
                }
            }
        }
    }
    assert!(failed.is_empty(), "after an unchanged OK:\n{}", failed.join("\n"));
}

/// Edit Feature of a Surface Extrude to a point in a moved part doesn't take the face of another
/// part that lies where the point would be without the move.
#[test]
fn edit_surface_extrude_in_a_moved_part_leaves_another_parts_face_alone() {
    let mut h = crate::scenario::Harness::new();
    // Its top holds [20, 15, 30], the point as the moved part saves it.
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 5, "corner": [0, 0, 25], "body_name": "Other"})).unwrap();
    h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence": "Part:1", "translate": [100, 15, 5]})).unwrap();
    h.app.run("component.activate", json!({"component": "Part"})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "S"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 40]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let made = h.app.run("surface.extrude", json!({"sketch": "S", "profiles": [0], "to": [120, 30, 35]})).unwrap();
    let id = made["feature"].as_u64().unwrap();
    let to = |app: &SolveApp| match &app.session.doc.feature(id).unwrap().kind {
        solidcraft_engine::doc::FeatureKind::SurfaceExtrude { extent, .. } => extent.to.unwrap().0,
        other => panic!("{other:?}"),
    };
    let saved = Vec3::new(20.0, 15.0, 30.0);
    assert!((to(&h.app) - saved).len() < 1e-9, "{:?}", to(&h.app));
    h.app.edit_feature(id);
    let d = h.app.dialog.take().unwrap();
    crate::dialogs::run_dialog(&mut h.app, &d).unwrap();
    assert!((to(&h.app) - saved).len() < 1e-6, "after an unchanged OK: {:?}", to(&h.app));
}

/// Edit Feature of a surface change made with the root active on a sheet of a moved part: OK on an
/// unchanged form keeps the saved points, which the command takes where the sheet is shown; the
/// places of a Thicken's varying thickness among them.
#[test]
fn edit_surface_change_made_from_the_root_on_a_moved_part_keeps_its_points() {
    let cases = [
        ("surface.extend", json!({"body": "Sheet", "edges": [[120, 5, 0]], "distance": 5})),
        ("surface.untrim", json!({"face": {"body": "Sheet", "point": [102, 2, 0]}, "holes": [[112, 5, 0]], "in_place": true})),
        ("surface.untrim", json!({"face": {"body": "Sheet", "point": [102, 2, 0]}, "holes": [[112, 5, 0]]})),
        ("surface.offset", json!({"body": "Sheet", "faces": [[102, 2, 0]], "distance": 3})),
        ("surface.ruled", json!({"body": "Sheet", "edges": [[110, 0, 0]], "distance": 3, "mode": "normal"})),
        ("surface.match", json!({"body": "Next", "faces": [[140, 5, 0]], "target": "Sheet", "edges": [[120, 5, 0]], "order": "g1"})),
        (
            "surface.fillet",
            json!({"a": {"body": "Sheet", "point": [118, 5, 0]}, "b": {"body": "Post", "point": [113, 5, 5]}, "radius": 1, "trim": "none"}),
        ),
        (
            "surface.chamfer",
            json!({"a": {"body": "Post", "point": [113, 5, 5]}, "b": {"body": "Sheet", "point": [118, 5, 0]}, "distance": 1, "trim": "first"}),
        ),
        // Its window shows the size at the first place alone.
        ("surface.thicken", json!({"bodies": ["Next"], "thickness": {"sizes": [{"at": [130, 0, 0], "size": 1}, {"at": [150, 0, 0], "size": 3}]}})),
    ];
    for (command, params) in cases {
        let mut h = crate::scenario::Harness::new();
        h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
        for (name, x) in [("Sheet", 0), ("Next", 30)] {
            h.app.run("sketch.create", json!({"plane": "XY", "name": name})).unwrap();
            h.app.run("sketch.rectangle.two_point", json!({"p0": [x, 0], "p1": [x + 20, 10]})).unwrap();
            if name == "Sheet" {
                h.app.run("sketch.circle.center", json!({"center": [10, 5], "diameter": 4})).unwrap();
            }
            h.app.run("sketch.finish", json!({})).unwrap();
            h.app.run("surface.patch", json!({"sketch": name, "profiles": [0], "body_name": name})).unwrap();
        }
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        h.app.run("occurrence.move", json!({"occurrence": occ(&h.app, "Part"), "space": "world", "translate": [100, 0, 0]})).unwrap();
        // A post of the root standing on the sheet, past its hole.
        h.app.run("sketch.create", json!({"plane": {"origin": [113, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "Post"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0": [0, -5], "p1": [10, 10]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("surface.patch", json!({"sketch": "Post", "body_name": "Post"})).unwrap();
        let id = h.app.run(command, params).unwrap()["feature"].as_u64().unwrap();
        let saved = |app: &SolveApp| serde_json::to_value(&app.session.doc.feature(id).unwrap().kind).unwrap();
        let before = saved(&h.app);
        h.app.edit_feature(id);
        let d = h.app.dialog.take().unwrap_or_else(|| panic!("{command}: no dialog"));
        crate::dialogs::run_dialog(&mut h.app, &d).unwrap_or_else(|e| panic!("{command}: {e}"));
        assert_eq!(saved(&h.app), before, "{command}");
    }
}

/// Edit Feature of a Surface Fillet made with the root active on a wall in a moved part (8 along
/// y) and saved by 0.70.0, whose points are in the root's frame (#37978): the form opens with both
/// surfaces, and OK on it unchanged puts the round where they meet, with the points now kept on
/// their bodies. The floor is 40 by 33 and the wall 40 by 20, 15 from the floor's edge: the round
/// alone is `40 pi`, y 15 to 17, and both trimmed are `520 + 720 + 40 pi`.
#[test]
fn edit_surface_fillet_saved_by_0_70_0_on_a_moved_part_opens_and_rounds_the_corner() {
    let round = 40.0 * std::f64::consts::PI;
    for (file, body, area, low, high) in [
        ("surface-fillet-both-moved-part-0.70.0.sc", "Wall", 1240.0 + round, 15.0, 30.0),
        ("surface-fillet-round-alone-moved-part-0.70.0.sc", "Round", round, 15.0, 17.0),
    ] {
        let mut h = crate::scenario::Harness::new();
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../engine/src/tests/fixtures").join(file);
        h.app.run("doc.open", json!({ "path": path })).unwrap();
        h.app.session.settle_recheck(true);
        // The round alone came out differently and is kept as saved: Undo shows the rebuilt one.
        if h.app.session.doc.features.iter().any(|f| f.name.ends_with("Saved Model")) {
            h.app.run("edit.undo", json!({})).unwrap();
        }
        let id = h.app.session.doc.features.iter().find(|f| matches!(f.kind, solidcraft_engine::doc::FeatureKind::SurfaceFillet { .. })).unwrap().id;
        h.app.edit_feature(id);
        let d = h.app.dialog.take().unwrap_or_else(|| panic!("{file}: no dialog"));
        crate::dialogs::run_dialog(&mut h.app, &d).unwrap_or_else(|e| panic!("{file}: {e}"));
        let state = h.app.session.world_state().unwrap();
        let shown = state.bodies.iter().find(|b| b.name == body).unwrap_or_else(|| panic!("{file}: no {body}"));
        let m = solidcraft_engine::kernel::measure(&shown.body).unwrap();
        let got = m.area;
        assert!((got - area).abs() < 1e-3, "{file}: area {got}, not {area}");
        let (min, max) = (m.bbox.min, m.bbox.max);
        assert!((min.y - low).abs() < 1e-3 && (max.y - high).abs() < 1e-3, "{file}: y {} to {}", min.y, max.y);
        let solidcraft_engine::doc::FeatureKind::SurfaceFillet { picks_on_bodies, .. } = &h.app.session.doc.feature(id).unwrap().kind else {
            panic!()
        };
        assert!(*picks_on_bodies, "{file}: the points are kept on their bodies");
    }
}

/// Edit Feature of a two-distance Surface Chamfer saved by 0.70.0 in a part tilted 90 degrees, 3 mm
/// along the wall and 1.5 along the floor (#38421): OK on the unchanged form leaves them there, the
/// floor 40 by 13.5 with a bevel 40 long, 3 down.
#[test]
fn edit_surface_chamfer_saved_by_0_70_0_in_a_tilted_part_keeps_its_sides() {
    use solidcraft_engine::doc::FeatureKind;
    let mut h = crate::scenario::Harness::new();
    let file = "../engine/src/tests/fixtures/surface-chamfer-tilted-part-0.70.0.sc";
    h.app.run("doc.open", json!({ "path": std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(file) })).unwrap();
    h.app.session.settle_recheck(true);
    let id = h.app.session.doc.features.iter().find(|f| matches!(f.kind, FeatureKind::SurfaceChamfer { .. })).unwrap().id;
    h.app.edit_feature(id);
    let d = h.app.dialog.take().expect("no dialog");
    crate::dialogs::run_dialog(&mut h.app, &d).unwrap();
    let FeatureKind::SurfaceChamfer { picks_on_bodies, up, .. } = &h.app.session.doc.feature(id).unwrap().kind else { panic!() };
    assert!(*picks_on_bodies && up.is_none(), "edited, its rule kept: {up:?}");
    let state = h.app.session.world_state().unwrap();
    let floor = state.bodies.iter().find(|b| b.name == "Floor").unwrap();
    let m = solidcraft_engine::kernel::measure(&floor.body).unwrap();
    assert!((m.area - (540.0 + 40.0 * 11.25_f64.sqrt())).abs() < 1e-3 && (m.bbox.min.z + 3.0).abs() < 1e-3, "{} {:?}", m.area, m.bbox);
}

/// Edit Feature of a pattern or a mirror of bodies made before its part was placed: OK on an
/// unchanged form pinned the feature to the first placement the shown body name resolves to, so
/// the part's other placements lost their copies.
#[test]
fn edit_pattern_and_mirror_of_bodies_keep_copying_every_placement() {
    for twice in [true, false] {
        let mut h = crate::scenario::Harness::new();
        h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
        for (corner, name) in [([0, 0, 0], "PB"), ([100, 0, 0], "B2")] {
            h.app
                .run("solid.box", json!({"corner": corner, "length": 20, "width": 20, "height": 20, "body_name": name, "operation": "new"}))
                .unwrap();
        }
        let line = json!({"bodies": ["B2"], "dir1": [0, 1, 0], "count1": 3, "spacing1": 30});
        let pattern = h.app.run("solid.pattern.rectangular", line.clone()).unwrap()["feature"].as_u64().unwrap();
        let mirror = h.app.run("solid.mirror", json!({"bodies": ["PB"], "plane": {"origin": [70, 0, 0], "normal": [1, 0, 0]}})).unwrap()["feature"]
            .as_u64()
            .unwrap();
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        h.app.run("occurrence.move", json!({"occurrence": occ(&h.app, "Part"), "translate": [40, 15, 5]})).unwrap();
        if twice {
            h.app.run("component.mirror", json!({"components": ["Part"], "plane": "YZ", "symmetry": "X"})).unwrap();
        }
        h.app.run("component.activate", json!({"component": "Part"})).unwrap();
        let shown = |app: &SolveApp, id: u64| {
            let state = app.session.world_state().unwrap();
            let mut bodies: Vec<String> = state.bodies.iter().map(|b| format!("{}: {:?}", b.name, b.mesh().bounds())).collect();
            bodies.sort();
            (serde_json::to_value(&app.session.doc.feature(id).unwrap().kind).unwrap(), bodies)
        };
        for (what, id) in [("pattern", pattern), ("mirror", mirror)] {
            let before = shown(&h.app, id);
            h.app.edit_feature(id);
            let d = h.app.dialog.take().unwrap_or_else(|| panic!("{what}: no dialog"));
            crate::dialogs::run_dialog(&mut h.app, &d).unwrap_or_else(|e| panic!("{what}: {e}"));
            assert_eq!(shown(&h.app, id), before, "{what}, placed twice: {twice}: after an unchanged OK");
        }
        // A new count with the same bodies still copies at every placement.
        let copies = |app: &SolveApp| app.session.world_state().unwrap().bodies.iter().filter(|b| b.name.starts_with("B2")).count();
        let before = copies(&h.app);
        let mut longer = line.clone();
        longer["count1"] = json!(4);
        h.app.run("timeline.redefine", json!({"feature": pattern, "command": "solid.pattern.rectangular", "params": longer})).unwrap();
        assert_eq!(copies(&h.app), before + if twice { 2 } else { 1 }, "placed twice: {twice}: one more copy at each placement");
        // A copy skipped by that edit is left out at every placement, and stays out after another OK.
        let places = |app: &SolveApp| {
            let state = app.session.world_state().unwrap();
            let mut places: Vec<String> = state.bodies.iter().map(|b| format!("{:?}", b.mesh().bounds())).collect();
            places.sort();
            places
        };
        h.app.run("timeline.redefine", json!({"feature": pattern, "command": "solid.pattern.rectangular", "params": line})).unwrap();
        let mut kept = places(&h.app);
        // The copies one step along, 30 mm past the bodies at y 15.
        kept.retain(|at| !at.starts_with("Aabb3 { min: Vec3 { x: 140.0, y: 45.0,") && !at.starts_with("Aabb3 { min: Vec3 { x: -80.0, y: 45.0,"));
        assert_eq!(places(&h.app).len() - kept.len(), if twice { 2 } else { 1 }, "placed twice: {twice}: the copies to skip");
        let mut skipping = line.clone();
        skipping["skip_members"] = json!([[2, 0, 0]]);
        h.app.run("timeline.redefine", json!({"feature": pattern, "command": "solid.pattern.rectangular", "params": skipping})).unwrap();
        assert_eq!(places(&h.app), kept, "placed twice: {twice}: the skipped copy is gone at each placement");
        let before = shown(&h.app, pattern);
        h.app.edit_feature(pattern);
        let d = h.app.dialog.take().unwrap_or_else(|| panic!("no dialog after a skip"));
        crate::dialogs::run_dialog(&mut h.app, &d).unwrap();
        assert_eq!(shown(&h.app, pattern), before, "placed twice: {twice}: an unchanged OK after a skip");
        if twice {
            // The body picked at the other placement is a choice of that placement, and is kept.
            let mut other = line.clone();
            other["bodies"] = json!(["B2 (Part:2)"]);
            h.app.run("timeline.redefine", json!({"feature": pattern, "command": "solid.pattern.rectangular", "params": other})).unwrap();
            let kind = shown(&h.app, pattern).0.to_string();
            assert!(kind.contains("\"placements\":[["), "{kind}");
        }
    }
}

/// The Motion Trace dialog's preview, a frame of its rows at a time.
mod motion_trace_preview {
    use super::*;
    use crate::dialogs::tool_body::{Picks, ToolBody};
    use crate::tool_form::Field;
    use std::time::{Duration, Instant};

    /// Notes whether the rows asked for another frame.
    #[derive(Default)]
    struct Host(std::cell::Cell<bool>);

    impl ToolBody for Host {
        fn picks(&mut self, _: Picks<'_>) {}
        fn fields(&mut self, _: Vec<Field<'_>>) {}
        fn request_frame_after(&self, _: Duration) {
            self.0.set(true);
        }
    }

    /// The dialog on the four-bar's crank.
    struct Opened {
        app: Box<SolveApp>,
        f: Box<TraceForm>,
        inputs: Vec<SelInput>,
        host: Host,
    }

    impl Opened {
        fn new() -> Opened {
            let mut app = Box::new(four_bar());
            app.start("motion.trace");
            let mut d = app.dialog.take().unwrap();
            d.pick(&app.session, face_sel(&app.session, Vec3::new(1.0, 21.0, -3.0)).unwrap());
            let Kind::Assembly(Asm::Trace(f)) = d.kind else { panic!("no Motion Trace") };
            let mut o = Opened { app, f, inputs: d.inputs, host: Host::default() };
            o.frame();
            o.assert_shows_its_trace();
            o
        }

        fn frame(&mut self) {
            self.host.0.set(false);
            trace::rows(&mut self.app, &mut self.host, &mut self.f, &self.inputs);
        }

        fn to(&mut self, value: &str) {
            self.f.to = value.into();
            self.frame();
        }

        /// Trace off the window thread, each trace held until the sender goes.
        fn hold(&mut self) -> std::sync::mpsc::Sender<()> {
            let (release, gate) = std::sync::mpsc::channel();
            self.app.apply_off_thread = Some(Duration::ZERO);
            self.app.apply_gate = Some(std::sync::Arc::new(std::sync::Mutex::new(gate)));
            release
        }

        /// Frames until none asks for another. The one a trace comes in asks: the viewport draws
        /// it in the next.
        fn settle(&mut self) {
            let until = Instant::now() + Duration::from_secs(60);
            while self.host.0.get() {
                assert!(Instant::now() < until, "the trace never came in");
                std::thread::yield_now();
                let shown = self.f.shown.clone();
                self.frame();
                assert!(self.f.shown == shown || self.host.0.get());
            }
        }

        fn stop(&self) -> solidcraft_engine::kernel::Stop {
            self.f.tracing.as_ref().unwrap().stop.clone()
        }

        fn params(&self) -> Value {
            trace::preview_params(trace::params(&self.app.session, &self.f, &self.inputs).unwrap())
        }

        fn assert_shows_its_trace(&self) {
            let direct = self.app.session.scratch().execute("motion.trace", &self.params()).unwrap();
            assert_eq!(self.f.shown.as_ref().map(|(_, r)| r), Some(&Ok(direct)));
        }

        fn edit_the_design(&mut self) {
            self.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [100, 0, 0]})).unwrap();
            self.frame();
        }
    }

    #[test]
    fn selecting_and_hiding_trace_nothing_again() {
        let mut o = Opened::new();
        let (shown, runs, revision) = (o.f.shown.clone(), trace::STARTED.get(), o.app.session.revision);
        let (face, rocker) = (face_sel(&o.app.session, Vec3::new(46.0, 1.0, -3.0)).unwrap(), occ(&o.app, "Rocker"));
        o.app.run("select.set", json!({ "items": [face] })).unwrap();
        o.frame();
        o.app.run("browser.visibility", json!({"visible": false, "paths": [[rocker]]})).unwrap();
        o.frame();
        assert!(o.app.session.revision >= revision + 2);
        assert_eq!((trace::STARTED.get(), &o.f.shown), (runs, &shown));
        o.edit_the_design();
        assert_eq!(trace::STARTED.get(), runs + 1, "an edit traces again");
    }

    /// Typing while a trace is under way: no frame waits, the curve before stays, and only the
    /// last range is traced next, here the first one again, whose trace the second one stopped.
    #[test]
    fn only_the_last_range_typed_is_traced_next() {
        let mut o = Opened::new();
        let (before, runs) = (o.f.shown.clone(), trace::STARTED.get());
        let release = o.hold();
        for to in ["9 deg", "90 deg", "9 deg"] {
            o.to(to);
            assert!(o.f.shown == before && o.host.0.get(), "{to}");
        }
        let stop = o.stop();
        assert!(stop.is_stopped() && trace::STARTED.get() == runs + 1);
        drop(release);
        o.settle();
        assert_eq!(trace::STARTED.get(), runs + 2);
        o.assert_shows_its_trace();
        assert!(o.app.session.scratch_until(stop).execute("motion.trace", &o.params()).is_err(), "a stopped trace ends early");
    }

    /// A trace of a design changed since is dropped, with the curve shown; closing the dialog
    /// stops the one under way.
    #[test]
    fn a_trace_of_another_design_is_dropped() {
        let mut o = Opened::new();
        let release = o.hold();
        o.to("90 deg");
        let stop = o.stop();
        o.edit_the_design();
        assert!(stop.is_stopped() && o.f.shown.is_none());
        drop(release);
        o.settle();
        o.assert_shows_its_trace();
        let _release = o.hold();
        o.to("45 deg");
        let stop = o.stop();
        drop(o.f);
        assert!(stop.is_stopped());
    }

    /// With no joint left to drive, the one under way stops and no curve is shown.
    #[test]
    fn the_last_joint_deleted_stops_the_trace() {
        let mut o = Opened::new();
        let release = o.hold();
        o.to("90 deg");
        let stop = o.stop();
        let joints = std::mem::take(&mut std::sync::Arc::make_mut(&mut o.app.session.doc).assembly.joints);
        o.frame();
        assert!(stop.is_stopped() && o.f.shown.is_none());
        std::sync::Arc::make_mut(&mut o.app.session.doc).assembly.joints = joints;
        o.frame();
        drop(release);
        o.settle();
        o.assert_shows_its_trace();
    }

    /// Why a value has no trace is not shown for the value typed next, while that is traced.
    #[test]
    fn an_error_goes_once_the_value_is_corrected() {
        let mut o = Opened::new();
        let release = o.hold();
        o.f.samples = "many".into();
        o.frame();
        assert!(matches!(&o.f.shown, Some((_, Err(_)))), "{:?}", o.f.shown);
        o.f.samples = "20".into();
        o.frame();
        assert!(o.f.shown.is_none() && o.host.0.get(), "{:?}", o.f.shown);
        drop(release);
        o.settle();
        o.assert_shows_its_trace();
    }

    #[test]
    fn a_trace_that_panics_is_an_error() {
        let mut o = Opened::new();
        let _release = o.hold();
        let gate = o.app.apply_gate.clone().unwrap();
        let _ = std::thread::spawn(move || {
            let _held = gate.lock();
            panic!("leaves the gate poisoned, and the trace panics on it");
        })
        .join();
        o.to("90 deg");
        o.settle();
        assert!(matches!(&o.f.shown, Some((_, Err(_)))), "{:?}", o.f.shown);
    }
}

/// #39277: Interference with one body selected, which makes no pair, says that nothing was checked
/// and not "no interference", though the body overlaps another. With both selected it lists the
/// overlap, which can be accepted, and with two bodies apart it says there is none.
#[test]
fn interference_with_one_body_selected_says_nothing_was_checked() {
    let nothing = "Nothing was checked: this takes two solid bodies. Select another one, or none to check them all.";
    for (picked, shown) in [(&["Plate"][..], nothing), (&["Plate", "Clash"][..], "Accept"), (&["Plate", "Apart"][..], "no interference")] {
        let mut h = crate::scenario::Harness::new();
        for (name, x) in [("Plate", 0), ("Clash", 5), ("Apart", 40)] {
            h.app
                .run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "operation": "new", "body_name": name}))
                .unwrap();
        }
        h.app.session.selection = picked.iter().map(|body| Sel::Body { name: body.to_string() }).collect();
        h.app.start("inspect.interference");
        h.settle();
        h.step(&json!({"widget": "Compute"})).unwrap();
        h.settle();
        for text in [nothing, "Accept", "no interference"] {
            assert_eq!(h.widget(text).is_some(), text == shown, "{picked:?}: {text}");
        }
    }
}

/// #39277 review: with a box and a mesh body, selected or not, no pair is left to check either. The
/// window says so and still lists the mesh as a body it could not check.
#[test]
fn interference_lists_a_mesh_it_could_not_check_when_nothing_was_checked() {
    use solidcraft_engine::doc::{Document, FeatureKind, MeshData};
    let cube = solidcraft_engine::kernel::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let mesh = cube.mesh(&solidcraft_engine::kernel::MeshTolerance::chord(0.01)).unwrap();
    let data = MeshData {
        name: "Scan".into(),
        positions: mesh.positions.iter().flat_map(|p| [p.x, p.y, p.z]).collect(),
        triangles: mesh.triangles.iter().flatten().copied().collect(),
        color: None,
        corner_normals: Default::default(),
        fan_diagonals: Default::default(),
    };
    for picked in [&["Plate", "Scan"][..], &[]] {
        let mut doc = Document::default();
        doc.add_feature(FeatureKind::MeshImport { file: "scan.stl".into(), meshes: vec![data.clone()] }, None).unwrap();
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.session = solidcraft_engine::Session::new(doc);
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "operation": "new", "body_name": "Plate"})).unwrap();
        h.app.session.selection = picked.iter().map(|body| Sel::Body { name: body.to_string() }).collect();
        h.app.start("inspect.interference");
        h.settle();
        h.step(&json!({"widget": "Compute"})).unwrap();
        h.settle();
        let nothing = "Nothing was checked: this takes two solid bodies. Select another one, or none to check them all.";
        assert!(h.widget(nothing).is_some() && h.widget("no interference").is_none(), "{picked:?}");
        let Some(Kind::Assembly(Asm::Interference { result: Some(r), .. })) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!() };
        assert_eq!((r["unchecked"][0]["a"].as_str(), r["unchecked"][0]["reason"].as_str()), (Some("Scan"), Some("mesh body: not checked")), "{r}");
        assert!(crate::scenario::rect_of("dialog:row:Scan").is_some(), "{picked:?}: the mesh is listed");
    }
}

/// #32248: an overlap Compute found is marked intended in the window, with why. The design saves
/// the pair, the check runs again and lists it under Intended instead of as a clash, and Unmark
/// takes it back.
#[test]
fn interference_window_marks_an_overlap_intended_and_unmarks_it() {
    let mut h = crate::scenario::Harness::new();
    for name in ["One", "Two"] {
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"operation":"new","body_name":name})).unwrap();
    }
    let shown = |app: &SolveApp| match app.dialog.as_ref().map(|d| &d.kind) {
        Some(Kind::Assembly(Asm::Interference { result: Some(r), check: None, .. })) => r.clone(),
        _ => Value::Null,
    };
    h.app.start("inspect.interference");
    h.settle();
    h.step(&json!({"widget": "Compute"})).unwrap();
    h.settle();
    assert_eq!(shown(&h.app)["overlaps"].as_array().map(Vec::len), Some(1), "{}", shown(&h.app));
    h.step(&json!({"click": {"handle": "dialog:Reason"}})).unwrap();
    h.frames(2);
    h.step(&json!({"text": "pressed together"})).unwrap();
    h.settle();
    h.step(&json!({"widget": "Accept"})).unwrap();
    h.settle();
    let saved = &h.app.session.doc.assembly.intended_contacts;
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].reason, "pressed together");
    let r = shown(&h.app);
    assert_eq!((r["overlaps"].as_array().map(Vec::len), r["intended"][0]["reason"].as_str()), (Some(0), Some("pressed together")), "{r}");

    h.step(&json!({"widget": "Unmark"})).unwrap();
    h.settle();
    assert!(h.app.session.doc.assembly.intended_contacts.is_empty());
    assert_eq!(shown(&h.app)["overlaps"].as_array().map(Vec::len), Some(1), "a clash again: {}", shown(&h.app));
}

/// #32248 review: Unmark removes a saved contact by its sides as saved, also an occurrence side
/// the check expanded into body pairs; a pair declared for the session only has no Unmark.
#[test]
fn interference_window_unmarks_a_saved_occurrence_pair_and_not_a_session_one() {
    let mut h = crate::scenario::Harness::new();
    for (name, corner) in [("Board", [0, 0, 0]), ("Wire", [5, 0, 0])] {
        h.app.run("component.create", json!({"name": name, "grounded": false})).unwrap();
        h.app.run("solid.box", json!({"corner": corner, "length": 10, "width": 10, "height": 10, "body_name": format!("{name}Body")})).unwrap();
        h.app.run("component.activate", json!({"component": 0})).unwrap();
    }
    h.app.run("assembly.intended_contact.add", json!({"a": "Wire:1", "b": "BoardBody", "reason": "soldered"})).unwrap();
    h.app.start("inspect.interference");
    h.settle();
    h.step(&json!({"widget": "Compute"})).unwrap();
    h.settle();
    // The window lists the body pair, and says Unmark removes the whole occurrence's contact.
    let scope = "Unmark removes the saved contact Wire:1 · BoardBody, with every pair of bodies under its occurrence";
    assert!(h.widget(scope).is_some(), "the contact Unmark removes is named");
    h.step(&json!({"widget": "Unmark"})).unwrap();
    h.settle();
    assert!(h.app.session.doc.assembly.intended_contacts.is_empty(), "the occurrence-side contact is removed");

    h.app.run("inspect.interference", json!({"exclude_pairs": [["WireBody", "BoardBody", "for now"]]})).unwrap();
    h.step(&json!({"widget": "Compute"})).unwrap();
    h.settle();
    assert!(h.widget("Unmark").is_none(), "nothing saved to unmark");
    assert!(says_why_it_is_meant(&h, "for now"), "the session's reason, under the list");
    assert!(h.widget("Accept").is_none(), "it is meant to meet already");
}

/// #32248 review: a pair both saved and declared for the session keeps its Unmark (the saved
/// contact is there to remove), and the window says the session declaration keeps it intended
/// after that. A body pair saved by name has no note about an occurrence.
#[test]
fn interference_window_unmarks_a_pair_saved_and_declared_for_the_session() {
    let mut h = crate::scenario::Harness::new();
    for (name, corner) in [("One", [0, 0, 0]), ("Two", [5, 0, 0])] {
        h.app.run("solid.box", json!({"corner": corner, "length": 10, "width": 10, "height": 10, "operation": "new", "body_name": name})).unwrap();
    }
    h.app.run("assembly.intended_contact.add", json!({"a": "One", "b": "Two", "reason": "pressed"})).unwrap();
    h.app.run("inspect.interference", json!({"exclude_pairs": [["One", "Two", "for now"]]})).unwrap();
    h.app.start("inspect.interference");
    h.settle();
    h.step(&json!({"widget": "Compute"})).unwrap();
    h.settle();
    let too = "Also declared intended for this session (inspect.interference exclude_pairs): after Unmark it stays intended until the session ends";
    assert!(h.widget(too).is_some(), "the session declaration is named");
    assert!(h.widget("Declared intended for this session only (inspect.interference exclude_pairs); not saved in the design").is_none());
    assert!(h.widget("Unmark").is_some(), "the saved contact can be unmarked");
    assert!(h.widget("Accepted: pressed").is_some() && says_why_it_is_meant(&h, "for now"), "both reasons");
    h.step(&json!({"widget": "Unmark"})).unwrap();
    h.settle();
    assert!(h.app.session.doc.assembly.intended_contacts.is_empty(), "the saved contact is removed");
}

/// #32248 review: after Undo takes back an Accept, the result the window showed is for a
/// design that is gone: it is dropped, with its Intended row and Unmark, and Compute runs again.
#[test]
fn interference_window_drops_its_result_after_undo() {
    let mut h = crate::scenario::Harness::new();
    for name in ["One", "Two"] {
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"operation":"new","body_name":name})).unwrap();
    }
    h.app.start("inspect.interference");
    h.settle();
    h.step(&json!({"widget": "Compute"})).unwrap();
    h.settle();
    h.step(&json!({"click": {"handle": "dialog:Reason"}})).unwrap();
    h.frames(2);
    h.step(&json!({"text": "pressed together"})).unwrap();
    h.settle();
    h.step(&json!({"widget": "Accept"})).unwrap();
    h.settle();
    assert!(h.widget("Unmark").is_some(), "marked: the pair can be unmarked");
    h.app.run("edit.undo", json!({})).unwrap();
    h.settle();
    assert!(h.app.session.doc.assembly.intended_contacts.is_empty(), "undo took the mark back");
    assert!(h.widget("Unmark").is_none(), "no Unmark for a contact the design no longer has");
    let result = match h.app.dialog.as_ref().map(|d| &d.kind) {
        Some(Kind::Assembly(Asm::Interference { result, .. })) => result.clone(),
        _ => None,
    };
    assert!(result.is_none(), "the stale result is dropped: {result:?}");
    assert!(h.widget("Compute").is_some(), "Compute runs the check again");
}

/// A move not yet captured leaves the saved design as it was but not where the parts are: the
/// clashes found before it are dropped, as after an edit.
#[test]
fn interference_window_drops_its_result_after_a_part_moves() {
    let mut h = crate::scenario::Harness::new();
    crate::test_support::grounded_boxes(&[("A", 0), ("B", 10)], |id, p| h.app.run(id, p).unwrap());
    h.app.start("inspect.interference");
    h.settle();
    h.step(&json!({"widget": "Compute"})).unwrap();
    h.settle();
    let found = |h: &crate::scenario::Harness| match h.app.dialog.as_ref().map(|d| &d.kind) {
        Some(Kind::Assembly(Asm::Interference { result, overlaps, .. })) => (result.is_some(), overlaps.len()),
        _ => panic!("the window stays open"),
    };
    assert_eq!(found(&h), (true, 1), "A and B overlap");
    h.app.run("occurrence.move", json!({"occurrence": "B:1", "translate": [100, 0, 0]})).unwrap();
    h.settle();
    assert_eq!(found(&h), (false, 0), "B is no longer where the check found it");
    // Found again with B beside A still moved apart, then put back.
    h.step(&json!({"widget": "Compute"})).unwrap();
    h.settle();
    assert_eq!(found(&h), (true, 0), "apart, nothing overlaps");
    h.app.run("component.revert_position", json!({})).unwrap();
    h.settle();
    assert_eq!(found(&h), (false, 0), "B is back where it overlaps A");
}

/// The Interference window over a plate with a cube sunk 5 mm into it (500 mm³) and a pin beside
/// the cube, also sunk in.
fn clashes_on_a_plate() -> crate::scenario::Harness {
    let mut h = crate::scenario::Harness::new();
    for (name, corner, size) in [("Plate", [0, 0, 0], [60, 40, 10]), ("Clash", [50, 30, 5], [10, 10, 10]), ("Pin", [10, 10, 5], [4, 4, 10])] {
        let [length, width, height] = size;
        let p = json!({"corner": corner, "length": length, "width": width, "height": height, "operation": "new", "body_name": name, "name": format!("{name}Box")});
        h.app.run("solid.box", p).unwrap();
    }
    h.app.start("inspect.interference");
    h.settle();
    compute_clashes(&mut h);
    h
}

fn compute_clashes(h: &mut crate::scenario::Harness) {
    h.step(&json!({"widget": "Compute"})).unwrap();
    h.settle();
}

/// The groups the Interference window lists, in order.
fn clash_groups() -> Vec<String> {
    let prefix = "dialog:table:interference_results:group:";
    let mut groups: Vec<_> = solidcraft_ui_registry::rects(prefix).into_iter().map(|(name, r)| (r.top(), name.replacen(prefix, "", 1))).collect();
    groups.sort_by(|a, b| a.0.total_cmp(&b.0));
    groups.dedup();
    groups.into_iter().map(|(_, name)| name).collect()
}

/// The pair the Interference window would decide on.
fn selected_clash(h: &crate::scenario::Harness) -> String {
    let Some(Kind::Assembly(Asm::Interference { result: Some(r), decide, .. })) = h.app.dialog.as_ref().map(|d| &d.kind) else {
        return String::new();
    };
    let pairs = crate::dialogs_clash::pairs(r, crate::dialogs_clash::kept(&h.app));
    decide.picked(&pairs).map(|i| pairs[i].label()).unwrap_or_default()
}

/// Whether the selected pair's controls give `reason` as the one it was declared with for the
/// session: beside the label, not only in the list.
fn says_why_it_is_meant(h: &crate::scenario::Harness, reason: &str) -> bool {
    h.widget("Why it is meant").is_some_and(|label| h.widgets(reason).iter().any(|value| (value[1] - label[1]).abs() < 4.0))
}

fn clash_row(pair: &str) -> Option<egui::Rect> {
    crate::scenario::rect_of(&format!("dialog:row:{pair}"))
}

/// Select `pair` in the list, type a reason and press `button`.
fn decide_on(h: &mut crate::scenario::Harness, pair: &str, reason: &str, button: &str) {
    h.step(&json!({"click": {"handle": format!("dialog:row:{pair}")}})).unwrap();
    h.settle();
    if !reason.is_empty() {
        h.step(&json!({"click": {"handle": "dialog:Reason"}})).unwrap();
        h.frames(2);
        h.step(&json!({"text": reason})).unwrap();
        h.settle();
    }
    h.step(&json!({"click": {"handle": format!("dialog:button:{button}")}})).unwrap();
    h.settle();
}

/// #39281: a design that keeps no decisions lists its pairs as before. After Save check the same
/// pairs are open; one accepted goes into a closed group, one to fix into its own, and each step
/// is taken back by one undo.
#[test]
fn interference_window_groups_the_pairs_once_the_design_keeps_decisions() {
    let mut h = clashes_on_a_plate();
    assert_eq!(clash_groups(), ["nearest", "overlaps"], "as before");
    assert!(h.widget("No check is saved yet").is_none() && h.widget("Unmark").is_none());

    h.step(&json!({"widget": "Save check"})).unwrap();
    h.settle();
    assert_eq!(h.app.session.doc.assembly.clash_review.findings.len(), 2);
    h.app.run("edit.undo", json!({})).unwrap();
    assert!(h.app.session.doc.assembly.clash_review.is_empty() && h.app.session.doc.features.len() == 3, "one undo step");
    h.app.run("edit.redo", json!({})).unwrap();
    h.settle();
    compute_clashes(&mut h);
    assert_eq!(clash_groups(), ["clash_open", "nearest"]);
    assert!(h.widget("Compared with the saved check (clearance 0.00 mm)").is_some());

    decide_on(&mut h, "Plate · Clash", "press fit", "clash_accept");
    let saved = &h.app.session.doc.assembly.intended_contacts;
    assert_eq!(saved.iter().map(|c| c.reason.as_str()).collect::<Vec<_>>(), ["press fit"]);
    assert_eq!(clash_groups(), ["clash_open", "clash_accepted", "nearest"]);
    assert!(clash_row("Plate · Clash").is_none(), "the accepted group is closed");
    assert_eq!(selected_clash(&h), "Plate · Pin", "the next one nobody decided on");

    decide_on(&mut h, "Plate · Pin", "", "clash_to_fix");
    assert_eq!(clash_groups(), ["clash_to_fix", "clash_accepted", "nearest"]);
    assert_eq!(selected_clash(&h), "Plate · Pin", "nothing is left to decide on");
    h.app.run("edit.undo", json!({})).unwrap();
    h.settle();
    compute_clashes(&mut h);
    assert_eq!(clash_groups(), ["clash_open", "clash_accepted", "nearest"], "one step back");

    // Open again: the decision moves out of the intended contacts.
    h.step(&json!({"click": {"handle": "dialog:table:interference_results:group:clash_accepted"}})).unwrap();
    h.settle();
    h.step(&json!({"click": {"handle": "dialog:row:Plate · Clash"}})).unwrap();
    h.settle();
    assert_eq!(selected_clash(&h), "Plate · Clash");
    assert!(h.widget("Unmark").is_some() && h.widget("Accepted: press fit").is_some());
    decide_on(&mut h, "Plate · Clash", "ask the supplier", "clash_open");
    assert!(h.app.session.doc.assembly.intended_contacts.is_empty());
    assert_eq!(clash_groups(), ["clash_open", "nearest"]);
    assert!(h.widget("ask the supplier").is_some(), "the row says why");
}

/// #39281: a cube that slides 5 mm along the plate shares the same 500 mm³ there. Its row says
/// what changed and what was decided, and it can be accepted again without typing the reason.
#[test]
fn interference_window_says_what_changed_and_the_old_decision() {
    let mut h = clashes_on_a_plate();
    decide_on(&mut h, "Plate · Clash", "press fit", "clash_accept");
    h.step(&json!({"widget": "Save check"})).unwrap();
    h.settle();
    h.app.run("solid.move", json!({"bodies": ["Clash"], "translate": [-5, 0, 0]})).unwrap();
    h.settle();
    compute_clashes(&mut h);
    assert_eq!(clash_groups(), ["clash_changed", "clash_open", "nearest"]);
    assert!(h.widget("Moved by 5.00 mm · Accepted: press fit").is_some(), "the row's own line");
    h.step(&json!({"click": {"handle": "dialog:row:Plate · Clash"}})).unwrap();
    h.settle();
    assert!(h.widget("Moved by 5.00 mm").is_some(), "what changed, under the list");
    assert!(h.widget("Accepted: press fit").is_some(), "the decision under the list");
    let red = |h: &crate::scenario::Harness| match h.app.dialog.as_ref().map(|d| &d.kind) {
        Some(Kind::Assembly(Asm::Interference { overlaps, .. })) => overlaps.len(),
        _ => 0,
    };
    assert_eq!(red(&h), 2, "the changed clash is shown in red beside the open one");

    decide_on(&mut h, "Plate · Clash", "", "clash_accept");
    assert_eq!(clash_groups(), ["clash_open", "clash_accepted", "nearest"]);
    assert_eq!(h.app.session.doc.assembly.intended_contacts[0].reason, "press fit", "the reason stays");
    assert_eq!(red(&h), 1);

    // The pin gets 2 mm longer: another volume, and the middle of what they share is elsewhere.
    let id = h.app.session.doc.features.iter().find(|f| f.name == "PinBox").unwrap().id;
    h.app.run("timeline.edit", json!({"feature": id, "set": {"length": "6"}})).unwrap();
    h.settle();
    compute_clashes(&mut h);
    let r = h.app.run("inspect.clearance", json!({"review": true})).unwrap();
    let moved = r["overlaps"][0]["review"]["moved_mm"].as_f64().unwrap();
    let note = format!("Moved by {} · Was {}", crate::prefs::show_mm(&h.app, moved, 1), crate::prefs::show_mm(&h.app, 80.0, 3));
    assert!(h.widget(&note).is_some(), "{note}: {r}");
}

/// #39281: a fixed pair names the part that is gone, a pair the check could not measure says why,
/// and neither can be decided on.
#[test]
fn interference_window_lists_fixed_and_unchecked_pairs_with_why() {
    let mut h = clashes_on_a_plate();
    h.step(&json!({"widget": "Save check"})).unwrap();
    h.settle();
    h.app.run("timeline.delete", json!({"feature": "PinBox"})).unwrap();
    h.app.run("timeline.suppress", json!({"feature": "ClashBox", "suppressed": true})).unwrap();
    h.settle();
    compute_clashes(&mut h);
    assert_eq!(clash_groups(), ["clash_fixed", "clash_not_checked"]);
    let was = |h: &crate::scenario::Harness, mm3: f64| format!("Was {}", crate::prefs::show_mm(&h.app, mm3, 3));
    let gone = format!("No longer in the design: Pin · {}", was(&h, 80.0));
    assert!(h.widget(&gone).is_some(), "{gone}");
    for pair in ["Plate · Pin", "Plate · Clash"] {
        h.step(&json!({"click": {"handle": format!("dialog:row:{pair}")}})).unwrap();
        h.settle();
        assert!(crate::scenario::rect_of("dialog:button:clash_accept").is_none(), "{pair}: nothing to decide on now");
    }
    let why = h.app.run("inspect.clearance", json!({"review": true})).unwrap()["review"]["not_checked"][0]["why"].as_str().unwrap().to_owned();
    let why = format!("{why} · {}", was(&h, 500.0));
    assert!(why.contains("suppressed") && h.widget(&why).is_some(), "{why}");
}

/// #39281: the pair selected after a decision is scrolled into the list's view, also in a list
/// much longer than it.
#[test]
fn interference_window_shows_the_pair_selected_after_a_decision() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 200, "width": 20, "height": 10, "operation": "new", "body_name": "Plate"})).unwrap();
    for i in 0..16 {
        let p = json!({"corner": [2 + 12 * i, 5, 5], "length": 4, "width": 4, "height": 10, "operation": "new", "body_name": format!("Pin{i}")});
        h.app.run("solid.box", p).unwrap();
    }
    h.app.start("inspect.interference");
    h.settle();
    compute_clashes(&mut h);
    let selected_in_view = |h: &crate::scenario::Harness| {
        let list = crate::scenario::rect_of("dialog:list:interference_results:viewport").unwrap();
        clash_row(&selected_clash(h)).is_some_and(|row| list.expand(1.0).contains_rect(row))
    };
    assert_eq!(selected_clash(&h), "Plate · Pin0");
    if let Some(Kind::Assembly(Asm::Interference { result: Some(r), decide, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        let pairs = crate::dialogs_clash::pairs(r, false);
        decide.pick(&pairs, pairs.iter().position(|p| p.b == "Pin12").unwrap());
    }
    h.settle();
    assert!(!selected_in_view(&h), "far down the list");
    h.step(&json!({"click": {"handle": "dialog:button:clash_to_fix"}})).unwrap();
    h.settle();
    assert_eq!(selected_clash(&h), "Plate · Pin13");
    // The list glides there.
    h.frames(60);
    assert!(selected_in_view(&h), "{:?}", clash_row("Plate · Pin13"));

    // With the line under the row that says what changed.
    for i in 0..16 {
        h.app.run("assembly.clash_review.set", json!({"a": "Plate", "b": format!("Pin{i}"), "state": "open"})).unwrap();
    }
    h.app.run("solid.move", json!({"bodies": ["Plate"], "translate": [0.5, 0, 0]})).unwrap();
    h.settle();
    compute_clashes(&mut h);
    assert_eq!((clash_groups().first().cloned(), selected_clash(&h)), (Some("clash_changed".into()), "Plate · Pin13".into()));
    let decide = |h: &mut crate::scenario::Harness| {
        h.step(&json!({"click": {"handle": "dialog:button:clash_to_fix"}})).unwrap();
        h.settle();
        h.frames(60);
    };
    decide(&mut h);
    // How far the end of the selected row's second line is under the list's lower edge.
    let hidden = |h: &crate::scenario::Harness| {
        let list = crate::scenario::rect_of("dialog:list:interference_results:viewport").unwrap();
        let row = clash_row(&selected_clash(h)).unwrap();
        (row.bottom() + row.height() - list.bottom(), row.height(), list.center())
    };
    // Scroll until the row can be seen and that line cannot.
    for _ in 0..200 {
        let (under, height, at) = hidden(&h);
        if (0.5 * height..height).contains(&under) {
            break;
        }
        h.call("ui.scroll", json!({"x": at.x, "y": at.y, "delta": if under < height { 6 } else { -6 }}));
        h.frames(20);
    }
    let (under, height, _) = hidden(&h);
    assert!((0.5 * height..height).contains(&under), "{under} of {height}");
    // The next pair takes the place of the one decided on.
    let before = selected_clash(&h);
    decide(&mut h);
    assert_ne!(selected_clash(&h), before);
    assert!(hidden(&h).0 <= 1.0, "{} of {height}", hidden(&h).0);
}

/// #39281: the last pair accepted stays selected in the closed group. There is no row to scroll to
/// then, and the list does not jump to it when the group is opened later.
#[test]
fn interference_window_does_not_jump_when_the_accepted_group_is_opened() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 200, "width": 20, "height": 10, "operation": "new", "body_name": "Plate"})).unwrap();
    for i in 0..16 {
        let p = json!({"corner": [2 + 12 * i, 5, 5], "length": 4, "width": 4, "height": 10, "operation": "new", "body_name": format!("Pin{i}")});
        h.app.run("solid.box", p).unwrap();
        if i < 15 {
            let p = json!({"a": "Plate", "b": format!("Pin{i}"), "state": "accepted", "reason": "press fit"});
            h.app.run("assembly.clash_review.set", p).unwrap();
        }
    }
    h.app.start("inspect.interference");
    h.settle();
    compute_clashes(&mut h);
    decide_on(&mut h, "Plate · Pin15", "press fit", "clash_accept");
    assert_eq!((clash_groups(), selected_clash(&h)), (vec!["clash_accepted".to_owned(), "nearest".to_owned()], "Plate · Pin15".into()));
    // The clicks above turned the wheel over the list: back to its top.
    let list = crate::scenario::rect_of("dialog:list:interference_results:viewport").unwrap();
    h.call("ui.scroll", json!({"x": list.center().x, "y": list.center().y, "delta": 2000}));
    h.frames(60);
    h.step(&json!({"click": {"handle": "dialog:table:interference_results:group:clash_accepted"}})).unwrap();
    h.settle();
    h.frames(60);
    let list = crate::scenario::rect_of("dialog:list:interference_results:viewport").unwrap();
    let first = clash_row("Plate · Pin0");
    assert!(first.is_some_and(|row| list.expand(1.0).contains_rect(row)), "still at the top: {first:?} in {list:?}");
}

/// #39281: a reason typed about a pair is not taken for another one that is selected because a new
/// check no longer lists the first.
#[test]
fn interference_window_forgets_the_reason_with_its_pair() {
    let mut h = clashes_on_a_plate();
    assert_eq!(selected_clash(&h), "Plate · Clash");
    // Not clicked in the list: it is selected as the first.
    h.step(&json!({"click": {"handle": "dialog:Reason"}})).unwrap();
    h.frames(2);
    h.step(&json!({"text": "press fit"})).unwrap();
    h.settle();
    h.app.run("timeline.delete", json!({"feature": "ClashBox"})).unwrap();
    h.settle();
    compute_clashes(&mut h);
    assert_eq!(selected_clash(&h), "Plate · Pin");
    h.step(&json!({"click": {"handle": "dialog:button:clash_accept"}})).unwrap();
    h.settle();
    assert!(h.app.session.doc.assembly.intended_contacts.is_empty(), "accepted without a reason of its own");
    h.step(&json!({"click": {"handle": "dialog:button:clash_to_fix"}})).unwrap();
    h.settle();
    let decisions = &h.app.session.doc.assembly.clash_review.decisions;
    assert_eq!(decisions.iter().map(|d| d.reason.as_deref()).collect::<Vec<_>>(), [None]);
}

/// #39281: a check of picked bodies is no check of the design, so it can't be saved as one. The
/// next window starts with the saved check's clearance, to compare like with like.
#[test]
fn interference_window_saves_a_check_of_the_whole_design_only() {
    let mut h = clashes_on_a_plate();
    let clearance = |h: &crate::scenario::Harness| match h.app.dialog.as_ref().map(|d| &d.kind) {
        Some(Kind::Assembly(Asm::Interference { clearance, .. })) => clearance.clone(),
        _ => String::new(),
    };
    assert_eq!(clearance(&h), "0");
    if let Some(d) = h.app.dialog.as_mut() {
        d.inputs[0].items = vec![Sel::Body { name: "Pin".into() }];
        if let Kind::Assembly(Asm::Interference { clearance, .. }) = &mut d.kind {
            *clearance = "0.5".into();
        }
    }
    h.settle();
    h.step(&json!({"widget": "Compute again"})).unwrap();
    h.settle();
    let whole = "Save check needs a check of all bodies: clear Bodies, then Compute again";
    assert!(h.widget(whole).is_some());
    h.step(&json!({"widget": "Save check"})).unwrap();
    h.settle();
    assert!(h.app.session.doc.assembly.clash_review.is_empty(), "the button is off");

    if let Some(d) = h.app.dialog.as_mut() {
        d.inputs[0].items.clear();
    }
    h.settle();
    h.step(&json!({"widget": "Compute again"})).unwrap();
    h.settle();
    assert!(h.widget(whole).is_none());
    h.step(&json!({"widget": "Save check"})).unwrap();
    h.settle();
    assert_eq!(h.app.session.doc.assembly.clash_review.check.as_ref().map(|c| c.clearance), Some(0.5));
    h.app.dialog = None;
    h.app.start("inspect.interference");
    h.settle();
    assert_eq!(clearance(&h), "0.5 mm");

    // A script saved a check that leaves small overlaps out: this one does too, and says so.
    h.app.run("assembly.clash_review.save_check", json!({"min_volume": 600})).unwrap();
    h.settle();
    compute_clashes(&mut h);
    let left_out = format!("min_volume: {}", crate::prefs::show_mm(&h.app, 600.0, 3));
    assert!(h.widget(&format!("The saved check leaves some pairs out, and so does this one: {left_out}")).is_some());
}

/// #39281: whatever the reply holds, the list and the selection stand: a row's place is its
/// pair's, and an accepted pair is found beside any number of clashes.
#[test]
fn every_listed_clash_can_be_selected() {
    let mut overlaps: Vec<Value> =
        (0..1000).map(|i| json!({"a": format!("A{i}"), "b": "B", "volume_mm3": 1.0, "review": {"state": "new"}})).collect();
    overlaps.push(json!({"a": 3, "b": null, "review": {"state": "nonsense"}}));
    let r = json!({
        "overlaps": overlaps,
        "near": {"not": "a list"},
        "intended": [{"a": "W", "b": "B", "reason": "soldered", "saved": {"a": {"body": "W"}, "b": {"body": "B"}}, "review": {"state": "accepted"}}],
        "unchecked": [{"a": "Scan", "b": null, "reason": "mesh body: not checked"}],
        "review": {"fixed": [{"a": "Gone", "b": "B", "gone": ["Gone"]}], "not_checked": 7},
    });
    let app = SolveApp::new(solidcraft_engine_app::session(), Services::default());
    for (kept, count, groups) in [(false, 1002, 2), (true, 1004, 4)] {
        let pairs = crate::dialogs_clash::pairs(&r, kept);
        assert_eq!(pairs.len(), count);
        let mut decide = crate::dialogs_clash::Decide::default();
        assert_eq!(decide.picked(&pairs), Some(0), "the first one until another is picked");
        for at in [999, 1001] {
            decide.pick(&pairs, at);
            assert_eq!(decide.picked(&pairs), Some(at));
        }
        let listed = crate::dialogs_clash::groups(&app, &pairs);
        assert_eq!(listed.len(), groups, "a group without pairs is left out");
        assert_eq!(listed.iter().map(|g| g.rows.len()).sum::<usize>(), count);
        assert_eq!(listed.iter().filter(|g| g.folded).map(|g| g.key.as_str()).collect::<Vec<_>>(), ["clash_accepted"]);
    }

    // A body that took the name of a deleted one: both its pair and the one of the deleted body can
    // be selected. Of the pairs a closed group hides and the ones shown, one shown is the first.
    let accepted = json!({"a": "W", "b": "B", "saved": {"a": {"body": "W"}, "b": {"body": "B"}}, "review": {"state": "accepted"}});
    let gone = json!({"a": "Pin", "b": "B", "gone": ["Pin"]});
    let r = json!({
        "overlaps": [{"a": "B", "b": "Pin", "volume_mm3": 1.0, "review": {"state": "new"}}],
        "intended": [accepted.clone()],
        "review": {"fixed": [gone.clone(), gone.clone()]},
    });
    let pairs = crate::dialogs_clash::pairs(&r, true);
    let mut decide = crate::dialogs_clash::Decide::default();
    for at in 0..4 {
        decide.pick(&pairs, at);
        assert_eq!(decide.picked(&pairs), Some(at));
    }
    let r = json!({"intended": [accepted], "review": {"fixed": [gone]}});
    let pairs = crate::dialogs_clash::pairs(&r, true);
    assert_eq!(crate::dialogs_clash::Decide::default().picked(&pairs), Some(1));

    // Meant to meet for this session only: among the accepted ones, whatever it was in the saved
    // check, because nothing can be decided on it here. With a decision saved it keeps its state.
    for (review, key) in [
        (json!({"state": "changed", "moved_mm": 5.0}), "clash_accepted"),
        (json!({"state": "open"}), "clash_accepted"),
        (json!({"state": "changed", "moved_mm": 5.0, "decision": "to_fix"}), "clash_changed"),
    ] {
        let r = json!({"intended": [{"a": "W", "b": "B", "reason": "for now", "session": true, "volume_mm3": 1.0, "review": review}]});
        let pairs = crate::dialogs_clash::pairs(&r, true);
        assert_eq!(crate::dialogs_clash::groups(&app, &pairs).iter().map(|g| g.key.as_str()).collect::<Vec<_>>(), [key], "{review}");
    }
}

/// Regression test for #35034: while the Joint tool waits for its Component picks, the Angle field
/// must not steal keyboard focus so the visibility shortcut (`V`) hides and shows the selected
/// body/component instead of typing into `Angle`. After both Components are picked, selecting a
/// component in the Browser to toggle visibility for Alignments also releases `Angle` focus.
#[test]
fn joint_tool_keeps_angle_unfocused_and_allows_visibility_shortcut_on_selected_body() {
    let mut h = crate::scenario::Harness::new();
    *h.app = two_boxes();
    h.app.home.open = false;
    h.app.set_origin_shown(false);
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 30, 0], "operation": "new", "body_name": "Cover"})).unwrap();
    h.app.run("select.set", json!({"items": [Sel::Body { name: "Cover".into() }]})).unwrap();
    h.call("ui.view", json!({"view": "iso"}));
    h.app.fit_view();
    h.settle();

    let angle_text = |h: &crate::scenario::Harness| -> String {
        match h.app.dialog.as_ref().map(|d| &d.kind) {
            Some(Kind::Assembly(Asm::Joint(f))) => f.angle.clone(),
            other => panic!("expected Joint dialog, got {other:?}"),
        }
    };
    let focused = |h: &crate::scenario::Harness| h.ctx.memory(|m| m.focused());

    // 1. Open Joint with on-canvas value boxes off: Angle must not steal focus while picks are empty.
    //    Clicking a component row in the Browser selects it, and V toggles its visibility without
    //    typing into Angle; the same holds for a selected body.
    h.app.preferences.value_boxes_in_view = false;
    h.step(&json!({"start": "joint.create"})).unwrap();
    h.frames(4);
    assert_eq!(focused(&h), None, "Joint must not focus Angle before required picks are made");
    assert!(h.app.dialog.as_ref().unwrap().awaits_required_pick());
    let occ_a = occ(&h.app, "A");
    h.step(&json!({"click": {"browser": "A:1"}})).unwrap();
    h.frames(3);
    assert!(
        h.app.session.selection.contains(&Sel::Occurrence { path: vec![occ_a] }),
        "clicking A:1 in Browser during Joint selects the occurrence: {:?}",
        h.app.session.selection
    );
    h.step(&json!({"key": "v"})).unwrap();
    h.frames(2);
    assert!(h.app.session.occurrence_hidden(&[occ_a]), "V must hide A:1 while Joint is open");
    assert_eq!(angle_text(&h), "0 deg", "Angle must not absorb V");
    h.step(&json!({"key": "v"})).unwrap();
    h.frames(2);
    assert!(!h.app.session.occurrence_hidden(&[occ_a]), "V must show A:1 again");

    // 2. Pick Component 1 in the 3D view (Component 2 still missing): Angle must still not steal focus.
    h.app.preferences.value_boxes_in_view = true;
    h.app.run("select.set", json!({"items": [Sel::Body { name: "Cover".into() }]})).unwrap();
    h.step(&json!({"click": {"world": [10, 10, 10]}})).unwrap();
    h.frames(6);
    assert!(!h.app.dialog.as_ref().unwrap().inputs[0].items.is_empty(), "Component 1 was picked");
    assert!(h.app.dialog.as_ref().unwrap().inputs[1].items.is_empty(), "Component 2 is still empty");
    assert!(h.app.dialog.as_ref().unwrap().awaits_required_pick());
    assert_eq!(focused(&h), None, "Angle must not steal focus while Component 2 is still missing");
    h.step(&json!({"key": "v"})).unwrap();
    h.frames(2);
    assert!(h.app.session.visibility.hidden_bodies.contains(&"Cover".to_string()), "V must hide Cover after picking Component 1");
    assert_eq!(angle_text(&h), "0 deg", "Angle must not absorb V after picking Component 1");
    h.step(&json!({"key": "v"})).unwrap();
    h.frames(2);
    assert!(!h.app.session.visibility.hidden_bodies.contains(&"Cover".to_string()), "V must show Cover again");

    // 3. Pick Component 2 in the 3D view: both required picks are now in, so Angle may focus.
    //    Then clicking a component row in the Browser to toggle visibility before selecting
    //    Alignments releases Angle focus so V hides that component instead of typing into Angle.
    h.step(&json!({"click": {"world": [40, 10, 10]}})).unwrap();
    h.frames(6);
    assert!(!h.app.dialog.as_ref().unwrap().inputs[1].items.is_empty(), "Component 2 was picked");
    assert!(!h.app.dialog.as_ref().unwrap().awaits_required_pick());
    assert!(focused(&h).is_some(), "both required picks are in: Angle may take focus");
    h.step(&json!({"click": {"browser": "A:1"}})).unwrap();
    h.frames(3);
    assert!(
        h.app.session.selection.contains(&Sel::Occurrence { path: vec![occ_a] }),
        "clicking A:1 in Browser selects the occurrence: {:?}",
        h.app.session.selection
    );
    h.step(&json!({"key": "v"})).unwrap();
    h.frames(2);
    assert!(h.app.session.occurrence_hidden(&[occ_a]), "V must hide A:1 after selecting it in Browser with both components picked");
    assert_eq!(angle_text(&h), "0 deg", "Angle must stay 0 deg when toggling visibility for Alignments");
}

#[test]
fn planar_face_joint_dialog_remembers_choice_only_for_the_app_session() {
    let mut h = crate::scenario::Harness::new();
    *h.app = two_boxes();
    h.app.home.open = false;
    h.app.start("joint.create");
    h.frames(2);
    let Kind::Assembly(Asm::Joint(f)) = &h.app.dialog.as_ref().unwrap().kind else { panic!("expected Joint") };
    assert!(!f.match_faces);
    assert!(!f.animate_placement);
    h.step(&json!({"click":{"handle":"dialog:checkbox:joint.match_faces"}})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:checkbox:joint.animate_placement"}})).unwrap();
    h.frames(2);
    let Kind::Assembly(Asm::Joint(f)) = &h.app.dialog.as_ref().unwrap().kind else { panic!("expected Joint") };
    assert!(f.match_faces && f.animate_placement);
    assert!(h.app.joint_match_faces);

    // Canceling the joint leaves the chosen mode in effect for the next creation.
    h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();
    h.app.start("joint.create");
    h.frames(2);
    let Kind::Assembly(Asm::Joint(f)) = &h.app.dialog.as_ref().unwrap().kind else { panic!("expected Joint") };
    assert!(f.match_faces);
    assert!(!f.animate_placement);

    // Saved preferences do not carry the face-matching choice to a new app.
    let mut fresh = two_boxes();
    fresh.load_prefs(&h.app.prefs());
    fresh.start("joint.create");
    let Kind::Assembly(Asm::Joint(f)) = &fresh.dialog.as_ref().unwrap().kind else { panic!("expected Joint") };
    assert!(!f.match_faces);

    h.step(&json!({"click":{"handle":"dialog:checkbox:joint.match_faces"}})).unwrap();
    h.frames(2);
    assert!(!h.app.joint_match_faces);
    h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();
    h.app.start("joint.create");
    let Kind::Assembly(Asm::Joint(f)) = &h.app.dialog.as_ref().unwrap().kind else { panic!("expected Joint") };
    assert!(!f.match_faces);
}

/// The Joint dialog option changes only a pair of planar face picks. The first component moves,
/// the second stays, and a positive offset is measured on the moving face's original side.
#[test]
fn planar_face_joint_keeps_parallel_orientation_and_leaves_three_freedoms() {
    for moving_face in [Vec3::new(40.0, 10.0, 0.0), Vec3::new(40.0, 10.0, 10.0)] {
        let mut app = two_boxes();
        let a = occ(&app, "A");
        let b = occ(&app, "B");
        let world = |app: &SolveApp, id| solidcraft_engine::doc::joints::occurrence_world(&app.session.doc, id);
        let before_a = world(&app, a);
        let before_b = world(&app, b);
        let fixed_face = Vec3::new(10.0, 10.0, 10.0);
        app.start("joint.create");
        let mut d = app.dialog.take().unwrap();
        for point in [moving_face, fixed_face] {
            d.pick(&app.session, face_sel(&app.session, point).unwrap());
        }
        let Kind::Assembly(Asm::Joint(f)) = &mut d.kind else { panic!("expected Joint") };
        f.match_faces = true;
        app.run("parameters.add", json!({"name":"gap", "expression":"1 mm"})).unwrap();
        f.offset[2] = if moving_face.z < fixed_face.z { "=gap" } else { "1 mm" }.into();
        let commands = apply_commands(&app, &d).unwrap();
        let p = &commands[0].1;
        assert_eq!(p["match_planar_faces"], true);
        assert_eq!(p["type"], "planar");
        assert_eq!(p["a"]["occurrence"], a);
        assert_eq!(p["b"]["occurrence"], b);
        let reply = app.run(&commands[0].0, p.clone()).unwrap();
        assert_eq!(world(&app, a), before_a);
        let after_b = world(&app, b);
        for (after, before) in after_b.iter().zip(before_b.iter()).take(3) {
            assert!(after.iter().zip(before).all(|(a, b)| (a - b).abs() < 1e-6), "{after_b:?}");
        }
        assert!((after_b[3][0] - before_b[3][0]).abs() < 1e-6);
        assert!((after_b[3][1] - before_b[3][1]).abs() < 1e-6);
        let j = &app.session.doc.assembly.joints[0];
        assert_eq!(j.kind, JointKind::Planar);
        let joint = j.id;
        let expected = if moving_face.z < fixed_face.z { -1.0 } else { 1.0 };
        let gap = |app: &SolveApp| {
            let st = app.session.model.state();
            let j = &app.session.doc.assembly.joints[0];
            let a = app.session.doc.origin_world(&st, &j.a).unwrap();
            let b = app.session.doc.origin_world(&st, &j.b).unwrap();
            b[3][2] - a[3][2]
        };
        assert!((gap(&app) - expected).abs() < 1e-6);
        let dof = reply["dof"].as_array().unwrap().iter().find(|d| d["occurrence"] == b).unwrap();
        assert_eq!(dof["dof"], 3);
        app.run("joint.drive", json!({"joint": joint, "values": [5, -7, 35]})).unwrap();
        assert!((gap(&app) - expected).abs() < 1e-6);
        assert_eq!(world(&app, a), before_a);
        if expected < 0.0 {
            app.run("parameters.change", json!({"name":"gap", "expression":"2 mm"})).unwrap();
            assert!((gap(&app) + 2.0).abs() < 1e-6);
        }
    }
}

/// A non-parallel face pair matches the selected faces. Flip changes which way the moved
/// face points without moving the second pick.
#[test]
fn planar_face_joint_tilts_only_the_first_component_and_can_flip() {
    for flip in [false, true] {
        let mut app = two_boxes();
        let a = occ(&app, "A");
        let b = occ(&app, "B");
        let world = |app: &SolveApp, id| solidcraft_engine::doc::joints::occurrence_world(&app.session.doc, id);
        let before_a = world(&app, a);
        let before_b = world(&app, b);
        app.start("joint.create");
        let mut d = app.dialog.take().unwrap();
        for point in [Vec3::new(30.0, 10.0, 5.0), Vec3::new(10.0, 10.0, 10.0)] {
            d.pick(&app.session, face_sel(&app.session, point).unwrap());
        }
        let Kind::Assembly(Asm::Joint(f)) = &mut d.kind else { panic!("expected Joint") };
        f.match_faces = true;
        f.flip = flip;
        let commands = apply_commands(&app, &d).unwrap();
        for (cmd, p) in commands {
            app.run(&cmd, p).unwrap();
        }
        let j = &app.session.doc.assembly.joints[0];
        let st = app.session.model.state();
        let fa = app.session.doc.origin_world(&st, &j.a).unwrap();
        let fb = app.session.doc.origin_world(&st, &j.b).unwrap();
        let za = solidcraft_engine::doc::apply_vector(&fa, Vec3::Z);
        let zb = solidcraft_engine::doc::apply_vector(&fb, Vec3::Z);
        assert!((za.dot(zb) - if flip { 1.0 } else { -1.0 }).abs() < 1e-6);
        assert!((fa[3][2] - fb[3][2]).abs() < 1e-6);
        assert_eq!(world(&app, a), before_a);
        assert_ne!(world(&app, b), before_b);
    }
}

#[test]
fn planar_face_joint_refuses_to_move_the_second_pick() {
    let mut app = two_boxes();
    app.start("joint.create");
    let mut d = app.dialog.take().unwrap();
    for point in [Vec3::new(10.0, 10.0, 10.0), Vec3::new(30.0, 10.0, 5.0)] {
        d.pick(&app.session, face_sel(&app.session, point).unwrap());
    }
    let Kind::Assembly(Asm::Joint(f)) = &mut d.kind else { panic!("expected Joint") };
    f.match_faces = true;
    let commands = apply_commands(&app, &d).unwrap();
    let before = app.session.doc.clone();
    assert!(app.run(&commands[0].0, commands[0].1.clone()).is_err());
    assert_eq!(app.session.doc, before);
}

/// Matching a pair of hole cylinders must preserve its axial travel and rotation. A planar
/// joint between the same plates fixes the travel, even when the two round ends are 6 mm apart.
/// Repeating the round match at the other ends leaves the same one degree of freedom.
#[test]
fn planar_face_joint_round_matches_keep_rotation_through_repeated_constraints() {
    for grounded in [false, true] {
        for round_first in [false, true] {
            let mut app = SolveApp::new(solidcraft_engine_app::session(), Services::default());
            for (name, x) in [("A", 0), ("B", 40)] {
                app.run("component.activate", json!({"component":"root"})).unwrap();
                app.run("component.create", json!({"name":name, "grounded":false})).unwrap();
                app.run("solid.box", json!({"length":20, "width":20, "height":6, "corner":[x,0,0]})).unwrap();
                app.run("solid.hole", json!({"position":[x+10,10,6], "diameter":6})).unwrap();
            }
            app.run("component.activate", json!({"component":"root"})).unwrap();
            let a = occ(&app, "A");
            let b = occ(&app, "B");
            if grounded {
                app.run("occurrence.ground", json!({"occurrence":a, "grounded":true})).unwrap();
            }
            let world = |app: &SolveApp, id| solidcraft_engine::doc::joints::occurrence_world(&app.session.doc, id);
            let fixed = world(&app, a);
            let check_ground = |app: &SolveApp| {
                assert_eq!(app.session.doc.occurrences.iter().find(|o| o.id == a).unwrap().grounded, grounded);
                assert!(!app.session.doc.occurrences.iter().find(|o| o.id == b).unwrap().grounded);
            };
            let pick_pair = |app: &mut SolveApp, planar: bool, upper: bool, reverse: bool| {
                let (pa, pb) = if planar {
                    (Vec3::new(2.0, 2.0, 6.0), Vec3::new(42.0, 2.0, 0.0))
                } else {
                    let z = if upper { 5.0 } else { 1.0 };
                    (Vec3::new(13.0, 10.0, z), Vec3::new(53.0, 10.0, z))
                };
                let pick = |name, id, point| {
                    let point = solidcraft_engine::doc::apply_point(&world(app, id), point);
                    crate::dialogs::face_sel_shown_on(&app.session, name, point).unwrap()
                };
                let (pa, pb) = (pick("Body1", a, pa), pick("Body2", b, pb));
                app.start("joint.create");
                let mut d = app.dialog.take().unwrap();
                d.pick(&app.session, pb);
                d.pick(&app.session, pa);
                let Kind::Assembly(Asm::Joint(f)) = &mut d.kind else { panic!("expected Joint") };
                f.match_faces = true;
                // The opted-in mode supersedes the regular Rigid or Revolute default.
                f.kind = if reverse { 1 } else { 0 };
                f.flip = reverse;
                let commands = apply_commands(app, &d).unwrap();
                let p = &commands[0].1;
                assert_eq!(p["a"]["occurrence"], a);
                assert_eq!(p["b"]["occurrence"], b);
                if planar {
                    assert_eq!(p["type"], "planar");
                    assert_eq!(p["match_planar_faces"], true);
                } else {
                    assert_eq!(p["type"], "cylindrical");
                    assert_eq!(p["match_round_faces"], true);
                }
                commands
            };
            for (planar, expected_dof) in if round_first { [(false, 2), (true, 1)] } else { [(true, 3), (false, 1)] } {
                let commands = pick_pair(&mut app, planar, true, false);
                let reply = app.run(&commands[0].0, commands[0].1.clone()).unwrap();
                assert_eq!(reply["conflicts"], json!([]), "{reply}");
                assert_eq!(reply["errors"], json!([]), "{reply}");
                let dof = reply["dof"].as_array().unwrap().iter().find(|d| d["occurrence"] == b).unwrap();
                assert_eq!(dof["dof"], expected_dof);
                check_ground(&app);
                if !planar {
                    use solidcraft_engine::doc::{
                        construct::GeoRef,
                        joints::{AxisRef, AxisTarget, Snap},
                    };
                    let j = app.session.doc.assembly.joints.last().unwrap();
                    for side in [&j.a, &j.b] {
                        assert!(
                            matches!(&side.snap, Snap::Axis { axis, .. } if matches!(axis.as_ref(), AxisRef::Target(AxisTarget::Geo { geo: GeoRef::Face { name: Some(_), .. } }))),
                            "{side:?}"
                        );
                        assert_eq!(side.snap.face_names().len(), 1, "only the round wall is referenced");
                    }
                    let named_wall = match &j.a.snap {
                        Snap::Axis { axis, .. } => match axis.as_ref() {
                            AxisRef::Target(AxisTarget::Geo { geo: GeoRef::Face { name: Some(name), .. } }) => name.clone(),
                            _ => panic!("expected a named wall"),
                        },
                        _ => panic!("expected an axis"),
                    };
                    let id = j.id;
                    let distance = j.values[1];
                    // A supplied direction is incompatible with unconstrained face matching.
                    // Check both a wall picked by position and one named by the command.
                    let original = app.session.doc.clone();
                    for named in [false, true] {
                        let mut p = pick_pair(&mut app, false, true, false)[0].1.clone();
                        if named {
                            p["a"]["circle"] = json!(named_wall);
                            p["a"]["body"] = json!("Body1");
                        }
                        p["a"]["x"] = json!([1, 0, 0]);
                        let err = app.run("joint.create", p).unwrap_err();
                        assert!(err.to_string().contains("face matching uses only a normal offset"), "{err}");
                        assert_eq!(app.session.doc, original);
                    }
                    if round_first {
                        let before = world(&app, b);
                        let drive = app.run("joint.drive", json!({"joint":id, "values":[15, distance + 3.0]})).unwrap();
                        assert_eq!(drive["moved"], true, "{drive}");
                        assert_eq!(drive["conflicts"], json!([]), "{drive}");
                        let after = world(&app, b);
                        assert!(((after[3][2] - before[3][2]).abs() - 3.0).abs() < 1e-6);
                        assert_ne!(after[0], before[0]);
                        assert_eq!(world(&app, a), fixed);
                        check_ground(&app);
                    }
                }
            }
            // Refuse an incompatible flipped axis without leaving a broken joint behind.
            let bad = pick_pair(&mut app, false, false, true);
            let before = app.session.doc.clone();
            assert!(app.run(&bad[0].0, bad[0].1.clone()).is_err());
            assert_eq!(app.session.doc, before);
            // Retrying the same two round ends with their current facing is a redundant constraint.
            let commands = pick_pair(&mut app, false, false, false);
            let reply = app.run(&commands[0].0, commands[0].1.clone()).unwrap();
            assert_eq!(reply["conflicts"], json!([]), "{reply}");
            let dof = reply["dof"].as_array().unwrap().iter().find(|d| d["occurrence"] == b).unwrap();
            assert_eq!(dof["dof"], 1);
            check_ground(&app);
            let cylinder = app.session.doc.assembly.joints.iter().find(|j| j.kind == JointKind::Cylindrical).unwrap().id;
            let moving_before = world(&app, b);
            let result = app.run("joint.drive", json!({"joint":cylinder, "value":35})).unwrap();
            assert_eq!(result["moved"], true, "{result}");
            assert_eq!(result["conflicts"], json!([]), "{result}");
            assert_ne!(world(&app, b), moving_before);
            assert_eq!(world(&app, a), fixed);
            check_ground(&app);
            let st = app.session.model.state();
            let j = app.session.doc.assembly.joints.iter().find(|j| j.kind == JointKind::Planar).unwrap();
            let fa = app.session.doc.origin_world(&st, &j.a).unwrap();
            let fb = app.session.doc.origin_world(&st, &j.b).unwrap();
            assert!((fa[3][2] - fb[3][2]).abs() < 1e-6);
        }
    }
}

/// A cylinder wall and a planar face meet along a tangent line, regardless of pick order.
#[test]
fn planar_face_joint_cylindrical_wall_tangent_to_plane() {
    use solidcraft_engine::doc::{
        construct::GeoRef,
        joints::{AxisRef, AxisTarget, Snap},
    };
    for parallel in [false, true] {
        for cylinder_moves in [false, true] {
            for flip in [false, true] {
                let mut app = SolveApp::new(solidcraft_engine_app::session(), Services::default());
                app.run("component.create", json!({"name":"Plate", "grounded":false})).unwrap();
                app.run("solid.box", json!({"length":20, "width":20, "height":6, "corner":[0,0,0]})).unwrap();
                app.run("component.activate", json!({"component":"root"})).unwrap();
                app.run("component.create", json!({"name":"Cylinder", "grounded":false})).unwrap();
                app.run("solid.cylinder", json!({"radius":4, "height":10, "base":[40,10,12]})).unwrap();
                app.run("component.activate", json!({"component":"root"})).unwrap();
                let plate = occ(&app, "Plate");
                let cylinder = occ(&app, "Cylinder");
                let (moving, fixed) = if cylinder_moves { (cylinder, plate) } else { (plate, cylinder) };
                let world = |app: &SolveApp, id| solidcraft_engine::doc::joints::occurrence_world(&app.session.doc, id);
                let fixed_before = world(&app, fixed);
                let moving_before = world(&app, moving);
                let plate_point = if parallel { Vec3::new(20.0, 10.0, 3.0) } else { Vec3::new(10.0, 10.0, 6.0) };
                let plane = crate::dialogs::face_sel_shown_on(&app.session, "Body1", plate_point).unwrap();
                let wall = crate::dialogs::face_sel_shown_on(&app.session, "Body2", Vec3::new(44.0, 10.0, 17.0)).unwrap();
                let (first, second) = if cylinder_moves { (wall, plane) } else { (plane, wall) };
                app.start("joint.create");
                let mut d = app.dialog.take().unwrap();
                d.pick(&app.session, first);
                d.pick(&app.session, second);
                let Kind::Assembly(Asm::Joint(f)) = &mut d.kind else { panic!("expected Joint") };
                f.match_faces = true;
                f.offset[2] = "1 mm".into();
                f.flip = flip;
                let commands = apply_commands(&app, &d).unwrap();
                let p = &commands[0].1;
                assert_eq!(p["type"], "line_on_plane");
                assert_eq!(p["match_tangent_faces"], true);
                assert_eq!(p["a"]["occurrence"], fixed);
                assert_eq!(p["b"]["occurrence"], moving);
                let reply = app.run(&commands[0].0, p.clone()).unwrap();
                assert_eq!(reply["conflicts"], json!([]), "{reply}");
                assert_eq!(reply["errors"], json!([]), "{reply}");
                let dof = reply["dof"].as_array().unwrap().iter().find(|d| d["occurrence"] == moving).unwrap();
                assert_eq!(dof["dof"], 4, "{reply}");
                assert_eq!(world(&app, fixed), fixed_before);
                assert_ne!(world(&app, moving), moving_before);
                assert!(app.session.doc.occurrences.iter().all(|o| !o.grounded));
                if parallel && !flip {
                    let after = world(&app, moving);
                    for (a, b) in after.iter().zip(&moving_before).take(3) {
                        assert!(a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-6));
                    }
                }
                // A is the plane and B is the actual cylindrical wall, with the wall's
                // persistent face name and radius, independent of either end cap.
                let j = app.session.doc.assembly.joints.last().unwrap();
                assert_eq!(j.kind, JointKind::LineOnPlane);
                assert_eq!(j.constraint, Some(Constraint::Tangent));
                assert!(matches!(&j.a.snap, Snap::FaceCenter { .. }));
                assert!(matches!(&j.b.snap, Snap::Axis { axis, .. } if matches!(axis.as_ref(),
                    AxisRef::Target(AxisTarget::Geo { geo: GeoRef::Face { name: Some(_), .. } }))));
                let st = app.session.model.state();
                let a = app.session.doc.origin_world(&st, &j.a).unwrap();
                let b = app.session.doc.origin_world(&st, &j.b).unwrap();
                let relative = solidcraft_engine::doc::mat_mul(&solidcraft_engine::doc::mat_inverse(&a).unwrap(), &b);
                assert!(relative[2][2].abs() < 1e-6, "axis must lie parallel to the plane: {relative:?}");
                let expected = if flip { -5.0 } else { 5.0 };
                assert!((relative[3][2] - expected).abs() < 1e-6, "axis must be one radius plus the gap from the plane: {relative:?}");
                assert_eq!(app.session.doc.origin_radius(&st, &j.b).unwrap(), 4.0);
            }
        }
    }
}

/// The opt-in animation shows a new joint moving, then hands off the exact solved preview.
#[test]
fn planar_face_joint_placement_animation_is_optional_and_settles() {
    for enabled in [false, true] {
        let mut h = crate::scenario::Harness::new();
        *h.app = two_boxes();
        h.app.home.open = false;
        h.app.start("joint.create");
        let mut d = h.app.dialog.take().unwrap();
        for point in [Vec3::new(40.0, 10.0, 0.0), Vec3::new(10.0, 10.0, 10.0)] {
            d.pick(&h.app.session, face_sel(&h.app.session, point).unwrap());
        }
        let Kind::Assembly(Asm::Joint(f)) = &mut d.kind else { panic!("expected Joint") };
        f.match_faces = true;
        f.animate_placement = enabled;
        let commands = apply_commands(&h.app, &d).unwrap();
        let expected = h.app.session.preview_visible_world(&commands).unwrap();
        let original = h.app.session.doc.clone();
        let b = occ(&h.app, "B");
        h.app.dialog = Some(d);
        let mut eased = false;
        for _ in 0..200 {
            h.frames(1);
            let (easing, _) = h.app.preview.align_ease();
            if easing && !eased {
                assert!(h.ctx.has_requested_repaint(), "the first eased frame must schedule another frame");
            }
            eased |= easing;
            if !easing && h.app.preview.interaction.is_some() && !h.app.preview.busy {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(eased, enabled);
        assert!(!h.app.preview.align_ease().0);
        let shown = &h.app.preview.interaction.as_ref().expect("settled preview").document;
        let world = solidcraft_engine::doc::joints::occurrence_world;
        assert_eq!(world(shown, b), world(&expected.doc, b));
        assert_eq!(h.app.session.doc, original, "only the preview moved");
    }
}

#[test]
fn snap_of_torus_face_gives_circle_center_at_torus_centre_and_axis() {
    let mut s = solidcraft_engine_app::session();
    s.execute("solid.torus", &json!({"center": [10, 20, 30], "major": 8, "minor": 2, "body_name": "T"})).unwrap();
    let st = s.world_state().unwrap();
    let b = st.body("T").unwrap();
    let index = (0..b.body.face_count())
        .find(|&i| matches!(solidcraft_engine::kernel::face_surface(&b.body, i), Some(solidcraft_engine::kernel::FaceSurface::Torus { .. })))
        .unwrap();
    let snap = crate::dialogs_assembly::snap_of(&s, &Sel::Face { body: "T".into(), index, point: Vec3::new(20.0, 20.0, 30.0) }).unwrap();
    assert_eq!(snap.kind, SnapKind::CircleCenter);
    assert!(snap.at.dist(Vec3::new(10.0, 20.0, 30.0)) < 1e-6, "at={:?}", snap.at);
    assert!(snap.z.dist(Vec3::Z) < 1e-6, "z={:?}", snap.z);
    assert!(snap.param.get("circle").is_some(), "param={:?}", snap.param);
}

/// A joint at the middle of a horizontal cylinder needs its axis rather than
/// world Z. A circular end reference would incorrectly pull it to an end.
#[test]
fn the_cylinder_midpoint_carries_its_direction_into_a_joint() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.cylinder", json!({"radius":5,"height":30,"axis":[1,0,0]})).unwrap();
    h.settle();
    h.app.start("joint.create");
    let face = face_sel(&h.app.session, Vec3::new(8., 5., 0.)).unwrap();
    h.app.viewport.woken = crate::snap_wake::Woken {
        item: Some(face.clone()),
        points: solidcraft_engine::snap::placement_points_from(&h.app.session, &face).into_iter().map(|(p, _)| p).collect(),
        revision: h.app.session.revision,
        ..Default::default()
    };
    let mid = Vec3::new(15., 0., 0.);
    let pick = woken_pick(&h.app, true, Sel::Vertex { body: "Body1".into(), point: mid });
    let (kind, from) = face_point_source(&h.app, true, &pick).unwrap();
    let snap = face_tied(&h.app.session, &pick, kind, &from).unwrap();
    assert!(snap.at.dist(mid) < 1e-9 && snap.z.x.abs() > 1. - 1e-9, "{snap:?}");
    assert!(snap.param.get("point").is_some() && snap.param.get("circle").is_none());
}

#[test]
fn joint_origin_picks_a_covered_center_only_with_pick_through_enabled() {
    for through in [false, true] {
        let h = crate::test_support::pick_covered_plate_center("joint.origin", through);
        let picked = &h.app.dialog.as_ref().unwrap().inputs[0].items;
        let [item] = picked.as_slice() else { panic!("expected one joint origin, got {picked:?}") };
        let origin = picked_snap(&h.app, item).unwrap();
        let expected = if through { Vec3::new(30., 20., 10.) } else { Vec3::new(33., 20., 14.) };
        assert!(origin.at.dist(expected) < 1e-6, "through = {through}, picked {item:?} at {:?}", origin.at);
    }
}

#[test]
fn the_quarter_turn_button_adds_90_degrees_to_the_angle() {
    let mut angle = "0 deg".to_string();
    for want in ["90 deg", "180 deg", "270 deg", "0 deg"] {
        angle = quarter_turn(&angle);
        assert_eq!(angle, want);
    }
    assert_eq!(quarter_turn("-180"), "-90 deg");
    assert_eq!(quarter_turn(" "), "90 deg");
    assert_eq!(quarter_turn("tilt"), "tilt + 90 deg");
    assert_eq!(quarter_turn("tilt + 90 deg"), "tilt + 180 deg");
    assert_eq!(quarter_turn("tilt + 270 deg"), "tilt");
    assert_eq!(quarter_turn("inf"), "inf + 90 deg");
    assert_eq!(quarter_turn("269.99999 deg"), "359.99999 deg");
    assert_eq!(quarter_turn("tilt + 0.00001 deg"), "tilt + 0.00001 deg + 90 deg");
    assert_eq!(quarter_turn("2 * + 90 deg"), "2 * + 90 deg + 90 deg");
    assert_eq!(quarter_turn("2 * + 30 deg"), "2 * + 30 deg + 90 deg");
    let mut typed = "12.34567".to_string();
    for _ in 0..4 {
        typed = quarter_turn(&typed);
    }
    assert_eq!(typed, "12.34567 deg");
}
