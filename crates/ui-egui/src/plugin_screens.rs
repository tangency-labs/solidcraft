//! Live plugin screens (`screen@0.1`): a plugin draws frames, and the app shows them on a face of
//! the model, upright and in the plugin's shape, in the 3D view and the Render workspace.
//!
//! The face is part of the design (`plugin.screen`, by its persistent name), so it is found again
//! after edits and when the design opens. The plugin runs on a worker thread of its own, never on
//! the window's thread: the worker ticks it at its rate while its face is drawn, and the view shows
//! the last frame it finished. While the screen has the keys, every key goes to it; Escape takes
//! them back and pauses it, and so does a click on empty space.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};

use solidcraft_engine::Sel;
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::plugin::screen::{Input, ScreenSpec};

use crate::SolveApp;
use crate::gpu::GpuImage;

/// A frame the worker finished: its version (new pixels), size and RGBA.
#[derive(Clone)]
struct Frame {
    version: u64,
    size: [u32; 2],
    rgba: Arc<Vec<u8>>,
}

/// What the worker and the window share.
#[derive(Default)]
struct Shared {
    frame: Mutex<Option<Frame>>,
    error: Mutex<Option<String>>,
    /// When the view last drew the screen, in ms on [`clock_ms`]: the worker pauses when it hasn't
    /// been drawn for [`HIDDEN_MS`] (another workspace, the window minimised).
    shown_at: AtomicU64,
}

/// A screen not drawn for this long is paused.
const HIDDEN_MS: u64 = 300;
/// The most input a paused screen keeps for its next tick.
const MAX_QUEUED_INPUT: usize = 512;

enum Msg {
    Input(Input),
    Pause(bool),
}

/// One running screen.
pub(crate) struct Run {
    plugin: String,
    title: String,
    aspect: f32,
    shared: Arc<Shared>,
    tx: mpsc::Sender<Msg>,
    /// The screen has the keys.
    focused: bool,
    paused: bool,
    /// Keys it was sent down and not yet up.
    held: BTreeSet<&'static str>,
    modifiers: egui::Modifiers,
    /// The status line already said its face is gone.
    said_lost: bool,
}

/// The running screens, one per plugin, and where each face was last found.
#[derive(Default)]
pub(crate) struct State {
    runs: Vec<Run>,
    /// (design revision, plugin) → the screen's corners, or why there are none.
    placed: Vec<((u64, String), Result<[[f32; 3]; 4], String>)>,
    /// The window's context, from the last frame: a worker asks it to draw again.
    ctx: Option<egui::Context>,
}

fn clock_ms() -> u64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    u64::try_from(START.get_or_init(std::time::Instant::now).elapsed().as_millis()).unwrap_or(u64::MAX)
}

fn say(id: &str, title: &str) -> String {
    solidcraft_ui_text::format(id, &[("title", title)])
}

/// The menu rows of a screen plugin: `{title} on Face`, with a file when it takes one, and Stop
/// while it runs. Ids are `screen:<plugin index>:<action>`.
pub(crate) fn menu_rows(app: &SolveApp, p: usize, spec: &ScreenSpec, id: &str) -> Vec<crate::ui_kit::Item> {
    use crate::ui_kit::Item;
    let mut rows = vec![Item::action(&format!("screen:{p}:play"), &say("ui.screen_on_face", &spec.title), "")];
    if let Some(file) = &spec.file {
        let label = solidcraft_ui_text::format("ui.screen_with_file", &[("title", &spec.title), ("file", &file.label)]);
        rows.push(Item::action(&format!("screen:{p}:file"), &label, ""));
    }
    if app.plugin_screens.runs.iter().any(|run| run.plugin == id) {
        rows.push(Item::action(&format!("screen:{p}:stop"), &say("ui.screen_stop", &spec.title), ""));
    }
    rows
}

/// Run a screen menu row (see [`menu_rows`]). Whether `id` was one.
pub(crate) fn choose(app: &mut SolveApp, id: &str) -> bool {
    let Some(rest) = id.strip_prefix("screen:") else { return false };
    let Some((p, action)) = rest.split_once(':') else { return true };
    let Some(plugin) = p.parse::<usize>().ok().and_then(|p| app.plugin_menu.listed.get(p)).cloned() else { return true };
    let Some(spec) = plugin.screen.clone() else { return true };
    let ctx = app.plugin_screens.ctx.clone().unwrap_or_default();
    let ctx = &ctx;
    match action {
        "play" => play(app, ctx, &plugin, &spec, None),
        "file" => {
            let extensions: Vec<String> = spec.file.as_ref().map(|f| f.extensions.clone()).unwrap_or_default();
            let label = spec.file.as_ref().map(|f| f.label.clone()).unwrap_or_default();
            let refs: Vec<&str> = extensions.iter().map(String::as_str).collect();
            let ctx = ctx.clone();
            app.pick_file(&label, &refs, move |app, path| {
                if let Some(path) = path {
                    stop(app, &plugin.id, false);
                    play(app, &ctx, &plugin, &spec, Some(std::path::PathBuf::from(path)));
                }
            });
        }
        "stop" => stop(app, &plugin.id, true),
        _ => {}
    }
    true
}

/// `{title} on Face`: the one selected face becomes the plugin's screen, and the screen starts or
/// goes on with the keys. With nothing selected it goes on on the face it already has.
fn play(app: &mut SolveApp, ctx: &egui::Context, plugin: &crate::plugins::Plugin, spec: &ScreenSpec, file: Option<std::path::PathBuf>) {
    let picked = match app.session.selection.as_slice() {
        [Sel::Face { body, point, .. }] => Some((body.clone(), *point)),
        _ => None,
    };
    if let Some((body, point)) = picked {
        let params = serde_json::json!({"plugin": plugin.id, "body": body, "point": [point.x, point.y, point.z]});
        if let Err(error) = app.run("plugin.screen", params) {
            app.set_status(error.to_string(), true);
            return;
        }
        // The keys go to the screen, not to a tool acting on the selection.
        app.session.selection.clear();
    } else if !app.session.doc.plugin_screens.contains_key(&plugin.id) {
        app.set_status(say("ui.screen_pick_face", &spec.title), true);
        return;
    }
    if let Some(run) = app.plugin_screens.runs.iter_mut().find(|run| run.plugin == plugin.id) {
        run.said_lost = false;
        set_focus(run, true);
    } else if let Err(error) = start(app, ctx, plugin, spec, file) {
        app.set_status(solidcraft_ui_text::format("ui.screen_failed", &[("title", &spec.title), ("error", &error)]), true);
        return;
    }
    app.set_status(say("ui.screen_keys", &spec.title), false);
}

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
fn start(
    app: &mut SolveApp,
    ctx: &egui::Context,
    plugin: &crate::plugins::Plugin,
    spec: &ScreenSpec,
    file: Option<std::path::PathBuf>,
) -> Result<(), String> {
    let package = solidcraft_engine::plugin::open_screen(&app.session, &plugin.path, &plugin.approval).map_err(|e| e.to_string())?;
    let options = solidcraft_engine::plugin::RuntimeOptions::default();
    let stack = solidcraft_engine::plugin::screen_thread_stack_bytes(&package.manifest, options).map_err(|e| e.to_string())?;
    let shared = Arc::new(Shared::default());
    shared.shown_at.store(clock_ms(), Ordering::Relaxed);
    let (tx, rx) = mpsc::channel();
    let worker = Arc::clone(&shared);
    let repaint = ctx.clone();
    let rate = spec.rate_hz.max(1);
    std::thread::Builder::new()
        .name(format!("plugin-screen-{}", plugin.id))
        .stack_size(stack)
        .spawn(move || run_worker(package, file, rate, &worker, &rx, &repaint))
        .map_err(|e| e.to_string())?;
    let mut run = Run {
        plugin: plugin.id.clone(),
        title: spec.title.clone(),
        aspect: spec.display_aspect(),
        shared,
        tx,
        focused: false,
        paused: false,
        held: BTreeSet::new(),
        modifiers: egui::Modifiers::default(),
        said_lost: false,
    };
    set_focus(&mut run, true);
    app.plugin_screens.runs.push(run);
    Ok(())
}

#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
fn start(_: &mut SolveApp, _: &egui::Context, _: &crate::plugins::Plugin, _: &ScreenSpec, _: Option<std::path::PathBuf>) -> Result<(), String> {
    Err(solidcraft_ui_text::format("ui.screen_desktop_only", &[]))
}

/// The worker: start the plugin, then tick it at `rate` while it is shown and not paused. Time it
/// spends paused or hidden doesn't count. It ends when the window drops its [`Run`].
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
fn run_worker(
    package: solidcraft_engine::plugin::Package,
    file: Option<std::path::PathBuf>,
    rate: u32,
    shared: &Shared,
    rx: &mpsc::Receiver<Msg>,
    repaint: &egui::Context,
) {
    use std::time::{Duration, Instant};
    static VERSION: AtomicU64 = AtomicU64::new(1);
    let fail = |error: String| {
        if let Ok(mut slot) = shared.error.lock() {
            *slot = Some(error);
        }
        repaint.request_repaint();
    };
    let mut session =
        match solidcraft_engine::plugin::ScreenSession::start(&package.manifest, &package.component, file.as_deref(), Default::default()) {
            Ok(session) => session,
            Err(error) => return fail(error.to_string()),
        };
    drop(package);
    let period = Duration::from_secs_f64(1.0 / f64::from(rate));
    let mut next = Instant::now();
    let mut last = Instant::now();
    let mut ran = Duration::ZERO;
    let mut paused = false;
    let mut input: Vec<Input> = Vec::new();
    loop {
        match rx.recv_timeout(next.saturating_duration_since(Instant::now())) {
            Ok(Msg::Input(event)) => {
                if input.len() >= MAX_QUEUED_INPUT {
                    input.remove(0);
                }
                input.push(event);
                continue;
            }
            Ok(Msg::Pause(pause)) => {
                paused = pause;
                continue;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        }
        let now = Instant::now();
        next = (next + period).max(now);
        let shown = clock_ms().saturating_sub(shared.shown_at.load(Ordering::Relaxed)) < HIDDEN_MS;
        let step = now - last;
        last = now;
        if paused || !shown {
            continue;
        }
        // A slow tick drops frames rather than running the game fast to catch up.
        ran += step.min(period * 4);
        match session.tick(u64::try_from(ran.as_millis()).unwrap_or(u64::MAX), &input) {
            Ok(Some(frame)) => {
                let frame = Frame { version: VERSION.fetch_add(1, Ordering::Relaxed), size: [frame.width, frame.height], rgba: Arc::new(frame.rgba) };
                if let Ok(mut slot) = shared.frame.lock() {
                    *slot = Some(frame);
                }
                repaint.request_repaint();
            }
            Ok(None) => {}
            Err(error) => return fail(error.to_string()),
        }
        input.clear();
    }
}

fn send(run: &Run, msg: Msg) {
    let _ = run.tx.send(msg);
}

/// Give the screen the keys, or take them back (and pause it). Keys it holds are let go first.
fn set_focus(run: &mut Run, focused: bool) {
    if run.focused == focused {
        if focused && run.paused {
            run.paused = false;
            send(run, Msg::Pause(false));
        }
        return;
    }
    if !focused {
        for key in std::mem::take(&mut run.held) {
            send(run, Msg::Input(Input::KeyUp(key.into())));
        }
    }
    run.focused = focused;
    run.paused = !focused;
    send(run, Msg::Input(Input::Focus(focused)));
    send(run, Msg::Pause(!focused));
}

/// Stop a plugin's screen: its worker ends and its face goes back to the model's look. `clear`
/// also forgets the face (an undoable edit), as the Stop command does.
fn stop(app: &mut SolveApp, plugin: &str, clear: bool) {
    let before = app.plugin_screens.runs.len();
    let title = app.plugin_screens.runs.iter().find(|run| run.plugin == plugin).map(|run| run.title.clone());
    app.plugin_screens.runs.retain(|run| run.plugin != plugin);
    if clear && app.session.doc.plugin_screens.contains_key(plugin) {
        let _ = app.run("plugin.screen", serde_json::json!({"plugin": plugin}));
    }
    if let Some(title) = title.filter(|_| app.plugin_screens.runs.len() < before) {
        app.set_status(say("ui.screen_stopped", &title), false);
    }
}

/// Each frame, before shortcuts: a screen with the keys takes every key; Escape, or a click on
/// empty space, takes them back. A screen whose plugin failed stops and says why.
pub(crate) fn tick(app: &mut SolveApp, ctx: &egui::Context) {
    if app.plugin_screens.ctx.is_none() {
        app.plugin_screens.ctx = Some(ctx.clone());
    }
    let mut failed = Vec::new();
    for run in &app.plugin_screens.runs {
        if let Some(error) = run.shared.error.lock().ok().and_then(|mut e| e.take()) {
            failed.push((run.plugin.clone(), solidcraft_ui_text::format("ui.screen_failed", &[("title", &run.title), ("error", &error)])));
        }
    }
    for (plugin, message) in failed {
        app.plugin_screens.runs.retain(|run| run.plugin != plugin);
        app.set_status(message, true);
    }
    let Some(at) = app.plugin_screens.runs.iter().position(|run| run.focused) else { return };
    let mut release = false;
    let mut events = Vec::new();
    let modifiers = ctx.input_mut(|input| {
        input.events.retain(|event| match event {
            egui::Event::Key { key: egui::Key::Escape, pressed, .. } => {
                release |= *pressed;
                false
            }
            egui::Event::Key { key, physical_key, pressed, repeat, modifiers } => {
                // The Mac's Command shortcuts stay the app's; everything else is the screen's.
                if modifiers.mac_cmd {
                    return true;
                }
                if !repeat && let Some(code) = code(physical_key.unwrap_or(*key)) {
                    events.push((code, *pressed));
                }
                false
            }
            egui::Event::Text(_) | egui::Event::Copy | egui::Event::Cut | egui::Event::Paste(_) => false,
            _ => true,
        });
        input.modifiers
    });
    let clicked_empty = ctx.input(|i| i.pointer.primary_clicked()) && !ctx.is_pointer_over_egui() && app.session.selection.is_empty();
    let run = &mut app.plugin_screens.runs[at];
    for (name, held, now) in [
        ("ShiftLeft", run.modifiers.shift, modifiers.shift),
        ("ControlLeft", run.modifiers.ctrl, modifiers.ctrl),
        ("AltLeft", run.modifiers.alt, modifiers.alt),
    ] {
        if held != now {
            events.push((name, now));
        }
    }
    run.modifiers = modifiers;
    for (code, pressed) in events {
        if pressed {
            run.held.insert(code);
            send(run, Msg::Input(Input::KeyDown(code.into())));
        } else if run.held.remove(code) {
            send(run, Msg::Input(Input::KeyUp(code.into())));
        }
    }
    if release || clicked_empty || !ctx.input(|i| i.focused) {
        set_focus(run, false);
        let title = run.title.clone();
        app.set_status(say("ui.screen_paused", &title), false);
    }
}

/// A key's name as the web's `KeyboardEvent.code` gives it (`screen-provider.input`).
fn code(key: egui::Key) -> Option<&'static str> {
    use egui::Key as K;
    Some(match key {
        K::ArrowUp => "ArrowUp",
        K::ArrowDown => "ArrowDown",
        K::ArrowLeft => "ArrowLeft",
        K::ArrowRight => "ArrowRight",
        K::Space => "Space",
        K::Enter => "Enter",
        K::Tab => "Tab",
        K::Backspace => "Backspace",
        K::Minus => "Minus",
        K::Equals | K::Plus => "Equal",
        K::Comma => "Comma",
        K::Period => "Period",
        K::Slash => "Slash",
        K::Backtick => "Backquote",
        K::Num0 => "Digit0",
        K::Num1 => "Digit1",
        K::Num2 => "Digit2",
        K::Num3 => "Digit3",
        K::Num4 => "Digit4",
        K::Num5 => "Digit5",
        K::Num6 => "Digit6",
        K::Num7 => "Digit7",
        K::Num8 => "Digit8",
        K::Num9 => "Digit9",
        K::A => "KeyA",
        K::B => "KeyB",
        K::C => "KeyC",
        K::D => "KeyD",
        K::E => "KeyE",
        K::F => "KeyF",
        K::G => "KeyG",
        K::H => "KeyH",
        K::I => "KeyI",
        K::J => "KeyJ",
        K::K => "KeyK",
        K::L => "KeyL",
        K::M => "KeyM",
        K::N => "KeyN",
        K::O => "KeyO",
        K::P => "KeyP",
        K::Q => "KeyQ",
        K::R => "KeyR",
        K::S => "KeyS",
        K::T => "KeyT",
        K::U => "KeyU",
        K::V => "KeyV",
        K::W => "KeyW",
        K::X => "KeyX",
        K::Y => "KeyY",
        K::Z => "KeyZ",
        K::F1 => "F1",
        K::F2 => "F2",
        K::F3 => "F3",
        K::F4 => "F4",
        K::F5 => "F5",
        K::F6 => "F6",
        K::F7 => "F7",
        K::F8 => "F8",
        K::F9 => "F9",
        K::F10 => "F10",
        K::F11 => "F11",
        K::F12 => "F12",
        _ => return None,
    })
}

/// The running screens as quads on their faces, for the 3D view and the Render workspace. Drawing
/// them is what keeps them running ([`HIDDEN_MS`]).
pub(crate) fn gpu_images(app: &mut SolveApp) -> Vec<GpuImage> {
    if app.plugin_screens.runs.is_empty() {
        return Vec::new();
    }
    let revision = app.session.revision;
    let mut images = Vec::new();
    let mut lost = Vec::new();
    let runs: Vec<(String, f32)> = app.plugin_screens.runs.iter().map(|run| (run.plugin.clone(), run.aspect)).collect();
    for (plugin, aspect) in runs {
        let key = (revision, plugin.clone());
        let placed = match app.plugin_screens.placed.iter().find(|(k, _)| *k == key) {
            Some((_, placed)) => placed.clone(),
            None => {
                let placed = corners(app, &plugin, aspect);
                app.plugin_screens.placed.retain(|((r, _), _)| *r == revision);
                app.plugin_screens.placed.push((key, placed.clone()));
                placed
            }
        };
        let Some(run) = app.plugin_screens.runs.iter_mut().find(|run| run.plugin == plugin) else { continue };
        match placed {
            Ok(corners) => {
                run.shared.shown_at.store(clock_ms(), Ordering::Relaxed);
                if let Some(frame) = run.shared.frame.lock().ok().and_then(|f| f.clone()) {
                    images.push(GpuImage {
                        id: image_id(&plugin),
                        version: frame.version,
                        size: frame.size,
                        rgba: frame.rgba,
                        corners,
                        opacity: 1.0,
                    });
                }
            }
            Err(problem) if !run.said_lost => {
                run.said_lost = true;
                lost.push(solidcraft_ui_text::format("ui.screen_lost", &[("title", &run.title), ("problem", &problem)]));
            }
            Err(_) => {}
        }
    }
    for message in lost {
        app.set_status(message, true);
    }
    images
}

/// An image id no canvas has: canvases count up from 1.
fn image_id(plugin: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in plugin.bytes() {
        hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
    }
    hash | (1 << 63)
}

/// The corners (bottom left, bottom right, top right, top left) of plugin `plugin`'s screen: the
/// largest rectangle of the screen's shape on its face's bounds, upright (its top towards the
/// world's +Z, or +Y on a face that looks up or down), a hair in front of the face. The frame and
/// the reaches are the kernel's (`solidcraft_kernel::affine`); this only picks the box.
fn corners(app: &SolveApp, plugin: &str, aspect: f32) -> Result<[[f32; 3]; 4], String> {
    use solidcraft_kernel::affine;
    let world = crate::open_meshing::session_world(&app.session);
    let screen = match app.session.doc.plugin_screen(&world, plugin) {
        Some(Ok(screen)) => screen,
        Some(Err(e)) => return Err(e.to_string()),
        None => return Err("no face is marked".into()),
    };
    let title = app.plugin_screens.runs.iter().find(|run| run.plugin == plugin).map(|run| run.title.clone()).unwrap_or_default();
    let flat_only = || say("ui.screen_flat_only", &title);
    let plane = screen.body.body.planar_face(screen.face).ok_or_else(flat_only)?;
    let n = plane.normal();
    let normal = affine::directed_unit([n.x, n.y, n.z]).ok_or_else(flat_only)?;
    let [right, up] = [[0.0, 0.0, 1.0], [0.0, 1.0, 0.0]].into_iter().find_map(|up| affine::frame_axes(normal, up).ok()).ok_or_else(flat_only)?;
    let origin = [plane.origin.x, plane.origin.y, plane.origin.z];
    let (mut u0, mut u1, mut v0, mut v1) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
    for point in screen.body.body.face_edge_polylines(screen.face).into_iter().flatten() {
        let point = [point.x, point.y, point.z];
        let (u, v) = (affine::distance_along(origin, right, point), affine::distance_along(origin, up, point));
        (u0, u1, v0, v1) = (u0.min(u), u1.max(u), v0.min(v), v1.max(v));
    }
    let (w, h) = (u1 - u0, v1 - v0);
    if !(w > 0.0 && h > 0.0 && w.is_finite() && h.is_finite()) {
        return Err(flat_only());
    }
    let aspect = f64::from(aspect.max(1e-3));
    let (width, height) = if w / h > aspect { (h * aspect, h) } else { (w, w / aspect) };
    let lift = (w.max(h) * 1e-3).max(1e-3);
    let (cu, cv) = ((u0 + u1) / 2.0, (v0 + v1) / 2.0);
    let at = |su: f64, sv: f64| {
        let (u, v) = (cu + su * width / 2.0, cv + sv * height / 2.0);
        let p: [f64; 3] = std::array::from_fn(|k| origin[k] + right[k] * u + up[k] * v + normal[k] * lift);
        p.map(|c| c as f32)
    };
    Ok([at(-1.0, -1.0), at(1.0, -1.0), at(1.0, 1.0), at(-1.0, 1.0)])
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    fn app() -> crate::SolveApp {
        let mut app = crate::SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        app.run("solid.box", json!({"length": 40, "width": 20, "height": 15, "corner": [0, 0, 0], "body_name": "Cabinet"})).unwrap();
        app
    }

    /// The screen sits upright on the face's bounds in its own shape, letterboxed, facing out.
    #[test]
    fn a_screen_is_upright_and_letterboxed_on_its_flat_face() {
        let mut app = app();
        app.run("plugin.screen", json!({"plugin": "arcade", "body": "Cabinet", "point": [20, 0, 7]})).unwrap();
        // The front is 40 x 15; a 4:3 screen is 20 x 15 in its middle, a hair in front (-Y).
        let [bl, br, tr, tl] = super::corners(&app, "arcade", 4.0 / 3.0).unwrap();
        let near = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.1);
        assert!(near(bl, [10.0, 0.0, 0.0]) && near(br, [30.0, 0.0, 0.0]), "{bl:?} {br:?}");
        assert!(near(tr, [30.0, 0.0, 15.0]) && near(tl, [10.0, 0.0, 15.0]), "{tr:?} {tl:?}");
        assert!(bl[1] < 0.0, "in front of the face, not inside the body");
        // A wide screen on the same face fills its width instead.
        let [bl, br, tr, _] = super::corners(&app, "arcade", 4.0).unwrap();
        assert!(near(bl, [0.0, 0.0, 2.5]) && near(br, [40.0, 0.0, 2.5]) && near(tr, [40.0, 0.0, 12.5]), "{bl:?} {br:?} {tr:?}");
    }

    #[test]
    fn a_screen_whose_face_is_gone_says_so() {
        let mut app = app();
        assert!(super::corners(&app, "arcade", 1.0).is_err(), "no face marked");
        app.run("plugin.screen", json!({"plugin": "arcade", "body": "Cabinet", "point": [20, 0, 7]})).unwrap();
        let feature = app.session.doc.features.last().map(|f| f.id).unwrap();
        app.run("timeline.delete", json!({"feature": feature.to_string()})).unwrap();
        assert!(super::corners(&app, "arcade", 1.0).is_err());
    }

    #[test]
    fn keys_are_named_as_the_web_names_them() {
        assert_eq!(super::code(egui::Key::W), Some("KeyW"));
        assert_eq!(super::code(egui::Key::ArrowUp), Some("ArrowUp"));
        assert_eq!(super::code(egui::Key::Num1), Some("Digit1"));
        assert_eq!(super::code(egui::Key::Escape), None, "Escape stays the app's");
    }
}
