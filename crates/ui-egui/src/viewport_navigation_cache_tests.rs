use super::*;

fn app() -> SolveApp {
    let mut session = solidcraft_engine_app::session();
    session.execute("solid.box", &json!({"length":40,"width":30,"height":20})).unwrap();
    let mut app = SolveApp::new(session, crate::Services::default());
    app.home.open = false;
    app.set_origin_shown(false);
    app.ui.show_grid = false;
    app.ui.ground_shadow = true;
    app.viewport.gpu =
        Some(GpuTarget { format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm, depth: None, samples: 1, tess: false, oit: false, edges: false });
    app.cam.pitch = 0.7;
    app
}

fn frame(app: &mut SolveApp, ctx: &egui::Context) {
    frame_events(app, ctx, vec![]);
}

fn frame_events(app: &mut SolveApp, ctx: &egui::Context, events: Vec<egui::Event>) {
    let mut output = ctx
        .run_ui(egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))), events, ..Default::default() }, |ui| {
            show(app, ui)
        });
    output.textures_delta.clear();
}

#[test]
fn body_rename_reuses_the_published_model_scene() {
    let ctx = crate::fonts::test_context();
    let mut app = app();
    app.run("component.create", json!({"name": "Support"})).unwrap();
    app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [50, 0, 0]})).unwrap();
    frame(&mut app, &ctx);
    let builds = app.viewport.scenes_built;
    assert!(builds > 0);
    let slots = app.viewport.palette.lock().unwrap().slots("Body1").unwrap();
    let mesh = app.session.world_state().unwrap().body("Body1").unwrap().mesh();

    for (command, params, name) in
        [("body.rename", json!({"body": "Body1", "name": "Panel"}), "Panel"), ("edit.undo", json!({}), "Body1"), ("edit.redo", json!({}), "Panel")]
    {
        app.run(command, params).unwrap();
        frame(&mut app, &ctx);
        assert_eq!(app.viewport.scenes_built, builds, "{command} rebuilt the model scene");
        assert_eq!(app.viewport.palette.lock().unwrap().slots(name), Some(slots));
        assert!(app.viewport.body_lines.lock().unwrap().contains_key(name));
        assert!(std::sync::Arc::ptr_eq(&app.session.world_state().unwrap().body(name).unwrap().mesh(), &mesh));
    }
}

#[test]
fn rename_keeps_instance_rows_in_each_view() {
    let mut session = solidcraft_engine_app::session();
    let component = session.execute("component.create", &json!({"name": "Support"})).unwrap()["component"].as_u64().unwrap();
    session.execute("solid.cylinder", &json!({"radius": 10, "height": 20, "body_name": "Sleeve"})).unwrap();
    session.execute("component.activate", &json!({"component": 0})).unwrap();
    session.execute("occurrence.copy", &json!({"component": component, "translate": [40, 0, 0]})).unwrap();
    let mut app = SolveApp::new(session, crate::Services::default());
    app.home.open = false;
    app.set_origin_shown(false);
    app.viewport.suspend_refinement = true;
    app.viewport.gpu =
        Some(GpuTarget { format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm, depth: None, samples: 1, tess: false, oit: false, edges: false });
    let ctx = crate::fonts::test_context();
    let mut views = [ViewScenes::default(), ViewScenes::default()];
    let mut original_rows = Vec::new();
    for view in &mut views {
        view.swap(&mut app.viewport);
        frame(&mut app, &ctx);
        let rows = app.viewport.last_scene.lock().unwrap().as_ref().unwrap().instance_rows.clone();
        assert_eq!(rows.len(), 2);
        original_rows.push(rows);
        view.swap(&mut app.viewport);
    }
    let builds = app.viewport.scenes_built;
    app.run("body.rename", json!({"body": "Sleeve", "name": "Bushing"})).unwrap();
    for (view, old_rows) in views.iter_mut().zip(original_rows) {
        view.swap(&mut app.viewport);
        frame(&mut app, &ctx);
        let rows = app.viewport.last_scene.lock().unwrap().as_ref().unwrap().instance_rows.clone();
        assert_eq!(rows.len(), old_rows.len());
        for (old, row) in old_rows.iter() {
            let new = format!("Bushing{}", old.strip_prefix("Sleeve").unwrap());
            assert_eq!(rows.get(&new), Some(row));
            assert!(!rows.contains_key(old));
        }
        assert_eq!(app.viewport.scenes_built, builds);
        view.swap(&mut app.viewport);
    }
}

#[test]
fn rename_into_a_hidden_group_rebuilds_the_scene() {
    use solidcraft_engine::doc::{BrowserEntry, BrowserGroup};

    let ctx = crate::fonts::test_context();
    let mut app = app();
    // The group kept a body name after that body was removed from the design.
    std::sync::Arc::make_mut(&mut app.session.doc).browser_groups.push(BrowserGroup {
        id: solidcraft_engine::doc::ids::ObjectId::numbered(42),
        name: "Hidden".into(),
        folder: "bodies".into(),
        items: vec![BrowserEntry::item("Panel")],
        ..Default::default()
    });
    app.session.visibility.hidden_folders.push("c0/g42".into());
    frame(&mut app, &ctx);
    assert!(app.viewport.body_lines.lock().unwrap().contains_key("Body1"));
    let before = app.viewport.scenes_built;

    app.run("body.rename", json!({"body": "Body1", "name": "Panel"})).unwrap();
    assert!(app.session.body_name_change().is_some());
    assert!(!app.session.body_visible("Panel"));
    frame(&mut app, &ctx);
    assert_eq!(app.viewport.scenes_built, before + 1);
    assert!(app.viewport.body_lines.lock().unwrap().is_empty());
}

#[test]
fn face_hover_and_clicks_follow_device_rotation_on_each_axis() {
    use crate::space_mouse::{DeviceMotion, Motion};
    for rotation in [[0.1, 0.0, 0.0], [0.0, 0.1, 0.0], [0.0, 0.0, 0.1]] {
        let ctx = crate::fonts::test_context();
        let mut app = app();
        app.cam.target = Vec3::new(20.0, 15.0, 10.0);
        frame(&mut app, &ctx);
        let p = projection(&app, app.viewport.rect.unwrap()).to_screen(app.cam.target).unwrap();
        let turn = |app: &mut SolveApp| {
            app.viewport.device_motion = Some(DeviceMotion { motion: Motion { translation: [0.0; 3], rotation }, seconds: 0.016 });
        };
        let before = app.cam;
        for pressed in [None, Some(true), Some(false)] {
            turn(&mut app);
            let mut events = vec![egui::Event::PointerMoved(p)];
            if let Some(pressed) = pressed {
                events.push(egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() });
            }
            frame_events(&mut app, &ctx, events);
            let proj = projection(&app, app.viewport.rect.unwrap());
            let (expected, _) = candidate(&app, &pick(&app, &proj, p)).unwrap();
            assert!(matches!(expected, Hit::Face { .. }));
            assert_eq!(app.viewport.hover, Some(expected));
        }
        assert_ne!(app.cam, before);
        let proj = projection(&app, app.viewport.rect.unwrap());
        let (_, expected) = candidate(&app, &pick(&app, &proj, p)).unwrap();
        assert_eq!(app.session.selection, vec![expected]);
    }
}

/// Crossing the ground used to rebuild every body even with the shadow switched off.
#[test]
fn flips_reuse_the_model_and_only_switch_shadow_visibility() {
    for (shadow, ao) in [false, true].into_iter().flat_map(|shadow| [false, true].map(|ao| (shadow, ao))) {
        let ctx = crate::fonts::test_context();
        let mut app = app();
        app.ui.ground_shadow = shadow;
        app.preferences.ambient_occlusion = ao;
        frame(&mut app, &ctx);
        let model_key = app.viewport.key;
        let above = app.viewport.sketch_slot.lock().unwrap().take().unwrap();
        assert_eq!(!above.shadow.is_empty(), shadow);
        let geometry = shadow_geometry(&app, &app.session.world_state().unwrap());
        app.viewport.slot.lock().unwrap().take();
        app.cam.pitch = -0.7;
        frame(&mut app, &ctx);
        assert_eq!(app.viewport.key, model_key);
        assert!(app.viewport.slot.lock().unwrap().is_none(), "a camera flip must not rebuild or upload the model");
        let below = app.viewport.sketch_slot.lock().unwrap().take().unwrap();
        assert!(below.shadow.is_empty(), "the ground shadow is hidden from below");
        app.cam.pitch = 0.7;
        frame(&mut app, &ctx);
        assert!(app.viewport.slot.lock().unwrap().is_none());
        let again = app.viewport.sketch_slot.lock().unwrap().take().unwrap();
        if shadow {
            assert!(
                std::sync::Arc::ptr_eq(&geometry.bytes, &shadow_geometry(&app, &app.session.world_state().unwrap()).bytes),
                "returning above reuses the shadow geometry"
            );
            assert_eq!(above.shadow, again.shadow);
            assert_eq!(above.palette.entries(), again.palette.entries(), "cached shadow indices keep their colours");
            assert!(!again.palette.is_empty());
            assert!(!again.shadow.is_empty());
            assert!(again.merged().trans.is_empty(), "the shadow stays in its dedicated pass");
        }
        app.ui.ground_shadow = !shadow;
        frame(&mut app, &ctx);
        assert!(app.viewport.slot.lock().unwrap().is_none(), "toggling a shadow must not rebuild the model");
        let toggled = app.viewport.sketch_slot.lock().unwrap().take().unwrap();
        assert_eq!(!toggled.shadow.is_empty(), !shadow);
        app.preferences.ambient_occlusion = !ao;
        frame(&mut app, &ctx);
        assert!(app.viewport.slot.lock().unwrap().is_none(), "toggling AO must not rebuild model geometry");
    }
}

#[test]
fn shadow_cache_follows_visibility_and_world_up() {
    let mut app = app();
    let st = app.session.world_state().unwrap();
    let first = shadow_geometry(&app, &st);
    assert!(!first.bytes.is_empty());
    app.session.visibility.hidden_bodies.push("Body1".into());
    let hidden = shadow_geometry(&app, &st);
    assert_ne!(first.key, hidden.key);
    assert!(hidden.bytes.is_empty());
    app.session.visibility.hidden_bodies.clear();
    app.cam.up = solidcraft_viewport::UpAxis::Y;
    let turned = shadow_geometry(&app, &st);
    assert_ne!(first.key, turned.key);
    assert_ne!(first.bytes, turned.bytes);
}

#[test]
fn projected_shadow_visibility_reuses_model_batches_and_projection_geometry() {
    let ctx = crate::fonts::test_context();
    let mut app = app();
    app.preferences.ground_shadow_style = crate::prefs::GroundShadowStyle::Projected;
    frame(&mut app, &ctx);
    let model_key = app.viewport.key;
    let state = app.session.world_state().unwrap();
    let projection = shadow_geometry(&app, &state).projection.unwrap();
    app.viewport.slot.lock().unwrap().take();
    for pitch in [-0.7, 0.7] {
        app.cam.pitch = pitch;
        frame(&mut app, &ctx);
        assert_eq!(app.viewport.key, model_key);
        assert!(app.viewport.slot.lock().unwrap().is_none());
        assert!(std::sync::Arc::ptr_eq(&projection, &shadow_geometry(&app, &state).projection.unwrap()));
    }
    app.ui.ground_shadow = false;
    frame(&mut app, &ctx);
    assert!(app.viewport.slot.lock().unwrap().is_none());
    assert!(app.viewport.sketch_slot.lock().unwrap().take().unwrap().projected_shadow.is_none());
    app.ui.ground_shadow = true;
    frame(&mut app, &ctx);
    assert!(app.viewport.slot.lock().unwrap().is_none());
    assert!(std::sync::Arc::ptr_eq(&projection, &shadow_geometry(&app, &state).projection.unwrap()));
}

#[test]
fn face_feedback_reuses_geometry_but_retains_fresh_pick_points() {
    let mut app = app();
    app.viewport.hover = Some(Hit::Face { body: "Body1".into(), index: 0, point: Vec3::new(10.0, 0.0, 5.0) });
    let key = highlight_geometry_key(&app);
    let first = build_highlight(&app);
    let fresh = Vec3::new(20.0, 0.0, 5.0);
    app.viewport.hover = Some(Hit::Face { body: "Body1".into(), index: 0, point: fresh });
    app.cam.pitch = -0.4;
    assert_eq!(highlight_geometry_key(&app), key);
    let again = build_highlight(&app);
    assert!(std::sync::Arc::ptr_eq(&first.blocks[0].bytes, &again.blocks[0].bytes));
    assert!(
        matches!(hit_sel(app.viewport.hover.as_ref().unwrap()),Some(Sel::Face { point,.. }) if point==fresh),
        "clicks keep the new intersection point"
    );
    app.viewport.hover = Some(Hit::Face { body: "Body1".into(), index: 1, point: fresh });
    assert_ne!(highlight_geometry_key(&app), key, "moving to another face invalidates feedback");
    app.viewport.hover = None;
    assert_ne!(highlight_geometry_key(&app), key, "leaving the model clears feedback");
}

/// A STEP opens with its assembly placement active. Re-expanding all descendants for every
/// new hover used to dominate the frame; cached membership must still follow real edits.
#[test]
fn active_assembly_membership_is_reused_and_follows_edits_and_activation() {
    let mut s = solidcraft_engine_app::session();
    let a = s.execute("component.create", &json!({"name":"A"})).unwrap()["component"].as_u64().unwrap();
    s.execute("solid.box", &json!({"length":10,"width":10,"height":10})).unwrap();
    s.execute("component.create", &json!({"name":"Child"})).unwrap();
    s.execute("solid.box", &json!({"length":5,"width":5,"height":5})).unwrap();
    s.execute("component.activate", &json!({"component":0})).unwrap();
    let b = s.execute("component.create", &json!({"name":"B"})).unwrap()["component"].as_u64().unwrap();
    s.execute("solid.box", &json!({"length":4,"width":4,"height":4})).unwrap();
    let path = s.doc.first_path(a);
    s.execute("component.activate", &json!({"component":a,"path":path,"occurrence":path.last()})).unwrap();
    let mut app = SolveApp::new(s, crate::Services::default());
    let first = active_body_names(&app).unwrap();
    assert_eq!(first.len(), 2, "the child belongs to the active assembly too");
    app.cam.pitch = -0.5;
    let again = active_body_names(&app).unwrap();
    assert!(std::sync::Arc::ptr_eq(&first, &again));
    let world = app.session.world_state().unwrap();
    assert_eq!(world.bodies.iter().filter(|body| body_faded(&app, body, &Some(again.clone()))).count(), 1);
    app.session.execute("solid.box", &json!({"length":3,"width":3,"height":3})).unwrap();
    let edited = active_body_names(&app).unwrap();
    assert_eq!(edited.len(), 3);
    assert!(!std::sync::Arc::ptr_eq(&first, &edited));
    let path = app.session.doc.first_path(b);
    app.session.execute("component.activate", &json!({"component":b,"path":path,"occurrence":path.last()})).unwrap();
    let other = active_body_names(&app).unwrap();
    assert_eq!(other.len(), 1);
    assert!(other.is_disjoint(&edited));
    app.session.execute("component.activate", &json!({"component":0})).unwrap();
    assert!(active_body_names(&app).is_none());
    assert!(app.viewport.active_bodies.lock().unwrap().is_none());
}

/// Opening has a complete evaluated world, but only ready meshes belong to the picture.
#[test]
fn opening_does_not_draw_bodies_before_their_meshes_are_shown() {
    let mut app = app();
    assert!(!app.session.world_state().unwrap().bodies.is_empty());
    crate::open_meshing::start(&mut app, None);
    assert!(crate::open_meshing::shown_world(&app).bodies.is_empty());
    // No refresh has published any body yet, even if the background worker has finished.
    assert!(build_scene(&app).blocks.is_empty(), "the model uses the opening picture");
    let proj = projection(&app, Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0)));
    assert!(build_sketch_scene(&app, &proj).shadow.is_empty(), "the shadow uses that same picture");
}

/// While a design opens, each picture holds the bodies meshed so far in the order they were
/// meshed, with the rest of the world's state: built from the picture before when nothing else
/// holds it (the new bodies added), copied when something does (which keeps its own bodies),
/// never by copying the whole world first.
#[test]
fn opening_shows_the_bodies_meshed_so_far_in_order_adding_to_the_picture_before() {
    let mut s = solidcraft_engine_app::session();
    for k in 0..5 {
        s.execute("solid.box", &json!({"length":10,"width":10,"height":10,"corner":[20 * k, 0, 0],"operation":"new"})).unwrap();
    }
    let mut app = SolveApp::new(s, crate::Services::default());
    app.viewport.gpu =
        Some(GpuTarget { format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm, depth: None, samples: 1, tess: false, oit: false, edges: false });
    let world = crate::open_meshing::session_world(&app.session);
    assert_eq!(world.bodies.len(), 5);
    crate::open_meshing::without_threads(|| crate::open_meshing::start(&mut app, None));
    let names = |st: &solidcraft_engine::doc::ModelState| st.bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
    let of = |order: &[usize]| order.iter().map(|&i| world.bodies[i].name.clone()).collect::<Vec<_>>();
    let mut now = 1e6;
    let mut show = |app: &mut SolveApp, order: &[usize]| {
        crate::open_meshing::set_ready(app, order);
        now += 1e6;
        crate::open_meshing::refresh(app, now);
        crate::open_meshing::shown_world(app)
    };
    let first = show(&mut app, &[3, 1]);
    assert_eq!(names(&first), of(&[3, 1]));
    assert_eq!(first.body_counter, world.body_counter, "the rest of the world's state with them");
    drop(first);
    let second = show(&mut app, &[3, 1, 0]);
    assert_eq!(names(&second), of(&[3, 1, 0]), "the new body added after the others");
    // Held elsewhere, the picture keeps its own bodies; the next is copied.
    let third = show(&mut app, &[3, 1, 0, 4, 2]);
    assert_eq!(names(&third), of(&[3, 1, 0, 4, 2]));
    assert_eq!(names(&second), of(&[3, 1, 0]), "the picture held before is as it was");
}

/// Opening a part placed many times makes, off the window's thread, the plan mesh its copies
/// are drawn from at a finer display quality (their part's, made once): the first frames would
/// otherwise plan every part there, which held a hundred-times assembly's window for most of a
/// minute.
#[test]
fn opening_makes_the_plan_mesh_of_a_part_placed_many_times_once_for_its_copies() {
    let mut s = solidcraft_engine_app::session();
    let part = s.execute("component.create", &json!({"name":"Part","grounded":false})).unwrap()["component"].clone();
    s.execute("solid.cylinder", &json!({"base":[0,0,0],"radius":5,"height":20})).unwrap();
    s.execute("component.activate", &json!({"component":0})).unwrap();
    for k in 1..=3 {
        s.execute("occurrence.copy", &json!({"component":part,"translate":[0,40 * k,0]})).unwrap();
    }
    let world = s.world_state().unwrap();
    let repeated = crate::open_meshing::repeated_parts(&world);
    assert_eq!(repeated.len(), 1, "one part, defined once and placed three times more");
    let q = solidcraft_engine::doc::display_quality::DisplayQuality::Fine;
    let copies: Vec<_> = world.bodies.iter().filter(|b| b.placed_definition().is_some()).collect();
    assert_eq!(copies.len(), 3);
    assert!(copies.iter().all(|b| !b.plan_mesh_in_place_made(q)));
    crate::open_meshing::warm(copies[0], true, false, &repeated, q);
    assert!(copies.iter().all(|b| b.plan_mesh_in_place_made(q)), "every copy's is its part's, made once");
}

/// While a design opens, a copy of a part placed many times that is shown before the part's other
/// copies is still drawn as an instance, as opening counted it, and not planned on the window's
/// thread: counted over the bodies shown so far, it was the part's only copy.
#[test]
fn a_copy_shown_before_its_parts_other_copies_is_still_drawn_as_an_instance() {
    let mut s = solidcraft_engine_app::session();
    let part = s.execute("component.create", &json!({"name":"Part","grounded":false})).unwrap()["component"].clone();
    s.execute("solid.cylinder", &json!({"base":[0,0,0],"radius":5,"height":20})).unwrap();
    s.execute("component.activate", &json!({"component":0})).unwrap();
    for k in 1..=3 {
        s.execute("occurrence.copy", &json!({"component":part,"translate":[0,40 * k,0]})).unwrap();
    }
    let mut app = SolveApp::new(s, crate::Services::default());
    let world = app.session.world_state().unwrap();
    let first = world.bodies.iter().position(|b| b.placed_definition().is_some()).unwrap();
    crate::open_meshing::start(&mut app, None);
    crate::open_meshing::show_only(&mut app, &[first]);
    let shown = crate::open_meshing::shown_world(&app);
    assert_eq!(shown.bodies.len(), 1, "one copy shown so far");
    assert!(repeated_copy(&app, &shown.bodies[0]), "drawn as an instance of its part, as opening counted it");
}

/// The mesher working ahead of the first frames also works out each body's box, which framing
/// the view reads for every body once they are all shown: on the window thread, a placed copy's box
/// moved every point of its part's mesh (a second for a hundred copies of a large assembly).
#[test]
fn opening_works_out_each_placed_copys_box_off_the_window_thread() {
    let mut s = solidcraft_engine_app::session();
    let part = s.execute("component.create", &json!({"name":"Part","grounded":false})).unwrap()["component"].clone();
    s.execute("solid.cylinder", &json!({"base":[0,0,0],"radius":5,"height":20})).unwrap();
    s.execute("component.activate", &json!({"component":0})).unwrap();
    for k in 1..=3 {
        s.execute("occurrence.copy", &json!({"component":part,"translate":[0,40 * k,0]})).unwrap();
    }
    let world = s.world_state().unwrap();
    assert!(world.bodies.iter().all(|b| !b.mesh_bounds_made()));
    let repeated = crate::open_meshing::repeated_parts(&world);
    let q = solidcraft_engine::doc::display_quality::DisplayQuality::Normal;
    for b in &world.bodies {
        crate::open_meshing::warm(b, false, false, &repeated, q);
    }
    assert!(world.bodies.iter().all(|b| b.mesh_bounds_made()), "every body's box, ahead of framing");
    // A world state built again from the same placements keeps them.
    let again = s.world_state().unwrap();
    assert!(again.bodies.iter().all(|b| b.mesh_bounds_made()));
}

fn wireframe_cylinder() -> SolveApp {
    let mut s = solidcraft_engine_app::session();
    s.execute("sketch.create", &json!({"plane":"XY"})).unwrap();
    s.execute("sketch.circle.center", &json!({"center":[0,0],"radius":10})).unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();
    s.execute("solid.extrude", &json!({"distance":20})).unwrap();
    wireframe_view(s)
}

/// `session` in Wireframe, seen level from the front without perspective.
fn wireframe_view(session: solidcraft_engine::Session) -> SolveApp {
    let mut app = SolveApp::new(session, crate::Services::default());
    app.set_origin_shown(false);
    app.ui.show_grid = false;
    app.ui.ground_shadow = false;
    app.ui.visual_style = 2;
    app.cam.pitch = 0.0;
    app.cam.yaw = 0.0;
    app.cam.fov = 0.0;
    app
}

fn settle_wireframe(app: &mut SolveApp) {
    for _ in 0..1000 {
        let proj = projection(app, Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0)));
        refresh_sketch_scene(app, &proj);
        if !app.viewport.wireframe.busy() {
            return;
        }
    }
    panic!("wireframe work did not finish");
}

#[test]
fn wireframe_silhouettes_follow_orbit_without_changing_rims_or_model_buffers() {
    let mut app = wireframe_cylinder();
    let key = scene_key(&app);
    let rims = build_scene(&app).merged().lines;
    assert!(!rims.is_empty(), "circular rims were already drawn");
    settle_wireframe(&mut app);
    let sides = app.viewport.wireframe.segments().to_vec();
    let vertical_length: f64 = sides.iter().filter(|[a, b]| (a.z - b.z).abs() > 1e-6).map(|[a, b]| a.dist(*b)).sum();
    assert!((vertical_length - 40.0).abs() < 1e-6, "two 20 mm cylinder sides: {vertical_length}");
    let drawn = app.viewport.sketch_slot.lock().unwrap().as_ref().unwrap().clone().merged();
    assert_eq!(drawn.lines.len(), sides.len() * crate::gpu::LINE_SIZE);
    assert!(drawn.tris.is_empty(), "wireframe outlines must not restore shaded faces");
    app.cam.yaw += 0.7;
    settle_wireframe(&mut app);
    assert_ne!(app.viewport.wireframe.segments(), sides);
    assert_eq!(scene_key(&app), key, "orbit must not invalidate the model buffers");
    assert_eq!(build_scene(&app).merged().lines, rims, "authored rims are unchanged");
    app.session.visibility.hidden_bodies.push("Body1".into());
    settle_wireframe(&mut app);
    assert!(app.viewport.wireframe.segments().is_empty(), "hidden bodies contribute no silhouette");
    app.session.visibility.hidden_bodies.clear();
    settle_wireframe(&mut app);
    assert!(!app.viewport.wireframe.segments().is_empty());
    app.ui.visual_style = 0;
    settle_wireframe(&mut app);
    assert!(app.viewport.wireframe.model().is_none(), "leaving Wireframe releases its cache");
    assert!(app.viewport.wireframe.segments().is_empty());
}

fn near_segments(a: &[[Vec3; 2]], b: &[[Vec3; 2]]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.iter().zip(b).all(|(p, q)| p.dist(*q) < 1e-9))
}

/// A base, and a round arm beside it that a revolute joint turns about Z, in Wireframe; with the joint.
fn wireframe_arm() -> (SolveApp, serde_json::Value) {
    let mut s = solidcraft_engine_app::session();
    for (name, command, shape) in [
        ("Base", "solid.box", json!({"length":20,"width":20,"height":5})),
        ("Arm", "solid.cylinder", json!({"base":[30,0,0],"radius":5,"height":20})),
    ] {
        s.execute("component.activate", &json!({"component":"root"})).unwrap();
        s.execute("component.create", &json!({"name":name})).unwrap();
        s.execute(command, &shape).unwrap();
    }
    s.execute("component.activate", &json!({"component":"root"})).unwrap();
    s.execute("occurrence.ground", &json!({"occurrence":"Base:1","grounded":true})).unwrap();
    let at = |part: &str| json!({"occurrence":part,"point":[0,0,0],"z":[0,0,1]});
    let joint = s.execute("joint.create", &json!({"type":"revolute","a":at("Arm:1"),"b":at("Base:1")})).unwrap()["joint"].clone();
    (wireframe_view(s), joint)
}

/// #46246: in Wireframe, a part Drive Joints poses lost the side outlines of its round faces until
/// the drive was applied. They are the ones the view draws once it is, and follow each value.
#[test]
fn wireframe_outlines_follow_a_part_drive_joints_poses() {
    use crate::dialogs::Kind;
    use crate::dialogs_assembly::Asm;
    let outlines = |app: &mut SolveApp| {
        settle_wireframe(app);
        app.viewport.wireframe.segments().to_vec()
    };
    let (mut app, _) = wireframe_arm();
    let rest = outlines(&mut app);
    app.start("joint.drive");
    let ctx = egui::Context::default();
    for value in ["40.3 deg", "80.7 deg"] {
        let (mut applied, joint) = wireframe_arm();
        applied.run("joint.drive", json!({"joint":joint,"values":[value]})).unwrap();
        let applied = outlines(&mut applied);
        // The base reaches 29 mm from the joint's axis, the arm's sides past 30.
        assert!(applied.iter().any(|[a, _]| Vec3::new(a.x, a.y, 0.0).len() > 30.0), "the arm has outlines");
        assert!(!near_segments(&applied, &rest), "{value} moves them");

        let Some(Kind::Assembly(Asm::Drive { values, .. })) = app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("Drive Joints is open") };
        values[0] = value.into();
        for _ in 0..3 {
            crate::preview::update(&mut app, &ctx);
            app.preview.wait_for_worker();
        }
        crate::preview::update(&mut app, &ctx);
        assert_eq!(app.preview.effective_replaced().len(), 1, "the preview draws the arm");
        let posed = outlines(&mut app);
        assert!(near_segments(&posed, &applied), "{value}: {} segments in the preview, {} once applied", posed.len(), applied.len());
    }
    // Hidden for a pick, the part is drawn where it stands.
    app.preview.rolled_back = true;
    assert!(near_segments(&outlines(&mut app), &rest), "the preview is hidden");
    app.preview.rolled_back = false;
    app.dialog = None;
    crate::preview::update(&mut app, &ctx);
    assert!(near_segments(&outlines(&mut app), &rest), "the drive is cancelled");
}

/// A Move in Wireframe drew what it moves by its edges alone too.
#[test]
fn wireframe_outlines_follow_a_body_move_previews() {
    let mut app = wireframe_cylinder();
    settle_wireframe(&mut app);
    let rest = app.viewport.wireframe.segments().to_vec();
    let revision = app.session.revision;
    for (key, x) in [(1, 30.0), (2, 45.0)] {
        let cmds = [("solid.move".to_string(), json!({"bodies":["Body1"],"translate":[x, 0, 7]}))];
        let built = crate::move_preview::MovePreview::default().compute(&app, &cmds, crate::preview::colors(&app)).unwrap().unwrap();
        app.preview.show_joint_drive(key, 0.0, built, "solid.move", revision);
        settle_wireframe(&mut app);
        let moved: Vec<_> = rest.iter().map(|s| s.map(|p| p + Vec3::new(x, 0.0, 7.0))).collect();
        assert!(!moved.is_empty() && near_segments(app.viewport.wireframe.segments(), &moved), "moved by {x}");
    }
    app.preview.clear();
    settle_wireframe(&mut app);
    assert!(near_segments(app.viewport.wireframe.segments(), &rest));
}

/// A part posed anew on every frame still gets its topology prepared: a pose cancels nothing.
#[test]
fn wireframe_silhouette_preparation_survives_poses() {
    use crate::wireframe_silhouettes::{Outlines, Source};
    use solidcraft_engine::doc::IDENTITY;
    let app = wireframe_cylinder();
    let mesh = app.session.world_state().unwrap().bodies[0].mesh();
    let at = |x: f64| {
        let mut placement = IDENTITY;
        placement[3][0] = x;
        [(mesh.clone(), placement)]
    };
    let step = |outlines: &mut Outlines, posed: &[(std::sync::Arc<solidcraft_engine::geom::Mesh>, Mat)]| {
        outlines.set_posed(posed);
        outlines.advance(&app.cam, 7, |i| Source::new(posed.get(i)?.0.clone(), posed.get(i)?.1));
    };
    let settle = |outlines: &mut Outlines, x: f64| {
        for frames in 1..100_000 {
            step(outlines, &at(x));
            if !outlines.busy() {
                return frames;
            }
        }
        panic!("the outlines of a posed body did not finish");
    };
    let mut still = Outlines::default();
    still.set_model(Some(1), 0);
    let whole = settle(&mut still, 50.0);
    assert!(!still.segments().is_empty());
    let mut driven = Outlines::default();
    driven.set_model(Some(1), 0);
    for frame in 0..whole {
        step(&mut driven, &at(f64::from(frame) / 10.0));
    }
    assert!(settle(&mut driven, 50.0) < whole, "only the classification was left");
    assert_eq!(driven.segments(), still.segments());
    driven.set_posed(&[]);
    assert!(!driven.busy() && driven.segments().is_empty(), "no preview, no outlines of it");
}

/// A new pose leaves the outlines of the bodies that stand where they are, in the same frame, and
/// another view draws both again.
#[test]
fn wireframe_silhouettes_of_standing_bodies_stay_while_another_is_posed() {
    use crate::wireframe_silhouettes::{Outlines, Source};
    use solidcraft_engine::doc::IDENTITY;
    let mut app = wireframe_cylinder();
    let mesh = app.session.world_state().unwrap().bodies[0].mesh();
    let at = |x: f64| {
        let mut placement = IDENTITY;
        placement[3][0] = x;
        placement
    };
    let settle = |outlines: &mut Outlines, cam: &Camera, x: f64| {
        for _ in 0..100_000 {
            outlines.advance(cam, 7, |i| Source::new(mesh.clone(), at(if i == 0 { 0.0 } else { x })));
            if !outlines.busy() {
                return outlines.segments().to_vec();
            }
        }
        panic!("the outlines did not finish");
    };
    let mut outlines = Outlines::default();
    outlines.set_model(Some(1), 1);
    let standing = settle(&mut outlines, &app.cam, 0.0);
    assert!(!standing.is_empty());
    for x in [50.0, 80.0] {
        outlines.set_posed(&[(mesh.clone(), at(x))]);
        assert_eq!(outlines.segments(), standing, "the standing body keeps its outlines");
        let both = settle(&mut outlines, &app.cam, x);
        let (first, posed) = both.split_at(standing.len());
        assert_eq!(first, standing);
        let moved: Vec<_> = standing.iter().map(|s| s.map(|p| p + Vec3::new(x, 0.0, 0.0))).collect();
        assert!(near_segments(posed, &moved), "the posed body's stand at {x}");
        assert_eq!(outlines.lines().count(), both.len());
    }
    app.cam.yaw += 0.7;
    let turned = settle(&mut outlines, &app.cam, 80.0);
    let (first, posed) = turned.split_at(turned.len() / 2);
    assert_ne!(first, standing, "another view has other outlines");
    let moved: Vec<_> = first.iter().map(|s| s.map(|p| p + Vec3::new(80.0, 0.0, 0.0))).collect();
    assert!(near_segments(posed, &moved), "of both bodies");
    outlines.set_posed(&[]);
    assert_eq!(outlines.segments(), first, "without the preview the standing body's are left");
}

#[test]
fn wireframe_silhouette_work_is_bounded_and_shared_placements_draw_in_world_space() {
    use crate::wireframe_silhouettes::{Outlines, Source};
    use solidcraft_engine::doc::IDENTITY;
    let app = wireframe_cylinder();
    let mesh = app.session.world_state().unwrap().bodies[0].mesh();
    let mut shifted = IDENTITY;
    shifted[3][0] = 100.0;
    let mut outlines = Outlines::default();
    outlines.set_model(Some(1), 2);
    let source = |index| Source::new(mesh.clone(), if index == 0 { IDENTITY } else { shifted });
    let mesh_owners = std::sync::Arc::strong_count(&mesh);
    assert_eq!(outlines.advance(&app.cam, 0, source), 0);
    assert!(outlines.busy());
    let mut frames = 0;
    while outlines.busy() {
        assert!(outlines.advance(&app.cam, 7, source) <= 7);
        frames += 1;
        assert!(frames < 100_000);
    }
    assert!(frames > 1, "the work must continue across frames");
    assert_eq!(std::sync::Arc::strong_count(&mesh), mesh_owners, "cached topology must not retain obsolete mesh buffers");
    let left: Vec<_> = outlines.segments().iter().filter(|s| s[0].x < 50.0).copied().collect();
    let right: Vec<_> = outlines.segments().iter().filter(|s| s[0].x > 50.0).map(|s| s.map(|p| p - Vec3::new(100.0, 0.0, 0.0))).collect();
    assert_eq!(left.len(), right.len());
    assert!(!left.is_empty());
    for (a, b) in left.iter().zip(right) {
        assert!(a.iter().zip(b).all(|(p, q)| p.dist(q) < 1e-12));
    }
    let generation = outlines.generation();
    assert_eq!(outlines.advance(&app.cam, 100, source), 0, "a stationary completed view does no work");
    assert_eq!(outlines.generation(), generation);
}

#[test]
fn wireframe_silhouette_preparation_survives_orbits_and_cancels_incrementally() {
    use crate::wireframe_silhouettes::{Outlines, Source};
    use solidcraft_engine::doc::IDENTITY;
    let mut app = wireframe_cylinder();
    let mesh = app.session.world_state().unwrap().bodies[0].mesh();
    let source = |_| Source::new(mesh.clone(), IDENTITY);
    let mut outlines = Outlines::default();
    outlines.set_model(Some(1), 1);
    for _ in 0..20 {
        app.cam.yaw += 0.1;
        assert!(outlines.advance(&app.cam, 3, source) <= 3);
    }
    let settle = |outlines: &mut Outlines| {
        for _ in 0..100_000 {
            assert!(outlines.advance(&app.cam, 7, source) <= 7);
            if !outlines.busy() {
                return;
            }
        }
        panic!("bounded silhouette job failed to settle");
    };
    settle(&mut outlines);
    let mut fresh = Outlines::default();
    fresh.set_model(Some(1), 1);
    settle(&mut fresh);
    assert_eq!(outlines.segments(), fresh.segments(), "orbits must not corrupt unfinished adjacency");
    let mut canceled = Outlines::default();
    canceled.set_model(Some(1), 1);
    canceled.advance(&app.cam, 10, source);
    canceled.set_model(None, 0);
    assert!(canceled.busy(), "retire unfinished adjacency over subsequent frames");
    settle(&mut canceled);
    assert!(canceled.segments().is_empty());
    let mut hidden = Outlines::default();
    hidden.set_model(Some(2), 100_000);
    let mut discovered = 0;
    hidden.advance(&app.cam, 7, |_| {
        discovered += 1;
        None
    });
    assert_eq!(discovered, 7, "hidden and empty bodies cannot bypass the discovery budget");
}

#[test]
fn orbit_skips_origin_occlusion_raycasts_and_recomputes_when_rested() {
    use std::sync::atomic::Ordering;
    let ctx = crate::fonts::test_context();
    let mut app = app();
    app.set_origin_shown(true);
    app.ui.show_grid = true;
    app.fit_view();
    // First resting frame computes exact origin occlusion once.
    frame(&mut app, &ctx);
    let after_first = app.viewport.origin_hidden_evals.load(Ordering::Relaxed);
    assert_eq!(after_first, 1, "first resting frame evaluates origin occlusion once");
    // Repeated still frames reuse the cached occlusion without re-running raycasts.
    frame(&mut app, &ctx);
    frame(&mut app, &ctx);
    assert_eq!(app.viewport.origin_hidden_evals.load(Ordering::Relaxed), after_first, "still frames reuse cached origin occlusion");
    // Actively orbiting with the right mouse button skips origin occlusion raycasts every frame.
    let rect = app.viewport.rect.unwrap();
    let at = rect.center();
    let none = egui::Modifiers::NONE;
    frame_events(&mut app, &ctx, vec![egui::Event::PointerMoved(at)]);
    frame_events(
        &mut app,
        &ctx,
        vec![egui::Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed: true, modifiers: none }],
    );
    let yaw_before = app.cam.yaw;
    let evals_before_drag = app.viewport.origin_hidden_evals.load(Ordering::Relaxed);
    for i in 1..=10 {
        let p = at + vec2(i as f32 * 8.0, 0.0);
        frame_events(&mut app, &ctx, vec![egui::Event::PointerMoved(p)]);
    }
    assert_ne!(app.cam.yaw, yaw_before, "right drag orbited the camera");
    assert_eq!(
        app.viewport.origin_hidden_evals.load(Ordering::Relaxed),
        evals_before_drag,
        "orbiting frames must not raycast bodies for the origin dot"
    );
    // Releasing the mouse button ends navigation and immediately recomputes exact occlusion.
    let end = at + vec2(80.0, 0.0);
    frame_events(
        &mut app,
        &ctx,
        vec![egui::Event::PointerButton { pos: end, button: egui::PointerButton::Secondary, pressed: false, modifiers: none }],
    );
    assert_eq!(
        app.viewport.origin_hidden_evals.load(Ordering::Relaxed),
        evals_before_drag + 1,
        "releasing orbit recomputes exact origin occlusion once"
    );
    // Hovering without moving the camera still reuses the new cached result.
    frame_events(&mut app, &ctx, vec![egui::Event::PointerMoved(end + vec2(10.0, 5.0))]);
    assert_eq!(
        app.viewport.origin_hidden_evals.load(Ordering::Relaxed),
        evals_before_drag + 1,
        "pointer motion over a still view reuses cached origin occlusion"
    );
}

/// #39544: which annotations end behind the model is looked up for a view at rest, once, never while
/// the view turns: turning a large model casts no rays for them.
#[test]
fn orbiting_looks_up_no_hidden_annotations_until_the_view_rests() {
    use std::sync::atomic::Ordering;
    let ctx = crate::fonts::test_context();
    let mut s = solidcraft_engine_app::session();
    s.execute("solid.box", &json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"})).unwrap();
    let plane = s.execute("annotation.plane.add", &json!({"on": {"view": "front"}})).unwrap()["plane"].clone();
    s.execute("annotation.datum.add", &json!({"plane": plane, "controls": {"face": [40, 40, 15]}, "at": [40, 50]})).unwrap();
    let mut app = SolveApp::new(s, crate::Services::default());
    app.fit_view();
    let lookups = |app: &SolveApp| app.viewport.leader_end_evals.load(Ordering::Relaxed);
    frame(&mut app, &ctx);
    let first = lookups(&app);
    assert!(first >= 1, "looked up for the first view");
    frame(&mut app, &ctx);
    frame(&mut app, &ctx);
    let still = lookups(&app);
    frame(&mut app, &ctx);
    assert_eq!(lookups(&app), still, "a still view keeps the answer");
    let at = app.viewport.rect.unwrap().center();
    let button = |pos, pressed| {
        let modifiers = egui::Modifiers::NONE;
        vec![egui::Event::PointerButton { pos, button: egui::PointerButton::Secondary, pressed, modifiers }]
    };
    frame_events(&mut app, &ctx, vec![egui::Event::PointerMoved(at)]);
    frame_events(&mut app, &ctx, button(at, true));
    let (yaw, before) = (app.cam.yaw, lookups(&app));
    for i in 1..=10 {
        frame_events(&mut app, &ctx, vec![egui::Event::PointerMoved(at + vec2(i as f32 * 8.0, 0.0))]);
    }
    assert_ne!(app.cam.yaw, yaw, "the drag turned the view");
    assert_eq!(lookups(&app), before, "none while it turned");
    frame_events(&mut app, &ctx, button(at + vec2(80.0, 0.0), false));
    assert_eq!(lookups(&app), before + 1, "once when it came to rest");
}

#[test]
fn origin_hidden_by_body_culls_bodies_behind_origin_and_keeps_front_occluders() {
    let mut s = solidcraft_engine_app::session();
    // With yaw = 0, pitch = 0, Camera::back() is -Y, so the eye sits at (0, -80, 0) looking along +Y.
    // Place a body strictly behind the origin along the view ray (y in [30, 40]).
    s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [-5, 30, -5], "operation": "new"})).unwrap();
    let mut app = SolveApp::new(s, crate::Services::default());
    app.cam.target = Vec3::ZERO;
    app.cam.yaw = 0.0;
    app.cam.pitch = 0.0;
    app.cam.distance = 80.0;
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
    let proj = projection(&app, rect);
    assert!(!origin_hidden_by_body(&app, &proj, None), "body behind the origin does not hide it");
    // Now add a body strictly in front of the origin (y in [-30, -20], between eye at -80 and origin at 0).
    app.session.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [-5, -30, -5], "operation": "new"})).unwrap();
    let proj = projection(&app, rect);
    assert!(origin_hidden_by_body(&app, &proj, None), "body in front of the origin hides it");
}

/// A body at 0% opacity isn't drawn, so the origin's dot shows through it in a view at rest (#39544).
#[test]
fn the_origin_dot_follows_the_opacity_of_the_body_over_it() {
    let ctx = crate::fonts::test_context();
    let mut s = solidcraft_engine_app::session();
    // The eye at (0, -80, 0) looks along +Y through the cover at the origin.
    let cover = json!({"length": 10, "width": 10, "height": 10, "corner": [-5, -30, -5], "operation": "new", "body_name": "Cover"});
    s.execute("solid.box", &cover).unwrap();
    let mut app = SolveApp::new(s, crate::Services::default());
    app.cam.target = Vec3::ZERO;
    app.cam.yaw = 0.0;
    app.cam.pitch = 0.0;
    app.cam.distance = 80.0;
    let proj = projection(&app, Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0)));
    let hidden = |app: &SolveApp| origin_hidden_for_frame(app, &proj, &ctx, false);
    assert!(hidden(&app), "behind the cover");
    for (percent, expected) in [(0, false), (100, true)] {
        app.run("browser.opacity", json!({"percent": percent, "bodies": ["Cover"]})).unwrap();
        assert_eq!(hidden(&app), expected, "the cover at {percent}%");
    }
}

#[test]
fn an_orbit_with_the_grid_builds_the_grid_alone_and_the_ground_flip_the_shadow() {
    let ctx = crate::fonts::test_context();
    let mut app = app();
    app.ui.show_grid = true;
    app.ui.ground_shadow = true;
    app.ui.perspective = false;
    app.cam.target = Vec3::ZERO;
    app.cam.pitch = 0.6;
    app.cam.yaw = 0.4;
    app.cam.distance = 120.0;
    frame(&mut app, &ctx);
    let first = app.viewport.sketch_slot.lock().unwrap().take();
    assert!(first.is_some_and(|scene| !scene.shadow.is_empty() && scene.under.is_empty()), "the grid is a scene of its own");
    assert!(app.viewport.grid_slot.lock().unwrap().take().is_some_and(|scene| !scene.under.is_empty()), "and is published too");
    let first_key = app.viewport.sketch_key;
    for step in 1..=10 {
        app.cam.yaw += 0.15;
        frame(&mut app, &ctx);
        assert_eq!(app.viewport.sketch_key, first_key, "step {step}: horizontal orbit keeps sketch scene key stable");
        assert!(
            app.viewport.sketch_slot.lock().unwrap().take().is_none(),
            "step {step}: horizontal orbit must not rebuild or re-upload the sketch scene"
        );
        assert!(app.viewport.grid_slot.lock().unwrap().take().is_some(), "step {step}: other parts of the grid come into the picture");
    }
    frame(&mut app, &ctx);
    assert!(app.viewport.grid_slot.lock().unwrap().take().is_none(), "a view that holds still builds nothing");
    // Zooming changes the grid's extent and fade, and nothing in the sketch scene.
    app.cam.distance = 40.0;
    frame(&mut app, &ctx);
    assert_eq!(app.viewport.sketch_key, first_key, "zooming leaves the shadow as it is");
    assert!(app.viewport.grid_slot.lock().unwrap().take().is_some(), "zooming publishes the updated grid");
    // Flipping below the ground hides the ground shadow and rebuilds the sketch scene.
    let before_flip = app.viewport.sketch_key;
    app.cam.pitch = -0.6;
    frame(&mut app, &ctx);
    assert_ne!(app.viewport.sketch_key, before_flip, "crossing the ground invalidates the sketch scene");
    let below = app.viewport.sketch_slot.lock().unwrap().take().expect("ground flip publishes updated shadow visibility");
    assert!(below.shadow.is_empty(), "ground shadow stays hidden from below");
}

#[test]
fn highlight_key_distinguishes_selections_and_stays_stable_during_orbit() {
    let mut app = app();
    let base = highlight_geometry_key(&app);
    let base_full = highlight_key(&app);
    app.cam.yaw += 0.5;
    app.cam.pitch += 0.2;
    assert_eq!(highlight_geometry_key(&app), base, "orbiting leaves highlight geometry key unchanged");
    assert_eq!(highlight_key(&app), base_full, "orbiting leaves highlight key unchanged when no sketches or long axes are active");

    app.session.selection = vec![Sel::Body { name: "Body1".into() }];
    let body_key = highlight_geometry_key(&app);
    assert_ne!(body_key, base, "selecting a body changes highlight key");

    app.session.selection = vec![Sel::Face { body: "Body1".into(), index: 0, point: Vec3::ZERO }];
    let face0_key = highlight_geometry_key(&app);
    assert_ne!(face0_key, body_key, "selecting a face differs from selecting its body");

    app.session.selection = vec![Sel::Face { body: "Body1".into(), index: 1, point: Vec3::ZERO }];
    let face1_key = highlight_geometry_key(&app);
    assert_ne!(face1_key, face0_key, "different face indices hash differently");

    app.session.selection = vec![Sel::Edge { body: "Body1".into(), index: 1, point: Vec3::ZERO }];
    let edge1_key = highlight_geometry_key(&app);
    assert_ne!(edge1_key, face1_key, "edge selection differs from face selection with same index");
}

#[test]
fn feature_names_cache_reuses_arc_across_frames_and_invalidates_on_edit() {
    let mut app = app();
    let first = FeatureNames::cached(&app);
    let again = FeatureNames::cached(&app);
    assert!(std::sync::Arc::ptr_eq(&first, &again), "unchanged document reuses cached FeatureNames");
    app.session.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [50, 0, 0], "operation": "new"})).unwrap();
    let after_edit = FeatureNames::cached(&app);
    assert!(!std::sync::Arc::ptr_eq(&first, &after_edit), "editing the document invalidates cached FeatureNames");
}

/// Each ellipse of the ground shadow by its points (its middle first), from the left.
fn shadow_ellipses(app: &SolveApp) -> Vec<Vec<[f32; 3]>> {
    let bytes = shadow_geometry(app, &crate::open_meshing::shown_world(app)).bytes;
    let coordinate = |v: &[u8], i: usize| f32::from_le_bytes(v[4 * i..4 * i + 4].try_into().unwrap());
    let points: Vec<[f32; 3]> =
        bytes.as_chunks::<{ crate::gpu::TRI_SIZE }>().0.iter().map(|v| [coordinate(v, 0), coordinate(v, 1), coordinate(v, 2)]).collect();
    let mut ellipses: Vec<_> = points.chunks(48 * 5 * 3).map(<[_]>::to_vec).collect();
    ellipses.sort_by(|a, b| a[0][0].total_cmp(&b[0][0]));
    ellipses
}

fn same_shadow(a: &[Vec<[f32; 3]>], b: &[Vec<[f32; 3]>]) -> bool {
    a.len() == b.len() && a.iter().flatten().flatten().zip(b.iter().flatten().flatten()).all(|(a, b)| (a - b).abs() < 1e-3)
}

/// Two blocks 80 mm apart with Ellipse shadows, and Move/Copy open on the first.
fn moving_a_block(gpu: bool) -> crate::scenario::Harness {
    let mut h = crate::scenario::Harness::new();
    if gpu {
        h.app.viewport.gpu = app().viewport.gpu;
    }
    h.app.ui.ground_shadow = true;
    h.app.preferences.ground_shadow_style = crate::prefs::GroundShadowStyle::Ellipse;
    for x in [0, 100] {
        h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [x, 0, 0], "operation": "new"})).unwrap();
    }
    h.app.start("solid.move");
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Body { name: "Body1".into() }];
    h.frames(3);
    h
}

fn type_move(h: &mut crate::scenario::Harness, value: &str) {
    let Some(crate::dialogs::Kind::Move { x, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("Move/Copy is open") };
    *x = value.into();
    h.settle();
}

/// #40987: while Move/Copy shows a body moved, its shadow lies under it there and not where it
/// was, exactly as OK leaves it; a copy has one at both places, the other body keeps its own, and
/// Cancel puts the shadow back. Drawn moved on the GPU or built where it lands alike.
#[test]
fn the_ground_shadow_follows_a_move_preview() {
    for (gpu, copy) in [false, true].into_iter().flat_map(|gpu| [false, true].map(|copy| (gpu, copy))) {
        let mut h = moving_a_block(gpu);
        let before = shadow_ellipses(&h.app);
        assert_eq!(before.len(), 2);
        if copy {
            h.app.dialog.as_mut().unwrap().extra.insert("copy".into(), json!(true));
        }
        for x in ["40 mm", "50 mm"] {
            type_move(&mut h, x);
            assert_eq!(h.app.preview.moving_layer().is_some(), gpu);
            let shown = shadow_ellipses(&h.app);
            let middles: Vec<f32> = shown.iter().map(|e| e[0][0].round()).collect();
            let moved = if x == "40 mm" { 50.0 } else { 60.0 };
            assert_eq!(middles, if copy { vec![10.0, moved, 110.0] } else { vec![moved, 110.0] }, "gpu {gpu}, {x}");
            if gpu {
                let bytes = shadow_geometry(&h.app, &crate::open_meshing::shown_world(&h.app)).bytes;
                let slot = h.app.viewport.sketch_slot.lock().unwrap();
                assert_eq!(slot.as_ref().map(|scene| &scene.shadow), Some(&*bytes), "the scene handed to the renderer has it: {x}");
            }
        }
        let shown = shadow_ellipses(&h.app);
        h.app.cam.yaw += 0.5;
        h.frames(1);
        let state = crate::open_meshing::shown_world(&h.app);
        let kept = shadow_geometry(&h.app, &state).bytes;
        h.app.cam.yaw += 0.5;
        h.frames(1);
        assert!(std::sync::Arc::ptr_eq(&kept, &shadow_geometry(&h.app, &state).bytes), "turning the view keeps the shadow");
        h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none() && !h.app.preview.active);
        assert!(same_shadow(&shown, &shadow_ellipses(&h.app)), "OK leaves the shadow the preview showed: gpu {gpu}, copy {copy}");

        let mut h = moving_a_block(gpu);
        type_move(&mut h, "50 mm");
        assert!(!same_shadow(&before, &shadow_ellipses(&h.app)));
        h.step(&json!({"click": {"handle": "dialog:cancel"}})).unwrap();
        h.settle();
        assert!(same_shadow(&before, &shadow_ellipses(&h.app)), "Cancel puts the shadow back");
    }
}

/// A preview made from the evaluated design has its shadow under the bodies as it shows them too:
/// a body a cut splits off, and one it takes away.
#[test]
fn the_ground_shadow_follows_a_preview_of_the_evaluated_design() {
    let mut h = moving_a_block(false);
    h.app.dialog = None;
    h.settle();
    let commands = [("solid.remove".to_string(), json!({"bodies": ["Body2"]}))];
    let colors = crate::preview::Colors::from_tokens(&Tokens::get());
    let built = crate::preview::compute_whole(&h.app.session, &commands, colors, &[]).unwrap();
    assert_eq!((built.replaced, built.casts), (vec!["Body2".to_string()], Some(Vec::new())), "a deleted body casts nothing");
    let commands = [("solid.box".to_string(), json!({"length": 5, "width": 20, "height": 10, "corner": [10, 0, 0], "operation": "cut"}))];
    let built = crate::preview::compute_whole(&h.app.session, &commands, colors, &[]).unwrap();
    assert!(built.replaced.contains(&"Body1".to_string()));
    let casts = built.casts.unwrap();
    let width: f64 = casts.iter().map(|b| b.size().x).sum();
    assert!((width - 15.0).abs() < 1e-6, "the pieces left, without the slot: {casts:?}");
}

/// A joint's dialog shows the part where the joint puts it, and the shadow lies there too, as OK
/// leaves it.
#[test]
fn the_ground_shadow_follows_a_joint_preview() {
    let mut h = crate::scenario::Harness::new();
    h.app.ui.ground_shadow = true;
    h.app.preferences.ground_shadow_style = crate::prefs::GroundShadowStyle::Ellipse;
    crate::test_support::grounded_boxes(&[("A", 0), ("B", 60)], |id, p| h.app.run(id, p).unwrap());
    h.settle();
    let middles = |app: &SolveApp| shadow_ellipses(app).iter().map(|e| e[0][0].round()).collect::<Vec<f32>>();
    assert_eq!(middles(&h.app), [10.0, 70.0]);
    h.app.start("joint.create");
    let mut d = h.app.dialog.take().unwrap();
    for p in [Vec3::new(10.0, 10.0, 10.0), Vec3::new(70.0, 10.0, 0.0)] {
        d.pick(&h.app.session, crate::dialogs::face_sel(&h.app.session, p).unwrap());
    }
    d.preview_enabled = true;
    h.app.dialog = Some(d);
    h.settle();
    // (settling doesn't wait for the preview's worker, which a loaded machine can hold up)
    h.frames_after_preview(4);
    assert!(h.app.preview.active, "a joint preview is shown");
    assert_eq!(middles(&h.app), [10.0], "B stands on A, and nothing is left where it was");
    let shown = shadow_ellipses(&h.app);
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none() && !h.app.preview.active);
    assert!(same_shadow(&shown, &shadow_ellipses(&h.app)), "OK leaves the shadow the preview showed");
}

/// `placed` copies of one part and 64 bodies of their own, with 100 annotation planes of 20 frames each on one of
/// them: what a supplier's file with repeated parts and thousands of callouts asks of the view. `web`: drawn as a
/// browser without compute shaders draws it.
fn supplier_file(placed: usize, web: bool) -> SolveApp {
    let mut session = solidcraft_engine_app::session();
    session.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [0, -40, 0], "body_name": "Plate"})).unwrap();
    session
        .execute(
            "solid.pattern.rectangular",
            &json!({"bodies": ["Plate"], "dir1": [1, 0, 0], "count1": 8, "spacing1": 12, "dir2": [0, -1, 0], "count2": 8, "spacing2": 12}),
        )
        .unwrap();
    session.execute("solid.cylinder", &json!({"radius": 3, "height": 12, "base": [0, 0, 0], "operation": "new", "body_name": "Bolt"})).unwrap();
    session.execute("component.from_bodies", &json!({"bodies": ["Bolt"]})).unwrap();
    session
        .execute(
            "solid.pattern.rectangular",
            &json!({"components": ["Bolt"], "dir1": [1, 0, 0], "count1": 40, "spacing1": 8, "dir2": [0, 1, 0], "count2": placed / 40, "spacing2": 8}),
        )
        .unwrap();
    let plane = session.execute("annotation.plane.add", &json!({"on": {"plane": "XZ"}, "name": "View 0"})).unwrap()["plane"].as_u64().unwrap();
    session
        .execute(
            "annotation.frame.add",
            &json!({"plane": plane, "controls": {"face": [5, -35, 10]}, "at": [5, 20], "characteristic": "flatness", "tolerance_mm": 0.1}),
        )
        .unwrap();
    let doc = std::sync::Arc::make_mut(&mut session.doc);
    let first = doc.annotations.planes[0].clone();
    let mut id = doc.next_id;
    doc.annotations.planes = (0..100)
        .map(|n| {
            let mut plane = first.clone();
            (plane.id, plane.name) = (id, format!("View {n}"));
            plane.frames = (0..20)
                .map(|k| {
                    let mut frame = first.frames[0].clone();
                    (frame.id, frame.at) = (id + 1 + k, [5.0 * k as f64, 20.0 + f64::from(n)]);
                    frame
                })
                .collect();
            id += 21;
            plane
        })
        .collect();
    doc.next_id = id;
    session.refresh();
    let mut app = SolveApp::new(session, crate::Services::default());
    app.home.open = false;
    app.set_origin_shown(false);
    app.ui.show_grid = false;
    app.viewport.suspend_refinement = true;
    app.viewport.gpu =
        Some(GpuTarget { format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm, depth: None, samples: 1, tess: false, oit: !web, edges: !web });
    app
}

/// What the view made and kept from `before` on, by name; a count that did not move is left out.
fn work_since(app: &SolveApp, before: &serde_json::Value) -> std::collections::BTreeMap<String, u64> {
    let now = crate::view_work::inspect(app);
    let counts = now.as_object().unwrap().iter();
    counts.map(|(name, n)| (name.clone(), n.as_u64().unwrap() - before[name].as_u64().unwrap())).filter(|(_, n)| *n > 0).collect()
}

fn counted(counts: &[(&str, u64)]) -> std::collections::BTreeMap<String, u64> {
    counts.iter().map(|(name, n)| ((*name).to_owned(), *n)).collect()
}

/// #36651: in a file with 1,000 copies of a part and 2,000 callouts, hiding a kind of callout, one plane of them or
/// one of the copies leaves everything else as it was made: counted, with no body meshed again, and the camera, the
/// selection and what it measures stay. An edit of the shape makes anew what depends on it.
#[test]
fn filtering_callouts_and_hiding_one_copy_leave_the_rest_of_a_large_file_as_it_was() {
    for web in [false, true] {
        let ctx = crate::fonts::test_context();
        let mut app = supplier_file(1000, web);
        let pick = json!({"items": [{"type": "body", "name": "Plate"}]});
        app.run("select.set", pick.clone()).unwrap();
        frame(&mut app, &ctx);
        frame(&mut app, &ctx);
        assert_eq!(app.session.world_state().unwrap().bodies.len(), 1064);
        let (camera, selection) = (app.cam, app.session.selection.clone());
        let measured = app.session.execute("inspect.measure", &json!({"bodies": ["Plate"]})).unwrap();
        let drawn = |app: &SolveApp| crate::model_annotations::drawn_count(app);
        assert_eq!(drawn(&app), 2000);
        let world = app.session.world_state().unwrap();
        let step = |app: &mut SolveApp, what: &str, command: &str, params: serde_json::Value| {
            let before = crate::view_work::inspect(app);
            let ((), kernel) = solidcraft_engine::kernel::profile::capture(|| {
                app.run(command, params).unwrap();
                frame(app, &ctx);
                frame(app, &ctx);
            });
            assert_eq!(kernel.tessellate_ms, 0.0, "{what} (web: {web}) meshed a body again");
            assert!(std::sync::Arc::ptr_eq(&world, &app.session.world_state().unwrap()), "{what} placed the bodies again");
            // Undo lets go of what is picked, as after any edit.
            if command == "edit.undo" {
                app.run("select.set", pick.clone()).unwrap();
            }
            assert_eq!((app.cam, &app.session.selection), (camera, &selection), "{what}");
            assert_eq!(app.session.execute("inspect.measure", &json!({"bodies": ["Plate"]})).unwrap()["bodies"], measured["bodies"], "{what}");
            let work = work_since(app, &before);
            println!("web: {web}, {what}: {work:?}");
            work
        };
        // A filter is read as the callouts are drawn: nothing is made for it, or for taking it back.
        let kind = json!(["c0/annotations/frames"]);
        let work = step(&mut app, "the filter", "browser.visibility", json!({"tree_folders": kind, "visible": false}));
        assert_eq!((work, drawn(&app)), (counted(&[]), 0));
        let work = step(&mut app, "the filter taken back", "browser.visibility", json!({"tree_folders": kind, "visible": true}));
        assert_eq!((work, drawn(&app)), (counted(&[]), 2000));
        // One plane of callouts: it is an edit of the design, which the model scene outlives.
        let plane = app.session.doc.annotations.planes[7].id;
        let work = step(&mut app, "one plane", "annotation.plane.edit", json!({"plane": plane, "set": {"hidden": true}}));
        assert_eq!((work, drawn(&app)), (counted(&[("annotations_kept", 2000), ("scenes_kept", 1)]), 1980));
        let work = step(&mut app, "one plane, undone", "edit.undo", json!({}));
        assert_eq!((work, drawn(&app)), (counted(&[("annotations_kept", 2000), ("scenes_kept", 1)]), 2000));
        // One callout of the 2,000 changed: those on its plane are found on the model again.
        let one = app.session.doc.annotations.planes[7].frames[3].id;
        let work = step(&mut app, "one callout", "annotation.frame.edit", json!({"frame": one, "set": {"tolerance_mm": 0.2}}));
        assert_eq!(work, counted(&[("annotations_found", 20), ("annotations_kept", 1980), ("scenes_kept", 1)]));
        // One copy of the part: the scene is put together again from what it had, and where the copies draw
        // their edges for themselves, the block that copy was in is written again.
        let path = app.session.occurrence_children(&[]).unwrap()[500].path.clone();
        let hide = |visible: bool| json!({"paths": [path], "visible": visible});
        let work = step(&mut app, "one copy", "browser.visibility", hide(false));
        let bodies = work["bodies_built"] + work["bodies_kept"];
        assert_eq!(bodies, 1063, "{work:?}");
        assert!(work["bodies_built"] < 64, "only the block the copy was in: {work:?}");
        assert_eq!((work["scenes_built"], work["parts_kept"], work.get("parts_built")), (1, 2, None), "{work:?}");
        assert!(!work.contains_key("annotations_found"), "{work:?}");
        let work = step(&mut app, "one copy, shown", "browser.visibility", hide(true));
        assert!(work["bodies_built"] <= 64 && !work.contains_key("parts_built"), "{work:?}");
        // What is measured is the exact body, whether it is shown or not.
        for visible in [false, true] {
            app.run("browser.visibility", json!({"items": ["Plate"], "visible": visible})).unwrap();
            frame(&mut app, &ctx);
            assert_eq!(app.session.execute("inspect.measure", &json!({"bodies": ["Plate"]})).unwrap()["bodies"], measured["bodies"]);
        }
        // An edit of the shape: the callouts are found again, and the bodies that changed are made.
        let before = crate::view_work::inspect(&app);
        app.run("solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [-20, 0, 0], "body_name": "New"})).unwrap();
        frame(&mut app, &ctx);
        let work = work_since(&app, &before);
        assert_eq!((work["annotations_found"], work.get("annotations_kept")), (2000, None), "{work:?}");
        assert!(work["features_evaluated"] >= 1 && work["scenes_built"] == 1 && work["bodies_built"] <= 64, "{work:?}");
    }
}

/// #36651: the first view of a large file makes everything once; hiding and showing parts over and over afterwards
/// makes only the blocks they are in and keeps no more than one scene's.
#[test]
fn a_warm_view_makes_little_and_keeps_only_what_it_shows() {
    for web in [false, true] {
        let ctx = crate::fonts::test_context();
        let mut app = supplier_file(1000, web);
        let before = crate::view_work::inspect(&app);
        frame(&mut app, &ctx);
        let cold = work_since(&app, &before);
        println!("web: {web}, first view of 1,064 bodies and 2,000 callouts: {cold:?}");
        assert_eq!((cold["bodies_built"], cold["annotations_found"], cold["parts_built"]), (1064, 2000, 2), "{cold:?}");
        let held = |app: &SolveApp| {
            let blocks = app.viewport.blocks.lock().unwrap();
            let bytes: usize = blocks.values().map(|b| b.bytes.vertices.len() + b.bytes.lines.len()).sum();
            (blocks.len(), app.viewport.instanced_tris.lock().unwrap().len(), bytes)
        };
        let full = held(&app);
        let paths: Vec<Vec<u64>> = app.session.occurrence_children(&[]).unwrap().iter().map(|o| o.path.clone()).collect();
        let before = crate::view_work::inspect(&app);
        for path in paths.iter().step_by(50) {
            for visible in [false, true] {
                app.run("browser.visibility", json!({"paths": [path], "visible": visible})).unwrap();
                frame(&mut app, &ctx);
                assert!(held(&app).0 <= full.0 + 1 && held(&app).2 <= full.2, "{:?} of {full:?}", held(&app));
            }
        }
        assert_eq!(held(&app), full, "nothing is left over from the 40 changes");
        let warm = work_since(&app, &before);
        println!("web: {web}, 40 changes: {warm:?}; blocks, shared parts and bytes held: {full:?}");
        assert_eq!((warm["scenes_built"], warm.get("parts_built")), (40, None), "{warm:?}");
        assert!(warm["bodies_built"] <= 40 * 64, "{warm:?}");
        assert!(warm["bodies_built"] * 10 < warm["bodies_kept"], "{warm:?}");
    }
}
