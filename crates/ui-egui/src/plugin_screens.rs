//! Live plugin screens (`screen@0.1`): a plugin draws frames, and the app shows them on a face of
//! the model, upright and in the plugin's shape, in the 3D view and the Render workspace.
//!
//! The face is part of the design (`plugin.screen`, by its persistent name), so it is found again
//! after edits and when the design opens. The plugin runs on a worker thread of its own, never on
//! the window's thread: the worker ticks it at its rate while its face is drawn, and the view shows
//! the last frame it finished. While the screen has the keys, every key goes to it; Escape takes
//! them back and pauses it, and so does a click on empty space.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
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
    /// Set when the window drops the screen: the worker's running call stops at once, however
    /// long it has run (a tick has no time limit).
    stop: Arc<AtomicBool>,
}

/// A screen not drawn for this long is paused.
const HIDDEN_MS: u64 = 300;

enum Msg {
    Input(Input),
    Pause(bool),
}

/// A screen's shader and the GPU it draws with. Plugin shaders are desktop only: on the web a
/// screen never has one.
#[cfg(not(target_arch = "wasm32"))]
type Effect = crate::plugin_screen_shader::Effect;
#[cfg(not(target_arch = "wasm32"))]
type Gpu = egui_wgpu::RenderState;
#[cfg(target_arch = "wasm32")]
pub(crate) enum Effect {}
#[cfg(target_arch = "wasm32")]
type Gpu = ();

/// The window's GPU, for screen shaders.
#[cfg(not(target_arch = "wasm32"))]
fn gpu(app: &SolveApp) -> Option<Gpu> {
    app.plugin_shaders.render_state().cloned()
}

#[cfg(target_arch = "wasm32")]
fn gpu(_: &SolveApp) -> Option<Gpu> {
    None
}

/// Versions of frames and pictures: each new one has the next.
#[cfg(not(target_arch = "wasm32"))]
static VERSION: AtomicU64 = AtomicU64::new(1);

/// One running screen.
pub(crate) struct Run {
    plugin: String,
    title: String,
    aspect: f32,
    /// Its shader, which draws the picture shown from each frame (or alone), and its key
    /// (`plugin/shader`); none: the frames are shown as they are.
    effect: Option<(String, Effect)>,
    /// No frames: its shader draws it alone, and it never takes the keys.
    shader_only: bool,
    /// The size of its shader's picture and the rate it is drawn at.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    picture_size: [u32; 2],
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    rate: u32,
    /// The shader's last picture.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    picture: Option<Frame>,
    /// Seconds it has been shown and not paused (the shader's `sc.time`), and when that was last counted.
    run_time: f64,
    counted_at: Option<f64>,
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
    /// The last frame cut into a curved screen's tiles: its version and each tile's pixels.
    tiles: Option<(u64, Vec<([u32; 2], Arc<Vec<u8>>)>)>,
}

impl Drop for Run {
    /// The worker ends with the run, even in the middle of a tick that never returns.
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
    }
}

/// Where a screen goes on its face: tiles of the picture, each with its corners (bottom left,
/// bottom right, top right, top left) and the part of the picture it shows (`[x0, y0, x1, y1]`,
/// 0 to 1 from the top left). A flat face has one tile, the whole picture.
#[derive(Clone)]
struct Placement {
    tiles: Vec<([[f32; 3]; 4], [f64; 4])>,
    /// The picture's rectangle on the plane it is laid out on: top left, across and down (mm).
    plane: [[f64; 3]; 3],
}

/// Tiles across and down a curved screen: enough that a gently curved face looks smooth.
const CURVED_TILES: [usize; 2] = [12, 9];

/// The running screens, one per plugin, and where each face was last found.
#[derive(Default)]
pub(crate) struct State {
    runs: Vec<Run>,
    /// (design revision, plugin) → where the screen's pieces go, or why there are none.
    placed: Vec<((u64, String), Result<Placement, String>)>,
    /// The window's context, from the last frame: a worker asks it to draw again.
    ctx: Option<egui::Context>,
    /// Whether the window had the focus last frame: a screen gives the keys back when it loses it.
    window_focused: bool,
    /// A click landed on a screen: the face the view selected with it is let go next frame, so
    /// the keys go to the screen and not to a tool acting on the selection.
    deselect: bool,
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

/// `plugin.screen_run` in the app (its reply `v` is the checked request): play, pause or stop.
pub(crate) fn run_command(app: &mut SolveApp, v: &serde_json::Value) {
    let Some(id) = v.get("plugin").and_then(serde_json::Value::as_str).map(str::to_owned) else { return };
    match v.get("action").and_then(serde_json::Value::as_str) {
        Some("play") => {
            crate::plugin_menu::ensure_listed(app);
            let Some(plugin) = app.plugin_menu.listed.iter().find(|p| p.id == id && crate::plugins::enabled(app, &p.id)).cloned() else {
                return;
            };
            let Some(spec) = plugin.screen.clone() else { return };
            let ctx = app.plugin_screens.ctx.clone().unwrap_or_default();
            // The face plugin.screen marked, not the selection.
            let selection = std::mem::take(&mut app.session.selection);
            play(app, &ctx, &plugin, &spec, None);
            if app.session.selection.is_empty() {
                app.session.selection = selection;
            }
        }
        Some("pause") => {
            if let Some(run) = app.plugin_screens.runs.iter_mut().find(|run| run.plugin == id) {
                set_focus(run, false);
            }
        }
        Some("stop") => stop(app, &id, true),
        _ => {}
    }
}

/// `{title} on Face`: the one selected face becomes the plugin's screen, and the screen starts or
/// goes on with the keys. With nothing selected it goes on on the face it already has.
fn play(app: &mut SolveApp, ctx: &egui::Context, plugin: &crate::plugins::Plugin, spec: &ScreenSpec, file: Option<std::path::PathBuf>) {
    let picked = match app.session.selection.as_slice() {
        [Sel::Face { body, point, index, .. }] => Some((body.clone(), *point, *index)),
        _ => None,
    };
    // The face it already has: it goes on as it is, with no edit to the design.
    let same = picked.as_ref().is_some_and(|(body, _, index)| marks(app, &plugin.id, body, *index));
    if let Some((body, point, _)) = picked.filter(|_| !same) {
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
    if same {
        app.session.selection.clear();
    }
    if resume(app, &plugin.id) {
    } else if let Err(error) = start(app, ctx, plugin, spec, file) {
        app.set_status(solidcraft_ui_text::format("ui.screen_failed", &[("title", &spec.title), ("error", &error)]), true);
        return;
    }
    // A screen its shader draws alone takes no keys.
    if plugin.screen_frames {
        app.set_status(say("ui.screen_keys", &spec.title), false);
    }
}

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
fn start(
    app: &mut SolveApp,
    ctx: &egui::Context,
    plugin: &crate::plugins::Plugin,
    spec: &ScreenSpec,
    file: Option<std::path::PathBuf>,
) -> Result<(), String> {
    // A screen may be any size, but no larger than what this graphics card can hold as one
    // picture: refused here with a message, rather than failing on the card.
    let picture = spec.picture_size();
    let card = app.plugin_shaders.render_state().map_or(u32::MAX, |rs| rs.device.limits().max_texture_dimension_2d);
    let window = u32::try_from(ctx.input(|i| i.max_texture_side)).unwrap_or(u32::MAX);
    let largest = card.min(window);
    if [spec.width, spec.height, picture[0], picture[1]].into_iter().any(|side| side > largest) {
        let size = format!("{}×{}", picture[0].max(spec.width), picture[1].max(spec.height));
        return Err(solidcraft_ui_text::format("ui.screen_too_large", &[("title", &spec.title), ("size", &size), ("max", &largest.to_string())]));
    }
    let shared = Arc::new(Shared::default());
    shared.shown_at.store(clock_ms(), Ordering::Relaxed);
    let (tx, rx) = mpsc::channel();
    let rate = spec.rate_hz.max(1);
    // The shader is checked and built before anything runs: one it can't draw is said at once.
    let effect = match (&spec.shader, app.plugin_shaders.render_state()) {
        (Some(shader), Some(rs)) => {
            let effect = crate::plugin_screen_shader::load(ctx, rs, plugin.path.clone(), &plugin.id, shader);
            Some((format!("{}/{shader}", plugin.id), effect))
        }
        (Some(_), None) if !plugin.screen_frames => return Err(solidcraft_ui_text::format("ui.screen_shader_no_gpu", &[])),
        _ => None,
    };
    if plugin.screen_frames {
        let package = solidcraft_engine::plugin::open_screen(&app.session, &plugin.path, &plugin.approval).map_err(|e| e.to_string())?;
        let options = solidcraft_engine::plugin::RuntimeOptions::default();
        let stack = solidcraft_engine::plugin::screen_thread_stack_bytes(&package.manifest, options).map_err(|e| e.to_string())?;
        let worker = Arc::clone(&shared);
        let repaint = ctx.clone();
        std::thread::Builder::new()
            .name(format!("plugin-screen-{}", plugin.id))
            .stack_size(stack)
            .spawn(move || run_worker(package, file, rate, &worker, &rx, &repaint))
            .map_err(|e| e.to_string())?;
    } else {
        drop(rx);
    }
    let mut run = Run {
        plugin: plugin.id.clone(),
        title: spec.title.clone(),
        aspect: spec.display_aspect(),
        effect,
        shader_only: !plugin.screen_frames,
        picture_size: spec.picture_size(),
        rate,
        picture: None,
        run_time: 0.0,
        counted_at: None,
        shared,
        tx,
        focused: false,
        paused: false,
        held: BTreeSet::new(),
        modifiers: egui::Modifiers::default(),
        said_lost: false,
        tiles: None,
    };
    if !run.shader_only {
        set_focus(&mut run, true);
    }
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
    let fail = |error: String| {
        if let Ok(mut slot) = shared.error.lock() {
            *slot = Some(error);
        }
        repaint.request_repaint();
    };
    let started = solidcraft_engine::plugin::ScreenSession::start(
        &package.manifest,
        &package.component,
        file.as_deref(),
        Default::default(),
        shared.stop.clone(),
    );
    let mut session = match started {
        Ok(session) => session,
        Err(_) if shared.stop.load(Ordering::Acquire) => return,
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
            Err(_) if shared.stop.load(Ordering::Acquire) => return,
            Err(error) => return fail(error.to_string()),
        }
        input.clear();
    }
}

/// Whether `plugin`'s screen is on face `index` of `body` already.
fn marks(app: &SolveApp, plugin: &str, body: &str, index: usize) -> bool {
    let world = crate::open_meshing::session_world(&app.session);
    let Some(Ok(screen)) = app.session.doc.plugin_screen(&world, plugin) else { return false };
    screen.face == index && world.body(body).is_some_and(|picked| std::ptr::eq(picked, screen.body))
}

/// Give a paused screen the keys back: it goes on from where it was, with the same plugin
/// instance (nothing restarts). Whether `plugin` has a running screen.
fn resume(app: &mut SolveApp, plugin: &str) -> bool {
    let Some(run) = app.plugin_screens.runs.iter_mut().find(|run| run.plugin == plugin) else { return false };
    run.said_lost = false;
    if !run.shader_only {
        set_focus(run, true);
    }
    true
}

/// The running screen whose picture is under `pos` in the 3D view, as last laid out.
fn screen_at(app: &SolveApp, pos: egui::Pos2) -> Option<String> {
    let rect = app.viewport.rect.filter(|rect| rect.contains(pos))?;
    let proj = crate::viewport::projection(app, rect);
    let revision = app.session.revision;
    app.plugin_screens.placed.iter().filter(|((r, _), _)| *r == revision).find_map(|((_, plugin), placed)| {
        let placement = placed.as_ref().ok()?;
        let hit = placement.tiles.iter().any(|(corners, _)| {
            let quad: Option<Vec<egui::Pos2>> = corners.iter().map(|c| proj.to_screen([c[0], c[1], c[2]].map(f64::from).into())).collect();
            quad.is_some_and(|quad| inside(&quad, pos))
        });
        (hit && app.plugin_screens.runs.iter().any(|run| run.plugin == *plugin)).then(|| plugin.clone())
    })
}

/// Whether `p` is inside the convex polygon `quad` (either winding).
fn inside(quad: &[egui::Pos2], p: egui::Pos2) -> bool {
    let sides: Vec<f32> = quad.iter().zip(quad.iter().cycle().skip(1)).map(|(a, b)| (*b - *a).x * (p - *a).y - (*b - *a).y * (p - *a).x).collect();
    sides.iter().all(|s| *s >= 0.0) || sides.iter().all(|s| *s <= 0.0)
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

/// Each frame, before shortcuts: a screen with the keys takes every key; Escape, a click anywhere
/// but on it, or the window going to the background takes them back and pauses it. Pausing only
/// pauses: the plugin keeps its state, and a click on the screen (or *title* on Face) goes on
/// from there. A screen whose plugin failed stops and says why.
pub(crate) fn tick(app: &mut SolveApp, ctx: &egui::Context, fresh_input: bool) {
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
    // The window going to the background lets the keys go, as Escape does. A window that never
    // had the focus (a test, a remote session) keeps playing.
    let window_focused = ctx.input(|i| i.focused);
    let blurred = std::mem::replace(&mut app.plugin_screens.window_focused, window_focused) && !window_focused;
    if !fresh_input {
        if blurred && let Some(run) = app.plugin_screens.runs.iter_mut().find(|run| run.focused) {
            set_focus(run, false);
            let title = run.title.clone();
            app.set_status(say("ui.screen_paused_resume", &title), false);
        }
        return;
    }
    if std::mem::take(&mut app.plugin_screens.deselect) && matches!(app.session.selection.as_slice(), [Sel::Face { .. }]) {
        app.session.selection.clear();
    }
    // A click on a screen's picture is the screen's: a paused one gets the keys back and goes on.
    let click = ctx.input(|i| if i.pointer.primary_clicked() { i.pointer.interact_pos() } else { None });
    let clicked_screen = click.and_then(|pos| screen_at(app, pos));
    if clicked_screen.is_some() {
        app.plugin_screens.deselect = true;
    }
    let Some(at) = app.plugin_screens.runs.iter().position(|run| run.focused) else {
        if let Some(plugin) = clicked_screen
            && let Some(run) = app.plugin_screens.runs.iter().find(|run| run.plugin == plugin && !run.shader_only)
        {
            let title = run.title.clone();
            resume(app, &plugin);
            app.set_status(say("ui.screen_keys", &title), false);
        }
        return;
    };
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
    // A click anywhere but on this screen takes the keys back.
    let clicked = click.is_some() && clicked_screen.as_deref() != Some(app.plugin_screens.runs[at].plugin.as_str());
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
    if release || clicked || blurred {
        set_focus(run, false);
        let title = run.title.clone();
        app.set_status(say("ui.screen_paused_resume", &title), false);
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
        if !app.session.screen_pictures.is_empty() {
            app.session.screen_pictures = Arc::default();
        }
        return Vec::new();
    }
    let revision = app.session.revision;
    let mut images = Vec::new();
    let mut lost = Vec::new();
    let mut failed = Vec::new();
    let rs = gpu(app);
    let ctx = app.plugin_screens.ctx.clone();
    let settings =
        if app.plugin_screens.runs.iter().any(|run| run.effect.is_some()) { app.preferences.shader_settings.clone() } else { Default::default() };
    let runs: Vec<(String, f32)> = app.plugin_screens.runs.iter().map(|run| (run.plugin.clone(), run.aspect)).collect();
    let mut pictures = Vec::new();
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
            Ok(placement) => {
                run.shared.shown_at.store(clock_ms(), Ordering::Relaxed);
                let Some(frame) = shown_frame(run, rs.as_ref(), ctx.as_ref(), &settings, &mut failed) else { continue };
                pictures.push(solidcraft_engine::render_screens::ScreenPicture {
                    plugin: plugin.clone(),
                    size: frame.size,
                    rgba: frame.rgba.clone(),
                    tiles: placement.tiles.iter().map(|(corners, _)| *corners).collect(),
                    plane: placement.plane,
                });
                if let [(corners, _)] = placement.tiles.as_slice() {
                    let (version, size, rgba, corners) = (frame.version, frame.size, frame.rgba, *corners);
                    images.push(GpuImage {
                        id: image_id(&plugin),
                        version,
                        size,
                        rgba,
                        corners,
                        opacity: 1.0,
                        region: None,
                        moved_by: Vec::new(),
                        tiled: false,
                    });
                    continue;
                }
                if run.tiles.as_ref().is_none_or(|(version, cut)| *version != frame.version || cut.len() != placement.tiles.len()) {
                    let cut = placement.tiles.iter().map(|(_, part)| cut_tile(&frame, *part)).collect();
                    run.tiles = Some((frame.version, cut));
                }
                if let Some((_, cut)) = &run.tiles {
                    for (k, ((corners, _), (size, rgba))) in placement.tiles.iter().zip(cut).enumerate() {
                        let id = image_id(&plugin) ^ (k as u64 + 1);
                        images.push(GpuImage {
                            id,
                            version: frame.version,
                            size: *size,
                            rgba: rgba.clone(),
                            corners: *corners,
                            opacity: 1.0,
                            region: None,
                            moved_by: Vec::new(),
                            tiled: false,
                        });
                    }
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
    // Ray-traced renders show what the screens show now.
    app.session.screen_pictures = Arc::new(pictures);
    for (plugin, message, stop) in failed {
        if stop {
            app.plugin_screens.runs.retain(|run| run.plugin != plugin);
        }
        app.set_status(message, true);
    }
    images
}

/// What a screen shows now: its shader's picture, else its latest frame. Each call drives the
/// shader: a new frame, new settings or (an animated shader) the next step at the screen's rate
/// draws the picture again. A shader that can't be drawn leaves the frames as they are, or stops a
/// screen that has none (`failed`: plugin, message, stop).
fn shown_frame(
    run: &mut Run,
    rs: Option<&Gpu>,
    ctx: Option<&egui::Context>,
    settings: &std::collections::BTreeMap<String, f32>,
    failed: &mut Vec<(String, String, bool)>,
) -> Option<Frame> {
    let raw = run.shared.frame.lock().ok().and_then(|f| f.clone());
    let now = ctx.map_or(0.0, |ctx| ctx.input(|i| i.time));
    if let Some(at) = run.counted_at
        && !run.paused
    {
        // A screen not drawn for a while (another workspace) doesn't count that time.
        run.run_time += (now - at).clamp(0.0, 0.1);
    }
    run.counted_at = Some(now);
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (rs, settings, failed);
        if run.shader_only { None } else { raw }
    }
    #[cfg(not(target_arch = "wasm32"))]
    shaded(run, raw, rs, ctx, settings, failed)
}

/// [`shown_frame`] for a screen that may have a shader: it draws, and the picture is shown.
#[cfg(not(target_arch = "wasm32"))]
fn shaded(
    run: &mut Run,
    raw: Option<Frame>,
    rs: Option<&Gpu>,
    ctx: Option<&egui::Context>,
    settings: &std::collections::BTreeMap<String, f32>,
    failed: &mut Vec<(String, String, bool)>,
) -> Option<Frame> {
    let (Some((key, effect)), Some(rs)) = (run.effect.as_mut(), rs) else {
        return if run.shader_only { None } else { raw };
    };
    if let Err(error) = effect.poll(rs, key, run.picture_size) {
        let message = if run.shader_only {
            solidcraft_ui_text::format("ui.screen_failed", &[("title", &run.title), ("error", &error)])
        } else {
            solidcraft_ui_text::format("ui.screen_shader_failed", &[("title", &run.title), ("error", &error)])
        };
        log::warn!("{message}");
        failed.push((run.plugin.clone(), message, run.shader_only));
    }
    match effect {
        Effect::Ready(ready) => {
            let input = raw.as_ref().map(|f| (f.version, f.size, f.rgba.as_slice()));
            if (run.shader_only || input.is_some())
                && let Some((size, rgba)) = ready.step(rs, input, run.run_time, run.rate, settings)
            {
                run.picture = Some(Frame { version: VERSION.fetch_add(1, Ordering::Relaxed), size, rgba: Arc::new(rgba) });
            }
            if let Some(ctx) = ctx {
                if ready.in_flight() {
                    ctx.request_repaint();
                } else if ready.animated() && !run.paused {
                    ctx.request_repaint_after(std::time::Duration::from_secs_f64(1.0 / f64::from(run.rate.max(1))));
                }
            }
            run.picture.clone().or(if run.shader_only { None } else { raw })
        }
        Effect::Loading(_) | Effect::Failed => {
            if run.shader_only {
                None
            } else {
                raw
            }
        }
    }
}

/// An image id no canvas has: canvases count up from 1.
fn image_id(plugin: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in plugin.bytes() {
        hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
    }
    hash | (1 << 63)
}

/// The pixels of part `[x0, y0, x1, y1]` (0 to 1 from the top left) of `frame`, one pixel more
/// on each inner side so neighbouring tiles meet without a seam.
fn cut_tile(frame: &Frame, [x0, y0, x1, y1]: [f64; 4]) -> ([u32; 2], Arc<Vec<u8>>) {
    let [w, h] = frame.size.map(|n| n as usize);
    let px = |f: f64, n: usize| ((f * n as f64).round() as usize).min(n);
    let (a, b) = (px(x0, w).saturating_sub(1), (px(x1, w) + 1).min(w));
    let (c, d) = (px(y0, h).saturating_sub(1), (px(y1, h) + 1).min(h));
    let (a, c) = (a.min(b.saturating_sub(1)), c.min(d.saturating_sub(1)));
    let mut out = Vec::with_capacity((b - a) * (d - c) * 4);
    for row in c..d {
        out.extend_from_slice(frame.rgba.get((row * w + a) * 4..(row * w + b) * 4).unwrap_or_default());
    }
    ([(b - a) as u32, (d - c) as u32], Arc::new(out))
}

/// Where plugin `plugin`'s screen goes on its face: the largest rectangle of the screen's shape on
/// the face's bounds, upright (its top towards the world's +Z, or +Y on a face that looks up or
/// down), a hair in front of the face. On a flat face it is one quad. On a curved face the
/// rectangle is laid out on the plane square to the face's normal at its middle and each tile
/// corner is carried onto the face along that normal, so the picture follows the face. Frames,
/// reaches, normals and the points on the face are the kernel's; this only picks the box.
fn corners(app: &SolveApp, plugin: &str, aspect: f32) -> Result<Placement, String> {
    use solidcraft_kernel::affine;
    let world = crate::open_meshing::session_world(&app.session);
    let screen = match app.session.doc.plugin_screen(&world, plugin) {
        Some(Ok(screen)) => screen,
        Some(Err(e)) => return Err(e.to_string()),
        None => return Err("no face is marked".into()),
    };
    let title = app.plugin_screens.runs.iter().find(|run| run.plugin == plugin).map(|run| run.title.clone()).unwrap_or_default();
    let unplaced = || say("ui.screen_unplaced", &title);
    let body = &screen.body.body;
    let face = screen.face;
    let flat = body.planar_face(face);
    let (origin, normal) = match flat {
        Some(plane) => {
            let n = plane.normal();
            ([plane.origin.x, plane.origin.y, plane.origin.z], [n.x, n.y, n.z])
        }
        None => {
            let spot = solidcraft_engine::doc::naming::face_spot(screen.body, face).ok_or_else(unplaced)?.point;
            let n = body.face_normal_at(face, spot).ok().flatten().ok_or_else(unplaced)?;
            ([spot.x, spot.y, spot.z], [n.x, n.y, n.z])
        }
    };
    let normal = affine::directed_unit(normal).ok_or_else(unplaced)?;
    let [right, up] = [[0.0, 0.0, 1.0], [0.0, 1.0, 0.0]].into_iter().find_map(|up| affine::frame_axes(normal, up).ok()).ok_or_else(unplaced)?;
    let (mut u0, mut u1, mut v0, mut v1) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
    for point in body.face_edge_polylines(face).into_iter().flatten() {
        let point = [point.x, point.y, point.z];
        let (u, v) = (affine::distance_along(origin, right, point), affine::distance_along(origin, up, point));
        (u0, u1, v0, v1) = (u0.min(u), u1.max(u), v0.min(v), v1.max(v));
    }
    let (w, h) = (u1 - u0, v1 - v0);
    if !(w > 0.0 && h > 0.0 && w.is_finite() && h.is_finite()) {
        return Err(unplaced());
    }
    let aspect = f64::from(aspect.max(1e-3));
    let (width, height) = if w / h > aspect { (h * aspect, h) } else { (w, w / aspect) };
    let lift = (w.max(h) * 1e-3).max(1e-3);
    let (cu, cv) = ((u0 + u1) / 2.0, (v0 + v1) / 2.0);
    // The point of the screen at (s, t), each 0 to 1 from its bottom left, on the face.
    let at = |s: f64, t: f64| -> Option<[f32; 3]> {
        let (u, v) = (cu + (s - 0.5) * width, cv + (t - 0.5) * height);
        let on_plane: [f64; 3] = std::array::from_fn(|k| origin[k] + right[k] * u + up[k] * v);
        let (point, out) = if flat.is_some() {
            (on_plane, normal)
        } else {
            let hit = body.face_line_hit(face, on_plane.into(), normal.into()).ok().flatten()?;
            let n = body.face_normal_at(face, hit).ok().flatten().unwrap_or(normal.into());
            ([hit.x, hit.y, hit.z], affine::directed_unit([n.x, n.y, n.z])?)
        };
        Some(std::array::from_fn(|k| (point[k] + out[k] * lift) as f32))
    };
    let [nx, ny] = if flat.is_some() { [1, 1] } else { CURVED_TILES };
    let mut grid = Vec::with_capacity((nx + 1) * (ny + 1));
    for j in 0..=ny {
        for i in 0..=nx {
            grid.push(at(i as f64 / nx as f64, j as f64 / ny as f64).ok_or_else(unplaced)?);
        }
    }
    let corner = |i: usize, j: usize| grid[j * (nx + 1) + i];
    let mut tiles = Vec::with_capacity(nx * ny);
    for j in 0..ny {
        for i in 0..nx {
            let corners = [corner(i, j), corner(i + 1, j), corner(i + 1, j + 1), corner(i, j + 1)];
            // Picture rows run top to bottom; tile rows bottom to top.
            let part = [i as f64 / nx as f64, 1.0 - (j + 1) as f64 / ny as f64, (i + 1) as f64 / nx as f64, 1.0 - j as f64 / ny as f64];
            tiles.push((corners, part));
        }
    }
    let top_left: [f64; 3] = std::array::from_fn(|k| origin[k] + right[k] * (cu - width / 2.0) + up[k] * (cv + height / 2.0));
    let plane = [top_left, right.map(|c| c * width), up.map(|c| -c * height)];
    Ok(Placement { tiles, plane })
}

#[cfg(test)]
mod tests {
    use cad_geom::det::DetMath;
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
        let [bl, br, tr, tl] = super::corners(&app, "arcade", 4.0 / 3.0).unwrap().tiles[0].0;
        let near = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.1);
        assert!(near(bl, [10.0, 0.0, 0.0]) && near(br, [30.0, 0.0, 0.0]), "{bl:?} {br:?}");
        assert!(near(tr, [30.0, 0.0, 15.0]) && near(tl, [10.0, 0.0, 15.0]), "{tr:?} {tl:?}");
        assert!(bl[1] < 0.0, "in front of the face, not inside the body");
        // A wide screen on the same face fills its width instead.
        let [bl, br, tr, _] = super::corners(&app, "arcade", 4.0).unwrap().tiles[0].0;
        assert!(near(bl, [0.0, 0.0, 2.5]) && near(br, [40.0, 0.0, 2.5]) && near(tr, [40.0, 0.0, 12.5]), "{bl:?} {br:?} {tr:?}");
    }

    /// On a curved face the picture is laid out in tiles whose corners all lie on the face (a hair
    /// in front of it), so it follows the curve.
    #[test]
    fn a_screen_on_a_curved_face_follows_it() {
        let mut app = crate::SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        app.run("solid.cylinder", json!({"radius": 50, "height": 100, "base": [0, 0, 0], "body_name": "Drum"})).unwrap();
        app.run("plugin.screen", json!({"plugin": "arcade", "body": "Drum", "point": [50, 0, 50]})).unwrap();
        let placement = super::corners(&app, "arcade", 4.0 / 3.0).unwrap();
        assert_eq!(placement.tiles.len(), super::CURVED_TILES[0] * super::CURVED_TILES[1]);
        for (corners, _) in &placement.tiles {
            for [x, y, _] in corners {
                let r = x.det_hypot(*y);
                assert!((50.0..50.5).contains(&r), "a corner {r} mm from the axis, not on the side");
            }
        }
        // The tiles cover the whole picture once, from its top left to its bottom right.
        let area: f64 = placement.tiles.iter().map(|(_, [x0, y0, x1, y1])| (x1 - x0) * (y1 - y0)).sum();
        assert!((area - 1.0).abs() < 1e-9);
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

    /// The docs' Plasma example is a screen its shader draws alone, and the shader compiles.
    #[test]
    fn the_plasma_example_is_a_screen_drawn_by_its_shader() {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/plugin-examples/plasma");
        let folder = folder.to_string_lossy().into_owned();
        let manifest = crate::plugin_shaders::manifest(&folder).unwrap();
        let spec = manifest.screen.as_ref().unwrap();
        assert!(manifest.runtime.is_none());
        assert_eq!((spec.shader.as_deref(), spec.picture_size()), (Some("plasma"), [320, 240]));
        let loaded = crate::plugin_shaders::load(folder, "plasma/plasma".into(), Default::default(), 8192).unwrap();
        assert_eq!(loaded.kind, solidcraft_engine::plugin::shader::ShaderKind::Screen);
        assert!(loaded.wgsl.contains("sc_frame_texture"));
    }

    /// A running screen with no worker behind it: its messages land in the receiver returned.
    fn run(app: &mut crate::SolveApp, plugin: &str) -> std::sync::mpsc::Receiver<super::Msg> {
        let (tx, rx) = std::sync::mpsc::channel();
        let shared = std::sync::Arc::new(super::Shared::default());
        if let Ok(mut frame) = shared.frame.lock() {
            *frame = Some(super::Frame { version: 7, size: [1, 1], rgba: std::sync::Arc::new(vec![1, 2, 3, 255]) });
        }
        let mut run = super::Run {
            plugin: plugin.into(),
            title: "Arcade".into(),
            aspect: 1.0,
            effect: None,
            shader_only: false,
            picture_size: [1, 1],
            rate: 30,
            picture: None,
            run_time: 0.0,
            counted_at: None,
            shared,
            tx,
            focused: false,
            paused: false,
            held: Default::default(),
            modifiers: Default::default(),
            said_lost: false,
            tiles: None,
        };
        super::set_focus(&mut run, true);
        app.plugin_screens.runs.push(run);
        rx
    }

    /// Clicking out only pauses: resuming goes on with the same run, its plugin instance and its
    /// last frame; nothing starts again.
    #[test]
    fn a_paused_screen_goes_on_where_it_was() {
        let mut app = app();
        let rx = run(&mut app, "arcade");
        let shared = std::sync::Arc::clone(&app.plugin_screens.runs[0].shared);
        // Held keys are let go, then it pauses.
        app.plugin_screens.runs[0].held.insert("KeyW");
        super::set_focus(&mut app.plugin_screens.runs[0], false);
        assert!(app.plugin_screens.runs[0].paused && !app.plugin_screens.runs[0].focused);
        assert!(super::resume(&mut app, "arcade"), "a running screen goes on");
        assert!(!super::resume(&mut app, "other"), "no screen, nothing to go on with");
        let run = &app.plugin_screens.runs[0];
        assert_eq!(app.plugin_screens.runs.len(), 1);
        assert!(run.focused && !run.paused);
        assert!(std::sync::Arc::ptr_eq(&run.shared, &shared), "the same run, not a new one");
        assert_eq!(run.shared.frame.lock().unwrap().as_ref().map(|f| f.version), Some(7), "its frame counter is kept");
        let sent: Vec<String> = rx
            .try_iter()
            .map(|m| match m {
                super::Msg::Input(input) => format!("{input:?}"),
                super::Msg::Pause(p) => format!("Pause({p})"),
            })
            .collect();
        assert_eq!(
            sent,
            ["Focus(true)", "Pause(false)", "KeyUp(\"KeyW\")", "Focus(false)", "Pause(true)", "Focus(true)", "Pause(false)"],
            "pausing and going on are messages to the same worker"
        );
    }

    /// Choosing *title* on Face with its own face selected goes on without an edit to the design.
    #[test]
    fn play_on_its_own_face_makes_no_edit() {
        let mut app = app();
        app.run("plugin.screen", json!({"plugin": "arcade", "body": "Cabinet", "point": [20, 0, 7]})).unwrap();
        let index = solidcraft_engine::doc::appearance::face_index_at(
            crate::open_meshing::session_world(&app.session).body("Cabinet").unwrap(),
            [20.0, 0.0, 7.0].into(),
        )
        .unwrap();
        assert!(super::marks(&app, "arcade", "Cabinet", index));
        assert!(!super::marks(&app, "arcade", "Cabinet", index + 1));
        assert!(!super::marks(&app, "other", "Cabinet", index));
    }

    #[test]
    fn a_point_is_inside_a_quad_either_way_round() {
        let quad = [egui::pos2(0.0, 0.0), egui::pos2(10.0, 0.0), egui::pos2(10.0, 5.0), egui::pos2(0.0, 5.0)];
        assert!(super::inside(&quad, egui::pos2(5.0, 2.0)));
        assert!(!super::inside(&quad, egui::pos2(11.0, 2.0)));
        let mut reversed = quad;
        reversed.reverse();
        assert!(super::inside(&reversed, egui::pos2(5.0, 2.0)));
    }

    #[test]
    fn keys_are_named_as_the_web_names_them() {
        assert_eq!(super::code(egui::Key::W), Some("KeyW"));
        assert_eq!(super::code(egui::Key::ArrowUp), Some("ArrowUp"));
        assert_eq!(super::code(egui::Key::Num1), Some("Digit1"));
        assert_eq!(super::code(egui::Key::Escape), None, "Escape stays the app's");
    }
}
