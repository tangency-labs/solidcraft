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

/// A base on the ground and an arm beside its hinge 28 mm above it, seen from the front (#46160).
/// The arm is `jointed` to the base or loose.
fn base_and_arm(jointed: bool, gpu: bool, style: crate::prefs::GroundShadowStyle) -> crate::scenario::Harness {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    if gpu {
        h.app.viewport.gpu =
            Some(GpuTarget { format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm, depth: None, samples: 1, tess: false, oit: false, edges: false });
        h.app.viewport.suspend_refinement = true;
    }
    h.app.ui.ground_shadow = true;
    h.app.preferences.ground_shadow_style = style;
    let mut run = |command: &str, p| h.app.run(command, p).unwrap();
    for (name, corner, size) in [("Base", [0, 0, 0], [60, 40, 10]), ("Arm", [26, 16, 24], [60, 8, 8])] {
        run("component.activate", json!({"component": "root"}));
        run("component.create", json!({"name": name}));
        run("solid.box", json!({"length": size[0], "width": size[1], "height": size[2], "corner": corner}));
    }
    run("component.activate", json!({"component": "root"}));
    run("occurrence.ground", json!({"occurrence": "Base", "grounded": true}));
    if jointed {
        let at = |o: &str| json!({"occurrence": o, "point": [30, 20, 28], "z": [0, 1, 0]});
        run("joint.create", json!({"type": "revolute", "a": at("Base"), "b": at("Arm"), "flip": true, "name": "Hinge"}));
    }
    run("assemble.begin", json!({}));
    h.call("ui.view", json!({"view": "front"}));
    h.app.cam.distance = 400.0;
    h.frames(3);
    h
}

/// Where the arm's far end is at `degrees` below level.
fn arm_end(degrees: f64) -> Vec3 {
    let a = degrees.to_radians();
    Vec3::new(30.0 + 50.0 * a.det_cos(), 16.0, 28.0 - 50.0 * a.det_sin())
}

fn pointer(h: &mut crate::scenario::Harness, to: Vec3, button: Option<bool>) {
    let [x, y] = h.at(&json!({"world": [to.x, to.y, to.z]})).unwrap();
    let pos = egui::pos2(x as f32, y as f32);
    h.app.synthetic.push(egui::Event::PointerMoved(pos));
    if let Some(pressed) = button {
        h.app.synthetic.push(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() });
    }
    while !h.app.synthetic.is_empty() {
        h.frame();
    }
    h.frames(3);
}

/// Let go, and wait for the design to have the part where it was let go.
fn let_go(h: &mut crate::scenario::Harness, at: Vec3) {
    pointer(h, at, Some(false));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while h.app.released.is_some() {
        assert!(std::time::Instant::now() < deadline, "the release did not land");
        std::thread::sleep(std::time::Duration::from_millis(1));
        h.frame();
    }
    h.frames(2);
}

/// The ground shadow the view shows: the corners of its triangles in the camera's Z-up frame.
fn shadow_corners(app: &SolveApp) -> Vec<Vec3> {
    let shadow = shadow_geometry(app, &crate::open_meshing::shown_world(app));
    let bytes = shadow.projection.as_ref().map_or(&*shadow.bytes, |p| &p.fallback);
    corners(app, bytes)
}

fn corners(app: &SolveApp, bytes: &[u8]) -> Vec<Vec3> {
    let point = |v: &[u8; crate::gpu::TRI_SIZE]| {
        let read = |i: usize| f64::from(f32::from_le_bytes(v[i..i + 4].try_into().unwrap()));
        app.cam.to_frame(Vec3::new(read(0), read(4), read(8)))
    };
    bytes.as_chunks::<{ crate::gpu::TRI_SIZE }>().0.iter().map(point).collect()
}

/// The ground the ambient occlusion darkens in the next frame: the frame's own before the one of
/// the scene the renderer was handed last. Without a GPU none is handed over, and one is built.
fn darkened_ground(app: &SolveApp) -> solidcraft_viewport_gpu::view::GroundAo {
    let handed = || {
        if app.viewport.gpu.is_none() {
            return build_scene(app).ground_ao;
        }
        app.viewport.last_scene.lock().unwrap().as_ref().expect("a scene was handed over").ground_ao
    };
    joint_motions::ground(app).or_else(|| ground::settled(app)).or_else(handed).unwrap()
}

/// The height of the shadow, which the ground the ambient occlusion darkens must share.
fn shown_ground(app: &SolveApp) -> f64 {
    let shadow = shadow_corners(app)[0].z;
    let darkened = corners(app, &darkened_ground(app).vertices(None))[0].z;
    assert!((shadow - darkened).abs() < HELD, "one ground for the shadow at {shadow} and the ambient occlusion at {darkened}");
    shadow
}

/// The 48 corners of the outline of the ellipse under the base.
fn base_shadow(app: &SolveApp) -> Vec<Vec3> {
    let drawn = shadow_corners(app);
    let [rx, ry] = cad_geom::ground_shadow::radii(&solidcraft_engine::geom::Aabb3 { min: Vec3::ZERO, max: Vec3::new(60.0, 40.0, 10.0) });
    let corner = |k: u32| {
        let turn = f64::from(k) * std::f64::consts::TAU / 48.0;
        let (x, y) = (30.0 + rx * turn.det_cos(), 20.0 + ry * turn.det_sin());
        let there = drawn.iter().find(|p| (p.x - x).abs().max((p.y - y).abs()) < HELD);
        *there.unwrap_or_else(|| panic!("the base's ellipse goes through {x}, {y}"))
    };
    (0..48).map(corner).collect()
}

fn assert_same(a: &[Vec3], b: &[Vec3], within: f64, what: &str) {
    assert_eq!(a.len(), b.len(), "{what}");
    let off = a.iter().zip(b).map(|(a, b)| a.dist(*b)).fold(0.0, f64::max);
    assert!(off < within, "{what}: {off} mm apart");
}

/// A micrometre a millimetre of the model's diagonal lies between it and its ground.
const GROUND_GAP: f64 = 0.2;

/// What the ground and a shadow that stay may move: the rounding of the corners.
const HELD: f64 = 1e-4;

/// #46160: an arm dragged about its joint swings under the ground and up again. The base's shadow
/// stays as it was, the arm's is the one the same pose has at rest, and only letting go of an arm
/// below the ground takes the ground down, once. Drawn moved on the GPU or placed, in both styles.
#[test]
fn the_ground_stays_while_a_joint_drag_swings_a_part_under_it() {
    use crate::prefs::GroundShadowStyle::{Ellipse, Projected};
    for (gpu, style) in [(true, Ellipse), (false, Ellipse), (true, Projected)] {
        let what = format!("gpu {gpu}, {style:?}");
        let mut h = base_and_arm(true, gpu, style);
        let (base, rest) = (base_shadow(&h.app), shown_ground(&h.app));
        assert!((-GROUND_GAP..0.0).contains(&rest), "{what}: {rest}");
        pointer(&mut h, arm_end(0.0), Some(true));
        for degrees in [10.0, 30.0, 60.0, 90.0, 30.0, -40.0, 30.0, 60.0] {
            pointer(&mut h, arm_end(degrees), None);
            assert_eq!(joint_motions::ground(&h.app).is_some(), gpu, "{what}: drawn moved on the GPU");
            let ground = shown_ground(&h.app);
            assert!((ground - rest).abs() < HELD, "{what}: the ground at {ground}, not {rest}, at {degrees} degrees");
            assert_same(&base_shadow(&h.app), &base, HELD, &format!("{what}: the base's shadow at {degrees} degrees"));
        }
        let_go(&mut h, arm_end(60.0));
        let (low, lowest) = (shown_ground(&h.app), 28.0 - 56.0 * 60f64.to_radians().det_sin() - 4.0 * 60f64.to_radians().det_cos());
        assert!((low - lowest).abs() < 0.5, "{what}: let go below the ground, the ground lies under the arm: {low}, not {lowest}");

        // Dragged level from where it was let go, the arm's box is the level arm's: the corners of
        // the box it had at 60 degrees would reach far under it and make its shadow larger.
        pointer(&mut h, arm_end(60.0), Some(true));
        pointer(&mut h, arm_end(0.0), None);
        let ground = shown_ground(&h.app);
        assert!((ground - low).abs() < HELD, "{what}: the ground stays while the arm comes up: {ground}, not {low}");
        let dragged = shadow_corners(&h.app);
        let_go(&mut h, arm_end(0.0));
        let ground = shown_ground(&h.app);
        assert!((-GROUND_GAP..0.0).contains(&ground), "{what}: back on the origin's ground: {ground}");
        let flat = |c: Vec<Vec3>| -> Vec<Vec3> { c.into_iter().map(|p| Vec3::new(p.x, p.y, 0.0)).collect() };
        assert_same(&flat(dragged), &flat(shadow_corners(&h.app)), 0.01, &format!("{what}: letting go changes the height alone"));
    }
}

/// The whole height of the ground stays, its little gap too, however far a part goes: 1 m along
/// the ground, which makes that gap a millimetre wider once it is let go.
#[test]
fn the_ground_stays_under_a_part_dragged_far_along_it() {
    use crate::prefs::GroundShadowStyle::{Ellipse, Projected};
    for (gpu, style) in [(true, Ellipse), (false, Ellipse), (true, Projected)] {
        let mut h = base_and_arm(false, gpu, style);
        h.app.cam.distance = 4000.0;
        h.frames(2);
        let (base, rest) = (base_shadow(&h.app), shown_ground(&h.app));
        let from = arm_end(0.0);
        pointer(&mut h, from, Some(true));
        for along in [200.0, 1000.0] {
            pointer(&mut h, from + Vec3::new(along, 0.0, 0.0), None);
            assert!(crate::occurrence_drag::active(&h.app), "the loose arm is dragged");
            let ground = shown_ground(&h.app);
            assert!((ground - rest).abs() < HELD, "gpu {gpu}, {style:?}: {ground}, not {rest}, {along} mm along");
            assert_same(&base_shadow(&h.app), &base, HELD, "the base's shadow");
        }
        let_go(&mut h, from + Vec3::new(1000.0, 0.0, 0.0));
        let gap = 1e-3 * (1.0 + ground_bounds(&h.app, &crate::open_meshing::shown_world(&h.app)).diagonal());
        let ground = shown_ground(&h.app);
        assert!(gap > 1.0 && (ground + gap).abs() < HELD, "gpu {gpu}, {style:?}: let go, it is measured again: {ground}, not {gap} down");
    }
}

/// A turned part's box is the one round its outline until its mesh is made, and the shadow is
/// drawn again when it is, though nothing moved since.
#[test]
fn the_shadow_of_a_held_part_follows_its_mesh() {
    let mut h = base_and_arm(true, true, crate::prefs::GroundShadowStyle::Ellipse);
    pointer(&mut h, arm_end(0.0), Some(true));
    pointer(&mut h, arm_end(60.0), None);
    let_go(&mut h, arm_end(60.0));
    pointer(&mut h, arm_end(60.0), Some(true));
    pointer(&mut h, arm_end(0.0), None);
    let exact = shadow_corners(&h.app);
    joint_motions::without_meshes(&mut h.app);
    let reach = |corners: &[Vec3]| corners.iter().map(|p| p.x).fold(f64::MIN, f64::max);
    let outlined = reach(&shadow_corners(&h.app));
    assert!(outlined > reach(&exact) + 1.0, "the turned corners reach farther: {outlined}, not {}", reach(&exact));
    h.frames(1);
    assert_same(&shadow_corners(&h.app), &exact, HELD, "the mesh is measured though the pointer rests");
}

/// So it is for a body that lies still: its shadow comes from the outline until the mesh is made.
#[test]
fn a_shadow_from_an_outline_is_drawn_again_from_the_mesh() {
    let mut session = solidcraft_engine_app::session();
    session.execute("solid.cylinder", &json!({"radius": 5, "height": 12, "operation": "new"})).unwrap();
    let mut app = SolveApp::new(session, crate::Services::default());
    app.preferences.display_quality = "fine".into();
    let fine = crate::prefs::drawn_quality(&app);
    let world = crate::open_meshing::shown_world(&app);
    let outlined = shadow_geometry(&app, &world).bytes;
    assert!(std::sync::Arc::ptr_eq(&outlined, &shadow_geometry(&app, &world).bytes), "kept while nothing changes");
    assert!(world.bodies[0].plan_mesh_in_place_at(fine).is_some());
    let meshed = shadow_geometry(&app, &world).bytes;
    assert!(!std::sync::Arc::ptr_eq(&outlined, &meshed), "drawn again");
    assert!(std::sync::Arc::ptr_eq(&meshed, &shadow_geometry(&app, &world).bytes), "and kept");
}

/// Forty different parts a drag moves wait for their meshes in one list: at most 16 are made at
/// once, none on the window thread, and a drag that is over begins no more.
#[test]
fn the_meshes_of_many_dragged_parts_are_made_a_few_at_a_time() {
    use solidcraft_engine::doc::ModelBody;
    use solidcraft_engine::kernel::{self, api};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
    use std::sync::{Arc, Mutex};
    use std::thread::ThreadId;
    use std::time::{Duration, Instant};

    /// How many meshes are being made at once, the most of them, and which by which threads.
    #[derive(Debug, Default)]
    struct Reads {
        dragging: AtomicBool,
        now: AtomicUsize,
        most: AtomicUsize,
        made: Mutex<Vec<(usize, ThreadId)>>,
    }
    /// A body whose kernel takes a while to hand over what its mesh is made from. (It gets none in
    /// the end: only solidcore's bodies have a display plan.)
    #[derive(Debug)]
    struct Slow(usize, api::record::brep::Brep, Arc<Reads>);
    impl api::HeldBody for Slow {
        fn backend(&self) -> api::BackendId {
            api::BackendId("test")
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn export(&self) -> Result<api::Exported, api::BackendError> {
            let reads = &self.2;
            if reads.dragging.load(SeqCst) {
                reads.made.lock().unwrap().push((self.0, std::thread::current().id()));
                reads.most.fetch_max(reads.now.fetch_add(1, SeqCst) + 1, SeqCst);
                std::thread::sleep(Duration::from_millis(50));
                reads.now.fetch_sub(1, SeqCst);
            }
            Ok(api::Exported { record: self.1.clone(), history: None })
        }
    }

    let reads = Arc::new(Reads::default());
    let app = SolveApp::new(solidcraft_engine_app::session(), crate::Services::default());
    let mut parts: Vec<(ModelBody, Aabb3)> = (0..40_usize)
        .map(|i| {
            let size = Vec3::new(10.0 + i as f64, 10.0, 10.0);
            let record = kernel::box_solid(Vec3::ZERO, size).unwrap().try_record().unwrap().clone();
            let body = ModelBody::new(format!("Part{i}"), kernel::Body::held(Arc::new(Slow(i, record, reads.clone()))), 1);
            (body, Aabb3 { min: Vec3::ZERO, max: size })
        })
        .collect();
    let bar = Vec3::new(5.0, 5.0, 60.0);
    parts.push((ModelBody::new("Bar".into(), kernel::box_solid(Vec3::ZERO, bar).unwrap(), 1), Aabb3 { min: Vec3::ZERO, max: bar }));
    let quality = crate::prefs::drawn_quality(&app);
    let begin = |trees: &mut ground::MeshTrees| -> Vec<_> { parts.iter().map(|(b, bb)| ground::MovedBody::new(&app, b, *bb, trees)).collect() };
    reads.dragging.store(true, SeqCst);

    let mut trees = ground::MeshTrees::default();
    let mut moved = begin(&mut trees);
    ground::measure(&app, moved.iter_mut(), &mut trees);
    assert!(moved.iter().all(ground::MovedBody::cold), "the boxes of the outlines meanwhile");
    drop((moved, trees));
    let began = Instant::now();
    while ground::meshing(&app) {
        assert!(began.elapsed() < Duration::from_secs(60), "the thread ends with its drag");
        std::thread::sleep(Duration::from_millis(1));
    }
    let most = reads.most.load(SeqCst);
    assert!(most <= 16, "{most} at once");
    let made: std::collections::HashSet<usize> = reads.made.lock().unwrap().iter().map(|(part, _)| *part).collect();
    assert!(made.len() <= 16, "no more begun once the drag is over: {}", made.len());

    let mut trees = ground::MeshTrees::default();
    let mut moved = begin(&mut trees);
    while moved.iter().any(|b| b.waits(quality)) {
        assert!(began.elapsed() < Duration::from_secs(60), "the next drag's meshes are made");
        ground::measure(&app, moved.iter_mut(), &mut trees);
        std::thread::sleep(Duration::from_millis(1));
    }
    ground::measure(&app, moved.iter_mut(), &mut trees);
    assert!(!moved[40].cold(), "a part with a mesh is measured by it");
    let made: std::collections::HashSet<usize> = reads.made.lock().unwrap().iter().map(|(part, _)| *part).collect();
    assert_eq!(made.len(), 40, "every part's turn came");
    let most = reads.most.load(SeqCst);
    assert!((1..=16).contains(&most), "{most} at once");
    assert!(reads.made.lock().unwrap().iter().all(|(_, by)| *by != std::thread::current().id()), "none on the window thread");
}

/// So it stays while a loose part is dragged through the ground in Assemble mode, and while a
/// motion study is played as a preview.
#[test]
fn the_ground_stays_while_a_loose_part_is_dragged_and_a_motion_is_played() {
    for gpu in [true, false] {
        let mut h = base_and_arm(false, gpu, crate::prefs::GroundShadowStyle::Ellipse);
        let (base, rest) = (base_shadow(&h.app), shown_ground(&h.app));
        let from = arm_end(0.0);
        pointer(&mut h, from, Some(true));
        for down in [10.0, 40.0, 60.0] {
            pointer(&mut h, from - Vec3::new(0.0, 0.0, down), None);
            assert!(crate::occurrence_drag::active(&h.app), "the loose arm is dragged");
            assert!((shown_ground(&h.app) - rest).abs() < HELD, "gpu {gpu}: {down} mm down");
            assert_same(&base_shadow(&h.app), &base, HELD, "the base's shadow");
        }
        let_go(&mut h, from - Vec3::new(0.0, 0.0, 60.0));
        let low = shown_ground(&h.app);
        assert!((low + 36.0).abs() < 1.0, "gpu {gpu}: let go 36 mm under the ground, the ground lies under it: {low}");

        let mut h = base_and_arm(true, gpu, crate::prefs::GroundShadowStyle::Ellipse);
        h.app.run("assemble.finish", json!({})).unwrap();
        h.app.run("motion.study", json!({"name": "Swing", "steps": 10, "keys": [{"joint": "Hinge", "points": [[0, 0], [10, 360]]}]})).unwrap();
        h.frames(2);
        assert_eq!(shown_ground(&h.app), rest);
        for step in 1..=10 {
            h.app.run("motion.play", json!({"study": "Swing", "step": step, "preview": true})).unwrap();
            h.frames(2);
            assert!(h.app.session.play_preview.is_some());
            assert!((shown_ground(&h.app) - rest).abs() < HELD, "gpu {gpu}: step {step}");
            assert_same(&base_shadow(&h.app), &base, HELD, "the base's shadow");
        }
    }
}

/// A part turned with its Move triad, drawn as a layer: the ground stays until the triad is let
/// go, though the part keeps its uncaptured place, and its box is the turned part's.
#[test]
fn the_ground_stays_until_a_move_triad_is_let_go_in_both_up_axes() {
    for up in [UpAxis::Z, UpAxis::Y] {
        let mut h = base_and_arm(false, true, crate::prefs::GroundShadowStyle::Ellipse);
        h.app.run("assemble.finish", json!({})).unwrap();
        let arm = h.app.run("occurrence.copy", json!({"occurrence": "Arm", "translate": [0, 60, 0]})).unwrap()["occurrence"].as_u64().unwrap();
        h.frames(2);
        h.app.cam.up = up;
        // (the scene of the turned view, without a frame)
        let key = scene_key(&h.app);
        publish_model_scene(&mut h.app, key);
        drag_layer::whole_scene_built(&mut h.app);
        let rest = shown_ground(&h.app);
        let placed = h.app.session.doc.occurrences.iter().find(|o| o.id == arm).unwrap().transform;
        // (about the origin, which takes the arm's far end down)
        let axis = if up == UpAxis::Z { [0, 1, 0] } else { [0, 0, -1] };
        for degrees in [45, 90] {
            let turn = json!({"occurrence": arm, "base_transform": placed, "capture": false, "axis": axis, "angle": format!("{degrees} deg")});
            h.app.run("occurrence.move", turn).unwrap();
            drag_layer::follow(&mut h.app);
            h.app.viewport.ground.dragging = true;
            assert!(drag_layer::scenes(&mut h.app).is_some(), "{up:?}: drawn as a layer at {degrees} degrees");
            assert!((shown_ground(&h.app) - rest).abs() < HELD, "{up:?}: {degrees} degrees");
            let world = crate::open_meshing::shown_world(&h.app);
            for (body, (name, bounds)) in world.bodies.iter().zip(body_bounds(&h.app, &world).iter()) {
                let exact = body.mesh_bounds();
                assert!(bounds.min.dist(exact.min) + bounds.max.dist(exact.max) < 1e-6, "{name}: {bounds:?}, not {exact:?}");
            }
        }
        // The scene built meanwhile keeps the old ground, which the frame replaces once it is let go.
        let height = |app: &SolveApp, ao: solidcraft_viewport_gpu::view::GroundAo| corners(app, &ao.vertices(None))[0].z;
        ground::scene_built(&mut h.app);
        let held = build_scene(&h.app).ground_ao.unwrap();
        assert!((height(&h.app, held) - rest).abs() < HELD && ground::settled(&h.app).is_none(), "{up:?}: held");
        h.app.viewport.ground.dragging = false;
        let low = shown_ground(&h.app);
        assert!(low < rest - 20.0, "{up:?}: let go, the ground lies under the part: {low}");
        let settled = ground::settled(&h.app).expect("the ambient occlusion moves to the new ground without a new scene");
        assert!((height(&h.app, settled) - low).abs() < HELD, "{up:?}: on the same ground as the shadow");
        ground::scene_built(&mut h.app);
        assert!(ground::settled(&h.app).is_none(), "{up:?}: a scene built at rest has its ground");
    }
}

/// Align shows a body hung under another one, below the ground: the ground stays until OK.
#[test]
fn the_ground_stays_while_align_shows_a_body_under_it() {
    let mut h = crate::scenario::Harness::new();
    h.app.ui.ground_shadow = true;
    h.app.preferences.ground_shadow_style = crate::prefs::GroundShadowStyle::Ellipse;
    for (x, size) in [(0, 40), (100, 20)] {
        h.app.run("solid.box", json!({"length": size, "width": size, "height": 10, "corner": [x, 0, 0], "operation": "new"})).unwrap();
    }
    h.frames(2);
    let rest = shown_ground(&h.app);
    h.app.start("solid.align");
    let from = crate::dialogs::face_sel(&h.app.session, Vec3::new(110.0, 10.0, 10.0)).unwrap();
    let to = crate::dialogs::face_sel(&h.app.session, Vec3::new(20.0, 20.0, 0.0)).unwrap();
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[1].items = vec![from];
    d.inputs[2].items = vec![to];
    d.preview_enabled = true;
    h.settle();
    // (the body glides there, and the ground stays all the way)
    for _ in 0..60 {
        h.frames_after_preview(1);
        assert!((shown_ground(&h.app) - rest).abs() < HELD);
    }
    let casts = h.app.preview.shadow_casts().unwrap();
    assert!(casts.iter().any(|b| b.min.z < -9.0), "shown under the other body: {casts:?}");
    assert!((shown_ground(&h.app) - rest).abs() < HELD);
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.settle();
    let low = shown_ground(&h.app);
    assert!((low + 10.0).abs() < GROUND_GAP, "OK leaves it there: {low}");
}
