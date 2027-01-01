//! `snapshot` frames its picture like the MCP `screenshot`: from a camera, a view saved in the
//! design or one the script applies itself, and without the ground grid and the origin's axes
//! when asked (the grid lies on Z 0 and cuts through a part that straddles it). Pictures are drawn
//! on the GPU and compared with a tolerance; without a GPU adapter the tests that draw are skipped
//! with the reason printed (`SOLIDCRAFT_REQUIRE_GPU=1` makes that a failure).
// Test helpers outside #[test] functions print what they skip or measure; clippy.toml
// `allow-print-in-tests` covers only #[test] functions and #[cfg(test)] code.
#![allow(clippy::print_stderr)]

use std::path::{Path, PathBuf};
use std::process::Output;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::{Value, json};
use solidcraft_mcp::{Headless, Server};

static NEXT: AtomicUsize = AtomicUsize::new(0);

/// Whether pictures can be drawn here; installs the renderer the CLI installs, so the MCP
/// `screenshot` in this process draws as `solidcraft-cli mcp` does.
fn gpu() -> bool {
    match solidcraft_viewport_gpu::capture::shared(solidcraft_gpu::env::policy().unwrap_or_else(|e| panic!("{e}"))) {
        Ok(c) => {
            solidcraft_engine::capture::install(std::sync::Arc::new(move |scene, cam, w, h| {
                c.rgba(scene, cam, w, h).map(|rgba| solidcraft_engine::capture::Picture { rgba, renderer: c.renderer() }).map_err(|e| e.to_string())
            }));
            true
        }
        Err(e @ solidcraft_viewport_gpu::GpuError::NoAdapter(_)) if std::env::var_os("SOLIDCRAFT_REQUIRE_GPU").is_none() => {
            eprintln!("skipping: {e}");
            false
        }
        Err(e) => panic!("{e}"),
    }
}

/// A PNG's size and RGBA pixels.
fn decode(png: &[u8]) -> (u32, u32, Vec<u8>) {
    let img = image::load_from_memory_with_format(png, image::ImageFormat::Png).unwrap().to_rgba8();
    (img.width(), img.height(), img.into_raw())
}

/// Pixels of two same-sized pictures that differ by more than a little in some channel.
fn differing(a: &[u8], b: &[u8]) -> usize {
    let ((wa, ha, a), (wb, hb, b)) = (decode(a), decode(b));
    assert_eq!((wa, ha), (wb, hb), "pictures of different sizes");
    a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0).filter(|(p, q)| p.iter().zip(q.iter()).any(|(x, y)| x.abs_diff(*y) > 16)).count()
}

/// The same picture: GPU output may differ by a few levels or a stray edge pixel between drivers.
#[track_caller]
fn assert_same(a: &[u8], b: &[u8], what: &str) {
    let (n, total) = (differing(a, b), (SIZE.0 * SIZE.1) as usize);
    assert!(n * 500 <= total, "{what}: {n} of {total} pixels differ");
}

/// Different pictures: more than stray pixels differ.
#[track_caller]
fn assert_differs(a: &[u8], b: &[u8], what: &str) {
    let n = differing(a, b);
    assert!(n >= 20, "{what}: only {n} pixels differ");
}

const SIZE: (u32, u32) = (160, 100);

fn camera() -> Value {
    json!({"target": [20, 0, 0], "yaw": 0.6, "pitch": 0.25, "distance": 100})
}

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("solidcraft-snapshot-camera-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    /// A box that straddles Z 0 and keeps clear of the origin (its axes show beside it), with a view
    /// saved in the design, plus `more` steps.
    fn script(&self, name: &str, more: &[Value]) -> PathBuf {
        let mut steps = vec![
            json!({"command": "solid.box", "params": {"length": 60, "width": 40, "height": 30, "corner": [10, -20, -15]}}),
            json!({"command": "view.save", "params": {"name": "Detail", "camera": camera()}}),
        ];
        steps.extend(more.iter().cloned());
        let path = self.0.join(name);
        std::fs::write(&path, json!({"commands": steps}).to_string()).unwrap();
        path
    }

    fn run(&self, script: &Path, out: &str, extra: &[&str]) -> Output {
        let (w, h) = (SIZE.0.to_string(), SIZE.1.to_string());
        crate::cli_support::command()
            .arg("snapshot")
            .arg(script)
            .arg("--out")
            .arg(self.0.join(out))
            .args(["--width", &w, "--height", &h])
            .args(extra)
            .output()
            .unwrap()
    }

    /// The PNG `snapshot` writes.
    fn snapshot(&self, script: &Path, out: &str, extra: &[&str]) -> Vec<u8> {
        let output = self.run(script, out, extra);
        assert!(output.status.success(), "{extra:?}: {}", String::from_utf8_lossy(&output.stderr));
        let png = std::fs::read(self.0.join(out)).unwrap();
        assert!(png.starts_with(b"\x89PNG"), "{extra:?}");
        png
    }

    /// The PNG the MCP `screenshot` tool writes for the same design.
    fn mcp(&self, script: &Path, out: &str, arguments: Value) -> Vec<u8> {
        let mut session = crate::cli_support::session();
        session.run_script(&serde_json::from_slice(&std::fs::read(script).unwrap()).unwrap()).unwrap();
        let mut server = Server::new(Box::new(Headless::new(session)));
        let mut arguments = arguments;
        arguments["path"] = json!(self.0.join(out).to_string_lossy());
        arguments["width"] = json!(SIZE.0);
        arguments["height"] = json!(SIZE.1);
        let call = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "screenshot", "arguments": arguments}});
        let reply: Value = serde_json::from_str(&server.handle_line(&call.to_string()).unwrap()).unwrap();
        assert!(reply.get("error").is_none() && reply["result"]["isError"] != json!(true), "{reply}");
        std::fs::read(self.0.join(out)).unwrap()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The picture of `--camera` is the picture of the MCP `screenshot` with the same camera, and
/// not the home view the option used to be ignored for.
#[test]
fn a_camera_frames_the_picture_as_the_mcp_screenshot_does() {
    if !gpu() {
        return;
    }
    let dir = Scratch::new();
    let script = dir.script("part.json", &[]);
    let json = camera().to_string();
    let mut near = camera();
    near["fov"] = json!(0.6);
    let near_json = near.to_string();
    let shots = crate::cli_support::run_parallel(5, |idx| match idx {
        0 => dir.snapshot(&script, "home.png", &[]),
        1 => dir.snapshot(&script, "camera.png", &["--camera", &json]),
        2 => dir.mcp(&script, "mcp-camera.png", json!({"camera": camera()})),
        3 => dir.snapshot(&script, "perspective.png", &["--camera", &near_json]),
        _ => dir.mcp(&script, "mcp-perspective.png", json!({"camera": near.clone()})),
    });
    assert_differs(&shots[1], &shots[0], "--camera was ignored");
    assert_same(&shots[1], &shots[2], "the MCP screenshot");
    // A perspective camera too, and a different eye gives a different picture.
    assert_differs(&shots[3], &shots[1], "perspective");
    assert_same(&shots[3], &shots[4], "the MCP perspective screenshot");
}

/// `--view` also takes a view saved in the design, which is the camera it was saved with; a
/// standard view still looks as it did.
#[test]
fn a_saved_view_is_its_camera_and_a_standard_view_is_unchanged() {
    if !gpu() {
        return;
    }
    let dir = Scratch::new();
    let script = dir.script("part.json", &[]);
    let json = camera().to_string();
    let shots = crate::cli_support::run_parallel(8, |idx| match idx {
        0 => dir.snapshot(&script, "camera.png", &["--camera", &json]),
        1 => dir.snapshot(&script, "saved.png", &["--view", "Detail"]),
        2 => dir.mcp(&script, "mcp-saved.png", json!({"view": "Detail"})),
        3 => dir.snapshot(&script, "top.png", &["--view", "top"]),
        4 => {
            let mut s = crate::cli_support::session();
            s.run_script(&serde_json::from_slice(&std::fs::read(&script).unwrap()).unwrap()).unwrap();
            let mut cam = solidcraft_engine::view::home_camera(&s).unwrap();
            cam.set_view(solidcraft_viewport::StandardView::Top);
            // `snapshot` fades minor grid lines by the picture height. The reference uses that height,
            // so the comparison is the camera, not the fade.
            let scene = solidcraft_engine::view::scene_with_guides(
                &s,
                &cam,
                &s.section_cuts(),
                solidcraft_engine::view::Guides { viewport_height_px: SIZE.1, ..Default::default() },
            )
            .unwrap();
            solidcraft_engine::capture::png(&scene, &cam, SIZE.0, SIZE.1).unwrap().bytes
        }
        5 => dir.mcp(&script, "mcp-top.png", json!({"view": "top"})),
        6 => dir.snapshot(&script, "iso.png", &["--view", "iso"]),
        _ => dir.snapshot(&script, "home.png", &[]),
    });
    let (by_camera, saved, mcp_saved, top, ref_top, mcp_top, iso, home) =
        (&shots[0], &shots[1], &shots[2], &shots[3], &shots[4], &shots[5], &shots[6], &shots[7]);
    assert_same(saved, by_camera, "the saved view");
    assert_same(saved, mcp_saved, "the MCP saved view");
    // A standard view frames the model from its direction, as before: the home camera turned.
    assert_same(top, ref_top, "the home camera turned to the top");
    assert_same(top, mcp_top, "the MCP top view");
    assert_differs(top, saved, "top and the saved view");
    assert_same(iso, home, "iso is home");
    assert_differs(iso, top, "iso and top");
}

/// A script that applies a view itself (as an MCP `execute` of `view.apply` does) sets the camera
/// of its snapshot; `--view` and `--camera` still decide when given.
#[test]
fn a_script_can_carry_its_camera() {
    if !gpu() {
        return;
    }
    let dir = Scratch::new();
    let script = dir.script("carried.json", &[json!({"command": "view.apply", "params": {"camera": camera()}})]);
    let plain = dir.script("plain.json", &[]);
    let cam_json = camera().to_string();
    let shots = crate::cli_support::run_parallel(5, |idx| match idx {
        0 => dir.snapshot(&script, "carried.png", &[]),
        1 => dir.snapshot(&plain, "by-camera.png", &["--camera", &cam_json]),
        2 => dir.snapshot(&plain, "home.png", &[]),
        3 => dir.snapshot(&script, "top.png", &["--view", "top"]),
        _ => dir.snapshot(&plain, "plain-top.png", &["--view", "top"]),
    });
    assert_same(&shots[0], &shots[1], "the carried camera");
    assert_differs(&shots[0], &shots[2], "the carried camera and home");
    assert_same(&shots[3], &shots[4], "--view decides");
}

/// The grid and the axes each go when asked, and a render without both from any side shows the
/// model alone: an empty design is then the same blank picture from every camera.
#[test]
fn the_grid_and_the_axes_can_be_left_out() {
    if !gpu() {
        return;
    }
    let dir = Scratch::new();
    let script = dir.script("part.json", &[]);
    let empty = dir.0.join("empty.json");
    std::fs::write(&empty, json!({"commands": []}).to_string()).unwrap();
    let json = camera().to_string();
    let views: [&[&str]; 2] = [&["--view", "front"], &["--camera", &json]];
    let shots = crate::cli_support::run_parallel(17, |idx| {
        if idx < 14 {
            let v = idx / 7;
            let k = idx % 7;
            let view = views[v];
            let mcp_base = || match view[0] {
                "--view" => json!({"view": "front"}),
                _ => json!({"camera": camera()}),
            };
            match k {
                0 => dir.snapshot(&script, &format!("v{v}-all.png"), view),
                1 => dir.snapshot(&script, &format!("v{v}-no-grid.png"), &[view, &["--no-grid"]].concat()),
                2 => dir.snapshot(&script, &format!("v{v}-no-axes.png"), &[view, &["--no-axes"]].concat()),
                3 => dir.snapshot(&script, &format!("v{v}-bare.png"), &[view, &["--no-grid", "--no-axes"]].concat()),
                4 => {
                    let mut a = mcp_base();
                    a["grid"] = json!(false);
                    dir.mcp(&script, &format!("v{v}-mcp-no-grid.png"), a)
                }
                5 => {
                    let mut a = mcp_base();
                    a["axes"] = json!(false);
                    dir.mcp(&script, &format!("v{v}-mcp-no-axes.png"), a)
                }
                _ => {
                    let mut a = mcp_base();
                    a["grid"] = json!(false);
                    a["axes"] = json!(false);
                    dir.mcp(&script, &format!("v{v}-mcp-bare.png"), a)
                }
            }
        } else {
            match idx {
                14 => dir.snapshot(&empty, "blank-top.png", &["--view", "top", "--no-grid", "--no-axes"]),
                15 => dir.snapshot(&empty, "blank-front.png", &["--view", "front", "--no-grid", "--no-axes"]),
                _ => dir.snapshot(&empty, "top.png", &["--view", "top"]),
            }
        }
    });
    for (v, view) in views.iter().enumerate() {
        let base = v * 7;
        let different = [&shots[base], &shots[base + 1], &shots[base + 2], &shots[base + 3]];
        for (i, a) in different.iter().enumerate() {
            for b in &different[i + 1..] {
                assert_differs(a, b, &format!("{view:?}: two of the pictures"));
            }
        }
        // The same as the MCP's `grid` and `axes`.
        assert_same(&shots[base + 1], &shots[base + 4], "the MCP's grid: false");
        assert_same(&shots[base + 2], &shots[base + 5], "the MCP's axes: false");
        assert_same(&shots[base + 3], &shots[base + 6], "the MCP's bare picture");
    }
    assert_same(&shots[14], &shots[15], "blank from every side");
    assert_differs(&shots[14], &shots[16], "blank and the grid");
}

/// A snapshot of a box shows its silhouette where the camera puts it: the pixels that differ
/// from an empty design's picture (same camera, no grid or axes) span the box's corners projected
/// to pixels, within the edge and silhouette lines' width.
#[test]
fn a_snapshot_shows_the_part_where_the_camera_puts_it() {
    if !gpu() {
        return;
    }
    let dir = Scratch::new();
    let part = dir.0.join("box.json");
    let empty = dir.0.join("empty.json");
    let corner = [10.0, -20.0, -15.0];
    let size = [60.0, 40.0, 30.0];
    std::fs::write(
        &part,
        json!({"commands": [{"command": "solid.box", "params": {"length": size[0], "width": size[1], "height": size[2], "corner": corner}}]})
            .to_string(),
    )
    .unwrap();
    std::fs::write(&empty, json!({"commands": []}).to_string()).unwrap();
    let cams = [
        camera(),
        json!({"target": [40, 0, 0], "yaw": 0.0, "pitch": 0.0, "distance": 160}),
        json!({"target": [40, 0, 0], "yaw": -0.4, "pitch": 0.5, "distance": 150, "fov": 0.6}),
    ];
    let cam_jsons: Vec<String> = cams.iter().map(ToString::to_string).collect();
    let shots = crate::cli_support::run_parallel(cams.len() * 2, |idx| {
        let c = idx / 2;
        let is_empty = idx % 2 == 1;
        let args = ["--camera", &cam_jsons[c], "--no-grid", "--no-axes"];
        if is_empty { dir.snapshot(&empty, &format!("empty-{c}.png"), &args) } else { dir.snapshot(&part, &format!("part-{c}.png"), &args) }
    });
    for (c_idx, cam) in cams.into_iter().enumerate() {
        let (_, _, with) = decode(&shots[c_idx * 2]);
        let (_, _, without) = decode(&shots[c_idx * 2 + 1]);
        // The part's pixels: where the picture differs from the empty one.
        let (mut lo, mut hi) = ([u32::MAX; 2], [0u32; 2]);
        for (i, (p, q)) in with.as_chunks::<4>().0.iter().zip(without.as_chunks::<4>().0).enumerate() {
            if p.iter().zip(q.iter()).any(|(x, y)| x.abs_diff(*y) > 24) {
                let (x, y) = (i as u32 % SIZE.0, i as u32 / SIZE.0);
                lo = [lo[0].min(x), lo[1].min(y)];
                hi = [hi[0].max(x), hi[1].max(y)];
            }
        }
        assert!(lo[0] <= hi[0], "{cam}: the part is not in the picture");
        // Where the camera puts the corners.
        let mut s = crate::cli_support::session();
        s.execute("view.apply", &json!({"camera": cam})).unwrap();
        let c = s.camera.unwrap();
        let vp = c.view_proj(f64::from(SIZE.0) / f64::from(SIZE.1), 1000.0);
        let (mut elo, mut ehi) = ([f64::MAX; 2], [f64::MIN; 2]);
        for k in 0..8 {
            let p = cad_values::Vec3::new(
                corner[0] + size[0] * f64::from(k & 1),
                corner[1] + size[1] * f64::from((k >> 1) & 1),
                corner[2] + size[2] * f64::from((k >> 2) & 1),
            );
            let q = vp.apply(p);
            let (x, y) = ((q[0] / q[3] + 1.0) * 0.5 * f64::from(SIZE.0), (1.0 - q[1] / q[3]) * 0.5 * f64::from(SIZE.1));
            elo = [elo[0].min(x), elo[1].min(y)];
            ehi = [ehi[0].max(x), ehi[1].max(y)];
        }
        let near = |got: u32, want: f64| (f64::from(got) - want).abs() <= 2.5;
        assert!(
            near(lo[0], elo[0]) && near(lo[1], elo[1]) && near(hi[0] + 1, ehi[0]) && near(hi[1] + 1, ehi[1]),
            "{cam}: the part spans pixels {lo:?}..={hi:?}, its corners project to {elo:?}..{ehi:?}"
        );
    }
}

/// `snapshot` under a `SOLIDCRAFT_GPU` policy: its reply and stderr.
fn snapshot_under(dir: &Scratch, script: &Path, out: &str, policy: &str) -> Output {
    crate::cli_support::command()
        .env("SOLIDCRAFT_GPU", policy)
        .arg("snapshot")
        .arg(script)
        .arg("--out")
        .arg(dir.0.join(out))
        .args(["--width", &SIZE.0.to_string(), "--height", &SIZE.1.to_string(), "--view", "top"])
        .output()
        .unwrap()
}

#[test]
fn cpu_snapshot_allows_empty_and_hidden_scenes() {
    let dir = Scratch::new();
    let script = dir.0.join("scene.json");
    let take = |commands: Value| {
        std::fs::write(&script, json!({"commands":commands}).to_string()).unwrap();
        let output = snapshot_under(&dir, &script, "scene.png", "cpu");
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        std::fs::read(dir.0.join("scene.png")).unwrap()
    };
    let empty = take(json!([]));
    let part = json!({"command":"solid.box","params":{"body_name":"Plate","length":10,"width":10,"height":10}});
    let visible = take(json!([part]));
    let hidden = take(json!([part, {"command":"browser.visibility","params":{"items":["Plate"],"visible":false}}]));
    assert_ne!(visible, empty);
    assert_eq!(hidden, empty);
}

/// The last tier: `SOLIDCRAFT_GPU=cpu` draws with the CPU rasterizer whatever adapters there are,
/// says so (`renderer: cpu` and a warning that overlays are not drawn), and the picture is the
/// rasterizer's own.
#[test]
fn a_forced_cpu_snapshot_is_the_cpu_rasterizers_and_says_so() {
    let dir = Scratch::new();
    let script = dir.script("part.json", &[]);
    let output = snapshot_under(&dir, &script, "cpu.png", "cpu");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(reply["renderer"], "cpu", "{reply}");
    assert!(reply["warning"].as_str().is_some_and(|w| w.contains("not drawn")), "{reply}");
    assert!(stderr.contains("CPU rasterizer"), "{stderr}");
    let mut s = crate::cli_support::session();
    s.run_script(&serde_json::from_slice(&std::fs::read(&script).unwrap()).unwrap()).unwrap();
    let mut cam = solidcraft_engine::view::home_camera(&s).unwrap();
    cam.set_view(solidcraft_viewport::StandardView::Top);
    // The same picture height `snapshot` passes, so the CPU rasterizer fades the grid the same way.
    let scene = solidcraft_engine::view::scene_with_guides(
        &s,
        &cam,
        &s.section_cuts(),
        solidcraft_engine::view::Guides { viewport_height_px: SIZE.1, ..Default::default() },
    )
    .unwrap();
    let cpu = solidcraft_viewport::render_png(&scene, &cam, SIZE.0 as usize, SIZE.1 as usize).unwrap();
    assert_eq!(std::fs::read(dir.0.join("cpu.png")).unwrap(), cpu);
}

#[test]
fn body_labels_point_into_the_picture_and_report_the_bodies_out_of_view() {
    let dir = Scratch::new();
    let script = dir.0.join("labels.json");
    std::fs::write(
        &script,
        json!({"commands": [
            {"command": "solid.box", "params": {"body_name": "Cover", "length": 40, "width": 10, "height": 30, "center": [0, 0, 0]}},
            {"command": "solid.box", "params": {"body_name": "Behind cover", "length": 10, "width": 6, "height": 10, "center": [0, 15, 0]}},
            {"command": "solid.box", "params": {"body_name": "Far away", "length": 10, "width": 6, "height": 10, "center": [200, 0, 0]}},
            {"command": "solid.box", "params": {"body_name": "Pin", "length": 1, "width": 1, "height": 1, "center": [30, 0, 0]}}
        ]})
        .to_string(),
    )
    .unwrap();
    let run = |name: &str, flags: &[&str]| {
        let output = crate::cli_support::command()
            .env("SOLIDCRAFT_GPU", "cpu")
            .arg("snapshot")
            .arg(&script)
            .arg("--out")
            .arg(dir.0.join(name))
            .args(["--width", "160", "--height", "100", "--no-grid", "--no-axes", "--transparent"])
            .args(["--camera", r#"{"target":[0,0,0],"yaw":0,"pitch":0,"distance":100}"#])
            .args(flags)
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
        let png = std::fs::read(dir.0.join(name)).unwrap();
        (reply, png)
    };
    let (plain, plain_png) = run("plain.png", &[]);
    let (labelled, labelled_png) = run("labelled.png", &["--labels", "bodies"]);
    assert!(plain.get("labels").is_none());
    assert_eq!(labelled["labels"], "bodies");
    assert_eq!(labelled["unlabelled"], json!([{"body": "Pin"}]));
    assert_eq!(labelled["hidden"], json!([{"body": "Behind cover"}, {"body": "Far away"}]));
    assert_eq!(labelled["labelled"].as_array().unwrap().len(), 1);
    let cover = &labelled["labelled"][0];
    assert_eq!(cover["body"], "Cover");
    assert_eq!(cover["label"], "Cover");
    let (x, y) = (cover["pixel"][0].as_u64().unwrap() as usize, cover["pixel"][1].as_u64().unwrap() as usize);
    let (_, _, pixels) = decode(&plain_png);
    assert_eq!(pixels[(y * 160 + x) * 4 + 3], 255, "the leader points into the opaque cover");
    assert_eq!(decode(&labelled_png).2[3], 0, "a corner keeps its transparent background");
    assert_differs(&plain_png, &labelled_png, "the label is drawn into the image");
}

/// `--threads` draws the marks of a cosmetic thread. Without it a threaded rod's picture is the
/// smooth rod's.
///
/// The camera looks along +Y, in parallel projection, at the middle of a rod 6.35 mm across and
/// 20 mm high from Z 0. At distance 40 the view is ±0.4 × 40 = ±16 mm high, so 100 px show 32 mm,
/// 3.125 px/mm, about the centre (80, 50). The rod's outline is then 80 ± 3.175 × 3.125 = 70.1 to
/// 89.9 across and 50 ± 10 × 3.125 = 18.75 to 81.25 down; 2 px more are allowed for the width of
/// a line and its anti-aliased edge.
#[test]
fn threads_are_drawn_only_when_asked_and_only_on_the_rod() {
    let dir = Scratch::new();
    let rod = json!({"command": "solid.cylinder", "params": {"diameter": 6.35, "height": 20, "base": [0, 0, 0]}});
    let thread = json!({"command": "solid.thread", "params": {"face": [3.175, 0, 10], "series": "acme", "designation": "1/4-16 ACME"}});
    let snapshot = |name: &str, commands: &[&Value], flags: &[&str]| {
        let script = dir.0.join(format!("{name}.json"));
        std::fs::write(&script, json!({"commands": commands}).to_string()).unwrap();
        let out = dir.0.join(format!("{name}.png"));
        let output = crate::cli_support::command()
            .env("SOLIDCRAFT_GPU", "cpu")
            .arg("snapshot")
            .args(flags)
            .arg(&script)
            .arg("--out")
            .arg(&out)
            .args(["--width", "160", "--height", "100", "--no-grid", "--no-axes"])
            .args(["--camera", r#"{"target":[0,0,10],"yaw":0,"pitch":0,"distance":40}"#])
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        std::fs::read(out).unwrap()
    };
    let smooth = snapshot("smooth", &[&rod], &[]);
    let threaded = snapshot("threaded", &[&rod, &thread], &[]);
    assert_eq!(threaded, smooth, "the default leaves the marks out");
    let marked = snapshot("marked", &[&rod, &thread], &["--threads"]);
    let ((_, _, plain), (_, _, marks)) = (decode(&smooth), decode(&marked));
    let changed: Vec<(usize, usize)> = plain
        .as_chunks::<4>()
        .0
        .iter()
        .zip(marks.as_chunks::<4>().0)
        .enumerate()
        .filter(|(_, (a, b))| a != b)
        .map(|(i, _)| (i % 160, i / 160))
        .collect();
    assert!(changed.len() >= 20, "only {} pixels differ", changed.len());
    for (x, y) in changed {
        assert!((68..=92).contains(&x) && (16..=84).contains(&y), "a pixel outside the rod's outline differs: ({x}, {y})");
    }
}

/// The box from the side, centred in a view ±64 mm high and ±102 mm across, so it covers the centre and no corner.
fn side_camera() -> Value {
    json!({"target": [40, 0, 0], "yaw": 0.0, "pitch": 0.0, "distance": 160})
}

/// `snapshot` by [`side_camera`] without grid and axes under a `SOLIDCRAFT_GPU` policy; `first`
/// goes before the script. → the PNG.
fn side_under(dir: &Scratch, script: &Path, out: &str, policy: &str, first: &[&str]) -> Vec<u8> {
    let output = crate::cli_support::command()
        .env("SOLIDCRAFT_GPU", policy)
        .arg("snapshot")
        .args(first)
        .arg(script)
        .arg("--out")
        .arg(dir.0.join(out))
        .args(["--width", &SIZE.0.to_string(), "--height", &SIZE.1.to_string(), "--camera", &side_camera().to_string(), "--no-grid", "--no-axes"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{policy} {first:?}: {}", String::from_utf8_lossy(&output.stderr));
    std::fs::read(dir.0.join(out)).unwrap()
}

fn pixel(rgba: &[u8], x: u32, y: u32) -> [u8; 4] {
    let at = ((y * SIZE.0 + x) * 4) as usize;
    rgba[at..at + 4].try_into().unwrap()
}

/// `--transparent`: corners clear, the model opaque in its colour on the gradient; on the CPU it
/// is the rasterizer's own transparent picture, byte for byte.
#[test]
fn a_transparent_snapshot_clears_the_background_and_keeps_the_model_opaque() {
    let dir = Scratch::new();
    let script = dir.script("part.json", &[]);
    let cases = [("cpu", 0u8), ("auto", 2)];
    let shots = crate::cli_support::run_parallel(5, |idx| match idx {
        0 => side_under(&dir, &script, "cpu-clear.png", "cpu", &["--transparent"]),
        1 => side_under(&dir, &script, "cpu-opaque.png", "cpu", &[]),
        2 => side_under(&dir, &script, "auto-clear.png", "auto", &["--transparent"]),
        3 => side_under(&dir, &script, "auto-opaque.png", "auto", &[]),
        _ => {
            let mut s = crate::cli_support::session();
            s.run_script(&serde_json::from_slice(&std::fs::read(&script).unwrap()).unwrap()).unwrap();
            s.execute("view.apply", &json!({"camera": side_camera()})).unwrap();
            let cam = s.camera.unwrap();
            let guides = solidcraft_engine::view::Guides {
                grid: false,
                axes: false,
                viewport_height_px: 0,
                ladder: solidcraft_engine::view::GridLadder::DEFAULT,
            };
            let scene = solidcraft_engine::view::scene_with_guides(&s, &cam, &s.section, guides).unwrap();
            let canvas = solidcraft_viewport::render_transparent(&scene, &cam, SIZE.0 as usize, SIZE.1 as usize);
            solidcraft_viewport::png(canvas.w, canvas.h, canvas.rgba).unwrap()
        }
    });
    for (i, (policy, slack)) in cases.into_iter().enumerate() {
        let (_, _, clear) = decode(&shots[i * 2]);
        let (_, _, opaque) = decode(&shots[i * 2 + 1]);
        for (x, y) in [(0, 0), (SIZE.0 - 1, 0), (0, SIZE.1 - 1), (SIZE.0 - 1, SIZE.1 - 1)] {
            assert!(pixel(&clear, x, y)[3] <= slack, "{policy}: corner ({x}, {y}) is clear");
        }
        let (model, plain) = (pixel(&clear, SIZE.0 / 2, SIZE.1 / 2), pixel(&opaque, SIZE.0 / 2, SIZE.1 / 2));
        assert!(model[3] >= 255 - slack, "{policy}: the model is opaque: {model:?}");
        assert!(model.iter().zip(&plain).all(|(a, b)| a.abs_diff(*b) <= 2), "{policy}: {model:?} against {plain:?}");
    }
    assert_eq!(shots[0], shots[4]);
}

/// Without `--transparent` every pixel stays opaque (the CPU bytes are pinned by
/// `a_forced_cpu_snapshot_is_the_cpu_rasterizers_and_says_so`).
#[test]
fn without_transparent_a_snapshot_stays_opaque() {
    let dir = Scratch::new();
    let script = dir.script("part.json", &[]);
    for policy in ["cpu", "auto"] {
        let (_, _, rgba) = decode(&side_under(&dir, &script, &format!("{policy}.png"), policy, &[]));
        assert!(rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 255), "{policy}: a pixel is not opaque");
    }
}

/// `hardware` (and `software`) never fall to the CPU rasterizer: without such an adapter the
/// snapshot fails, naming the policy, and writes nothing; with one it says it was drawn on the GPU.
/// `auto` lands where `solidcraft-cli gpu` says it does.
#[test]
fn a_strict_policy_never_falls_to_the_cpu() {
    let dir = Scratch::new();
    let script = dir.script("part.json", &[]);
    let survey = |policy: &str| {
        let o = crate::cli_support::command().args(["gpu", "--policy", policy]).output().unwrap();
        (o.status.success(), serde_json::from_slice::<Value>(&o.stdout).unwrap_or(Value::Null))
    };
    enum Job {
        Survey(bool, Value),
        Shot(std::process::Output),
    }
    let results = crate::cli_support::run_parallel(7, |idx| match idx {
        0 => {
            let (f, r) = survey("hardware");
            Job::Survey(f, r)
        }
        1 => Job::Shot(snapshot_under(&dir, &script, "hardware.png", "hardware")),
        2 => {
            let (f, r) = survey("software");
            Job::Survey(f, r)
        }
        3 => Job::Shot(snapshot_under(&dir, &script, "software.png", "software")),
        4 => {
            let (f, r) = survey("auto");
            Job::Survey(f, r)
        }
        5 => Job::Shot(snapshot_under(&dir, &script, "auto.png", "auto")),
        _ => {
            let (f, r) = survey("cpu");
            Job::Survey(f, r)
        }
    });
    let mut it = results.into_iter();
    for policy in ["hardware", "software"] {
        let Job::Survey(found, report) = it.next().unwrap() else { unreachable!() };
        let Job::Shot(output) = it.next().unwrap() else { unreachable!() };
        let stderr = String::from_utf8_lossy(&output.stderr);
        if found {
            assert!(output.status.success(), "{policy}: {stderr}");
            let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(reply["renderer"], report["renderer"], "{policy}: {reply}");
            assert_ne!(reply["renderer"], "cpu");
        } else {
            assert_eq!(report["lands_on"], Value::Null, "{policy}: {report}");
            assert_eq!(output.status.code(), Some(1), "{policy}: {stderr}");
            assert!(stderr.contains(&format!("`{policy}` policy")) && stderr.contains("solidcraft-cli gpu"), "{policy}: {stderr}");
            assert!(!dir.0.join(format!("{policy}.png")).exists());
        }
    }
    let Job::Survey(found, report) = it.next().unwrap() else { unreachable!() };
    let Job::Shot(output) = it.next().unwrap() else { unreachable!() };
    assert!(found, "auto always lands somewhere: {report}");
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(reply["renderer"], report["renderer"], "{reply} vs {report}");
    let Job::Survey(_, cpu) = it.next().unwrap() else { unreachable!() };
    assert_eq!((cpu["lands_on"].clone(), cpu["renderer"].clone()), (json!("cpu"), json!("cpu")), "{cpu}");
}

/// Whether this Linux machine has an EGL library, which OpenGL without a window goes through: one
/// the loader's cache lists or a directory of `LD_LIBRARY_PATH` holds. Yes where the cache cannot
/// be read, so that a fault is not taken for a missing library.
fn egl_installed() -> bool {
    let library = |name: &str| name.starts_with("libEGL.so");
    let on_path = std::env::var_os("LD_LIBRARY_PATH").is_some_and(|paths| {
        let mut files = std::env::split_paths(&paths).filter_map(|dir| std::fs::read_dir(dir).ok()).flatten().flatten();
        files.any(|file| file.file_name().to_str().is_some_and(library))
    });
    // A user's PATH need not hold ldconfig's directory.
    let cache = ["ldconfig", "/sbin/ldconfig"].into_iter().find_map(|program| {
        let output = std::process::Command::new(program).arg("-p").output().ok()?;
        output.status.success().then(|| String::from_utf8_lossy(&output.stdout).into_owned())
    });
    on_path || cache.is_none_or(|listed| listed.lines().any(|line| library(line.trim_start())))
}

/// Linux machines without a Vulkan ICD still find llvmpipe over OpenGL under the software policy (#22109).
#[test]
fn linux_software_policy_finds_opengl_llvmpipe_without_vulkan_icd() {
    if !cfg!(target_os = "linux") {
        return;
    }
    let mut command = crate::cli_support::command();
    command.args(["gpu", "--policy", "software"]).env("VK_DRIVER_FILES", "/nonexistent").env("LIBGL_ALWAYS_SOFTWARE", "1").env_remove("WGPU_BACKEND");
    // `LIBGL_ALWAYS_SOFTWARE` is a Mesa setting. Where libglvnd would load another vendor's EGL
    // first (the NVIDIA driver's), ask for Mesa's, as on a machine whose OpenGL is Mesa's (#26297).
    if let Some(mesa) = ["/usr/share/glvnd/egl_vendor.d/50_mesa.json", "/etc/glvnd/egl_vendor.d/50_mesa.json"]
        .into_iter()
        .find(|path| std::path::Path::new(path).exists())
    {
        command.env("__EGL_VENDOR_LIBRARY_FILENAMES", mesa);
    }
    let o = command.output().unwrap();
    if !o.status.success() {
        let stderr = String::from_utf8_lossy(&o.stderr);
        if stderr.contains("No OpenGL context") || stderr.contains("libGL.so") || stderr.contains("libEGL.so") || !egl_installed() {
            // Environment lacks OpenGL runtime libraries entirely (e.g. minimal container).
            return;
        }
        panic!(
            "gpu --policy software failed unexpectedly: exit {:?}\nstdout: {}\nstderr: {}",
            o.status.code(),
            String::from_utf8_lossy(&o.stdout),
            stderr
        );
    }
    let reply: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(reply["policy"], "software");
    assert_eq!(reply["renderer"], "gpu-software");
    assert_eq!(reply["lands_on"], "software");
    let backends = reply["backends"].as_str().unwrap();
    assert!(backends.contains("GL"), "{backends}");
    let adapters = reply["adapters"].as_array().unwrap();
    assert!(adapters.iter().any(|a| a["backend"] == "Gl" && a["tier"] == "software"), "{adapters:?}");
}

#[test]
fn a_view_or_a_camera_that_cannot_be_used_is_an_error_and_writes_nothing() {
    let dir = Scratch::new();
    let script = dir.script("part.json", &[]);
    let cases: [(&[&str], &str); 7] = [
        (&["--view", "Nowhere"], "Nowhere"),
        (&["--view", "iso", "--camera", "{}"], "not both"),
        (&["--camera", "not json"], "--camera"),
        (&["--camera", "{\"target\": [0, 0, 0]}"], "yaw"),
        (&["--camera", "{\"target\": [0, 0, 0], \"yaw\": 0, \"pitch\": 0, \"distance\": 0}"], "distance"),
        (&["--camera", "{\"target\": [0, 0, 0], \"yaw\": 0, \"pitch\": 0, \"distance\": 50, \"fov\": -1}"], "camera"),
        (&["--camera", "[1, 2, 3]"], "camera"),
    ];
    let outputs = crate::cli_support::run_parallel(cases.len(), |i| dir.run(&script, &format!("never-{i}.png"), cases[i].0));
    for (i, ((extra, expect), output)) in cases.into_iter().zip(outputs).enumerate() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{extra:?}: {stderr}");
        assert!(stderr.contains(expect), "{extra:?}: {stderr}");
        assert!(output.stdout.is_empty() && !dir.0.join(format!("never-{i}.png")).exists(), "{extra:?}");
    }
}

#[test]
fn repeated_snapshot_options_are_refused_without_writing_a_picture() {
    let dir = Scratch::new();
    let script = dir.script("part.json", &[]);
    let second = dir.0.join("second.png");
    let second = second.to_str().unwrap();
    let camera = camera().to_string();
    let cases: [(&[&str], &str); 7] = [
        (&["--out", second], "--out"),
        (&["--view", "front", "--view", "top"], "--view"),
        (&["--camera", &camera, "--camera", &camera], "--camera"),
        (&["--width", "320"], "--width"),
        (&["--height", "240"], "--height"),
        (&["--section", "z=0", "--section", "z=5"], "--section"),
        (&["--quality", "normal", "--quality", "fine"], "--quality"),
    ];
    let outputs = crate::cli_support::run_parallel(cases.len(), |i| dir.run(&script, &format!("never-{i}.png"), cases[i].0));
    for (i, ((extra, option), output)) in cases.into_iter().zip(outputs).enumerate() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{extra:?}: {stderr}");
        assert!(stderr.contains(&format!("{option} may be given only once")), "{extra:?}: {stderr}");
        assert!(output.stdout.is_empty(), "{extra:?}");
        assert!(!dir.0.join(format!("never-{i}.png")).exists() && !Path::new(second).exists(), "{extra:?}");
    }
}

#[test]
fn repeated_snapshot_input_is_refused_before_loading_or_replacing_files() {
    let dir = Scratch::new();
    let out = dir.0.join("keep.png");
    std::fs::write(&out, b"existing picture").unwrap();
    let output = crate::cli_support::command()
        .args(["snapshot", "--in", "missing-first.sc", "--in", "missing-second.sc", "--out"])
        .arg(&out)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("--in may be given only once"), "{stderr}");
    assert!(output.stdout.is_empty());
    assert_eq!(std::fs::read(&out).unwrap(), b"existing picture");
}

/// The usage text says what the new options do.
#[test]
fn the_usage_names_the_camera_and_the_guides() {
    let output = crate::cli_support::command().arg("snapshot").output().unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    for word in ["--camera", "--view", "view.save", "--no-grid", "--no-axes", "--transparent"] {
        assert!(stderr.contains(word), "usage lacks {word}: {stderr}");
    }
}
