//! The grid leaves out the pieces outside the picture (#43517) and nothing else.

use super::*;

/// A view of the empty design: the grid on the ground, or on the plane of an open sketch.
struct View {
    what: &'static str,
    sketch: bool,
    perspective: bool,
    pitch: f64,
    distance: f64,
}

const STEEP: f64 = std::f64::consts::FRAC_PI_2;

/// Isometric, from above and nearly along the ground; without and with perspective; on a sketch's
/// plane; and at half heights either side of 100 mm, where the spacing goes from 1 mm to 10 mm.
fn views() -> Vec<View> {
    let mut views = Vec::new();
    for (what, sketch, pitch) in [("isometric", false, 0.615), ("from above", false, STEEP), ("low", false, 0.12), ("on a sketch", true, 0.9)] {
        for perspective in [false, true] {
            for half_height in [40.0, 99.0, 101.0] {
                views.push(View { what, sketch, perspective, pitch, distance: half_height });
            }
        }
    }
    views
}

/// The app looking as `view` says, with a middle that is off the spacing.
fn looking(view: &View) -> SolveApp {
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    app.ui.show_grid = true;
    app.preferences.grid_follows_view = false;
    if view.sketch {
        app.run("sketch.create", json!({"plane": "XZ"})).unwrap();
    }
    app.ui.perspective = view.perspective;
    app.cam.fov = if view.perspective { 0.8 } else { 0.0 };
    app.cam.yaw = 0.7;
    app.cam.pitch = view.pitch;
    app.cam.target = Vec3::new(3.7, -1.9, 0.0);
    app.cam.distance = 1.0;
    app.cam.distance = view.distance / app.cam.half_height();
    app
}

/// The grid drawn for the whole plane and for the picture `paint` at `ppp` pixels per point, of a
/// view framed in `frame`.
fn whole_and_drawn(app: &SolveApp, frame: Rect, paint: Rect, ppp: f32) -> (GpuScene, GpuScene, Picture) {
    let proj = projection(app, frame);
    let picture = Picture { vp: framed_in_paint(&proj.vp, frame, paint), size_px: [paint.width() * ppp, paint.height() * ppp] };
    let place = GridPlace::new(app, &proj).expect("the grid is on");
    (build_grid_scene(app, &place, None), build_grid_scene(app, &place, Some(&picture)), picture)
}

/// A piece's ends, colour and width.
type Piece = ([u32; 6], [u8; 4], u32);

fn pieces(scene: &GpuScene) -> Vec<Piece> {
    let word = |l: &[u8; 32], i: usize| u32::from_le_bytes([l[4 * i], l[4 * i + 1], l[4 * i + 2], l[4 * i + 3]]);
    let colour = |i| scene.palette.get(crate::gpu::PaletteIndex(i)).expect("a colour of the scene");
    scene.under.as_chunks::<32>().0.iter().map(|l| (std::array::from_fn(|i| word(l, i)), colour(word(l, 6)), word(l, 7))).collect()
}

/// Whether a piece can colour a pixel of the picture: whether any of it in front of the eye comes
/// within a line's reach (2.3 px, see [`GRID_LINE_REACH_PX`]) of it. The piece is cut to what lies
/// inside each edge in turn, so one that passes a corner is told from one that crosses it, which
/// the test the grid is drawn with does not do.
fn shows(picture: &Picture, ends: [u32; 6]) -> bool {
    let at = |i: usize| f64::from(f32::from_bits(ends[i]));
    let [a, b] = [Vec3::new(at(0), at(1), at(2)), Vec3::new(at(3), at(4), at(5))].map(|p| picture.vp.apply(p));
    let reach = picture.size_px.map(|px| 1.0 + 2.0 * 2.3 / f64::from(px));
    let inside: [fn([f64; 4], [f64; 2]) -> f64; 5] =
        [|p, _| p[3] - 1e-9, |p, r| p[3] * r[0] - p[0], |p, r| p[3] * r[0] + p[0], |p, r| p[3] * r[1] - p[1], |p, r| p[3] * r[1] + p[1]];
    let (mut from, mut to) = (0.0_f64, 1.0_f64);
    for edge in inside {
        let (da, db) = (edge(a, reach), edge(b, reach));
        if da < 0.0 && db < 0.0 {
            return false;
        }
        if da < 0.0 {
            from = from.max(da / (da - db));
        } else if db < 0.0 {
            to = to.min(da / (da - db));
        }
    }
    from <= to
}

/// Every piece the grid leaves out lies outside the picture ([`shows`]), and the others are drawn
/// as before, in the same order. In a window, in a narrow tile and a wide one, in a view framed
/// beside a panel with the picture running on behind it, at display scales of 1, 1.5 and 2.
#[test]
fn only_grid_pieces_outside_the_picture_are_left_out() {
    let sized = |w, h| Rect::from_min_size(Pos2::ZERO, vec2(w, h));
    let frames = [
        ("a window", sized(1600.0, 966.0), sized(1600.0, 966.0)),
        ("a narrow tile", sized(180.0, 900.0), sized(180.0, 900.0)),
        ("a wide tile", sized(1400.0, 300.0), sized(1400.0, 300.0)),
        ("beside a panel", Rect::from_min_max(pos2(400.0, 0.0), pos2(1600.0, 900.0)), sized(1600.0, 966.0)),
    ];
    for view in views() {
        for (place, frame, paint) in frames {
            for ppp in [1.0, 1.5, 2.0] {
                let mut app = looking(&view);
                app.viewport.set_pixels_per_point(ppp);
                let (whole, drawn, picture) = whole_and_drawn(&app, frame, paint, ppp);
                let case = format!("{} at {} mm, perspective {}, {place}, scale {ppp}", view.what, view.distance, view.perspective);
                let (whole, drawn) = (pieces(&whole), pieces(&drawn));
                assert!(!drawn.is_empty() && drawn.len() < whole.len(), "{case}: {} of {} pieces", drawn.len(), whole.len());
                let mut kept = drawn.iter().peekable();
                for piece in &whole {
                    if kept.peek() == Some(&piece) {
                        kept.next();
                        continue;
                    }
                    assert!(!shows(&picture, piece.0), "{case}: a piece that shows is missing: {piece:?}");
                }
                assert!(kept.next().is_none(), "{case}: a piece that the whole grid does not have, or another order");
            }
        }
    }
}

/// The grid costs no more than the lines that fit in the picture. A line is drawn in at most 25
/// pieces: one at full strength and 12 for each fading end. Lines `step` apart along one axis of the
/// plane fit in the picture where the picture's corners reach on that axis, so there are at most
/// `reach / step + 1` of them, and one more at each side for the width of a line.
#[test]
fn the_grid_draws_no_more_pieces_than_its_lines_in_the_picture_have() {
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(1600.0, 966.0));
    for (what, pitch) in [("isometric", 0.615_f64), ("from above", STEEP)] {
        for half_height in [15.0, 40.0, 60.0, 99.0] {
            let app = looking(&View { what, sketch: false, perspective: false, pitch, distance: half_height });
            let (whole, drawn, picture) = whole_and_drawn(&app, rect, rect, 1.0);
            let step = grid_lines_with(half_height, 0.0, 10.0 * half_height, 300, GridPlace::new(&app, &projection(&app, rect)).unwrap().ctx)
                .windows(2)
                .map(|l| l[1].offset - l[0].offset)
                .fold(f64::INFINITY, f64::min);
            // The picture's half width and half height, laid on the ground.
            let (wide, high) = (half_height * 1600.0 / 966.0, half_height / pitch.det_sin());
            let (sin, cos) = (app.cam.yaw.det_sin(), app.cam.yaw.det_cos());
            let reach = [cos.abs() * wide + sin.abs() * high, sin.abs() * wide + cos.abs() * high];
            let limit: f64 = reach.iter().map(|r| ((2.0 * r / step).floor() + 3.0) * 25.0).sum();
            let (whole, drawn) = (pieces(&whole).len(), pieces(&drawn).len());
            assert!(drawn as f64 <= limit, "{what} at {half_height} mm, {:?}: {drawn} pieces, at most {limit}", picture.size_px);
            println!("GRIDPIECES {what} half height {half_height}: {whole} whole, {drawn} drawn, limit {limit}");
            // From above the whole grid is past the limit, so drawing it again is noticed.
            assert!(pitch < STEEP || whole as f64 > limit, "{what} at {half_height} mm: {whole} pieces in the whole grid, limit {limit}");
        }
    }
}

/// A slow sketch scene is kept while the camera moves (#22709); the grid is not part of it, so
/// each frame still has every grid piece its own view shows, and the sketches are not built again
/// for that.
#[test]
fn a_kept_sketch_scene_has_the_grid_of_the_view_on_screen() {
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
    let mut app = looking(&View { what: "isometric", sketch: false, perspective: false, pitch: 0.615, distance: 40.0 });
    app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    app.run("sketch.rectangle.two_point", json!({"p0": [-10, -10], "p1": [10, 10]})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    let ctx = egui::Context::default();
    let frame = |app: &mut SolveApp, time: f64| {
        let proj = projection(app, rect);
        let input = egui::RawInput { time: Some(time), ..Default::default() };
        ctx.run_ui(input, |ui| {
            refresh_sketch_scene_with_key(app, &proj, scene_key(app), Some(ui.ctx()));
            refresh_grid_scene(app, &proj, &Picture { vp: proj.vp, size_px: [800.0, 600.0] });
        })
        .textures_delta
        .clear();
        app.viewport.sketch_scenes_built
    };
    let built = frame(&mut app, 0.0);
    assert!(app.viewport.grid_slot.lock().unwrap().take().is_some());
    for step in 1..=5 {
        // As if hundreds of sketches had taken this long.
        app.viewport.sketch_hold.build_ms = 100.0;
        app.cam.yaw += 0.4;
        assert_eq!(frame(&mut app, f64::from(step) * 0.016), built, "the slow scene is kept");
        assert!(sketch_scene_held(&app));
        let drawn = app.viewport.grid_slot.lock().unwrap().take().expect("the view's own grid");
        let (_, expected, _) = whole_and_drawn(&app, rect, rect, 1.0);
        assert!(!pieces(&expected).is_empty());
        assert_eq!(pieces(&drawn), pieces(&expected), "step {step}");
    }
    assert_eq!(frame(&mut app, 0.081), built);
    assert!(app.viewport.grid_slot.lock().unwrap().is_none(), "a view that holds still builds no grid");
}

/// The picture is the same to the pixel with the whole grid and with the pieces in it alone.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn the_picture_is_the_same_without_the_grid_pieces_outside_it() {
    // A multiple of 64: the picture is copied back in rows of whole 256 bytes.
    const SIZE: u32 = 704;
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(SIZE as f32, SIZE as f32));
    for view in views() {
        let app = looking(&view);
        let proj = projection(&app, rect);
        let e = proj.cam.eye().to_f32();
        let eye = [e[0], e[1], e[2], if proj.cam.fov > 0.0 { 1.0 } else { 0.0 }];
        let (whole, drawn, picture) = whole_and_drawn(&app, rect, rect, 1.0);
        assert!(drawn.under.len() < whole.under.len());
        let render = |scene: GpuScene, ssaa: f32| {
            crate::gpu::render_offscreen_ssaa(scene.merged(), picture.vp.to_f32(), proj.cam.back().to_f32(), eye, SIZE, ssaa)
        };
        // At the picture's own size, and drawn smaller as a large design is while the view moves.
        for ssaa in [1.0, 0.75] {
            let case = format!("{} at {} mm, perspective {}, drawn at {ssaa}", view.what, view.distance, view.perspective);
            let (Some(whole), Some(drawn)) = (render(whole.clone(), ssaa), render(drawn.clone(), ssaa)) else {
                eprintln!("skipping: no GPU adapter");
                return;
            };
            let background = whole.as_chunks::<4>().0[0];
            assert!(whole.as_chunks::<4>().0.iter().any(|p| *p != background), "{case}: the grid shows");
            let different = whole.as_chunks::<4>().0.iter().zip(drawn.as_chunks::<4>().0).filter(|(a, b)| a != b).count();
            assert_eq!(different, 0, "{case}: pixels that differ");
            println!("GRIDPIXELS {case}: 0 of {} differ", SIZE * SIZE);
        }
    }
}
