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

    // PF5448 (t2 1218u): a body the scene drew from its last picture keeps that record and that
    // picture under its new name when the scene is reused (rename, undo, redo): its row warns and
    // nothing of it is lit, even once its own display could be made, until a scene draws it.
    let mut session = solidcraft_engine_app::session();
    session.execute("parameters.change", &json!({"name": "w", "expression": "10 mm"})).unwrap();
    session.execute("solid.box", &json!({"length": "w", "width": 10, "height": 10, "body_name": "Block"})).unwrap();
    let mut app = SolveApp::new(session, crate::Services::default());
    app.home.open = false;
    app.set_origin_shown(false);
    app.viewport.gpu =
        Some(GpuTarget { format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm, depth: None, samples: 1, tess: false, oit: false, edges: false });
    frame(&mut app, &ctx);
    let body = |app: &SolveApp, name: &str| crate::open_meshing::session_world(&app.session).body(name).cloned().expect("the block");
    assert_eq!(shown_as(&app, &body(&app, "Block")), Shown::Current);
    let picture = drawn_mesh(&app, &body(&app, "Block"));
    let room = solidcraft_engine::doc::no_room_for_tests();
    app.run("parameters.change", json!({"name": "w", "expression": "14 mm"})).unwrap();
    frame(&mut app, &ctx);
    drop(room);
    assert_eq!(shown_as(&app, &body(&app, "Block")), Shown::LastPicture, "put off: drawn from its last picture");
    let builds = app.viewport.scenes_built;
    let warning = Some(tr!("browser.last_picture").to_string());
    for (command, params, name, gone) in [
        ("body.rename", json!({"body": "Block", "name": "Plate"}), "Plate", "Block"),
        ("edit.undo", json!({}), "Block", "Plate"),
        ("edit.redo", json!({}), "Plate", "Block"),
    ] {
        app.run(command, params).unwrap();
        frame(&mut app, &ctx);
        assert_eq!(app.viewport.scenes_built, builds, "{command} rebuilt the model scene");
        let b = body(&app, name);
        assert_eq!(shown_as(&app, &b), Shown::LastPicture, "{command}: as the scene drew it");
        assert!(std::sync::Arc::ptr_eq(&with_last_picture(&app, &b, None), &picture), "{command}: its last picture, under its new name");
        assert!(app.viewport.last_drawn.lock().unwrap().get(gone).is_none(), "{command}: not under its old name");
        assert_eq!(crate::browser::body_row_tip(&app, &b).and_then(|t| t.warning), warning, "{command}");
        assert_eq!(tests::lit_over_none(&mut app, name), [0, 0, 0], "{command}: nothing of the last picture lit");
    }
    // A scene that draws its own display: the warning goes and it is lit.
    build_scene_again(&mut app);
    frame(&mut app, &ctx);
    assert!(app.viewport.scenes_built > builds);
    let b = body(&app, "Plate");
    assert_eq!(shown_as(&app, &b), Shown::Current);
    assert!(crate::browser::body_row_tip(&app, &b).is_none());
    assert!(tests::lit_over_none(&mut app, "Plate").iter().all(|n| *n > 0), "lit once drawn");
    let size = drawn_mesh(&app, &b).bounds().size();
    assert!((size.x - 14.0).abs() < 0.5, "its new mesh: {size:?}");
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
    let mut app = SolveApp::new(s, crate::Services::default());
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
    // Test change (behaviour decision 42): this summed the sides' 3D length to 40 mm. The display
    // mesh is the sampled one now, whose cylinder has rows of nodes joined by diagonals, so a side
    // may step to the next node across a facet: what is drawn is still each side's full height,
    // seen within the display chord of the true silhouette (|x| = 10 mm, the view along y).
    let vertical: Vec<_> = sides.iter().filter(|[a, b]| (a.z - b.z).abs() > 1e-6).collect();
    let height: f64 = vertical.iter().map(|[a, b]| (a.z - b.z).abs()).sum();
    assert!((height - 40.0).abs() < 1e-6, "two 20 mm cylinder sides: {height}");
    let chord = crate::open_meshing::session_world(&app.session).bodies[0].display_tol();
    assert!(
        vertical.iter().flat_map(|[a, b]| [a, b]).all(|p| (p.x.abs() - 10.0).abs() <= chord),
        "on the silhouette, within the display chord {chord}: {vertical:?}"
    );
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

#[test]
fn horizontal_orbit_with_grid_reuses_sketch_scene_and_rebuilds_on_grid_or_ground_change() {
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
    assert!(first.is_some(), "initial frame publishes the grid and shadow scene");
    let first_key = app.viewport.sketch_key;
    // Horizontal yaw orbit with steady pitch and zoom keeps the snapped ground grid identical.
    for step in 1..=10 {
        app.cam.yaw += 0.15;
        frame(&mut app, &ctx);
        assert_eq!(app.viewport.sketch_key, first_key, "step {step}: horizontal orbit keeps sketch scene key stable");
        assert!(
            app.viewport.sketch_slot.lock().unwrap().take().is_none(),
            "step {step}: horizontal orbit must not rebuild or re-upload the sketch scene"
        );
    }
    // Zooming changes the grid extent/fade and rebuilds the sketch scene.
    app.cam.distance = 40.0;
    frame(&mut app, &ctx);
    assert_ne!(app.viewport.sketch_key, first_key, "zooming invalidates the grid key");
    assert!(app.viewport.sketch_slot.lock().unwrap().take().is_some(), "zooming publishes the updated grid");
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

/// A session of two bodies whose display is not made yet: a box and a sphere whose radius is the
/// parameter `r`.
fn sampled_first_app() -> SolveApp {
    let mut s = solidcraft_engine_app::session();
    s.execute("solid.box", &json!({"length":10,"width":10,"height":10,"operation":"new"})).unwrap();
    s.execute("parameters.change", &json!({"name":"r","expression":"6 mm"})).unwrap();
    s.execute("solid.sphere", &json!({"center":[30,0,0],"radius":"r","operation":"new"})).unwrap();
    let mut app = SolveApp::new(s, crate::Services::default());
    app.home.open = false;
    app.viewport.gpu =
        Some(GpuTarget { format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm, depth: None, samples: 1, tess: false, oit: false, edges: false });
    app
}

/// Behaviour decision 42 (replacing decision 20's upgrade): an opened body is drawn from its
/// sampled display (the display plan with its chord proofs deferred, on the GPU's plan path),
/// the coil's deferred swept faces included, and stays drawn from it. The second pass makes only
/// its reference mesh, proved as the model reads it, for picks: it is not drawn. Before that a
/// drawn body is not picked, and nothing is made on the window's thread. The only plan of either
/// body made proved is that reference mesh.
#[test]
fn opening_draws_every_body_from_its_sampled_display_and_proves_only_what_picks_read() {
    let mut s = solidcraft_engine_app::session();
    s.execute("solid.box", &json!({"length":10,"width":10,"height":10,"corner":[-60,0,0],"operation":"new"})).unwrap();
    s.execute("solid.coil", &json!({"diameter":40,"revolutions":2,"pitch":8,"section_size":2})).unwrap();
    let mut app = SolveApp::new(s, crate::Services::default());
    app.home.open = false;
    app.viewport.gpu =
        Some(GpuTarget { format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm, depth: None, samples: 1, tess: true, oit: false, edges: false });
    let world = crate::open_meshing::session_world(&app.session);
    assert_eq!(world.bodies.len(), 2);
    let q = crate::prefs::drawn_quality(&app);
    assert!(world.bodies.iter().all(|b| !b.proved_display_made(q, true)), "nothing meshed yet");
    crate::open_meshing::without_threads(|| crate::open_meshing::start(&mut app, None));
    // As the meshing thread leaves it after its first pass: both sampled.
    let sampled: Vec<_> = world.bodies.iter().map(|b| b.sampled_display_at(q).expect("a B-rep has a sampled display")).collect();
    let (block, coil) = (&world.bodies[0], &world.bodies[1]);
    assert!(sampled[1].deferred_faces() > 0, "the coil's swept faces are held by measured sag");
    crate::open_meshing::set_ready(&mut app, &[]);
    crate::open_meshing::set_drawable(&mut app, &[0, 1]);
    crate::open_meshing::refresh(&mut app, 1e6);
    assert_eq!(crate::open_meshing::drawn_world(&app).bodies.len(), 2, "both drawn");
    assert!(crate::open_meshing::shown_world(&app).bodies.is_empty(), "neither picked nor framed from yet");
    for (b, s) in world.bodies.iter().zip(&sampled) {
        assert!(crate::open_meshing::sampled_stage(&app, b).is_some(), "drawn from its sampled display");
        assert!(std::sync::Arc::ptr_eq(&drawn_mesh(&app, b), s.drawing_mesh()), "its triangles");
        let plan = drawn_plan(&app, b, true).expect("drawn from a plan on the GPU");
        assert!(std::sync::Arc::ptr_eq(&plan, s.drawing_plan()), "the sampled display's plan");
    }
    assert!(!build_scene(&app).planned.is_empty(), "the sampled bodies are in the model scene");
    let proj = projection(&app, Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0)));
    let middle = proj.rect.center();
    assert!(
        pick(&app, &proj, middle).iter().all(|h| !matches!(h, Hit::Face { .. } | Hit::Edge { .. } | Hit::Vertex { .. })),
        "a body without its reference mesh is never picked"
    );
    assert!(world.bodies.iter().all(|b| b.cached_mesh().is_none()), "nothing made on the window's thread");
    // The second pass.
    for b in [coil, block] {
        crate::open_meshing::warm(b, true, true, &Default::default(), q);
    }
    crate::open_meshing::set_ready(&mut app, &[1, 0]);
    crate::open_meshing::refresh(&mut app, 2e6);
    for (b, s) in world.bodies.iter().zip(&sampled) {
        assert!(b.proved_display_made(q, true), "{}: its display and reference mesh are made", b.name);
        assert!(std::sync::Arc::ptr_eq(&drawn_plan(&app, b, true).expect("on the GPU"), s.drawing_plan()), "{}: drawn as it was", b.name);
        assert!(std::sync::Arc::ptr_eq(&drawn_mesh(&app, b), s.drawing_mesh()), "{}: its triangles as they were", b.name);
        assert!(!std::sync::Arc::ptr_eq(&b.mesh(), s.drawing_mesh()), "{}: picks read the proved reference mesh", b.name);
        assert_eq!(b.body.display_plans_made().0, 1, "{}: the reference mesh is the only plan made proved", b.name);
    }
    assert_eq!(crate::open_meshing::shown_world(&app).bodies.len(), 2, "both picked from now on");
}

/// Behaviour decision 42: whatever "Certify geometry" says, an opened design is drawn from its
/// sampled displays alone. The meshing row goes to its end after the sampled pass, while the
/// reference meshes picks read are still held back, with no plan of any body made proved; the
/// bodies are drawn, and refined on zooming in, from sampled displays. Once the reference meshes
/// are made, those are the only proved plans.
#[test]
fn the_display_is_sampled_and_its_row_ends_without_proving_whether_or_not_geometry_is_certified() {
    for certify in [false, true] {
        solidcraft_engine::kernel::rigor::following_designs(|| {
            let mut s = solidcraft_engine_app::session();
            if certify {
                s.execute("document.certify_geometry", &json!({"on": true})).unwrap();
            }
            s.execute("solid.box", &json!({"length":10,"width":10,"height":10,"corner":[-60,0,0],"operation":"new"})).unwrap();
            s.execute("solid.coil", &json!({"diameter":40,"revolutions":2,"pitch":8,"section_size":2})).unwrap();
            assert_eq!(s.doc.certify_geometry, certify);
            let mut app = SolveApp::new(s, crate::Services::default());
            app.home.open = false;
            app.viewport.gpu =
                Some(GpuTarget { format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm, depth: None, samples: 1, tess: true, oit: false, edges: false });
            let world = crate::open_meshing::session_world(&app.session);
            let q = crate::prefs::drawn_quality(&app);
            let ctx = crate::fonts::test_context();
            crate::open_meshing::with_picks_held(|| crate::open_meshing::start(&mut app, None));
            let row = |app: &SolveApp| crate::operations::current(app).into_iter().any(|r| r.key == "meshing");
            assert!(row(&app), "certify {certify}: the row shows while the bodies are drawn");
            let began = std::time::Instant::now();
            while crate::open_meshing::stages(&app).is_some() {
                assert!(began.elapsed().as_secs() < 240, "certify {certify}: drawn: {:?}", crate::open_meshing::stages(&app));
                crate::open_meshing::refresh(&mut app, began.elapsed().as_secs_f64() + 1.0);
                crate::open_meshing::tick(&mut app, &ctx);
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            assert!(!row(&app), "certify {certify}: the row ended after the sampled pass");
            assert!(crate::open_meshing::active(&app), "certify {certify}: the reference meshes are still held back");
            for b in &world.bodies {
                assert_eq!(b.body.display_plans_made().0, 0, "certify {certify}: {}: nothing proved for the display", b.name);
            }
            crate::open_meshing::release_picks(&app);
            while crate::open_meshing::active(&app) {
                assert!(began.elapsed().as_secs() < 240, "certify {certify}: meshed");
                crate::open_meshing::refresh(&mut app, began.elapsed().as_secs_f64() + 1.0);
                crate::open_meshing::tick(&mut app, &ctx);
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            for b in &world.bodies {
                let sampled = b.sampled_display_made(q).expect("drawn from its sampled display");
                let plan = drawn_plan(&app, b, true).expect("on the GPU");
                assert!(std::sync::Arc::ptr_eq(&plan, sampled.drawing_plan()), "certify {certify}: {}", b.name);
                assert!(app.viewport.lod.lock().unwrap().force(b, q, 1), "refined");
                let (refined_plan, _) = refined(&app, b).expect("drawn refined");
                assert!(std::sync::Arc::ptr_eq(&drawn_plan(&app, b, true).expect("on the GPU"), &refined_plan));
                assert_eq!(b.body.display_plans_made().0, 1, "certify {certify}: {}: only the reference mesh picks read is proved", b.name);
            }
        });
    }
}

/// Behaviour decision 37: a body whose sampled display does not end within its budget (held here
/// for good, as scx was stuck on one) holds back neither the picture nor the meshing row: it is
/// not drawn, and never drawn proved (PF5448: drawing never makes the proved display; its Browser
/// row says it is not drawn), the other body is drawn from its sampled display, and
/// both of the row's counts reach the end while the stuck one still runs. Its worker is counted
/// while it runs, and no more are started past the limit. Once it ends, what it made is kept and
/// drawn (PF5448).
#[test]
fn a_body_whose_sampled_display_takes_past_its_budget_is_not_drawn_proved() {
    let _room = sampled_room_for_tests();
    let mut app = sampled_first_app();
    let world = crate::open_meshing::session_world(&app.session);
    let q = crate::prefs::drawn_quality(&app);
    let (block, sphere) = (&world.bodies[0], &world.bodies[1]);
    let held = solidcraft_engine::doc::hold_sampled_display_for_tests(sphere);
    let before = solidcraft_engine::doc::abandoned_sampled_displays();
    let made_late = solidcraft_engine::doc::late_sampled_changed();
    // Ample for the box's sampled display on a loaded machine; the sphere's never ends.
    crate::open_meshing::with_sampled_budget(std::time::Duration::from_secs(10), || crate::open_meshing::start(&mut app, None));
    let row = |app: &SolveApp| crate::operations::current(app).into_iter().find(|r| r.key == "meshing");
    let first = row(&app).and_then(|r| r.steps).expect("the meshing row counts");
    let began = std::time::Instant::now();
    while crate::open_meshing::stages(&app).is_some_and(|(drawn, done, all)| drawn < all || done < all) {
        assert!(began.elapsed().as_secs() < 120, "meshed while the stuck sampled display still runs: {:?}", crate::open_meshing::stages(&app));
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let last = row(&app).and_then(|r| r.steps).expect("still counting until the picture is complete");
    assert!(last.0 >= first.0 && last == (4, 4), "the row went to its end: {first:?} -> {last:?}");
    assert!(block.sampled_display_made(q).is_some(), "the other body drawn from its sampled display");
    assert!(sphere.sampled_display_made(q).is_none(), "the stuck one never kept one");
    // Not drawn from its proved display (PF5448): no plan mesh is made for drawing, and the body
    // is noted as not drawn. The row ends once every body is done, before the reference mesh
    // picks read is made (decision 42), so the reference mesh is not asked here.
    assert!(sphere.plan_mesh_in_place_at(q).is_none(), "it is not drawn proved");
    assert!(sphere.not_drawn(q), "noted as not drawn");
    // Past its budget the stuck worker is left running, and counted.
    let began = std::time::Instant::now();
    while solidcraft_engine::doc::abandoned_sampled_displays() == before {
        assert!(began.elapsed().as_secs() < 60, "left past its budget");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(solidcraft_engine::doc::abandoned_sampled_displays(), before + 1);
    assert!(before < solidcraft_engine::doc::MAX_ABANDONED);
    drop(held);
    let began = std::time::Instant::now();
    while solidcraft_engine::doc::abandoned_sampled_displays() > before {
        assert!(began.elapsed().as_secs() < 60, "the stuck worker ends once let go");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    // PF5448: what it made late is kept, and the body drawn from it: its plan mesh is the
    // sampled display's, nothing is proved for drawing, and the scene is built again.
    let late = sphere.sampled_display_made(q).expect("what it made late is kept");
    let (drawn, _) = sphere.plan_mesh_in_place_at(q).expect("drawn once it ended");
    assert!(std::sync::Arc::ptr_eq(&drawn, late.drawing_mesh()), "from its sampled display");
    assert!(!sphere.not_drawn(q));
    assert!(solidcraft_engine::doc::late_sampled_changed() > made_late, "the scene is built again");
}

/// Behaviour decision 20: an upgrade the design has moved on from is dropped. The body changed
/// while its proved display was being made is drawn from its own meshes, never from the
/// upgrade made for the body it replaced; the old meshing is stopped.
#[test]
fn an_upgrade_for_a_body_changed_meanwhile_is_dropped() {
    let mut app = sampled_first_app();
    let before = crate::open_meshing::session_world(&app.session);
    let q = crate::prefs::drawn_quality(&app);
    crate::open_meshing::without_threads(|| crate::open_meshing::start(&mut app, None));
    for b in &before.bodies {
        b.sampled_display_at(q);
    }
    crate::open_meshing::set_ready(&mut app, &[]);
    crate::open_meshing::set_drawable(&mut app, &[0, 1]);
    crate::open_meshing::refresh(&mut app, 1e6);
    // The sphere is changed (made larger) while the upgrade runs, which then finishes for the
    // old one.
    let old_sphere = before.bodies[1].clone();
    app.session.execute("parameters.change", &json!({"name":"r","expression":"9 mm"})).unwrap();
    crate::open_meshing::warm(&old_sphere, false, true, &Default::default(), q);
    let ctx = crate::fonts::test_context();
    crate::open_meshing::without_threads(|| crate::open_meshing::tick(&mut app, &ctx));
    let after = crate::open_meshing::session_world(&app.session);
    let new_sphere = after.body(&old_sphere.name).expect("still there, larger");
    assert!(!std::sync::Arc::ptr_eq(&new_sphere.display_identity(), &old_sphere.display_identity()), "a new body");
    let drawn = crate::open_meshing::drawn_world(&app);
    assert!(
        drawn.bodies.iter().all(|b| !std::sync::Arc::ptr_eq(&b.display_identity(), &old_sphere.display_identity())),
        "the old sphere is not drawn"
    );
    let drawn_sphere = drawn.body(&old_sphere.name).map_or_else(|| drawn_mesh(&app, new_sphere), |b| drawn_mesh(&app, b));
    assert!(!std::sync::Arc::ptr_eq(&drawn_sphere, &old_sphere.mesh()), "never from the upgrade made for the old sphere");
    let size = drawn_sphere.bounds().size();
    assert!((size.x - 18.0).abs() < 0.5, "drawn as it is now: {size:?}");
}

/// PF5448 (t2's probe 2): the last picture of a body is the last mesh actually drawn of it, from
/// whichever path drew it (sampled display, refinement or plan), kept for the same body only
/// (the same document and making feature under its name), moved with the body, and forgotten
/// once the body is not shown.
#[test]
fn the_last_picture_is_the_last_one_drawn_of_the_same_body_where_it_stands() {
    use std::sync::Arc;
    let mut app = sampled_first_app();
    let world = crate::open_meshing::session_world(&app.session);
    let b = &world.bodies[0];
    let mesh = |x: f64| {
        let p = solidcraft_engine::kernel::api::Vec3::new(x, 0., 0.);
        let positions = vec![p, solidcraft_engine::kernel::api::Vec3::new(x + 1., 0., 0.), solidcraft_engine::kernel::api::Vec3::new(x, 1., 0.)];
        Arc::new(solidcraft_engine::geom::Mesh { positions, triangles: vec![[0, 1, 2]], ..Default::default() })
    };
    let (one, two, three) = (mesh(1.), mesh(2.), mesh(3.));
    // A sampled display drawn, then none: the sampled one (was: the empty mesh).
    assert!(Arc::ptr_eq(&with_last_picture(&app, b, Some(one.clone())), &one));
    assert!(Arc::ptr_eq(&with_last_picture(&app, b, None), &one), "its last picture");
    // A plan mesh, then a sampled display, then none: the sampled one (was: the plan mesh).
    with_last_picture(&app, b, Some(two.clone()));
    with_last_picture(&app, b, Some(three.clone()));
    assert!(Arc::ptr_eq(&with_last_picture(&app, b, None), &three), "the last one drawn");
    // Another body under the name (made by another feature): not drawn from this one's picture.
    let mut other = b.clone();
    other.feature += 1_000;
    assert!(with_last_picture(&app, &other, None).triangles.is_empty(), "another body's picture is never drawn");
    // The same body moved: its picture moves with it.
    let mut moved = b.clone();
    let mut up = solidcraft_engine::doc::IDENTITY;
    up[3][2] = 7.;
    let shift = solidcraft_engine::doc::mat_mul(&up, &b.support_frame());
    moved.source_transform = shift.into();
    let drawn = with_last_picture(&app, &moved, None);
    assert_eq!(drawn.triangles, three.triangles);
    for (was, now) in three.positions.iter().zip(&drawn.positions) {
        assert!(now.dist(solidcraft_engine::kernel::api::Vec3::new(was.x, was.y, was.z + 7.)) < 1e-9, "moved with the body");
    }
    // Another document: nothing.
    app.session.uid += 1;
    assert!(with_last_picture(&app, b, None).triangles.is_empty(), "another document's picture is never drawn");
    app.session.uid -= 1;
    // A body no longer shown: forgotten when the scene is built.
    with_last_picture(&app, &other, Some(two.clone()));
    let mut gone = other.clone();
    gone.name = "No such body".into();
    app.viewport.last_drawn.lock().unwrap().insert(
        gone.name.clone(),
        LastDrawn {
            session: app.session.uid,
            feature: gone.feature,
            identity: Arc::downgrade(&gone.display_identity()),
            frame: gone.support_frame(),
            mesh: two.clone(),
            place: solidcraft_engine::doc::IDENTITY,
        },
    );
    forget_last_pictures_gone(&app);
    assert!(with_last_picture(&app, &gone, None).triangles.is_empty(), "a deleted body's picture goes");
    assert!(!with_last_picture(&app, &other, None).triangles.is_empty(), "a shown body's stays");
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
    assert!(h.app.preview.active, "a joint preview is shown");
    assert_eq!(middles(&h.app), [10.0], "B stands on A, and nothing is left where it was");
    let shown = shadow_ellipses(&h.app);
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none() && !h.app.preview.active);
    assert!(same_shadow(&shown, &shadow_ellipses(&h.app)), "OK leaves the shadow the preview showed");
}
