//! `camera_motion` sends the drawn camera without building the whole projection for it: the same
//! camera, so the same `view.navigate` call and the same view, without the scene's box at every
//! frame of a drag.

use super::*;
use serde_json::Value;
use solidcraft_viewport::UpAxis;

/// `camera_motion` as it was: it built the whole projection to read its camera.
fn camera_motion_before(app: &mut SolveApp, rect: Rect, mut params: Value) {
    let rect = crate::render_workspace::camera_rect(app, rect);
    let stored_fov = app.cam.fov;
    params["camera"] = json!(projection(app, rect).cam);
    params["viewport"] = json!([rect.width().max(1.0), rect.height().max(1.0)]);
    params["free_orbit"] = json!(app.preferences.navigation.free_orbit);
    let _ = app.run("view.navigate", params);
    app.cam.fov = stored_fov;
}

/// The old motion or the new one.
type MotionFn = fn(&mut SolveApp, Rect, Value);

/// A fixed-seed xorshift, so a failure replays.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// In [0, 1).
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }

    fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.unit()
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    fn coin(&mut self) -> bool {
        self.next() & 1 == 1
    }
}

fn start_camera() -> Camera {
    Camera { target: Vec3::new(20.0, 5.0, 3.0), yaw: 0.6, pitch: 0.4, distance: 150.0, ..Default::default() }
}

/// A design with `bodies` boxes in a row and `sketches` finished, unused circles beside them, so
/// the scene's box has bodies and sketches to cover.
fn app(bodies: usize, sketches: usize) -> SolveApp {
    let mut s = solidcraft_engine_app::session();
    for i in 0..bodies {
        let corner = [i as f64 * 15.0, 0.0, 0.0];
        s.execute("solid.box", &json!({"length": 10, "width": 8, "height": 6, "corner": corner})).unwrap();
    }
    for i in 0..sketches {
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        s.execute("sketch.circle.center", &json!({"center": [i as f64 * 12.0, -40.0], "radius": 4})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
    }
    let mut app = SolveApp::new(s, crate::Services::default());
    app.home.open = false;
    app.cam = start_camera();
    app
}

fn bits(cam: &Camera) -> [u64; 8] {
    [cam.target.x, cam.target.y, cam.target.z, cam.yaw, cam.pitch, cam.roll, cam.distance, cam.fov].map(f64::to_bits)
}

/// Everything a camera motion can change, written out exactly (`-0.0` and `0.0` differ).
fn state(app: &SolveApp) -> (String, [u64; 8]) {
    let shown = format!("{:?} | {:?} | {:?} | {:?}", app.cam, app.cam_anim, app.session.camera, app.viewport.orbit_free);
    (shown, bits(&app.cam))
}

fn random_camera(rng: &mut Rng) -> Camera {
    Camera {
        target: Vec3::new(rng.range(-500.0, 500.0), rng.range(-500.0, 500.0), rng.range(-500.0, 500.0)),
        yaw: rng.range(-7.0, 7.0),
        pitch: rng.range(-1.5, 1.5),
        roll: if rng.below(4) == 0 { rng.range(0.0, 6.0) } else { 0.0 },
        distance: rng.range(1.0, 2000.0),
        fov: if rng.coin() { 0.0 } else { rng.range(0.1, 1.2) },
        up: if rng.below(5) == 0 { UpAxis::Y } else { UpAxis::Z },
        frame: None,
        shift: [0.0; 2],
    }
}

/// Ordinary view rectangles and degenerate ones: empty, inside out, past `viewport`'s range, infinite.
/// No NaN here: these tests also make the rectangle the view's own (`app.viewport.rect`), and
/// `render_workspace::camera_rect`, old and new path alike, compares the two, which egui refuses
/// for a NaN position in debug builds. A view laid out by egui is never NaN; a NaN rectangle that
/// is not the view's goes through `camera_motion_refuses_and_accepts_at_the_same_limits_as_before`.
fn random_rect(rng: &mut Rng) -> Rect {
    match rng.below(10) {
        0 => Rect::from_min_size(pos2(0.0, 0.0), vec2(0.0, 0.0)),
        1 => Rect::from_min_max(pos2(300.0, 200.0), pos2(10.0, 10.0)),
        2 => Rect::from_min_size(pos2(0.0, 0.0), vec2(1.0, 1.0)),
        3 => Rect::from_min_size(pos2(0.0, 0.0), vec2(2_000_000.0, 600.0)),
        4 => Rect::from_min_size(pos2(0.0, 0.0), vec2(f32::INFINITY, 600.0)),
        5 => Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, f32::INFINITY)),
        _ => Rect::from_min_size(
            pos2(rng.range(0.0, 400.0) as f32, rng.range(0.0, 300.0) as f32),
            vec2(rng.range(50.0, 1600.0) as f32, rng.range(50.0, 1000.0) as f32),
        ),
    }
}

fn random_delta(rng: &mut Rng) -> Value {
    json!([rng.range(-60.0, 60.0), rng.range(-60.0, 60.0)])
}

fn random_point(rng: &mut Rng) -> Value {
    json!([rng.range(-300.0, 300.0), rng.range(-300.0, 300.0), rng.range(-300.0, 300.0)])
}

fn random_motion(rng: &mut Rng) -> Value {
    match rng.below(12) {
        0..=2 => json!({"motion": "orbit", "delta": random_delta(rng)}),
        3 => {
            let delta = random_delta(rng);
            json!({"motion": "orbit", "delta": delta, "pivot": random_point(rng)})
        }
        4..=5 => json!({"motion": "pan", "delta": random_delta(rng)}),
        6 => json!({"motion": "zoom", "factor": rng.range(0.5, 2.0)}),
        7 => {
            let factor = rng.range(0.5, 2.0);
            json!({"motion": "zoom", "factor": factor, "anchor": random_point(rng)})
        }
        // Refused: a delta or a factor out of range, a delta that is not a number, no motion.
        8 => json!({"motion": "pan", "delta": [20_000.0, 0.0]}),
        9 => json!({"motion": "zoom", "factor": 0.01}),
        10 => json!({"motion": "orbit", "delta": [f64::NAN, 1.0]}),
        _ => json!({"motion": "spin"}),
    }
}

/// The old motion on one app and the new one on the other.
fn step_both(before: &mut SolveApp, after: &mut SolveApp, rect: Rect, params: &Value) {
    camera_motion_before(before, rect, params.clone());
    camera_motion(after, rect, params.clone());
}

/// Walks of the scene for its box while `motion` runs each of `frames` over `rect`.
fn walks(app: &mut SolveApp, motion: MotionFn, rect: Rect, frames: &[Value]) -> usize {
    let start = crate::viewport::scene_bounds_walks();
    for params in frames {
        motion(app, rect, params.clone());
    }
    crate::viewport::scene_bounds_walks() - start
}

#[test]
fn the_drawn_camera_is_the_projections_camera() {
    let mut app = app(2, 1);
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let hostile = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e300, -0.0];
    for i in 0..600u32 {
        app.cam = random_camera(&mut rng);
        if i.is_multiple_of(7) {
            // A camera no command takes: the copy must still be the same, field for field.
            let value = hostile[rng.below(5) as usize];
            match rng.below(4) {
                0 => app.cam.distance = value,
                1 => app.cam.fov = value,
                2 => app.cam.target.x = value,
                _ => app.cam.pitch = value,
            }
        }
        app.ui.perspective = rng.coin();
        app.ui.auto_ortho_faces = rng.below(4) == 0;
        let rect = random_rect(&mut rng);
        app.viewport.rect = rng.coin().then_some(rect);
        let drawn = crate::viewport::drawn_camera(&app);
        let projected = projection(&app, rect).cam;
        assert_eq!(bits(&drawn), bits(&projected), "step {i}: {drawn:?} vs {projected:?}");
        assert_eq!(format!("{drawn:?}"), format!("{projected:?}"), "step {i}");
    }
}

#[test]
fn camera_motion_moves_the_view_as_before_frame_by_frame() {
    let mut before = app(3, 2);
    let mut after = app(3, 2);
    assert_eq!(state(&before), state(&after), "the two designs start alike");
    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    let mut moved = 0;
    for i in 0..400u32 {
        let perspective = rng.coin();
        let free_orbit = rng.below(3) == 0;
        let auto_ortho = rng.below(5) == 0;
        let rect = random_rect(&mut rng);
        let rect_is_the_view = rng.coin();
        let reset = i.is_multiple_of(50).then(|| random_camera(&mut rng));
        for app in [&mut before, &mut after] {
            app.ui.perspective = perspective;
            app.preferences.navigation.free_orbit = free_orbit;
            app.ui.auto_ortho_faces = auto_ortho;
            app.viewport.rect = rect_is_the_view.then_some(rect);
            if let Some(cam) = reset {
                app.cam = cam;
            }
        }
        let params = random_motion(&mut rng);
        let was = state(&after);
        step_both(&mut before, &mut after, rect, &params);
        assert_eq!(state(&before), state(&after), "step {i}: {params}");
        moved += usize::from(state(&after) != was);
    }
    assert!(moved > 100, "most motions move the view ({moved} of 400)");
}

#[test]
fn camera_motion_refuses_and_accepts_at_the_same_limits_as_before() {
    let view = Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0));
    let sized = |w: f32, h: f32| Rect::from_min_size(pos2(0.0, 0.0), vec2(w, h));
    let pan = json!({"motion": "pan", "delta": [3.0, 4.0]});
    let cases = [
        (view, json!({"motion": "pan", "delta": [10_000.0, -10_000.0]})),
        (view, json!({"motion": "pan", "delta": [10_000.001, 0.0]})),
        (view, json!({"motion": "orbit", "delta": [-10_000.0, 10_000.0]})),
        (view, json!({"motion": "orbit", "delta": [0.0, -10_000.5]})),
        (view, json!({"motion": "zoom", "factor": 0.05})),
        (view, json!({"motion": "zoom", "factor": 20.0})),
        (view, json!({"motion": "zoom", "factor": 0.0499})),
        (view, json!({"motion": "zoom", "factor": 20.01})),
        (view, json!({"motion": "zoom", "factor": f64::INFINITY})),
        (view, json!({"motion": "zoom", "factor": 2.0, "anchor": [1e300, 0.0, 0.0]})),
        (view, json!({"motion": "orbit", "delta": [5.0, 5.0], "pivot": [f64::NAN, 0.0, 0.0]})),
        (view, json!({"motion": "pan"})),
        (view, json!({})),
        (view, json!({"motion": "pan", "delta": [3.0, 4.0], "fit": true})),
        // `viewport` at the ends of its range and past them.
        (sized(1.0, 1.0), pan.clone()),
        (sized(0.5, 0.5), pan.clone()),
        (sized(1_000_000.0, 600.0), pan.clone()),
        (sized(1_000_064.0, 600.0), pan.clone()),
        (sized(f32::NAN, f32::NAN), pan),
        (sized(f32::INFINITY, 600.0), json!({"motion": "orbit", "delta": [3.0, 4.0], "pivot": [0, 0, 0]})),
    ];
    // A usable camera, then ones `view.navigate` refuses: the window keeps its camera either way.
    let breaks: [fn(&mut Camera); 3] = [|c| c.distance = f64::NAN, |c| c.pitch = 2.0, |c| c.target.y = f64::INFINITY];
    let mut cameras = vec![start_camera()];
    for change in breaks {
        let mut cam = start_camera();
        change(&mut cam);
        cameras.push(cam);
    }
    for cam in cameras {
        for perspective in [false, true] {
            let mut before = app(1, 1);
            let mut after = app(1, 1);
            for app in [&mut before, &mut after] {
                app.ui.perspective = perspective;
                app.cam = cam;
            }
            for (rect, params) in &cases {
                step_both(&mut before, &mut after, *rect, params);
                assert_eq!(state(&before), state(&after), "{params} over {rect:?}, perspective {perspective}, camera {cam:?}");
            }
        }
    }
}

/// The count that proves the fix: the old motion walked the scene for its box once per frame of
/// a drag, the new one never does.
#[test]
fn a_camera_motion_no_longer_walks_the_scene() {
    let mut before = app(3, 2);
    let mut after = app(3, 2);
    let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0));
    let frames: Vec<Value> = (0..60)
        .map(|i| match i % 3 {
            0 => json!({"motion": "orbit", "delta": [4.0, -2.0]}),
            1 => json!({"motion": "pan", "delta": [-3.0, 5.0]}),
            _ => json!({"motion": "zoom", "factor": 1.05}),
        })
        .collect();
    let old = walks(&mut before, camera_motion_before, rect, &frames);
    let new = walks(&mut after, camera_motion, rect, &frames);
    assert_eq!(state(&before), state(&after));
    assert_eq!(old - new, frames.len(), "one walk of the scene saved per frame");
    assert_eq!(new, 0, "a camera motion builds no projection");
}

/// `cargo test -p solidcraft-ui-egui --lib navigation::motion_tests::bench -- --ignored --nocapture`
#[test]
#[ignore = "bench: prints the walks of the scene before and after"]
fn bench_camera_motion_scene_walks() {
    let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, 800.0));
    let scenarios: [(&str, Value); 4] = [
        ("orbit drag", json!({"motion": "orbit", "delta": [3.0, -1.5]})),
        ("orbit about a pivot", json!({"motion": "orbit", "delta": [3.0, -1.5], "pivot": [40.0, 0.0, 3.0]})),
        ("pan drag", json!({"motion": "pan", "delta": [2.0, 1.0]})),
        ("wheel zoom", json!({"motion": "zoom", "factor": 1.002})),
    ];
    println!("24 boxes and 24 sketches, 600 frames each: walks of the scene for its box");
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---|---|---|");
    let (mut old_ms, mut new_ms) = (0.0, 0.0);
    for (name, params) in scenarios {
        let frames: Vec<Value> = std::iter::repeat_n(params, 600).collect();
        let mut before = app(24, 24);
        let mut after = app(24, 24);
        let clock = std::time::Instant::now();
        let old = walks(&mut before, camera_motion_before, rect, &frames);
        old_ms += clock.elapsed().as_secs_f64() * 1000.0;
        let clock = std::time::Instant::now();
        let new = walks(&mut after, camera_motion, rect, &frames);
        new_ms += clock.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(state(&before), state(&after), "{name}");
        let speedup = if new == 0 { format!("{old} walks saved, none left") } else { format!("{:.1}x", old as f64 / new as f64) };
        println!("| {name} | {old} | {new} | {speedup} |");
    }
    println!("time (indicative, all scenarios): {old_ms:.1} ms before, {new_ms:.1} ms after");
}
