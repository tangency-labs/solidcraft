//! The big-design benchmark: a robot of about 2,500 bodies in nested components, opened in the
//! real app (headless) and driven through the interactions people use most, timing each frame
//! the window draws. A frame over 50 ms is a stall: the window did not answer for that long.
//!
//! The design is generated here (no fixture): plates and rails, a few hundred fasteners, battery
//! cells, circuit boards full of parts, six legs and an arm of nested motor components, a cable
//! harness, a few rounded parts and threaded studs. Every count is fixed, so two runs time the
//! same design.
//!
//! ```text
//! cargo xtask perf-big                     # release-like build, every action, a table
//! SOLIDCRAFT_PERF_BIG_SCALE=0.2 cargo xtask perf-big   # a smaller robot
//! SOLIDCRAFT_PERF_BIG_JSON=out.json cargo xtask perf-big   # the numbers as JSON too
//! SOLIDCRAFT_PERF_BIG_ONLY=hover,box cargo xtask perf-big  # only actions whose name has these
//! ```
//!
//! Each action is timed right after opening (first use), again with nothing active, with one
//! leg's component active, and with that leg isolated (everything else hidden). Commands are run the way the window runs them (on the
//! window thread through `SolveApp::run`), pointer work through queued input as the control
//! channel sends it, one event a frame.

use solidcraft_math::det::DetMath;
use std::time::Instant;

use serde_json::{Value, json};

use crate::scenario::Harness;

/// Frames slower than this are stalls.
const STALL_MS: f64 = 50.0;

/// The generated robot's commands. `scale` multiplies the repeated parts; 1.0 gives about 2,160
/// bodies and the benchmark's default, 1.2, about
/// 2,500 bodies.
pub(crate) fn robot(scale: f64) -> Vec<(String, Value)> {
    let n = |k: f64| ((k * scale).round() as usize).max(1);
    let mut s = Robot { c: Vec::new() };
    // Chassis: a rounded base plate, rails, and its fasteners in a nested component.
    s.component("Chassis");
    s.cmd("solid.box", json!({"length": 1200, "width": 600, "height": 20, "corner": [-600, -300, 200], "body_name": "Base plate"}));
    s.cmd(
        "solid.fillet",
        json!({"body": "Base plate", "radius": 30, "edges": [[-600, -300, 210], [600, -300, 210], [600, 300, 210], [-600, 300, 210]]}),
    );
    for (k, y) in [-280.0, -100.0, 80.0, 260.0].into_iter().enumerate() {
        s.cmd("solid.box", json!({"length": 1160, "width": 20, "height": 40, "corner": [-580, y, 220], "body_name": format!("Rail {k}")}));
    }
    s.component("Chassis hardware");
    let (bx, by) = (n(30.0), n(10.0));
    for i in 0..bx {
        for j in 0..by {
            let x = r3(-570.0 + 1140.0 * i as f64 / bx.max(2).saturating_sub(1).max(1) as f64);
            let y = r3(-270.0 + 540.0 * j as f64 / by.max(2).saturating_sub(1).max(1) as f64);
            s.bolt([x, y, 220.0], 4.0, &format!("Chassis bolt {i}-{j}"));
        }
    }
    s.root();
    // Battery: a case and its cells.
    s.component("Battery");
    s.cmd("solid.box", json!({"length": 500, "width": 220, "height": 120, "corner": [-250, -110, 240], "body_name": "Battery case"}));
    for k in 0..n(60.0) {
        let (i, j) = (k % 12, k / 12);
        s.cmd(
            "solid.cylinder",
            json!({"radius": 9, "height": 65, "base": [r3(-230.0 + 40.0 * i as f64), r3(-90.0 + 36.0 * j as f64), 260], "body_name": format!("Cell {k}")}),
        );
    }
    s.root();
    // Electronics: boards in their own components, each full of parts.
    s.component("Electronics");
    for b in 0..4 {
        s.component(&format!("Board {b}"));
        let z = 380.0 + 30.0 * b as f64;
        s.cmd("solid.box", json!({"length": 300, "width": 200, "height": 2, "corner": [-150, -100, z], "body_name": format!("Board {b} PCB")}));
        for k in 0..n(80.0) {
            let (i, j) = (k % 10, k / 10);
            let (x, y) = (r3(-140.0 + 28.0 * i as f64), r3(-90.0 + 22.0 * j as f64));
            s.cmd("solid.box", json!({"length": 12, "width": 8, "height": 3, "corner": [x, y, z + 2.0], "body_name": format!("Board {b} part {k}")}));
        }
        s.activate("Electronics");
    }
    s.root();
    // Six legs, each a hip, a knee and a foot nested in the leg's component.
    for leg in 0..6 {
        let (x, y) = (-450.0 + 450.0 * (leg / 2) as f64, if leg % 2 == 0 { -340.0 } else { 340.0 });
        let name = format!("Leg {leg}");
        s.component(&name);
        s.component(&format!("{name} hip"));
        s.motor([x, y, 180.0], &format!("{name} hip"), n(16.0));
        s.activate(&name);
        s.cmd(
            "solid.box",
            json!({"length": 40, "width": 30, "height": 160, "corner": [x - 20.0, y - 15.0, 0], "body_name": format!("{name} thigh")}),
        );
        s.component(&format!("{name} knee"));
        s.motor([x, y, 20.0], &format!("{name} knee"), n(16.0));
        s.component(&format!("{name} foot"));
        let foot = format!("{name} foot pad");
        s.cmd("solid.box", json!({"length": 120, "width": 80, "height": 20, "corner": [x - 60.0, y - 40.0, -120], "body_name": foot}));
        s.cmd(
            "solid.fillet",
            json!({"body": foot, "radius": 8, "edges": [[x - 60.0, y - 40.0, -110], [x + 60.0, y - 40.0, -110], [x + 60.0, y + 40.0, -110], [x - 60.0, y + 40.0, -110]]}),
        );
        let stud = format!("{name} stud");
        s.cmd("solid.cylinder", json!({"radius": 4, "height": 24, "base": [x, y, -100], "body_name": stud}));
        if leg < 3 {
            s.cmd("solid.thread", json!({"face": [x + 4.0, y, -88], "designation": "M8"}));
        }
        s.root();
    }
    // An arm on top: shoulder, elbow, wrist and gripper, each inside the one before.
    s.component("Arm");
    let mut z = 420.0;
    for part in ["Shoulder", "Elbow", "Wrist", "Gripper"] {
        s.component(part);
        s.motor([300.0, 0.0, z], part, n(12.0));
        s.cmd("solid.box", json!({"length": 40, "width": 40, "height": 120, "corner": [280, -20, z + 30.0], "body_name": format!("{part} link")}));
        z += 160.0;
    }
    s.root();
    // Cable harness: segments and connectors.
    s.component("Harness");
    let segs = n(500.0);
    for k in 0..segs {
        let a = std::f64::consts::TAU * k as f64 / segs as f64;
        let base = [r3(520.0 * a.det_cos()), r3(240.0 * a.det_sin()), r3(250.0 + 15.0 * (3.0 * a).det_sin())];
        s.cmd(
            "solid.cylinder",
            json!({"radius": 3, "height": 8, "base": base, "axis": [r6(-a.det_sin()), r6(a.det_cos()), 0], "body_name": format!("Cable {k}")}),
        );
        if k % 5 == 0 {
            s.cmd(
                "solid.box",
                json!({"length": 10, "width": 10, "height": 6, "center": [base[0], base[1], base[2] + 8.0], "body_name": format!("Connector {k}")}),
            );
        }
    }
    s.root();
    // Shell panels at root.
    for k in 0..n(40.0) {
        let x = r3(-600.0 + 30.0 * k as f64);
        s.cmd("solid.box", json!({"length": 28, "width": 4, "height": 200, "corner": [x, -310, 230], "body_name": format!("Panel {k}")}));
    }
    s.c
}

struct Robot {
    c: Vec<(String, Value)>,
}

impl Robot {
    fn cmd(&mut self, id: &str, params: Value) {
        self.c.push((id.to_owned(), params));
    }
    fn component(&mut self, name: &str) {
        self.cmd("component.create", json!({"name": name, "grounded": false}));
    }
    fn activate(&mut self, name: &str) {
        self.cmd("component.activate", json!({"component": name}));
    }
    fn root(&mut self) {
        self.activate("root");
    }
    /// A bolt standing on `at`: a head and a shank.
    fn bolt(&mut self, at: [f64; 3], r: f64, name: &str) {
        self.cmd("solid.cylinder", json!({"radius": r * 1.8, "height": r, "base": at, "body_name": format!("{name} head")}));
        self.cmd(
            "solid.cylinder",
            json!({"radius": r, "height": 4.0 * r, "base": [at[0], at[1], at[2] - 4.0 * r], "body_name": format!("{name} shank")}),
        );
    }
    /// A motor at `at`: housing, shaft and a ring of bolts on its face.
    fn motor(&mut self, at: [f64; 3], name: &str, bolts: usize) {
        self.cmd("solid.cylinder", json!({"radius": 40, "height": 30, "base": at, "body_name": format!("{name} housing")}));
        self.cmd("solid.cylinder", json!({"radius": 6, "height": 20, "base": [at[0], at[1], at[2] + 30.0], "body_name": format!("{name} shaft")}));
        for k in 0..bolts {
            let a = std::f64::consts::TAU * k as f64 / bolts as f64;
            self.bolt([r3(at[0] + 32.0 * a.det_cos()), r3(at[1] + 32.0 * a.det_sin()), at[2] + 30.0], 1.5, &format!("{name} bolt {k}"));
        }
    }
}

fn r3(v: f64) -> f64 {
    (v * 1e3).round() / 1e3
}

fn r6(v: f64) -> f64 {
    (v * 1e6).round() / 1e6
}

/// One action's frames.
#[derive(Default, Clone)]
struct Timing {
    action: String,
    scope: &'static str,
    /// Wall time from the first input to the result shown.
    total_ms: f64,
    frames: Vec<f64>,
    /// Time the frames waited on a worker (a preview) beyond the frames themselves.
    worker_ms: f64,
    note: String,
}

impl Timing {
    fn max(&self) -> f64 {
        self.frames.iter().copied().fold(0.0, f64::max)
    }
    fn median(&self) -> f64 {
        let mut v = self.frames.clone();
        v.sort_by(f64::total_cmp);
        if v.is_empty() { 0.0 } else { v[v.len() / 2] }
    }
    fn stalls(&self) -> usize {
        self.frames.iter().filter(|f| **f > STALL_MS).count()
    }
}

/// Frames timed one by one until queued input is used up, previews have answered and the
/// view is still, then `tail` more.
fn timed_frames(h: &mut Harness, t: &mut Timing, tail: usize) {
    let began = Instant::now();
    let mut quiet = 0;
    for _ in 0..3000 {
        let f = Instant::now();
        h.frame();
        t.frames.push(ms(f));
        let w = Instant::now();
        let waited = h.app.preview.wait_for_worker();
        t.worker_ms += ms(w);
        let busy = waited || !h.app.synthetic.is_empty() || h.app.cam_anim.is_some() || !h.app.file_load.idle() || h.app.saving.is_some();
        quiet = if busy { 0 } else { quiet + 1 };
        if quiet > tail {
            break;
        }
    }
    t.total_ms += ms(began);
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

/// A command run as the window runs it, then the frames that show its result.
fn timed_command(h: &mut Harness, t: &mut Timing, id: &str, params: Value) {
    let began = Instant::now();
    if let Err(e) = h.app.run(id, params) {
        if !t.note.is_empty() {
            t.note += "; ";
        }
        t.note += &format!("{id}: {e}");
    }
    let run = ms(began);
    t.frames.push(run);
    t.total_ms += run;
    timed_frames(h, t, 3);
}

/// A control request queued (pointer input, a toolbar start), then its frames.
fn queued(h: &mut Harness, t: &mut Timing, method: &str, params: Value) {
    let (req, _rx) = crate::control::ControlRequest::new(method, params);
    let began = Instant::now();
    if let crate::control::Outcome::Done(v) = crate::control::handle(&mut h.app, &h.ctx, &req)
        && v.get("ok") == Some(&json!(false))
    {
        t.note = format!("{method}: {}", v["error"]);
    }
    t.total_ms += ms(began);
    timed_frames(h, t, 3);
}

fn screen(h: &mut Harness, p: [f64; 3]) -> [f64; 2] {
    h.at(&json!({"world": p})).unwrap_or([800.0, 500.0])
}

fn bodies(h: &Harness) -> usize {
    h.app.session.world_state().map(|w| w.bodies.len()).unwrap_or(0)
}

fn wanted(action: &str) -> bool {
    match solidcraft_engine::geom::env::var("PERF_BIG_ONLY") {
        Some(only) => only.split(',').any(|w| action.contains(w.trim())),
        None => true,
    }
}

/// Every interaction, in one scope (the app as `setup` left it).
fn interactions(h: &mut Harness, scope: &'static str, out: &mut Vec<Timing>) {
    let mut run = |action: &str, h: &mut Harness, f: &mut dyn FnMut(&mut Harness, &mut Timing)| {
        if !wanted(action) {
            return;
        }
        let mut t = Timing { action: action.into(), scope, ..Default::default() };
        f(h, &mut t);
        // Leave no tool open for the next action.
        h.app.run("select.clear", json!({})).ok();
        if h.app.dialog.is_some() || h.app.session.active_sketch.is_some() {
            h.step(&json!({"key": "Escape"})).ok();
            h.settle();
        }
        eprintln!("  {scope:10} {action:28} total {:8.1} ms  frames {:4}  max {:7.1}  stalls {}", t.total_ms, t.frames.len(), t.max(), t.stalls());
        out.push(t);
    };
    // Where things are: the first leg's motor face and a chassis rail edge.
    let (lx, ly) = (-450.0, -340.0);
    run("idle frame", h, &mut |h, t| {
        for _ in 0..20 {
            let f = Instant::now();
            h.frame();
            t.frames.push(ms(f));
        }
        t.total_ms = t.frames.iter().sum();
    });
    run("2D timeline panel frame", h, &mut |h, t| {
        // The History grid drawn on its own, as its dock draws it each frame.
        let ctx = crate::fonts::test_context();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 400.0));
        for _ in 0..10 {
            let f = Instant::now();
            let _ = crate::test_support::frame(&ctx, egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ui| {
                crate::timeline_2d::panel_contents(&mut h.app, ui)
            });
            t.frames.push(ms(f));
        }
        t.total_ms = t.frames.iter().sum();
    });
    run("hover over the model", h, &mut |h, t| {
        let pts: Vec<[f64; 2]> = (0..30)
            .map(|k| {
                let a = k as f64 / 30.0;
                screen(h, [-550.0 + 1100.0 * a, -300.0 + 600.0 * a, 230.0])
            })
            .collect();
        let began = Instant::now();
        for p in pts {
            h.app.synthetic.push(egui::Event::PointerMoved(egui::pos2(p[0] as f32, p[1] as f32)));
            let f = Instant::now();
            h.frame();
            t.frames.push(ms(f));
        }
        t.total_ms = ms(began);
        timed_frames(h, t, 2);
    });
    run("box select", h, &mut |h, t| {
        let a = screen(h, [-700.0, -500.0, 900.0]);
        let b = screen(h, [0.0, 0.0, 200.0]);
        queued(h, t, "ui.drag", json!({"x0": a[0], "y0": a[1], "x1": b[0], "y1": b[1], "steps": 12}));
        t.note = format!("{} selected", h.app.session.selection.len());
    });
    run("extrude drag", h, &mut |h, t| {
        // A rectangle sketched above the robot, picked and extruded, its arrow dragged.
        h.app.run("sketch.create", json!({"plane": {"origin": [0, 0, 1200], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0": [-50, -50], "p1": [50, 50]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("select.clear", json!({})).unwrap();
        h.settle();
        let p = screen(h, [0.0, 0.0, 1200.0]);
        // The window's frames from Extrude to the profile picked (its longest the stall), then
        // the wait for the check of what the material joins, which runs beside the window.
        let start = Instant::now();
        let mut pick = Timing::default();
        // The start runs as the window runs it (its own time is the window's too), then its frames.
        let (req, _rx) = crate::control::ControlRequest::new("ui.start", json!({"command": "solid.extrude"}));
        let began = Instant::now();
        let _ = crate::control::handle(&mut h.app, &h.ctx, &req);
        pick.frames.push(ms(began));
        timed_frames(h, &mut pick, 3);
        queued(h, &mut pick, "ui.click", json!({"x": p[0], "y": p[1]}));
        let open = ms(start);
        let checked = Instant::now();
        while h.app.op_check.busy() && checked.elapsed() < std::time::Duration::from_secs(120) {
            h.frame();
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        t.note = format!("open {open:.0} ms, longest frame {:.0} ms; operation check {:.0} ms after", pick.max(), ms(checked));
        let Some(tip) = crate::scenario::handle_at("arrow") else {
            t.note += ", no arrow";
            return;
        };
        queued(h, t, "ui.drag", json!({"x0": tip.x, "y0": tip.y, "x1": tip.x, "y1": tip.y - 150.0, "steps": 20}));
        h.step(&json!({"key": "Escape"})).ok();
        h.settle();
        h.app.run("edit.undo", json!({})).ok();
        h.settle();
    });
    run("fillet preview", h, &mut |h, t| {
        h.step(&json!({"start": "solid.fillet"})).ok();
        h.settle();
        // A vertical edge of the base plate's rounded corner region: a rail's top edge.
        let p = screen(h, [0.0, -280.0, 260.0]);
        queued(h, t, "ui.click", json!({"x": p[0], "y": p[1]}));
        t.note = format!("{} picked", h.app.dialog.as_ref().map_or(0, |d| d.inputs.first().map_or(0, |i| i.items.len())));
    });
    run("sketch on a face + project", h, &mut |h, t| {
        timed_command(h, t, "sketch.create", json!({"plane": {"face": [lx + 20.0, ly, 210.0]}}));
        if h.app.session.active_sketch.is_none() {
            t.note += "; no sketch open after Create Sketch";
        }
        // An edge of another body: the base plate's long top edge (the face's own edges are
        // projected with the sketch).
        timed_command(h, t, "sketch.project", json!({"refs": [{"edge": [0.0, -300.0, 220.0], "body": "Base plate"}]}));
        if h.app.session.active_sketch.is_some() {
            timed_command(h, t, "sketch.finish", json!({}));
        } else {
            t.note += "; the sketch closed before Finish";
        }
        h.app.run("edit.undo", json!({})).ok();
        h.settle();
    });
    run("measure two faces", h, &mut |h, t| {
        timed_command(
            h,
            t,
            "inspect.measure",
            json!({"items": [{"type": "face", "body": "Leg 0 hip housing", "point": [lx + 20.0, ly, 210.0]}, {"type": "face", "body": "Base plate", "point": [0.0, 0.0, 220.0]}]}),
        );
    });
    run("hide one body", h, &mut |h, t| {
        timed_command(h, t, "browser.visibility", json!({"visible": false, "items": ["Leg 0 hip housing"]}));
        timed_command(h, t, "browser.visibility", json!({"visible": true, "items": ["Leg 0 hip housing"]}));
    });
    run("isolate a leg + unisolate", h, &mut |h, t| {
        if h.app.session.visibility.before_isolate.is_some() {
            t.note = "already isolated".into();
            return;
        }
        let leg = leg_bodies(h, 1);
        timed_command(h, t, "browser.visibility", json!({"items": leg, "visible": true, "isolate": true}));
        timed_command(h, t, "browser.unisolate", json!({}));
    });
    run("rename (browser rebuild)", h, &mut |h, t| {
        timed_command(h, t, "body.rename", json!({"body": "Panel 0", "name": "Panel zero"}));
        timed_command(h, t, "edit.undo", json!({}));
    });
    run("suppress + undo/redo", h, &mut |h, t| {
        let last = h.app.session.doc.features.len().saturating_sub(1);
        timed_command(h, t, "timeline.suppress", json!({"feature": last as u64 + 1, "suppressed": true}));
        timed_command(h, t, "edit.undo", json!({}));
        timed_command(h, t, "edit.redo", json!({}));
        timed_command(h, t, "edit.undo", json!({}));
    });
    run("reorder + undo", h, &mut |h, t| {
        let n = h.app.session.doc.features.len();
        let id = h.app.session.doc.features.get(n.saturating_sub(1)).map(|f| f.id);
        if let Some(id) = id {
            timed_command(h, t, "timeline.reorder", json!({"feature": id, "position": n.saturating_sub(3)}));
            timed_command(h, t, "edit.undo", json!({}));
        }
    });
}

/// Saved copies of the robot (with and without its evaluated model), made once per scale.
fn designs(scale: f64) -> (std::path::PathBuf, std::path::PathBuf, f64, usize) {
    let dir = std::env::temp_dir().join(format!("solidcraft-perf-big-{}", (scale * 1000.0).round() as u64));
    let _ = std::fs::create_dir_all(&dir);
    let (cached, plain) = (dir.join("robot.sc"), dir.join("robot-nocache.sc"));
    let mut s = solidcraft_engine::Session::default();
    let began = Instant::now();
    for (i, (id, p)) in robot(scale).iter().enumerate() {
        if let Err(e) = s.execute(id, p) {
            panic!("robot command {i} ({id}): {e}");
        }
    }
    let world = s.world_state().unwrap();
    let built = ms(began);
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "a robot feature failed");
    s.execute("file.save", &json!({"path": cached.to_string_lossy(), "cache": true})).unwrap();
    s.execute("file.save", &json!({"path": plain.to_string_lossy(), "cache": false})).unwrap();
    (cached, plain, built, world.bodies.len())
}

fn open(path: &std::path::Path, t: &mut Timing) -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    let began = Instant::now();
    h.app.open_path_async(&path.to_string_lossy());
    timed_frames(&mut h, t, 4);
    h.settle();
    t.total_ms = ms(began);
    h
}

/// `cargo xtask perf-big`: the whole benchmark, printed as a table.
#[test]
#[ignore = "a benchmark: cargo xtask perf-big"]
fn perf_big() {
    let scale = solidcraft_engine::geom::env::var("PERF_BIG_SCALE").and_then(|v| v.parse::<f64>().ok()).unwrap_or(1.2);
    let (cached, plain, built, count) = designs(scale);
    eprintln!("robot: {count} bodies, built in {built:.0} ms");
    let mut out = Vec::new();
    for (path, what) in [(&plain, "open (no cache)"), (&cached, "open (cached)")] {
        if !wanted("open") {
            break;
        }
        let mut t = Timing { action: what.into(), scope: "-", ..Default::default() };
        let _ = open(path, &mut t);
        eprintln!("  {what}: {:.0} ms, max frame {:.0}", t.total_ms, t.max());
        out.push(t);
    }
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.open_path_async(&cached.to_string_lossy());
    h.settle();
    h.call("ui.view", json!({"view": "iso"}));
    h.call("ui.view", json!({"view": "fit"}));
    h.settle();
    assert_eq!(bodies(&h), count, "the opened robot has its bodies");
    if wanted("save") {
        let mut t = Timing { action: "save (cached)".into(), scope: "-", ..Default::default() };
        let p = cached.with_file_name("robot-saved.sc");
        timed_command(&mut h, &mut t, "file.save", json!({"path": p.to_string_lossy(), "cache": true}));
        out.push(t);
        let mut t = Timing { action: "save (no cache)".into(), scope: "-", ..Default::default() };
        timed_command(&mut h, &mut t, "file.save", json!({"path": p.to_string_lossy(), "cache": false}));
        out.push(t);
    }
    // The first run after opening pays for what is worked out once and kept (meshes' edges,
    // pick indexes, names); the second shows what each interaction costs every time.
    interactions(&mut h, "first use", &mut out);
    interactions(&mut h, "nothing", &mut out);
    h.app.run("component.activate", json!({"component": "Leg 0"})).unwrap();
    h.settle();
    interactions(&mut h, "active", &mut out);
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    let leg = leg_bodies(&h, 0);
    h.app.run("browser.visibility", json!({"items": leg, "visible": true, "isolate": true})).unwrap();
    h.settle();
    interactions(&mut h, "isolated", &mut out);
    report(count, &out);
}

/// The world names of one leg's bodies.
fn leg_bodies(h: &Harness, leg: usize) -> Vec<String> {
    let prefix = format!("Leg {leg} ");
    h.app.session.world_state().map(|w| w.bodies.iter().filter(|b| b.name.starts_with(&prefix)).map(|b| b.name.clone()).collect()).unwrap_or_default()
}

fn report(count: usize, out: &[Timing]) {
    println!("\nbig design: {count} bodies; frame times in ms, a stall is a frame over {STALL_MS} ms");
    println!("| action | scope | total | frames | median | max | stalls | worker | note |");
    println!("|---|---|---:|---:|---:|---:|---:|---:|---|");
    for t in out {
        println!(
            "| {} | {} | {:.1} | {} | {:.1} | {:.1} | {} | {:.1} | {} |",
            t.action,
            t.scope,
            t.total_ms,
            t.frames.len(),
            t.median(),
            t.max(),
            t.stalls(),
            t.worker_ms,
            t.note
        );
    }
    if let Some(path) = solidcraft_engine::geom::env::var("PERF_BIG_JSON") {
        let rows: Vec<Value> = out
            .iter()
            .map(|t| {
                json!({"action": t.action, "scope": t.scope, "total_ms": t.total_ms, "frames": t.frames.len(), "median_ms": t.median(),
                       "max_ms": t.max(), "stalls": t.stalls(), "worker_ms": t.worker_ms, "note": t.note})
            })
            .collect();
        let _ = std::fs::write(path, serde_json::to_string_pretty(&json!({"bodies": count, "actions": rows})).unwrap_or_default());
    }
}

#[test]
fn a_small_robot_builds() {
    let mut s = solidcraft_engine::Session::default();
    for (id, p) in robot(0.05) {
        s.execute(&id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    assert!(s.model.results.iter().all(|r| r.error.is_none()));
    assert!(s.world_state().unwrap().bodies.len() > 100);
}
