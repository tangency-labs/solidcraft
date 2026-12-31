use super::build_scene;
use crate::{Services, SolveApp};
use cad_values::Vec3;
use serde_json::json;
use solidcraft_engine::geom::{Vec2Geom as _, Vec3Geom as _};
use solidcraft_engine::{Session, doc, kernel};

#[test]
fn a_finished_sketch_on_a_face_draws_a_halo_under_its_own_curves_only() {
    use solidcraft_theme::{ColorVision, Tokens};

    let mut app = SolveApp::new(Session::default(), Services::default());
    app.run("solid.box", json!({"length":40,"width":30,"height":20})).unwrap();
    app.run("sketch.create", json!({"plane":{"face":[20,15,20]},"project_edges":true})).unwrap();
    app.run("sketch.rectangle.two_point", json!({"p0":[-5,-5],"p1":[5,5]})).unwrap();
    app.run("sketch.circle.center", json!({"center":[0,0],"radius":3})).unwrap();
    app.run("sketch.line", json!({"points":[[-4,0],[4,0]]})).unwrap();
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
    let original_dark = solidcraft_theme::is_dark();
    let original_vision = solidcraft_theme::vision();
    for finished in [false, true] {
        if finished {
            app.run("sketch.finish", json!({})).unwrap();
        }
        for dark in [false, true] {
            for vision in ColorVision::ALL {
                solidcraft_theme::set_dark(dark);
                solidcraft_theme::set_vision(vision);
                let tokens = Tokens::get();
                crate::prefs::set(&mut app, &json!({"sketch_halo": true})).unwrap();
                let projection = super::projection(&app, rect);
                let enabled_key = super::sketch_scene_key(&app, &projection);
                let scene = super::build_sketch_scene(&app, &projection);
                // The sketch being edited and a shown finished one both draw on top (x-ray).
                let bytes = &scene.overlay;
                let (lines, remainder) = bytes.as_chunks::<{ crate::gpu::LINE_SIZE }>();
                assert!(remainder.is_empty());
                let halo = super::c4(tokens.sketch_halo);
                let halo_count = lines.iter().filter(|line| line_color(&scene, *line) == halo).count();
                crate::prefs::set(&mut app, &json!({"sketch_halo": false, "dimension_rim": false})).unwrap();
                assert_ne!(super::sketch_scene_key(&app, &projection), enabled_key, "changing the preference rebuilds the sketch scene");
                let disabled = super::build_sketch_scene(&app, &projection);
                let disabled_bytes = &disabled.overlay;
                let (without_halos, _) = disabled_bytes.as_chunks::<{ crate::gpu::LINE_SIZE }>();
                let cores_only: Vec<&[u8]> = lines.iter().filter(|line| line_color(&scene, *line) != halo).map(|line| &line[..]).collect();
                assert_eq!(cores_only.len(), without_halos.len(), "off draws only the original curves");
                for (a, b) in cores_only.iter().zip(without_halos) {
                    assert_eq!(a[..24], b[..24], "same segment");
                    assert_eq!(line_color(&scene, a), line_color(&disabled, b), "same colour");
                    assert_eq!(a[28..32], b[28..32], "same width");
                }
                if !finished {
                    assert_eq!(halo_count, 0, "a sketch being edited has no halo");
                    continue;
                }
                assert!(halo_count > 5, "rectangle, circle and line emit halos");
                let width = |line: &[u8]| f32::from_le_bytes(line[28..32].try_into().unwrap());
                let projected = super::c4(tokens.sketch_projected);
                let mut cores = 0;
                let mut references = 0;
                for (index, core) in lines.iter().enumerate().filter(|(_, line)| line_color(&scene, *line) != halo) {
                    let rim = lines[..index].iter().find(|line| line[..24] == core[..24] && line_color(&scene, *line) == halo);
                    if line_color(&scene, core) == projected {
                        assert!(rim.is_none(), "the face's projected outline has no halo");
                        references += 1;
                    } else {
                        assert_eq!(line_color(&scene, core), super::c4(tokens.sketch_fixed));
                        let rim = rim.unwrap();
                        assert_eq!(width(rim), width(core) + super::SKETCH_HALO_WIDTH, "halo precedes the narrower core");
                        cores += 1;
                    }
                }
                assert!(references > 0, "the projected face outline is drawn");
                assert_eq!(cores, halo_count, "one halo per curve segment");
            }
        }
    }
    solidcraft_theme::set_dark(original_dark);
    solidcraft_theme::set_vision(original_vision);
}

/// W131: a weld's bead made while a component is active is drawn as solid as that component's parts,
/// and fades with them once another component is active.
#[test]
fn a_weld_s_bead_fades_only_with_the_parts_it_joins() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    let a = app.run("component.create", json!({"name": "A"})).unwrap()["component"].as_u64().unwrap();
    assert_eq!(app.session.active_component, a);
    crate::dialogs_weld::tests::tee_weld(&mut app, 0);
    let faded = |app: &SolveApp| {
        let world = crate::open_meshing::shown_world(app);
        let bead = world.bodies.iter().find(|b| app.session.weld_of_body(&b.name).is_some()).expect("the weld's bead");
        super::body_faded(app, bead, &super::active_body_names(app))
    };
    assert!(!faded(&app), "its parts are in the active component");
    app.run("component.activate", json!({"component": 0})).unwrap();
    app.run("component.create", json!({"name": "B"})).unwrap();
    assert!(faded(&app), "its parts lie outside B");
}

/// With a component active, a finished sketch of another component is drawn faded, in the colour
/// its bodies fade to; the active component's own sketch keeps its colour. With the design itself
/// active, or with the preference off (the old look), nothing fades (#12896).
#[test]
fn sketches_of_other_components_fade_while_a_component_is_active() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    app.ui.ground_shadow = false;
    app.set_origin_shown(false);
    let a = app.run("component.create", json!({"name": "A"})).unwrap()["component"].as_u64().unwrap();
    let sketch_a = app.run("sketch.create", json!({"plane": "XY", "name": "In A"})).unwrap()["sketch"].as_u64().unwrap();
    app.run("sketch.line", json!({"points": [[0, 0], [10, 0]]})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    app.run("component.activate", json!({"component": 0})).unwrap();
    let b = app.run("component.create", json!({"name": "B"})).unwrap()["component"].as_u64().unwrap();
    let sketch_b = app.run("sketch.create", json!({"plane": "XY", "name": "In B"})).unwrap()["sketch"].as_u64().unwrap();
    app.run("sketch.line", json!({"points": [[0, 20], [10, 20]]})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    assert_eq!(app.session.active_component, b);
    assert!(app.preferences.fade_other_component_sketches, "on by default");

    let faded = |app: &SolveApp, sketch: u64| super::outside_work(app, super::WorkItem::Sketch(sketch));
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
    let finished = super::c4(solidcraft_theme::Tokens::get().sketch_fixed);
    let greyed = super::faded_colour(finished);
    assert_eq!(greyed[..3], finished[..3], "faded keeps the theme's hue");
    assert!(greyed[3] < finished[3], "and is faint");
    // Lines in the finished colour and in the faded one.
    let counts = |app: &SolveApp| {
        let scene = super::build_sketch_scene(app, &super::projection(app, rect));
        let (lines, _) = scene.overlay.as_chunks::<{ crate::gpu::LINE_SIZE }>();
        let count = |c: [u8; 4]| lines.iter().filter(|line| line_color(&scene, *line) == c).count();
        (count(finished), count(greyed))
    };

    assert!(faded(&app, sketch_a) && !faded(&app, sketch_b));
    let (full, faint) = counts(&app);
    assert!(full > 0 && faint > 0, "B's sketch in its colour, A's faded: {full} and {faint}");

    let projection = super::projection(&app, rect);
    let key = super::sketch_scene_key(&app, &projection);
    crate::prefs::set(&mut app, &json!({"fade_other_component_sketches": false})).unwrap();
    assert_ne!(super::sketch_scene_key(&app, &projection), key, "changing the preference rebuilds the sketch scene");
    assert!(!faded(&app, sketch_a));
    assert_eq!(counts(&app), (full + faint, 0), "off: every sketch in its own colour, as before");
    crate::prefs::set(&mut app, &json!({"fade_other_component_sketches": true})).unwrap();

    app.run("component.activate", json!({"component": a})).unwrap();
    assert!(!faded(&app, sketch_a) && faded(&app, sketch_b), "the fade follows the active component");

    app.run("component.activate", json!({"component": 0})).unwrap();
    assert!(!faded(&app, sketch_a) && !faded(&app, sketch_b));
    assert_eq!(counts(&app), (full + faint, 0), "with the design itself active nothing fades");
}

/// A finished sketch of nothing but points fades with its component too: with B active, the
/// points of A's sketch are drawn in the faded sketch colour and B's in full; with the preference
/// off, or the design itself active, every point keeps the sketch colour (#12896 review).
#[test]
fn standalone_points_of_other_components_fade_while_a_component_is_active() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    let a = app.run("component.create", json!({"name": "A"})).unwrap()["component"].as_u64().unwrap();
    let sketch_a = app.run("sketch.create", json!({"plane": "XY", "name": "Points in A"})).unwrap()["sketch"].as_u64().unwrap();
    app.run("sketch.point", json!({"point": [5, 4]})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    app.run("component.activate", json!({"component": 0})).unwrap();
    let b = app.run("component.create", json!({"name": "B"})).unwrap()["component"].as_u64().unwrap();
    let sketch_b = app.run("sketch.create", json!({"plane": "XY", "name": "Points in B"})).unwrap()["sketch"].as_u64().unwrap();
    app.run("sketch.point", json!({"point": [5, 24]})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    assert_eq!(app.session.active_component, b);

    let points = super::standalone_sketch_points(&app);
    for sketch in [sketch_a, sketch_b] {
        assert_eq!(points.iter().filter(|(s, _)| *s == sketch).count(), 1, "one point per sketch: {points:?}");
    }
    let full = solidcraft_theme::Tokens::get().sketch;
    let faint = super::faded_colour(super::c4(full));
    let colour = |app: &SolveApp, sketch: u64| super::standalone_point_colour(app, sketch);
    assert_eq!(colour(&app, sketch_a), faint, "A's point fades");
    assert_eq!(colour(&app, sketch_b), super::c4(full), "B's point keeps the sketch colour");

    crate::prefs::set(&mut app, &json!({"fade_other_component_sketches": false})).unwrap();
    assert_eq!(colour(&app, sketch_a), super::c4(full), "off: as before");
    crate::prefs::set(&mut app, &json!({"fade_other_component_sketches": true})).unwrap();

    app.run("component.activate", json!({"component": a})).unwrap();
    assert_eq!((colour(&app, sketch_a), colour(&app, sketch_b)), (super::c4(full), faint), "the fade follows the active component");
    app.run("component.activate", json!({"component": 0})).unwrap();
    assert_eq!((colour(&app, sketch_a), colour(&app, sketch_b)), (super::c4(full), super::c4(full)));
}

/// Drawing on another component's body keeps that body lit (#12896, #27654). While a sketch of
/// the active component is edited on a face of B's box, the box is not faded, though it lies
/// outside the active component. After the sketch is finished it stays lit while that sketch is
/// still drawn: the sketch fill is see-through, so a faded face under it would make the sketch
/// look faded. Hiding the sketch lets the box fade with the rest of B.
#[test]
fn the_body_a_sketch_is_drawn_on_stays_lit_while_the_sketch_is_edited() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    app.run("component.create", json!({"name": "B"})).unwrap();
    app.run("solid.box", json!({"length": 20, "width": 20, "height": 10, "body_name": "Base"})).unwrap();
    app.run("component.activate", json!({"component": 0})).unwrap();
    let a = app.run("component.create", json!({"name": "A"})).unwrap()["component"].as_u64().unwrap();
    assert_eq!(app.session.active_component, a);
    let base = |app: &SolveApp| {
        let world = app.session.world_state().unwrap();
        let body = world.bodies.iter().find(|b| b.name == "Base").cloned().expect("B's box");
        super::body_faded(app, &body, &super::active_body_names(app))
    };
    assert!(base(&app), "B's box lies outside the active component A");

    let sketch = app.run("sketch.create", json!({"plane": {"face": [10, 10, 10]}, "name": "On B", "project_edges": false})).unwrap()["sketch"]
        .as_u64()
        .unwrap();
    assert_eq!(crate::sketch_view::active_sketch(&app), Some(sketch));
    assert!(!base(&app), "the body being drawn on stays lit");
    assert!(!super::outside_work(&app, super::WorkItem::Sketch(sketch)), "and so does the sketch being edited");

    app.run("sketch.rectangle.two_point", json!({"p0": [2, 2], "p1": [8, 8]})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    assert!(!base(&app), "finished, the box the sketch sits on stays lit so the profile does not look faded");
    assert!(!super::outside_work(&app, super::WorkItem::Sketch(sketch)), "A's own sketch never fades while A is active");
    let body = app.session.world_state().unwrap().bodies.iter().find(|b| b.name == "Base").cloned().expect("B's box");
    assert!(
        super::body_out_of_scope(&app, &body, &super::active_body_names(&app)),
        "a click or a drag still leaves the other part's box out of the selection"
    );
    let index = app.session.doc.feature_index(sketch).expect("the sketch is in the history");
    app.run("timeline.roll_to", json!({"position": index})).unwrap();
    assert!(base(&app), "rolled back before the sketch, the box fades because the sketch is not drawn");
    app.run("timeline.roll_to", json!({})).unwrap();
    assert!(!base(&app), "moving the history forward shows the sketch and lights the box again");
    app.session.visibility.hidden_sketches.push(sketch);
    assert!(base(&app), "hiding the sketch lets B's box fade again");
}

/// With two placements of B, drawing on the second one's box keeps that box lit and leaves the
/// first placement's box faded: the host is the placement the sketch sits on, not every body
/// with its definition name (#12896 review).
#[test]
fn only_the_placement_a_sketch_is_drawn_on_stays_lit() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    let b = app.run("component.create", json!({"name": "B"})).unwrap()["component"].as_u64().unwrap();
    app.run("solid.box", json!({"length": 20, "width": 20, "height": 10, "body_name": "Base"})).unwrap();
    app.run("component.activate", json!({"component": 0})).unwrap();
    app.run("occurrence.copy", json!({"component": b, "translate": [40, 0, 0]})).unwrap();
    app.run("component.create", json!({"name": "A"})).unwrap();
    // B's two boxes, the first at x 0..20 and the copy at x 40..60, each faded or not.
    let boxes = |app: &SolveApp| {
        let world = app.session.world_state().unwrap();
        let active = super::active_body_names(app);
        let mut found: Vec<(f64, bool)> = world
            .bodies
            .iter()
            .filter(|body| body.definition_name() == "Base")
            .map(|body| (body.mesh_bounds().min.x, super::body_faded(app, body, &active)))
            .collect();
        found.sort_by(|l, r| l.0.total_cmp(&r.0));
        found.into_iter().map(|(_, faded)| faded).collect::<Vec<_>>()
    };
    assert_eq!(boxes(&app), [true, true], "both of B's boxes lie outside the active component A");

    app.run("sketch.create", json!({"plane": {"face": [50, 10, 10]}, "name": "On the copy", "project_edges": false})).unwrap();
    assert_eq!(boxes(&app), [true, false], "only the copy being drawn on is lit");
    app.run("sketch.rectangle.two_point", json!({"p0": [2, 2], "p1": [8, 8]})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    assert_eq!(boxes(&app), [true, false], "the finished sketch keeps only its own copy lit");
}

#[test]
fn placed_step_body_uses_imported_opacity_until_a_design_look_overrides_it() {
    let body = kernel::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0))
        .unwrap()
        .with_color(Some([0.2, 0.6, 0.8]))
        .with_paint(Some(kernel::Paint { opacity: 0.4, faces: Vec::new(), name: None, layer: None }));
    let step =
        kernel::step_export_bodies(&[kernel::ExportBody { name: "Imported glass".into(), body: &body, color: body.color() }], &Default::default())
            .unwrap();
    let mut document = doc::Document::default();
    let component = document.add_component(Some("Imported part"), 0).unwrap();
    let feature = document
        .add_feature(
            doc::FeatureKind::Import {
                file: "glass.step".into(),
                step: step.into(),
                components: Vec::new(),
                skip: Vec::new(),
                records: None,
                body_index: None,
            },
            None,
        )
        .unwrap();
    document.features.iter_mut().find(|f| f.id == feature).unwrap().component = component;
    let mut session = solidcraft_engine_app::session_new(document);
    let source = session.model.state().bodies[0].name.clone();
    assert!((session.doc.model_body_opacity(&session.model.state().bodies[0]) - 0.4).abs() < 1e-6);
    session.execute("occurrence.copy", &json!({"component":component,"translate":[30,0,0]})).unwrap();
    let mut app = SolveApp::new(session, Services::default());
    app.ui.ground_shadow = false;
    app.set_origin_shown(false);
    let placed = app.session.world_state().unwrap().bodies.iter().find(|b| b.name != source).unwrap().name.clone();
    app.session.selection = vec![solidcraft_engine::Sel::Body { name: placed }];
    app.start("appearance.assign");
    let crate::dialogs::Kind::Appearance(appearance) = &app.dialog.as_ref().unwrap().kind else { panic!("appearance dialog") };
    assert!((appearance.opacity - 0.4).abs() < 1e-6);
    assert_eq!(appearance.color, [51, 153, 204]);
    crate::dialogs::cancel(&mut app);
    let scene = build_scene(&app).merged();
    assert!(!scene.glass.is_empty());
    assert!(
        scene.tris.is_empty(),
        "opaque triangles {}, bodies {:?}",
        scene.tris.len(),
        app.session.world_state().unwrap().bodies.iter().map(|b| (&b.name, b.body.paint(), &b.imported)).collect::<Vec<_>>()
    );
    let (vertices, remainder) = scene.glass.as_chunks::<{ crate::gpu::TRI_SIZE }>();
    assert!(remainder.is_empty());
    assert!(vertices.iter().all(|v| vertex_color(&scene, v)[3] == 102));
    app.run("appearance.assign", json!({"bodies":[source],"color":"#336699","opacity":0.7})).unwrap();
    let scene = build_scene(&app).merged();
    let (vertices, remainder) = scene.glass.as_chunks::<{ crate::gpu::TRI_SIZE }>();
    assert!(remainder.is_empty());
    assert!(vertices.iter().all(|v| vertex_color(&scene, v)[3] == 179));
    app.run("appearance.assign", json!({"bodies":[source]})).unwrap();
    let scene = build_scene(&app).merged();
    let (vertices, remainder) = scene.glass.as_chunks::<{ crate::gpu::TRI_SIZE }>();
    assert!(remainder.is_empty());
    assert!(vertices.iter().all(|v| vertex_color(&scene, v)[3] == 102));
}

/// The colour of a built triangle vertex: its palette index resolves through the scene.
fn vertex_color(scene: &crate::gpu::GpuScene, v: &[u8]) -> [u8; 4] {
    let index = v.get(24..28).and_then(|b| b.try_into().ok()).map_or(0, u32::from_le_bytes);
    scene.palette.get(crate::gpu::PaletteIndex(index)).unwrap_or([0; 4])
}

/// The colour of a line record: its palette index resolves through the scene.
fn line_color(scene: &crate::gpu::GpuScene, line: &[u8]) -> [u8; 4] {
    let index = line.get(24..28).and_then(|b| b.try_into().ok()).map_or(0, u32::from_le_bytes);
    scene.palette.get(crate::gpu::PaletteIndex(index)).unwrap_or([0; 4])
}

#[test]
fn projected_centerline_has_the_same_dashes_and_dots_as_a_drawn_centerline() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    app.run("sketch.create", json!({"plane":"XY","name":"Guide"})).unwrap();
    app.run("sketch.line", json!({"points":[[0,0],[40,0]],"ids":["guide"]})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    app.run("sketch.create", json!({"plane":"XY","offset":5})).unwrap();
    let linked = app.run("sketch.project", json!({"refs":[{"sketch":"Guide","curve":"guide"}]})).unwrap()["links"][0]["curves"][0].clone();
    app.run("sketch.line", json!({"points":[[0,10],[40,10]],"ids":["drawn"],"infer":false})).unwrap();
    app.run("sketch.centerline", json!({"curves":[linked,"drawn"],"value":true})).unwrap();

    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
    let scene = super::build_sketch_scene(&app, &super::projection(&app, rect));
    // Both lines span the same x coordinates. Compare the start and end of every painted stroke.
    let spans = |color| {
        scene
            .overlay
            .as_chunks::<{ crate::gpu::LINE_SIZE }>()
            .0
            .iter()
            .filter(|line| line_color(&scene, &line[..]) == super::c4(color))
            .map(|line| (f32::from_le_bytes(line[0..4].try_into().unwrap()), f32::from_le_bytes(line[12..16].try_into().unwrap())))
            .collect::<Vec<_>>()
    };
    let tokens = solidcraft_theme::Tokens::get();
    let drawn = spans(tokens.sketch_centerline);
    assert!(drawn.len() >= 2 && drawn[0].1 - drawn[0].0 > drawn[1].1 - drawn[1].0, "expected a dash followed by a dot: {drawn:?}");
    assert_eq!(spans(tokens.sketch_projected), drawn);
}

/// The first vertex's palette index and its colour.
fn first_vertex(scene: &crate::gpu::GpuScene, vertices: &[u8]) -> (u32, Option<[u8; 4]>) {
    let index = vertices.get(24..28).and_then(|b| b.try_into().ok()).map_or(0, u32::from_le_bytes);
    (index, scene.palette.get(crate::gpu::PaletteIndex(index)))
}

#[test]
fn selection_does_not_rebuild_the_model_scene() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.ui.ground_shadow = false;
    h.app.set_origin_shown(false);
    // Refinement follows the wall clock and changes the scene once the camera has rested
    // (`camera_rested`): this checks what a selection changes, against fixed display geometry.
    h.app.viewport.suspend_refinement = true;
    h.app.run("solid.box", json!({"length": 20, "width": 15, "height": 10})).unwrap();
    h.app.viewport.gpu =
        Some(super::GpuTarget { format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm, depth: None, samples: 1, tess: false, oit: false, edges: false });
    h.frame();
    let key = h.app.viewport.key;
    let highlight = h.app.viewport.hl_key;
    // Clear the scene the first frame uploaded; an untouched model must not upload another.
    let _ = h.app.viewport.slot.lock().unwrap().take();
    let name = h.app.session.world_state().unwrap().bodies[0].name.clone();
    h.app.session.selection = vec![solidcraft_engine::Sel::Body { name }];
    camera_rested(&mut h.app);
    h.frame();
    assert_eq!(h.app.viewport.key, key, "a selection does not change the model scene key");
    assert!(h.app.viewport.slot.lock().unwrap().is_none(), "and does not rebuild it");
    assert_ne!(h.app.viewport.hl_key, highlight, "the highlight scene does rebuild");
}

/// What a busy test run does between two frames: the camera has stood still for longer than
/// display refinement waits ([`super::REFINE_STILL_MS`] of wall time), so the next frame chooses
/// the bodies' refinements and edge steps, which change the model scene's key.
fn camera_rested(app: &mut SolveApp) {
    app.viewport.lod_rest.moved_at -= super::REFINE_STILL_MS + 1.0;
}

/// The model and highlight scenes follow the display quality this window draws at, not the
/// process-wide level: another window in the process (every other test's, on a busy test run)
/// setting its own level inside this window's frame rebuilt the scenes with nothing changed here.
#[test]
fn scene_keys_follow_this_windows_display_quality_while_another_window_draws_at_its_own() {
    use solidcraft_engine::doc::display_quality::DisplayQuality;
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.ui.ground_shadow = false;
    h.app.set_origin_shown(false);
    h.app.run("solid.box", json!({"length": 20, "width": 15, "height": 10})).unwrap();
    h.app.viewport.gpu =
        Some(super::GpuTarget { format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm, depth: None, samples: 1, tess: true, oit: false, edges: false });
    // Only the display quality changes the keys here, not the wall clock (see `camera_rested`).
    h.app.viewport.suspend_refinement = true;
    h.frame();
    let keys = |h: &crate::scenario::Harness| (h.app.viewport.key, h.app.viewport.hl_key);
    let before = keys(&h);
    let _ = h.app.viewport.slot.lock().unwrap().take();
    {
        let _other = crate::dialogs::other_window_draws_at(DisplayQuality::Fine);
        h.frame();
    }
    assert_eq!(keys(&h), before, "another window's display quality does not change this window's scene keys");
    assert!(h.app.viewport.slot.lock().unwrap().is_none(), "and does not rebuild the model scene");
    // This window's own quality still does.
    h.app.preferences.display_quality = "fine".into();
    {
        let _other = crate::dialogs::other_window_draws_at(DisplayQuality::Normal);
        h.frame();
    }
    assert_ne!(keys(&h).0, before.0, "this window's display quality rebuilds its model scene");
    assert_ne!(keys(&h).1, before.1, "and its highlight scene");
}

/// Isocurve Analysis draws its curves at the display quality this window draws at, as the scene
/// key says (#152): another window in the process setting its own level changed how finely the
/// curves were drawn with the key unchanged, so a cached scene and a rebuilt one disagreed.
#[test]
fn isocurves_are_drawn_at_this_windows_display_quality_while_another_window_draws_at_its_own() {
    use solidcraft_engine::doc::display_quality::{DisplayQuality, current, set_current};
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.viewport.suspend_refinement = true;
    h.app.preferences.display_quality = "coarse".into();
    h.app.run("solid.cylinder", json!({"radius": 10, "height": 30})).unwrap();
    h.app.run("inspect.isocurve", json!({"faces": [[10, 0, 15]]})).unwrap();
    h.frame();
    assert_eq!(crate::prefs::drawn_quality(&h.app), DisplayQuality::Coarse);
    let segments = |app: &SolveApp| {
        let mut scene = crate::gpu::GpuScene::default();
        super::isocurves(&mut scene, app);
        scene.lines.len() / crate::gpu::LINE_SIZE
    };
    let (before, key) = (segments(&h.app), super::scene_key(&h.app));
    assert!(before > 0, "the cylinder's side shows its isocurves");
    let level = current();
    let other = crate::dialogs::other_window_draws_at(DisplayQuality::Ultra);
    crate::dialogs::another_window_sets_quality();
    let after = segments(&h.app);
    let key_after = super::scene_key(&h.app);
    drop(other);
    set_current(level);
    assert_eq!(key_after, key, "another window's display quality does not change this window's scene key");
    assert_eq!(after, before, "nor how finely this window draws its isocurves");
}

#[test]
fn an_appearance_edit_resolves_only_the_bodies_it_changes() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    app.ui.ground_shadow = false;
    app.set_origin_shown(false);
    app.run("solid.box", json!({"length": 20, "width": 15, "height": 10, "body_name": "A"})).unwrap();
    app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [40, 0, 0], "body_name": "B"})).unwrap();
    let _ = build_scene(&app);
    let before = app.viewport.appearance_resolves.load(std::sync::atomic::Ordering::Relaxed);
    app.run("appearance.assign", json!({"bodies": ["A"], "color": "#336699"})).unwrap();
    let _ = build_scene(&app);
    let after = app.viewport.appearance_resolves.load(std::sync::atomic::Ordering::Relaxed);
    assert_eq!(after.saturating_sub(before), 1, "only the body whose look changed is resolved again");
}

/// Component Colors can mark the bore separately from the stock. Editing a mark or hiding
/// it with one body colour must update the cached palette even when the geometry is unchanged.
#[test]
fn feature_colours_follow_the_cut_in_the_view_and_on_hover() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    app.run("solid.box", json!({"length":20,"width":20,"height":10,"body_name":"Plate"})).unwrap();
    app.run("appearance.assign", json!({"bodies":["Plate"],"color":"#335577"})).unwrap();
    let cut = app.run("solid.cylinder", json!({"base":[10,10,-1],"radius":3,"height":12,"operation":"cut"})).unwrap()["feature"].clone();
    app.run("select.clear", json!({})).unwrap();
    let state = app.session.world_state().unwrap();
    let plate = state.body("Plate").unwrap();
    let wall = doc::appearance::one_face_at(plate, Vec3::new(10.0, 13.0, 5.0)).unwrap();
    let top = doc::appearance::one_face_at(plate, Vec3::new(3.0, 3.0, 10.0)).unwrap();
    let colours = |app: &SolveApp| {
        let scene = build_scene(app);
        let slots = app.viewport.palette.lock().unwrap().slots("Plate").unwrap();
        [wall, top].map(|face| scene.palette.get(slots.face(face)).unwrap())
    };
    let grey = [120, 120, 120, 255];
    app.run("appearance.identification_color", json!({"body":"Plate","color":[120,120,120]})).unwrap();
    assert_eq!(colours(&app), [grey, grey]);
    app.run("appearance.identification_color", json!({"feature":cut,"color":[200,20,20]})).unwrap();
    assert_eq!(colours(&app), [[200, 20, 20, 255], grey]);
    app.run("appearance.identification_color", json!({"feature":cut,"color":[240,80,40]})).unwrap();
    let orange = [240, 80, 40, 255];
    assert_eq!(colours(&app), [orange, grey]);
    app.viewport.hover = Some(super::Hit::Face { body: "Plate".into(), index: wall, point: Vec3::new(10.0, 13.0, 5.0) });
    let highlight = super::build_highlight(&app);
    let slot = app.viewport.palette.lock().unwrap().slots("Plate").unwrap().face(wall);
    assert!(!highlight.hover_faces.is_empty());
    assert_eq!(highlight.palette.get(slot), Some(orange));
    app.viewport.hover = None;
    for (uniform, expected) in [(true, grey), (false, orange)] {
        app.run("appearance.identification_color", json!({"body":"Plate","color":[120,120,120],"uniform":uniform})).unwrap();
        assert_eq!(colours(&app), [expected, grey]);
    }
    app.run("inspect.colored_components", json!({"enabled":false})).unwrap();
    assert_eq!(colours(&app), [[51, 85, 119, 255]; 2]);
}

/// #45740: marking the tool of a Combine, or the Combine, repaints the plate it cut though neither
/// the plate's geometry nor its own colour changes.
#[test]
fn a_cut_by_a_marked_body_repaints_with_the_tool_s_and_the_combine_s_mark() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    app.run("solid.box", json!({"length":40,"width":30,"height":10,"body_name":"Plate"})).unwrap();
    app.run("solid.box", json!({"length":12,"width":10,"height":10,"corner":[10,10,5],"body_name":"Tool"})).unwrap();
    let cut = app.run("solid.combine", json!({"operation":"cut","target":"Plate","tools":["Tool"],"keep_tools":true})).unwrap()["feature"].clone();
    app.run("select.clear", json!({})).unwrap();
    app.run("inspect.colored_components", json!({"enabled":true,"keep_original":false})).unwrap();
    let state = app.session.world_state().unwrap();
    let plate = state.body("Plate").unwrap();
    let floor = doc::appearance::one_face_at(plate, Vec3::new(16.0, 15.0, 5.0)).unwrap();
    let top = doc::appearance::one_face_at(plate, Vec3::new(3.0, 3.0, 10.0)).unwrap();
    let colours = |app: &SolveApp| {
        let scene = build_scene(app);
        let slots = app.viewport.palette.lock().unwrap().slots("Plate").unwrap();
        [floor, top].map(|face| scene.palette.get(slots.face(face)).unwrap())
    };
    let [_, plain] = colours(&app);
    let (red, blue) = ([224, 32, 64, 255], [0, 96, 192, 255]);
    app.run("appearance.identification_color", json!({"feature":cut,"color":"#E02040"})).unwrap();
    assert_eq!(colours(&app), [red, plain]);
    app.run("appearance.identification_color", json!({"feature":cut})).unwrap();
    assert_eq!(colours(&app), [plain, plain]);
    app.run("appearance.identification_color", json!({"body":"Tool","color":"#0060C0"})).unwrap();
    assert_eq!(colours(&app), [blue, plain]);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(colours(&app), [plain, plain]);
}

/// #45740: a body marked red in its menu goes into a Combine as the tool and as the target: its
/// faces stay red in the window, and the other body's keep the look they had.
#[test]
fn a_red_body_s_faces_stay_red_in_a_combine_either_way() {
    use crate::context_menu::{Target, entries, run_item};
    for (target, tool) in [("Plate", "Tool"), ("Tool", "Plate")] {
        let mut app = SolveApp::new(Session::default(), Services::default());
        app.run("solid.box", json!({"length":40,"width":30,"height":10,"body_name":"Plate"})).unwrap();
        app.run("solid.box", json!({"length":12,"width":10,"height":10,"corner":[10,10,5],"operation":"new_body","body_name":"Tool"})).unwrap();
        app.run("appearance.assign", json!({"bodies":["Plate","Tool"],"color":"#2244cc"})).unwrap();
        app.run("select.clear", json!({})).unwrap();
        let menu = entries(&app, &Target::Body { name: "Tool".into() }).into_iter().find(|i| i.id == "appearance.identification_color").unwrap();
        let red = menu.children.iter().find(|i| i.label == "#E65C5C").unwrap().clone();
        run_item(&mut app, &red, egui::Pos2::ZERO);
        app.run("solid.combine", json!({"operation":"join","target":target,"tools":[tool]})).unwrap();
        app.run("select.clear", json!({})).unwrap();
        let state = app.session.world_state().unwrap();
        let body = state.body(target).unwrap();
        assert_eq!(app.session.doc.identification_marks(body).body, None, "{target}: the mark covers part of the body");
        let colours = |app: &SolveApp| {
            let scene = build_scene(app);
            let slots = app.viewport.palette.lock().unwrap().slots(target).unwrap();
            // The tool's top and one side of it, then the plate's top and underside.
            [[16.0, 15.0, 15.0], [10.0, 15.0, 12.0], [3.0, 3.0, 10.0], [3.0, 3.0, 0.0]].map(|[x, y, z]| {
                let face = doc::appearance::one_face_at(body, Vec3::new(x, y, z)).unwrap();
                scene.palette.get(slots.face(face)).unwrap()
            })
        };
        let (red, own) = ([0xE6, 0x5C, 0x5C, 255], [0x22, 0x44, 0xCC, 255]);
        assert_eq!(colours(&app), [red, red, own, own], "into {target}");
        app.run("inspect.colored_components", json!({"clear":true})).unwrap();
        assert_eq!(colours(&app), [own; 4], "into {target}");
        app.run("inspect.colored_components", json!({"enabled":true})).unwrap();
        assert_eq!(colours(&app), [red, red, own, own], "into {target}");
    }
}

/// #45740: beside identification colours the window draws everything unmarked as it does without
/// Component Colors: its colour, face colours, finish and transparency.
#[test]
fn unmarked_bodies_keep_their_look_beside_identification_colors() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    app.ui.ground_shadow = false;
    app.set_origin_shown(false);
    app.run("solid.box", json!({"length":20,"width":20,"height":10,"body_name":"Plate"})).unwrap();
    let metal = json!({"metallic":1.0,"roughness":0.3,"dielectric_ior":1.5});
    app.run("appearance.assign", json!({"bodies":["Plate"],"color":"#335577","pbr":metal})).unwrap();
    let cut = app.run("solid.cylinder", json!({"base":[10,10,-1],"radius":3,"height":12,"operation":"cut"})).unwrap()["feature"].clone();
    app.run("solid.box", json!({"corner":[40,0,0],"length":20,"width":20,"height":10,"operation":"new_body","body_name":"Guard"})).unwrap();
    app.run("appearance.assign", json!({"bodies":["Guard"],"color":"#2244cc","opacity":0.4})).unwrap();
    app.run("appearance.assign", json!({"faces":[[50,10,10]],"color":"#cc3344"})).unwrap();
    app.run("select.clear", json!({})).unwrap();
    let state = app.session.world_state().unwrap();
    let look = |app: &SolveApp, name: &str| {
        let resolved = super::resolve_appearance(app, &app.session.doc, state.body(name).unwrap());
        let mut faces: Vec<_> = resolved.face_looks.iter().map(|(f, l)| (*f, l.color, l.opacity.to_bits())).collect();
        faces.sort_unstable();
        (resolved.component, resolved.body, resolved.opacity.to_bits(), resolved.pbr.is_some(), faces)
    };
    let (plate, guard) = (look(&app, "Plate"), look(&app, "Guard"));
    app.run("appearance.identification_color", json!({"feature":cut,"color":[200,20,20]})).unwrap();
    assert_eq!(look(&app, "Guard"), guard);
    let marked = look(&app, "Plate");
    assert_eq!((marked.0, marked.1, marked.2, marked.3), (plate.0, plate.1, plate.2, plate.3), "the finish of the unmarked faces");
    assert_eq!(marked.4.iter().map(|f| f.1).collect::<Vec<_>>(), [[200, 20, 20]], "the hole's wall alone");

    // The cached looks follow a mark that has the very colour the palette gives.
    let cached = |app: &SolveApp| super::cached_appearance(app, &app.session.doc, state.body("Guard").unwrap()).component;
    assert_eq!(cached(&app), None);
    let automatic = app.session.doc.component_identification_color(0);
    app.run("appearance.identification_color", json!({"body":"Guard","color":automatic})).unwrap();
    assert_eq!(cached(&app), Some(egui::Color32::from_rgb(automatic[0], automatic[1], automatic[2])));
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(cached(&app), None);
    let key = super::scene_key(&app);
    app.run("inspect.colored_components", json!({"keep_original":false})).unwrap();
    assert_ne!(super::scene_key(&app), key);
    assert!(look(&app, "Guard").0.is_some(), "the automatic colours by choice");
    app.run("inspect.colored_components", json!({"enabled":false,"keep_original":true})).unwrap();
    assert_eq!((look(&app, "Plate"), look(&app, "Guard")), (plate, guard));
}

#[test]
fn hovering_and_clearing_selection_reuses_the_cached_face_appearances() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    app.ui.ground_shadow = false;
    app.set_origin_shown(false);
    app.run("solid.box", json!({"length": 20, "width": 15, "height": 10, "body_name": "Part"})).unwrap();
    app.run("appearance.assign", json!({"faces": [[10, 7.5, 10]], "color": "#cc3344"})).unwrap();
    let _ = build_scene(&app);
    let resolved = app.viewport.appearance_resolves.load(std::sync::atomic::Ordering::Relaxed);
    for index in 0..6 {
        app.viewport.hover = Some(super::Hit::Face { body: "Part".into(), index, point: Vec3::new(10.0, 7.5, 10.0) });
        let _ = super::build_highlight(&app);
    }
    app.run("select.set", json!({"items": [{"type": "face", "body": "Part", "index": 0}]})).unwrap();
    let _ = super::build_highlight(&app);
    app.run("select.clear", json!({})).unwrap();
    app.viewport.hover = None;
    let _ = super::build_highlight(&app);
    assert_eq!(
        app.viewport.appearance_resolves.load(std::sync::atomic::Ordering::Relaxed),
        resolved,
        "hovering faces and clearing selection must not resolve appearances again",
    );
}

#[test]
fn a_colour_edit_reuses_every_block_vertex() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    app.ui.ground_shadow = false;
    app.set_origin_shown(false);
    app.run("solid.box", json!({"length": 20, "width": 15, "height": 10})).unwrap();
    let name = app.session.world_state().unwrap().bodies[0].name.clone();
    let first = build_scene(&app);
    let block = first.blocks.iter().find(|b| !b.bytes.vertices.is_empty()).expect("the box has a block");
    let (key, vertices) = (block.key, block.bytes.vertices.clone());
    app.run("appearance.assign", json!({"bodies": [name], "color": "#336699"})).unwrap();
    let second = build_scene(&app);
    let block = second.blocks.iter().find(|b| b.key == key).expect("the block comes back");
    assert!(std::sync::Arc::ptr_eq(&vertices, &block.bytes.vertices), "a colour edit must not rebuild a vertex");
    assert_eq!(first_vertex(&second, &block.bytes.vertices).1, Some([51, 102, 153, 255]), "the palette carries the new colour");
}

#[test]
fn a_material_colour_edit_its_undo_and_redo_reach_the_viewport() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    app.ui.ground_shadow = false;
    app.set_origin_shown(false);
    app.run("solid.box", json!({"length": 20, "width": 15, "height": 10})).unwrap();
    let name = crate::open_meshing::session_world(&app.session).bodies[0].name.clone();
    app.run("material.create", json!({"name": "Wood dark", "density_g_cm3": 0.7, "color": "#c8a573"})).unwrap();
    app.run("material.assign", json!({"bodies": [name], "material": "Wood dark"})).unwrap();
    let colour = |app: &SolveApp| {
        let scene = build_scene(app);
        let block = scene.blocks.iter().find(|b| !b.bytes.vertices.is_empty()).expect("the box has a block");
        first_vertex(&scene, &block.bytes.vertices).1
    };
    assert_eq!(colour(&app), Some([0xc8, 0xa5, 0x73, 255]));
    app.run("material.edit", json!({"material": "Wood dark", "color": "#ccb799"})).unwrap();
    assert_eq!(colour(&app), Some([0xcc, 0xb7, 0x99, 255]), "the edited material colour is drawn");
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(colour(&app), Some([0xc8, 0xa5, 0x73, 255]), "undo draws the old colour again");
    app.run("edit.redo", json!({})).unwrap();
    assert_eq!(colour(&app), Some([0xcc, 0xb7, 0x99, 255]), "redo draws the edited colour again");
}

#[test]
fn an_opacity_class_change_keeps_vertices_and_rewrites_only_the_runs() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    app.ui.ground_shadow = false;
    app.set_origin_shown(false);
    app.run("solid.box", json!({"length": 20, "width": 15, "height": 10})).unwrap();
    let name = app.session.world_state().unwrap().bodies[0].name.clone();
    let first = build_scene(&app);
    let block = first.blocks.iter().find(|b| !b.bytes.vertices.is_empty()).expect("the box has a block");
    let (key, bytes) = (block.key, block.bytes.clone());
    app.run("appearance.assign", json!({"bodies": [name], "color": "#336699", "opacity": 0.5})).unwrap();
    let second = build_scene(&app);
    let block = second.blocks.iter().find(|b| b.key == key).expect("the block key is geometry's");
    assert!(std::sync::Arc::ptr_eq(&bytes.vertices, &block.bytes.vertices), "the class change keeps every vertex");
    assert!(!std::sync::Arc::ptr_eq(&bytes.opaque, &block.bytes.opaque), "the opaque runs change");
    assert!(block.bytes.opaque.is_empty() && !block.bytes.glass.is_empty(), "the triangles moved to the glass runs");
    let triangles: u32 = block.bytes.glass.iter().map(|r| r.len() as u32).sum::<u32>() / 3;
    assert_eq!(block.bytes.glass.len(), 1, "one body of one class is one run, drawn with no index buffer");
    // Flat faces are their outline alone: two triangles a face.
    assert_eq!(triangles, 12, "every triangle of the box");
    let vertex = block.bytes.glass.first().map_or(0, |r| r.start) as usize;
    let at = vertex * crate::gpu::TRI_SIZE;
    let colour = first_vertex(&second, block.bytes.vertices.get(at..).unwrap_or_default()).1;
    assert_eq!(colour.map(|c| c[3]), Some(128), "0.5 of 255");
}

/// On the GPU, a colour edit writes palette rows and no geometry, also while the body is
/// see-through (the sorted glass stream of the no-OIT path is kept).
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn appearance_edits_upload_palette_rows_only() {
    const SIZE: u32 = 64;
    let Some(mut frames) = crate::gpu::OffscreenFrames::new(SIZE, false) else {
        eprintln!("skipping: no GPU adapter");
        return;
    };
    let mut app = SolveApp::new(Session::default(), Services::default());
    app.ui.ground_shadow = false;
    app.set_origin_shown(false);
    app.viewport.gpu = Some(crate::gpu::GpuTarget {
        format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm,
        depth: None,
        samples: 1,
        tess: false,
        oit: false,
        edges: false,
    });
    app.run("solid.box", json!({"length": 20, "width": 15, "height": 10})).unwrap();
    app.fit_view();
    let name = app.session.world_state().unwrap().bodies[0].name.clone();
    let highlight: crate::gpu::SceneSlot = std::sync::Arc::new(std::sync::Mutex::new(None));
    let mut key = 0;
    let mut draw = |app: &SolveApp| {
        key += 1;
        let slot: crate::gpu::SceneSlot = std::sync::Arc::new(std::sync::Mutex::new(Some(build_scene(app))));
        frames.frame(crate::scale_tests::view_frame(app, SIZE, (key, &slot), (0, &highlight)));
        frames.uploads()
    };
    let cold = draw(&app);
    assert!(cold.geometry > 0 && cold.palette > 0, "the first scene uploads its geometry and palette: {cold:?}");
    app.run("appearance.assign", json!({"bodies": [&name], "color": "#336699"})).unwrap();
    let colour = draw(&app);
    assert_eq!(colour.geometry, 0, "a colour edit uploads no geometry: {colour:?}");
    assert!(colour.palette > 0, "it writes the palette: {colour:?}");
    app.run("appearance.assign", json!({"bodies": [&name], "color": "#336699", "opacity": 0.5})).unwrap();
    let class = draw(&app);
    assert!(class.geometry <= 12 * 3 * crate::gpu::TRI_SIZE as u64, "a class change uploads at most the sorted glass stream: {class:?}");
    app.run("appearance.assign", json!({"bodies": [&name], "color": "#993366", "opacity": 0.5})).unwrap();
    let glass = draw(&app);
    assert_eq!(glass.geometry, 0, "a see-through body's colour edit uploads no geometry: {glass:?}");
    assert!(glass.palette > 0, "it writes the palette: {glass:?}");
}

/// A part placed many times goes to the GPU once: drawn indirectly, its triangles are uploaded
/// to the indirect draws' buffer alone, not to buffers of their own as well, and its shared
/// edges (where the device draws them) to the edges' buffer; a scene adding a part that fits
/// the buffers' room uploads that part's triangles and edges alone, not again every part before
/// it (a design being opened adds parts at every scene); and the same parts again upload none,
/// nor a highlight lighting a placement's edges. Every placement is drawn each time. Skipped
/// without a GPU adapter.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_placed_parts_triangles_and_edges_are_uploaded_once_and_a_part_added_alone_after() {
    const SIZE: u32 = 64;
    let Some(mut frames) = crate::gpu::OffscreenFrames::new(SIZE, false) else {
        eprintln!("skipping: no GPU adapter");
        return;
    };
    let mut app = SolveApp::new(Session::default(), Services::default());
    app.ui.ground_shadow = false;
    app.set_origin_shown(false);
    app.viewport.gpu = frames.target();
    app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "operation": "new"})).unwrap();
    app.run("solid.cylinder", json!({"radius": 5, "height": 10, "base": [30, 0, 0]})).unwrap();
    app.fit_view();
    // The cylinder first: the buffers made for it have room for half as much again, which the
    // box added after fits in (a part that does not fit makes them again, with every part).
    let meshes: Vec<_> = app.session.model.state().bodies.iter().rev().map(|b| std::sync::Arc::new(crate::gpu::SharedTris::new(&b.mesh()))).collect();
    assert_eq!(meshes.len(), 2, "a cylinder and a box");
    assert!(meshes[1].vertices.len() * 2 < meshes[0].vertices.len(), "the box is the smaller");
    let with_edges = frames.target().is_some_and(|t| t.edges);
    let edges: Vec<_> = app
        .session
        .model
        .state()
        .bodies
        .iter()
        .rev()
        .map(|b| std::sync::Arc::new(solidcraft_viewport_gpu::view::SharedEdges::new(&b.mesh(), |_| true, Vec::new())))
        .collect();
    let edge_bytes = |k: usize| if with_edges { edges[k].levels.iter().map(|(r, _)| r.len() as u64).sum() } else { 0 };
    let bytes = |k: usize| (meshes[k].vertices.len() + meshes[k].indices.len() * 4) as u64 + edge_bytes(k);
    // Each part placed three times, close together (all in view).
    let scene = |parts: usize| {
        let mut sc = crate::gpu::GpuScene::default();
        let red = sc.color([200, 30, 30, 255]);
        for (k, tris) in meshes.iter().take(parts).enumerate() {
            let mut inst = solidcraft_viewport_gpu::view::InstancedMesh {
                key: k as u64 + 1,
                tris: tris.clone(),
                instances: Vec::new(),
                look: solidcraft_viewport_gpu::view::InstanceLook::Opaque,
                levels: Vec::new(),
                closed: true,
                edges: with_edges.then(|| edges[k].clone()),
            };
            for i in 0..3 {
                inst.place([[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.5 * i as f32], [0.0, 0.0, 1.0, 0.0]], red);
            }
            sc.instanced.push(inst);
        }
        sc
    };
    let none: crate::gpu::SceneSlot = std::sync::Arc::new(std::sync::Mutex::new(None));
    let mut key = 0;
    let mut draw = |parts: usize| {
        key += 1;
        let slot: crate::gpu::SceneSlot = std::sync::Arc::new(std::sync::Mutex::new(Some(scene(parts))));
        frames.frame(crate::scale_tests::view_frame(&app, SIZE, (key, &slot), (0, &none)));
        (frames.uploads(), frames.stats().triangles)
    };
    let drawn = |parts: usize| meshes.iter().take(parts).map(|t| 3 * (t.indices.len() as u64 / 3)).sum::<u64>();
    let (one, triangles) = draw(1);
    assert_eq!(one.geometry, bytes(0), "the first part's triangles and edges, once");
    assert_eq!(triangles, drawn(1), "its three placements are drawn");
    let (two, triangles) = draw(2);
    assert_eq!(two.geometry, bytes(1), "the part added alone");
    assert_eq!(triangles, drawn(2), "every placement of both parts is drawn");
    let (again, triangles) = draw(2);
    assert_eq!(again.geometry, 0, "the same parts upload no triangles or edges");
    assert_eq!(triangles, drawn(2), "and are drawn as before");
    // A placement lit (hovered or selected) draws its edges again from the model's segment
    // buffer: the highlight uploads none of them.
    if with_edges {
        let lit = crate::gpu::GpuScene { lit_instanced_edges: scene(1).instanced, ..Default::default() };
        let lit: crate::gpu::SceneSlot = std::sync::Arc::new(std::sync::Mutex::new(Some(lit)));
        frames.frame(crate::scale_tests::view_frame(&app, SIZE, (key, &none), (1, &lit)));
        assert_eq!(frames.highlight_uploads().geometry, 0, "a lit part's edges are the model's");
    }
}

/// #25519: the edges of a closed body say which faces lie beside them, and its edge colour says it
/// is drawn solid, so the shader leaves out the edges it hides. A see-through body's colour does
/// not.
#[test]
fn only_a_solid_bodys_edges_may_be_left_out() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    app.run("solid.box", json!({"length": 100, "width": 100, "height": 1, "corner": [-50, -50, 0], "operation": "new"})).unwrap();
    app.run("solid.cylinder", json!({"radius": 20, "height": 10, "base": [0, 0, -10], "operation": "join"})).unwrap();
    let name = app.session.model.state().bodies[0].name.clone();
    // The model edges' lines: whether each is sided, and whether its colour is a solid body's.
    let lines = |app: &SolveApp| {
        let sc = build_scene(app);
        let word = |l: &[u8], at: usize| u32::from_le_bytes(l[at..at + 4].try_into().unwrap());
        let lines: Vec<(bool, bool)> = sc
            .blocks
            .iter()
            .flat_map(|b| b.bytes.lines.as_chunks::<{ crate::gpu::LINE_SIZE }>().0)
            .map(|l| (word(l, 28) >> 29 == 3, sc.palette.is_solid(crate::gpu::PaletteIndex(word(l, 24)))))
            .collect();
        assert!(lines.len() >= 12, "the body's edges are lines of its block: {}", lines.len());
        lines
    };
    let solid = lines(&app);
    // The boss's far rim has a round face beside it, which can't tell; the plate's and the inner
    // corner can.
    assert!(solid.iter().filter(|(sided, _)| *sided).count() > 12, "{solid:?}");
    assert!(solid.iter().all(|(_, solid)| *solid));
    app.run("appearance.assign", json!({"bodies": [&name], "color": "#336699", "opacity": 0.5})).unwrap();
    assert!(lines(&app).iter().all(|(_, solid)| !solid), "a see-through body");
}

/// The same for a part placed several times, whose copies draw the part's shared edges.
#[test]
fn a_placed_solid_parts_shared_edges_may_be_left_out() {
    let Some(frames) = crate::gpu::OffscreenFrames::new(64, false) else {
        eprintln!("skipping: no GPU adapter");
        return;
    };
    let mut app = SolveApp::new(Session::default(), Services::default());
    app.viewport.gpu = frames.target();
    app.run("component.create", json!({"name": "Part"})).unwrap();
    app.run("solid.box", json!({"length": 100, "width": 100, "height": 1, "corner": [-50, -50, 0], "operation": "new"})).unwrap();
    app.run("solid.cylinder", json!({"radius": 20, "height": 10, "base": [0, 0, -10], "operation": "join"})).unwrap();
    app.run("component.activate", json!({"component": "root"})).unwrap();
    app.run("solid.pattern.rectangular", json!({"components": ["Part"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 110})).unwrap();
    let sc = build_scene(&app);
    let word = |l: &[u8], at: usize| u32::from_le_bytes(l[at..at + 4].try_into().unwrap());
    let mut copies = 0;
    for part in &sc.instanced {
        let Some(edges) = &part.edges else { continue };
        for (level, (records, _)) in edges.levels.iter().enumerate() {
            let flags: Vec<u32> = records.as_chunks::<32>().0.iter().map(|r| word(r, 12)).collect();
            assert!(flags.iter().filter(|f| *f >> 29 == 3).count() >= 8, "level {level}: {flags:x?}");
        }
        for inst in part.instances.as_chunks::<{ crate::gpu::INSTANCE_SIZE }>().0 {
            copies += 1;
            assert!(sc.palette.is_solid(crate::gpu::PaletteIndex(word(inst, 52))), "copy {copies}");
        }
    }
    assert!(copies >= 2 || frames.target().is_none_or(|t| !t.edges), "{copies} copies draw shared edges");
}

/// A body out of the view is left out of its block's draws: two boxes far apart, drawn with
/// both in view and then with the camera on one of them, draw half the triangles. Skipped
/// without a GPU adapter.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn bodies_out_of_the_view_are_not_drawn() {
    const SIZE: u32 = 64;
    let Some(mut frames) = crate::gpu::OffscreenFrames::new(SIZE, false) else {
        eprintln!("skipping: no GPU adapter");
        return;
    };
    let mut app = SolveApp::new(Session::default(), Services::default());
    app.ui.ground_shadow = false;
    app.set_origin_shown(false);
    app.viewport.gpu = frames.target();
    app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "operation": "new"})).unwrap();
    app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [1000, 0, 0], "operation": "new"})).unwrap();
    app.fit_view();
    let scene = build_scene(&app);
    let spans: usize = scene.blocks.iter().map(|b| b.bytes.bodies.len()).sum();
    assert_eq!(spans, 2, "each body's box is kept with its block");
    // Each box's triangles as the mesher made them (12 or more, by kernel), told apart by where
    // they lie: the near box at the origin, the far one 1000 mm along x.
    let triangles = |near: bool| -> u64 {
        let spans = scene.blocks.iter().flat_map(|b| b.bytes.bodies.iter());
        spans.filter(|s| (s.bounds[0][0] < 500.0) == near).map(|s| u64::from(s.vertices.end.saturating_sub(s.vertices.start)) / 3).sum()
    };
    let (near, far) = (triangles(true), triangles(false));
    assert!(near >= 12 && far >= 12, "a box is at least two triangles a side: {near} and {far}");
    let slot: crate::gpu::SceneSlot = std::sync::Arc::new(std::sync::Mutex::new(Some(scene)));
    let none: crate::gpu::SceneSlot = std::sync::Arc::new(std::sync::Mutex::new(None));
    frames.frame(crate::scale_tests::view_frame(&app, SIZE, (1, &slot), (0, &none)));
    let both = frames.stats().triangles;
    assert_eq!(both, near + far, "both boxes in view");
    app.cam.target = cad_values::Vec3::new(5.0, 5.0, 5.0);
    app.cam.distance = 40.0;
    frames.frame(crate::scale_tests::view_frame(&app, SIZE, (1, &slot), (0, &none)));
    assert_eq!(frames.stats().triangles, near, "the far box is not drawn");
    app.fit_view();
    frames.frame(crate::scale_tests::view_frame(&app, SIZE, (1, &slot), (0, &none)));
    assert_eq!(frames.stats().triangles, both, "and drawn again once in view");
}

/// Exercise the live GPU scene slots: a fresh headless render always rebuilds and would hide
/// stale cached geometry. Theme changes must update bytes while retaining the model's mesh.
#[test]
fn theme_switches_refresh_cached_viewport_colours_without_remeshing() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.ui.ground_shadow = false;
    h.app.set_origin_shown(false);
    // Refinement follows the wall clock and changes the scene once the camera has rested
    // (`camera_rested`): this checks what a theme changes, against fixed display geometry.
    h.app.viewport.suspend_refinement = true;
    h.app.run("solid.box", json!({"length": 20, "width": 15, "height": 10})).unwrap();
    h.app.viewport.gpu =
        Some(super::GpuTarget { format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm, depth: None, samples: 1, tess: false, oit: false, edges: false });
    let body = crate::open_meshing::session_world(&h.app.session).bodies[0].name.clone();
    h.app.session.selection = vec![solidcraft_engine::Sel::Body { name: body.clone() }];
    h.frame();
    let revision = h.app.session.revision;
    let mesh = crate::open_meshing::session_world(&h.app.session).bodies[0].cached_mesh().unwrap();
    let mut previous: Option<(u64, u64, u64)> = None;
    for theme in ["dark", "gruvbox-dark", "blueprint", "dark", "light", "solidcraft-95", "cupertino", "light"] {
        let result = h.call("ui.prefs", json!({"theme": theme}));
        assert!(result.get("error").is_none(), "{result}");
        h.frame();
        let keys = (h.app.viewport.key, h.app.viewport.sketch_key, h.app.viewport.hl_key);
        if let Some(old) = previous {
            assert_ne!(keys.0, old.0, "{theme}: model cache");
            assert_ne!(keys.1, old.1, "{theme}: sketch cache");
            assert_ne!(keys.2, old.2, "{theme}: highlight cache");
        }
        previous = Some(keys);
        let scene = h.app.viewport.slot.lock().unwrap().take().expect("new model colours uploaded").merged();
        let (vertices, remainder) = scene.tris.as_chunks::<{ crate::gpu::TRI_SIZE }>();
        assert!(remainder.is_empty() && !vertices.is_empty());
        let colour = super::c4(solidcraft_theme::Tokens::get().body);
        assert!(vertices.iter().all(|v| vertex_color(&scene, v) == colour), "{theme}: stale body colour");
        assert_eq!(h.app.session.revision, revision, "theme changes must not edit the design");
        assert!(std::sync::Arc::ptr_eq(&mesh, &crate::open_meshing::session_world(&h.app.session).bodies[0].cached_mesh().unwrap()));
        camera_rested(&mut h.app);
        h.frame();
        assert_eq!((h.app.viewport.key, h.app.viewport.sketch_key, h.app.viewport.hl_key), keys);
        assert!(h.app.viewport.slot.lock().unwrap().is_none(), "an unchanged theme reuses its scene");
    }
    h.app.run("appearance.assign", json!({"bodies": [body], "color": "#336699"})).unwrap();
    for theme in ["gruvbox-dark", "blueprint", "solidcraft-95"] {
        h.call("ui.prefs", json!({"theme": theme}));
        h.frame();
        let scene = h.app.viewport.slot.lock().unwrap().take().unwrap().merged();
        let (vertices, _) = scene.tris.as_chunks::<{ crate::gpu::TRI_SIZE }>();
        assert!(!vertices.is_empty());
        assert!(vertices.iter().all(|v| vertex_color(&scene, v) == [51, 102, 153, 255]), "{theme}: explicit appearance preserved");
    }
}

#[test]
fn cancelling_theme_preview_restores_viewport_palette_keys() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.call("ui.prefs", json!({"theme": "gruvbox-dark"}));
    h.frame();
    let keys = |app: &SolveApp| (super::scene_key(app), super::highlight_geometry_key(app));
    let before = keys(&h.app);
    h.call("ui.prefs", json!({"open": "Interface"}));
    h.call("ui.prefs", json!({"theme": "blueprint"}));
    h.frame();
    assert_ne!(keys(&h.app), before);
    h.call("ui.prefs", json!({"button": "cancel"}));
    h.frame();
    assert_eq!(keys(&h.app), before);
    // Replacing an imported palette keeps its id and base but still changes geometry colours.
    let custom = |color| json!({"format":"solidcraft-theme/1","name":"Viewport test","base":"dark","colors":{"body":color}});
    h.call("ui.prefs", json!({"theme_import": custom("#abcdef")}));
    h.call("ui.prefs", json!({"theme": "viewport-test"}));
    h.frame();
    let first = keys(&h.app);
    h.call("ui.prefs", json!({"theme_import": custom("#fedcba")}));
    h.frame();
    assert_ne!(keys(&h.app), first);
}

/// The on/off state a screen reader hears for the widget labelled `label`.
fn announced_state(h: &crate::scenario::Harness, label: &str) -> Option<egui::accesskit::Toggled> {
    let tree = h.output.accesskit_update.as_ref().unwrap();
    let row = crate::scenario::rect_of("dropdown:inspect.colored_components").unwrap();
    tree.nodes
        .iter()
        .find(|(_, node)| {
            node.label() == Some(label)
                && node
                    .bounds()
                    .is_some_and(|bounds| row.contains(egui::pos2(((bounds.x0 + bounds.x1) / 2.0) as f32, ((bounds.y0 + bounds.y1) / 2.0) as f32)))
        })
        .and_then(|(_, node)| node.toggled())
}

#[test]
fn inspect_menu_toggles_component_colors_without_a_dialog_and_refreshes_scene() {
    let mut h = crate::scenario::Harness::new();
    h.app.preferences.language = "en".into();
    h.frames(3);
    let command = solidcraft_engine_app::find_command("inspect.colored_components").unwrap();
    let info = command.info(&h.app.session);
    assert_eq!((info.label, info.icon), ("Component Colors", "colored_components"));
    h.step(&json!({"click": {"handle": "tab:INSPECT"}})).unwrap();
    h.frames(2);
    let original_key = super::scene_key(&h.app);
    h.step(&json!({"click": {"handle": "panel:INSPECT:CHECK"}})).unwrap();
    h.frames(2);
    assert!(h.widget("Component Colors").is_some());
    assert!(!crate::toolbar::persistent_pressed(&h.app, "inspect.colored_components"));
    assert_eq!(announced_state(&h, "Component Colors"), Some(egui::accesskit::Toggled::False));
    h.step(&json!({"click": {"handle": "dropdown:inspect.colored_components"}})).unwrap();
    assert!(h.app.session.colored_components.is_some());
    assert!(h.app.dialog.is_none());
    assert_ne!(super::scene_key(&h.app), original_key);
    let info = command.info(&h.app.session);
    assert_eq!((info.label, info.icon), ("Component Colors", "colored_components"));
    h.step(&json!({"click": {"handle": "panel:INSPECT:CHECK"}})).unwrap();
    h.frames(2);
    assert!(h.widget("Component Colors").is_some());
    assert!(crate::toolbar::persistent_pressed(&h.app, "inspect.colored_components"));
    assert_eq!(announced_state(&h, "Component Colors"), Some(egui::accesskit::Toggled::True));
    h.step(&json!({"click": {"handle": "dropdown:inspect.colored_components"}})).unwrap();
    assert!(h.app.session.colored_components.is_none());
    let info = command.info(&h.app.session);
    assert_eq!((info.label, info.icon), ("Component Colors", "colored_components"));
}

/// Every shape the last frame painted in `colour`: point squares, glyph outlines, dimension
/// lines and arrows.
fn painted_in(shapes: &[egui::epaint::ClippedShape], colour: egui::Color32) -> usize {
    fn walk(shape: &egui::Shape, colour: egui::Color32) -> usize {
        let solid = |c: &egui::epaint::ColorMode| matches!(c, egui::epaint::ColorMode::Solid(x) if *x == colour);
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().map(|s| walk(s, colour)).sum(),
            egui::Shape::Rect(r) => usize::from(r.fill == colour || r.stroke.color == colour),
            egui::Shape::Circle(c) => usize::from(c.fill == colour || c.stroke.color == colour),
            egui::Shape::LineSegment { stroke, .. } => usize::from(stroke.color == colour),
            egui::Shape::Path(p) => usize::from(p.fill == colour || solid(&p.stroke.color)),
            _ => 0,
        }
    }
    shapes.iter().map(|s| walk(&s.shape, colour)).sum()
}

#[test]
fn projected_and_lost_point_colours_need_no_option() {
    fn points_in(shapes: &[egui::epaint::ClippedShape], colour: egui::Color32) -> usize {
        fn walk(shape: &egui::Shape, colour: egui::Color32) -> usize {
            match shape {
                egui::Shape::Vec(shapes) => shapes.iter().map(|shape| walk(shape, colour)).sum(),
                egui::Shape::Rect(rect) => usize::from(rect.fill == colour && rect.rect.size() == egui::vec2(5.0, 5.0)),
                _ => 0,
            }
        }
        shapes.iter().map(|shape| walk(&shape.shape, colour)).sum()
    }
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.call(
        "ui.prefs",
        json!({"theme_import":{"format":"solidcraft-theme/1","name":"Projection markers","base":"light",
            "colors":{"sketch_projected":"#12ab34","sketch_lost":"#ef1256","sketch_point":"#ab3412","sketch_point_free":"#3412ab"}}}),
    );
    h.app.run("solid.box", json!({"length":20,"width":20,"height":10})).unwrap();
    let source = h.app.session.doc.features.last().unwrap().id;
    let sketch = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.project", json!({"refs":[{"body":"Body1"}]})).unwrap();
    h.call("ui.view", json!({"view":"top"}));
    h.app.cam.distance = 80.0;
    for lost in [false, true] {
        if lost {
            h.app.run("sketch.finish", json!({})).unwrap();
            h.app.run("timeline.suppress", json!({"feature":source,"suppressed":true})).unwrap();
            h.app.edit_sketch(sketch);
        }
        h.settle();
        let projected = egui::Color32::from_rgb(0x12, 0xab, 0x34);
        let missing = egui::Color32::from_rgb(0xef, 0x12, 0x56);
        let expected = if lost { missing } else { projected };
        assert!(points_in(&h.shapes, expected) >= 4, "lost={lost}: projected corners show their reference status");
        assert_eq!(points_in(&h.shapes, if lost { projected } else { missing }), 0, "lost={lost}: only the current status colour shows");
        let determined = egui::Color32::from_rgb(0xab, 0x34, 0x12);
        let free = egui::Color32::from_rgb(0x34, 0x12, 0xab);
        assert_eq!(
            points_in(&h.shapes, determined) + points_in(&h.shapes, free),
            0,
            "lost={lost}: linked points no longer use the determined or free colours"
        );
    }
}

#[test]
fn conflicting_curves_points_glyphs_and_dimensions_take_the_conflict_colour_until_the_conflict_is_gone() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    // A conflict colour nothing else in a sketch uses: every line and shape in it is a conflict's.
    let marker = egui::Color32::from_rgb(0x12, 0xab, 0x34);
    h.call(
        "ui.prefs",
        json!({"theme_import": {"format":"solidcraft-theme/1","name":"Conflict marker","base":"light","colors":{"sketch_conflict":"#12ab34"}}}),
    );
    h.frame();
    assert_eq!(solidcraft_theme::Tokens::get().sketch_conflict, marker);
    // `w` places a guide line; a second sketch ends a 12 mm line on it. Moving the guide out of
    // reach makes the second sketch's constraints conflict (#7244).
    let app = &mut h.app;
    app.run("parameters.add", json!({"name": "w", "expression": "10 mm"})).unwrap();
    app.run("sketch.create", json!({"plane": "XY", "name": "Guide"})).unwrap();
    app.run("sketch.line", json!({"points": [[10, -30], [10, 30]], "ids": ["guide"], "connect": false})).unwrap();
    app.run("sketch.constraint.horizontal_vertical", json!({"line": "guide", "mode": "vertical"})).unwrap();
    app.run("sketch.dimension", json!({"entities": ["origin", "guide.start"], "type": "horizontal", "value": "w"})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    let reach = app.run("sketch.create", json!({"plane": "XY", "name": "Reach"})).unwrap()["sketch"].as_u64().unwrap();
    let projected = app.run("sketch.project", json!({"refs": [{"sketch": "Guide", "curve": "guide"}]})).unwrap()["links"][0]["curves"][0]
        .as_str()
        .unwrap()
        .to_string();
    let line = app.run("sketch.line", json!({"points": [[0, 0], [10, -(44.0_f64).sqrt()]]})).unwrap()["curves"][0].as_str().unwrap().to_string();
    app.run("sketch.dimension", json!({"entities": [line], "value": 12})).unwrap();
    app.run("sketch.constraint.coincident", json!({"a": format!("{line}.end"), "b": projected})).unwrap();
    // A second, unrelated line: never part of the conflict.
    let other = app.run("sketch.line", json!({"points": [[-20, 5], [-5, 5]]})).unwrap()["curves"][0].as_str().unwrap().to_string();
    app.run("sketch.finish", json!({})).unwrap();
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
    let conflict_lines = |app: &SolveApp| {
        let scene = super::build_sketch_scene(app, &super::projection(app, rect));
        let (lines, _) = scene.overlay.as_chunks::<{ crate::gpu::LINE_SIZE }>();
        // A line names its colour by palette index (bytes 24..28).
        lines
            .iter()
            .filter_map(|line| line.get(24..28)?.try_into().ok().map(u32::from_le_bytes))
            .filter(|&i| scene.palette.get(crate::gpu::PaletteIndex(i)) == Some(super::c4(marker)))
            .count()
    };
    for (w, conflicting, preference) in [("10 mm", false, true), ("20 mm", true, true), ("20 mm", true, false), ("10 mm", false, true)] {
        h.app.preferences.sketch_conflict_colour = preference;
        if h.app.session.active_sketch.is_some() {
            h.app.run("sketch.finish", json!({})).unwrap();
        }
        h.app.run("parameters.change", json!({"name": "w", "expression": w})).unwrap();
        h.app.edit_sketch(reach);
        h.settle();
        assert_eq!(h.app.session.active_sketch, Some(reach));
        let st = crate::open_meshing::session_world(&h.app.session);
        let ss = st.sketch(reach).unwrap();
        assert_eq!(!ss.report.ok(), conflicting, "w = {w}: {:?}", ss.report);
        let conflict = super::Conflict::of(&h.app, &ss.sketch, &ss.report);
        let failing: Vec<_> = ss.sketch.constraints.iter().filter(|c| ss.report.failing.contains(&c.id)).collect();
        assert_eq!(failing.is_empty(), !conflicting, "w = {w}: {:?}", ss.report);
        // With the preference off, nothing is in the conflict colour: the failing glyphs and
        // dimensions are red (`error`), as before.
        let failing: Vec<_> = if preference { failing } else { Vec::new() };
        // Exactly the curves and points the failing constraints hold.
        for (i, curve) in ss.sketch.curves.iter().enumerate() {
            let held = failing.iter().any(|c| c.kind.indices().1.contains(&i));
            assert_eq!(conflict.curve(i), held, "w = {w}: curve {}", curve.id);
        }
        for i in 0..ss.sketch.points.len() {
            assert_eq!(conflict.point(i), failing.iter().any(|c| c.kind.indices().0.contains(&i)), "w = {w}: point {i}");
        }
        let other = ss.sketch.curve_index(&other).unwrap();
        assert!(!conflict.curve(other));
        // Drawn: the held curves' lines, and the held points, the failing glyphs and dimensions.
        let (lines, shapes) = (conflict_lines(&h.app), painted_in(&h.shapes, marker));
        if conflicting && preference {
            assert!(lines > 0, "the held curves are drawn in the conflict colour");
            assert!(shapes > 0, "points, glyphs or dimensions in the conflict colour");
        } else {
            assert_eq!((lines, shapes), (0, 0), "w = {w}, preference {preference}: nothing in the conflict colour");
        }
        if conflicting && !preference {
            let error = solidcraft_theme::Tokens::get().error;
            assert!(painted_in(&h.shapes, error) > 0, "the failing glyphs and dimensions stay red");
        }
    }
    h.call("ui.prefs", json!({"theme": "dark"}));
    h.frame();
}

/// Vertex markers follow the edges (#7834): a box's eight corners are marked once each in the
/// edge colour wherever edges are drawn (shaded with edges, wireframe, shaded with hidden
/// edges), faintly behind the model where hidden edges are, and not at all in plain shaded.
#[test]
fn vertex_markers_follow_the_edges_display_mode() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    app.ui.ground_shadow = false;
    app.set_origin_shown(false);
    app.run("solid.box", json!({"length": 20, "width": 15, "height": 10})).unwrap();
    // Off by default: no marker in any style.
    assert!(!app.preferences.vertex_markers, "vertex markers are off by default");
    for style in 0..4 {
        app.ui.visual_style = style;
        let scene = build_scene(&app).merged();
        let dots = |bytes: &[u8]| bytes.as_chunks::<{ crate::gpu::LINE_SIZE }>().0.iter().filter(|r| r[..12] == r[12..24]).count();
        assert_eq!((dots(&scene.lines), dots(&scene.hidden)), (0, 0), "style {style}: no markers by default");
    }
    app.preferences.vertex_markers = true;
    // A marker is a lifted line from a point to itself.
    let markers = |scene: &crate::gpu::GpuScene, bytes: &[u8]| -> Vec<([u8; 12], [u8; 4])> {
        let (records, rest) = bytes.as_chunks::<{ crate::gpu::LINE_SIZE }>();
        assert!(rest.is_empty());
        records.iter().filter(|r| r[..12] == r[12..24] && r[31] & 0x80 != 0).map(|r| (r[..12].try_into().unwrap(), line_color(scene, r))).collect()
    };
    for (style, drawn, hidden) in [(0, true, false), (1, false, false), (2, true, false), (3, true, true)] {
        app.ui.visual_style = style;
        let scene = build_scene(&app).merged();
        let (front, back) = (markers(&scene, &scene.lines), markers(&scene, &scene.hidden));
        let edge = scene.lines.as_chunks::<{ crate::gpu::LINE_SIZE }>().0.iter().find(|r| r[..12] != r[12..24]).map(|r| line_color(&scene, r));
        assert_eq!(front.len(), if drawn { 8 } else { 0 }, "style {style}: one marker per corner");
        assert_eq!(back.len(), if hidden { 8 } else { 0 }, "style {style}: hidden markers only with hidden edges");
        let corners: std::collections::HashSet<_> = front.iter().map(|(p, _)| *p).collect();
        assert_eq!(corners.len(), front.len(), "style {style}: each corner once");
        assert!(front.iter().all(|(_, c)| Some(*c) == edge), "style {style}: markers in the edge colour");
    }
}

/// #18508: a ball cut through by a slot with walls at x = ±7 and its roof at z = 4.5 is marked at
/// the roof's four corners alone, two on each wall: not where the ball's seam ends on the +7
/// wall's rim, which is one edge to the user though the record holds it in two pieces, nor where
/// the roof's rims run on through a vertex of their own. The ball's pole, where its seam ends,
/// is a vertex too.
#[test]
fn vertex_markers_leave_out_where_a_seam_splits_a_rim() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    app.ui.ground_shadow = false;
    app.set_origin_shown(false);
    app.run("solid.sphere", json!({"center": [0, 0, 12.5], "radius": 12.5})).unwrap();
    app.run("solid.box", json!({"corner": [-7, -30, -4.5], "length": 14, "width": 60, "height": 9, "operation": "cut"})).unwrap();
    app.preferences.vertex_markers = true;
    app.ui.visual_style = 0;
    let scene = build_scene(&app).merged();
    let (records, _) = scene.lines.as_chunks::<{ crate::gpu::LINE_SIZE }>();
    let xs: Vec<f32> =
        records.iter().filter(|r| r[..12] == r[12..24] && r[31] & 0x80 != 0).map(|r| f32::from_le_bytes([r[0], r[1], r[2], r[3]])).collect();
    assert_eq!(xs.len(), 5, "{xs:?}");
    assert_eq!(xs.iter().filter(|m| m.abs() < 1e-4).count(), 1, "the pole: {xs:?}");
    for x in [7.0f32, -7.0] {
        assert_eq!(xs.iter().filter(|m| (**m - x).abs() < 1e-4).count(), 2, "x = {x}: {xs:?}");
    }
}

/// The radius is 4% of what the frame draws (#9327): in an empty design a preview's box, not the
/// floor that left the depth map's precision to show as specks; nothing drawn, or AO off, is off.
#[test]
fn the_ambient_occlusion_radius_follows_what_is_drawn() {
    use solidcraft_engine::geom::Aabb3;

    let mut app = SolveApp::new(Session::default(), Services::default());
    app.preferences.ambient_occlusion = true;
    app.ui.visual_style = 0;
    assert_eq!(super::ao_radius(&app), 0.0, "nothing to occlude");
    app.preview.bounds = Aabb3 { min: Vec3::ZERO, max: Vec3::new(30.0, 40.0, 0.0) };
    assert_eq!(super::ao_radius(&app), 2.0, "the preview's box, its diagonal 50");
    app.preview.bounds = Aabb3::EMPTY;
    app.run("solid.box", json!({"length": 300, "width": 400, "height": 0.001})).unwrap();
    assert!((super::ao_radius(&app) - 20.0).abs() < 1e-3, "the body's box");
    app.ui.visual_style = 2;
    assert_eq!(super::ao_radius(&app), 0.0, "wireframe");
    app.ui.visual_style = 0;
    app.preferences.ambient_occlusion = false;
    assert_eq!(super::ao_radius(&app), 0.0, "off");
}

/// A body whose appearance has a PBR finish (brass) carries it in the model scene's palette on
/// its body, instance and face slots; a plain body has none (the shader gives it a satin finish).
/// The finish is shown by default, and the preference that turns it off reaches the shader.
#[test]
fn a_pbr_appearance_reaches_the_model_palette_and_the_finish_preference_the_shader() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    app.run("solid.box", json!({"length": 20, "width": 15, "height": 10, "body_name": "Part"})).unwrap();
    app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [40, 0, 0], "body_name": "Plain", "operation": "new"})).unwrap();
    app.run("render.library.appearance.apply", json!({"id": "SURF-010", "variant": "uniform_opaque", "bodies": ["Part"]})).unwrap();
    assert!(app.preferences.viewport_material_finish, "on by default");
    let scene = build_scene(&app);
    let slots = |name: &str| app.viewport.palette.lock().unwrap().slots(name).unwrap();
    let at =
        |scene: &crate::gpu::GpuScene, slot: crate::gpu::PaletteIndex| scene.palette.materials().get(slot.0 as usize).copied().unwrap_or_default();
    let (part, plain) = (slots("Part"), slots("Plain"));
    for slot in [part.body, part.instance, part.face(0), part.face(5)] {
        let m = at(&scene, slot);
        assert!(m.pbr && m.metallic == 1.0 && (m.roughness - 0.29).abs() < 1e-6, "brass on slot {slot:?}: {m:?}");
    }
    for slot in [plain.body, plain.instance, plain.face(0)] {
        assert!(!at(&scene, slot).pbr, "a plain body has no finish");
    }
    let old: crate::prefs::Prefs = serde_json::from_value(json!({"msaa": 4})).unwrap();
    assert!(old.viewport_material_finish, "older preferences get the finish too (a changed default)");
    let up = solidcraft_viewport::UpAxis::Z;
    let sky = |app: &SolveApp| {
        let p = &app.preferences;
        super::sky_uniform(p.dark_parts_shading, p.viewport_material_finish, p.viewport_look, up)
    };
    assert_eq!(sky(&app), [0.0, 0.0, 1.0, 2.0]);
    crate::prefs::set(&mut app, &json!({"viewport_look": "classic"})).unwrap();
    assert_eq!(sky(&app), [0.0, 0.0, 1.0, 10.0], "the classic look");
    crate::prefs::set(&mut app, &json!({"viewport_look": "studio"})).unwrap();
    crate::prefs::set(&mut app, &json!({"viewport_material_finish": false})).unwrap();
    assert_eq!(sky(&app), [0.0, 0.0, 1.0, 0.0], "off: shaded flat, as before");
}

/// #29067: a satin sphere has a turn axis like a cylinder or cone does. Without one the shader
/// picks a world axis for the grooves per pixel, and they jump along curves of the sphere.
#[test]
fn a_satin_sphere_is_brushed_about_an_axis() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    app.run("solid.sphere", json!({"center": [0, 0, 0], "diameter": 40, "body_name": "Ball"})).unwrap();
    app.run("appearance.assign", json!({"bodies": ["Ball"], "appearance": "Steel - Satin PBR"})).unwrap();
    let scene = build_scene(&app);
    let slot = app.viewport.palette.lock().unwrap().slots("Ball").unwrap().face(0);
    let m = scene.palette.materials().get(slot.0 as usize).copied().unwrap_or_default();
    assert!(m.pbr, "the sphere has the satin finish: {m:?}");
    let [centre, _] = m.turn.expect("a brushed sphere has a turn axis");
    assert!(centre.iter().all(|c| c.abs() < 1e-3), "about the sphere's centre: {centre:?}");
    assert!(m.sphere, "the shader runs its grooves as latitudes, not a cylinder's or a flat face's rule");
}

/// A part holding 40 x 20 x 10 blocks `Block` (from rectangle `Base`) and `Block2` (at x = 60),
/// and sketch Outline on a construction plane 30 off XZ projecting both front faces beside a circle;
/// then the block's front side drawn again, so its face takes a new name and Outline fails for
/// its projection. `peg`: Peg is extruded from the circle first, so Outline is used by a feature.
/// Returns (harness, Outline, the part's placement).
fn part_lost(peg: bool) -> (crate::scenario::Harness, u64, u64) {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    let part = h.app.run("component.create", json!({"name":"Part","grounded":false})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Base"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[40,20]})).unwrap();
    h.app.finish_sketch();
    h.app.run("solid.extrude", json!({"sketch":"Base","distance":10,"body_name":"Block"})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Base2"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[60,0],"p1":[100,20]})).unwrap();
    h.app.finish_sketch();
    h.app.run("solid.extrude", json!({"sketch":"Base2","distance":10,"body_name":"Block2"})).unwrap();
    h.app.run("construct.plane.offset", json!({"base":"XZ","offset":30,"name":"Guide"})).unwrap();
    h.app.run("sketch.create", json!({"plane":"Guide","name":"Outline"})).unwrap();
    let outline = h.app.session.active_sketch.unwrap();
    h.app.run("sketch.project", json!({"refs":[{"face":[20,0,5],"body":"Block"}]})).unwrap();
    h.app.run("sketch.project", json!({"refs":[{"face":[80,0,5],"body":"Block2"}]})).unwrap();
    let circle = h.app.run("sketch.circle.center", json!({"center":[50,5],"radius":3})).unwrap()["created"]["curves"][0].clone();
    h.app.finish_sketch();
    if peg {
        h.app.run("solid.extrude", json!({"sketch":"Outline","profiles":[{"curves":[circle]}],"distance":5,"name":"Peg"})).unwrap();
    }
    h.app.run("sketch.edit", json!({"sketch":"Base"})).unwrap();
    h.app.run("sketch.delete", json!({"entities":["l1"]})).unwrap();
    h.app.run("sketch.line", json!({"points":[[0,0],[40,0]]})).unwrap();
    h.app.finish_sketch();
    h.app.run("component.activate", json!({"component":0})).unwrap();
    h.frames(3);
    let error = h.app.session.model.result(outline).and_then(|r| r.error.clone()).unwrap_or_default();
    assert!(error.contains("projected face of Block"), "{error}");
    (h, outline, part)
}

/// The sketch scene's lines drawn in `colour`.
fn sketch_lines_in(app: &SolveApp, colour: egui::Color32) -> usize {
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
    let scene = super::build_sketch_scene(app, &super::projection(app, rect));
    [&scene.lines, &scene.overlay]
        .into_iter()
        .flat_map(|buffer| buffer.as_chunks::<{ crate::gpu::LINE_SIZE }>().0)
        .filter(|line| line_color(&scene, &line[..]) == super::c4(colour))
        .count()
}

/// A sketch that failed for a lost projection, shown, draws its last geometry with the
/// projection in the lost colour; used by the extrude built on it, or hidden, it draws nothing.
/// Display only: it is no sketch of the model's, so nothing in it can be picked or framed.
#[test]
fn a_shown_sketch_failing_for_a_lost_projection_draws_its_last_geometry() {
    let (mut h, outline, _) = part_lost(true);
    let t = solidcraft_theme::Tokens::get();
    assert!(!solidcraft_engine::view::sketch_shown(&h.app.session, outline), "used by Peg");
    assert_eq!(sketch_lines_in(&h.app, t.sketch_lost), 0, "used by Peg");
    h.app.session.visibility.shown_sketches.push(outline);
    assert!(sketch_lines_in(&h.app, t.sketch_lost) > 0, "the lost projection is drawn");
    assert!(sketch_lines_in(&h.app, t.sketch_projected) > 0, "so is the projection still found");
    assert!(!super::visible_sketches(&h.app).contains(&outline), "not one to pick or frame");
    assert!(crate::open_meshing::session_world(&h.app.session).sketch(outline).is_none());
    h.app.session.visibility.hidden_sketches.push(outline);
    assert_eq!(sketch_lines_in(&h.app, t.sketch_lost), 0, "hidden");
}

/// A sketch that failed for a lost projection marks where the lost face was on the model: the
/// point the face was picked at, with the point under it in the sketch's plane (#5048). Shown
/// or open for editing it is marked once; used by another feature, or hidden, it isn't. The mark
/// follows its component when the component moves.
#[test]
fn a_lost_projection_marks_where_its_face_was_on_the_model() {
    use solidcraft_engine::geom::prelude::*;
    let (mut h, outline, part) = part_lost(true);
    assert!(super::lost_sources(&h.app).is_empty(), "used by Peg, not shown");
    h.app.session.visibility.shown_sketches.push(outline);
    let marked = |h: &crate::scenario::Harness| super::lost_sources(&h.app);
    let check = |sources: &[super::LostSource], at: Vec3| {
        let [source] = sources else { panic!("{sources:?}") };
        assert!(source.at.dist(at) < 1e-6, "picked on the block's front face: {source:?}");
        // Guide is 30 off XZ: the foot is straight across from the pick, in the sketch's plane.
        let across = source.foot - source.at;
        assert!(across.x.abs() < 1e-6 && across.z.abs() < 1e-6 && (across.len() - 30.0).abs() < 1e-6, "{source:?}");
    };
    // Only Block's face lost its name: Block2's projection is still found.
    check(&marked(&h), Vec3::new(20.0, 0.0, 5.0));
    h.app.run("occurrence.move", json!({"occurrence": part, "translate": [0, 0, 50]})).unwrap();
    h.frames(2);
    check(&marked(&h), Vec3::new(20.0, 0.0, 55.0));
    h.app.session.visibility.hidden_sketches.push(outline);
    assert!(marked(&h).is_empty(), "hidden");
    h.app.session.visibility.hidden_sketches.retain(|s| *s != outline);
    h.app.run("sketch.edit", json!({"sketch": "Outline"})).unwrap();
    h.frames(2);
    assert_eq!(h.app.session.active_sketch, Some(outline));
    check(&marked(&h), Vec3::new(20.0, 0.0, 55.0));
}

/// A lost projection is seen as the red ring where its source was: in the sketch open for editing
/// a click on the ring selects the projection, and Delete removes it, so the sketch no longer
/// fails (#27398). Before, the click went through to the face under the ring.
#[test]
fn a_click_on_a_lost_projections_ring_selects_it_for_delete() {
    let (mut h, sketches) = lost_without_components(30.0, 1);
    let outline = sketches[0];
    h.app.edit_sketch(outline);
    h.app.fit_view();
    h.frames(3);
    let [source] = &super::lost_sources(&h.app)[..] else { panic!("one lost projection marked") };
    let at = source.at;
    let projected = |h: &crate::scenario::Harness| -> Vec<String> {
        let sk = h.app.session.doc.sketch(outline).unwrap();
        sk.curves.iter().filter(|c| c.link.is_some()).map(|c| c.id.clone()).collect()
    };
    let before = projected(&h);
    h.step(&json!({"click": {"world": [at.x, at.y, at.z]}})).unwrap();
    h.frames(2);
    let picked = match &h.app.session.selection[..] {
        [solidcraft_engine::Sel::SketchCurve { id, .. }] => id.clone(),
        other => panic!("the ring picks the lost projection, not what is under it: {other:?}"),
    };
    assert!(before.contains(&picked), "{picked} is one of {before:?}");
    h.step(&json!({"key": "Delete"})).unwrap();
    h.frames(4);
    assert!(projected(&h).is_empty(), "the lost projection is gone: {:?}", projected(&h));
    assert!(h.app.session.doc.sketch(outline).unwrap().links.iter().all(|l| l.kind == solidcraft_engine::sketch::LinkKind::Text));
    h.app.finish_sketch();
    h.frames(3);
    assert_eq!(h.app.session.model.result(outline).and_then(|r| r.error.clone()), None, "the sketch builds again");
    assert!(super::lost_sources(&h.app).is_empty());
}

/// A lost projected vertex has a point and no curve. Its red ring took a click only for a
/// projection with a curve (`LostSource::curve`), so a click on a lost vertex's ring went
/// through to whatever lay under it and the error's advice to delete it could not be followed
/// (#34707). The ring now picks the vertex's point, and Delete removes it, so the sketch builds.
#[test]
fn a_click_on_a_lost_vertexs_ring_selects_its_point_for_delete() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    // A tall box beside the one projected from keeps the ring in the middle of the fitted view.
    h.app.run("solid.box", json!({"length":20,"width":20,"height":80,"corner":[60,0,0],"body_name":"Keep"})).unwrap();
    h.app.run("solid.box", json!({"length":40,"width":30,"height":40,"body_name":"Old","name":"OldBox"})).unwrap();
    let outline = h.app.run("sketch.create", json!({"plane":"XY","name":"Outline"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.project", json!({"refs":[{"vertex":[40,30,40],"body":"Old"}]})).unwrap();
    h.app.run("sketch.circle.center", json!({"center":[-30,40],"radius":3})).unwrap();
    h.app.finish_sketch();
    h.app.run("timeline.delete", json!({"features":["OldBox"]})).unwrap();
    h.frames(3);
    let error = h.app.session.model.result(outline).and_then(|r| r.error.clone()).unwrap_or_default();
    assert!(error.contains("projected vertex"), "premise: the vertex is lost: {error}");
    let linked = |h: &crate::scenario::Harness| -> Vec<String> {
        let sk = h.app.session.doc.sketch(outline).unwrap();
        let vertex = |l: &str| sk.link(l).is_some_and(|l| matches!(l.source, solidcraft_engine::sketch::LinkSource::Vertex { .. }));
        sk.points.iter().filter(|p| p.link.as_deref().is_some_and(vertex)).map(|p| p.id.clone()).collect()
    };
    let [point] = &linked(&h)[..] else { panic!("one projected point: {:?}", linked(&h)) };
    let point = point.clone();
    h.app.edit_sketch(outline);
    // From the front the ring, 40 above the sketch, is apart on screen from the point in the
    // sketch's plane under it, so only the ring can take the click.
    h.call("ui.view", json!({"view":"front"}));
    h.app.fit_view();
    h.frames(3);
    let [source] = &super::lost_sources(&h.app)[..] else { panic!("one lost projection marked") };
    assert_eq!(source.curve, None, "a vertex projects no curve");
    let at = source.at;
    h.step(&json!({"click": {"world": [at.x, at.y, at.z]}})).unwrap();
    h.frames(2);
    assert_eq!(h.app.session.selection, vec![solidcraft_engine::Sel::SketchPoint { id: point.clone() }], "the ring picks the lost vertex's point");
    h.step(&json!({"key": "Delete"})).unwrap();
    h.frames(4);
    assert!(linked(&h).is_empty(), "the lost projection is gone: {:?}", linked(&h));
    h.app.finish_sketch();
    h.frames(3);
    assert_eq!(h.app.session.model.result(outline).and_then(|r| r.error.clone()), None, "the sketch builds again");
    assert!(super::lost_sources(&h.app).is_empty());
}

/// With Sketch points off in the selection filter, a lost vertex's ring can't be picked, so it
/// doesn't compete with a construction point beside it: before, the ring, nearer the click, took
/// the construction point's place among the points and was then dropped by the filter, so the
/// construction point couldn't be selected (#34707 review).
#[test]
fn a_filtered_out_lost_vertex_ring_leaves_a_construction_point_beside_it_to_pick() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length":20,"width":20,"height":80,"corner":[60,0,0],"body_name":"Keep"})).unwrap();
    h.app.run("solid.box", json!({"length":40,"width":30,"height":40,"body_name":"Old","name":"OldBox"})).unwrap();
    // Half a millimetre beside where the lost vertex was, a few pixels from its ring; made before
    // the sketch, as editing the sketch shows the model as it was then.
    h.app.run("construct.point.vertex", json!({"point":{"point":[40.5,30,40]},"name":"Mark"})).unwrap();
    let outline = h.app.run("sketch.create", json!({"plane":"XY","name":"Outline"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.project", json!({"refs":[{"vertex":[40,30,40],"body":"Old"}]})).unwrap();
    h.app.run("sketch.circle.center", json!({"center":[-30,40],"radius":3})).unwrap();
    h.app.finish_sketch();
    h.app.run("timeline.delete", json!({"features":["OldBox"]})).unwrap();
    h.frames(3);
    h.app.edit_sketch(outline);
    h.call("ui.view", json!({"view":"front"}));
    h.app.fit_view();
    h.frames(3);
    let [source] = &super::lost_sources(&h.app)[..] else { panic!("one lost projection marked") };
    assert!(source.curve.is_none() && source.point.is_some(), "a lost vertex: {source:?}");
    let at = source.at;
    let projection = super::projection(&h.app, h.app.viewport.rect.unwrap());
    let ring = projection.to_screen(at).unwrap();
    let mark = projection.to_screen(Vec3::new(at.x + 0.5, at.y, at.z)).unwrap();
    let apart = ring.distance(mark);
    assert!(apart > 0.5 && apart < 7.0, "premise: the construction point is within a point's reach of the ring: {apart} px");
    let click = |h: &mut crate::scenario::Harness| {
        h.app.session.selection.clear();
        h.step(&json!({"click": [ring.x, ring.y]})).unwrap();
        // Long enough apart that two clicks are not a double click.
        h.frames(30);
    };
    click(&mut h);
    assert!(
        matches!(&h.app.session.selection[..], [solidcraft_engine::Sel::SketchPoint { .. }]),
        "premise: the ring, nearer, wins with every filter on: {:?}",
        h.app.session.selection
    );
    h.app.ui.pick_off.push("sketch_points".into());
    click(&mut h);
    assert!(
        matches!(&h.app.session.selection[..], [solidcraft_engine::Sel::ConstructionPoint { name, .. }] if name == "Mark"),
        "the construction point is picked, not nothing: {:?}",
        h.app.session.selection
    );
}

/// A 40 x 20 x 10 block and, in the same design (no components), `copies` sketches (Outline,
/// Outline2, ...) on a plane `offset` off XZ, each projecting the block's front face beside a
/// circle; then the block's front side drawn again, so each fails for its projection. Returns
/// (harness, the sketches).
fn lost_without_components(offset: f64, copies: usize) -> (crate::scenario::Harness, Vec<u64>) {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.run("sketch.create", json!({"plane":"XY","name":"Base"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[40,20]})).unwrap();
    h.app.finish_sketch();
    h.app.run("solid.extrude", json!({"sketch":"Base","distance":10,"body_name":"Block"})).unwrap();
    h.app.run("construct.plane.offset", json!({"base":"XZ","offset":offset,"name":"Guide"})).unwrap();
    let mut sketches = Vec::new();
    for n in 0..copies {
        let name = if n == 0 { "Outline".to_string() } else { format!("Outline{}", n + 1) };
        h.app.run("sketch.create", json!({"plane":"Guide","name":name})).unwrap();
        sketches.push(h.app.session.active_sketch.unwrap());
        h.app.run("sketch.project", json!({"refs":[{"face":[20,0,5],"body":"Block"}]})).unwrap();
        h.app.run("sketch.circle.center", json!({"center":[50,5],"radius":3})).unwrap();
        h.app.finish_sketch();
    }
    h.app.run("sketch.edit", json!({"sketch":"Base"})).unwrap();
    h.app.run("sketch.delete", json!({"entities":["l1"]})).unwrap();
    h.app.run("sketch.line", json!({"points":[[0,0],[40,0]]})).unwrap();
    h.app.finish_sketch();
    h.frames(3);
    assert!(h.app.session.doc.occurrences.is_empty());
    for sketch in &sketches {
        let error = h.app.session.model.result(*sketch).and_then(|r| r.error.clone()).unwrap_or_default();
        assert!(error.contains("projected face of Block"), "{error}");
    }
    (h, sketches)
}

/// Without components the world is the model's own state, and a failing sketch evaluated
/// again leaves it as it was: what is drawn follows the shown failed sketch all the same,
/// after an edit of it and after Redefine Sketch Plane.
#[test]
fn a_shown_failed_sketch_follows_its_edits_in_a_design_without_components() {
    let (mut h, sketches) = lost_without_components(30.0, 1);
    let outline = sketches[0];
    let t = solidcraft_theme::Tokens::get();
    let drawn = |h: &crate::scenario::Harness| {
        let (shown, _) = super::failed_sketches(&h.app);
        shown.iter().find(|ss| ss.feature == outline).map(|ss| (ss.sketch.curves.len(), ss.plane.origin))
    };
    let (curves, origin) = drawn(&h).expect("shown");
    assert!(sketch_lines_in(&h.app, t.sketch_lost) > 0);
    let world = crate::open_meshing::session_world(&h.app.session);
    h.app.edit_sketch(outline);
    h.frames(2);
    assert_eq!(h.app.session.active_sketch, Some(outline));
    h.app.run("sketch.circle.center", json!({"center":[10,5],"radius":2})).unwrap();
    h.app.finish_sketch();
    h.frames(2);
    assert!(std::sync::Arc::ptr_eq(&world, &crate::open_meshing::session_world(&h.app.session)), "the same world as before the edit");
    assert!(h.app.session.model.result(outline).is_some_and(|r| r.error.is_some()), "it still fails");
    assert_eq!(drawn(&h).map(|(n, _)| n), Some(curves + 1), "the edit's circle is drawn");
    h.app.run("sketch.redefine", json!({"sketch":outline,"plane":"XZ"})).unwrap();
    h.frames(2);
    assert!(std::sync::Arc::ptr_eq(&world, &crate::open_meshing::session_world(&h.app.session)));
    let moved = drawn(&h).expect("still shown").1;
    assert!((moved.y - origin.y).abs() > 1.0, "drawn on its new plane: {moved:?} {origin:?}");
    assert!(sketch_lines_in(&h.app, t.sketch_lost) > 0);
}

/// Dragging in a sketch that comes after a failed one builds the failed one no more: it is
/// built for its own result and the model before it, which the drag leaves as they were.
#[test]
fn dragging_in_a_later_sketch_does_not_build_an_earlier_failed_one_again() {
    let (mut h, _) = lost_without_components(30.0, 1);
    let t = solidcraft_theme::Tokens::get();
    h.app.run("sketch.create", json!({"plane":"XY","offset":50,"name":"Later"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[0,0],[10,0]]})).unwrap();
    h.app.finish_sketch();
    h.app.run("sketch.edit", json!({"sketch":"Later"})).unwrap();
    h.frames(2);
    assert!(sketch_lines_in(&h.app, t.sketch_lost) > 0);
    let (builds, _) = super::failed_sketch_counts(&h.app);
    for i in 0..5 {
        let (from, to) = ([10 + i, i], [11 + i, i + 1]);
        h.app.run("sketch.drag", json!({"entity":"l1.end","from":from,"to":to,"live":true})).unwrap();
        h.frames(1);
    }
    assert!(sketch_lines_in(&h.app, t.sketch_lost) > 0, "still drawn");
    assert_eq!(super::failed_sketch_counts(&h.app).0, builds, "five drag frames, no build");
}

/// A camera move asks which sketches failed many times a frame. Only a sketch that lost a
/// projection is looked up among the model's sketches: looking up every feature's took most of
/// each frame in a design of thousands of features.
#[test]
fn a_camera_move_looks_up_only_the_sketches_that_lost_a_projection() {
    let orbit = |h: &mut crate::scenario::Harness| {
        let before = super::failed_sketches_asked(&h.app);
        for _ in 0..3 {
            h.app.cam.yaw += 0.1;
            h.frame();
        }
        super::failed_sketches_asked(&h.app) - before
    };
    let mut h = crate::scenario::Harness::new();
    for i in 0..4 {
        h.app.run("sketch.create", json!({"plane":"XY","offset":10 * i,"name":format!("Sound{i}")})).unwrap();
        h.app.run("sketch.circle.center", json!({"center":[0,0],"radius":3})).unwrap();
        h.app.finish_sketch();
    }
    h.frames(3);
    assert!(h.app.session.model.results.len() >= 4);
    assert_eq!(orbit(&mut h), 0, "no sketch lost a projection: none is looked up");

    // One that did, among sound ones: it alone is looked up, as often as it is asked for.
    let (mut h, sketches) = lost_without_components(30.0, 1);
    let asked = orbit(&mut h);
    let once = super::failed_sketches_asked(&h.app);
    let (shown, _) = super::failed_sketches(&h.app);
    assert_eq!(shown.iter().map(|ss| ss.feature).collect::<Vec<_>>(), sketches, "still found");
    assert_eq!(super::failed_sketches_asked(&h.app) - once, 1, "one answer looks up one sketch");
    assert!(asked > 0);
    assert!(h.app.session.model.results.len() > 1, "there are others it could have looked up");
}

/// A shown failed sketch 10 m from the bodies is in the depth range the picture is drawn
/// with, so it is not clipped away; Fit frames the bodies and the sketches it can pick only.
#[test]
fn a_failed_sketch_far_from_the_bodies_is_in_the_depth_range_not_in_fit() {
    let (h, _) = lost_without_components(10_000.0, 1);
    let (shown, far) = super::failed_sketches(&h.app);
    assert_eq!(shown.len(), 1);
    let inside = |b: &solidcraft_engine::geom::Aabb3| {
        [(b.min.x, b.max.x, far.min.x, far.max.x), (b.min.y, b.max.y, far.min.y, far.max.y), (b.min.z, b.max.z, far.min.z, far.max.z)]
            .into_iter()
            .all(|(lo, hi, flo, fhi)| lo <= flo + 1e-6 && fhi <= hi + 1e-6)
    };
    assert!(far.min.y.abs() > 9_000.0, "{far:?}");
    assert!(inside(&super::scene_bounds(&h.app)), "{:?} {far:?}", super::scene_bounds(&h.app));
    assert!(!inside(&super::view_bounds(&h.app)), "{:?}", super::view_bounds(&h.app));
}

/// Each failed sketch drawn is sampled with a budget of its own (#6524): two alike, under a
/// budget one of them uses up, both draw their lost projection.
#[test]
fn failed_sketches_drawn_each_have_their_own_sampling_budget() {
    let (mut h, sketches) = lost_without_components(30.0, 2);
    let t = solidcraft_theme::Tokens::get();
    h.app.session.visibility.hidden_sketches.push(sketches[1]);
    let one = sketch_lines_in(&h.app, t.sketch_lost);
    assert!(one > 0);
    let (shown, _) = super::failed_sketches(&h.app);
    let ss = &shown[0];
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
    let proj = super::projection(&h.app, rect);
    let ppp = h.app.viewport.pixels_per_point();
    let mut all = solidcraft_engine::render::SamplingBudget::new(131_072, 1_048_576);
    let need: usize = (0..ss.sketch.curves.len())
        .filter(|i| solidcraft_engine::view::sketch_curve_visible(&ss.sketch, *i))
        .map(|i| crate::sketch_display::curve_with_budget(&ss.sketch, i, &ss.plane, &proj, ppp, &mut all).vertex_count)
        .sum();
    h.app.session.visibility.hidden_sketches.clear();
    crate::sketch_display::UNCACHED_VERTICES.with(|v| v.set(Some(need)));
    let both = sketch_lines_in(&h.app, t.sketch_lost);
    crate::sketch_display::UNCACHED_VERTICES.with(|v| v.set(None));
    assert_eq!(both, 2 * one, "a budget of {need} vertices each");
}

/// While the model can't be placed (here an uncaptured move that is no rigid motion) no
/// failed sketch is drawn or placed, on any call; placed again once it can be.
#[test]
fn a_failed_sketch_is_not_drawn_while_the_model_cannot_be_placed() {
    let (mut h, outline, part) = part_lost(false);
    let t = solidcraft_theme::Tokens::get();
    assert!(solidcraft_engine::view::sketch_shown(&h.app.session, outline));
    assert!(sketch_lines_in(&h.app, t.sketch_lost) > 0);
    h.app.session.pending_moves.insert(part, [[0.0; 4]; 4]);
    assert!(h.app.session.world_state().is_err(), "the model can't be placed");
    let (_, placements) = super::failed_sketch_counts(&h.app);
    for _ in 0..3 {
        assert!(super::failed_sketches(&h.app).0.is_empty());
    }
    assert_eq!(super::failed_sketch_counts(&h.app).1, placements, "nothing placed while it can't be");
    assert_eq!(sketch_lines_in(&h.app, t.sketch_lost), 0);
    h.app.session.pending_moves.remove(&part);
    assert!(sketch_lines_in(&h.app, t.sketch_lost) > 0, "placed again");
}

/// Editing one sketch keeps the other sketch's line types recognisable, but faint, including
/// construction lines, centre lines and standalone points in the same component (#26221).
#[test]
fn editing_a_sketch_fades_other_sketch_geometry_on_the_same_plane() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    app.ui.show_grid = false;
    app.set_origin_shown(false);
    app.run("sketch.create", json!({"plane":"XY","name":"Reference"})).unwrap();
    app.run("sketch.line", json!({"points":[[-20,0],[20,0]],"ids":["edge"],"infer":false})).unwrap();
    app.run("sketch.line", json!({"points":[[-20,10],[20,10]],"ids":["guide"],"construction":true,"infer":false})).unwrap();
    app.run("sketch.line", json!({"points":[[-20,20],[20,20]],"ids":["axis"],"infer":false})).unwrap();
    app.run("sketch.centerline", json!({"curves":["axis"]})).unwrap();
    app.run("sketch.point", json!({"point":[5,25],"id":"reference_point"})).unwrap();
    let reference = app.session.active_sketch.unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    app.run("sketch.create", json!({"plane":"XY","name":"Working"})).unwrap();
    app.run("sketch.line", json!({"points":[[-20,40],[20,40]],"ids":["edge"],"infer":false})).unwrap();
    let working = app.session.active_sketch.unwrap();
    app.preferences.sketch_halo = false;
    app.preferences.dimension_rim = false;
    let original_dark = solidcraft_theme::is_dark();
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
    let saved = serde_json::to_value(&app.session.doc).unwrap();
    for dark in [false, true] {
        solidcraft_theme::set_dark(dark);
        let t = solidcraft_theme::Tokens::get();
        let scene = super::build_sketch_scene(&app, &super::projection(&app, rect));
        // Both sketches are shown, so both are drawn on top (x-ray); told apart by their rows.
        let (lines, rest) = scene.overlay.as_chunks::<{ crate::gpu::LINE_SIZE }>();
        assert!(rest.is_empty());
        let on_row = |line: &[u8], y: f32| {
            let a = f32::from_le_bytes(line[4..8].try_into().unwrap());
            let b = f32::from_le_bytes(line[16..20].try_into().unwrap());
            (a - y).abs() < 1e-5 && (b - y).abs() < 1e-5
        };
        for (y, colour) in [(0.0, t.sketch_fixed), (10.0, t.sketch_construction), (20.0, t.sketch_centerline)] {
            let row: Vec<_> = lines.iter().filter(|line| on_row(&line[..], y)).collect();
            assert!(!row.is_empty(), "the reference line at y={y} is actually drawn");
            assert!(
                row.iter().all(|line| line_color(&scene, *line) == super::faded_colour(super::c4(colour))),
                "reference line at y={y} stays in its line-type colour, faded"
            );
        }
        let active: Vec<_> = lines.iter().filter(|line| on_row(&line[..], 40.0)).collect();
        assert!(!active.is_empty(), "the working sketch is drawn on top");
        assert!(active.iter().all(|line| line_color(&scene, *line) == super::c4(t.sketch)), "the working sketch stays in its own colour");
        assert_eq!(super::standalone_point_colour(&app, reference), super::faded_colour(super::c4(t.sketch)));
        assert_eq!(super::standalone_point_colour(&app, working), super::c4(t.sketch));
        assert_eq!(serde_json::to_value(&app.session.doc).unwrap(), saved, "display does not edit either sketch");
    }
    solidcraft_theme::set_dark(original_dark);
    app.run("sketch.finish", json!({})).unwrap();
    let t = solidcraft_theme::Tokens::get();
    assert_eq!(super::standalone_point_colour(&app, reference), super::c4(t.sketch), "finishing returns to the ordinary finished-sketch appearance");
}

fn ring_at(shapes: &[egui::epaint::ClippedShape], at: egui::Pos2, colour: egui::Color32) -> bool {
    fn walk(shape: &egui::Shape, at: egui::Pos2, colour: egui::Color32) -> bool {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().any(|shape| walk(shape, at, colour)),
            egui::Shape::Circle(circle) => circle.center.distance(at) < 1.0 && circle.stroke.width == 1.5 && circle.stroke.color == colour,
            _ => false,
        }
    }
    shapes.iter().any(|shape| walk(&shape.shape, at, colour))
}

/// The Rectangle tool can hover another sketch's line, but its source is marked as a reference.
/// The same line id in the working sketch retains ordinary hover feedback (#26221).
#[test]
fn rectangle_hover_distinguishes_an_external_sketch_without_projecting_it() {
    use crate::scenario::Harness;
    fn outline_at(shapes: &[egui::epaint::ClippedShape], at: egui::Pos2, colour: egui::Color32) -> bool {
        fn walk(shape: &egui::Shape, at: egui::Pos2, colour: egui::Color32) -> bool {
            match shape {
                egui::Shape::Vec(shapes) => shapes.iter().any(|shape| walk(shape, at, colour)),
                egui::Shape::LineSegment { points, stroke } => {
                    stroke.width == 3.0 && stroke.color == colour && egui::Rect::from_two_pos(points[0], points[1]).expand(1.0).contains(at)
                }
                egui::Shape::Path(path) => {
                    path.stroke.width == 3.0
                        && path.stroke.color == egui::epaint::ColorMode::Solid(colour)
                        && path.points.windows(2).any(|pair| egui::Rect::from_two_pos(pair[0], pair[1]).expand(1.0).contains(at))
                }
                _ => false,
            }
        }
        shapes.iter().any(|shape| walk(&shape.shape, at, colour))
    }
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("sketch.create", json!({"plane":"XY","name":"Reference"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[-20,-10],[20,-10]],"ids":["edge"],"infer":false})).unwrap();
    let reference = h.app.session.active_sketch.unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Working"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[-20,10],[20,10]],"ids":["edge"],"infer":false})).unwrap();
    h.app.run("sketch.circle.center", json!({"center":[7,-4],"radius":10})).unwrap();
    let working = h.app.session.active_sketch.unwrap();
    h.app.cam.distance = 100.0;
    h.settle();
    let saved = serde_json::to_value(&h.app.session.doc).unwrap();
    for drawing in [false, true] {
        if drawing {
            h.app.start("sketch.rectangle.two_point");
            h.frames(3);
            assert_eq!(h.app.tool.as_ref().map(|tool| tool.cmd), Some("sketch.rectangle.two_point"));
        }
        h.step(&json!({"move":{"world":[17,-4,0]}})).unwrap();
        h.frames(2);
        for (sketch, y, colour) in [
            (reference, -10.0, solidcraft_theme::Tokens::get().sketch_projected),
            (working, 10.0, solidcraft_theme::Tokens::get().hover_profile_edge),
        ] {
            let [x, screen_y] = h.at(&json!({"world":[7,y,0]})).unwrap();
            h.step(&json!({"move":[x,screen_y]})).unwrap();
            h.frames(2);
            assert!(
                matches!(h.app.viewport.hover.as_ref(), Some(super::Hit::SketchCurve { sketch: owner, id, .. }) if *owner == sketch && id == "edge"),
                "the actual hover names its source sketch: {:?}",
                h.app.viewport.hover
            );
            assert!(
                outline_at(&h.shapes, egui::pos2(x as f32, screen_y as f32), colour),
                "the actual hovered source is outlined in its own feedback colour"
            );
            if sketch == reference {
                let [cx, cy] = h.at(&json!({"handle":"woken_centre"})).unwrap();
                assert!(
                    ring_at(&h.shapes, egui::pos2(cx as f32, cy as f32), solidcraft_theme::Tokens::get().hover_profile_edge),
                    "the working circle keeps its own centre colour over a reference line"
                );
            }
            assert_eq!(serde_json::to_value(&h.app.session.doc).unwrap(), saved, "hovering does not project or change either sketch");
        }
    }
}
/// Review captures use the real viewport renderer in a complete egui window, without creating
/// a desktop window. The ordinary regression tests above require no GPU.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn evidence_inactive_sketch_and_rectangle_reference_feedback() {
    let Some(dir) = std::env::var_os("SOLIDCRAFT_SCENARIO_SHOTS").map(std::path::PathBuf::from) else { return };
    if std::env::var_os("SOLIDCRAFT_REQUIRE_GPU").is_none() {
        return;
    }
    let dir = dir.join("inactive-sketch");
    std::fs::create_dir_all(&dir).unwrap();
    for (width, height) in [(1280, 720), (640, 480)] {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width":width,"height":height}));
        h.app.run("sketch.create", json!({"plane":"XY","name":"Reference"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[-25,-15],"p1":[5,10]})).unwrap();
        h.app.run("sketch.line", json!({"points":[[-25,-2],[5,-2]],"ids":["guide"],"construction":true,"infer":false})).unwrap();
        let reference = h.app.session.active_sketch.unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("sketch.create", json!({"plane":"XY","name":"Working"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[15,-15],"p1":[45,10]})).unwrap();
        h.app.run("sketch.line", json!({"points":[[15,-2],[45,-2]],"ids":["guide"],"construction":true,"infer":false})).unwrap();
        let working = h.app.session.active_sketch.unwrap();
        h.call("ui.view", json!({"view":"top"}));
        h.settle();
        if width == 640 {
            // Fold the Browser with its normal layout action, then pan both guides into
            // the exposed canvas below its header and to the left of the sketch palette.
            use solidcraft_engine::panels::{InstanceId, LayoutAction, Mutation};
            let layout = h.app.panel_runtime().unwrap().layout().layout();
            let section = layout.containing(&InstanceId::new("browser").unwrap()).unwrap().id.clone();
            h.app
                .dispatch_panel_layout(LayoutAction::Apply {
                    expected_revision: None,
                    mutations: vec![Mutation::Collapse { section, collapsed: true }],
                })
                .unwrap();
            h.app.cam.distance = 180.0;
            h.app.cam.target = Vec3::new(65.0, 12.0, 0.0);
        } else {
            h.app.cam.distance = 160.0;
            h.app.cam.target = Vec3::new(10.0, 0.0, 0.0);
        }
        h.ctx = egui::Context::default();
        crate::fonts::setup_bundled_fonts(&h.ctx);
        solidcraft_theme::apply(&h.ctx);
        let mut gpu = crate::gpu::EguiFixture::new(&mut h.app, [width, height]).expect("review captures require the actual viewport renderer");
        let paint = |gpu: &mut crate::gpu::EguiFixture, h: &mut crate::scenario::Harness, events| {
            gpu.frame(&h.ctx, events, |ui| {
                h.app.logic(ui.ctx());
                h.app.ui(ui);
            })
        };
        for _ in 0..8 {
            paint(&mut gpu, &mut h, vec![]);
        }
        let saved = serde_json::to_value(&h.app.session.doc).unwrap();
        for (state, target) in [
            ("editing", None),
            ("rectangle-reference", Some((reference, -3.0))),
            ("rectangle-reference-snap", Some((reference, -10.0))),
            ("rectangle-working", Some((working, 37.0))),
        ] {
            if let Some((sketch, x)) = target {
                if h.app.tool.is_none() {
                    h.app.start("sketch.rectangle.two_point");
                    for _ in 0..4 {
                        paint(&mut gpu, &mut h, vec![]);
                    }
                }
                let projection = super::projection(&h.app, h.app.viewport.rect.unwrap());
                let pointer = projection.to_screen(Vec3::new(x, -2.0, 0.0)).unwrap();
                assert!(
                    projection.rect.contains(pointer) && !crate::shell::covered(&h.app, pointer),
                    "{state}: the guide at {pointer:?} is on the exposed canvas"
                );
                paint(&mut gpu, &mut h, vec![egui::Event::PointerMoved(pointer)]);
                if state == "rectangle-reference-snap" {
                    assert!(
                        matches!(h.app.viewport.hover.as_ref(), Some(super::Hit::Vertex { point, .. }) if point.distance(Vec3::new(x,-2.0,0.0)) < 1e-9),
                        "the capture follows the actual MID vertex: {:?}",
                        h.app.viewport.hover
                    );
                    assert!(crate::sketch_tools::current_snap_labels().contains(&"Mid"));
                } else {
                    assert!(
                        matches!(h.app.viewport.hover.as_ref(), Some(super::Hit::SketchCurve { sketch: owner, id, .. }) if *owner == sketch && id == "guide"),
                        "the capture shows the actual source hover: {:?}",
                        h.app.viewport.hover
                    );
                }
                assert_eq!(h.app.tool.as_ref().map(|tool| tool.cmd), Some("sketch.rectangle.two_point"));
            }
            for _ in 0..4 {
                paint(&mut gpu, &mut h, vec![]);
            }
            let pixels = paint(&mut gpu, &mut h, vec![]);
            assert!(gpu.viewport_callbacks > 0, "the real viewport is drawn");
            assert_eq!(serde_json::to_value(&h.app.session.doc).unwrap(), saved, "the preview and capture do not edit the design");
            let path = dir.join(format!("{state}-{width}x{height}.png"));
            assert!(!path.exists(), "review captures use a fresh output directory");
            image::RgbaImage::from_raw(width, height, pixels).unwrap().save(path).unwrap();
        }
    }
}
#[test]
fn editing_a_sketch_keeps_the_other_component_fade_preference() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    app.run("component.create", json!({"name":"A"})).unwrap();
    let a = app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    app.run("sketch.point", json!({"point":[5,5]})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    app.run("component.activate", json!({"component":0})).unwrap();
    app.run("component.create", json!({"name":"B"})).unwrap();
    let b = app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    app.run("sketch.point", json!({"point":[10,5]})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    let working = app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    let full = super::c4(solidcraft_theme::Tokens::get().sketch);
    let faded = super::faded_colour(full);
    for enabled in [false, true] {
        crate::prefs::set(&mut app, &json!({"fade_other_component_sketches":enabled})).unwrap();
        assert_eq!(
            super::standalone_point_colour(&app, a),
            if enabled { faded } else { full },
            "A follows the explicit component preference during editing too"
        );
        assert_eq!(super::standalone_point_colour(&app, b), faded, "the other sketch in the working component is distinct");
        assert_eq!(super::standalone_point_colour(&app, working), full, "the edited sketch stays lit");
    }
}

/// The selected inference is a woken MID vertex, rather than an ordinary sketch-curve hover.
/// Its reference cue follows that candidate even though the two hover paths are different.
#[test]
fn rectangle_snap_to_an_inactive_line_marks_the_actual_reference_point() {
    use crate::scenario::Harness;
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("sketch.create", json!({"plane":"XY","name":"Reference"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[-20,-10],[20,-10]],"ids":["edge"],"infer":false})).unwrap();
    let reference = h.app.session.active_sketch.unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Working"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[-20,10],[20,10]],"ids":["edge"],"infer":false})).unwrap();
    crate::prefs::set(&mut h.app, &json!({"snap_points":true})).unwrap();
    h.app.cam.distance = 100.0;
    h.settle();
    h.app.start("sketch.rectangle.two_point");
    h.frames(3);
    let saved = serde_json::to_value(&h.app.session.doc).unwrap();
    h.step(&json!({"move":{"world":[7,-10,0]}})).unwrap();
    h.frames(2);
    assert!(
        matches!(h.app.viewport.woken.item.as_ref(), Some(solidcraft_engine::Sel::ExternalSketchCurve { sketch, id }) if *sketch == reference && id == "edge"),
        "the actual reference curve woke its points"
    );
    let [x, y] = h.at(&json!({"world":[0,-10,0]})).unwrap();
    h.step(&json!({"move":[x,y]})).unwrap();
    h.frames(2);
    assert!(
        matches!(h.app.viewport.hover.as_ref(), Some(super::Hit::Vertex { point, .. }) if point.distance(Vec3::new(0.0,-10.0,0.0)) < 1e-9),
        "the inference has a vertex hover, not an ordinary sketch curve: {:?}",
        h.app.viewport.hover
    );
    assert!(crate::sketch_tools::current_snap_labels().contains(&"Mid"), "the actual selected inference is MID");
    let actual = h.app.tool.as_ref().unwrap().hover.as_ref().unwrap().0;
    assert!(actual.distance(kernel::api::Vec2::new(0.0, -10.0)) < 1e-9, "the actual Rectangle point follows the reference middle");
    let at = egui::pos2(x as f32, y as f32);
    assert!(ring_at(&h.shapes, at, solidcraft_theme::Tokens::view().sketch_projected), "the Rectangle cursor marks its actual external inference");
    assert_eq!(serde_json::to_value(&h.app.session.doc).unwrap(), saved, "waking and snapping do not project geometry");
    crate::prefs::set(&mut h.app, &json!({"snap_points":false})).unwrap();
    h.frames(2);
    assert!(h.app.viewport.woken.points.is_empty(), "the existing snap preference still disables the handles");
    assert!(ring_at(&h.shapes, at, solidcraft_theme::Tokens::view().sketch_accent), "the ordinary cursor returns with the snap disabled");
    crate::prefs::set(&mut h.app, &json!({"snap_points":true})).unwrap();
    for tool in ["sketch.trim", "sketch.break"] {
        h.app.start("sketch.rectangle.two_point");
        h.frames(3);
        h.step(&json!({"move":{"world":[7,-10,0]}})).unwrap();
        h.frames(2);
        h.step(&json!({"move":[x,y]})).unwrap();
        h.frames(2);
        assert!(crate::sketch_tools::reference_snap_at(actual), "Rectangle has picked the external midpoint");
        h.app.start(tool);
        assert!(crate::sketch_tools::current_snap_labels().is_empty(), "{tool} starts without Rectangle's inference");
        h.frames(2);
        assert!(crate::sketch_tools::current_snap_labels().is_empty(), "{tool} uses the raw piece under the cursor");
    }
    // Snapping to the reference line's midpoint or endpoint produces a linked snap argument (#41651),
    // and clicking creates linked geometry in the active sketch.
    h.app.start("sketch.line");
    h.frames(3);
    h.step(&json!({"move":{"world":[7,-10,0]}})).unwrap();
    h.frames(2);
    let proj = super::projection(&h.app, h.app.viewport.rect.unwrap());
    let mid_snap = super::sketch_point_at(&h.app, &proj, at).unwrap();
    assert_eq!(mid_snap.1.as_deref(), Some(format!("sketch:{reference}:mid:edge").as_str()));
    let [ex, ey] = h.at(&json!({"world":[-20,-10,0]})).unwrap();
    let end_snap = super::sketch_point_at(&h.app, &proj, egui::pos2(ex as f32, ey as f32)).unwrap();
    assert!(
        end_snap.1.as_deref().is_some_and(|arg| arg.starts_with(&format!("sketch:{reference}:p:"))),
        "endpoint snap returns a linked sketch point ref: {end_snap:?}"
    );
    // Once the reference line is already projected into the active sketch, snapping to its
    // midpoint reuses that projected line instead of dropping an unlinked midpoint.
    h.app.run("sketch.project", json!({"refs":[{"sketch":reference,"curve":"edge"}]})).unwrap();
    h.frames(2);
    h.step(&json!({"move":{"world":[7,-10,0]}})).unwrap();
    h.frames(2);
    h.step(&json!({"move":[x,y]})).unwrap();
    h.frames(2);
    let proj = super::projection(&h.app, h.app.viewport.rect.unwrap());
    let mid_projected = super::sketch_point_at(&h.app, &proj, at).unwrap();
    assert!(mid_projected.1.as_deref().is_some_and(|arg| arg.starts_with("mid:")), "midpoint snap reuses the projected curve: {mid_projected:?}");
}

#[test]
fn center_circle_on_another_sketch_endpoint_keeps_the_link() {
    use crate::scenario::Harness;
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("sketch.create", json!({"plane":"XY","name":"Reference"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[-20,-10],[20,-10]],"ids":["edge"],"infer":false})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let working = h.app.run("sketch.create", json!({"plane":"XY","name":"Working"})).unwrap()["sketch"].as_u64().unwrap();
    crate::prefs::set(&mut h.app, &json!({"snap_points":true})).unwrap();
    h.app.cam.distance = 100.0;
    h.settle();
    h.app.start("sketch.circle.center");
    h.frames(3);
    h.step(&json!({"move":{"world":[7,-10,0]}})).unwrap();
    h.frames(2);
    let [ex, ey] = h.at(&json!({"world":[-20,-10,0]})).unwrap();
    h.step(&json!({"move":[ex,ey]})).unwrap();
    h.frames(2);
    h.step(&json!({"click":[ex,ey]})).unwrap();
    h.frames(2);
    let [rx, ry] = h.at(&json!({"world":[-10,-10,0]})).unwrap();
    h.step(&json!({"click":[rx,ry]})).unwrap();
    h.settle();
    let sk = h.app.session.doc.sketch(working).unwrap();
    assert!(!sk.links.is_empty(), "circle center snapped to external endpoint creates a projection link");
    let circle_center = sk.curves.iter().find_map(|c| match c.kind {
        solidcraft_engine::sketch::CurveKind::Circle { c, .. } => Some(c),
        _ => None,
    });
    let center = circle_center.and_then(|pi| sk.points.get(pi)).expect("circle center point");
    let linked = center.link.is_some()
        || sk.constraints.iter().any(|c| {
            matches!(
                c.kind,
                solidcraft_engine::sketch::ConstraintKind::Coincident { p, q }
                    if (Some(p) == circle_center && sk.points[q].link.is_some())
                        || (Some(q) == circle_center && sk.points[p].link.is_some())
            )
        });
    assert!(linked, "circle center stays linked to the projected endpoint: {center:?}");
}

/// A moving camera keeps the thin-edge mask until it has rested: a body crossing the thin-edge
/// size mid-orbit would otherwise change the scene key, and the whole model scene would be built
/// again on every frame of the orbit.
#[test]
fn a_moving_camera_keeps_the_thin_edge_mask_until_it_rests() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    app.set_origin_shown(false);
    app.ui.ground_shadow = false;
    app.run("solid.box", json!({"length": 55, "width": 25, "height": 1.6, "body_name": "Board", "operation": "new"})).unwrap();
    app.run("solid.box", json!({"length": 20, "width": 0.1, "height": 0.01, "corner": [15,12,1.6], "body_name": "Ink", "operation": "new"})).unwrap();
    app.viewport.rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 720.0)));
    app.cam.target = Vec3::new(25.0, 12.05, 1.61);
    app.cam.pitch = std::f64::consts::FRAC_PI_2;
    app.cam.roll = std::f64::consts::FRAC_PI_4;
    app.cam.distance = 75.0;
    let world = crate::open_meshing::shown_world(&app);
    let (far, masked) = super::thin_edges(&app, &world);
    assert!(masked.contains("Ink"), "far off, the stroke is too thin for edges");
    // The camera comes close while it moves (as the refinement notes each frame's camera).
    app.viewport.lod_rest.moved_at = crate::now_ms();
    app.cam.distance = 7.5;
    let (moving, masked) = super::thin_edges(&app, &world);
    assert_eq!(moving, far, "the mask, and with it the scene key, stays while the camera moves");
    assert!(masked.contains("Ink"));
    // It has stood still long enough: the mask follows the view.
    app.viewport.lod_rest.moved_at -= super::REFINE_STILL_MS + 1.0;
    let (rested, masked) = super::thin_edges(&app, &world);
    assert_ne!(rested, far, "the rested view has its own mask");
    assert!(!masked.contains("Ink"), "up close the stroke has its edges");
}

/// The edge overlay leaves a 1.2-pixel white stroke shaded at board scale.
/// The same stroke still draws lines up close and in explicit wireframe.
#[test]
fn a_thin_stroke_keeps_its_shaded_colour_at_board_scale() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    app.set_origin_shown(false);
    app.ui.ground_shadow = false;
    app.run("solid.box", json!({"length": 55, "width": 25, "height": 1.6, "body_name": "Board", "operation": "new"})).unwrap();
    app.run("solid.box", json!({"length": 20, "width": 0.1, "height": 0.01, "corner": [15,12,1.6], "body_name": "Ink", "operation": "new"})).unwrap();
    app.run("appearance.assign", json!({"bodies": ["Board"], "color": "#17563a"})).unwrap();
    app.run("appearance.assign", json!({"bodies": ["Ink"], "color": "#ffffff"})).unwrap();
    app.viewport.rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 720.0)));
    app.cam.target = Vec3::new(25.0, 12.05, 1.61);
    app.cam.pitch = std::f64::consts::FRAC_PI_2;
    app.cam.roll = std::f64::consts::FRAC_PI_4;
    for (distance, style, scale, ink_edge, markers) in [
        (75.0, 0, 1.0, false, false),
        (7.5, 0, 1.0, true, false),
        (75.0, 2, 1.0, true, false),
        (75.0, 0, 2.0, true, false),
        (75.0, 0, 1.0, false, true),
    ] {
        app.preferences.vertex_markers = markers;
        app.cam.distance = distance;
        app.ui.visual_style = style;
        app.viewport.set_pixels_per_point(scale);
        let scene = build_scene(&app).merged();
        let lines = scene.lines.as_chunks::<{ crate::gpu::LINE_SIZE }>().0;
        let ink = |line: &[u8]| {
            [4, 16].into_iter().all(|at| {
                let y = f32::from_le_bytes(line[at..at + 4].try_into().unwrap());
                (11.999..12.101).contains(&y)
            })
        };
        assert!(lines.iter().any(|line| !ink(line) && line_color(&scene, line)[3] != 0), "the board keeps its edges");
        assert_eq!(
            lines.iter().any(|line| ink(line) && line[..12] != line[12..24] && line_color(&scene, line)[3] != 0),
            ink_edge,
            "distance {distance}, style {style}, scale {scale}"
        );
        assert_eq!(
            lines.iter().any(|line| ink(line) && line[..12] == line[12..24] && line_color(&scene, line)[3] != 0),
            markers,
            "vertex markers follow their setting even when a body's ordinary edges are suppressed"
        );
        if style == 0 {
            let vertices = scene.tris.as_chunks::<{ crate::gpu::TRI_SIZE }>().0;
            assert!(vertices.iter().any(|vertex| vertex_color(&scene, vertex) == [255; 4]), "the stroke keeps its white faces");
        }
    }
    app.cam.roll = 0.0;
    app.run(
        "solid.move",
        json!({
            "bodies": ["Ink"], "axis": [0,0,1], "origin": [25,12.05,0], "angle": "45 deg"
        }),
    )
    .unwrap();
    let world = crate::open_meshing::shown_world(&app);
    let (_, masked) = super::thin_edges(&app, &world);
    assert!(masked.contains("Ink"), "a model-space turn keeps the stroke thin");
    assert!(!masked.contains("Board"), "the board keeps its edges");

    app.viewport.lod_rest.moved_at = crate::now_ms();
    let before_rename = super::base_scene_key(&app, &world);
    app.run("body.rename", json!({"body": "Ink", "name": "Lettering"})).unwrap();
    let previous_names = std::collections::BTreeMap::from([("Lettering", "Ink")]);
    let renamed = crate::open_meshing::shown_world(&app);
    assert!(super::thin_edges(&app, &renamed).1.contains("Lettering"));
    assert_eq!(super::base_scene_key_with_names(&app, &renamed, Some(&previous_names)), before_rename);

    // A different world invalidated the held mask. Within that world an orbit or zoom
    // can keep the uploaded blocks until the camera settles.
    let held = super::base_scene_key(&app, &renamed);
    app.viewport.lod_rest.moved_at = crate::now_ms();
    app.cam.distance = 7.5;
    assert_eq!(super::base_scene_key(&app, &renamed), held);
    app.viewport.lod_rest.moved_at -= super::REFINE_STILL_MS + 1.0;
    assert!(!super::thin_edges(&app, &renamed).1.contains("Lettering"));
    assert_ne!(super::base_scene_key(&app, &renamed), held);
}

#[test]
fn thin_edges_rebuilds_when_a_cold_hidden_body_becomes_shown() {
    let mut setup = SolveApp::new(Session::default(), Services::default());
    setup.run("solid.box", json!({"length": 55, "width": 25, "height": 1.6, "body_name": "Board", "operation": "new"})).unwrap();
    setup
        .run("solid.box", json!({"length": 20, "width": 0.1, "height": 0.01, "corner": [15, 12, 1.6], "body_name": "Ink", "operation": "new"}))
        .unwrap();
    setup.run("solid.move", json!({"bodies": ["Ink"], "axis": [0, 0, 1], "origin": [25, 12.05, 0], "angle": "45 deg"})).unwrap();

    // Fresh session clone leaves `Ink` cold while hidden.
    let mut app = SolveApp::new(Session::new((*setup.session.doc).clone()), Services::default());
    // What is hidden belongs to the session, not to the document it was made from.
    app.session.visibility.hidden_bodies = vec!["Ink".into()];
    app.viewport.rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 720.0)));
    app.cam.target = Vec3::new(25.0, 12.05, 1.61);
    app.cam.pitch = std::f64::consts::FRAC_PI_2;
    app.cam.distance = 75.0;

    let world = crate::open_meshing::session_world(&app.session);
    assert!(!app.body_drawn("Ink"));
    assert!(!world.bodies.iter().find(|b| b.name == "Ink").unwrap().mesh_in_place_made());
    let _ = super::thin_edges(&app, &world);

    // Showing `Ink` does not change the `ModelState` Arc, so `thin_edges` must invalidate the outline entry.
    app.run("browser.visibility", json!({"items": ["Ink"], "visible": true})).unwrap();
    let shown = crate::open_meshing::session_world(&app.session);
    assert!(std::sync::Arc::ptr_eq(&world, &shown), "visibility does not allocate a new world");
    let (_, masked) = super::thin_edges(&app, &shown);
    assert!(masked.contains("Ink"), "rotated thin stroke must be masked once shown");
}

/// A curve that blends into the coloured part its sketch is drawn on gets the halo and keeps its
/// state colour (#28149); over an uncoloured or a hidden part nothing changes.
#[test]
fn a_sketch_curve_blending_into_its_coloured_host_gets_a_halo_and_keeps_its_colour() {
    let original_dark = solidcraft_theme::is_dark();
    for dark in [false, true] {
        solidcraft_theme::set_dark(dark);
        let tokens = solidcraft_theme::Tokens::get();
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let halo = super::c4(tokens.sketch_halo);
        let ink = super::c4(tokens.sketch_fixed);
        // (halo lines, lines in the finished-sketch colour) of a sketch on the top face.
        let drawn = |colour: Option<[u8; 3]>, hidden: bool| {
            let mut app = SolveApp::new(Session::default(), Services::default());
            app.run("solid.box", json!({"length":40,"width":30,"height":20})).unwrap();
            if let Some(c) = colour {
                app.run("appearance.assign", json!({"bodies":["Body1"],"color":c})).unwrap();
            }
            if hidden {
                app.run("browser.visibility", json!({"items":["Body1"],"visible":false})).unwrap();
                assert!(!super::body_shown(&app, "Body1"));
            }
            app.run("sketch.create", json!({"plane":{"face":[20,15,20]}})).unwrap();
            app.run("sketch.line", json!({"points":[[-4,0],[4,0]]})).unwrap();
            app.run("sketch.finish", json!({})).unwrap();
            crate::prefs::set(&mut app, &json!({"sketch_halo": false, "dimension_rim": false})).unwrap();
            let scene = super::build_sketch_scene(&app, &super::projection(&app, rect));
            let (lines, _) = scene.overlay.as_chunks::<{ crate::gpu::LINE_SIZE }>();
            let count = |c: [u8; 4]| lines.iter().filter(|line| line_color(&scene, *line) == c).count();
            (count(halo), count(ink))
        };
        let on_ink = [ink[0], ink[1], ink[2]];
        let (halos, cores) = drawn(Some(on_ink), false);
        assert!(halos > 0 && cores > 0, "dark {dark}: a curve over its own colour gets a halo and keeps its colour ({halos}, {cores})");
        let far = if dark { [10, 10, 10] } else { [250, 250, 250] };
        assert_eq!(drawn(Some(far), false).0, 0, "dark {dark}: a curve that reads gets none");
        assert_eq!(drawn(None, false).0, 0, "dark {dark}: an uncoloured host changes nothing");
        assert_eq!(drawn(Some(on_ink), true).0, 0, "dark {dark}: a hidden host changes nothing");
    }
    solidcraft_theme::set_dark(original_dark);
}

/// Preferences › Sketch › Sketch line thickness draws a sketch's curves thicker, construction
/// curves and the rim beneath them included, and redraws the sketch when it changes (#12374).
#[test]
fn sketch_curves_are_as_thick_as_the_preference_sets_them() {
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
    let mut app = SolveApp::new(Session::default(), Services::default());
    app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    app.run("sketch.line", json!({"points": [[-4, 0], [4, 0]]})).unwrap();
    app.run("sketch.line", json!({"points": [[-4, 2], [4, 2]], "construction": true})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    // Every width the sketch's lines are drawn at, thinnest first.
    let widths = |app: &SolveApp| {
        let scene = super::build_sketch_scene(app, &super::projection(app, rect));
        let (lines, _) = scene.overlay.as_chunks::<{ crate::gpu::LINE_SIZE }>();
        let mut widths: Vec<f32> = lines.iter().map(|line| f32::from_le_bytes([line[28], line[29], line[30], line[31]])).collect();
        widths.sort_by(f32::total_cmp);
        widths.dedup();
        widths
    };
    crate::prefs::set(&mut app, &json!({"sketch_halo": false, "dimension_rim": false})).unwrap();
    assert_eq!(widths(&app), [1.2, 2.0], "the default draws the usual widths");
    let usual = super::sketch_scene_key(&app, &super::projection(&app, rect));
    crate::prefs::set(&mut app, &json!({"sketch_line_scale": 2.0})).unwrap();
    assert_eq!(widths(&app), [2.4, 4.0]);
    assert_ne!(super::sketch_scene_key(&app, &super::projection(&app, rect)), usual, "the change redraws the sketch");
    crate::prefs::set(&mut app, &json!({"sketch_halo": true})).unwrap();
    assert_eq!(widths(&app), [2.4, 4.0, 4.4, 6.0], "the rim still shows a pixel on each side");
}
