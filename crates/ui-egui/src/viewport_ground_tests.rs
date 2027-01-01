use super::*;
use solidcraft_engine::{Session, geom::Aabb3};
use solidcraft_viewport::UpAxis;

#[test]
fn ground_ao_shares_the_selected_ground_plane_in_both_up_axes() {
    let mut app = SolveApp::new(Session::default(), crate::Services::default());
    for up in [UpAxis::Z, UpAxis::Y] {
        let cam = Camera { up, ..Default::default() };
        app.cam = cam;
        for (bottom, follows_model) in [(-20.0, false), (20.0, false), (-20.0, true), (20.0, true)] {
            app.preferences.ground_shadow_follows_model = follows_model;
            // A 3 x 4 x 12 box has diagonal 13: the original ground offset is .014 mm.
            let bounds = Aabb3 { min: Vec3::new(-1.5, -2.0, bottom), max: Vec3::new(1.5, 2.0, bottom + 12.0) };
            let ground = solidcraft_viewport_gpu::view::GroundAo::new(
                solidcraft_engine::render::view_bounds(&bounds),
                ground_height(&app, bounds),
                cam.up,
                2.0,
            )
            .unwrap();
            let bytes = ground.vertices(None);
            assert_eq!(bytes.len(), 6 * crate::gpu::TRI_SIZE);
            for vertex in bytes.as_chunks::<{ crate::gpu::TRI_SIZE }>().0 {
                let read = |i| f64::from(f32::from_le_bytes(vertex[i..i + 4].try_into().unwrap()));
                let point = cam.to_frame(Vec3::new(read(0), read(4), read(8)));
                let expected = if follows_model { bottom } else { bottom.min(0.0) };
                assert!((point.z - (expected - 0.014)).abs() < 1e-5);
                assert!(point.x >= -5.5 && point.x <= 5.5 && point.y >= -6.0 && point.y <= 6.0);
                assert_eq!(cam.to_frame(Vec3::new(read(12), read(16), read(20))), Vec3::Z);
            }
        }
    }
    for (bounds, radius) in [(Aabb3::EMPTY, 2.0), (Aabb3 { min: Vec3::ZERO, max: Vec3::X }, f32::NAN)] {
        assert!(
            solidcraft_viewport_gpu::view::GroundAo::new(
                solidcraft_engine::render::view_bounds(&bounds),
                ground_height(&app, bounds),
                Camera::default().up,
                radius
            )
            .is_none()
        );
    }
}

#[test]
fn ground_ao_is_independent_of_the_ellipse_and_respects_visibility_and_view_style() {
    let mut session = solidcraft_engine_app::session();
    session.execute("solid.box", &json!({"length":3,"width":4,"height":12,"corner":[0,0,-20],"body_name":"Foot"})).unwrap();
    let mut app = SolveApp::new(session, crate::Services::default());
    app.ui.ground_shadow = false;
    app.cam.pitch = 0.6;
    let key = scene_key(&app);
    let ground = build_scene(&app).ground_ao;
    assert!(ground.is_some(), "cache receiver data independently of its frame visibility");
    app.run("view.ambient_occlusion", json!({"enabled":false})).unwrap();
    assert_eq!(ao_radius(&app), 0.0);
    let revision = app.session.revision;
    app.run("view.ambient_occlusion", json!({"enabled":true})).unwrap();
    assert_eq!(scene_key(&app), key, "AO only changes frame visibility, not model geometry");
    assert_eq!(app.session.revision, revision, "AO is a preference, not a design edit");
    assert_eq!(build_scene(&app).ground_ao, ground);
    assert_eq!(ground.unwrap().vertices(None).len(), 6 * crate::gpu::TRI_SIZE);
    app.ui.ground_shadow = true;
    assert_eq!(build_scene(&app).ground_ao, ground);
    app.cam.yaw += 0.5;
    app.cam.pitch += 0.1;
    assert_eq!(build_scene(&app).ground_ao, ground, "camera motion does not rebuild ground geometry");
    for style in [0, 1, 3] {
        app.ui.visual_style = style;
        assert!(build_scene(&app).ground_ao.is_some());
    }
    app.ui.visual_style = 2;
    assert!(build_scene(&app).ground_ao.is_none());
    app.ui.visual_style = 0;
    app.cam.pitch = -0.5;
    assert_eq!(build_scene(&app).ground_ao, ground, "the renderer hides the receiver below the ground");
    app.cam.pitch = 0.5;
    app.session.visibility.hidden_bodies.push("Foot".into());
    assert!(build_scene(&app).ground_ao.is_none());
}

#[test]
fn ground_ao_covers_a_live_preview_without_moving_the_existing_plane() {
    let mut session = solidcraft_engine_app::session();
    session.execute("solid.box", &json!({"length":3,"width":4,"height":12,"corner":[0,0,-20]})).unwrap();
    let mut app = SolveApp::new(session, crate::Services::default());
    app.preferences.ambient_occlusion = true;
    app.cam.pitch = 0.5;
    let before = scene_key(&app);
    app.preview.active = true;
    app.preview.key += 1;
    app.preview.bounds = Aabb3 { min: Vec3::new(100.0, 0.0, -40.0), max: Vec3::new(103.0, 4.0, -28.0) };
    assert_eq!(scene_key(&app), before, "a preview update must not re-upload unchanged model batches");
    let scene = build_scene(&app);
    let bytes = scene.ground_ao.unwrap().vertices(Some(solidcraft_engine::render::view_bounds(&app.preview.bounds)));
    let points: Vec<Vec3> = bytes
        .as_chunks::<{ crate::gpu::TRI_SIZE }>()
        .0
        .iter()
        .map(|v| {
            let read = |i| f64::from(f32::from_le_bytes(v[i..i + 4].try_into().unwrap()));
            Vec3::new(read(0), read(4), read(8))
        })
        .collect();
    assert!(points.iter().all(|p| (p.z + 20.014).abs() < 1e-5));
    assert!(points.iter().any(|p| p.x > 103.0));
    app.preview.rolled_back = true;
    assert!(build_scene(&app).ground_ao.unwrap().vertices(None).len() == 6 * crate::gpu::TRI_SIZE);
}

/// Exercise both native geometry paths on a real adapter. White background pixels at the
/// foot gain contact shading; a stale receiver must draw nothing when AO is disabled.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn ground_ao_draws_contact_pixels_without_an_ellipse_and_disappears_when_disabled() {
    let mut session = solidcraft_engine_app::session();
    session.execute("solid.box", &json!({"length":10,"width":10,"height":20,"corner":[-5,-5,0]})).unwrap();
    let mut app = SolveApp::new(session, crate::Services::default());
    app.preferences.ambient_occlusion = true;
    app.ui.ground_shadow = false;
    app.cam = Camera { target: Vec3::new(0.0, 0.0, 5.0), distance: 70.0, pitch: 0.6, yaw: 0.5, fov: 0.0, ..Default::default() };
    let projection = projection(&app, Rect::from_min_size(Pos2::ZERO, vec2(256.0, 256.0)));
    let eye = app.cam.eye().to_f32();
    for tess in [false, true] {
        app.viewport.gpu =
            Some(GpuTarget { format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm, depth: None, samples: 1, tess, oit: false, edges: false });
        let scene = build_scene(&app);
        let mut without_ground = scene.clone();
        without_ground.ground_ao = None;
        let render = |scene, radius| {
            crate::gpu::render_ao_offscreen(
                scene,
                projection.vp.to_f32(),
                app.cam.back().to_f32(),
                [eye[0], eye[1], eye[2], 0.0],
                256,
                tess.then_some(solidcraft_viewport_gpu::SHADER),
                radius,
            )
        };
        let Some(baseline) = render(without_ground.clone(), 0.0) else { return };
        assert_eq!(render(scene.clone(), 0.0).unwrap(), baseline, "AO off skips even a cached receiver");
        let shaded = render(scene, ao_radius(&app)).unwrap();
        let contacts = baseline.as_chunks::<4>().0.iter().zip(shaded.as_chunks::<4>().0).filter(|(a, b)| a[..3] == [255; 3] && b[0] < 253).count();
        assert!(contacts > 5, "no ground contacts on tess={tess}: {contacts} pixels");
        assert_eq!(&shaded[..4], &[255; 4], "a distant background pixel stays unchanged");
    }
}

#[test]
fn far_origin_rebases_scene_ground_section_and_invalidates_caches() {
    let origin = Vec3::new(100_000.0, -200_000.0, 50_000.0);
    let mut session = solidcraft_engine_app::session();
    session
        .execute("solid.box", &json!({"length":0.6,"width":0.4,"height":0.25,"corner":[origin.x, origin.y, origin.z],"body_name":"Tiny"}))
        .unwrap();
    let mut app = SolveApp::new(session, crate::Services::default());
    app.preferences.ground_shadow_follows_model = true;
    app.cam = Camera { target: origin + Vec3::new(0.3, 0.2, 0.125), distance: 1.6, pitch: 0.7, yaw: -0.8, ..Default::default() };
    app.viewport.gpu =
        Some(GpuTarget { format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm, depth: None, samples: 1, tess: false, oit: false, edges: false });

    let cam = app.cam;
    sync_render_origin(&mut app, &cam);
    assert_eq!(render_origin(&app), app.cam.target);

    let key_far = scene_key(&app);
    let scene = build_scene(&app);
    assert_eq!(scene.origin, app.cam.target);
    let merged = scene.merged();
    assert!(!merged.tris.is_empty());
    for v in merged.tris.as_chunks::<{ crate::gpu::TRI_SIZE }>().0 {
        for i in [0, 4, 8] {
            let coord = f32::from_le_bytes(v[i..i + 4].try_into().unwrap());
            assert!(coord.abs() < 1.0, "expected shifted vertex near zero, got {coord}");
        }
    }
    let ao_bytes = merged.ground_ao.expect("ground AO receiver").vertices(None);
    for v in ao_bytes.as_chunks::<{ crate::gpu::TRI_SIZE }>().0 {
        let z = f32::from_le_bytes(v[8..12].try_into().unwrap());
        assert!(z.abs() < 1.0, "expected shifted ground AO near zero, got {z}");
    }

    let proj = projection(&app, Rect::from_min_size(Pos2::ZERO, vec2(256.0, 256.0)));
    let sketch = build_sketch_scene(&app, &proj);
    assert_eq!(sketch.origin, app.cam.target);
    assert!(!app.viewport.blocks.lock().unwrap().is_empty());

    // Returning near world origin clears caches and changes the scene key.
    app.cam.target = Vec3::ZERO;
    let cam = app.cam;
    sync_render_origin(&mut app, &cam);
    assert_eq!(render_origin(&app), Vec3::ZERO);
    assert!(app.viewport.blocks.lock().unwrap().is_empty());
    assert_ne!(scene_key(&app), key_far);
}

#[test]
fn far_origin_rebases_sketch_grid_and_invalidates_key() {
    let origin = Vec3::new(100_000.0, -200_000.0, 50_000.0);
    let mut app = SolveApp::new(solidcraft_engine_app::session(), crate::Services::default());
    app.ui.show_grid = true;
    app.run("sketch.create", json!({"plane": {"origin": [origin.x, origin.y, origin.z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}})).unwrap();
    app.cam = Camera { target: origin, distance: 1.6, pitch: 0.7, yaw: -0.8, fov: 0.0, ..Default::default() };
    let cam = app.cam;
    sync_render_origin(&mut app, &cam);
    assert_eq!(render_origin(&app), origin);

    let rect = Rect::from_min_size(Pos2::ZERO, vec2(256.0, 256.0));
    let proj = projection(&app, rect);
    let place = GridPlace::new(&app, &proj).expect("the sketch grid is on");
    let render_cam = proj.cam.shifted(origin);
    let render_vp = render_cam
        .view_proj_bounds(1.0, &solidcraft_engine::render::view_bounds(&Aabb3 { min: Vec3::new(-1.0, -1.0, -1.0), max: Vec3::new(1.0, 1.0, 1.0) }));
    let picture = Picture { vp: render_vp, size_px: [256.0, 256.0] };
    refresh_grid_scene(&mut app, &proj, &picture);
    assert_ne!(app.viewport.grid_key, 0);
    let drawn = app.viewport.grid_slot.lock().unwrap().clone().expect("grid scene");
    assert_eq!(drawn.origin, origin);
    assert!(!drawn.under.is_empty(), "origin-relative culling must keep the visible sketch grid");
    for line in drawn.under.as_chunks::<{ crate::gpu::LINE_SIZE }>().0 {
        for i in [0, 4, 8, 12, 16, 20] {
            let coord = f32::from_le_bytes(line[i..i + 4].try_into().unwrap());
            assert!(coord.abs() < place.fade.end as f32 + 10.0, "expected shifted grid vertex near zero, got {coord}");
        }
    }

    let far_key = place.key(&app, &picture, [[0; 4]; 2]);
    app.cam.target = Vec3::ZERO;
    let cam = app.cam;
    sync_render_origin(&mut app, &cam);
    assert_eq!(app.viewport.grid_key, 0, "changing render origin must invalidate the cached grid key");
    assert_ne!(place.key(&app, &picture, [[0; 4]; 2]), far_key);
}

#[test]
fn view_scenes_swap_preserves_each_tiles_render_origin() {
    let mut app = SolveApp::new(solidcraft_engine_app::session(), crate::Services::default());
    let far = Vec3::new(100_000.0, -200_000.0, 50_000.0);
    app.viewport.render_origin = far;
    app.viewport.hl_key = 11;
    app.viewport.sketch_key = 22;

    let mut other = ViewScenes::default();
    other.swap(&mut app.viewport);
    assert_eq!(app.viewport.render_origin, Vec3::ZERO);
    assert_eq!((app.viewport.hl_key, app.viewport.sketch_key), (0, 0));

    other.swap(&mut app.viewport);
    assert_eq!(app.viewport.render_origin, far);
    assert_eq!((app.viewport.hl_key, app.viewport.sketch_key), (11, 22));
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn far_origin_placed_copy_and_hovered_face_match_origin_picture() {
    let render_at = |offset: Vec3| -> Option<Vec<u8>> {
        let mut session = solidcraft_engine_app::session();
        let first = session.execute("component.create", &json!({"name": "Chip", "grounded": false})).unwrap()["occurrence"].as_u64().unwrap();
        session.execute("solid.box", &json!({"length": 0.6, "width": 0.4, "height": 0.25, "corner": [0.0, 0.0, 0.0], "body_name": "Block"})).unwrap();
        session.execute("component.activate", &json!({"component": 0})).unwrap();
        let copy =
            session.execute("occurrence.copy", &json!({"component": "Chip", "translate": [0.9, 0.0, 0.0]})).unwrap()["occurrence"].as_u64().unwrap();
        session.execute("occurrence.move", &json!({"occurrence": copy, "axis": [0, 0, 1], "angle": "90 deg", "capture": true})).unwrap();
        if offset != Vec3::ZERO {
            for occ in [first, copy] {
                session
                    .execute("occurrence.move", &json!({"occurrence": occ, "translate": [offset.x, offset.y, offset.z], "capture": true}))
                    .unwrap();
            }
        }
        let mut app = SolveApp::new(session, crate::Services::default());
        app.set_origin_shown(false);
        app.viewport.gpu =
            Some(GpuTarget { format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm, depth: None, samples: 1, tess: false, oit: false, edges: false });
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(256.0, 256.0));
        app.viewport.rect = Some(rect);
        let bounds = scene_bounds(&app);
        app.cam = Camera { target: bounds.center(), distance: 2.6, pitch: 0.7, yaw: -0.8, fov: 0.0, ..Default::default() };
        let cam = app.cam;
        sync_render_origin(&mut app, &cam);
        let origin = render_origin(&app);
        assert_eq!(origin, if offset == Vec3::ZERO { Vec3::ZERO } else { cam.target });
        let render_cam = cam.shifted(origin);
        let vp =
            render_cam.view_proj_bounds(1.0, &solidcraft_engine::render::view_bounds(&Aabb3 { min: bounds.min - origin, max: bounds.max - origin }));
        let model = build_scene(&app);
        let st = crate::open_meshing::session_world(&app.session);
        let second_body = st.bodies.last().unwrap();
        let second = second_body.name.clone();
        let second_bounds = second_body.mesh().bounds();
        let top_face = (0..second_body.body.face_count()).find(|i| second_body.body.planar_face(*i).is_some_and(|p| p.normal().z > 0.9)).unwrap();
        app.viewport.hover = Some(Hit::Face {
            body: second,
            index: top_face,
            point: Vec3::new(second_bounds.center().x, second_bounds.center().y, second_bounds.max.z),
        });
        let hl = build_highlight(&app);
        assert!(!hl.tris.is_empty() || !hl.hover_faces.is_empty(), "hovered face fill should be drawn");
        let eye = render_cam.eye().to_f32();
        crate::gpu::render_offscreen(
            model,
            Some(hl),
            vp.to_f32(),
            render_cam.back().to_f32(),
            [eye[0], eye[1], eye[2], 0.0],
            256,
            None,
            [0.0; 8],
            [0.0; 44],
        )
    };
    let Some(near) = render_at(Vec3::ZERO) else { return };
    let far = render_at(Vec3::new(100_000.0, -200_000.0, 50_000.0)).unwrap();
    let (mut max_diff, mut diff_gt_8) = (0u8, 0usize);
    for (a, b) in near.iter().zip(&far) {
        let d = a.abs_diff(*b);
        max_diff = max_diff.max(d);
        if d > 8 {
            diff_gt_8 += 1;
        }
    }
    assert!(diff_gt_8 == 0, "placed copy / hovered face drifted far from origin: diff_gt_8={diff_gt_8}, max_diff={max_diff}");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn far_origin_tool_preview_matches_origin_picture() {
    let render_at = |offset: Vec3| -> Option<Vec<u8>> {
        let mut session = solidcraft_engine_app::session();
        session
            .execute(
                "solid.box",
                &json!({"length": 0.6, "width": 0.4, "height": 0.25, "corner": [offset.x, offset.y, offset.z], "body_name": "Block"}),
            )
            .unwrap();
        let mut app = SolveApp::new(session, crate::Services::default());
        app.set_origin_shown(false);
        app.viewport.gpu =
            Some(GpuTarget { format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm, depth: None, samples: 1, tess: false, oit: false, edges: false });
        app.cam = Camera { target: offset + Vec3::new(0.3, 0.2, 0.125), distance: 1.6, pitch: 0.7, yaw: -0.8, fov: 0.0, ..Default::default() };
        let cam = app.cam;
        sync_render_origin(&mut app, &cam);
        let origin = render_origin(&app);
        let cmds = vec![(
            "solid.cylinder".to_string(),
            json!({
                "radius": 0.05,
                "height": 0.3,
                "base": [offset.x + 0.3, offset.y + 0.2, offset.z - 0.02],
                "operation": "cut"
            }),
        )];
        let built = crate::preview::compute(&app.session, &cmds, crate::preview::colors(&app)).unwrap();
        app.preview.replaced = built.replaced;
        let model = build_scene(&app);
        let render_cam = cam.shifted(origin);
        let vp = render_cam.view_proj_bounds(
            1.0,
            &solidcraft_engine::render::view_bounds(&Aabb3 {
                min: offset - origin - Vec3::new(0.5, 0.5, 0.5),
                max: offset - origin + Vec3::new(1.0, 1.0, 1.0),
            }),
        );
        let eye = render_cam.eye().to_f32();
        crate::gpu::render_offscreen_preview(model, built.scene, None, vp.to_f32(), render_cam.back().to_f32(), [eye[0], eye[1], eye[2], 0.0], 256)
    };
    let Some(near) = render_at(Vec3::ZERO) else { return };
    let far = render_at(Vec3::new(100_000.0, -200_000.0, 50_000.0)).unwrap();
    let (mut max_diff, mut diff_gt_8) = (0u8, 0usize);
    for (a, b) in near.iter().zip(&far) {
        let d = a.abs_diff(*b);
        max_diff = max_diff.max(d);
        if d > 8 {
            diff_gt_8 += 1;
        }
    }
    assert!(diff_gt_8 == 0, "tool preview drifted far from origin: diff_gt_8={diff_gt_8}, max_diff={max_diff}");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn extrude_preview_survives_render_origin_change_without_rebuilding() {
    let offset = Vec3::new(200.0, 0.0, 0.0);
    let mut session = solidcraft_engine_app::session();
    session
        .execute("solid.box", &json!({"length": 0.6, "width": 0.4, "height": 0.25, "corner": [offset.x, offset.y, offset.z], "body_name": "Block"}))
        .unwrap();
    let state = session.world_state().unwrap();
    let face = state.body("Block").unwrap().body.faces(0.001).unwrap().into_iter().find(|f| f.plane_normal.is_some_and(|n| n.z > 0.99)).unwrap();
    session.selection = vec![Sel::Face { body: "Block".into(), index: face.index, point: face.centroid }];

    let mut app = SolveApp::new(session, crate::Services::default());
    app.set_origin_shown(false);
    app.viewport.gpu =
        Some(GpuTarget { format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm, depth: None, samples: 1, tess: false, oit: false, edges: false });
    app.start("solid.extrude");
    if let crate::dialogs::Kind::Extrude { distance, operation, auto_op, .. } = &mut app.dialog.as_mut().unwrap().kind {
        *distance = "0.2".into();
        *operation = 0;
        *auto_op = false;
    }

    // Start zoomed out enough that render_origin stays at the world origin (64 * 4.8 > 200.3).
    app.cam = Camera { target: offset + Vec3::new(0.3, 0.2, 0.125), distance: 12.0, pitch: 0.7, yaw: -0.8, fov: 0.0, ..Default::default() };
    let far_cam = app.cam;
    sync_render_origin(&mut app, &far_cam);
    assert_eq!(render_origin(&app), Vec3::ZERO);

    let ctx = egui::Context::default();
    crate::preview::update(&mut app, &ctx);
    assert!(app.preview.active, "extrude preview should be active");
    assert_eq!(app.preview.error, None);
    assert!(!app.preview.is_running_for_tests());
    assert_eq!(app.preview.shown_origin(), Vec3::ZERO);
    let kept_key = app.preview.key;
    let kept_shown_key = app.preview.shown_key_for_tests();
    let kept_scene = app.preview.slot.lock().unwrap().clone().unwrap();

    // Zoom in so render_origin moves to the target (64 * 0.64 < 200.3).
    app.cam.distance = 1.6;
    let close_cam = app.cam;
    sync_render_origin(&mut app, &close_cam);
    let new_origin = render_origin(&app);
    assert_eq!(new_origin, close_cam.target);

    // Updating the preview after the origin shift must not rebuild or restart the tool.
    crate::preview::update(&mut app, &ctx);
    assert_eq!(app.preview.key, kept_key, "zooming across a render_origin change must not rebuild the preview");
    assert_eq!(app.preview.shown_key_for_tests(), kept_shown_key, "preview job key must ignore render_origin");
    assert_eq!(app.preview.shown_origin(), Vec3::ZERO, "existing preview keeps the origin it was built with");
    assert!(!app.preview.is_running_for_tests(), "zooming across a render_origin change must not start a preview worker");

    let rect = Rect::from_min_size(Pos2::ZERO, vec2(256.0, 256.0));
    app.viewport.rect = Some(rect);
    let bounds = scene_bounds(&app);
    let pv_offset = preview_offset(&app, new_origin);
    assert_eq!(pv_offset, (Vec3::ZERO - new_origin).to_f32(), "preview built at old origin must offset into the new origin");

    let render_cam = close_cam.shifted(new_origin);
    let shifted = Aabb3 { min: bounds.min - new_origin, max: bounds.max - new_origin };
    let vp = render_cam.view_proj_bounds(1.0, &solidcraft_engine::render::view_bounds(&shifted));
    let eye = render_cam.eye().to_f32();
    let model = build_scene(&app);
    let Some(reused) = crate::gpu::render_offscreen_preview_offset(
        model.clone(),
        kept_scene,
        pv_offset,
        None,
        vp.to_f32(),
        render_cam.back().to_f32(),
        [eye[0], eye[1], eye[2], 0.0],
        256,
    ) else {
        return;
    };

    let cmds = crate::dialogs::apply_commands(&app, app.dialog.as_ref().unwrap()).unwrap();
    let fresh_scene = crate::extrude_preview::StraightPreview::default().compute(&app, &cmds, crate::preview::colors(&app)).unwrap().unwrap().scene;
    assert_eq!(solidcraft_viewport_gpu::view::origin_bits(fresh_scene.origin), solidcraft_viewport_gpu::view::origin_bits(new_origin));
    let rebuilt = crate::gpu::render_offscreen_preview_offset(
        model.clone(),
        fresh_scene,
        [0.0; 3],
        None,
        vp.to_f32(),
        render_cam.back().to_f32(),
        [eye[0], eye[1], eye[2], 0.0],
        256,
    )
    .unwrap();
    let model_only = crate::gpu::render_offscreen(
        model,
        None,
        vp.to_f32(),
        render_cam.back().to_f32(),
        [eye[0], eye[1], eye[2], 0.0],
        256,
        None,
        [0.0; 8],
        [0.0; 44],
    )
    .unwrap();
    let preview_pixels = rebuilt.iter().zip(&model_only).filter(|(a, b)| a.abs_diff(**b) > 8).count();
    assert!(preview_pixels > 50, "extrude preview should contribute visible pixels: {preview_pixels}");

    let (mut max_diff, mut diff_gt_8) = (0u8, 0usize);
    for (a, b) in reused.iter().zip(&rebuilt) {
        let d = a.abs_diff(*b);
        max_diff = max_diff.max(d);
        if d > 8 {
            diff_gt_8 += 1;
        }
    }
    assert!(diff_gt_8 == 0, "kept preview drifted after render_origin changed: diff_gt_8={diff_gt_8}, max_diff={max_diff}");
}
