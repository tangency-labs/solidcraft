//! Headless pictures drawn with the viewport's pipelines: what they show (appearances, guides,
//! silhouettes, the section and its cap, surface analysis) and that bad requests are errors.
//! GPU output differs a little between drivers, so the checks count pixels of a kind rather than
//! compare bytes. Skipped, with the reason printed, on a machine without a GPU adapter
//! (`SOLIDCRAFT_REQUIRE_GPU=1` makes that a failure).
// Display only: drawing, colour and interaction maths that never reaches a design, so the
// platform's libm is fine here (the workspace bans it elsewhere, #13866).
#![allow(clippy::disallowed_methods)]
// Test helpers outside #[test] functions print what they skip or measure; clippy.toml
// `allow-print-in-tests` covers only #[test] functions and #[cfg(test)] code.
#![allow(clippy::print_stderr)]

use serde_json::json;
use solidcraft_engine::Session;
use solidcraft_engine::view::{self, Guides, colors};
use solidcraft_kernel_api::Vec3;
use solidcraft_viewport::{Camera, Rgb, Scene, SceneLine, StandardView};
use solidcraft_viewport_gpu::GpuError;
use solidcraft_viewport_gpu::capture::{self, Capturer};

fn capturer() -> Option<&'static Capturer> {
    match solidcraft_viewport_gpu::capture::shared(solidcraft_gpu::env::policy().unwrap_or_else(|e| panic!("{e}"))) {
        Ok(c) => {
            eprintln!("GPU: {} ({}x MSAA)", c.adapter_name(), c.samples());
            Some(c)
        }
        Err(e @ GpuError::NoAdapter(_)) if std::env::var_os("SOLIDCRAFT_REQUIRE_GPU").is_none() => {
            eprintln!("skipping: {e}");
            None
        }
        Err(e) => panic!("{e}"),
    }
}

/// RGBA pixels as `[r, g, b, a]`.
fn pixels(img: &[u8]) -> impl Iterator<Item = [u8; 4]> + '_ {
    img.as_chunks::<4>().0.iter().copied()
}

fn session(script: &[(&str, serde_json::Value)]) -> Session {
    let mut s = solidcraft_engine_app::session();
    for (c, p) in script {
        s.execute(c, p).unwrap();
    }
    s
}

/// #2888: compiling the viewport on GL used to reject AO's depth textureLoad, even
/// with AO disabled. Select GL explicitly so a working Vulkan adapter cannot hide it.
#[test]
fn opengl_viewport_pipelines_render_a_model() {
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
    desc.backends = wgpu::Backends::GL;
    // NVIDIA's EGL answers wgpu's request for GL 3.3 with exactly 3.3 yet lists
    // GL_ARB_compute_shader, so wgpu builds its indirect-call validation pipeline, naga cannot
    // emit compute GLSL below 4.30, and request_device fails as Device(Lost). The test draws
    // nothing indirect, so the validation is not needed here.
    desc.flags.remove(wgpu::InstanceFlags::VALIDATION_INDIRECT_CALL);
    let instance = solidcraft_viewport_gpu::select::start_instance(desc);
    let adapter = match pollster::block_on(instance.request_adapter(&Default::default())) {
        Ok(adapter) => adapter,
        Err(e) => {
            let required = std::env::var_os("SOLIDCRAFT_REQUIRE_GPU").is_some() && wgpu::Backends::from_env() == Some(wgpu::Backends::GL);
            assert!(!required, "OpenGL is required here: {e}");
            eprintln!("skipping the OpenGL regression: {e}");
            return;
        }
    };
    assert_eq!(adapter.get_info().backend, wgpu::Backend::Gl);
    eprintln!("OpenGL regression: {:?}", adapter.get_info());
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        required_features: solidcraft_viewport_gpu::depth_features(&adapter),
        required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
        ..Default::default()
    }))
    .unwrap();
    let c = Capturer::new(&adapter, device, queue).unwrap();
    let s = session(&[("solid.box", json!({"length": 40, "width": 30, "height": 20}))]);
    let cam = view::home_camera(&s).unwrap();
    let img = c
        .rgba(
            &view::scene_with_guides(
                &s,
                &cam,
                &[],
                Guides { grid: false, axes: false, viewport_height_px: 0, ladder: solidcraft_engine::view::GridLadder::DEFAULT },
            )
            .unwrap(),
            &cam,
            160,
            100,
        )
        .unwrap();
    let empty = c.rgba(&Default::default(), &cam, 160, 100).unwrap();
    let changed = pixels(&img).zip(pixels(&empty)).filter(|(a, b)| a != b).count();
    assert!(changed > 500, "the model covers only {changed} pixels");
}

/// Appearances show as the viewport shows them: a body's colour, a face's own look.
#[test]
fn pictures_show_appearances() {
    let Some(c) = capturer() else { return };
    let s = session(&[
        ("solid.box", json!({"length": 40, "width": 30, "height": 20})),
        ("solid.cylinder", json!({"diameter": 14, "height": 30, "base": [50, 15, 0], "operation": "new"})),
        ("appearance.assign", json!({"bodies": ["Body2"], "color": [220, 60, 40]})),
        ("appearance.assign", json!({"faces": [[20, 15, 20]], "body": "Body1", "color": [40, 170, 80]})),
    ]);
    let cam = view::home_camera(&s).unwrap();
    let img = c.rgba(&view::scene(&s, &cam).unwrap(), &cam, 200, 140).unwrap();
    assert_eq!(img.len(), 200 * 140 * 4);
    let green = pixels(&img).filter(|p| p[1] > 120 && p[0] < 90 && p[2] < 110).count();
    let red = pixels(&img).filter(|p| p[0] > 150 && p[1] < 90 && p[2] < 80).count();
    assert!(green > 100 && red > 100, "green top {green}, red cylinder {red} pixels");
    assert!(pixels(&img).all(|p| p[3] == 255), "the picture is opaque");
}

/// The renderer counts what it draws (the performance overlay, #2548): every mesh triangle and
/// edge segment of the scene, more with more geometry, nothing with nothing to draw.
#[test]
fn the_renderer_counts_what_it_draws() {
    let Some(c) = capturer() else { return };
    let drawn = |s: &Session| {
        let cam = view::home_camera(s).unwrap();
        let scene = view::scene_with_guides(
            s,
            &cam,
            &[],
            Guides { grid: false, axes: false, viewport_height_px: 0, ladder: solidcraft_engine::view::GridLadder::DEFAULT },
        )
        .unwrap();
        let triangles: usize = scene.meshes.iter().map(|m| m.mesh.triangles.len()).sum();
        let (_, stats) = c.rgba_with_stats(&scene, &cam, 160, 100).unwrap();
        (stats, triangles as u64)
    };
    let (empty, _) = drawn(&solidcraft_engine_app::session());
    assert_eq!((empty.triangles, empty.line_segments), (0, 0), "{empty:?}");
    let (one, one_mesh) = drawn(&session(&[("solid.box", json!({"length": 40, "width": 30, "height": 20}))]));
    assert!(one_mesh >= 12 && one.triangles >= one_mesh, "{one:?} for {one_mesh} mesh triangles");
    assert!(one.line_segments >= 12 && one.draw_calls > empty.draw_calls, "{one:?}");
    let (two, two_mesh) = drawn(&session(&[
        ("solid.box", json!({"length": 40, "width": 30, "height": 20})),
        ("solid.cylinder", json!({"diameter": 14, "height": 30, "base": [50, 15, 0], "operation": "new"})),
    ]));
    assert!(two_mesh > one_mesh && two.triangles >= two_mesh && two.triangles > one.triangles, "{two:?} for {two_mesh}");
    assert!(two.line_segments > one.line_segments, "{two:?}");
}

/// Each picture's counts are its own while other threads draw on the same capturer: an empty
/// design never reports another thread's box, and a box never reports an empty design's
/// nothing. The counts were once read in a second call after the picture, and another thread's
/// picture could land in between.
#[test]
fn pictures_drawn_at_once_each_count_their_own() {
    let Some(c) = capturer() else { return };
    let scene = |s: &Session| {
        let cam = view::home_camera(s).unwrap();
        (
            view::scene_with_guides(
                s,
                &cam,
                &[],
                Guides { grid: false, axes: false, viewport_height_px: 0, ladder: solidcraft_engine::view::GridLadder::DEFAULT },
            )
            .unwrap(),
            cam,
        )
    };
    let empty = scene(&solidcraft_engine_app::session());
    let solid = scene(&session(&[("solid.box", json!({"length": 40, "width": 30, "height": 20}))]));
    std::thread::scope(|t| {
        for k in 0..8 {
            let (name, (sc, cam), drawn) = if k % 2 == 0 { ("empty", &empty, false) } else { ("box", &solid, true) };
            t.spawn(move || {
                for i in 0..50 {
                    let (_, stats) = c.rgba_with_stats(sc, cam, 64, 48).unwrap();
                    assert_eq!(stats.triangles > 0, drawn, "{name}, picture {i}: {stats:?}");
                }
            });
        }
    });
}

/// A section draws each face four times (the count of crossings behind the cut, the cap's
/// colour, its depth, the faces elsewhere), however many planes it has: a second plane adds no
/// pass.
#[test]
fn one_section_plane_draws_no_hole() {
    let Some(c) = capturer() else { return };
    let mut s = session(&[("solid.box", json!({"length": 40, "width": 30, "height": 20}))]);
    let drawn = |s: &Session| {
        let cam = view::home_camera(s).unwrap();
        let scene = view::scene_with_guides(
            s,
            &cam,
            &s.section,
            Guides { grid: false, axes: false, viewport_height_px: 0, ladder: solidcraft_engine::view::GridLadder::DEFAULT },
        )
        .unwrap();
        let triangles: usize = scene.meshes.iter().map(|m| m.mesh.triangles.len()).sum();
        let (_, stats) = c.rgba_with_stats(&scene, &cam, 160, 100).unwrap();
        (stats.triangles, triangles as u64)
    };
    let (none, n) = drawn(&s);
    s.execute("inspect.section", &json!({"plane": {"origin": [0, 15, 0], "normal": [0, -1, 0]}})).unwrap();
    let (one, _) = drawn(&s);
    s.execute("inspect.section", &json!({"plane": {"origin": [20, 0, 0], "normal": [1, 0, 0]}, "add": true})).unwrap();
    let (two, _) = drawn(&s);
    assert_eq!((one - none, two - one), (3 * n, 0), "{none}, {one} and {two} triangles drawn for {n}");
}

/// The ground grid and the origin's axes each change the picture.
#[test]
fn guides_change_the_picture() {
    let Some(c) = capturer() else { return };
    let s = session(&[("solid.box", json!({"length": 40, "width": 30, "height": 20, "corner": [10, -15, -10]}))]);
    let cam = view::home_camera(&s).unwrap();
    let picture = |grid, axes| {
        c.rgba(
            &view::scene_with_guides(
                &s,
                &cam,
                &[],
                Guides { grid, axes, viewport_height_px: 0, ladder: solidcraft_engine::view::GridLadder::DEFAULT },
            )
            .unwrap(),
            &cam,
            160,
            100,
        )
        .unwrap()
    };
    let (all, no_grid, no_axes, bare) = (picture(true, true), picture(false, true), picture(true, false), picture(false, false));
    assert!(all != no_grid && all != no_axes && no_grid != bare && no_axes != bare);
}

/// Curved surfaces get a dark silhouette where they turn away (the viewport's outline).
#[test]
fn pictures_draw_silhouettes_on_curved_surfaces() {
    let Some(c) = capturer() else { return };
    let s = session(&[("solid.sphere", json!({"diameter": 20}))]);
    let cam = view::home_camera(&s).unwrap();
    let img = c
        .rgba(
            &view::scene_with_guides(
                &s,
                &cam,
                &[],
                Guides { grid: false, axes: false, viewport_height_px: 0, ladder: solidcraft_engine::view::GridLadder::DEFAULT },
            )
            .unwrap(),
            &cam,
            400,
            400,
        )
        .unwrap();
    let dark = pixels(&img).filter(|p| p[0] < 90 && p[1] < 90 && p[2] < 95).count();
    assert!(dark > 40, "silhouette pixels: {dark}");
}

/// A section shows: the cut part is gone, the cut face hides what lies inside the body behind
/// it and shows in the cap colour.
#[test]
fn pictures_show_the_section_and_its_cap() {
    let Some(c) = capturer() else { return };
    let mut s = session(&[("solid.box", json!({"length": 40, "width": 30, "height": 20}))]);
    let cam = view::home_camera(&s).unwrap();
    let whole = c.rgba(&view::scene(&s, &cam).unwrap(), &cam, 200, 140).unwrap();
    // Cut away the front half (y < 15), so the iso camera looks into the cut.
    s.execute("inspect.section", &json!({"plane": {"origin": [0, 15, 0], "normal": [0, -1, 0]}})).unwrap();
    let cut = c.rgba(&view::scene(&s, &cam).unwrap(), &cam, 200, 140).unwrap();
    let changed = pixels(&whole).zip(pixels(&cut)).filter(|(a, b)| a != b).count();
    assert!(changed > 500, "{changed} pixels changed");
    for fov in [0.0, 0.6] {
        let mut cam = view::home_camera(&s).unwrap();
        cam.fov = fov;
        let mut sc = view::scene(&s, &cam).unwrap();
        // The cap in the cap colour: a part's hatch colour is the one its name picks (#8529).
        sc.part_hatch = None;
        // A marker inside the body, behind the cut face.
        let red = Rgb(255, 0, 0);
        sc.lines.push(SceneLine {
            points: vec![Vec3::new(5.0, 25.0, 10.0), Vec3::new(35.0, 25.0, 10.0)],
            color: red,
            alpha: 1.0,
            width: 3.0,
            on_top: false,
            motion_slot: 0,
            sides: None,
        });
        let img = c.rgba(&sc, &cam, 300, 220).unwrap();
        let marker = pixels(&img).filter(|p| p[0] > 200 && p[1] < 60 && p[2] < 60).count();
        assert_eq!(marker, 0, "fov {fov}: the inside shows through the cut face");
        // The cap: warm (red over blue), unlike the grey-blue body and background.
        let cap = pixels(&img).filter(|p| i32::from(p[0]) - i32::from(p[2]) > 20).count();
        assert!(cap > 500, "fov {fov}: cap pixels {cap}");
    }
}

/// #20870: a see-through body's cut is material, capped and hatched as a solid body's is: the
/// cut face hides what lies inside the body behind it, shows in the cap colour as on the CPU
/// rasterizer, and is striped (light and dark hatch pixels both, at the CPU's angle), while the
/// top the section keeps stays see-through. It used to show no cap at all.
#[test]
fn a_see_through_body_shows_its_section_cap_and_hatch() {
    let Some(c) = capturer() else { return };
    let body = |opacity: f64| {
        let mut s = session(&[
            ("solid.box", json!({"length": 40, "width": 30, "height": 20})),
            ("appearance.assign", json!({"bodies": ["Body1"], "color": [176, 186, 198], "opacity": opacity})),
        ]);
        // Cut away the front half (y < 15), so the iso camera looks into the cut.
        s.execute("inspect.section", &json!({"plane": {"origin": [0, 15, 0], "normal": [0, -1, 0]}, "hatch": true})).unwrap();
        s
    };
    let lum = |p: [u8; 4]| p[..3].iter().map(|c| u32::from(*c)).sum::<u32>();
    let cap = |img: &[u8]| pixels(img).filter(|p| i32::from(p[0]) - i32::from(p[2]) > 20).count();
    for opacity in [0.66, 0.3] {
        let s = body(opacity);
        for fov in [0.0, 0.6] {
            let mut cam = view::home_camera(&s).unwrap();
            cam.fov = fov;
            let mut sc = view::scene(&s, &cam).unwrap();
            assert!(sc.meshes.iter().all(|m| m.glass()), "opacity {opacity}: the body is drawn see-through");
            // The cap in the cap colour: a part's hatch colour is the one its name picks (#8529).
            sc.part_hatch = None;
            // A marker inside the body just behind the cut face, where the view ray reaches it
            // through the cut alone (the see-through walls beside and above show what is
            // behind them, as they should).
            sc.lines.push(SceneLine {
                points: vec![Vec3::new(15.0, 17.0, 10.0), Vec3::new(25.0, 17.0, 10.0)],
                color: Rgb(255, 0, 0),
                alpha: 1.0,
                width: 3.0,
                on_top: false,
                motion_slot: 0,
                sides: None,
            });
            let img = c.rgba(&sc, &cam, 300, 220).unwrap();
            let marker = pixels(&img).filter(|p| p[0] > 200 && p[1] < 60 && p[2] < 60).count();
            assert_eq!(marker, 0, "opacity {opacity}, fov {fov}: the inside shows through the cut face");
            let cpu = solidcraft_viewport::render(&sc, &cam, 300, 220).rgba;
            let (gpu_cap, cpu_cap) = (cap(&img), cap(&cpu));
            assert!(gpu_cap > 500, "opacity {opacity}, fov {fov}: cap pixels {gpu_cap}");
            assert!(gpu_cap.abs_diff(cpu_cap) * 10 < cpu_cap, "opacity {opacity}, fov {fov}: GPU cap {gpu_cap} px, CPU {cpu_cap} px");
            // The middle of the cut face: every pixel about it is the cap's, about a fifth of
            // them in the hatch's dark stripes (2 of every 9 pixels across them).
            let (x, y, _) = cam.to_screen(Vec3::new(20.0, 15.0, 10.0), 300.0, 220.0, sc.radius).unwrap();
            let (x, y) = (x as usize, y as usize);
            let picture = &img;
            let window: Vec<[u8; 4]> = (y - 10..y + 10).flat_map(|y| (x - 10..x + 10).map(move |x| pixel_index(picture, 300, x, y))).collect();
            assert!(window.iter().all(|p| warm(*p)), "opacity {opacity}, fov {fov}: the middle of the cut is not all cap");
            let brightest = window.iter().map(|p| lum(*p)).max().unwrap_or(0);
            let dark = window.iter().filter(|p| lum(**p) * 10 < brightest * 8).count();
            assert!((40..=160).contains(&dark), "opacity {opacity}, fov {fov}: {dark} of 400 pixels in the hatch's dark stripes");
            let (gpu_angle, cpu_angle) = (hatch_angle(&img, 300, (x, y), 10), hatch_angle(&cpu, 300, (x, y), 10));
            assert!(angle_between(gpu_angle, cpu_angle) <= 3.0, "opacity {opacity}, fov {fov}: GPU hatch at {gpu_angle} degrees, CPU at {cpu_angle}");
            // The top the section keeps, behind the cut: blended, so unlike the solid body's.
            let solid = c.rgba(&view::scene(&body(1.0), &cam).unwrap(), &cam, 300, 220).unwrap();
            let top = Vec3::new(20.0, 25.0, 20.0);
            assert_ne!(
                pixel_at(&img, &cam, (300, 220), sc.radius, top),
                pixel_at(&solid, &cam, (300, 220), sc.radius, top),
                "opacity {opacity}, fov {fov}: the kept top is see-through"
            );
        }
    }
}

/// The pixel at (`x`, `y`) of a `w`-wide picture.
fn pixel_index(img: &[u8], w: usize, x: usize, y: usize) -> [u8; 4] {
    img.get((y * w + x) * 4..(y * w + x) * 4 + 4).and_then(|p| p.try_into().ok()).unwrap_or([0; 4])
}

/// The screen angle (degrees from +x, counterclockwise, 0..180) the stripes of the
/// `half`-pixel square about (`cx`, `cy`) of a `w`-wide picture run at: the direction along
/// which the pixels keep their shade, at every step up to half the square.
fn hatch_angle(rgba: &[u8], w: usize, (cx, cy): (usize, usize), half: usize) -> f64 {
    let lum = |x: usize, y: usize| rgba.get((y * w + x) * 4..(y * w + x) * 4 + 3).map_or(0, |p| p.iter().map(|c| u32::from(*c)).sum::<u32>());
    let window = || (cy - half..cy + half).flat_map(move |y| (cx - half..cx + half).map(move |x| (x, y)));
    let (lo, hi) = window().map(|(x, y)| lum(x, y)).fold((u32::MAX, 0), |(a, b), l| (a.min(l), b.max(l)));
    let dark = |x: usize, y: usize| lum(x, y) * 2 < lo + hi;
    let mismatches = |deg: f64| {
        let (c, s) = (deg.to_radians().cos(), -deg.to_radians().sin());
        (1..=half / 2)
            .map(|r| {
                let (dx, dy) = (c * r as f64, s * r as f64);
                window().filter(|&(x, y)| dark(x, y) != dark((x as f64 + dx).round() as usize, (y as f64 + dy).round() as usize)).count()
            })
            .sum::<usize>()
    };
    (0..180).map(f64::from).min_by_key(|d| mismatches(*d)).unwrap_or(f64::NAN)
}

/// How far apart lines at `a` and `b` degrees run (0..90).
fn angle_between(a: f64, b: f64) -> f64 {
    let d = (a - b).rem_euclid(180.0);
    d.min(180.0 - d)
}

/// Two planes each cut their own side of the box away (y < 15, x > 20), keeping a quarter: the
/// cut faces in the cap colour hide what lies inside it, and the picture is the CPU rasterizer's,
/// near enough. Each plane's cut is hatched its own way, the same on the GPU as on the CPU.
#[test]
fn pictures_cut_with_two_planes() {
    let Some(c) = capturer() else { return };
    let mut s = session(&[("solid.box", json!({"length": 40, "width": 30, "height": 20}))]);
    s.execute("inspect.section", &json!({"plane": {"origin": [0, 15, 0], "normal": [0, -1, 0]}})).unwrap();
    let cam = view::home_camera(&s).unwrap();
    let one = c.rgba(&view::scene(&s, &cam).unwrap(), &cam, 200, 140).unwrap();
    s.execute("inspect.section", &json!({"plane": {"origin": [20, 0, 0], "normal": [1, 0, 0]}, "add": true})).unwrap();
    let two = c.rgba(&view::scene(&s, &cam).unwrap(), &cam, 200, 140).unwrap();
    let changed = pixels(&one).zip(pixels(&two)).filter(|(a, b)| a != b).count();
    assert!(changed > 300, "the second plane changes the cut: {changed} pixels changed");
    let warm = |img: &[u8]| pixels(img).filter(|p| i32::from(p[0]) - i32::from(p[2]) > 20).count();
    for fov in [0.0, 0.6] {
        let mut cam = view::home_camera(&s).unwrap();
        cam.fov = fov;
        let mut sc = view::scene(&s, &cam).unwrap();
        // The cap in the cap colour: a part's hatch colour is the one its name picks (#8529).
        sc.part_hatch = None;
        // A marker inside the quarter kept, behind both cut faces.
        sc.lines.push(SceneLine {
            points: vec![Vec3::new(5.0, 25.0, 10.0), Vec3::new(15.0, 25.0, 10.0)],
            color: Rgb(255, 0, 0),
            alpha: 1.0,
            width: 3.0,
            on_top: false,
            motion_slot: 0,
            sides: None,
        });
        let img = c.rgba(&sc, &cam, 300, 220).unwrap();
        let marker = pixels(&img).filter(|p| p[0] > 200 && p[1] < 60 && p[2] < 60).count();
        assert_eq!(marker, 0, "fov {fov}: the inside shows through a cut face");
        let cpu = solidcraft_viewport::render(&sc, &cam, 300, 220).rgba;
        let (gpu_cap, cpu_cap) = (warm(&img), warm(&cpu));
        assert!(gpu_cap > 500, "fov {fov}: cap pixels {gpu_cap}");
        assert!(gpu_cap.abs_diff(cpu_cap) * 10 < cpu_cap, "fov {fov}: GPU cap {gpu_cap} px, CPU {cpu_cap} px");
        // The middle of each plane's cut face: the first plane's (y = 15), the second's (x = 20).
        let angles = [Vec3::new(10.0, 15.0, 10.0), Vec3::new(20.0, 22.5, 10.0)].map(|p| {
            let (x, y, _) = cam.to_screen(p, 300.0, 220.0, sc.radius).unwrap();
            let at = (x as usize, y as usize);
            (hatch_angle(&img, 300, at, 10), hatch_angle(&cpu, 300, at, 10))
        });
        for (k, (gpu, cpu)) in angles.iter().enumerate() {
            assert!(angle_between(*gpu, *cpu) <= 3.0, "fov {fov}, plane {k}: GPU hatch at {gpu} degrees, CPU at {cpu}");
        }
        let ((first, _), (second, _)) = (angles[0], angles[1]);
        assert!(angle_between(first, second) >= 30.0, "fov {fov}: both cuts hatched alike, at {first} and {second} degrees");
    }
}

/// Whether a picture's pixel is the cap's warm tint (red over blue), in its light and dark
/// stripes alike, unlike the grey-blue body and background.
fn warm(p: [u8; 4]) -> bool {
    f64::from(p[0]) > f64::from(p[2]) * 1.1
}

/// The pixel of a `w` × `h` picture by `cam` showing the world point `p`.
fn pixel_at(img: &[u8], cam: &Camera, (w, h): (usize, usize), radius: f64, p: Vec3) -> [u8; 4] {
    let Some((x, y, _)) = cam.to_screen(p, w as f64, h as f64, radius) else { return [0; 4] };
    let i = (y as usize * w + x as usize) * 4;
    img.get(i..i + 4).and_then(|p| p.try_into().ok()).unwrap_or([0; 4])
}

/// A cut face is whole where the material behind it reaches past another plane before its far
/// wall: the view ray comes in through the first plane (x = 0) and leaves through the second
/// (y = 0) inside the block, so no kept back face lies behind the cap. Every point of the first
/// plane's cut shows it, with two planes and with a third (z = 14) keeping an eighth, whose cut
/// meets the first's along their line, each hatched its own way, as the CPU rasterizer draws it.
#[test]
fn pictures_cap_a_cut_that_reaches_past_another_plane() {
    let Some(c) = capturer() else { return };
    let mut s = session(&[("solid.box", json!({"length": 40, "width": 40, "height": 20, "corner": [-20, -20, 0]}))]);
    s.execute("inspect.section", &json!({"plane": {"origin": [0, 0, 0], "normal": [1, 0, 0]}})).unwrap();
    s.execute("inspect.section", &json!({"plane": {"origin": [0, 0, 0], "normal": [0, -1, 0]}, "add": true})).unwrap();
    let size = (300, 240);
    for top in [20.0, 14.0] {
        if top < 20.0 {
            s.execute("inspect.section", &json!({"plane": {"origin": [0, 0, top], "normal": [0, 0, 1]}, "add": true})).unwrap();
        }
        for fov in [0.0, 0.5] {
            let mut cam = view::home_camera(&s).unwrap().looking_from(Vec3::new(1.0, 0.5, 0.7));
            cam.fov = fov;
            let mut sc = view::scene_with_guides(
                &s,
                &cam,
                &s.section,
                Guides { grid: false, axes: false, viewport_height_px: 0, ladder: solidcraft_engine::view::GridLadder::DEFAULT },
            )
            .unwrap();
            sc.part_hatch = None;
            let img = c.rgba(&sc, &cam, size.0 as u32, size.1 as u32).unwrap();
            let cpu = solidcraft_viewport::render(&sc, &cam, size.0, size.1).rgba;
            for y in (2..19).step_by(2) {
                for z in (2..top as i32 - 1).step_by(2) {
                    let p = Vec3::new(0.0, f64::from(y), f64::from(z));
                    let (gpu, on_cpu) = (pixel_at(&img, &cam, size, sc.radius, p), pixel_at(&cpu, &cam, size, sc.radius, p));
                    assert!(warm(gpu) && warm(on_cpu), "top {top}, fov {fov}: no cap at {p:?}: GPU {gpu:?}, CPU {on_cpu:?}");
                }
            }
            let count = |img: &[u8]| pixels(img).filter(|p| warm(*p)).count();
            let (gpu_cap, cpu_cap) = (count(&img), count(&cpu));
            assert!(gpu_cap.abs_diff(cpu_cap) * 10 < cpu_cap, "top {top}, fov {fov}: GPU cap {gpu_cap} px, CPU {cpu_cap} px");
            if top < 20.0 {
                // Either side of the line where the two cuts meet: the side cut's, the top cut's.
                let side = Vec3::new(0.0, 10.0, 11.0);
                let roof = Vec3::new(-6.0, 10.0, 14.0);
                for p in [side, roof] {
                    assert!(warm(pixel_at(&img, &cam, size, sc.radius, p)), "top {top}, fov {fov}: no cap at {p:?}");
                }
                let at = |p: Vec3| {
                    let (x, y, _) = cam.to_screen(p, size.0 as f64, size.1 as f64, sc.radius).unwrap();
                    (x as usize, y as usize)
                };
                let side_at = at(Vec3::new(0.0, 10.0, 6.0));
                let roof_at = at(Vec3::new(-10.0, 10.0, 14.0));
                let (side_gpu, side_cpu) = (hatch_angle(&img, size.0, side_at, 8), hatch_angle(&cpu, size.0, side_at, 8));
                let (roof_gpu, roof_cpu) = (hatch_angle(&img, size.0, roof_at, 8), hatch_angle(&cpu, size.0, roof_at, 8));
                assert!(
                    angle_between(side_gpu, side_cpu) <= 3.0 && angle_between(roof_gpu, roof_cpu) <= 3.0,
                    "fov {fov}: GPU {side_gpu} {roof_gpu}, CPU {side_cpu} {roof_cpu}"
                );
                assert!(angle_between(side_gpu, roof_gpu) >= 20.0, "fov {fov}: the two cuts hatched alike, {side_gpu} and {roof_gpu} degrees");
            }
        }
    }
}

/// A surface body the section hides shows no cap: an open sheet has no inside, so it takes no
/// part in the count of bodies behind the cut, nor paints a hidden block's far wall. With two
/// planes hiding a sheet and a block, the picture is the block's alone, on the GPU and the CPU.
#[test]
fn a_hidden_surface_body_shows_no_cap() {
    let Some(c) = capturer() else { return };
    let block = ("solid.box", json!({"length": 15, "width": 10, "height": 20, "corner": [-45, -35, 0], "operation": "new_body"}));
    let mut s = session(&[
        ("sketch.create", json!({"plane": "XY", "name": "L"})),
        ("sketch.line", json!({"points": [[-30, -5], [-12, -5]], "ids": ["w"]})),
        ("sketch.finish", json!({})),
        ("surface.extrude", json!({"sketch": "L", "curves": ["w"], "distance": "20 mm", "name": "Sheet", "body_name": "Sheet"})),
        block.clone(),
    ]);
    assert!(s.world_state().unwrap().body("Sheet").is_some_and(|b| b.is_surface()));
    let mut alone = session(&[block]);
    for s in [&mut s, &mut alone] {
        s.execute("inspect.section", &json!({"plane": {"origin": [0, 0, 0], "normal": [1, 0, 0]}})).unwrap();
        s.execute("inspect.section", &json!({"plane": {"origin": [0, 0, 0], "normal": [0, -1, 0]}, "add": true})).unwrap();
    }
    let size = (300, 240);
    for from in [Vec3::new(1.0, 0.5, 0.7), Vec3::new(1.0, 0.6, -0.5)] {
        for fov in [0.0, 0.5] {
            let mut cam = view::home_camera(&s).unwrap().looking_from(from);
            cam.fov = fov;
            let picture = |s: &Session| {
                let sc = view::scene_with_guides(
                    s,
                    &cam,
                    &s.section,
                    Guides { grid: false, axes: false, viewport_height_px: 0, ladder: solidcraft_engine::view::GridLadder::DEFAULT },
                )
                .unwrap();
                (c.rgba(&sc, &cam, size.0 as u32, size.1 as u32).unwrap(), solidcraft_viewport::render(&sc, &cam, size.0, size.1).rgba)
            };
            let ((gpu, cpu), (want_gpu, want_cpu)) = (picture(&s), picture(&alone));
            let differ = |a: &[u8], b: &[u8]| pixels(a).zip(pixels(b)).filter(|(a, b)| a != b).count();
            let count = |img: &[u8]| pixels(img).filter(|p| warm(*p)).count();
            assert_eq!((count(&gpu), count(&cpu)), (0, 0), "from {from:?}, fov {fov}: cap pixels on the GPU and the CPU");
            assert_eq!((differ(&gpu, &want_gpu), differ(&cpu, &want_cpu)), (0, 0), "from {from:?}, fov {fov}: the hidden sheet shows");
        }
    }
}

/// The parts of a section hides cast no occlusion: with ambient occlusion on, the top of a plate
/// cut short by a plane (and a block standing on its hidden end) is lit beside the cut as the
/// top of a plate made that short is. The cap's depth on the far walls behind the kept top face
/// used to stand in the occlusion's depth like a wall in mid-air, darkening the top along the cut.
#[test]
fn hidden_material_casts_no_occlusion() {
    let Some(c) = capturer() else { return };
    let mut cut = session(&[
        ("solid.box", json!({"length": 60, "width": 40, "height": 10})),
        ("solid.box", json!({"length": 8, "width": 20, "height": 20, "corner": [36, 10, 10], "operation": "new_body"})),
    ]);
    cut.execute("inspect.section", &json!({"plane": {"origin": [30, 0, 0], "normal": [1, 0, 0]}})).unwrap();
    let short = session(&[("solid.box", json!({"length": 30, "width": 40, "height": 10}))]);
    let size = (320, 240);
    for fov in [0.0, 0.5] {
        let mut cam = view::home_camera(&cut).unwrap().looking_from(Vec3::new(1.0, -0.4, 0.9));
        cam.fov = fov;
        let guides = Guides { grid: false, axes: false, viewport_height_px: 0, ladder: solidcraft_engine::view::GridLadder::DEFAULT };
        let a = view::scene_with_guides(&cut, &cam, &cut.section, guides).unwrap();
        let b = view::scene_with_guides(&short, &cam, &[], guides).unwrap();
        // The viewport's radius for the cut design.
        let radius = 0.04 * f64::hypot(60.0f64.hypot(40.0), 30.0) as f32;
        let (img_a, img_b) = (
            c.rgba_occluded(&a, &cam, size.0 as u32, size.1 as u32, radius).unwrap(),
            c.rgba_occluded(&b, &cam, size.0 as u32, size.1 as u32, radius).unwrap(),
        );
        let lum = |img: &[u8], p: Vec3| pixel_at(img, &cam, size, a.radius, p)[..3].iter().map(|c| f64::from(*c)).sum::<f64>() / 3.0;
        let (mut worst, mut n) = (0.0f64, 0);
        for x in [20.0, 23.0, 25.0, 27.0, 28.5] {
            for y in (4..37).step_by(4) {
                let p = Vec3::new(x, f64::from(y), 10.0);
                worst = worst.max(lum(&img_b, p) - lum(&img_a, p));
                n += 1;
            }
        }
        assert!(n > 0 && worst < 4.0, "fov {fov}: the top beside the cut is up to {worst:.1} levels darker than the short plate's");
    }
}

/// With the section's hatch off, the cut shows plain in its body's own colour, as the CPU
/// rasterizer draws it; hatched, it is tinted and striped.
#[test]
fn pictures_show_a_plain_cut_without_the_hatch() {
    let Some(c) = capturer() else { return };
    let mut s = session(&[
        ("solid.box", json!({"length": 40, "width": 30, "height": 20})),
        ("appearance.assign", json!({"bodies": ["Body1"], "color": [40, 160, 90]})),
    ]);
    let cam = view::home_camera(&s).unwrap();
    let mut picture = |hatch: bool| {
        s.execute("inspect.section", &json!({"plane": {"origin": [0, 15, 0], "normal": [0, -1, 0]}, "hatch": hatch})).unwrap();
        c.rgba(&view::scene(&s, &cam).unwrap(), &cam, 300, 220).unwrap()
    };
    let solid = |img: &[u8]| pixels(img).filter(|p| p[..3].iter().zip([40u8, 160, 90]).all(|(a, b)| a.abs_diff(b) <= 3)).count();
    let (hatched, plain) = (picture(true), picture(false));
    assert!(solid(&plain) > 500, "plain cut: {} pixels in the body's colour", solid(&plain));
    assert!(solid(&hatched) < 50, "the hatched cut is tinted: {}", solid(&hatched));
}

/// A body inside another's hollow, behind the cut, leaves no trace on the cap (#6328): the cap
/// used to be painted by every face behind it, last drawn last, so the inner body's colour and
/// outline showed through the cut like an X-ray. Hatched and plain, orthographic and
/// perspective, the picture is the same with the inner body as without it.
#[test]
fn a_body_behind_the_cut_does_not_colour_the_cap() {
    let Some(c) = capturer() else { return };
    let outer = [
        ("solid.box", json!({"length": 40, "width": 40, "height": 30, "body_name": "outer"})),
        ("solid.box", json!({"length": 20, "width": 20, "height": 16, "corner": [10, 10, 7], "operation": "cut"})),
        ("appearance.assign", json!({"bodies": ["outer"], "color": [40, 160, 90]})),
    ];
    let inner = [
        ("solid.box", json!({"length": 8, "width": 8, "height": 6, "corner": [16, 16, 12], "operation": "new_body", "body_name": "inner"})),
        ("appearance.assign", json!({"bodies": ["inner"], "color": [220, 30, 30]})),
    ];
    let mut alone = session(&outer);
    let mut with = session(&[outer[0].clone(), outer[1].clone(), outer[2].clone(), inner[0].clone(), inner[1].clone()]);
    for hatch in [true, false] {
        // Cut away y < 6: the hollow (and the inner body) lie 4 mm behind the cut face.
        for s in [&mut alone, &mut with] {
            s.execute("inspect.section", &json!({"plane": {"origin": [0, 6, 0], "normal": [0, -1, 0]}, "hatch": hatch})).unwrap();
        }
        for fov in [0.0, 0.6] {
            let mut cam = view::home_camera(&alone).unwrap();
            cam.fov = fov;
            let picture = |s: &Session| c.rgba(&view::scene(s, &cam).unwrap(), &cam, 300, 220).unwrap();
            let (a, b) = (picture(&alone), picture(&with));
            let differ = pixels(&a).zip(pixels(&b)).filter(|(p, q)| p.iter().zip(q).any(|(x, y)| x.abs_diff(*y) > 8)).count();
            assert_eq!(differ, 0, "hatch {hatch}, fov {fov}: the inner body shows through the cap in {differ} pixels");
        }
    }
}

/// #4258: a surface body inside a cut solid hides under the cap from every side, as the cap is
/// opaque. Its back face used to paint the cap in its own colour where it faced the eye, so the
/// sheet showed through from one side and not the other. Seen from either side of the sheet,
/// hatched and plain, orthographic and in perspective, on the GPU and the CPU, the picture is the
/// solid's alone but for the sheet's cut outline, the line where the section plane meets it.
#[test]
fn a_surface_inside_a_cut_solid_hides_under_the_cap() {
    let Some(c) = capturer() else { return };
    let solid = [
        ("solid.box", json!({"length": 40, "width": 40, "height": 30, "body_name": "Block"})),
        ("appearance.assign", json!({"bodies": ["Block"], "color": [40, 160, 90]})),
    ];
    let sheet = [
        ("sketch.create", json!({"plane": "XY", "name": "L"})),
        ("sketch.line", json!({"points": [[5, 20], [35, 20]], "ids": ["w"]})),
        ("sketch.finish", json!({})),
        ("surface.extrude", json!({"sketch": "L", "curves": ["w"], "distance": "20 mm", "name": "Sheet", "body_name": "Sheet"})),
        ("appearance.assign", json!({"bodies": ["Sheet"], "color": [220, 30, 30]})),
    ];
    let mut alone = session(&solid);
    let mut with = session(&solid.iter().chain(&sheet).cloned().collect::<Vec<_>>());
    assert!(with.world_state().unwrap().body("Sheet").is_some_and(|b| b.is_surface()));
    for hatch in [true, false] {
        // Cut away x > 20: the sheet runs from the cut face 15 mm into the kept half.
        for s in [&mut alone, &mut with] {
            s.execute("inspect.section", &json!({"plane": {"origin": [20, 0, 0], "normal": [1, 0, 0]}, "hatch": hatch})).unwrap();
        }
        // From the sheet's two sides, looking at the cut face.
        for from in [Vec3::new(1.0, 0.5, 0.6), Vec3::new(1.0, -0.5, 0.6)] {
            for fov in [0.0, 0.6] {
                let mut cam = view::home_camera(&alone).unwrap().looking_from(from);
                cam.fov = fov;
                let picture = |s: &Session| {
                    let sc = view::scene_with_guides(
                        s,
                        &cam,
                        &s.section,
                        Guides { grid: false, axes: false, viewport_height_px: 0, ladder: solidcraft_engine::view::GridLadder::DEFAULT },
                    )
                    .unwrap();
                    (c.rgba(&sc, &cam, 300, 220).unwrap(), solidcraft_viewport::render(&sc, &cam, 300, 220).rgba, sc.radius)
                };
                let ((gpu, cpu, radius), (want_gpu, want_cpu, _)) = (picture(&with), picture(&alone));
                // The sheet stands at y = 20 from z = 0 to 20, so the plane x = 20 cuts it in this
                // segment, drawn 1.6 px wide: its antialiased pixels lie within 3 px of it. The
                // sheet's kept 15 mm reach some 20 px or more to its side.
                let end = |z: f64| cam.to_screen(Vec3::new(20.0, 20.0, z), 300.0, 220.0, radius).unwrap();
                let ((ax, ay, _), (bx, by, _)) = (end(0.0), end(20.0));
                let on_outline = |i: usize| {
                    let (px, py) = ((i % 300) as f64 + 0.5, (i / 300) as f64 + 0.5);
                    let (dx, dy) = (bx - ax, by - ay);
                    let t = (((px - ax) * dx + (py - ay) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
                    (px - ax - t * dx).hypot(py - ay - t * dy) <= 3.0
                };
                let differ = |a: &[u8], b: &[u8]| {
                    pixels(a)
                        .zip(pixels(b))
                        .enumerate()
                        .filter(|(i, (p, q))| !on_outline(*i) && p.iter().zip(q).any(|(x, y)| x.abs_diff(*y) > 8))
                        .count()
                };
                assert_eq!(
                    (differ(&gpu, &want_gpu), differ(&cpu, &want_cpu)),
                    (0, 0),
                    "hatch {hatch}, from {from:?}, fov {fov}: pixels where the sheet shows through the cap on the GPU and the CPU"
                );
            }
        }
    }
}

/// #4214: a line that is not opaque is blended with what is under it, so the grid's fade reaches
/// the picture.
#[test]
fn pictures_blend_a_line_that_is_not_opaque() {
    let Some(c) = capturer() else { return };
    let cam = Camera { distance: 50.0, fov: 0.0, ..Default::default() };
    let darkest = |alpha: f32| {
        let mut sc = Scene { radius: 30.0, ..Default::default() };
        sc.lines.push(SceneLine {
            points: vec![Vec3::new(-8.0, 2.0, 0.0), Vec3::new(8.0, 2.0, 0.0)],
            color: Rgb(0, 0, 0),
            alpha,
            width: 1.4,
            on_top: false,
            motion_slot: 0,
            sides: None,
        });
        let img = c.rgba(&sc, &cam, 64, 64).unwrap();
        pixels(&img).map(|p| i32::from(p[0])).min().unwrap_or(255)
    };
    let solid = darkest(1.0);
    let half = darkest(0.5);
    assert!(solid < 40, "the opaque line is black: {solid}");
    assert!(half > 60 && half < 170, "the half-opaque line is between the background and the line: {half} against {solid}");
}

/// Surface analysis shades headless pictures as it shades the viewport: a box's flat faces in
/// the curvature map's flat colour, zebra stripes in black and white, the accessibility analysis
/// in reachable and blocked colours.
#[test]
fn pictures_show_the_surface_analysis() {
    let Some(c) = capturer() else { return };
    let mut s = session(&[
        ("solid.box", json!({"length": 60, "width": 40, "height": 20})),
        ("solid.hole", json!({"position": [30, 20, 20], "diameter": 10, "depth": 20})),
    ]);
    let cam = view::home_camera(&s).unwrap();
    let picture = |s: &Session| {
        c.rgba(
            &view::scene_with_guides(
                s,
                &cam,
                &[],
                Guides { grid: false, axes: false, viewport_height_px: 0, ladder: solidcraft_engine::view::GridLadder::DEFAULT },
            )
            .unwrap(),
            &cam,
            320,
            200,
        )
        .unwrap()
    };
    let plain = picture(&s);
    s.execute("inspect.curvature_map", &json!({})).unwrap();
    let curvature = picture(&s);
    let near = |p: [u8; 4], c: [u8; 3]| (0..3).all(|k| (i32::from(p[k]) - i32::from(c[k])).abs() < 60);
    let flat = solidcraft_color::AnalysisColors::DEFAULT.curvature[0].map(|v| (v * 255.0).round() as u8);
    let flats = |img: &[u8]| pixels(img).filter(|p| near(*p, flat)).count();
    // The flat colour is dark, so the plain picture's edge lines come near it in places.
    assert!(
        flats(&curvature) > 3000 && flats(&plain) * 10 < flats(&curvature),
        "flat faces in the flat colour: {} (plain {})",
        flats(&curvature),
        flats(&plain)
    );
    s.execute("inspect.zebra", &json!({})).unwrap();
    let zebra = picture(&s);
    let black = pixels(&zebra).filter(|p| p[0] < 40 && p[1] < 40 && p[2] < 40).count();
    let white = pixels(&zebra).filter(|p| p[0] > 225 && p[1] > 225 && p[2] > 225).count();
    assert!(black > 500 && white > 500, "zebra: {black} black, {white} white pixels");
    s.execute("inspect.accessibility", &json!({})).unwrap();
    let access = picture(&s);
    let [ok, blocked] = colors_of(solidcraft_color::AnalysisColors::DEFAULT.access);
    let (reachable, under) = (pixels(&access).filter(|p| near(*p, ok)).count(), pixels(&access).filter(|p| near(*p, blocked)).count());
    assert!(reachable > 1000 && under > 1000, "accessibility: {reachable} reachable, {under} blocked pixels");
}

/// A flat face of a box keeps its zebra colour while the view turns a little at a time (#2153):
/// a horizontal face reflected straight ahead, on the edge between a black and a white stripe,
/// and rounding flipped it from one step to the next.
#[test]
fn zebra_on_flat_faces_holds_still_while_the_view_turns() {
    let Some(c) = capturer() else { return };
    let mut s = session(&[("solid.box", json!({"length": 60, "width": 40, "height": 20}))]);
    s.execute("inspect.zebra", &json!({})).unwrap();
    let home = view::home_camera(&s).unwrap();
    let whites: Vec<usize> = (0..24)
        .map(|step| {
            let mut cam = home;
            cam.yaw += f64::from(step) * 0.11_f64.to_radians();
            let img = c
                .rgba(
                    &view::scene_with_guides(
                        &s,
                        &cam,
                        &[],
                        Guides { grid: false, axes: false, viewport_height_px: 0, ladder: solidcraft_engine::view::GridLadder::DEFAULT },
                    )
                    .unwrap(),
                    &cam,
                    320,
                    200,
                )
                .unwrap();
            pixels(&img).filter(|p| p[0] > 225 && p[1] > 225 && p[2] > 225).count()
        })
        .collect();
    let (least, most) = (whites.iter().min().copied().unwrap_or(0), whites.iter().max().copied().unwrap_or(0));
    assert!(most > 1000, "white stripes: {whites:?}");
    assert!((most - least) * 10 < most, "white pixels jump while the view turns by 0.11 degree steps: {whites:?}");
}

/// Zebra's isophotes on a real part: each flat face has one colour, a ⌀20 round takes over the
/// colour of the face it leaves tangentially, and a chamfer in its place shows a break. Asking for
/// the reflection by name gives the picture Zebra always gave.
#[test]
fn isophotes_run_from_a_flat_face_into_a_round_and_break_at_a_chamfer() {
    let Some(c) = capturer() else { return };
    const SIZE: (u32, u32) = (640, 400);
    let picture = |s: &Session, cam: &Camera| {
        let guides = Guides { grid: false, axes: false, viewport_height_px: 0, ladder: solidcraft_engine::view::GridLadder::DEFAULT };
        let scene = view::scene_with_guides(s, cam, &[], guides).unwrap();
        (c.rgba(&scene, cam, SIZE.0, SIZE.1).unwrap(), scene.radius)
    };
    let box_with =
        |command: &str, params: serde_json::Value| session(&[("solid.box", json!({"length": 60, "width": 40, "height": 20})), (command, params)]);
    // Value at a normal n: 2 (n . light), so 1.5 on top (black), 0.6 at the right (black), 1.18 at
    // the front (white) and 1.89 on a 45 degree chamfer between top and front (white).
    let light = json!({"direction": [0.3, -0.589_406, 0.75]});
    let isophotes = json!({"pattern": "isophote", "light": light, "stripes": 4});
    // The colour at a point: black or white, else the pixel itself fails the test.
    let shown = |s: &mut Session, points: &[Vec3]| -> Vec<bool> {
        s.execute("inspect.zebra", &isophotes).unwrap();
        let cam = view::home_camera(s).unwrap();
        let (img, radius) = picture(s, &cam);
        let at = |p: Vec3| {
            let (x, y, _) = cam.to_screen(p, f64::from(SIZE.0), f64::from(SIZE.1), radius).unwrap();
            let p = pixels(&img).nth((y as u32 * SIZE.0 + x as u32) as usize).unwrap();
            assert!(p[..3].iter().all(|&v| v > 225) || p[..3].iter().all(|&v| v < 40), "neither black nor white: {p:?}");
            p[0] > 225
        };
        points.iter().map(|&p| at(p)).collect()
    };
    let along = |y: f64, z: f64| (0..9).map(move |k| Vec3::new(10.0 + 5.0 * f64::from(k), y, z));

    let mut round = box_with("solid.fillet", json!({"edges": [[30, 0, 20]], "radius": 10}));
    let top: Vec<Vec3> = [12.0, 20.0, 28.0, 36.0].into_iter().flat_map(|y| along(y, 20.0)).collect();
    assert!(shown(&mut round, &top).iter().all(|white| !white), "the top is one black");
    let front: Vec<Vec3> = [2.0, 5.0, 8.0].into_iter().flat_map(|z| along(0.0, z)).collect();
    assert!(shown(&mut round, &front).iter().all(|white| *white), "the front is one white");
    let right: Vec<Vec3> = [15.0, 25.0, 35.0].into_iter().flat_map(|y| [3.0, 8.0].map(|z| Vec3::new(60.0, y, z))).collect();
    assert!(shown(&mut round, &right).iter().all(|white| !white), "the right side is one black");
    // 5 degrees into the round, 0.87 mm from where it leaves the top.
    let (sin, cos) = 5.0_f64.to_radians().sin_cos();
    let into_round: Vec<Vec3> = along(10.0 - 10.0 * sin, 10.0 + 10.0 * cos).collect();
    assert!(shown(&mut round, &into_round).iter().all(|white| !white), "the round goes on in the top's black");

    let mut chamfered = box_with("solid.chamfer", json!({"edges": [[30, 0, 20]], "distance": 10}));
    let beside: Vec<Vec3> = along(10.8, 20.0).collect();
    assert!(shown(&mut chamfered, &beside).iter().all(|white| !white), "the top is black up to the chamfer");
    let on_chamfer: Vec<Vec3> = along(9.2, 19.2).collect();
    assert!(shown(&mut chamfered, &on_chamfer).iter().all(|white| *white), "the chamfer starts white");

    round.execute("inspect.zebra", &json!({})).unwrap();
    let cam = view::home_camera(&round).unwrap();
    let default = picture(&round, &cam).0;
    round.execute("inspect.zebra", &json!({"pattern": "reflection"})).unwrap();
    assert!(picture(&round, &cam).0 == default, "the reflection by name is the default picture");
}

/// Zebra's light line on a real part, from the command to the picture: on a cylinder of radius 10
/// the line of a light along Z through (0, 50, 0) stands at x = 0, y = 10, the far side has none,
/// and a light placed by the command itself draws the same line however the view turns.
#[test]
fn a_light_line_stands_where_a_cylinder_faces_the_light() {
    let Some(c) = capturer() else { return };
    const SIZE: (u32, u32) = (480, 480);
    let mut s = session(&[("solid.cylinder", json!({"radius": 10, "height": 20}))]);
    // The colour of each point the view `cam` sees on the cylinder's side: white or grey.
    let shown = |s: &Session, cam: &Camera, points: &[Vec3]| -> Vec<bool> {
        let guides = Guides { grid: false, axes: false, viewport_height_px: 0, ladder: solidcraft_engine::view::GridLadder::DEFAULT };
        let scene = view::scene_with_guides(s, cam, &[], guides).unwrap();
        let img = c.rgba(&scene, cam, SIZE.0, SIZE.1).unwrap();
        let at = |p: Vec3| {
            let (x, y, _) = cam.to_screen(p, f64::from(SIZE.0), f64::from(SIZE.1), scene.radius).unwrap();
            let p = pixels(&img).nth((y as u32 * SIZE.0 + x as u32) as usize).unwrap();
            assert!(p[..3].iter().all(|&v| v > 225) || p[..3].iter().all(|&v| (50..200).contains(&v)), "neither the line nor the body: {p:?}");
            p[0] > 225
        };
        points.iter().map(|&p| at(p)).collect()
    };
    let side = |degrees: f64, z: f64| {
        let (sin, cos) = degrees.to_radians().sin_cos();
        Vec3::new(10.0 * sin, 10.0 * cos, z)
    };
    let row = |towards: f64| -> Vec<Vec3> { (-6..=6).flat_map(|k| [3.0, 11.0, 17.0].map(|z| side(towards + 8.0 * f64::from(k), z))).collect() };
    let home = view::home_camera(&s).unwrap();
    let from = |view: StandardView| {
        let mut cam = home;
        cam.set_view(view);
        cam
    };
    // The band ends where 50 sin(turn) is 10, 11.5 degrees off the light.
    let one_line: Vec<bool> = (-6i32..=6).flat_map(|k| [k.abs() <= 1; 3]).collect();
    s.execute("inspect.zebra", &json!({"pattern": "light_line", "light": {"direction": "Z", "at": [0, 50, 0], "width": 20}})).unwrap();
    assert_eq!(shown(&s, &from(StandardView::Back), &row(0.0)), one_line);
    assert!(shown(&s, &from(StandardView::Front), &row(180.0)).iter().all(|line| !line), "no line on the far side");

    // By default the light stands in front, 34.6 mm from the axis: a band 1.73 mm wide there ends
    // 1.4 degrees off the front, from every view.
    s.execute("inspect.zebra", &json!({"pattern": "light_line"})).unwrap();
    let front: Vec<bool> = (-6i32..=6).flat_map(|k| [k == 0; 3]).collect();
    for turn in [-0.4, 0.0, 0.4] {
        let front_view = from(StandardView::Front);
        let cam = Camera { yaw: front_view.yaw + turn, pitch: front_view.pitch + 0.2, ..front_view };
        assert_eq!(shown(&s, &cam, &row(180.0)), front, "turned by {turn}");
    }

    // A box 60 by 40 by 20 whose top runs into a round of radius 10 along the front, under the
    // same light: a band 3.74 mm wide up the middle of the round. The top is square to the light,
    // and where it turns into the round there is no stray line along the edge.
    let mut s =
        session(&[("solid.box", json!({"length": 60, "width": 40, "height": 20})), ("solid.fillet", json!({"edges": [[30, 0, 20]], "radius": 10}))]);
    s.execute("inspect.zebra", &json!({"pattern": "light_line"})).unwrap();
    let home = view::home_camera(&s).unwrap();
    let guides = Guides { grid: false, axes: false, viewport_height_px: 0, ladder: solidcraft_engine::view::GridLadder::DEFAULT };
    for turn in 0..6 {
        let cam = Camera { yaw: home.yaw + 0.06 * f64::from(turn), ..home };
        let scene = view::scene_with_guides(&s, &cam, &[], guides).unwrap();
        let img = c.rgba(&scene, &cam, SIZE.0, SIZE.1).unwrap();
        let drawn: Vec<[u8; 4]> = pixels(&img).collect();
        let white = |x: f64, up: f64| {
            // On the round `up` degrees from its foot, and past 90 on along the top.
            let (sin, cos) = up.min(90.0).to_radians().sin_cos();
            let p = Vec3::new(x, 10.0 - 10.0 * cos + (up - 90.0).max(0.0) / 10.0, 10.0 + 10.0 * sin);
            let (x, y, _) = cam.to_screen(p, f64::from(SIZE.0), f64::from(SIZE.1), scene.radius).unwrap();
            drawn[(y as u32 * SIZE.0 + x as u32) as usize][..3].iter().all(|&v| v > 225)
        };
        for x in (8..=228).map(|k| f64::from(k) * 0.25).filter(|x| ((x - 30.0).abs() - 1.87).abs() > 0.6) {
            for up in [10.0, 30.0, 50.0, 70.0] {
                assert_eq!(white(x, up), (x - 30.0).abs() < 1.87, "on the round at x {x}, {up} degrees up, view {turn}");
            }
            // The band ends with the round, where the edge is drawn over it.
            for up in (0..=30).map(|k| 86.0 + f64::from(k)).filter(|_| (x - 30.0).abs() > 1.87) {
                assert!(!white(x, up), "a stray line where the round meets the top at x {x}, {up}, view {turn}");
            }
        }
    }
}

fn colors_of(c: [[f32; 3]; 2]) -> [[u8; 3]; 2] {
    c.map(|rgb| rgb.map(|x| (x * 255.0).round() as u8))
}

/// An empty scene is the background gradient: the top colour at the top, the bottom one at the
/// bottom.
#[test]
fn an_empty_picture_is_the_background() {
    let Some(c) = capturer() else { return };
    let sc = solidcraft_viewport::Scene { background: Some((colors::BG_TOP, colors::BG_BOTTOM)), ..Default::default() };
    let img = c.rgba(&sc, &Camera::default(), 64, 64).unwrap();
    let at = |row: usize| pixels(&img).nth(row * 64 + 32).unwrap_or_default();
    let near = |p: [u8; 4], c: Rgb| [p[0], p[1], p[2]].iter().zip([c.0, c.1, c.2]).all(|(a, b)| a.abs_diff(b) <= 3);
    assert!(near(at(0), colors::BG_TOP) && near(at(63), colors::BG_BOTTOM), "{:?} {:?}", at(0), at(63));
}

/// Sizes outside 1 to the device's limit are errors, not crashes.
#[test]
fn bad_picture_sizes_are_errors() {
    let Some(c) = capturer() else { return };
    let sc = solidcraft_viewport::Scene::default();
    for (w, h) in [(0, 10), (10, 0), (capture::MAX_SIDE + 1, 10), (u32::MAX, u32::MAX)] {
        assert!(c.rgba(&sc, &Camera::default(), w, h).is_err(), "{w} x {h}");
    }
    // And the device still draws.
    let drawn = c.rgba(&sc, &Camera::default(), 8, 8);
    assert!(drawn.is_ok(), "{:?}", drawn.err());
}

/// Pictures read back while another thread uses their device: the app's window submits its
/// frames on the device its thumbnails and `ui.render` pictures are drawn on, and on the shared
/// capturer every picture checks its device while another one reads back. Any submit or poll can
/// take a picture's finished read-back and answer it on its own thread a moment after the
/// picture's wait is over; the picture used to give up then ("reading a picture back without
/// waiting for the browser", now and then in this binary's other tests).
#[test]
fn pictures_read_back_while_another_thread_uses_the_device() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let policy = solidcraft_gpu::env::policy().unwrap();
    let Some((adapter, _)) = solidcraft_viewport_gpu::select::pick(policy) else {
        assert!(std::env::var_os("SOLIDCRAFT_REQUIRE_GPU").is_none(), "no GPU adapter under the {} policy", policy.name());
        eprintln!("skipping: no GPU adapter under the {} policy", policy.name());
        return;
    };
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        required_features: solidcraft_viewport_gpu::depth_features(&adapter),
        required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
        ..Default::default()
    }))
    .unwrap();
    let c = Capturer::new(&adapter, device.clone(), queue).unwrap();
    let sc = solidcraft_viewport::Scene::default();
    const PICTURES: usize = 2000;
    let done = AtomicBool::new(false);
    let failed: Vec<String> = std::thread::scope(|t| {
        t.spawn(|| {
            while !done.load(Ordering::Relaxed) {
                let _ = device.poll(wgpu::PollType::Poll);
            }
        });
        let failed = (0..PICTURES).filter_map(|i| c.rgba(&sc, &Camera::default(), 8, 8).err().map(|e| format!("picture {i}: {e}"))).collect();
        done.store(true, Ordering::Relaxed);
        failed
    });
    assert!(failed.is_empty(), "{} of {PICTURES} pictures failed, the first: {:?}", failed.len(), failed.first());
}
