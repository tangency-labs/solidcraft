//! User scenarios run headless: the real app (`SolveApp`) drawn frame by frame into an egui
//! context without a window, driven by the same requests as the control channel (clicks, keys,
//! drags, toolbar starts) the way a person would use it, with checks on the result.
//!
//! A scenario is a JSON list of steps:
//! - `{"start": "solid.extrude"}`: a toolbar click; `{"key": "E", "shift"?, "cmd"?, "ctrl"?, "alt"?, "pressed"?}`; `{"text": "20"}`
//! - `{"widget": "Revolute", "near"?: "Type"}`: click a dialog field, choice or button by its
//!   text (with `near`: the one in that label's row)
//! - `{"click": AT, "double"?, "shift"?, "ctrl"?, "button"?}`, `{"move": AT, "shift"?, "alt"?, "ctrl"?, "cmd"?}`,
//!   `{"hold": AT, "frames"?}` (press and hold still: Select Other),
//!   `{"drag": [AT, AT, ...], "shift"?, "ctrl"?, "steps"?, "button"?}` (through any points between, `steps` moves
//!   each) where AT is `[x, y]` (screen), `{"world": [x,y,z]}`
//!   or `{"sketch": [x,y]}` (the sketch being edited)
//! - `{"queued": "engine.execute", "params": {…}, "min_frames"?: n, "max_frames"?: n}`: a request sent the way an
//!   agent's arrive (through the app's request queue, answered between frames, so the agent
//!   cursor can act it out first); fails if the answer came in fewer than `min_frames` frames
//! - `{"call": "ui.view", "params": {…}}`: any other control request (`fail: true` expects an
//!   error)
//! - `{"panel_fixture": {"enabled": true, "preset": "docks"}}`: explicit synthetic content
//!   in the real workspace panel host; `{}` inspects and `{"enabled": false}` tears it down
//! - `{"make_image": "pic.png"}`: a picture in the scenario's folder
//! - `{"choose_file": "part.step"}`: the next Open picker returns that file of the scenario's
//!   folder (Save pickers save there)
//! - `{"shot": "name"}`: a screenshot when run in a window; headless, a render of the model
//!   into `$SOLIDCRAFT_SCENARIO_SHOTS` when that is set; `{"debug": 1}`
//!   prints the UI state (`"widgets"`: also every widget's text; `"handles"`: every published
//!   handle, browser rows as `row:<label>` and their fold arrows as `fold:<label>`)
//! - `{"camera": {"yaw": rad, "pitch": rad}}` puts the camera at an orbit; `{"view_anim": "top",
//!   "max_deg": 10}` animates to a view and fails if any frame turns the view more than that
//! - AT may also be `{"plane": "XY"}` (the middle of an origin plane's square), `{"axis": "Z"}`,
//!   `{"dimension": "d1"}`, `{"handle": "arrow"}` (a manipulator handle: see [`publish_handle`]),
//!   `{"browser": "Bodies"}` (a browser row by its label) or `{"chevron": "Bodies"}` (its fold arrow)
//! - `{"autosave": true}`: autosave into the scenario's recovery folder; `{"restart": "crash" |
//!   "close"}`: the app dies (or closes) and a new one starts on the same folders
//! - `{"script": "examples/…/x.json"}`: run a command script through the engine; `"$DIR"` in a
//!   `call` step's string parameters is the scenario's folder
//! - `{"frames": 20}`: advance up to 600 frames at the harness clock (60 Hz)
//! - `{"note": "…"}`: a comment; `{"pending": "why"}`: the scenario waits for a fix (its test
//!   is ignored)
//! - `{"expect": {…}}`: checks, see [`check`]; `{"until": {…}}` waits (frames) until they pass
//!   (`"status"` takes a substring of the status line, or null for none; the status message
//!   ages on the harness clock, so it lasts 360 frames however slowly they run)
//!
//! The same files drive the live app over the control channel for screenshots.

use cad_geom::det::DetMath;
use solidcraft_engine::geom::prelude::*;
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use serde_json::{Value, json};
use solidcraft_engine::Session;

use crate::control::{ControlRequest, Outcome, handle};
use crate::{Services, SolveApp};

// The widget registry (handles, rects and counts drawn this frame) lives in its own crate so UI
// components can publish without depending on the app; re-exported here for the scenario runner.
pub use solidcraft_ui_registry::{
    clear_handles, count_of, handle_at, handles, publish_count, publish_handle, publish_rect, publish_target, publish_target_as, rect_of, rects,
};

thread_local! {
    /// Widths a scenario's `same_width` checks remembered (by rect name).
    static WIDTHS: RefCell<Vec<(String, f32)>> = const { RefCell::new(Vec::new()) };
}

/// `v` with "$DIR" in its strings replaced by `dir`.
fn with_dir(v: Value, dir: &str) -> Value {
    match v {
        Value::String(t) => Value::String(t.replace("$DIR", dir)),
        Value::Array(a) => Value::Array(a.into_iter().map(|x| with_dir(x, dir)).collect()),
        Value::Object(o) => Value::Object(o.into_iter().map(|(k, x)| (k, with_dir(x, dir))).collect()),
        other => other,
    }
}

/// A fresh folder for one scenario's files, under the temporary folder spelled with long names
/// (a short 8.3 `TEMP` would trip the short-name refusal before the scope checks the scenarios test).
fn scratch_dir() -> PathBuf {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let d = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-scenario-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::create_dir_all(&d);
    d
}

/// Buttons pinned around a scrolling page (Preferences, a dialog, the sketch palette, the drawing
/// panel): a step clicks them where they are, without scrolling the page under them.
const PAGE_CHROME: &[&str] = &[
    "prefs:ok",
    "prefs:apply",
    "prefs:cancel",
    "prefs:search",
    "dialog:ok",
    "dialog:apply",
    "dialog:cancel",
    "sketch_palette:finish",
    "sketch_palette:cancel",
    "sketch_palette:look_at",
    "sketch_palette:slice",
    "drawing:settings:close",
    "drawing:settings:resize",
];

/// Handles drawn inside a scrolling area, by the start of their name, with the area's published
/// name: a click on one scrolled out of its area scrolls it into view first.
const SCROLLED_HANDLES: &[(&str, &str)] = &[("sketch_palette:", PALETTE_OPTIONS), ("drawing:settings:", "drawing:panel:body")];
const PALETTE_OPTIONS: &str = "sketch_palette:options";

/// The sketch palette's options area, when `at` lies in the options content scrolled out of it
/// (under its pinned footer, or above the area). A point within the scrolled-out content's height
/// above or below the visible area is taken for an option; accessibility bounds and handles are
/// not clipped, so such an option may lie outside the palette's card.
fn palette_options_hiding(at: egui::Pos2) -> Option<egui::Rect> {
    scrolled_out_of(PALETTE_OPTIONS, at)
}

/// The scrolling area published as `area` (its rect, `:scroll_y` and `:content_height`), when `at`
/// lies in the content scrolled out of it: within the scrolled-out height above or below what shows.
fn scrolled_out_of(area: &str, at: egui::Pos2) -> Option<egui::Rect> {
    rect_of(area).filter(|body| {
        let scroll = count_of(&format!("{area}:scroll_y")).unwrap_or(0.0);
        let below = count_of(&format!("{area}:content_height")).unwrap_or(0.0) - scroll - f64::from(body.height());
        let (y, top, bottom) = (f64::from(at.y), f64::from(body.top()), f64::from(body.bottom()));
        (y < top && scroll > 0.5 && y >= top - scroll) || (y > bottom && below > 0.5 && y <= bottom + below)
    })
}

fn widget_centre(n: &egui::accesskit::Node) -> Option<[f64; 2]> {
    n.bounds().filter(|b| b.x1 > b.x0 && b.y1 > b.y0).map(|b| [(b.x0 + b.x1) / 2.0, (b.y0 + b.y1) / 2.0])
}

fn widget_centres(nodes: &[(egui::accesskit::NodeId, egui::accesskit::Node)], text: &str) -> Vec<[f64; 2]> {
    let mut exact: Vec<_> = nodes
        .iter()
        .rev()
        .filter(|(_, n)| n.label() == Some(text) || n.value() == Some(text))
        .filter_map(|(_, n)| widget_centre(n).map(|at| (!n.supports_action(egui::accesskit::Action::Click), at)))
        .collect();
    if !exact.is_empty() {
        // AccessKit node order is not paint order. A tooltip can repeat its button's text;
        // prefer the click target, but retain plain labels for row and visibility lookups.
        exact.sort_by_key(|(passive, _)| *passive);
        return exact.into_iter().map(|(_, at)| at).collect();
    }
    // A menu button's label ends with its shortcut ("Save Ctrl+S").
    nodes
        .iter()
        .rev()
        .filter(|(_, n)| {
            n.role() == egui::accesskit::Role::Button && n.label().is_some_and(|l| l.strip_prefix(text).is_some_and(|r| r.starts_with(' ')))
        })
        .filter_map(|(_, n)| widget_centre(n))
        .collect()
}

fn widget_near_centres(nodes: &[(egui::accesskit::NodeId, egui::accesskit::Node)], text: &str, near: &str) -> Option<[f64; 2]> {
    // A named combo exposes its label and selected value on one node. It is the
    // exact field requested, even though its value is not to the label's right.
    if let Some(point) = nodes.iter().rev().filter(|(_, n)| n.label() == Some(near) && n.value() == Some(text)).find_map(|(_, n)| widget_centre(n)) {
        return Some(point);
    }
    let labels = widget_centres(nodes, near);
    let &[_, ly] = labels.first()?;
    // A field can carry its row's label too, and the accessibility tree's order doesn't say
    // which of the two comes first: the label is the leftmost in its row.
    let lx = labels.iter().filter(|[_, y]| (y - ly).abs() < 1.0).map(|[x, _]| *x).fold(f64::INFINITY, f64::min);
    widget_centres(nodes, text).into_iter().filter(|[x, _]| *x > lx).min_by(|a, b| {
        let d = |p: &[f64; 2]| (p[1] - ly).abs() * 4.0 + (p[0] - lx).abs();
        d(a).total_cmp(&d(b))
    })
}

/// The app in a headless egui context. The app is boxed: it is hundreds of kilobytes, and a
/// helper that returns or holds a harness would keep a copy of it in its stack frame (#21642).
pub struct Harness {
    pub app: Box<SolveApp>,
    pub ctx: egui::Context,
    /// The last frame's platform output (with its accessibility tree: dialog widgets are found
    /// by their text there).
    pub output: egui::PlatformOutput,
    /// Every URL a frame asked the platform to open, until [`Harness::take_opened`].
    pub opened: Vec<String>,
    /// How long the last frame lets the window rest before the next one.
    #[cfg(test)]
    repaint_delay: std::time::Duration,
    /// What the last frame asked the system to do with its windows, by window.
    #[cfg(test)]
    window_commands: Vec<(egui::ViewportId, egui::ViewportCommand)>,
    /// The last frame's painted shapes.
    pub shapes: Vec<egui::epaint::ClippedShape>,
    /// The last frame's `raw.events` as seen inside the pass before `end_pass` clears them.
    pub last_raw_events: Vec<egui::Event>,
    /// Every texture the frames have uploaded (the font atlas, icons), for [`Harness::picture`].
    #[cfg(test)]
    textures: std::collections::HashMap<egui::TextureId, egui::ColorImage>,
    /// Files the scenario saves and opens live here; file pickers answer from it.
    pub dir: PathBuf,
    /// The file the next Open picker returns (a `choose_file` step).
    next_file: Rc<RefCell<Option<String>>>,
    /// The app's request queue, opened by the first queued request.
    queue: Option<std::sync::mpsc::Sender<ControlRequest>>,
    time: f64,
    /// How long each frame takes, in seconds: 1/60, or more to stand for a slow window.
    pub frame_seconds: f64,
    size: egui::Vec2,
    /// The pixels per point of the screen the window is on, as the platform reports it for each
    /// screen (none: not reported, and egui takes 1).
    pub screen_scale: Option<f32>,
    /// Viewports whose native window the platform reports as open (it gives each a scale), as
    /// eframe does once the system has made one: the harness itself opens none.
    pub os_windows: Vec<egui::ViewportId>,
    /// The window does not have the platform's focus, as when a script drives the app while
    /// another window is in front.
    pub window_unfocused: bool,
    /// `window_unfocused` as the last frame had it, to tell egui when it changes.
    was_unfocused: bool,
    /// The camera as the last `camera` step left it.
    cam_mark: Option<solidcraft_viewport::Camera>,
    /// The wall clock when the harness started, in ms: the status message's clock is this plus
    /// the harness clock (see [`Harness::tick`]).
    started_ms: f64,
}

impl Default for Harness {
    fn default() -> Self {
        Harness::new()
    }
}

impl Drop for Harness {
    /// The scenario's files go with it (kept with SOLIDCRAFT_SCENARIO_KEEP set).
    fn drop(&mut self) {
        if solidcraft_engine::geom::env::var_os("SCENARIO_KEEP").is_none() {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

/// A new app as the harness runs one, at its start and after a restart: test-owned like the import
/// cache, so no frame reads the developer's own My Library folder. Boxed, as the harness holds it.
fn new_app() -> Box<SolveApp> {
    let mut app = Box::new(SolveApp::new(Session::default(), Services::default()));
    app.preferences.my_library_folder.clear();
    // Nor does a frame read the developer's own opt-out: a scenario starts with statistics as a
    // user who set nothing has them (#34469).
    #[cfg(feature = "usage-stats")]
    #[cfg(feature = "usage-stats")]
    {
        app.usage.env_off = false;
    }
    app
}

impl Harness {
    pub fn new() -> Harness {
        // Test-owned reuse store: never the developer's per-user data folder.
        solidcraft_engine::use_import_cache_dir(std::env::temp_dir().join(format!("solidcraft-scenario-imports-{}", std::process::id())));
        solidcraft_ui_text::pin_system_language();
        let mut h = Harness {
            app: new_app(),
            ctx: {
                let ctx = egui::Context::default();
                crate::fonts::setup_bundled_fonts(&ctx);
                ctx
            },
            output: Default::default(),
            opened: Vec::new(),
            #[cfg(test)]
            repaint_delay: std::time::Duration::MAX,
            #[cfg(test)]
            window_commands: Vec::new(),
            shapes: Vec::new(),
            last_raw_events: Vec::new(),
            #[cfg(test)]
            textures: std::collections::HashMap::new(),
            dir: scratch_dir(),
            next_file: Rc::new(RefCell::new(None)),
            queue: None,
            time: 0.0,
            frame_seconds: 1.0 / 60.0,
            size: egui::vec2(1600.0, 1000.0),
            screen_scale: None,
            os_windows: Vec::new(),
            window_unfocused: false,
            was_unfocused: false,
            cam_mark: None,
            started_ms: crate::now_ms(),
        };
        // In this crate's tests a plugin call's time limit reads a stopped clock, also on the worker
        // that runs a listener: a busy machine must not stop a test's plugin. Fuel and memory still
        // do. No test here is about the time limit; the engine's and the runtime's tests are.
        #[cfg(test)]
        h.app.session.plugin_state.set_time_limit_clock_stopped(true);
        // Test-owned plugins folder, empty until a test fills it: never the plugins the developer
        // has installed, which would join every test's Plugins menu, ribbon and panels. A test
        // with plugins of its own names their folder (`use_plugins_dir`).
        h.app.session.plugin_state.plugins_dir = Some(h.dir.join("plugins"));
        WIDTHS.with(|m| m.borrow_mut().clear());
        h.install();
        h.ctx.enable_accesskit();
        h.frames(3);
        h
    }

    /// Use `dir` as this session's plugins folder and find its plugins again, on the worker as after
    /// an install: a test's own plugins, not the process's (set once for a whole test binary) or
    /// the user's. The plugins are listed once the scan has finished, some frames later.
    pub fn use_plugins_dir(&mut self, dir: PathBuf) {
        self.app.session.plugin_state.plugins_dir = Some(dir);
        crate::plugin_slots::invalidate(&mut self.app);
    }

    /// File pickers answer like a person would: save into the scenario's folder, open the file
    /// the scenario chose. The status message ages on the harness clock (see [`Harness::tick`]).
    fn install(&mut self) {
        self.stamp_status_clock();
        let dir = self.dir.clone();
        self.app.services.pick_save =
            Some(Box::new(move |name, _| Box::pin(std::future::ready(Some(dir.join(name).to_string_lossy().into_owned())))));
        let next = self.next_file.clone();
        self.app.services.pick_open = Some(Box::new(move |_| Box::pin(std::future::ready(next.borrow_mut().take()))));
    }

    /// Autosave into the scenario's recovery folder (as the desktop app does into the user's).
    fn start_autosave(&mut self) {
        crate::recovery_ui::start(&mut self.app, &self.dir.join("recovery"), std::time::Duration::ZERO);
    }

    /// The next frame's time, 1/60 s on. A frame run without a time (the control channel's) moves
    /// the context's clock by egui's f32 `predicted_dt`, so follow it: time never goes backwards.
    /// The status message ages on this clock too, not the wall clock: under load a step's few
    /// frames can take longer than the message's six seconds, and the message a step posted would
    /// be gone before the next step checks it. On the harness clock it lasts 360 frames.
    fn tick(&mut self) {
        self.time = self.time.max(self.ctx.input(|i| i.time)) + self.frame_seconds;
        self.stamp_status_clock();
    }

    /// Hands the status message's clock to the app, and to any app swapped in before its first
    /// frame ([`crate::test_support::set_harness_status_clock`]).
    fn stamp_status_clock(&mut self) {
        let now = self.started_ms + self.time * 1000.0;
        self.app.status_clock_ms = Some(now);
        #[cfg(test)]
        crate::test_support::set_harness_status_clock(now);
    }

    /// Lay out and draw one frame (feeding queued pointer and key events).
    pub fn frame(&mut self) {
        self.frame_with(Vec::new());
    }

    /// One frame that receives all these events at once (a quick tap, or input queued during a
    /// slow frame), before any queued ones.
    pub fn frame_with(&mut self, events: Vec<egui::Event>) {
        self.frame_with_pen(events, None);
    }

    /// One frame with these keys held (Shift, Ctrl, Alt) while `events` come in.
    pub fn frame_with_modifiers(&mut self, mut events: Vec<egui::Event>, modifiers: egui::Modifiers) {
        events.insert(0, egui::Event::ModifiersChanged(modifiers));
        self.frame_with(events);
    }

    /// One frame with a release identified as a pen tip by the platform.
    pub fn frame_with_pen(&mut self, events: Vec<egui::Event>, pen_release: Option<egui::Pos2>) {
        self.frame_with_taps(events, crate::pencil::PlatformTaps { pen_release, ..Default::default() });
    }

    /// One frame with the platform's raw pointer events beside egui's (`input_sources`), as the
    /// web app hands them over.
    pub fn frame_with_input(&mut self, events: Vec<egui::Event>, input: crate::input_sources::PointerFrame) {
        let mut raw = self.input(events);
        self.app.raw_input_hook_with_input(&self.ctx, &mut raw, input);
        self.run_raw(raw);
    }

    /// One frame with what the platform says about its taps (a pen tip lifted, a finger down).
    pub fn frame_with_taps(&mut self, events: Vec<egui::Event>, taps: crate::pencil::PlatformTaps) {
        let mut raw = self.input(events);
        self.app.raw_input_hook_with_taps(&self.ctx, &mut raw, taps);
        self.run_raw(raw);
    }

    /// Lay out and draw one frame from `raw`, and keep what it gives: its output, the URLs it
    /// opened, and its shapes and textures for [`Harness::picture`].
    fn run_raw(&mut self, raw: egui::RawInput) {
        let app = &mut self.app;
        let mut last_raw_events = Vec::new();
        let mut out = self.ctx.run_ui(raw, |ui| {
            app.logic(ui.ctx());
            app.ui(ui);
            last_raw_events = ui.ctx().input(|i| i.raw.events.clone());
        });
        self.last_raw_events = last_raw_events;
        // Nothing is painted: drop the frame's texture changes, which tests keep for pictures.
        #[cfg(test)]
        crate::ui_kit::test_textures_update(&mut self.textures, &out.textures_delta);
        out.textures_delta.clear();
        self.opened.extend(out.platform_output.commands.iter().filter_map(|c| match c {
            egui::OutputCommand::OpenUrl(u) => Some(u.url.clone()),
            _ => None,
        }));
        self.output = out.platform_output;
        #[cfg(test)]
        {
            self.repaint_delay = out.viewport_output.get(&egui::ViewportId::ROOT).map_or(std::time::Duration::MAX, |v| v.repaint_delay);
            self.window_commands = out.viewport_output.iter().flat_map(|(id, v)| v.commands.iter().map(|c| (*id, c.clone()))).collect();
        }
        self.shapes = out.shapes;
    }

    /// The last frame as a picture of the whole window, drawn on the CPU: the rect egui laid it
    /// out in, in UI points, at its pixels per point. The 3D view is drawn on the GPU, so it shows
    /// as its backdrop.
    #[cfg(test)]
    pub fn picture(&self) -> image::RgbaImage {
        let window = self.ctx.input(|i| i.viewport_rect());
        crate::ui_kit::test_raster(&self.ctx, self.shapes.clone(), self.ctx.pixels_per_point(), window, &self.textures)
    }

    /// The URLs opened since the last call.
    pub fn take_opened(&mut self) -> Vec<String> {
        std::mem::take(&mut self.opened)
    }

    /// The next frame's input: the window's size on its screen, `events`, and the time a frame on.
    fn input(&mut self, mut events: Vec<egui::Event>) -> egui::RawInput {
        self.tick();
        // A platform says when the focus changes; egui then lets go of held keys and modifiers.
        if self.window_unfocused != self.was_unfocused {
            self.was_unfocused = self.window_unfocused;
            events.insert(0, egui::Event::WindowFocused(!self.window_unfocused));
        }
        let mut raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, self.size)),
            time: Some(self.time),
            focused: !self.window_unfocused,
            events,
            ..Default::default()
        };
        if let Some(scale) = self.screen_scale {
            raw.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(scale);
        }
        for id in &self.os_windows {
            raw.viewports.entry(*id).or_default().native_pixels_per_point = Some(1.0);
        }
        raw
    }

    /// Background work `settle` waits for, as a person would: a file opening, recovering or saving
    /// in the background, the offer to stand it up being worked out (its estimate can end frames
    /// after the meshing), a view being drawn on a worker, a window checking what its material
    /// does, a picked drawing being read before its placement window opens, or Drawing Settings
    /// looking up its font's note.
    fn busy(&self) -> bool {
        !self.app.file_load.idle()
            || self.app.saving.is_some()
            || self.app.insert_read.is_some()
            || crate::open_meshing::active(&self.app)
            || self.app.stand_up_later.is_some()
            || self.app.op_check.busy()
            || self.app.cut_check.busy()
            || crate::pattern_skip::busy(&self.app)
            // The face names the pointer's or a pick's light waits for.
            || crate::timeline::naming_at_work()
            || !crate::drawing_jobs::idle(&self.app)
            || self.app.step_pmi_preview.busy()
            || crate::drawing_workspace::drawing_settings::looking(&self.app)
            // The Form's workers: an answer (the source curves' "Updating preview…" line, a tool's
            // preview) moves the card's rows under a click.
            || crate::forms_prototype::workers_busy(&self.app)
            // A step solving, unless the study plays on (a looping study never ends).
            || (crate::motion_study_job::solving(&self.app).is_some() && !crate::dialogs_motion::playing(&self.app))
    }

    pub fn frames(&mut self, n: usize) {
        for _ in 0..n {
            self.frame();
        }
    }

    /// For each of the next `n` frames, how often it gives the system's keyboard to window `id`.
    #[cfg(test)]
    pub(crate) fn focus_asked(&mut self, id: egui::ViewportId, n: usize) -> Vec<usize> {
        let asked = |h: &Self| h.window_commands.iter().filter(|(to, c)| *to == id && matches!(c, egui::ViewportCommand::Focus)).count();
        (0..n)
            .map(|_| {
                self.frame();
                asked(self)
            })
            .collect()
    }

    /// Leaves the window alone for `seconds` after a frame: draws the frames it asks for when they
    /// are due, as the event loop does, each taking `draw` seconds. Returns how many it drew.
    #[cfg(test)]
    pub fn frames_at_rest(&mut self, seconds: f64, draw: f64) -> usize {
        let until = self.time + seconds;
        let mut drawn = 0;
        while self.time < until {
            self.frame();
            drawn += 1;
            self.time = (self.time + draw + self.repaint_delay.as_secs_f64()).min(until);
        }
        drawn
    }

    /// Fills the undo history with small steps until it drops its oldest for each new one, and
    /// returns its length then.
    #[cfg(test)]
    pub fn fill_undo_history(&mut self) -> usize {
        for i in 0..1000 {
            let len = self.app.session.undo.len();
            self.app.run("parameters.add", json!({"name": format!("fill{i}"), "expression": "1 mm"})).unwrap();
            if self.app.session.undo.len() == len {
                self.settle();
                return len;
            }
        }
        panic!("the undo history has no limit");
    }

    /// `n` frames, each drawn once the dialog's preview worker has answered: what they show does
    /// not depend on how fast the worker ran. On a loaded machine a preview's result (an error
    /// row, say) can otherwise land a frame later than on an idle one.
    #[cfg(test)]
    pub fn frames_after_preview(&mut self, n: usize) {
        for _ in 0..n {
            self.app.preview.wait_for_worker();
            self.frame();
        }
    }

    /// `n` frames, each drawn once the model behind a finished sketch has been worked out on its
    /// worker: a command waiting for that model (started while the marker rolls back) opens on
    /// the same frame however fast the worker ran.
    #[cfg(test)]
    pub fn frames_after_sketch_refresh(&mut self, n: usize) {
        for _ in 0..n {
            let uids: Vec<u64> = self.app.sketch_refreshes.keys().copied().collect();
            for uid in uids {
                if let Some(job) = self.app.sketch_refreshes.remove(&uid) {
                    self.app.sketch_refreshes.insert(uid, job.completed());
                }
            }
            self.frame();
        }
    }

    /// One frame in which the platform drops `files`, the pointer last seen at `at` (a drop
    /// itself carries no position with winit 0.30).
    pub fn drop_files(&mut self, at: egui::Pos2, files: Vec<egui::DroppedFileHandle>) {
        self.drag_files(at, Vec::new(), files);
    }

    /// One frame in which files are dragged over the window (`hovered`) or dropped, the pointer
    /// last seen at `at`.
    pub fn drag_files(&mut self, at: egui::Pos2, hovered: Vec<egui::HoveredFile>, dropped: Vec<egui::DroppedFileHandle>) {
        let raw = egui::RawInput { hovered_files: hovered, dropped_files: dropped, ..self.input(vec![egui::Event::PointerMoved(at)]) };
        self.run_raw(raw);
    }

    /// Frames until the queued input is used up (and the view has settled).
    pub fn settle(&mut self) {
        for _ in 0..2000 {
            // Queued input used up and the view no longer moving.
            if self.app.synthetic.is_empty() && self.app.cam_anim.is_none() {
                break;
            }
            self.frame();
        }
        // Wait for background work, then run a few frames. Work those frames start (a window opened
        // by the last input starts its lookup in its first frame) is waited for too, under one bound.
        let began = std::time::Instant::now();
        let bound = std::time::Duration::from_secs(120);
        loop {
            while self.busy() && began.elapsed() < bound {
                self.frame();
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            self.frames(4);
            if !self.busy() || began.elapsed() >= bound {
                break;
            }
        }
    }

    /// One control request, then frames until its input has been handled.
    /// Send a request through the app's queue, as the control channel does, and run frames
    /// until it is answered: (the reply, frames it took).
    pub fn call_queued(&mut self, method: &str, params: Value) -> (Value, usize) {
        let tx = self.queue.get_or_insert_with(|| {
            let (tx, rx) = std::sync::mpsc::channel();
            self.app.control_rx = Some(rx);
            tx
        });
        let (req, rx) = ControlRequest::new(method, params);
        if tx.send(req).is_err() {
            return (json!({"ok": false, "error": "the request queue is closed"}), 0);
        }
        let began = std::time::Instant::now();
        let bound = std::time::Duration::from_secs(120);
        let mut frames = 0;
        loop {
            frames += 1;
            self.frame();
            if let Ok(v) = rx.try_recv() {
                self.settle();
                return (v, frames);
            }
            // Synthetic frames can run much faster than real time. Give an outstanding
            // control worker (such as plugin.run) time to compute, as settle does for
            // other workers. Keep counting every frame for callers that check animation.
            if self.app.control_job.is_some() {
                if began.elapsed() >= bound {
                    return (json!({"ok": false, "error": "no answer from the control worker in 120 seconds"}), frames);
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            } else if frames >= 3000 {
                return (json!({"ok": false, "error": "no answer in 3000 frames"}), frames);
            }
        }
    }

    pub fn call(&mut self, method: &str, params: Value) -> Value {
        if method == "ui.resize"
            && let (Some(w), Some(h)) = (params["width"].as_f64(), params["height"].as_f64())
            && w.is_finite()
            && h.is_finite()
            && w > 0.0
            && h > 0.0
        {
            self.size = egui::vec2(w as f32, h as f32);
        }
        let (req, _rx) = ControlRequest::new(method, params);
        let out = match handle(&mut self.app, &self.ctx, &req) {
            Outcome::Done(v) => v,
            Outcome::Screenshot { .. } => json!({"ok": true, "result": null}),
            Outcome::Deferred => json!({"ok": false, "error": "deferred request requires call_queued"}),
        };
        self.settle();
        out
    }

    /// The centre of the visible widget whose label or value is `text`, preferring click targets
    /// over matching text labels such as tooltips.
    pub fn widget(&self, text: &str) -> Option<[f64; 2]> {
        self.widgets(text).into_iter().next()
    }

    /// The widget showing `text` nearest the label `near` (the field in a label's row).
    pub fn widget_near(&self, text: &str, near: &str) -> Option<[f64; 2]> {
        widget_near_centres(&self.output.accesskit_update.as_ref()?.nodes, text, near)
    }

    /// Accessibility bounds include scrolled-out page content. Reveal that content with
    /// wheel input before using its coordinates; window actions and navigation stay put.
    /// A feature card's scrolling body is revealed the same way, as a user scrolls to a row
    /// below what the card shows, while the body still has content that way, and so is a
    /// sketch palette option scrolled out of the palette's options area.
    fn reveal_widget(&mut self, text: &str, near: Option<&str>) -> Result<[f64; 2], String> {
        let find = |h: &Self| match near {
            Some(label) => h.widget_near(text, label),
            // A window with Apply calls its OK button Done: a step that says OK finds it too.
            None => h.widget(text).or_else(|| (text == "OK").then(|| h.widget("Done")).flatten()).or_else(|| {
                // A clipped tool editor can have bounds before its accessibility node is visible.
                let rect = rect_of(&format!("dialog:widget:{text}"))?;
                h.app.dialog.as_ref()?;
                let point = rect.center();
                Some([f64::from(point.x), f64::from(point.y)])
            }),
        };
        for _ in 0..32 {
            let point = find(self).ok_or_else(|| format!("no widget `{text}` on screen"))?;
            let at = egui::pos2(point[0] as f32, point[1] as f32);
            let menu_action = self.output.accesskit_update.as_ref().is_some_and(|tree| {
                tree.nodes.iter().any(|(_, node)| node.supports_action(egui::accesskit::Action::Click) && widget_centre(node) == Some(point))
            });
            if menu_action && crate::ui_kit::Menu::contains_point(&self.ctx, at) {
                return Ok(point);
            }
            // The sketch palette's options scroll the same way (see `palette_options_hiding`). Any
            // other widget in that band (the card's own header, or another card) only scrolls the
            // options to their end before it is clicked.
            if self.ctx.layer_id_at(at).is_some_and(|layer| matches!(layer.order, egui::Order::Foreground | egui::Order::Tooltip)) {
                return Ok(point);
            }
            let palette = || palette_options_hiding(at);
            let page = if self.app.prefs_window.shell.open {
                rect_of("prefs:page_body")
            } else {
                let dialog = self.app.dialog.is_some().then(|| rect_of("dialog:body:viewport")).flatten().filter(|body| {
                    let (scroll, content) = (count_of("dialog:body:scroll_y").unwrap_or(0.0), count_of("dialog:body:content_height").unwrap_or(0.0));
                    let more_above = scroll > 0.5;
                    let more_below = scroll + f64::from(body.height()) < content - 0.5;
                    (at.y < body.top() && more_above) || (at.y > body.bottom() && more_below) || body.contains(at)
                });
                // Only a widget in the dialog's columns is its; one beside it may be a palette option.
                dialog.filter(|body| body.x_range().contains(at.x)).or_else(palette)
            };
            let chrome = PAGE_CHROME.iter().any(|key| handle_at(key) == Some(at));
            let Some(page) = page.filter(|page| !chrome && page.x_range().contains(at.x)) else { return Ok(point) };
            if page.contains(at) {
                return Ok(point);
            }
            // Scroll by the widget's distance from the page's middle, at least a notch: each scroll
            // waits out the wheel's smoothing below, and a notch at a time took about 17 s to reach
            // the driver choice on the 3D mouse page of Preferences (#25666).
            let distance = (at.y - page.center().y).abs().max(100.0);
            self.call("ui.scroll", json!({"x":page.center().x,"y":page.center().y,"delta":if at.y < page.top() {distance} else {-distance}}));
            // Follow the wheel's actual smoothing, rather than clicking its moving content.
            for _ in 0..120 {
                if self.ctx.input(|input| !input.is_scrolling()) {
                    break;
                }
                self.frame();
            }
        }
        Err(format!("widget `{text}` could not be revealed in its page"))
    }

    /// A `dialog:` handle's point, scrolled into the card's body first, as a person scrolls to
    /// a row below what the card shows (the unclipped centre of a choice or button handle, or a
    /// field's rect when its handle is not published while it is scrolled out). A point in a
    /// popup layer (a menu, a choice's list) is the popup's and is not scrolled to.
    fn reveal_dialog_handle(&mut self, v: &Value) -> Result<[f64; 2], String> {
        let Some(name) = v.get("handle").and_then(Value::as_str).filter(|name| name.starts_with("dialog:")) else {
            return self.reveal_scrolled_handle(v);
        };
        let own = name.strip_prefix("dialog:").unwrap_or_default();
        if PAGE_CHROME.contains(&name) || own.starts_with("widget:") || own.starts_with("body:") || self.app.dialog.is_none() {
            return self.reveal_scrolled_handle(v);
        }
        for _ in 0..32 {
            let field = rect_of(&format!("dialog:widget:{own}")).map(|rect| rect.center());
            let at = match (self.at(v), field) {
                (Ok(point), _) => egui::pos2(point[0] as f32, point[1] as f32),
                (Err(_), Some(centre)) => centre,
                (Err(e), None) => return Err(e),
            };
            let shown = self.at(v).ok();
            let Some(body) = rect_of("dialog:body:viewport").filter(|body| body.x_range().contains(at.x)) else {
                return shown.ok_or_else(|| format!("handle `{name}` is not shown"));
            };
            let popup = self.ctx.layer_id_at(at).is_some_and(|layer| matches!(layer.order, egui::Order::Foreground | egui::Order::Tooltip));
            let chrome = PAGE_CHROME.iter().any(|key| handle_at(key) == Some(at));
            let (scroll, content) = (count_of("dialog:body:scroll_y").unwrap_or(0.0), count_of("dialog:body:content_height").unwrap_or(0.0));
            let more_above = scroll > 0.5;
            let more_below = scroll + f64::from(body.height()) < content - 0.5;
            let hidden = (at.y < body.top() && more_above) || (at.y > body.bottom() && more_below);
            if popup || chrome || !hidden {
                return shown.ok_or_else(|| format!("handle `{name}` is not shown"));
            }
            self.call("ui.scroll", json!({"x":body.center().x,"y":body.center().y,"delta":if at.y < body.top() {100} else {-100}}));
            for _ in 0..120 {
                if self.ctx.input(|input| !input.is_scrolling()) {
                    break;
                }
                self.frame();
            }
        }
        Err(format!("handle `{name}` could not be scrolled into the dialog's body"))
    }

    /// A step's point; a sketch palette handle scrolled out of the palette's options
    /// area (below the navigator the column is shorter, so its last options sit under the pinned
    /// footer) is first scrolled into view with wheel input, as a person scrolls to an option
    /// before clicking it, like a `widget` step does. So is a Sheet Settings handle scrolled out of
    /// the drawing panel's body (its last rows lie below what a small window shows); an option in
    /// a menu open over that panel is clicked where it is.
    fn reveal_scrolled_handle(&mut self, v: &Value) -> Result<[f64; 2], String> {
        let named = v.get("handle").and_then(Value::as_str);
        let scrolled = named.and_then(|name| SCROLLED_HANDLES.iter().find(|(start, _)| name.starts_with(start)).map(|(_, area)| (name, *area)));
        let Some((name, area)) = scrolled.filter(|(name, _)| !PAGE_CHROME.contains(name)) else { return self.at(v) };
        for _ in 0..32 {
            let point = self.at(v)?;
            let at = egui::pos2(point[0] as f32, point[1] as f32);
            let in_menu = area != PALETTE_OPTIONS && crate::ui_kit::Menu::contains_point(&self.ctx, at);
            let Some(body) = scrolled_out_of(area, at).filter(|body| !in_menu && body.x_range().contains(at.x)) else { return Ok(point) };
            self.call("ui.scroll", json!({"x":body.center().x,"y":body.center().y,"delta":if at.y < body.top() {100} else {-100}}));
            // Follow the wheel's actual smoothing, rather than clicking its moving content.
            for _ in 0..120 {
                if self.ctx.input(|input| !input.is_scrolling()) {
                    break;
                }
                self.frame();
            }
        }
        Err(format!("handle `{name}` could not be scrolled into view in `{area}`"))
    }

    /// Centres of the visible widgets whose label or value is `text`, with click targets first.
    pub fn widgets(&self, text: &str) -> Vec<[f64; 2]> {
        let Some(tree) = self.output.accesskit_update.as_ref() else { return Vec::new() };
        widget_centres(&tree.nodes, text)
    }

    /// A step's point on screen.
    pub fn at(&mut self, v: &Value) -> Result<[f64; 2], String> {
        if v.is_array() {
            let x = v.get(0).and_then(Value::as_f64).ok_or_else(|| format!("not a point: {v}"))?;
            let y = v.get(1).and_then(Value::as_f64).ok_or_else(|| format!("not a point: {v}"))?;
            return Ok([x, y]);
        }
        let r = self.call("ui.at", v.clone());
        let p = &r["result"];
        match (p.get(0).and_then(Value::as_f64), p.get(1).and_then(Value::as_f64)) {
            (Some(x), Some(y)) => Ok([x, y]),
            _ => Err(format!("{v} is not on screen: {r}")),
        }
    }

    /// Animate the view to `v` (as the axis view does), sampling the camera every frame: no
    /// frame may turn the view (its right or back vector) by more than `max_deg`, the last
    /// included, so the move ends without a jump.
    fn view_anim(&mut self, v: &str, max_deg: f64) -> Result<(), String> {
        let basis = |c: &solidcraft_viewport::Camera| c.basis();
        let mut prev = basis(&self.app.cam);
        self.app.animate_view(v);
        if self.app.cam_anim.is_none() {
            return Err(format!("view_anim {v}: no animation started"));
        }
        let mut worst = (0.0f64, 0usize);
        for i in 0..240 {
            self.frame();
            let now = basis(&self.app.cam);
            let ang = |a: cad_values::Vec3, b: cad_values::Vec3| a.dot(b).clamp(-1.0, 1.0).det_acos().to_degrees();
            let d = ang(prev.0, now.0).max(ang(prev.2, now.2));
            if d > worst.0 {
                worst = (d, i);
            }
            prev = now;
            if self.app.cam_anim.is_none() {
                if worst.0 > max_deg {
                    return Err(format!("view_anim {v}: frame {} of {} turns the view {:.1}° (limit {max_deg}°)", worst.1 + 1, i + 1, worst.0));
                }
                return Ok(());
            }
        }
        Err(format!("view_anim {v}: still animating after 240 frames"))
    }

    /// A drag step's first and last points, and the screen points it passes through between them
    /// (a lasso's loop, #4376).
    fn drag_points(&mut self, d: &Value) -> Result<([f64; 2], [f64; 2], Vec<Value>), String> {
        let pts = d.as_array().map(Vec::as_slice).unwrap_or_default();
        let start = self.at(pts.first().unwrap_or(&Value::Null))?;
        let end = self.at(pts.get(pts.len().saturating_sub(1).max(1)).unwrap_or(&Value::Null))?;
        let mut via = Vec::new();
        for q in pts.iter().skip(1).take(pts.len().saturating_sub(2)) {
            via.push(json!(self.at(q)?));
        }
        Ok((start, end, via))
    }

    /// Run one step.
    // The harness runs only under tests, where libtest captures `eprintln!`; `note!` would write
    // past the capture and fill the logs of passing tests.
    #[allow(clippy::print_stderr)]
    pub fn step(&mut self, s: &Value) -> Result<(), String> {
        let flag = |k: &str| s.get(k).and_then(Value::as_bool).unwrap_or(false);
        let res =
            if let Some(params) = s.get("panel_fixture") {
                self.call("ui.panel_fixture", params.clone())
            } else if let Some(id) = s.get("start").and_then(Value::as_str) {
                self.call("ui.start", json!({ "command": id }))
            } else if let Some(k) = s.get("key").and_then(Value::as_str) {
                {
                    let mut params = json!({"key": k, "shift": flag("shift"), "cmd": flag("cmd"), "alt": flag("alt")});
                    if let Some(ctrl) = s.get("ctrl") {
                        params["ctrl"] = ctrl.clone();
                    }
                    if let Some(pressed) = s.get("pressed") {
                        params["pressed"] = pressed.clone();
                    }
                    self.call("ui.key", params)
                }
            } else if let Some(n) = s.get("frames").and_then(Value::as_u64) {
                if n > 600 {
                    return Err("frames must be at most 600".into());
                }
                self.frames(n as usize);
                return Ok(());
            } else if let Some(t) = s.get("text").and_then(Value::as_str) {
                self.call("ui.text", json!({ "text": t }))
            } else if let Some(at) = s.get("click") {
                let [x, y] = self.reveal_dialog_handle(at)?;
                // Hover first, as a hand does. A line that came into a form meanwhile moved its buttons.
                self.call("ui.move", json!({"x": x, "y": y}));
                let form = |name: &str| name.starts_with("dialog:") || name.starts_with("plugin_dialog:");
                let [x, y] =
                    if at.get("handle").and_then(Value::as_str).is_some_and(form) { self.reveal_dialog_handle(at).unwrap_or([x, y]) } else { [x, y] };
                let mut p = json!({"x": x, "y": y, "double": flag("double"), "shift": flag("shift"), "ctrl": flag("ctrl"), "alt": flag("alt")});
                if let Some(b) = s.get("button") {
                    p["button"] = b.clone();
                }
                self.call("ui.click", p)
            } else if let Some(text) = s.get("widget").and_then(Value::as_str) {
                // A dialog field, choice or button, found by its text.
                let near = s.get("near").and_then(Value::as_str);
                let [x, y] = self.reveal_widget(text, near)?;
                self.call("ui.move", json!({"x": x, "y": y}));
                let [x, y] = self.reveal_widget(text, near)?;
                self.call("ui.click", json!({"x": x, "y": y}))
            } else if let Some(at) = s.get("hold") {
                // Press and hold still (Select Other): `frames` with the button down (default 40,
                // about 0.67 s), then let go.
                let [x, y] = self.at(at)?;
                self.call("ui.move", json!({"x": x, "y": y}));
                let frames = s.get("frames").and_then(Value::as_u64).unwrap_or(40);
                self.call(
                    "ui.drag",
                    json!({"x0": x, "y0": y, "x1": x, "y1": y, "steps": 1, "hold": frames, "shift": flag("shift"), "ctrl": flag("ctrl")}),
                )
            } else if let Some(at) = s.get("move") {
                let [x, y] = self.at(at)?;
                self.call("ui.move", json!({"x": x, "y": y,"shift":flag("shift"),"alt":flag("alt"),"ctrl":flag("ctrl"),"cmd":flag("cmd")}))
            } else if let Some(d) = s.get("drag") {
                let ([x0, y0], [x1, y1], via) = self.drag_points(d)?;
                let steps = s.get("steps").cloned().unwrap_or(json!(8));
                let mut p =
                    json!({"x0": x0, "y0": y0, "x1": x1, "y1": y1, "steps": steps, "shift": flag("shift"), "ctrl": flag("ctrl"), "alt": flag("alt")});
                p["via"] = Value::Array(via);
                if let Some(b) = s.get("button") {
                    p["button"] = b.clone();
                }
                self.call("ui.drag", p)
            } else if let Some(m) = s.get("queued").and_then(Value::as_str) {
                let (v, frames) = self.call_queued(m, s.get("params").cloned().unwrap_or(json!({})));
                let min = s.get("min_frames").and_then(Value::as_u64).unwrap_or(0);
                if (frames as u64) < min {
                    return Err(format!("{m} was answered after {frames} frames: the agent cursor did not act it out ({min})"));
                }
                if let Some(max) = s.get("max_frames").and_then(Value::as_u64)
                    && frames as u64 > max
                {
                    return Err(format!("{m} was answered after {frames} frames, more than {max}"));
                }
                v
            } else if let Some(f) = s.get("script").and_then(Value::as_str) {
                // A command script (`{"commands": [{command, params}]}`, path from the repository
                // root) run through the engine, as `solidcraft-cli run` does.
                let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(f);
                let text = std::fs::read_to_string(&path).map_err(|e| format!("{f}: {e}"))?;
                let v: Value = serde_json::from_str(&text).map_err(|e| format!("{f}: {e}"))?;
                for (i, c) in v["commands"].as_array().into_iter().flatten().enumerate() {
                    let r = self.call("engine.execute", json!({"command": c["command"], "params": c.get("params").cloned().unwrap_or(json!({}))}));
                    if r["ok"] != true {
                        return Err(format!("{f}: step {} ({}): {}", i + 1, c["command"], r["error"]));
                    }
                }
                self.frames(2);
                return Ok(());
            } else if let Some(m) = s.get("call").and_then(Value::as_str) {
                // "$DIR" in a string parameter is the scenario's folder.
                let params = with_dir(s.get("params").cloned().unwrap_or(json!({})), &self.dir.to_string_lossy());
                self.call(m, params)
            } else if s.get("note").is_some() || s.get("pending").is_some() {
                return Ok(());
            } else if let Some(name) = s.get("shot").and_then(Value::as_str) {
                // With SOLIDCRAFT_SCENARIO_SHOTS set: a render of the model as the camera sees it.
                if let Ok(dir) = solidcraft_engine::geom::env::var("SCENARIO_SHOTS").ok_or(()) {
                    // Drawn on the GPU: the headless device, as the CLI draws.
                    #[cfg(not(target_arch = "wasm32"))]
                    if solidcraft_engine::capture::installed().is_none() {
                        solidcraft_engine::capture::install(std::sync::Arc::new(|scene, cam, w, h| {
                            let (rgba, renderer) = solidcraft_gpu::env::headless_rgba(scene, cam, w, h)?;
                            Ok(solidcraft_engine::capture::Picture { rgba, renderer })
                        }));
                    }
                    let path = std::path::Path::new(&dir).join(format!("{name}.png"));
                    let r = self.call("ui.render", json!({"path": path.to_string_lossy(), "width": 1000, "height": 700}));
                    if r["ok"] != true {
                        return Err(format!("shot {name}: {}", r["error"]));
                    }
                }
                return Ok(());
            } else if let Some(c) = s.get("camera") {
                // Put the camera at an orbit: {"yaw": rad, "pitch": rad}.
                if let Some(y) = c.get("yaw").and_then(Value::as_f64) {
                    self.app.cam.yaw = y;
                }
                if let Some(p) = c.get("pitch").and_then(Value::as_f64) {
                    self.app.cam.pitch = p;
                }
                self.app.cam_anim = None;
                self.frames(2);
                // Where `camera.panned` and `camera.zoomed` checks measure from.
                self.cam_mark = Some(self.app.cam);
                return Ok(());
            } else if let Some(v) = s.get("view_anim").and_then(Value::as_str) {
                return self.view_anim(v, s.get("max_deg").and_then(Value::as_f64).unwrap_or(10.0));
            } else if s.get("autosave").is_some() {
                self.start_autosave();
                return Ok(());
            } else if let Some(how) = s.get("restart").and_then(Value::as_str) {
                // "crash": the app dies (its autosave lock goes with it, the entry stays);
                // "close": it closes normally. Then a new app starts on the same folders.
                if how == "crash" {
                    // The work so far is autosaved before the crash: the write runs on a worker
                    // thread, which a loaded machine had not finished (#10690). The autosave's
                    // own ticks write it; a bounded wait, so an autosave that stopped writing
                    // still fails the recovery that follows.
                    for _ in 0..600 {
                        let caught_up = self.app.autosave.as_ref().and_then(|a| a.active.as_ref()).is_none_or(|a| a.caught_up(&self.app.session));
                        if caught_up {
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(5));
                        self.frames(1);
                    }
                }
                let mut old = std::mem::replace(&mut self.app, new_app());
                if how == "close" {
                    crate::recovery_ui::close(&mut old);
                    // The desktop saves its settings on close and loads them on the next start.
                    let prefs = old.prefs();
                    self.app.load_prefs(&prefs);
                }
                drop(old);
                self.ctx = egui::Context::default();
                crate::fonts::setup_bundled_fonts(&self.ctx);
                self.ctx.enable_accesskit();
                self.install();
                self.start_autosave();
                self.frames(3);
                return Ok(());
            } else if let Some(f) = s.get("make_image").and_then(Value::as_str) {
                // A picture to insert (a 200 x 100 checkerboard PNG in the scenario's folder).
                let img = image::RgbImage::from_fn(200, 100, |x, y| {
                    if (x / 20 + y / 20) % 2 == 0 { image::Rgb([230, 230, 230]) } else { image::Rgb([60, 90, 160]) }
                });
                img.save(self.dir.join(f)).map_err(|e| format!("make_image: {e}"))?;
                return Ok(());
            } else if let Some(f) = s.get("choose_file").and_then(Value::as_str) {
                *self.next_file.borrow_mut() = Some(self.dir.join(f).to_string_lossy().into_owned());
                return Ok(());
            } else if let Some(m) = s.get("print").and_then(Value::as_str) {
                let r = self.call(m, s.get("params").cloned().unwrap_or(json!({})));
                eprintln!("print {m}: {r}");
                return Ok(());
            } else if s.get("debug").is_some() {
                let ui = self.call("ui.inspect", json!({}));
                let sel = self.call("ui.selection", json!({}));
                eprintln!(
                    "debug: dialog {} tool {} hover {}\nselection {}\nstatus {:?}",
                    ui["result"]["dialog"], ui["result"]["tool"], ui["result"]["hover"], sel["result"]["selection"], self.app.status
                );
                if s["debug"] == json!("widgets") {
                    let texts: Vec<String> = self
                        .output
                        .accesskit_update
                        .iter()
                        .flat_map(|t| t.nodes.iter())
                        .filter_map(|(_, n)| {
                            let at = n.bounds().map(|b| format!(" @{:.0},{:.0}", (b.x0 + b.x1) / 2.0, (b.y0 + b.y1) / 2.0)).unwrap_or_default();
                            n.label().or(n.value()).map(|l| format!("{:?} {l}{at}", n.role()))
                        })
                        .collect();
                    eprintln!("widgets: {texts:?}");
                }
                if s["debug"] == json!("handles") {
                    let names: Vec<String> = handles("").iter().map(|(n, p)| format!("{n} @{:.0},{:.0}", p.x, p.y)).collect();
                    eprintln!("handles: {names:?}");
                }
                return Ok(());
            } else if let Some(e) = s.get("until") {
                // Background work (a sample being built, a preview): frames until the checks pass.
                let mut last = String::new();
                for _ in 0..600 {
                    match check(self, e) {
                        Ok(()) => return Ok(()),
                        Err(m) => last = m,
                    }
                    std::thread::sleep(std::time::Duration::from_millis(20));
                    self.frames(2);
                }
                return Err(format!("timed out: {last}"));
            } else if let Some(e) = s.get("expect") {
                return check(self, e);
            } else {
                return Err(format!("unknown step {s}"));
            };
        let failed = res["ok"] != json!(true);
        if failed != flag("fail") {
            return Err(format!("{s}: {res}"));
        }
        Ok(())
    }

    /// Run a scenario (its steps); the error names the failing step.
    pub fn run(&mut self, steps: &Value) -> Result<(), String> {
        for (i, s) in steps.as_array().ok_or("a scenario is a list of steps")?.iter().enumerate() {
            self.step(s).map_err(|e| format!("step {i}: {e}"))?;
        }
        Ok(())
    }
}

fn approx(got: f64, want: &Value, what: &str) -> Result<(), String> {
    let (w, tol) = match want {
        Value::Array(a) => (a.first().and_then(Value::as_f64).unwrap_or(f64::NAN), a.get(1).and_then(Value::as_f64).unwrap_or(1e-3)),
        v => (v.as_f64().unwrap_or(f64::NAN), 1e-3),
    };
    if (got - w).abs() <= tol * w.abs().max(1.0) { Ok(()) } else { Err(format!("{what}: got {got}, want {w} (±{tol} rel)")) }
}

/// Checks: `bodies` (count), `volume` / `area` (total, number or [value, rel tol]), `faces`,
/// `features` (count), `errors` (timeline features in error, default 0), `dialog` (null: none
/// open, or a word its kind must contain), `tool` (null or command id), `status` (null, or a
/// substring of the status line), `sketching` (bool),
/// `selection` (count), `glyphs` ({constraint id: count}, none overlapping one another or a dimension value), `param` ({name: value}), `sketch_status` (solved|…), `dof`, `query`
/// ({command, params?, path, value}: a command's result).
pub fn check(h: &mut Harness, e: &Value) -> Result<(), String> {
    let doc = h.call("document.inspect", json!({"measure": true}))["result"].clone();
    let ui = h.call("ui.inspect", json!({}))["result"].clone();
    let sum = |k: &str| doc["bodies"].as_array().into_iter().flatten().filter_map(|b| b[k].as_f64()).sum::<f64>();
    let total = json!({"volume_mm3": sum("volume_mm3"), "area_mm2": sum("area_mm2"), "faces": sum("faces") as u64});
    let total = &total;
    let bodies = doc["bodies"].as_array().map_or(0, Vec::len);
    let obj = e.as_object().ok_or("expect takes an object")?;
    for (k, v) in obj {
        match k.as_str() {
            "bodies" => {
                if v.as_u64() != Some(bodies as u64) {
                    return Err(format!("bodies: got {bodies}, want {v}"));
                }
            }
            "volume" => approx(total["volume_mm3"].as_f64().unwrap_or(f64::NAN), v, "volume")?,
            "area" => approx(total["area_mm2"].as_f64().unwrap_or(f64::NAN), v, "area")?,
            "faces" => {
                if total["faces"] != *v {
                    return Err(format!("faces: got {}, want {v}", total["faces"]));
                }
            }
            "features" => {
                let n = doc["timeline"].as_array().map_or(0, Vec::len);
                if v.as_u64() != Some(n as u64) {
                    return Err(format!("features: got {n}, want {v}"));
                }
            }
            "errors" => {
                let bad: Vec<String> = doc["timeline"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|f| !f["error"].is_null())
                    .map(|f| format!("{}: {}", f["name"], f["error"]))
                    .collect();
                if v.as_u64() != Some(bad.len() as u64) {
                    return Err(format!("errors: {bad:?}"));
                }
            }
            "shown_handles" | "hidden_handles" => {
                // Published handles ("fold:Bodies", "row:Body1") drawn (or not) this frame.
                for n in v.as_array().into_iter().flatten().filter_map(Value::as_str) {
                    if handle_at(n).is_some() != (k == "shown_handles") {
                        return Err(format!("{n}: want {}", if k == "shown_handles" { "shown" } else { "hidden" }));
                    }
                }
            }
            "handle_order" => {
                // Published handles left to right in this order.
                let xs: Vec<(String, Option<f32>)> =
                    v.as_array().into_iter().flatten().filter_map(Value::as_str).map(|n| (n.to_string(), handle_at(n).map(|p| p.x))).collect();
                if xs.iter().any(|x| x.1.is_none()) || xs.windows(2).any(|w| w[0].1 >= w[1].1) {
                    return Err(format!("handle order: got {xs:?}"));
                }
            }
            "camera" => {
                // {"camera": {"yaw_deg": y, "pitch_deg": p, "back"?: [x,y,z]}}: where the camera
                // looks from (yaw and pitch in its up-axis frame, ±0.5°),
                // once any view animation has finished.
                for _ in 0..240 {
                    if h.app.cam_anim.is_none() {
                        break;
                    }
                    h.frame();
                }
                let (yaw, pitch) = (h.app.cam.yaw.to_degrees(), h.app.cam.pitch.to_degrees());
                let near = |got: f64, want: &Value| want.as_f64().is_none_or(|w| ((got - w + 540.0).rem_euclid(360.0) - 180.0).abs() < 0.5);
                if !near(yaw, &v["yaw_deg"]) || !near(pitch, &v["pitch_deg"]) {
                    return Err(format!("camera yaw {yaw:.2}°, pitch {pitch:.2}°, want {v}"));
                }
                // Since the last `camera` step: "panned" (bool: the target moved) and "zoomed"
                // ("in", "out" or "no": the eye's distance from the target).
                if !v["panned"].is_null() || !v["zoomed"].is_null() {
                    let mark = h.cam_mark.ok_or("camera.panned/zoomed need a `camera` step first")?;
                    let c = &h.app.cam;
                    let moved = c.target.dist(mark.target) > 1e-6 * mark.distance.max(1.0);
                    if v["panned"].as_bool().is_some_and(|want| want != moved) {
                        return Err(format!("camera panned: got {moved}, want {}", v["panned"]));
                    }
                    let r = c.distance / mark.distance;
                    let zoomed = if r < 1.0 - 1e-6 {
                        "in"
                    } else if r > 1.0 + 1e-6 {
                        "out"
                    } else {
                        "no"
                    };
                    if v["zoomed"].as_str().is_some_and(|want| want != zoomed) {
                        return Err(format!("camera zoomed: got {zoomed} (distance ×{r:.4}), want {}", v["zoomed"]));
                    }
                }
                // "back": the world direction from the target to the eye.
                if let Some(want) = v["back"].as_array() {
                    let b = h.app.cam.back();
                    let w = |i: usize| want.get(i).and_then(Value::as_f64).unwrap_or(f64::NAN);
                    if (b.x - w(0)).abs() > 1e-3 || (b.y - w(1)).abs() > 1e-3 || (b.z - w(2)).abs() > 1e-3 {
                        return Err(format!("camera looks from {b:?}, want {want:?}"));
                    }
                }
            }
            "count" => {
                // {"count": {"name": n, "value": x}}: a published count.
                let n = v["name"].as_str().unwrap_or_default();
                let got = count_of(n);
                if got != v["value"].as_f64() {
                    return Err(format!("count {n}: got {got:?}, want {}", v["value"]));
                }
            }
            "same_width" => {
                // {"same_width": "name"}: the published rect is as wide as the first time this
                // scenario checked it (±0.5 px): a window that keeps its size.
                let n = v.as_str().unwrap_or_default();
                let w = rect_of(n).ok_or(format!("no rect {n}"))?.width();
                let first = WIDTHS.with(|m| {
                    let mut m = m.borrow_mut();
                    match m.iter().find(|(k, _)| k == n) {
                        Some(&(_, w0)) => w0,
                        None => {
                            m.push((n.to_string(), w));
                            w
                        }
                    }
                });
                if (w - first).abs() > 0.5 {
                    return Err(format!("{n} is {w:.1} px wide, was {first:.1} px"));
                }
            }
            "right_edge" => {
                // {"right_edge": {"inner": a, "outer": b, "tol": px}}: published rect a ends at
                // b's right edge (within tol).
                let (a, b) = (v["inner"].as_str().unwrap_or_default(), v["outer"].as_str().unwrap_or_default());
                let (ra, rb) = (rect_of(a).ok_or(format!("no rect {a}"))?, rect_of(b).ok_or(format!("no rect {b}"))?);
                let tol = v["tol"].as_f64().unwrap_or(2.0) as f32;
                if (ra.right() - rb.right()).abs() > tol {
                    return Err(format!("{a} ends at x={:.1}, {b} at x={:.1} (±{tol})", ra.right(), rb.right()));
                }
            }
            "spans" => {
                // {"spans": {"inner": a, "outer": b, "axis": "y", "tol": px}}: published rect a
                // covers b's extent along the axis (within tol).
                let (a, b) = (v["inner"].as_str().unwrap_or_default(), v["outer"].as_str().unwrap_or_default());
                let (ra, rb) = (rect_of(a).ok_or(format!("no rect {a}"))?, rect_of(b).ok_or(format!("no rect {b}"))?);
                let tol = v["tol"].as_f64().unwrap_or(4.0) as f32;
                let (lo, hi) = if v["axis"] == "x" { (ra.x_range(), rb.x_range()) } else { (ra.y_range(), rb.y_range()) };
                if (lo.min - hi.min).abs() > tol || (lo.max - hi.max).abs() > tol {
                    return Err(format!("{a} {lo:?} does not span {b} {hi:?} (±{tol})"));
                }
            }
            "disjoint" => {
                // {"disjoint": ["a", "b"]}: both published rects are on screen and neither
                // covers any part of the other (a dialog beside the Sketch Palette).
                let names: Vec<&str> = v.as_array().map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
                let (Some(a), Some(b)) = (names.first(), names.get(1)) else {
                    return Err("disjoint takes two published rect names".to_string());
                };
                let ra = rect_of(a).ok_or(format!("no rect {a}"))?;
                let rb = rect_of(b).ok_or(format!("no rect {b}"))?;
                if ra.intersect(rb).is_positive() {
                    return Err(format!("{a} {ra:?} overlaps {b} {rb:?}"));
                }
            }
            "dialog_docked" => {
                // The command dialog: docked at the viewport's right, its width in [min, max].
                // Its window id carries the dialog's title, so read the rect the dialog
                // publishes each frame rather than looking up a fixed id.
                let r = h.app.viewport.dialog_rect.filter(|_| h.app.dialog.is_some()).ok_or("no command dialog")?;
                let vp = h.app.viewport.rect.unwrap_or(egui::Rect::NOTHING);
                let (lo, hi) = (v["min"].as_f64().unwrap_or(260.0) as f32, v["max"].as_f64().unwrap_or(380.0) as f32);
                if r.width() < lo - 0.5 || r.width() > hi + 0.5 {
                    return Err(format!("dialog width {:.0}, want {lo}..{hi}", r.width()));
                }
                let clearance = if rect_of("dialog:header").is_some() { solidcraft_theme::Tokens::get().space_8 } else { 0.0 };
                if (r.right() - (vp.right() - clearance)).abs() > 0.5 || r.top() < vp.top() || r.bottom() > vp.bottom() + 1.0 {
                    return Err(format!("dialog {r:?} is not docked right inside the viewport {vp:?}"));
                }
            }
            "windows_fit" => {
                // Every open window lies on screen and is at most `max_width` wide.
                let screen = h.ctx.content_rect();
                let max_w = v["max_width"].as_f64().unwrap_or(720.0) as f32;
                let rects: Vec<(egui::Id, egui::Rect)> = h.ctx.memory(|m| {
                    m.areas()
                        .visible_layer_ids()
                        .into_iter()
                        .filter(|l| l.order == egui::Order::Middle)
                        .filter_map(|l| m.area_rect(l.id).map(|r| (l.id, r)))
                        .collect()
                });
                // Workspace panels (docks and strips) are laid out against the viewport, not sized like dialogs.
                let panels: Vec<egui::Rect> = h.app.shell.workspace_panels.values().copied().collect();
                for (id, r) in rects {
                    if panels.iter().any(|p| (p.min - r.min).abs().max_elem() < 1.0 && (p.max - r.max).abs().max_elem() < 1.0) {
                        continue;
                    }
                    if r.width() > max_w || !screen.expand(1.0).contains_rect(r) {
                        return Err(format!("window {id:?} at {r:?} (width {:.0}) does not fit {screen:?} at ≤{max_w}", r.width()));
                    }
                }
            }
            "dialog" => {
                // A word of the dialog's state as the code holds it: scenarios check fields that
                // `ui.inspect` reports only as the command OK runs.
                let d = h.app.dialog.as_ref().map(|d| format!("{d:?}"));
                let ok = match v {
                    Value::Null => d.is_none() && ui["dialog"].is_null(),
                    Value::String(w) => d.as_deref().is_some_and(|d| d.contains(w.as_str())),
                    _ => false,
                };
                if !ok {
                    return Err(format!("dialog: got {d:?}, want {v}"));
                }
            }
            "tool" => {
                if ui["tool"] != *v {
                    return Err(format!("tool: got {}, want {v}", ui["tool"]));
                }
            }
            "status" => {
                // A substring of the status line's text, or null for no status at all.
                let got = &ui["status"]["text"];
                let ok = match v {
                    Value::Null => ui["status"].is_null(),
                    Value::String(w) => got.as_str().is_some_and(|g| g.contains(w.as_str())),
                    _ => false,
                };
                if !ok {
                    return Err(format!("status: got {}, want {v}", ui["status"]));
                }
            }
            "glyphs" => {
                // {constraint id: glyphs drawn for it}; glyphs never overlap one another.
                let g = crate::sketch_tools::glyph_positions();
                for (id, n) in v.as_object().ok_or("glyphs takes {constraint id: count}")? {
                    let got = g.iter().filter(|(x, _)| x == id).count();
                    if n.as_u64() != Some(got as u64) {
                        return Err(format!("glyphs of {id}: got {got}, want {n} (drawn: {g:?})"));
                    }
                }
                for (i, (a, p)) in g.iter().enumerate() {
                    if let Some((b, _)) = g.iter().skip(i + 1).find(|(_, q)| q.distance(*p) < 14.0) {
                        return Err(format!("glyphs of {a} and {b} overlap at {p:?}"));
                    }
                    let r = egui::Rect::from_center_size(*p, egui::vec2(14.0, 14.0));
                    if let Some((d, _)) = crate::dim_view::text_rects().into_iter().find(|(_, t)| t.intersects(r)) {
                        return Err(format!("glyph of {a} at {p:?} overlaps the value of dimension {d}"));
                    }
                }
            }
            "sketching" => {
                if doc["active_sketch"].is_null() == v.as_bool().unwrap_or(false) {
                    return Err(format!("sketching: want {v}, active sketch {}", doc["active_sketch"]));
                }
            }
            "selection" => {
                let n = doc["selection"].as_array().map_or(0, Vec::len);
                if v.as_u64() != Some(n as u64) {
                    return Err(format!("selection: got {n}, want {v}"));
                }
            }
            "param" => {
                for (name, want) in v.as_object().into_iter().flatten() {
                    let p = doc["params"].as_array().into_iter().flatten().find(|p| p["name"] == json!(name)).cloned().unwrap_or_default();
                    approx(p["value"].as_f64().unwrap_or(f64::NAN), want, &format!("param {name}"))?;
                }
            }
            "sketch_status" | "dof" => {
                let si = h.call("engine.execute", json!({"command": "sketch.inspect", "params": {}}))["result"].clone();
                let key = if k == "dof" { "dof" } else { "status" };
                if si[key] != *v {
                    return Err(format!("{k}: got {}, want {v}", si[key]));
                }
            }
            "file" => {
                // A file the scenario saved: it exists and is not empty.
                let p = h.dir.join(v.as_str().unwrap_or_default());
                if std::fs::metadata(&p).map_or(0, |m| m.len()) == 0 {
                    return Err(format!("no file {}", p.display()));
                }
            }
            "file_contains" => {
                // {file, text}: a saved text file holds the text.
                let p = h.dir.join(v["file"].as_str().unwrap_or_default());
                let body = std::fs::read_to_string(&p).unwrap_or_default();
                let t = v["text"].as_str().unwrap_or_default();
                if !body.contains(t) {
                    return Err(format!("{} does not contain `{t}`", p.display()));
                }
            }
            "hidden" => {
                // Bodies hidden in the view.
                let h = &ui["visibility"]["hidden_bodies"];
                if h != v {
                    return Err(format!("hidden bodies: got {h}, want {v}"));
                }
            }
            "canvas_width" => {
                // The first canvas's width (mm).
                let w = h.app.session.doc.canvases.first().map(|c| c.width).unwrap_or(f64::NAN);
                approx(w, v, "canvas width")?;
            }
            "section" => {
                if h.app.session.section.is_empty() == v.as_bool().unwrap_or(false) {
                    return Err(format!("section view: want {v}"));
                }
            }
            "camera_matches" => {
                // The camera is at the saved named view (yaw, pitch, target).
                let n = v.as_str().unwrap_or_default();
                let nv = h.app.session.doc.named_views.iter().find(|x| x.name == n).ok_or_else(|| format!("no named view {n}"))?;
                let c = &h.app.cam;
                if (c.yaw - nv.yaw).abs() > 1e-6 || (c.pitch - nv.pitch).abs() > 1e-6 || c.target.dist(nv.target) > 1e-6 {
                    return Err(format!("camera is not at view {n}: yaw {} pitch {}, view yaw {} pitch {}", c.yaw, c.pitch, nv.yaw, nv.pitch));
                }
            }
            "named_views" => {
                let n = h.app.session.doc.named_views.len();
                if v.as_u64() != Some(n as u64) {
                    return Err(format!("named views: got {n}, want {v}"));
                }
            }
            "bbox" => {
                // {body, min?: [x|null, y|null, z|null], max?: […]}: where a body is (±1e-3 mm).
                let name = v["body"].as_str().unwrap_or_default();
                // Where it is in the assembly (measured as placed).
                let m = h.call("engine.execute", json!({"command": "inspect.measure", "params": {"bodies": [name]}}))["result"].clone();
                let b = m["bodies"].as_array().and_then(|a| a.first()).cloned().ok_or_else(|| format!("no body {name}: {m}"))?;
                for side in ["min", "max"] {
                    for (i, want) in v[side].as_array().into_iter().flatten().enumerate() {
                        let (Some(w), Some(g)) = (want.as_f64(), b["bbox"][side].get(i).and_then(Value::as_f64)) else { continue };
                        if (w - g).abs() > 1e-3 {
                            return Err(format!("{name} bbox {side}[{i}]: got {g}, want {w}"));
                        }
                    }
                }
            }
            "sketch_curves" => {
                // {sketch?, linked?, own?}: curves projected (linked) and drawn in a sketch.
                let mut params = json!({});
                if let Some(n) = v.get("sketch") {
                    params["sketch"] = n.clone();
                }
                let si = h.call("engine.execute", json!({"command": "sketch.inspect", "params": params}))["result"].clone();
                let curves = si["curves"].as_array().cloned().unwrap_or_default();
                let linked = curves.iter().filter(|c| !c["link"].is_null()).count();
                let own = curves.len() - linked;
                for (k, got) in [("linked", linked), ("own", own)] {
                    if let Some(w) = v.get(k).and_then(Value::as_u64)
                        && w != got as u64
                    {
                        return Err(format!("sketch curves {k}: got {got}, want {w}"));
                    }
                }
            }
            "body_volume" => {
                // {body, volume}: one body's volume.
                let name = v["body"].as_str().unwrap_or_default();
                let m = h.call("engine.execute", json!({"command": "inspect.measure", "params": {"bodies": [name]}}))["result"].clone();
                let got = m["bodies"][0]["volume_mm3"].as_f64().unwrap_or(f64::NAN);
                approx(got, &v["volume"], &format!("{name} volume"))?;
            }
            "linked_world_range" => {
                // {"x"|"y"|"z": [min, max]}: where the active sketch's projected (linked) points lie
                // in the world (±1e-3 mm).
                let si = h.call("engine.execute", json!({"command": "sketch.inspect", "params": {}}))["result"].clone();
                let pts: Vec<Value> = si["points"].as_array().into_iter().flatten().filter(|p| !p["link"].is_null()).cloned().collect();
                if pts.is_empty() {
                    return Err("the sketch has no projected points".into());
                }
                for (i, axis) in ["x", "y", "z"].iter().enumerate() {
                    let Some(want) = v.get(*axis) else { continue };
                    let xs: Vec<f64> = pts.iter().filter_map(|p| p["world"][i].as_f64()).collect();
                    let (lo, hi) = xs.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), &x| (a.min(x), b.max(x)));
                    let (wl, wh) = (want[0].as_f64().unwrap_or(f64::NAN), want[1].as_f64().unwrap_or(f64::NAN));
                    if (lo - wl).abs() > 1e-3 || (hi - wh).abs() > 1e-3 {
                        return Err(format!("projected points span {axis} {lo:.3}..{hi:.3}, want {wl}..{wh}"));
                    }
                }
            }
            "sketch_world" => {
                // {sketch, point, at: [x,y,z]}: where a sketch point is in the world (±1e-3 mm).
                let si = h.call("engine.execute", json!({"command": "sketch.inspect", "params": {"sketch": v["sketch"]}}))["result"].clone();
                let p = si["points"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|p| p["id"] == v["point"])
                    .cloned()
                    .ok_or_else(|| format!("no point {}", v["point"]))?;
                for i in 0..3 {
                    let (g, w) = (p["world"][i].as_f64().unwrap_or(f64::NAN), v["at"][i].as_f64().unwrap_or(f64::NAN));
                    if (g - w).abs() > 1e-3 {
                        return Err(format!("{} of {} is at {}, want {}", v["point"], v["sketch"], p["world"], v["at"]));
                    }
                }
            }
            "shown" | "not_shown" => {
                // A widget with this text is (not) on screen.
                let t = v.as_str().unwrap_or_default();
                if h.widget(t).is_some() != (k == "shown") {
                    return Err(format!("widget `{t}`: want {}", if k == "shown" { "shown" } else { "not shown" }));
                }
            }
            "home" => {
                if ui["home"] != *v {
                    return Err(format!("start page open: got {}, want {v}", ui["home"]));
                }
            }
            "prefs" => {
                // {key: value…}: those entries of `ui.prefs` (preferences, `dialog`, `dark`…).
                let got = h.call("ui.prefs", json!({}))["result"].clone();
                for (pk, pv) in v.as_object().into_iter().flatten() {
                    if got[pk.as_str()] != *pv {
                        return Err(format!("preference {pk}: got {}, want {pv}", got[pk.as_str()]));
                    }
                }
            }
            "theme_colors" => {
                // Read the applied tokens after the scenario frame, not the source theme file.
                let tokens = solidcraft_theme::Tokens::get();
                let resolved = crate::theme_files::export("Scenario", crate::theme_files::Base::Dark, &tokens, None);
                for (key, want) in v.as_object().into_iter().flatten() {
                    if resolved["colors"][key] != *want {
                        return Err(format!("theme colour {key}: got {}, want {want}", resolved["colors"][key]));
                    }
                }
            }
            "file_busy" | "quit_requested" | "quitting" => {
                if ui[k] != *v {
                    return Err(format!("{k}: got {}, want {v}", ui[k]));
                }
            }
            "documents" => {
                if ui["documents"] != *v {
                    return Err(format!("open designs: got {}, want {v}", ui["documents"]));
                }
            }
            "name" => {
                if doc["name"] != *v {
                    return Err(format!("design name: got {}, want {v}", doc["name"]));
                }
            }
            "browser_has" | "browser_lacks" => {
                // Browser rows on screen, by label.
                let r = h.call("ui.browser", json!({}));
                let labels: Vec<String> =
                    r["result"]["rows"].as_array().into_iter().flatten().filter_map(|x| x["label"].as_str().map(str::to_string)).collect();
                for want in v.as_array().into_iter().flatten().filter_map(Value::as_str) {
                    let there = labels.iter().any(|l| l == want);
                    if there != (k.as_str() == "browser_has") {
                        return Err(format!("browser row `{want}` {}: rows {labels:?}", if there { "still shown" } else { "missing" }));
                    }
                }
            }
            "browser_selected" => {
                // Nothing selected and no component picked (a fold click selects nothing).
                let r = h.call("ui.browser", json!({}));
                let none = r["result"]["selection"].as_array().is_none_or(|a| a.is_empty())
                    && r["result"]["picked_components"].as_array().is_none_or(|a| a.is_empty());
                if none == v.as_bool().unwrap_or(false) {
                    return Err(format!("browser selection: {}", r["result"]));
                }
            }
            "shortcuts" => {
                for (id, want) in v.as_object().ok_or("shortcuts takes a command-to-key object")? {
                    let got = h.call("ui.shortcut", json!({"command": id}));
                    if got["result"]["key"] != *want {
                        return Err(format!("shortcut {id}: got {}, want {want}", got["result"]["key"]));
                    }
                }
            }
            "query" => {
                // {command, params?, path: [keys or indices], value}: a command's result at path.
                let cmd = v["command"].as_str().ok_or("query needs `command`")?;
                let r = h.call("engine.execute", json!({"command": cmd, "params": v.get("params").cloned().unwrap_or(json!({}))}));
                let mut at = &r["result"];
                for k in v["path"].as_array().into_iter().flatten() {
                    at = match k {
                        Value::Number(n) => &at[n.as_u64().unwrap_or(0) as usize],
                        Value::String(s) => &at[s.as_str()],
                        _ => &Value::Null,
                    };
                }
                let want = &v["value"];
                let ok = match (at.as_f64(), want.as_f64()) {
                    (Some(a), Some(w)) => (a - w).abs() <= 1e-6 * w.abs().max(1.0),
                    _ => at == want,
                };
                if !ok {
                    return Err(format!("query {cmd} {}: got {at}, want {want}", v["path"]));
                }
            }
            other => return Err(format!("unknown check `{other}`")),
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "scenario_publication_tests.rs"]
mod publication_tests;

/// Writes `bytes` to an image file for a test and returns its path: an image is given to
/// `canvas.insert` and `canvas.decal` as a file, never as text. The file is named for its bytes, in
/// one folder every test process shares: the same picture is one file however many tests use it,
/// and a test run no longer leaves a folder of its own per test process in the temporary folder.
#[cfg(test)]
pub(crate) fn image_file(bytes: &[u8]) -> String {
    use std::hash::{Hash, Hasher};
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let mut hasher = std::hash::DefaultHasher::new();
    bytes.hash(&mut hasher);
    let name = format!("{:016x}-{}", hasher.finish(), bytes.len());
    // Long names (`vfs::temp_dir`), which a path scope takes where a short (8.3) one is refused.
    let dir = solidcraft_engine::io::vfs::temp_dir().join("solidcraft-ui-test-images");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{name}.img"));
    let in_place = || std::fs::read(&path).is_ok_and(|kept| kept == bytes);
    if !in_place() {
        // Written beside it and moved into place, so a test in another process reading the same
        // picture never sees half a file; one put in place by another process meanwhile stays. A
        // virus scanner can hold the new file for a moment: a few tries before giving up.
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let part = dir.join(format!("{name}.{}-{n}.part", std::process::id()));
        std::fs::write(&part, bytes).unwrap();
        let mut failed = None;
        for _ in 0..20 {
            failed = match std::fs::rename(&part, &path) {
                Ok(()) => None,
                Err(_) if in_place() => None,
                Err(e) => Some(e),
            };
            if failed.is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let _ = std::fs::remove_file(&part);
        if let Some(e) = failed {
            panic!("test image {}: {e}", path.display());
        }
    }
    path.to_string_lossy().into_owned()
}
