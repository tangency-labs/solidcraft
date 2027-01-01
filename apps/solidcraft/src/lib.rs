//! SolidCraft desktop app.
//!
//! Usage: `solidcraft [--control <port>] [--sample] [--crash-log] [--safe-mode] [--read-only] [design.sc | part.step]`
//!
//! `--safe-mode` (or `SOLIDCRAFT_SAFE_MODE=1`) starts with default settings, no recovery offer and
//! the software renderer; see `startup` and docs/book/src/guide/troubleshooting.md.
//!
//! A `.step`/`.stp` file opens as a new design holding the file's bodies (an Import feature); a
//! `.3mf`/`.stl`/`.obj`/`.glb`/`.gltf` or OpenUSD (`.usd`/`.usda`/`.usdc`/`.usdz`) file as a new
//! design holding mesh bodies.
//!
//! `SOLIDCRAFT_SETTINGS_DIR` selects an explicit absolute settings directory without legacy adoption.
//! `--control <port>` (or `SOLIDCRAFT_CONTROL_PORT`) starts a localhost JSON-lines control
//! server: `{"id":1,"method":"engine.execute","params":{"command":"solid.box","params":{…}}}`.
//! Without them the channel still opens, on the default port, unless Preferences turns it off.
//! See `solidcraft_ui_egui::control` and docs/control-protocol.md.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![deny(unsafe_code)]

#[cfg(not(target_os = "macos"))]
use solidcraft_viewport::app_icon;
#[cfg(target_os = "windows")]
mod cli_close;
#[cfg(target_os = "windows")]
mod cli_console;
#[cfg(test)]
mod clipboard_tests;
mod come_forward;
mod control_server;
#[cfg(target_os = "linux")]
mod desktop_chooser;
#[cfg(target_os = "linux")]
mod desktop_theme;
#[cfg(any(target_os = "windows", target_os = "macos"))]
mod desktop_transparency;
mod device_lost;
mod device_recovery;
mod gpu_probe;
#[cfg(target_os = "windows")]
mod local_zone;
#[cfg(target_os = "windows")]
mod native_crash;
#[cfg(target_os = "macos")]
mod native_crash_macos;
#[cfg(target_os = "windows")]
mod native_frame;
#[cfg(any(target_os = "macos", test))]
mod native_menu;
#[cfg(target_os = "macos")]
mod native_titlebar_macos;
mod nav_bridge;
#[cfg(target_os = "macos")]
mod open_documents;
mod open_with;
mod openaxis;
mod own_runner;
mod settings_file;
mod settings_writer;
mod single_instance;
#[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
mod space_mouse;
mod startup;
#[cfg(unix)]
mod system_quit;
mod watchdog;
#[cfg(any(target_os = "windows", test))]
mod window_fit;
mod winit_pointers;
#[cfg(all(unix, not(target_os = "macos")))]
mod x11_pointers;

use solidcraft_engine::{Session, io};
use solidcraft_ui_egui::recovery_ui::Startup;
use solidcraft_ui_egui::save_job::SaveAsEnd;
use solidcraft_ui_egui::starting::{Poll, Worker};
use solidcraft_ui_egui::{OpenFilter, Services, SolveApp};

/// Windows: put the restored window back inside the monitor's work area if it is out of reach
/// (a gone monitor, another scale, a taskbar edge). Sizes are in points, the work area in pixels.
#[cfg(target_os = "windows")]
fn fit_window_to_work_area(ctx: &egui::Context, window: &dyn raw_window_handle::HasWindowHandle) {
    use window_fit::Area;
    let Some((x, y, w, h)) = native_frame::work_area(window) else { return };
    let (outer, inner, scale, maximized) = ctx.input(|i| {
        let v = i.viewport();
        (v.outer_rect, v.inner_rect, v.native_pixels_per_point, v.maximized.unwrap_or(false) || v.fullscreen.unwrap_or(false))
    });
    let (Some(outer), Some(inner), Some(scale)) = (outer, inner, scale.filter(|s| s.is_finite() && *s > 0.0)) else { return };
    if maximized {
        return;
    }
    let work = Area::new(x as f32 / scale, y as f32 / scale, w as f32 / scale, h as f32 / scale);
    let now = Area::new(outer.min.x, outer.min.y, outer.width(), outer.height());
    let [min_w, min_h] = solidcraft_ui_egui::window_chrome::MIN_INNER_SIZE;
    let fitted = window_fit::fit(now, work, (min_w, min_h));
    if fitted != now {
        // The frame (title bar, borders) keeps its size; only the inner size follows.
        let inner_size = egui::vec2((inner.width() - (now.w - fitted.w)).max(1.0), (inner.height() - (now.h - fitted.h)).max(1.0));
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(inner_size));
        ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(fitted.x, fitted.y)));
    }
}

/// `SOLIDCRAFT_PROFILE_STARTUP=1` prints the time since launch at each startup step.
fn mark(step: &str) {
    static START: std::sync::OnceLock<(std::time::Instant, bool)> = std::sync::OnceLock::new();
    let (start, on) = START.get_or_init(|| (std::time::Instant::now(), solidcraft_engine::geom::env::var_os("PROFILE_STARTUP").is_some()));
    if *on {
        solidcraft_engine::note!("startup {:>6.0} ms  {step}", start.elapsed().as_secs_f64() * 1000.0);
    }
}

struct App {
    solve: SolveApp,
    /// The setup still to run, a step a frame, behind the starting page (#1210).
    setup: solidcraft_ui_egui::starting::Starting<App>,
    /// The viewport's shader compile, running beside the window while the start page shows (it no
    /// longer waits for it); the app waits for it when it closes (#1210).
    gpu_job: Option<solidcraft_ui_egui::starting::Worker<solidcraft_ui_egui::WgpuBuilt>>,
    /// The settings folder whose start marker clears once startup is over (`startup::started`):
    /// the first app frame presented and the 3D view's shader compile done.
    starting: Option<std::path::PathBuf>,
    /// A newly selected API is confirmed only once the first frame has been presented.
    backend_attempt: Option<(std::path::PathBuf, startup::BackendAttempt)>,
    /// A tracked full-graphics launch: `graphics.json`, where it reports that it proved itself, closed
    /// normally or lost its device (`startup::SafeGraphics`). `None` in safe graphics mode.
    safe_graphics_record: Option<std::path::PathBuf>,
    /// When this full-graphics launch reached "app up"; cleared once it proved itself.
    full_graphics_up: Option<std::time::Instant>,
    /// Frames the window has begun, the starting page's included: the first is fitted to the work
    /// area before the window shows, the second asks for the foreground.
    window_frames: u32,
    /// Painted frames begun once the setup was done; the second one means the first was presented
    /// (the start page is up). Logic-only updates and repeated layout passes do not advance startup.
    frames: u32,
    /// Startup is over: the start page was drawn and the 3D view's pipelines are compiled (or
    /// failed). Until then a crash still counts as a failed start.
    up: bool,
    /// Started over the control channel: the window doesn't ask for the foreground.
    take_focus_unwanted: bool,
    /// Coming forward after a close that asks about unsaved designs.
    come_forward: come_forward::ComeForward,
    /// The main window (`own_runner`); `None` only when the runner has none to give.
    native_window: Option<std::sync::Arc<winit::window::Window>>,
    /// The graphics device: lost, it can't draw again (`App::watch_device`, #4172).
    gpu: Option<LostWatch>,
    /// A lost device replaced in this process, on our own runner (`device_recovery`).
    recovery: device_recovery::Recovery,
    /// The designs whose unsaved changes closing couldn't keep for recovery
    /// (`recovery_ui::close`), for the notice of a restart this app forces (`Drop for App`).
    unkept: Vec<String>,
    /// Started by the setup's last step.
    #[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
    space_mouse: Option<space_mouse::SpaceMouse>,
    #[cfg(target_os = "macos")]
    native_menu: Option<native_menu::NativeMenu>,
    /// A device's own app moving the view (Preferences › Navigation, off by default).
    nav_bridge: nav_bridge::NavBridge,
    /// Rotatrix's ball over OpenAxis, with the same setting as the navigation bridge.
    openaxis: openaxis::OpenAxis,
    /// The main window's pointer events with their source, for the app's raw input stream.
    pointers: winit_pointers::WinitPointers,
    /// Where the next file dialog opens: it follows the open design (#7756).
    dialog_folder: DialogFolder,
    /// Settings go to `app.ron` in the frame they change (#8275).
    prefs_writer: PrefsWriter,
    /// The window's egui context: pointer motion between frames is hit-tested against its last
    /// pass (`window_event_repaints`).
    ctx: egui::Context,
    /// Preferences › Layout's `windows_smooth_window_drag`, as winit was given it.
    #[cfg(target_os = "windows")]
    window_move: native_frame::WindowMove,
    /// After a lost device: the first frame stores it, since the setup's frames save nothing.
    clear_stored_background: bool,
    /// A pass since the settings were last written had input that can change one (`write_settings`).
    settings_input: bool,
    /// Brackets the touchpad's swipes (winit sends pixels only for it, #15353).
    #[cfg(target_os = "windows")]
    wheel_gestures: solidcraft_ui_egui::WebWheelGestures,
    /// Hosts the Windows OpenGL surface in a borderless child HWND so its attachment state can be
    /// reconciled after device recovery or surface recreation (#2063).
    #[cfg(target_os = "windows")]
    gl_surface_host: Option<std::sync::Arc<native_frame::GlChildSurfaceHost>>,
    /// Whether the active window adapter is OpenGL (updated at startup and in `device_recreated`).
    #[cfg(target_os = "windows")]
    gl_backend_active: bool,
}

/// Flushes the stored settings with the background effect off; false when none was stored.
fn clear_stored_background(storage: &mut dyn eframe::Storage) -> bool {
    let Some(cleared) = solidcraft_ui_egui::prefs::stored(|key| storage.get_string(key)).as_deref().and_then(without_background) else {
        return false;
    };
    storage.set_string(solidcraft_ui_egui::prefs::STORAGE_KEY, cleared);
    storage.flush();
    true
}

/// `None` when no effect is stored or the settings don't read.
fn without_background(stored: &str) -> Option<String> {
    let mut prefs: serde_json::Value = serde_json::from_str(stored).ok()?;
    // Stored as `SolveApp::prefs` writes them: the Preferences fields sit under "preferences".
    let effect = prefs.get_mut("preferences")?.get_mut("background_shader")?;
    if effect.as_str().is_none_or(str::is_empty) {
        return None;
    }
    *effect = serde_json::Value::String(String::new());
    serde_json::to_string(&prefs).ok()
}

/// Settings written to the settings file soon after they change (#8275). eframe saves them
/// only every 30 s and when the window closes normally, so a change was lost whenever the app
/// did not get that far: ended from the Task Manager, stopped by a sign-out or shutdown, or
/// crashed or hung in the graphics driver on the way out.
///
/// Some settings change continuously (a panel's width while its edge is dragged), so the file
/// is written at most once per [`PrefsWriter::INTERVAL`], and a change made in between is written
/// when that interval ends.
#[derive(Default)]
struct PrefsWriter {
    /// The settings written (or read at start) last.
    written: Option<String>,
    /// The previous frame had input that can change settings: what it changed shows in this
    /// frame's settings.
    input_before: bool,
    /// When the settings were last written by this writer.
    last_write: Option<std::time::Instant>,
    /// A change waits until then to be written.
    pending_until: Option<std::time::Instant>,
}

impl PrefsWriter {
    /// The least time between two writes of the settings file.
    const INTERVAL: std::time::Duration = std::time::Duration::from_secs(1);

    /// The settings as they were read at start: they are on disk already.
    fn read(prefs: String) -> Self {
        Self { written: Some(prefs), ..Self::default() }
    }

    /// Whether this frame's settings are worth comparing: input that can change them came in this
    /// frame or the one before, or a waiting change's time has come. Pointer motion alone isn't
    /// such input; eframe's own save still catches anything else.
    fn due(&mut self, input: bool, now: std::time::Instant) -> bool {
        let due = input || self.input_before || self.pending_until.is_some_and(|at| now >= at);
        self.input_before = input;
        due
    }

    /// Compare the settings [`Self::INTERVAL`] from now (or when a check already waiting is due),
    /// for input that comes in every frame while it lasts. Returns how long that is: the caller
    /// asks for a frame then, so an idle app still writes a change.
    fn check_later(&mut self, now: std::time::Instant) -> std::time::Duration {
        self.pending_until.get_or_insert(now + Self::INTERVAL).saturating_duration_since(now)
    }

    /// Write `prefs` and flush them to disk if they differ from the settings written last and the
    /// last write is at least [`Self::INTERVAL`] old. Returns how long a change waits otherwise:
    /// the caller asks for a frame then, so an idle app still writes it.
    fn store(&mut self, storage: &mut dyn eframe::Storage, prefs: String, now: std::time::Instant) -> Option<std::time::Duration> {
        if self.written.as_deref() == Some(prefs.as_str()) {
            self.pending_until = None;
            return None;
        }
        if let Some(wait) = self.last_write.map(|at| Self::INTERVAL.saturating_sub(now.saturating_duration_since(at))).filter(|w| !w.is_zero()) {
            self.pending_until = Some(now + wait);
            return Some(wait);
        }
        storage.set_string(solidcraft_ui_egui::prefs::STORAGE_KEY, prefs.clone());
        storage.flush();
        self.written = Some(prefs);
        self.last_write = Some(now);
        self.pending_until = None;
        None
    }
}

/// A window position in physical pixels, in egui's points: what egui-winit makes of a
/// `CursorMoved`. None for a scale or position that is not a usable number.
fn pointer_in_points(x: f64, y: f64, pixels_per_point: f32) -> Option<egui::Pos2> {
    let pos = egui::pos2(x as f32, y as f32) / pixels_per_point;
    (pixels_per_point > 0.0 && pos.is_finite()).then_some(pos)
}

/// Input that can change a setting: a click, a key or typed or pasted text. Pointer motion,
/// which comes every frame while the mouse moves, cannot by itself; a wheel or a pinch, which
/// also come every frame while the view zooms or a list scrolls, are [`settles_settings_later`].
fn changes_settings(event: &egui::Event) -> bool {
    matches!(
        event,
        egui::Event::PointerButton { .. }
            | egui::Event::Key { .. }
            | egui::Event::Text(_)
            | egui::Event::Paste(_)
            | egui::Event::Cut
            | egui::Event::Ime(_)
            | egui::Event::AccessKitActionRequest(_)
    )
}

/// Input that can change a setting but comes in every frame while it lasts: a wheel (a value
/// stepped over its box) or a pinch. The settings are compared once [`PrefsWriter::INTERVAL`]
/// after it, not in each of its frames: reading them out takes about 2 ms, as long as the rest
/// of a zooming frame.
fn settles_settings_later(event: &egui::Event) -> bool {
    matches!(event, egui::Event::MouseWheel { .. } | egui::Event::Zoom(_) | egui::Event::Rotate(_))
}

impl eframe::App for App {
    /// A frame's logic. The first frames show the starting page while the setup runs behind it, a
    /// step a frame (#1210); then the app's own.
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        // The system asked the app to stop (shutdown, SIGTERM): close as a forced quit does,
        // keeping unsaved changes for recovery, since nobody is there to answer "save changes?".
        // Before the starting page returns, so a signal during the setup closes the app too.
        #[cfg(unix)]
        if system_quit::requested() {
            self.solve.force_close();
        }
        #[cfg(target_os = "windows")]
        self.reconcile_gl_titlebar(ctx);
        // The window shows with its first frame: the starting page, before the slow setup.
        let mut setup = std::mem::take(&mut self.setup);
        let starting = setup.logic(self, ctx);
        self.setup = setup;
        if starting {
            self.watch_device();
            self.solve.apply_preferences(ctx);
            // Closed from the starting page: there is nothing to save yet, so the window closes,
            // and a close the user asked for is no failed start. One the app made itself (a lost
            // device) still is, unless memory ran out (#23651).
            if ctx.input(|i| i.viewport().close_requested())
                && let Some(dir) = self.starting.take()
            {
                startup::closed_while_starting(
                    &dir,
                    self.gpu.as_ref().is_none_or(|g| g.lost_at.is_none() || device_lost::is_out_of_memory(Some(&g.reason))),
                );
            }
            if self.solve.ready_to_quit() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            return;
        }
        // `ui.gpu_fixture lose_device`: the window device's loss is reported as its lost callback
        // reports a driver reset. The device itself is not destroyed: `Device::destroy` on
        // Direct3D 12 leaves the device's objects waiting on work that never finishes, so dropping
        // them never returns, which a driver reset (a removed device) doesn't do.
        if std::mem::take(&mut self.solve.graphics.lose_device)
            && let Some(gpu) = &self.gpu
        {
            log::warn!("graphics: the window's device is reported lost, as ui.gpu_fixture asked");
            gpu.lost.mark("Lost: ui.gpu_fixture");
        }
        self.watch_device();
        self.continue_recovery(ctx);
        self.prove_full_graphics(ctx);
        // The design on screen is the one whose commands a crash report replays.
        self.solve.session.crash_journal = solidcraft_engine::crash::enabled();
        // The OS closing the window (Alt+F4, Cmd+Q, the window manager): ask about unsaved
        // designs first; the window closes once they are answered (`quit_requested`).
        if ctx.input(|i| i.viewport().close_requested()) && !self.solve.ready_to_quit() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            if !self.solve.quit_requested {
                solidcraft_ui_egui::documents::request_quit(&mut self.solve);
            }
            // Closed from the taskbar or a window switcher while another app had the focus: the
            // "save changes?" prompt is only seen once the window comes forward.
            if !self.solve.quit_requested {
                self.come_forward.start(std::time::Instant::now());
            }
        }
        // The field, not `window_handle`: `come_forward` is borrowed mutably beside it.
        let window: &dyn raw_window_handle::HasWindowHandle = match &self.native_window {
            Some(window) => window.as_ref(),
            None => &*frame,
        };
        self.come_forward.tick(ctx, window);
        // X11: the pen and mouse devices for the raw input stream, once the window is there.
        #[cfg(all(unix, not(target_os = "macos")))]
        let wake = ctx.clone();
        #[cfg(all(unix, not(target_os = "macos")))]
        self.pointers.attach_x11(window, move || wake.request_repaint());
        self.solve.desktop_pen_reader = self.pointers.reads_pens();
        #[cfg(target_os = "macos")]
        if !self.solve.file_picker_busy() {
            self.solve.open_handed_files(open_documents::take().into_iter().map(|f| (f, false)));
        }
        // Files other launches handed over (single_instance.rs).
        if !self.solve.file_picker_busy() {
            self.solve.open_handed_files(single_instance::take());
            // Workshop links: from this launch's command line, another launch or macOS.
            for link in single_instance::take_links() {
                solidcraft_ui_egui::workshop::open_link(&mut self.solve, ctx, &link);
            }
        }
        #[cfg(target_os = "macos")]
        if let Some(menu) = &mut self.native_menu {
            menu.tick(&mut self.solve, ctx);
        }
        self.solve.logic(ctx);
        // Whether the window draws while it is dragged by its title bar: winit has it at once.
        #[cfg(target_os = "windows")]
        self.window_move.follow(self.solve.preferences.windows_smooth_window_drag);
        // The file chooser that opened is not the desktop's own: the user has to be told (#10159).
        #[cfg(target_os = "linux")]
        if let Some((reason, failed)) = desktop_chooser::take_reason() {
            let text = self.solve.tr_by_id(reason).to_string();
            self.solve.set_status(text, failed);
        }
        self.dialog_folder.design(self.solve.session.path.as_deref());
        self.dialog_folder.settings(&self.solve.preferences.designs_folder, &self.solve.preferences.exports_folder);
        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
        if let Some(space_mouse) = &mut self.space_mouse {
            // A file picker holds the 3D mouse, but smed's display still learns that the focus left.
            // So does a device app sending a 3D mouse's input: its device is the one read until it goes.
            if self.solve.file_picker_busy() || self.nav_bridge.reads_3d_mouse() || self.openaxis.reads_3d_mouse() {
                space_mouse.show_display(&self.solve, ctx);
            } else {
                space_mouse.tick(&mut self.solve, ctx);
            }
        }
        // Every frame, so switching the bridge off reaches the reader while a picker is open too.
        self.nav_bridge.tick(&mut self.solve, ctx);
        // After the bridge: it names its own app for Preferences first.
        self.openaxis.tick(&mut self.solve, ctx);
        if self.solve.ready_to_quit() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else if self.solve.quit_requested {
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
        }
    }
    /// The frame's input before egui reads it: queued pointer motion joined, the release of a
    /// press handed to a window move or resize, the macOS menu and full-screen fixes, the 3D
    /// mouse, then the app's own hook.
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        // Before anything adds events: the platform's queued pointer motion, joined.
        solidcraft_ui_egui::window_chrome::collapse_pointer_motion(ctx, raw);
        // Then the release of a press the last frame handed to a window move or resize (#13334).
        solidcraft_ui_egui::window_chrome::release_press_taken_by_os(ctx, raw);
        // A native dialog or lost focus may have kept a release (#16460).
        solidcraft_ui_egui::window_chrome::release_stale_input(ctx, raw);
        // Windows touchpad: winit sends its two-finger scroll as pixels, which this brackets (#15353).
        #[cfg(target_os = "windows")]
        {
            let now = raw.time.unwrap_or_else(|| ctx.input(|i| i.time));
            if let Some(delay) = self.wheel_gestures.update(raw, now, self.solve.preferences.browser_scroll_wheel) {
                ctx.request_repaint_after(delay);
            }
        }
        // Wayland shows the last program's cursor until the window sets its own again (#16581).
        solidcraft_ui_egui::window_chrome::reapply_cursor_on_return(ctx, raw);
        // The user may have adjusted the speed in System Settings while we were inactive.
        #[cfg(target_os = "macos")]
        if raw.events.contains(&egui::Event::WindowFocused(true)) {
            macos_double_click_interval(ctx, objc2_app_kit::NSEvent::doubleClickInterval());
        }
        #[cfg(target_os = "macos")]
        if let Some(menu) = &mut self.native_menu {
            menu.raw_input_hook(&mut self.solve, ctx, raw);
        }
        #[cfg(target_os = "macos")]
        macos_fullscreen_title_bar();
        // Before the app's own hook, which adds the control channel's events.
        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
        let read = self.space_mouse.as_mut().map(|space_mouse| {
            space_mouse.raw_input_hook(self.solve.preferences.space_mouse_enabled, raw);
            space_mouse.buttons()
        });
        #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
        let read: Option<solidcraft_ui_egui::space_mouse::Buttons> = None;
        // The 3D mouse's buttons, before the app reads the frame: Esc and held modifiers join its input.
        // A device app's keys instead while it is the 3D mouse read; the reader's are taken all the same,
        // so a press made meanwhile isn't run once the app goes.
        if let Some(seen) = self.nav_bridge.buttons().or_else(|| self.openaxis.buttons()).or(read) {
            solidcraft_ui_egui::space_mouse::buttons_hook(&mut self.solve, ctx, seen, raw);
        }
        self.solve.raw_input_hook_with_input(ctx, raw, self.pointers.take(ctx.pixels_per_point()));
    }
    /// A frame's UI: the starting page while the setup runs (in the saved language and fonts),
    /// then the app's, whose changed settings are written soon after (#8275).
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        // Logic-only control updates cannot present a frame or complete startup.
        let ctx = ui.ctx();
        if self.window_frames < 2 && ctx.current_pass_index() == 0 {
            self.window_frames += 1;
            // Before the window is shown: its title bar must be within reach (window_fit.rs).
            #[cfg(target_os = "windows")]
            if self.window_frames == 1 {
                let window: &dyn raw_window_handle::HasWindowHandle = match &self.native_window {
                    Some(window) => window.as_ref(),
                    None => &*frame,
                };
                fit_window_to_work_area(ctx, window);
            }
            mark(if self.window_frames == 1 { "first frame begins" } else { "second frame begins (first presented)" });
            ctx.request_repaint();
            // The window is shown only once its first frame is presented, and Windows then keeps
            // a window of a process started from a shortcut or an installer behind the others. Ask
            // for the foreground once, now that it is on screen; never again, so later frames don't
            // take the focus from whatever the user moved to. Automation over the control channel
            // keeps the focus where it is.
            if self.window_frames == 2 && !self.take_focus_unwanted {
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
        }
        if !self.setup.done() {
            let _language = self.solve.prepare_text(ui.ctx());
            self.setup.ui(ui);
            return;
        }
        if let Some(window) = &self.native_window {
            let monitors = || {
                let primary = window.primary_monitor();
                window
                    .available_monitors()
                    .map(|monitor| {
                        let position = monitor.position();
                        let size = monitor.size();
                        solidcraft_ui_egui::panel_runtime::NativeMonitor {
                            name: monitor.name(),
                            bounds: egui::Rect::from_min_size(
                                egui::pos2(position.x as f32, position.y as f32),
                                egui::vec2(size.width as f32, size.height as f32),
                            ),
                            scale: monitor.scale_factor() as f32,
                            primary: primary.as_ref() == Some(&monitor),
                        }
                    })
                    .collect()
            };
            self.solve.refresh_panel_monitors(monitors);
            solidcraft_ui_egui::view_windows::refresh_displays(&mut self.solve, monitors);
        }
        // Only painted passes count: a logic-only control update presents nothing (#743).
        if self.frames < 2 && ctx.current_pass_index() == 0 {
            self.frames += 1;
            // A second frame right away, which means the first was presented: the start page is up.
            ctx.request_repaint();
            if self.frames == 2 {
                mark("start page up (first app frame presented)");
                // A DMG install has no installer step: put solidcraft-cli on PATH, quietly.
                // A system out of threads skips it: the next launch tries again (#26214).
                #[cfg(target_os = "macos")]
                if let Err(e) = solidcraft_ui_egui::worker::spawn("cli link", solidcraft_ui_egui::cli_link::install_on_launch) {
                    log::warn!("solidcraft-cli was not linked onto PATH: {e}");
                }
                // Automation runs (a control port was asked for) leave the user's AI apps alone.
                if !self.take_focus_unwanted {
                    solidcraft_ui_egui::ai_connect::begin(&mut self.solve);
                    solidcraft_ui_egui::agent_chat::begin(&mut self.solve);
                }
                if !self.setup.settled() {
                    solidcraft_engine::crash::phase("viewport pipelines (shader compile)");
                }
            }
        }
        // Startup is over once the 3D view's shader compile, running beside the start page, is
        // done too: a driver that crashes in it still counts as a failed start (safe mode, the
        // backend retry), and a new graphics API is confirmed only once it drew the view.
        if !self.up && self.frames >= 2 && self.setup.settled() {
            self.up = true;
            solidcraft_ui_egui::recovery_ui::app_up(&mut self.solve);
            mark("app up (3D view ready)");
            solidcraft_engine::crash::phase(solidcraft_engine::crash::RUNNING);
            if let Some((path, attempt)) = self.backend_attempt.take()
                && let Err(reason) = startup::confirm_backend_start(&path, &attempt)
            {
                log::warn!("graphics: could not confirm the startup choice: {reason}");
                self.solve.set_status(reason, true);
            }
            if let Some(dir) = self.starting.take() {
                startup::started(&dir);
            }
            // The minute that proves full graphics runs from here (`prove_full_graphics`).
            if self.safe_graphics_record.is_some() {
                self.full_graphics_up = Some(std::time::Instant::now());
            } else {
                startup::launch_over();
            }
        }
        solidcraft_ui_egui::view_windows::prepare(&mut self.solve, ui.ctx());
        content_ui(&mut self.solve, ui);
        solidcraft_ui_egui::view_windows::show(&mut self.solve, ui.ctx(), frame.wgpu_render_state());
        self.solve.retain_view_pictures(frame.wgpu_render_state());
        // After the frame's UI, so a setting changed in it (Preferences' OK) is written now.
        let now = std::time::Instant::now();
        let (input, later) = ui.input(|i| (i.events.iter().any(changes_settings), i.events.iter().any(settles_settings_later)));
        if later {
            ui.ctx().request_repaint_after(self.prefs_writer.check_later(now));
        }
        // The runner writes them once the pass is done (`write_settings`).
        self.settings_input |= input;
    }
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        let prefs = match self.prefs_for_storage(storage) {
            Ok(prefs) => prefs,
            Err(reason) => {
                log::warn!("Settings were not written: {reason}");
                return;
            }
        };
        storage.set_string(solidcraft_ui_egui::prefs::STORAGE_KEY, prefs.clone());
        self.prefs_writer.written = Some(prefs);
        #[cfg(feature = "usage-stats")]
        storage.set_string(solidcraft_ui_egui::usage_stats::STORAGE_KEY, self.solve.usage_stats_for_storage());
    }
    /// The app is closing: work still running beside the window ends first, then the session.
    fn on_exit(&mut self) {
        // The quit is under way: a crash from here on (a driver tearing down) starts nothing again.
        watchdog::leaving();
        // Before the picture captures close below: a recent design whose build then finds no renderer is one cut off,
        // not one without a picture. The mark it leaves has until `start_next` to go.
        self.solve.stop_home_pictures(std::time::Duration::ZERO);
        // Closed from the start page before the 3D view was ready: as a close from the starting
        // page, a close the user asked for is no failed start (#1210), nor is an OOM loss (#23651).
        if let Some(dir) = self.starting.take() {
            startup::closed_while_starting(
                &dir,
                self.gpu.as_ref().is_none_or(|g| g.lost_at.is_none() || device_lost::is_out_of_memory(Some(&g.reason))),
            );
        }
        // A full-graphics launch closing normally did not fail (a lost device took the record).
        if self.gpu.as_ref().is_none_or(|g| g.lost_at.is_none())
            && let Some(path) = self.safe_graphics_record.take()
            && let Err(reason) = startup::update_safe_graphics(&path, startup::SafeGraphics::closed_normally)
        {
            log::warn!("graphics: safe graphics record not saved: {reason}");
        }
        // Start shader-compile wait, picture-capture gate close, and parallel agent-process
        // shutdown concurrently before flushing saves and recovery snapshots (#25422). A wait the
        // system gives no thread is done here, first: the saves below still happen (#26214).
        let gpu_wait = self.gpu_job.take().and_then(|job| {
            solidcraft_ui_egui::worker::spawn_or_run("shader compile wait", move || {
                if !job.wait(std::time::Duration::from_secs(10)) {
                    log::warn!("the viewport's shader compile was still running as the app closed");
                }
            })
        });
        let capture_wait = solidcraft_ui_egui::worker::spawn_or_run("picture capture wait", || {
            // Pictures still being drawn off the window thread (Home cards, file previews) end
            // before the GPU is torn down: one drawn while the process exits can crash the driver.
            if !solidcraft_engine::capture::close(std::time::Duration::from_secs(5)) {
                log::warn!("a picture was still being drawn as the app closed");
            }
        });
        let agent_waits = solidcraft_ui_egui::agent_chat::begin_shutdown(&mut self.solve);
        // A save still being written ends before recovery decides what to keep.
        solidcraft_ui_egui::save_job::tick(&mut self.solve, true);
        self.unkept = solidcraft_ui_egui::recovery_ui::close(&mut self.solve);
        for design in &self.unkept {
            log::error!("recovery: unsaved changes not kept: {design}");
            solidcraft_engine::note!("SolidCraft: unsaved changes not kept for recovery: {design}");
        }
        // A GPU path tracer setup still running did not stop the app (#9236), and a GPU path
        // render ends before the GPU is torn down (#26384).
        solidcraft_ui_egui::render_workspace::close(&mut self.solve);
        solidcraft_ui_egui::open_elsewhere::close(&mut self.solve);
        // Ensure shader compile, picture captures, and all child agents have finished before
        // `painter.destroy()` and `Drop for App` tear down GPU resources or restart.
        if let Some(handle) = gpu_wait {
            let _ = handle.join();
        }
        if let Some(handle) = capture_wait {
            let _ = handle.join();
        }
        for handle in agent_waits {
            let _ = handle.join();
        }
        // The background programs quitting ended, so that an update can replace the
        // installation (update::at_quit): gone before the next start begins.
        if let Some(handle) = solidcraft_ui_egui::update::at_quit::take_ending(&mut self.solve) {
            let _ = handle.join();
        }
        // Before a restart (`App::start_next`) starts the next instance, which would otherwise get
        // nothing from the 3D mouse driver (`solidcraft_3dx_client::stop`).
        #[cfg(target_os = "macos")]
        solidcraft_3dx_client::stop();
        solidcraft_engine::crash::end_session();
        // The next start (after a lost device, or into an update) begins once the window is gone
        // (`App::start_next`), when the settings are on disk. The Windows installer's command has
        // started already (`App::closing`) and waits for this process to end.
    }
}

impl Drop for App {
    /// eframe drops its settings storage first, which waits for `app.ron` to be written, then the
    /// app, then the window and its GPU surface. So the next start begins here: started from
    /// `on_exit`, it read `app.ron` while the old process was still writing it, found it
    /// unreadable and moved it aside, resetting every setting (#9044).
    fn drop(&mut self) {
        self.start_next();
    }
}

impl App {
    /// Ends the process once the window has closed and the settings are on disk. Everything else
    /// left is memory, which the system takes back at once: freeing a large design piece by piece
    /// kept the process running for minutes with no window.
    fn leave(&mut self) -> ! {
        self.start_next();
        self.solve.finish_gpu_work();
        end_process()
    }

    /// The next start, after a lost device or into an update or a graphics restart, if one is due.
    fn start_next(&mut self) {
        self.solve.stop_home_pictures(std::time::Duration::from_millis(500));
        // A successor started below with design files would otherwise hand them back to this
        // closing window and end (#19340).
        single_instance::stop();
        startup::launch_over();
        if let Some(gpu) = &self.gpu
            && let Some(lost_at) = gpu.lost_at
        {
            let software = device_lost::restart_on_software(gpu.after_loss, gpu.cpu_renderer, Some(&gpu.reason));
            device_lost::restart(software, lost_at, &gpu.reason, &self.unkept);
            // The window's GPU surface is still to be dropped, and on a lost device that may
            // never return (#9044).
            device_lost::end();
        }
        // Restart only after eframe has flushed settings. Graphics restarts also reopen
        // the saved designs collected by the normal quit flow.
        let graphics_restart = solidcraft_ui_egui::update::take_graphics_restart(&mut self.solve);
        if let Some((program, args)) = solidcraft_ui_egui::update::take_launch(&mut self.solve) {
            let command = if graphics_restart {
                graphics_restart_command(&program, &args, &self.solve.preferences.open_designs)
            } else {
                let mut command = std::process::Command::new(&program);
                command.args(&args);
                command
            };
            spawn_next(command, &program);
        }
    }

    /// SolidCraft is closing and its window still shows: start the command that runs a downloaded
    /// installer, so Windows opens the installer's permission prompt in front. Started from
    /// `start_next`, with no window left, the prompt opened behind other programs. After a lost
    /// device nothing is installed: `start_next` starts this version again.
    #[cfg(windows)]
    fn closing(&mut self) {
        if self.gpu.as_ref().is_none_or(|gpu| gpu.lost_at.is_none())
            && let Some((program, args)) = solidcraft_ui_egui::update::take_installer(&mut self.solve)
        {
            let mut command = std::process::Command::new(&program);
            command.args(&args);
            spawn_next(command, &program);
        }
    }
}

/// Start what follows this run (`program`, as `command`), not tied to this process.
fn spawn_next(mut command: std::process::Command, program: &std::path::Path) {
    // This launch's notices aren't the next one's.
    command.env_remove(startup::UNKEPT_ENV);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Its own process group, and no console (the PowerShell that waits for an installer is
        // hidden; the app itself is detached).
        let hidden_shell = program.file_stem().is_some_and(|n| n.eq_ignore_ascii_case("powershell"));
        command.creation_flags(0x0000_0200 | if hidden_shell { 0x0800_0000 } else { 0x0000_0008 });
    }
    if let Err(e) = command.spawn() {
        log::error!("update: starting {}: {e}", program.display());
    }
}

/// A UI restart applies the saved API instead of inheriting this session's recovery
/// overrides. Explicit developer overrides remain authoritative.
fn graphics_restart_command(program: &std::path::Path, args: &[String], designs: &[String]) -> std::process::Command {
    let mut command = std::process::Command::new(program);
    command.args(args).args(designs);
    for variable in [
        startup::RETRY_BACKEND_ENV,
        startup::FALLBACK_NOTE_ENV,
        startup::RENDERER_ENV,
        startup::SAFE_MODE_ENV,
        device_lost::LOST_ENV,
        device_lost::REASON_ENV,
    ] {
        command.env_remove(variable);
    }
    command
}

/// Re-enter an AppImage through its outer executable only when this process actually lives
/// in that image's mount. An inherited APPIMAGE from another application is not our launcher.
fn graphics_restart_program(
    exe: Option<&std::path::Path>,
    appimage: Option<&std::ffi::OsStr>,
    appdir: Option<&std::ffi::OsStr>,
    is_file: impl Fn(&std::path::Path) -> bool,
) -> Option<std::path::PathBuf> {
    let exe = exe?;
    if let (Some(image), Some(directory)) = (appimage, appdir) {
        let image = std::path::Path::new(image);
        let directory = std::path::Path::new(directory);
        if image.is_absolute() && directory.is_absolute() && exe.starts_with(directory) && is_file(image) {
            return Some(image.to_path_buf());
        }
    }
    Some(exe.to_path_buf())
}

/// Keep launch-scoped settings through a UI restart. Safe mode and the sample are one-shot;
/// original file arguments are replaced by the current saved tabs at shutdown. A launch for a
/// `solidcraft://` link ([`startup::open_url_argument`]) applied none of its other arguments, so
/// its restart keeps none either.
fn graphics_restart_args(args: impl IntoIterator<Item = String>) -> Vec<String> {
    let args: Vec<String> = args.into_iter().collect();
    if startup::open_url_argument(args.iter().map(std::ffi::OsString::from)).is_some() {
        return Vec::new();
    }
    let mut retained = Vec::new();
    let mut args = args.into_iter();
    while let Some(argument) = args.next() {
        match argument.as_str() {
            "--control" | "--theme-file" | "--max-file-size" => {
                if let Some(value) = args.next() {
                    retained.extend([argument, value]);
                }
            }
            value if value.starts_with("--max-file-size=") => retained.push(argument),
            _ => {}
        }
    }
    retained
}

/// The window's graphics device, watched for its loss.
struct LostWatch {
    lost: solidcraft_ui_egui::gpu::DeviceLost,
    /// Whether this launch already followed a recent non-OOM device loss.
    after_loss: bool,
    /// Whether this launch runs on the software renderer.
    cpu_renderer: bool,
    /// When the loss was seen: the app is closing to start again.
    lost_at: Option<u64>,
    /// Why, as wgpu said it: passed to the next start ([`device_lost::REASON_ENV`]).
    reason: String,
}

impl App {
    /// Pointer motion over a still 3D view that lights up nothing new paints no frame: the view
    /// would draw the same picture again (`viewport::follow_pointer_without_frame`, which keeps
    /// the hover at the pointer). The motion still reaches the next frame. Any other event keeps
    /// the runner's answer, as does every event of another window (the runner asks about the main
    /// window's alone).
    pub(crate) fn window_event_repaints(&mut self, event: &winit::event::WindowEvent) -> Option<bool> {
        // Every pointer event goes to the raw input stream first, source and all; the answer below
        // is only about painting.
        self.pointers.note(event, self.ctx.pixels_per_point());
        let winit::event::WindowEvent::CursorMoved { position, .. } = event else {
            return None;
        };
        let pos = pointer_in_points(position.x, position.y, self.ctx.pixels_per_point())?;
        solidcraft_ui_egui::viewport::follow_pointer_without_frame(&mut self.solve, &self.ctx, pos).then_some(false)
    }
    /// Raw mouse motion (not tied to a window) paints no frame while the 3D view is quiet: the
    /// window's own pointer motion decides then, above.
    pub(crate) fn device_event_repaints(&mut self, event: &winit::event::DeviceEvent) -> Option<bool> {
        let quiet = matches!(event, winit::event::DeviceEvent::MouseMotion { .. }) && self.solve.viewport.quiet_motion.is_some();
        quiet.then_some(false)
    }

    /// Write a pass's settings changes to the settings file (#8275): the window runner calls it with
    /// its file after each pass (`own_runner`).
    pub(crate) fn write_settings(&mut self, ctx: &egui::Context, storage: &mut dyn eframe::Storage, now: std::time::Instant) {
        if std::mem::take(&mut self.clear_stored_background) {
            clear_stored_background(storage);
        }
        let input = std::mem::take(&mut self.settings_input);
        if self.prefs_writer.due(input, now)
            && let Ok(prefs) = self.prefs_for_storage(storage)
            && let Some(wait) = self.prefs_writer.store(storage, prefs, now)
        {
            ctx.request_repaint_after(wait);
        }
    }
    fn prefs_for_storage(&self, storage: &dyn eframe::Storage) -> Result<String, String> {
        self.solve.try_prefs().or_else(|reason| {
            log::warn!("Panel layout changes were not saved: {reason}");
            let previous = solidcraft_ui_egui::prefs::stored(|key| storage.get_string(key));
            self.solve.prefs_with_stored_panel_layout(previous.as_deref())
        })
    }

    /// The graphics device was lost (#4172): the window can't draw again, so close, keeping
    /// unsaved changes for recovery as a forced quit does (the window can't ask about them), and
    /// start again once closed ([`device_lost::restart`]).
    fn watch_device(&mut self) {
        // Its window buffers can't be filled any more, though wgpu keeps it (#42766).
        if let Some(gpu) = &self.gpu
            && self.recovery.reset.as_ref().is_some_and(|reset| reset.take_unusable())
        {
            gpu.lost.mark(device_lost::unusable(self.up));
        }
        let Some(gpu) = self.gpu.as_mut().filter(|g| g.lost_at.is_none() && g.lost.is_lost()) else { return };
        let reason = gpu.lost.reason().unwrap_or_default();
        let oom = device_lost::is_out_of_memory(Some(&reason));
        // On our own runner, once the app is up: a new device for the same windows, and the app
        // keeps everything (`device_recovery`).
        if self.up && self.recovery.available() {
            let software = self.recovery.lost();
            log::error!("graphics: the device was lost ({reason}); making a new one (loss {} this session)", self.recovery.losses);
            solidcraft_engine::note!("SolidCraft graphics: the device was lost ({reason}); making a new one, software requested {software}");
            // No crash: the session goes on and nothing closed. The loss is still kept, as a report
            // of its own kind (`device_lost_recovered`, with the renderer), so it can be counted.
            solidcraft_engine::crash::device_lost_recovered(&reason);
            solidcraft_engine::crash::phase(&format!("graphics device lost, making a new one: {reason}"));
            // A full-graphics launch that lost its device failed, recovered or not.
            self.full_graphics_up = None;
            if let Some(path) = self.safe_graphics_record.take() {
                let update = if oom { startup::SafeGraphics::closed_normally } else { startup::SafeGraphics::lost_device };
                if let Err(reason) = startup::update_safe_graphics(&path, update) {
                    log::warn!("graphics: safe graphics record not saved: {reason}");
                }
            }
            startup::launch_over();
            gpu.reason = reason;
            self.recovery.lost = self.gpu.take();
            self.recovery.setup = None;
            self.gpu_job = None;
            return;
        }
        log::error!("graphics: the device was lost ({reason}); closing to start again");
        solidcraft_engine::note!("SolidCraft graphics: the device was lost ({reason}); starting again");
        // A report the next start offers, as it does a crash's, with this run's renderer and log
        // (before the step below, which would read as a startup step in it).
        solidcraft_engine::crash::device_lost(&reason);
        solidcraft_engine::crash::phase(&format!("graphics device lost: {reason}"));
        gpu.lost_at = Some(device_lost::now_secs());
        gpu.reason = reason;
        self.solve.force_close();
        // A full-graphics launch that lost its device to a driver reset failed, even after it
        // proved itself. An out-of-memory loss is not a driver failure: clear the trial flag
        // instead of forcing the next launch onto software rendering (#23651).
        if let Some(path) = self.safe_graphics_record.take() {
            let update = if oom { startup::SafeGraphics::closed_normally } else { startup::SafeGraphics::lost_device };
            if let Err(reason) = startup::update_safe_graphics(&path, update) {
                log::warn!("graphics: safe graphics record not saved: {reason}");
            }
        }
    }

    /// The runner made a new device after a loss (`device_recovery`): watch it and set the 3D view
    /// up on it as the start did. None could be made: close and start again, as before.
    pub(crate) fn device_recreated(&mut self, render_state: Option<&eframe::egui_wgpu::RenderState>) {
        let Some(rs) = render_state else {
            log::error!("graphics: no new device could be made; closing to start again");
            solidcraft_engine::note!("SolidCraft graphics: no new device could be made; starting again");
            if let Some(lost) = self.recovery.lost.take() {
                lost.lost.mark("no new device could be made");
                self.gpu = Some(lost);
            }
            self.recovery.reset = None;
            self.watch_device();
            return;
        };
        let message = self.recovery.replaced(&mut self.solve.graphics, rs.adapter.get_info().device_type);
        let after_loss = self.recovery.lost.as_ref().is_none_or(|l| l.after_loss);
        solidcraft_ui_egui::gpu::log_window_errors(rs);
        self.gpu = Some(LostWatch {
            lost: solidcraft_ui_egui::gpu::watch_window(rs, 1).lost,
            after_loss,
            cpu_renderer: self.solve.graphics.software,
            lost_at: None,
            reason: String::new(),
        });
        self.recovery.lost = None;
        self.solve.device_replaced();
        let inputs = self.recovery.inputs;
        let saved_samples = recovery_msaa(self.solve.services.graphics_path.as_deref(), inputs.safe_mode);
        let setup = gpu_setup(&mut self.solve, rs, saved_samples, inputs.safe);
        self.recovery.setup = Some(setup);
        #[cfg(target_os = "windows")]
        {
            self.gl_backend_active = rs.adapter.get_info().backend == eframe::wgpu::Backend::Gl;
            let ctx = self.ctx.clone();
            self.reconcile_gl_titlebar(&ctx);
        }
        log::warn!("graphics: {message}");
        self.solve.set_status(message, false);
    }

    /// Reconciles custom title-bar state after startup (device recovery or surface recreation):
    /// if a Windows OpenGL surface fell back to presenting directly on the parent window, drop the
    /// custom title bar and restore OS decorations (#2063, #22530).
    #[cfg(target_os = "windows")]
    fn reconcile_gl_titlebar(&mut self, ctx: &egui::Context) {
        if !self.solve.custom_titlebar || !self.gl_backend_active {
            return;
        }
        let hosted = self.gl_surface_host.as_ref().is_some_and(|host| host.root_hosted());
        if startup::system_title_bar_for_adapter(true, eframe::wgpu::Backend::Gl, hosted) {
            self.solve.custom_titlebar = false;
            self.solve.native_resize_border = false;
            if let Some(window) = &self.native_window {
                native_frame::uninstall(window.as_ref());
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(true));
            solidcraft_engine::note!("SolidCraft window: OpenGL child surface unavailable; using the system title bar");
        }
    }

    /// The 3D view's setup on a new device, a step a frame until it is done (`view_step`).
    fn continue_recovery(&mut self, ctx: &egui::Context) {
        let Some(setup) = self.recovery.setup.take() else { return };
        if view_step(self, ctx, &setup) {
            // Running again: a crash from now on is no startup crash.
            solidcraft_engine::crash::phase(solidcraft_engine::crash::RUNNING);
        } else {
            self.recovery.setup = Some(setup);
        }
    }

    /// A full-graphics launch that has run [`startup::FULL_GRAPHICS_PROOF`] since "app up"
    /// without losing its device clears the failures before it (`startup::SafeGraphics::proved`).
    fn prove_full_graphics(&mut self, ctx: &egui::Context) {
        let Some(up) = self.full_graphics_up else { return };
        let Some(left) = startup::FULL_GRAPHICS_PROOF.checked_sub(up.elapsed()).filter(|left| !left.is_zero()) else {
            self.full_graphics_up = None;
            if let Some(path) = &self.safe_graphics_record
                && let Err(reason) = startup::update_safe_graphics(path, startup::SafeGraphics::proved)
            {
                log::warn!("graphics: safe graphics record not saved: {reason}");
            }
            startup::launch_over();
            return;
        };
        ctx.request_repaint_after(left);
    }
}

/// Where the next file dialog opens (#7756): the folder of the file last chosen in one, or of the
/// design last opened or saved, whichever came last. Linux dialogs otherwise open in the home
/// folder every time; macOS and Windows remember a folder of their own, which this agrees with.
#[derive(Clone, Default)]
struct DialogFolder(std::sync::Arc<std::sync::Mutex<DialogFolderState>>);

#[derive(Default)]
struct DialogFolderState {
    folder: Option<std::path::PathBuf>,
    /// The open design's path when last looked at, to notice another design opened or saved.
    design: Option<String>,
    /// Settings › Design › Designs folder (`designs_folder`): where a design never saved is saved.
    designs: Option<std::path::PathBuf>,
    /// Settings › Design › Exports folder (`exports_folder`): where other files are saved (#5522).
    exports: Option<std::path::PathBuf>,
    /// The folder last chosen in an export dialog while an Exports folder is set: the next export
    /// opens there, not beside a design opened since.
    export_chosen: Option<std::path::PathBuf>,
}

/// What a file dialog is for, which decides the folder it opens in.
#[derive(Clone, Copy, Debug, PartialEq)]
enum DialogKind {
    /// Open, or pick a file to read: the folder last used.
    Open,
    /// Save a design (Save, Save As).
    Design,
    /// Save any other file: an export, a mesh, a drawing, parameters.
    Export,
}

/// A folder setting as a path: `None` when it is empty.
fn folder_setting(value: &str) -> Option<std::path::PathBuf> {
    let value = value.trim();
    (!value.is_empty()).then(|| std::path::PathBuf::from(value))
}

/// The parent folder of a file, when it names one.
fn parent_folder(file: &std::path::Path) -> Option<std::path::PathBuf> {
    file.parent().filter(|f| !f.as_os_str().is_empty()).map(std::path::Path::to_path_buf)
}

impl DialogFolder {
    /// A file was chosen in a dialog: the next one opens in its folder.
    fn chosen(&self, file: &std::path::Path) {
        if let Some(folder) = parent_folder(file) {
            self.remember(&folder);
        }
    }

    /// A folder was chosen: the next dialog opens in that folder, not in its parent.
    fn chosen_folder(&self, folder: &std::path::Path) {
        if !folder.as_os_str().is_empty() {
            self.remember(folder);
        }
    }

    fn remember(&self, folder: &std::path::Path) {
        if let Ok(mut state) = self.0.lock() {
            state.folder = Some(folder.to_path_buf());
        }
    }

    /// The Designs and Exports folder settings, every frame. Changing the Exports folder forgets
    /// the folder chosen in an export dialog, so the next export opens in the new one.
    fn settings(&self, designs: &str, exports: &str) {
        let Ok(mut state) = self.0.lock() else { return };
        state.designs = folder_setting(designs);
        let exports = folder_setting(exports);
        if state.exports != exports {
            state.exports = exports;
            state.export_chosen = None;
        }
    }

    /// The open design's path, every frame: a design opened or saved somewhere else moves the
    /// next dialog to its folder; the same design again leaves a folder chosen since alone.
    fn design(&self, path: Option<&str>) {
        let Ok(mut state) = self.0.lock() else { return };
        if state.design.as_deref() == path {
            return;
        }
        state.design = path.map(str::to_string);
        if let Some(folder) = path.and_then(|p| std::path::Path::new(p).parent()).filter(|f| !f.as_os_str().is_empty()) {
            state.folder = Some(folder.to_path_buf());
        }
    }

    /// A dialog's answer as a path, its folder remembered for the next dialog.
    fn answer(&self, kind: DialogKind, picked: Option<rfd::FileHandle>) -> Option<String> {
        let picked = picked?;
        self.picked(kind, picked.path());
        solidcraft_bookmarks::remember(picked.path());
        Some(picked.path().to_string_lossy().into_owned())
    }

    /// A dialog's answer of several files as paths, their folder remembered for the next dialog.
    fn answer_all(&self, picked: Option<Vec<rfd::FileHandle>>) -> Vec<String> {
        let picked = picked.unwrap_or_default();
        if let Some(first) = picked.first() {
            self.chosen(first.path());
        }
        picked.iter().for_each(|p| solidcraft_bookmarks::remember(p.path()));
        picked.iter().map(|p| p.path().to_string_lossy().into_owned()).collect()
    }

    /// A file was chosen in a dialog of this kind: remember its folder for the next one. A design's
    /// is remembered once the file is written ([`Self::save_as_ended`]): the folder may refuse it.
    fn picked(&self, kind: DialogKind, file: &std::path::Path) {
        if kind == DialogKind::Design {
            return;
        }
        self.chosen(file);
        if kind == DialogKind::Export
            && let (Some(folder), Ok(mut state)) = (parent_folder(file), self.0.lock())
        {
            state.export_chosen = Some(folder);
        }
    }

    /// A Save As ended (#36253). The folder that took the file is remembered. One that refused it
    /// is not: the next dialog opens in the folder used before. With none, the system would choose,
    /// and may reopen the one that refused, so the dialog opens in the folder the message named.
    fn save_as_ended(&self, end: SaveAsEnd) {
        match end {
            SaveAsEnd::Written(path) => self.chosen(std::path::Path::new(&path)),
            SaveAsEnd::Refused { try_folder } => {
                if let Ok(mut state) = self.0.lock() {
                    state.folder.get_or_insert_with(|| try_folder.into());
                }
            }
        }
    }

    /// A folder picker's answer as a path. The picked folder itself is remembered, so the next
    /// dialog opens there. [`answer`] remembers a file's parent, which would open one level above
    /// a folder the user just chose.
    fn answer_folder(&self, picked: Option<rfd::FileHandle>) -> Option<String> {
        let picked = picked?;
        self.chosen_folder(picked.path());
        solidcraft_bookmarks::remember(picked.path());
        Some(picked.path().to_string_lossy().into_owned())
    }

    #[cfg(test)]
    fn folder(&self) -> Option<std::path::PathBuf> {
        self.folder_for(DialogKind::Open, |_| true)
    }

    /// The folder a dialog of this kind opens in (#5522). A design save opens beside the open
    /// design, or in the Designs folder for a design never saved. An export opens in the folder
    /// last chosen for an export while it still exists, or in the Exports folder. Without the setting, or when its
    /// folder does not exist (`is_dir`), the dialog opens in the folder last used, as before.
    fn folder_for(&self, kind: DialogKind, is_dir: impl Fn(&std::path::Path) -> bool) -> Option<std::path::PathBuf> {
        let state = self.0.lock().ok()?;
        let setting = match kind {
            DialogKind::Open => None,
            DialogKind::Design => state
                .designs
                .as_ref()
                .filter(|f| is_dir(f))
                .map(|designs| state.design.as_deref().and_then(|p| parent_folder(std::path::Path::new(p))).unwrap_or_else(|| designs.clone())),
            DialogKind::Export => state
                .exports
                .as_ref()
                .filter(|f| is_dir(f))
                .map(|exports| state.export_chosen.clone().filter(|f| is_dir(f)).unwrap_or_else(|| exports.clone())),
        };
        setting.or_else(|| state.folder.clone())
    }

    /// The folder an Open dialog opens in when the command asks for one of its own
    /// (`Services::open_dialog_folder`, #23906): that one while it exists, else the folder last used.
    fn folder_asked(&self, asked: &str, is_dir: impl Fn(&std::path::Path) -> bool) -> Option<std::path::PathBuf> {
        folder_setting(asked).filter(|f| is_dir(f)).or_else(|| self.folder_for(DialogKind::Open, is_dir))
    }

    /// The Open dialog, opening in the folder `asked` for ([`Self::folder_asked`]).
    fn start_open(&self, asked: &std::cell::RefCell<String>, dialog: rfd::AsyncFileDialog) -> rfd::AsyncFileDialog {
        match self.folder_asked(&asked.borrow(), std::path::Path::is_dir) {
            Some(folder) => dialog.set_directory(folder),
            None => dialog,
        }
    }

    /// The dialog, opening in the folder for its kind when there is one.
    fn start(&self, kind: DialogKind, dialog: rfd::AsyncFileDialog) -> rfd::AsyncFileDialog {
        match self.folder_for(kind, std::path::Path::is_dir) {
            Some(folder) => dialog.set_directory(folder),
            None => dialog,
        }
    }
}

/// The patterns a native file dialog lists `ext` by, after their `*.`: with a Creo file's versions
/// (`plate.prt.3`). The macOS dialog takes extensions, not patterns, and goes by a name's last one.
fn dialog_patterns(ext: &str) -> Vec<String> {
    if cfg!(target_os = "macos") { io::dialog_last_extensions(ext) } else { io::dialog_patterns(ext) }
}

/// The filters a file dialog is given. macOS's panel (`one_list`) allows the extensions of all of
/// them together, and takes a folder ending in one (`spring_1.17x0.47`) for a file, which cannot
/// be browsed. So where they hold a bare number, a Creo file's version, it is given none: every
/// file can be picked, and opening one says what it is not.
fn dialog_filters(filters: Vec<(String, Vec<String>)>, one_list: bool) -> Vec<(String, Vec<String>)> {
    let version = |ext: &String| !ext.is_empty() && ext.bytes().all(|b| b.is_ascii_digit());
    if one_list && filters.iter().any(|(_, exts)| exts.iter().any(version)) { Vec::new() } else { filters }
}

/// The dialog with [`dialog_filters`] for this system.
fn add_dialog_filters(dialog: rfd::AsyncFileDialog, filters: Vec<(String, Vec<String>)>) -> rfd::AsyncFileDialog {
    let filters = dialog_filters(filters, cfg!(target_os = "macos"));
    filters.into_iter().fold(dialog, |dialog, (label, exts)| dialog.add_filter(label, &exts))
}

/// Extensions as given and in lower and upper case, each once (Linux dialogs match case).
fn any_case(exts: &[&str]) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    for e in exts {
        for v in dialog_patterns(e).iter().flat_map(|p| [p.to_string(), p.to_ascii_lowercase(), p.to_ascii_uppercase()]) {
            if !all.contains(&v) {
                all.push(v);
            }
        }
    }
    all
}

/// Linux file dialogs match patterns by case, so each extension goes in as lower and upper
/// case, plus the mixed casing FreeCAD and packed STEP files (`.stpZ`) use.
fn case_variants(exts: &[&str]) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    for e in exts {
        let mut forms: Vec<String> = dialog_patterns(e).iter().flat_map(|p| [p.to_ascii_lowercase(), p.to_ascii_uppercase()]).collect();
        if e.eq_ignore_ascii_case("fcstd") {
            forms.push("FCStd".into());
        }
        if let Some(step @ ("stp" | "step")) = e.strip_suffix('z') {
            forms.push(format!("{step}Z"));
        }
        for v in forms {
            if !all.contains(&v) {
                all.push(v);
            }
        }
    }
    all
}

/// The open dialog's filters: the command's groups first, then everything the app opens.
fn with_open_filters(dialog: rfd::AsyncFileDialog, filters: &[solidcraft_ui_egui::OpenFilter]) -> rfd::AsyncFileDialog {
    let mut offered: Vec<(String, Vec<String>)> = Vec::new();
    for filter in filters {
        let extensions: Vec<&str> = filter.extensions.iter().map(String::as_str).collect();
        let label = if filter.label.is_empty() {
            filter.extensions.iter().map(|e| e.to_uppercase()).collect::<Vec<_>>().join(", ")
        } else {
            filter.label.clone()
        };
        offered.push((label, case_variants(&extensions)));
    }
    // The groups come from the format registry, so a new format joins this dialog by itself.
    // Installed importer plugins read more kinds of file: they join "everything" and add
    // a group of their own, named after the plugin.
    let plugins = io::formats::plugin_open_filters();
    let mut everything: Vec<&str> = io::formats::open_extensions(true);
    for (_, exts) in &plugins {
        everything.extend(exts.iter().map(String::as_str).filter(|e| !io::formats::open_extensions(true).contains(e)));
    }
    offered.push((solidcraft_ui_egui::tr!("file.open.drawing_filter").to_string(), case_variants(&everything)));
    for (label, exts) in io::formats::import_filters(true) {
        offered.push((label.to_string(), case_variants(&exts)));
    }
    for (label, exts) in &plugins {
        let exts: Vec<&str> = exts.iter().map(String::as_str).collect();
        offered.push((label.clone(), case_variants(&exts)));
    }
    offered.push(("All files".to_string(), vec!["*".to_string()]));
    add_dialog_filters(dialog, offered)
}

/// egui's root Ui spans the whole viewport, including native safe areas. Lay out the app
/// inside the unobscured rectangle so its application bar can receive native pointer input.
fn content_ui(app: &mut SolveApp, ui: &mut egui::Ui) {
    let content = ui.ctx().content_rect();
    let above = egui::Rect::from_min_max(ui.max_rect().min, egui::pos2(ui.max_rect().right(), content.top()));
    ui.painter().rect_filled(above, 0.0, solidcraft_theme::Tokens::get().app_bar);
    ui.scope_builder(egui::UiBuilder::new().max_rect(content), |ui| app.ui(ui));
}

/// AppKit can return zero without a window server. Keep egui's current interval in that case.
#[cfg(target_os = "macos")]
fn macos_double_click_interval(ctx: &egui::Context, seconds: f64) {
    if seconds.is_finite() && seconds > 0.0 {
        ctx.options_mut(|o| o.input_options.max_double_click_delay = seconds);
    }
}

/// macOS full screen: AppKit moves the title bar (the traffic lights) into a window of its own
/// over the top of the app's window, invisible (alpha 0) until the pointer reaches the top of the
/// screen, when it slides down over the application bar like any full-screen app's. The bar keeps
/// its place under it: no strip is reserved, so the bar starts right below the menu bar or the
/// notch. That invisible window must not take the clicks meant for File, Undo and Redo under it
/// (#3643): while it is fully transparent it ignores the mouse, and it takes clicks again as soon
/// as it shows. The pointer moving over it reaches the app then, so the next frame restores it.
#[cfg(target_os = "macos")]
fn macos_fullscreen_title_bar() {
    use objc2_app_kit::{NSApplication, NSWindowButton, NSWindowStyleMask};
    let Some(mtm) = objc2::MainThreadMarker::new() else { return };
    for window in NSApplication::sharedApplication(mtm).windows().iter() {
        if !window.styleMask().contains(NSWindowStyleMask::FullScreen) {
            continue;
        }
        // In full screen the close button lives in the title bar's own window.
        let Some(bar) = window.standardWindowButton(NSWindowButton::CloseButton).and_then(|b| b.window()) else { continue };
        if bar == window {
            continue;
        }
        let ignore = hidden_title_bar_ignores_clicks(bar.alphaValue());
        if bar.ignoresMouseEvents() != ignore {
            bar.setIgnoresMouseEvents(ignore);
        }
    }
}

/// The full-screen title bar's window lets clicks through while it can't be seen.
#[cfg(any(target_os = "macos", test))]
fn hidden_title_bar_ignores_clicks(alpha: f64) -> bool {
    alpha.is_nan() || alpha <= 0.0
}

fn services(cc: &eframe::CreationContext<'_>, native_window: Option<&winit::window::Window>, folder: &DialogFolder) -> Services {
    let parent = rfd::AsyncFileDialog::new().set_parent(cc);
    // On Windows a file chooser with no owner window opens on any monitor and falls behind the
    // main window (#28888). Our own runner's `CreationContext` has no window, so the chooser takes
    // the window the runner made. Windows only: on Linux an X11 parent under XWayland opens the
    // portal's X11 chooser, which loses the cursor (#10159).
    #[cfg(windows)]
    let parent = match native_window {
        Some(window) => parent.set_parent(window),
        None => parent,
    };
    #[cfg(not(windows))]
    let _ = native_window;
    let open_parent = parent.clone();
    let many_parent = parent.clone();
    let program_parent = parent.clone();
    let file_parent = parent.clone();
    let files_parent = parent.clone();
    let folders_parent = parent.clone();
    let folder_parent = parent.clone();
    #[cfg(target_os = "macos")]
    let any_parent = parent.clone();
    let (open_folder, many_folder, file_folder, save_folder, browse_folder) =
        (folder.clone(), folder.clone(), folder.clone(), folder.clone(), folder.clone());
    let (files_folder, folders_folder, ended_folder) = (folder.clone(), folder.clone(), folder.clone());
    #[cfg(target_os = "macos")]
    let any_folder = folder.clone();
    let open_dialog_folder = std::rc::Rc::<std::cell::RefCell<String>>::default();
    let (open_asked, many_asked) = (open_dialog_folder.clone(), open_dialog_folder.clone());
    Services {
        open_dialog_folder,
        pick_open: Some(Box::new(move |filters: &[OpenFilter]| {
            note_file_window();
            // The groups the command names come first, so the picker opens on the first of them (#1801, #26309).
            let dialog = with_open_filters(open_folder.start_open(&open_asked, open_parent.clone()), filters);
            let future = dialog.pick_file();
            let folder = open_folder.clone();
            Box::pin(async move { folder.answer(DialogKind::Open, future.await) })
        })),
        // Insert Mesh: the same dialog, with several files allowed.
        pick_open_many: Some(Box::new(move |filters: &[solidcraft_ui_egui::OpenFilter]| {
            note_file_window();
            let dialog = with_open_filters(many_folder.start_open(&many_asked, many_parent.clone()), filters);
            let future = dialog.pick_files();
            let folder = many_folder.clone();
            Box::pin(async move { folder.answer_all(future.await) })
        })),
        // One kind of file (the agent chat's attachments): only the types it names, as given and in
        // lower and upper case (Linux dialogs match case; macOS allows just the listed types, unless
        // they hold Creo versions: see `dialog_filters`).
        pick_file: Some(Box::new(move |label: &str, exts: &[&str]| {
            note_file_window();
            // Any other file attaches by reference, so the list is not the only choice.
            let filters = vec![(label.to_string(), any_case(exts)), ("All files".to_string(), vec!["*".to_string()])];
            let future = add_dialog_filters(file_folder.start(DialogKind::Open, file_parent.clone()), filters).pick_file();
            let folder = file_folder.clone();
            Box::pin(async move { folder.answer(DialogKind::Open, future.await) })
        })),
        // Several files at once (the agent chat's attachments: a batch of photos): only the types
        // named, as `pick_file` lists them (for an endpoint, which is refused any other); with none
        // named (for a coding agent, which reads any file itself), any file.
        pick_files: Some(Box::new(move |label: &str, exts: &[&str]| {
            note_file_window();
            let mut dialog = files_folder.start(DialogKind::Open, files_parent.clone());
            if !exts.is_empty() {
                dialog = add_dialog_filters(dialog, vec![(label.to_string(), any_case(exts))]);
            }
            let future = dialog.pick_files();
            let folder = files_folder.clone();
            Box::pin(async move { folder.answer_all(future.await) })
        })),
        // Several folders at once (the agent chat attaches them by path).
        pick_folders: Some(Box::new(move || {
            note_file_window();
            let future = folders_folder.start(DialogKind::Open, folders_parent.clone()).pick_folders();
            let folder = folders_folder.clone();
            Box::pin(async move { folder.answer_all(future.await) })
        })),
        // macOS's open panel chooses files and folders together; Windows' and Linux's dialogs
        // choose one or the other, so there the chat offers both.
        #[cfg(target_os = "macos")]
        pick_files_or_folders: Some(Box::new(move || {
            let future = any_folder.start(DialogKind::Open, any_parent.clone()).pick_files_or_folders();
            let folder = any_folder.clone();
            Box::pin(async move { folder.answer_all(future.await) })
        })),
        #[cfg(not(target_os = "macos"))]
        pick_files_or_folders: None,
        pick_program: Some(Box::new(move |title: &str| {
            note_file_window();
            let dialog = program_parent.clone().set_title(title);
            let dialog = if cfg!(target_os = "windows") { dialog.add_filter("Programs", &["exe"]) } else { dialog };
            let future = dialog.pick_file();
            Box::pin(async move { future.await.map(|p| p.path().to_string_lossy().into_owned()) })
        })),
        // A folder: the library's root, a plugin's folder field, or a folder setting (Settings ›
        // Design › Designs folder), opening in the one it names, else in the folder last used.
        pick_folder: Some(Box::new(move |current: &str| {
            note_file_window();
            let dialog = folder_parent.clone().set_title("Choose a folder");
            let dialog = match folder_setting(current).filter(|f| f.is_dir()) {
                Some(folder) => dialog.set_directory(folder),
                None => browse_folder.start(DialogKind::Open, dialog),
            };
            let future = dialog.pick_folder();
            let folder = browse_folder.clone();
            Box::pin(async move { folder.answer_folder(future.await) })
        })),
        pick_save: Some(Box::new(move |name: &str, exts: &[&str]| {
            note_file_window();
            // A design's Save As offers each type a design is saved as (`.sc`, `.scprt`, `.scasm`,
            // plain JSON), the name's own first; a drawing file's, `.scdwg`.
            let design = exts == io::formats::DESIGN_SAVE_EXTS;
            let drawing = exts == [io::DRAWING_EXT];
            let kind = if design || drawing { DialogKind::Design } else { DialogKind::Export };
            let dialog = save_folder.start(kind, parent.clone()).set_file_name(name);
            let dialog = if design {
                io::formats::design_save_filters(name).into_iter().fold(dialog, |dialog, (label, ext)| dialog.add_filter(label, &[ext]))
            } else if drawing {
                dialog.add_filter(io::formats::design_type_label(io::DRAWING_EXT), exts)
            } else if exts.is_empty() {
                // A folder named by the user (an SDF model): no filter, so nothing is appended.
                dialog
            } else {
                dialog.add_filter("File", exts)
            };
            let future = dialog.save_file();
            let folder = save_folder.clone();
            Box::pin(async move { folder.answer(kind, future.await) })
        })),
        save_as_ended: Some(Box::new(move |end| ended_folder.save_as_ended(end))),
        graphics_adapters: Vec::new(),
        graphics_adapter_at_start: None,
        graphics_backend: None,
        graphics_backend_override: std::env::var(startup::WGPU_BACKEND_ENV).is_ok_and(|v| !v.trim().is_empty()),
        graphics_restart: graphics_restart_program(
            std::env::current_exe().ok().as_deref(),
            std::env::var_os("APPIMAGE").as_deref(),
            std::env::var_os("APPDIR").as_deref(),
            std::path::Path::is_file,
        )
        .map(|program| (program, graphics_restart_args(solidcraft_cli::text_arguments(std::env::args_os().skip(1)).unwrap_or_default()))),
        graphics_path: graphics_path().map(|p| p.to_string_lossy().to_string()),
        browser_safari: false,
        window_system: window_system_now(),
        // Linux: the desktop's dark or light setting, which the window is not told on every
        // desktop (#7944). Windows and macOS: the window's own theme.
        #[cfg(target_os = "linux")]
        desktop_dark: Some(desktop_theme::start(&cc.egui_ctx)),
        #[cfg(not(target_os = "linux"))]
        desktop_dark: None,
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        reduce_transparency: Some(desktop_transparency::cached(&cc.egui_ctx)),
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        reduce_transparency: None,
        http_get: Some(std::sync::Arc::new(http_get)),
        http_download: Some(std::sync::Arc::new(http_download)),
        // Already an installed app: only the browser build offers to install.
        install_app: None,
        persist_design: None,
        // The system's save dialog asks before it replaces a file.
        save_dialog_own: Default::default(),
        can_restore: None,
        restore_file: None,
        download_design: None,
        easyprint_upload: Some(std::sync::Arc::new(easyprint_upload)),
        browser_files: None,
        agent_http: Some(std::sync::Arc::new(agent_http)),
        agent_http_stream: Some(std::sync::Arc::new(agent_http_stream)),
        secrets: Some(std::sync::Arc::new(Keychain("SolidCraft agent chat"))),
        tickets_http: Some(std::sync::Arc::new(tickets_http)),
        #[cfg(feature = "usage-stats")]
        usage_http: Some(std::sync::Arc::new(usage_http)),
        ticket_secrets: Some(std::sync::Arc::new(Keychain("SolidCraft tickets"))),
        show_in_folder: Some(Box::new(open_with::show_in_folder)),
        open_path: Some(Box::new(open_with::open_with_default_app)),
        open_bytes: None,
        workshop_get: Some(std::sync::Arc::new(workshop_get)),
        web_fetch: Some(std::sync::Arc::new(web_fetch)),
    }
}

/// HTTPS GET for the update check, using the engine's shared GitHub client.
fn http_get(url: &str) -> Result<Vec<u8>, solidcraft_ui_egui::update::FetchError> {
    solidcraft_engine::plugin::github_http::get(url)
}

/// HTTPS download of an update package, using the engine's shared GitHub client.
fn http_download(url: &str, to: &std::path::Path, progress: &dyn Fn(u64, Option<u64>) -> bool) -> Result<(), solidcraft_ui_egui::update::FetchError> {
    solidcraft_engine::plugin::github_http::download(url, to, progress)
}

/// HTTPS GET for Workshop links (docs/workshop-links.md): workshop.solidcraft.io only, no
/// redirects, certificates from the operating system, a 30 s limit, at most 32 MB, and the
/// response's signature headers, which the index is checked against.
fn workshop_get(url: &str) -> Result<solidcraft_ui_egui::workshop::Signed, String> {
    use std::time::Duration;
    let host = solidcraft_ui_egui::workshop::index::HOST;
    if !url.strip_prefix("https://").and_then(|rest| rest.strip_prefix(host)).is_some_and(|path| path.starts_with('/')) {
        return Err(format!("only {host} is asked"));
    }
    let tls = ureq::tls::TlsConfig::builder()
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .unversioned_rustls_crypto_provider(std::sync::Arc::new(rustls::crypto::ring::default_provider()))
        .build();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(tls)
        .https_only(true)
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(30)))
        .timeout_connect(Some(Duration::from_secs(10)))
        .user_agent("SolidCraft")
        .max_redirects(0)
        .build()
        .into();
    let mut response = agent.get(url).header("Accept", "application/json").call().map_err(|e| e.to_string())?;
    let status = response.status().as_u16();
    if status != 200 {
        return Err(format!("the Workshop answered HTTP {status}"));
    }
    let header = |name: &str| response.headers().get(name).and_then(|v| v.to_str().ok()).map(str::to_string);
    let (signature, key_id) = (header("x-workshop-signature"), header("x-workshop-key-id"));
    let body = response.body_mut().with_config().limit(32 << 20).read_to_vec().map_err(|e| e.to_string())?;
    Ok(solidcraft_ui_egui::workshop::Signed { body, signature, key_id })
}

/// HTTPS download of a design from any site, for `solidcraft://open` links and File › Open from
/// Link… (docs/workshop-links.md): one request with no cookies or sign-in, certificates from the
/// operating system, and a redirect handed back, never followed, so the window checks where it
/// leads. `progress` sees the announced size before a byte is written and stops a file that is
/// too large.
fn web_fetch(
    url: &str,
    to: &std::path::Path,
    progress: &dyn Fn(u64, Option<u64>) -> bool,
) -> Result<solidcraft_ui_egui::workshop::web::Fetched, String> {
    use solidcraft_ui_egui::workshop::web::Fetched;
    use std::io::{Read, Write};
    use std::time::Duration;
    let tls = ureq::tls::TlsConfig::builder()
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .unversioned_rustls_crypto_provider(std::sync::Arc::new(rustls::crypto::ring::default_provider()))
        .build();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(tls)
        .https_only(true)
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(30 * 60)))
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_recv_response(Some(Duration::from_secs(60)))
        .user_agent("SolidCraft")
        .max_redirects(0)
        .build()
        .into();
    let mut response = agent.get(url).call().map_err(|e| e.to_string())?;
    let status = response.status().as_u16();
    let header = |name: &str| response.headers().get(name).and_then(|v| v.to_str().ok()).map(str::to_string);
    if matches!(status, 301 | 302 | 303 | 307 | 308) {
        return header("location").map(Fetched::Redirect).ok_or_else(|| format!("HTTP {status}"));
    }
    if status != 200 {
        return Err(format!("HTTP {status}"));
    }
    let total = header("content-length").and_then(|v| v.parse::<u64>().ok());
    if !progress(0, total) {
        return Err("stopped".into());
    }
    let mut body = response.body_mut().with_config().limit(u64::MAX).reader();
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(to).map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; 1 << 16];
    let mut done = 0u64;
    loop {
        let n = body.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        done = done.saturating_add(n as u64);
        if !progress(done, total) {
            return Err("stopped".into());
        }
        file.write_all(buf.get(..n).unwrap_or_default()).map_err(|e| e.to_string())?;
    }
    file.sync_all().map_err(|e| e.to_string())?;
    Ok(Fetched::Done)
}

/// Shared `ureq` transport for the agent chat's API agents (OpenAI-compatible and
/// Anthropic-compatible endpoints): plain HTTP allowed for localhost, no redirects (a key must
/// not follow one elsewhere).
fn agent_http_response(r: &solidcraft_ui_egui::agent_chat::backend::HttpRequest) -> Result<ureq::http::Response<ureq::Body>, String> {
    use std::time::Duration;
    let tls = ureq::tls::TlsConfig::builder()
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .unversioned_rustls_crypto_provider(std::sync::Arc::new(rustls::crypto::ring::default_provider()))
        .build();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(tls)
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(r.timeout_s.clamp(1, 86_400))))
        .timeout_connect(Some(Duration::from_secs(10)))
        .user_agent("SolidCraft")
        .max_redirects(0)
        .build()
        .into();
    if r.method == "POST" {
        let mut req = agent.post(&r.url);
        for (k, v) in &r.headers {
            req = req.header(k, v);
        }
        req.send(r.body.as_deref().unwrap_or_default())
    } else {
        let mut req = agent.get(&r.url);
        for (k, v) in &r.headers {
            req = req.header(k, v);
        }
        req.call()
    }
    .map_err(|e| e.to_string())
}

/// HTTP for the agent chat's API agents (OpenAI-compatible endpoints, docs/agent-chat.md): to the
/// URL the user configured, which may be plain HTTP on this computer (Ollama, LM Studio). No
/// redirects (a key must not follow one elsewhere), at most 16 MB back.
fn agent_http(r: &solidcraft_ui_egui::agent_chat::backend::HttpRequest) -> Result<(u16, Vec<u8>), String> {
    let mut response = agent_http_response(r)?;
    let status = response.status().as_u16();
    let body = response.body_mut().with_config().limit(16 << 20).read_to_vec().map_err(|e| e.to_string())?;
    Ok((status, body))
}

/// Streaming SSE HTTP for the agent chat's API agents: delivers lines to `on_line` as they arrive
/// when the server answers `200` with `text/event-stream`, stopping immediately when `on_line`
/// returns `false` (cancellation). Non-SSE or error responses fall back to reading the full body.
fn agent_http_stream(
    r: &solidcraft_ui_egui::agent_chat::backend::HttpRequest,
    on_line: &mut dyn FnMut(&str) -> bool,
) -> Result<solidcraft_ui_egui::agent_chat::backend::HttpStreamResponse, String> {
    use solidcraft_ui_egui::agent_chat::backend::HttpStreamResponse;
    use std::io::BufRead;
    let mut response = agent_http_response(r)?;
    let status = response.status().as_u16();
    let content_type = response.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    if status == 200 && content_type.to_ascii_lowercase().contains("text/event-stream") {
        let reader = response.body_mut().with_config().limit(64 << 20).reader();
        let mut lines = std::io::BufReader::new(reader);
        let mut line = String::new();
        loop {
            line.clear();
            match lines.read_line(&mut line) {
                Ok(0) => break,
                Ok(_) => {
                    let trimmed = line.trim_end_matches(['\r', '\n']);
                    if !on_line(trimmed) {
                        break;
                    }
                }
                Err(e) => return Err(e.to_string()),
            }
        }
        Ok(HttpStreamResponse { status, content_type, streamed: true, body: Vec::new() })
    } else {
        let body = response.body_mut().with_config().limit(16 << 20).read_to_vec().map_err(|e| e.to_string())?;
        Ok(HttpStreamResponse { status, content_type, streamed: false, body })
    }
}

/// Open with EasyPrint: upload the model to Printables' import endpoint on a worker and answer on
/// `done` with the address to open. Through [`agent_http`]: no redirects, a timeout, no cookies.
fn easyprint_upload(name: &str, bytes: Vec<u8>, done: std::sync::mpsc::Sender<Result<String, String>>) {
    use solidcraft_engine::easyprint;
    let name = name.to_string();
    let refused = done.clone();
    let spawned = std::thread::Builder::new().name("easyprint upload".into()).spawn(move || {
        let (content_type, body) = easyprint::multipart(&name, &bytes);
        let request = solidcraft_ui_egui::agent_chat::backend::HttpRequest {
            method: "POST",
            url: easyprint::IMPORT_URL.into(),
            headers: vec![("Content-Type".into(), content_type), ("Accept".into(), "application/json".into())],
            body: Some(body),
            timeout_s: 180,
        };
        let _ = done.send(agent_http(&request).and_then(|(status, body)| easyprint::parse_import_response(status, &body)));
    });
    // No thread to upload on: answer the failure now, or the upload would wait forever.
    if let Err(e) = spawned {
        let _ = refused.send(Err(e.to_string()));
    }
}

/// Secrets in the system keychain: API keys (service "SolidCraft agent chat", one entry per
/// agent) and the ticket server's sign-in (service "SolidCraft tickets").
struct Keychain(&'static str);

impl Keychain {
    fn entry(&self, id: &str) -> Result<keyring::Entry, String> {
        keyring::Entry::new(self.0, id).map_err(keychain_error)
    }
}

/// A missing Linux Secret Service is different from a locked wallet or a rejected key.
/// Give the user a recovery step without changing the secure storage backend.
fn keychain_message(detail: String, linux: bool) -> String {
    if linux
        && (detail.contains("org.freedesktop.DBus.Error.ServiceUnknown")
            || detail.contains("org.freedesktop.DBus.Error.NameHasNoOwner")
            || detail.contains("no secret service provider or dbus session found"))
    {
        format!(
            "The Linux Secret Service is unavailable. Restore your desktop's D-Bus session. Start a Secret Service provider. On KDE Plasma, enable the Secret Service API in KWallet settings, then sign out and back in. Details: {detail}"
        )
    } else {
        detail
    }
}

fn keychain_error(error: keyring::Error) -> String {
    keychain_message(error.to_string(), cfg!(target_os = "linux"))
}

#[cfg(test)]
#[test]
fn unavailable_linux_keyring_names_the_recovery_step() {
    for error in [
        "org.freedesktop.DBus.Error.ServiceUnknown: The name is not activatable",
        "org.freedesktop.DBus.Error.NameHasNoOwner: no service owns the name",
        "no secret service provider or dbus session found",
    ] {
        let message = keychain_message(error.into(), true);
        assert!(message.contains("D-Bus session"));
        assert!(message.contains("Start a Secret Service provider"));
        assert!(message.contains("KWallet"));
        assert!(message.ends_with(error));
        assert_eq!(keychain_message(error.into(), false), error);
    }
    for error in ["wallet is locked", "permission denied", "other keyring failure"] {
        assert_eq!(keychain_message(error.into(), true), error);
    }
}

/// HTTP to the ticket server for problem reports (docs/problem-reports.md): on a worker thread, HTTPS
/// only (a local test server aside), no redirects (the token must not follow one), at most 16 MB
/// back. The answer comes on `done`.
fn tickets_http(r: solidcraft_ui_egui::agent_chat::backend::HttpRequest, done: std::sync::mpsc::Sender<solidcraft_ui_egui::tickets::Reply>) {
    let spawned = std::thread::Builder::new().name("tickets-http".into()).spawn(move || {
        // HTTPS, or plain HTTP to this computer (a test server): the host compared exactly.
        let reply = if solidcraft_ui_egui::tickets::api::allowed_url(&r.url) { tickets_call(&r) } else { Err("only HTTPS is allowed".into()) };
        let _ = done.send(reply);
    });
    // Without a worker the sender is dropped with the closure: the report sees no answer and
    // waits in the queue.
    drop(spawned);
}

/// Sends a usage statistics request on a worker thread, to its endpoints only
/// (`usage_stats::allowed_url`); anything else is refused. The answer comes on `done`.
#[cfg(feature = "usage-stats")]
fn usage_http(r: solidcraft_ui_egui::agent_chat::backend::HttpRequest, done: std::sync::mpsc::Sender<solidcraft_ui_egui::tickets::Reply>) {
    let spawned = std::thread::Builder::new().name("usage-stats-http".into()).spawn(move || {
        let reply =
            if solidcraft_ui_egui::usage_stats::allowed_url(&r.url) { tickets_call(&r) } else { Err("not the usage statistics endpoint".into()) };
        let _ = done.send(reply);
    });
    drop(spawned);
}

fn tickets_call(r: &solidcraft_ui_egui::agent_chat::backend::HttpRequest) -> Result<(u16, Vec<u8>), String> {
    use std::time::Duration;
    let tls = ureq::tls::TlsConfig::builder()
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .unversioned_rustls_crypto_provider(std::sync::Arc::new(rustls::crypto::ring::default_provider()))
        .build();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(tls)
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(r.timeout_s.clamp(1, 86_400))))
        .timeout_connect(Some(Duration::from_secs(10)))
        .user_agent(concat!("SolidCraft/", env!("CARGO_PKG_VERSION")))
        .max_redirects(0)
        .build()
        .into();
    let body = r.body.as_deref().unwrap_or_default();
    macro_rules! with_headers {
        ($req:expr) => {{
            // Each call has its own agent, so a kept-alive connection is never used again. Asked
            // to close, the server ends a reply that has no length by closing; otherwise the
            // reply is read until the server gives up and the call ends on `timeout: global`
            // (#17932).
            let mut req = $req.header("Connection", "close");
            for (k, v) in &r.headers {
                req = req.header(k, v);
            }
            req
        }};
    }
    let mut response = match r.method {
        "GET" => with_headers!(agent.get(&r.url)).call(),
        "POST" => with_headers!(agent.post(&r.url)).send(body),
        "PUT" => with_headers!(agent.put(&r.url)).send(body),
        "PATCH" => with_headers!(agent.patch(&r.url)).send(body),
        "DELETE" => with_headers!(agent.delete(&r.url)).call(),
        other => return Err(format!("unsupported method {other}")),
    }
    .map_err(|e| e.to_string())?;
    let status = response.status().as_u16();
    let body = response.body_mut().with_config().limit(16 << 20).read_to_vec().map_err(|e| e.to_string())?;
    Ok((status, body))
}

impl solidcraft_ui_egui::agent_chat::backend::Secrets for Keychain {
    fn get(&self, id: &str) -> Result<Option<String>, String> {
        match self.entry(id)?.get_password() {
            Ok(p) => Ok(Some(p)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(keychain_error(e)),
        }
    }
    fn set(&self, id: &str, secret: &str) -> Result<(), String> {
        self.entry(id)?.set_password(secret).map_err(keychain_error)
    }
    fn delete(&self, id: &str) -> Result<(), String> {
        match self.entry(id)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(keychain_error(e)),
        }
    }
}

/// The per-user settings folder: eframe's storage (`app.ron`) and the anti-aliasing preference.
fn settings_dir() -> Result<Option<std::path::PathBuf>, String> {
    let selected = std::env::var_os("SOLIDCRAFT_SETTINGS_DIR");
    startup::settings_directory(selected.as_deref(), eframe::storage_dir("SolidCraft"))
}

/// The anti-aliasing preference, kept next to eframe's storage (it is needed before the
/// window opens).
fn graphics_path() -> Option<std::path::PathBuf> {
    settings_dir().ok().flatten().map(|d| d.join("graphics.json"))
}

/// Compatibility shim (docs/compatibility.md): on the first launch after the app id changed, copy
/// the settings of earlier releases into the new folder. In the Flatpak sandbox, earlier releases
/// kept everything under an old app id's `~/.var/app` folder; those copies come first, newest
/// first. The old folders are never changed.
fn adopt_legacy_settings() {
    let Some(current) = settings_dir().ok().flatten() else { return };
    if let Err(e) = adopt_settings(&current, &solidcraft_engine::io::legacy_flatpak_paths(&current)) {
        log::warn!("settings: could not copy the previous release's settings into {}: {e}", current.display());
    }
}

fn adopt_settings(current: &std::path::Path, old_flatpak: &[std::path::PathBuf]) -> std::io::Result<()> {
    for old in old_flatpak {
        solidcraft_engine::io::adopt_legacy_dir(current, old)?;
    }
    Ok(())
}

/// `graphics.json`, read before the window opens.
fn graphics() -> Option<serde_json::Value> {
    graphics_path().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
}

fn restore_preferences(app: &mut SolveApp, stored_ui: Option<&str>, saved_graphics: Option<&serde_json::Value>, safe_mode: bool) {
    if let Some(p) = stored_ui.filter(|_| !safe_mode) {
        app.load_prefs(p);
    }
    // Even safe mode edits the real graphics.json. Keep its choices in Preferences so an
    // anti-aliasing change cannot erase them; safe mode's renderer still uses its own defaults.
    restore_graphics_preferences(app, saved_graphics);
}

/// Restore startup choices after loading the separately saved UI preferences.
fn restore_graphics_preferences(app: &mut SolveApp, saved: Option<&serde_json::Value>) {
    // Preserve legacy comma lists until the user explicitly selects a different API.
    app.preferences.graphics_backend = saved
        .and_then(|v| v.get("backend").and_then(serde_json::Value::as_str))
        .filter(|choice| !choice.trim().is_empty())
        .unwrap_or("auto")
        .to_string();
    app.preferences.graphics_adapter = saved.and_then(|v| v.get("adapter").and_then(serde_json::Value::as_str)).unwrap_or_default().to_string();
    // graphics.json chooses the window before app.ron is loaded. Reflect that saved choice,
    // not the current session's window system (which an environment override may change).
    app.preferences.window_system = saved
        .and_then(|v| v.get("window_system").and_then(serde_json::Value::as_str))
        .map(str::trim)
        .filter(|choice| matches!(*choice, "wayland" | "x11"))
        .unwrap_or("auto")
        .to_string();
}

/// The graphics backend preference (`graphics.json`'s `backend`: `auto`, `dx12`, `vulkan`, `gl`,
/// or `cpu`, the software renderer).
fn backend_preference() -> Option<String> {
    graphics().and_then(|v| v.get("backend").and_then(serde_json::Value::as_str).map(str::to_string))
}

/// The viewport scene's sample count, by the rule the web app shares
/// (`solidcraft_ui_egui::gpu::scene_samples`).
fn scene_samples(backend: eframe::wgpu::Backend, samples: u32, supported: &[u32]) -> u32 {
    solidcraft_ui_egui::gpu::scene_samples(backend, samples, supported)
}

/// The scene's sample count on the software renderer (a CPU adapter: safe mode, the `cpu` backend,
/// or WARP or llvmpipe where there is no GPU), which draws every sample on the CPU: 1x unless an
/// anti-aliasing level was chosen in Graphics (`chosen`, a saved `msaa`), which applies there
/// too (#3321). Safe mode ignores saved settings, so it always draws 1x. Preferences keeps
/// showing the level asked for.
fn software_samples(samples: u32, software: bool, chosen: bool) -> u32 {
    if software && !chosen { 1 } else { samples }
}

/// Keep the default until the installed renderer's startup check proves a fallback is needed.
fn scene_msaa_request(saved: Option<u16>) -> u16 {
    saved.unwrap_or(MSAA)
}

/// Query the scene's colour/depth intersection, rather than the depthless window's counts.
fn scene_sample_choices(depth_bits: u8, stencil_bits: u8, query: impl FnOnce(Option<eframe::wgpu::TextureFormat>) -> Vec<u32>) -> Vec<u32> {
    query(eframe::egui_wgpu::depth_format_from_bits(depth_bits, stencil_bits))
}

/// An explicitly saved anti-aliasing choice, absent until Graphics changes it.
fn msaa() -> Option<u16> {
    graphics().as_ref().and_then(msaa_in)
}

/// The anti-aliasing choice in the contents of `graphics.json`.
fn msaa_in(graphics: &serde_json::Value) -> Option<u16> {
    graphics.get("msaa").and_then(serde_json::Value::as_u64).and_then(|m| u16::try_from(m).ok()).filter(|m| [1, 2, 4, 8].contains(m))
}

/// The anti-aliasing a new device is set up with after a lost one: the choice saved now, which
/// Graphics may have changed since the start. None in safe mode, as at the start.
fn recovery_msaa(graphics_path: Option<&str>, safe_mode: bool) -> Option<u16> {
    let text = std::fs::read_to_string(graphics_path.filter(|_| !safe_mode)?).ok()?;
    serde_json::from_str(&text).ok().as_ref().and_then(msaa_in)
}

/// Windows and Linux: no OS title bar; the application bar is the title bar
/// (`solidcraft_ui_egui::titlebar`). macOS keeps its traffic lights over the integrated bar.
const CUSTOM_TITLEBAR: bool = !cfg!(target_os = "macos");

/// Linux: the window manager's own decorations (server-side, or the compositor's frame) can be
/// asked for instead of the application bar ([`titlebar_choice`]). Elsewhere always `true`.
fn app_titlebar_wanted() -> bool {
    if !cfg!(all(unix, not(target_os = "macos"))) {
        return true;
    }
    let setting = graphics().and_then(|v| v.get("titlebar").and_then(serde_json::Value::as_str).map(str::to_string));
    titlebar_choice(solidcraft_engine::geom::env::var("TITLEBAR").as_deref(), setting.as_deref())
}

/// Linux: whether the application bar is the title bar. `SOLIDCRAFT_TITLEBAR` (else
/// `graphics.json`'s `titlebar`) set to `system` gives the window the desktop's own title bar and
/// buttons; `app` (or anything else, or nothing) keeps the application bar as the title bar.
fn titlebar_choice(env: Option<&str>, setting: Option<&str>) -> bool {
    let choice = env.map(str::trim).filter(|v| !v.is_empty()).or(setting.map(str::trim));
    !choice.is_some_and(|v| v.eq_ignore_ascii_case("system"))
}

const DEPTH_BITS: u8 = 24;
/// A 32-bit float depth buffer, drawn with reversed depth (1 near, 0 far) so its precision follows
/// the distance from the eye (#1434). Only where the device the window got has it with a stencil
/// ([`startup::FLOAT_DEPTH_STENCIL`], asked for wherever the adapter offers it); else
/// [`DEPTH_BITS`]. Not in safe mode.
const FLOAT_DEPTH_BITS: u8 = 32;
/// The section cap marks where it shows in the stencil.
const STENCIL_BITS: u8 = 8;
const MSAA: u16 = 4;

/// `custom_titlebar`: no OS decorations, the application bar is the title bar.
fn app_viewport(custom_titlebar: bool) -> Result<egui::ViewportBuilder, eframe::Error> {
    // Let macOS use the bundle's layered icon; eframe's default bitmap would replace it.
    #[cfg(target_os = "macos")]
    let icon = egui::IconData::default();
    #[cfg(not(target_os = "macos"))]
    let icon =
        egui::IconData { rgba: app_icon::rgba(64).map_err(|e| eframe::Error::AppCreation(std::io::Error::other(e).into()))?, width: 64, height: 64 };
    Ok(solidcraft_ui_egui::window_chrome::viewport("SolidCraft", APP_ID, custom_titlebar).with_icon(icon))
}

/// The window's app id: it names the desktop entry, so it is the packages' reverse-DNS id.
const APP_ID: &str = solidcraft_engine::io::APP_ID;

/// Disconnects from the 3D mouse driver when dropped, as `main` returns or a panic unwinds out
/// of it (`solidcraft_3dx_client::stop`).
#[cfg(target_os = "macos")]
struct DriverClient;

#[cfg(target_os = "macos")]
impl Drop for DriverClient {
    fn drop(&mut self) {
        solidcraft_3dx_client::stop();
    }
}

/// Ends the process with the CLI's status.
///
/// `main` returns the window's [`eframe::Result`], which carries no status of its own, and
/// `process::exit` skips the flush the runtime does when `main` returns.
fn cli_exit(code: std::process::ExitCode) -> ! {
    use std::io::Write as _;
    let _ = std::io::stdout().flush();
    let _ = std::io::stderr().flush();
    std::process::exit(if code == std::process::ExitCode::SUCCESS { 0 } else { 1 })
}

/// Ends the process successfully without freeing its memory first. `process::exit` runs the
/// thread-local destructors of the thread that calls it, and the window thread's keep models
/// alive; a new thread has none.
fn end_process() -> ! {
    if let Ok(end) = std::thread::Builder::new().name("solidcraft-end".into()).spawn(|| std::process::exit(0)) {
        let _ = end.join();
    }
    // No thread could be started: from this one.
    std::process::exit(0)
}

/// A kernel built outside this tree, added before [`run`] for `SOLIDCRAFT_KERNEL`, `--kernel` and
/// `--kernel-route` to choose by name, in the window and in the CLI this binary also is
/// ([`solidcraft_cli::register_kernel`], `docs/design/kernel-layer.md` §3).
pub use solidcraft_cli::register_kernel;

/// Runs the desktop app, or the CLI when started as `solidcraft-cli` or with `--cli`: the whole
/// `solidcraft` program. A binary that adds its own kernel ([`register_kernel`]) calls this after.
pub fn run() -> eframe::Result {
    // The command families that live in crates of their own, before the first command lookup.
    solidcraft_engine_app::install();
    // The commit, build date and evaluation source, stamped in the CLI crate (its build_stamp.rs
    // and evaluation_source.rs), not in the library crates, so a new commit or modelling edit
    // rebuilds only the programs.
    solidcraft_engine::io::set_source_commit(solidcraft_cli::COMMIT);
    solidcraft_engine::io::set_evaluation_source(solidcraft_cli::EVALUATION_SOURCE);
    solidcraft_ui_egui::help::set_build(solidcraft_cli::SHORT_COMMIT, solidcraft_cli::BUILD_DATE);
    // `solidcraft --gpu-probe <api>`: the graphics start-up test's child (`gpu_probe`). It runs
    // before anything else: no window, no crash handler, nothing written.
    if std::env::args_os().nth(1).is_some_and(|a| a == gpu_probe::ARG) {
        let rest: Vec<String> = std::env::args_os().skip(2).map(|a| a.to_string_lossy().into_owned()).collect();
        let adapter = graphics().and_then(|v| v.get("adapter").and_then(serde_json::Value::as_str).map(str::to_string));
        gpu_probe::child(&rest, adapter.as_deref(), |backend| wgpu_options(startup::cpu_renderer_env(backend), backend));
    }
    // One engine binary serves the window and the CLI: each package's `solidcraft-cli` starts this
    // program with `--cli` (packaging/*/package.*). The CLI never enters the watchdog: it has no
    // window to lose and no design to restore. On Windows it loads none of the window's libraries
    // (they are delay-loaded, build.rs), so it also runs on Server Core.
    if solidcraft_cli::invoked_as_cli() {
        #[cfg(target_os = "windows")]
        {
            cli_console::attach_to_the_launchers_console();
            cli_close::answer_close_requests();
        }
        cli_exit(solidcraft_cli::run());
    }
    // The agent chat starts this executable with `--cli` as its agent's MCP server.
    solidcraft_ui_egui::agent_chat::set_runs_cli();
    // macOS: the helper that starts the app again after a crash; it never shows anything.
    #[cfg(target_os = "macos")]
    if std::env::args_os().nth(1).is_some_and(|a| a == watchdog::WATCH_ARG) {
        watchdog::helper();
    }
    // Windows and Linux: a launch that opens the app runs it as a child and starts it again after
    // a crash (returns only in that child, or when not watching).
    #[cfg(not(target_os = "macos"))]
    watchdog::supervise();
    // A start after a crash: open what the crashed run had open.
    let restart = watchdog::claim().flatten();
    #[cfg(target_os = "macos")]
    objc2_foundation::NSProcessInfo::processInfo().setProcessName(objc2_foundation::ns_string!("SolidCraft"));
    mark("main");
    // The kernel's fix set, named to solidcore-ops before any call runs on it.
    solidcraft_engine::kernel::start();
    // Each design's work runs with its own "Certify geometry" (tests and the rig, which never
    // ask, always certify).
    solidcraft_engine::kernel::rigor::follow_designs();
    // The kernel SOLIDCRAFT_KERNEL names, of those this build has (none in shipped builds).
    solidcraft_cli::install_kernel();
    // Designs that hold STEP files open from the converted imports this build kept.
    solidcraft_engine::use_step_import_store();
    // A large importer plugin compiles once per version, not at the first file of every session.
    solidcraft_engine::plugin::configure_compile_cache();
    solidcraft_ui_egui::i18n::install();
    solidcraft_look::install_tables();
    solidcraft_ui_egui::workspace::install_tabs();
    solidcraft_ui_egui::navigation_slots::install();
    // On OCLP-patched Macs, wgpu picks a Metal Shading Language standard that the system's
    // compiler refuses (`invalid value 'metal3.2'`), because the patched OS reports a newer
    // macOS version than the GPU's Metal compiler supports. Re-launching with
    // SYSTEM_VERSION_COMPAT=1 makes the OS report the real (older) version so wgpu selects
    // a standard the compiler accepts. The variable must be set before the process starts, so
    // we detect OCLP here and re-exec immediately, before any macOS framework call (#3080, #4605).
    #[cfg(target_os = "macos")]
    if let Err(e) = startup::relaunch_with_version_compat() {
        log::warn!("startup: OCLP check failed (continuing normally): {e}");
    }
    // SOLIDCRAFT_PROFILE=1: the profiler records from the start (diagnostics.profile reads it).
    solidcraft_engine::timing::profile_from_env();
    // Validate before legacy adoption, crash markers or any user preference read.
    let settings = settings_dir().map_err(|error| eframe::Error::AppCreation(error.into()))?;
    // The Mac App Store build reopens files through bookmarks kept here; elsewhere a no-op.
    solidcraft_bookmarks::init(settings.as_ref().map(|d| d.join("bookmarks")));
    if std::env::var_os("SOLIDCRAFT_SETTINGS_DIR").is_none() {
        adopt_legacy_settings();
    }
    let mut safe_mode = startup::env_on(std::env::var(startup::SAFE_MODE_ENV).ok().as_deref());
    let mut control_port: Option<u16> = solidcraft_engine::geom::env::var("CONTROL_PORT").and_then(|p| p.parse().ok());
    let mut files = Vec::new();
    let mut sample = false;
    // `--theme-file PATH`: follow that theme file for this run without saving it (#7573).
    let mut theme_file: Option<String> = None;
    let mut max_file_size = None;
    // `--new-instance`: open this launch as its own app even when SolidCraft already runs.
    let mut new_instance = false;
    // `--read-only`: the files named open read-only (Save asks for a new file), here or in the
    // window they are handed to.
    let mut read_only = false;
    // An option that shapes the window this launch opens (`--theme-file`, `--view`, ...): such a
    // launch is not a bare launcher click, so it never asks a running window to come forward.
    let mut per_run = false;
    // `--open-url solidcraft://workshop/…`: a Workshop page's Open in SolidCraft link, which the
    // system hands over (docs/workshop-links.md). Looked up and asked about in the window.
    // The link is the one argument read then: whatever else the command line holds (text a
    // crafted link may have split into more arguments) is ignored, never taken as options or files.
    let open_url = startup::open_url_argument(std::env::args_os().skip(1));
    let mut links: Vec<String> = open_url.clone().flatten().into_iter().collect();
    // A command line with an argument that isn't valid Unicode is ignored, as a plain launch: read
    // another way, a file name in it would be another file, opened and then saved over. Why is
    // logged once the log is open, below.
    let mut ignored_command_line = None;
    let mut args: Box<dyn Iterator<Item = String>> = if open_url.is_some() {
        Box::new(std::iter::empty())
    } else {
        match solidcraft_cli::text_arguments(std::env::args_os().skip(1)) {
            Ok(args) => Box::new(args.into_iter()),
            Err(why) => {
                ignored_command_line = Some(why);
                Box::new(std::iter::empty())
            }
        }
    };
    while let Some(a) = args.next() {
        match a.as_str() {
            // A `file:` URL names a local file; one that doesn't (another host, a bad escape) is dropped.
            s if s.starts_with("file://") => files.extend(startup::file_url_path(s).map(|p| p.to_string_lossy().into_owned())),
            "--control" => control_port = args.next().and_then(|p| p.parse().ok()),
            "--sample" => sample = true,
            "--new-instance" => new_instance = true,
            "--read-only" => {
                read_only = true;
                per_run = true;
            }
            "--theme-file" => {
                theme_file = args.next();
                per_run = true;
            }
            "--max-file-size" => {
                max_file_size = Some(args.next());
                per_run = true;
            }
            s if s.starts_with("--max-file-size=") => {
                max_file_size = Some(s.strip_prefix("--max-file-size=").map(str::to_string));
                per_run = true;
            }
            "--safe-mode" => safe_mode = true,
            "--view" => {
                solidcraft_ui_egui::new_window::set_start_view(&args.next().unwrap_or_default());
                per_run = true;
            }
            "--version" | "-V" => {
                println!("solidcraft {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            "--crash-log" => {
                match solidcraft_engine::crash::default_dir() {
                    Some(dir) => {
                        println!("crash reports: {}", dir.display());
                        for r in solidcraft_engine::crash::list(&dir).iter().take(5) {
                            println!("  {}  {}  {}", r.id, r.kind, r.message);
                        }
                        println!("more: solidcraft-cli crashes");
                    }
                    None => println!("no crash folder on this system"),
                }
                return Ok(());
            }
            "--help" | "-h" => {
                println!(
                    "usage: solidcraft [--control PORT] [--sample] [--theme-file THEME.json] [--crash-log] [--safe-mode] [--new-instance] [--read-only] [--max-file-size SIZE] [--view model|sketch|sheet|render|animation] [--open-url solidcraft://workshop/...] [design.sc | part.step]"
                );
                return Ok(());
            }
            _ => files.push(a),
        }
    }
    // A start after a crash comes back to the crashed run's designs, not to the files and link the
    // first start was given (opening one may be what crashed it); with no record of them it opens
    // those files again. Safe mode, asked for, recovers nothing by itself.
    let restore: Option<Vec<solidcraft_engine::recovery::Run>> = restart.as_ref().filter(|r| r.restore && !safe_mode).map(|r| r.crashed.clone());
    let launch_files = if restart.is_some() { std::mem::take(&mut files) } else { Vec::new() };
    let launch_read_only: Vec<String> = if read_only { launch_files.iter().map(|f| single_instance::absolute(f)).collect() } else { Vec::new() };
    if restart.is_some() {
        links.clear();
    }
    // Files given while SolidCraft already runs open in that window, and this launch ends (#18055).
    // A launch with neither a file nor a link, which is what a taskbar or dock icon runs, asks the
    // running window to come forward and ends the same way (#25693). Not with a control port, the
    // sample or safe mode, which want a window of their own; no answer within a moment starts
    // normally.
    // Workshop links go the same way; a window from before them refuses, and this launch opens them.
    // A restart after a crash recovers the crashed run's designs (above), so it never asks for a raise.
    if !new_instance
        && !safe_mode
        && !sample
        && control_port.is_none()
        && restart.is_none()
        && let Some(endpoint) = settings.as_deref().and_then(single_instance::Endpoint::in_settings)
    {
        // A window from before the raise request refuses it, and this launch starts a window of its
        // own, as before. A launch with an option of its own (`--view`, `--theme-file`, ...) wants
        // the window that option shapes, so it never folds into the raise.
        if single_instance::is_bare(per_run, &files, &links) && single_instance::forward_raise(&endpoint) {
            return Ok(());
        }
        // Only files or links travel: a launch with an option and nothing to hand over goes on to
        // open its own window, never ends here.
        if single_instance::hands_over(&files, &links) {
            if !links.is_empty() && single_instance::forward_links(&endpoint, &links) {
                links.clear();
            }
            let absolute: Vec<String> = files.iter().map(|f| single_instance::absolute(f)).collect();
            // A window from before `--read-only` refuses read-only files, and this launch opens them itself.
            let handed = files.is_empty()
                || if read_only { single_instance::forward_read_only(&endpoint, &absolute) } else { single_instance::forward(&endpoint, &absolute) };
            if handed && links.is_empty() {
                return Ok(());
            }
            if handed {
                files.clear();
            }
        }
    }
    // The window looks the links up once it is ready.
    single_instance::hold_links(links);
    // The log on disk, which a problem report attaches the end of (`log_file`); the run
    // before's log is kept beside it. After the hand-off above: a launch that only passes its
    // files to the running window must not move that window's log aside.
    // An organization's `LogFolder` policy moves it; when that folder can't be written the log
    // stays in the data folder and says so. Read here because the logger comes first: the app's
    // own read of the policy later logs any value it ignores.
    let managed = solidcraft_ui_egui::policy::load().log_folder().map(std::path::Path::to_path_buf);
    let moved = managed.as_deref().and_then(solidcraft_ui_egui::log_file::install);
    if moved.is_none() {
        if let Some(dir) = solidcraft_engine::recovery::data_dir() {
            solidcraft_ui_egui::log_file::install(&dir.join("logs"));
        }
        if let Some(folder) = &managed {
            log::warn!("policy: LogFolder {} can't be written; the log stays in the data folder", folder.display());
        }
    }
    log::info!("SolidCraft {} ({}) started", solidcraft_ui_egui::help::VERSION, solidcraft_ui_egui::help::commit());
    if let Some(why) = ignored_command_line {
        log::warn!("startup: {why}; the command line is ignored");
    }
    // `--max-file-size 2GB`: the largest files this run reads, over Preferences, never saved (#4086).
    if let Some(value) = max_file_size {
        let applied = startup::max_file_size(value.as_deref()).and_then(|bytes| solidcraft_engine::io::limits::set_override(Some(bytes)));
        if let Err(error) = applied {
            solidcraft_engine::note!("SolidCraft: {error}");
            return Err(eframe::Error::AppCreation(std::io::Error::other(error).into()));
        }
    }
    // Settings that don't read are moved aside; launches that never got a window are counted,
    // and after a few in a row this one starts in safe mode (docs/book/src/guide/troubleshooting.md).
    let mut notes: Vec<String> = Vec::new();
    let mut failed_starts = 0;
    // Another launch is still starting: its marker and its records are not this one's to change.
    let mut beside = false;
    if let Some(dir) = &settings {
        notes.extend(startup::check_settings(dir, &[solidcraft_ui_egui::prefs::STORAGE_KEY]));
        let mut launch = startup::begin_launch(dir, restart.is_some());
        launch.hold();
        (failed_starts, beside) = (launch.failed_starts, launch.beside);
    }
    if beside {
        log::info!("startup: another SolidCraft is still starting; this launch leaves its start records alone");
    }
    if failed_starts >= startup::FAILED_STARTS_FOR_SAFE_MODE && !safe_mode {
        safe_mode = true;
        notes.push(format!("The last {failed_starts} launches stopped before the window opened, so this one is in safe mode."));
    }
    // The software renderer: safe mode, SOLIDCRAFT_RENDERER, or the `cpu` backend in Graphics,
    // which no pending Preferences choice then overrides.
    let mut cpu_renderer = safe_mode
        || startup::cpu_renderer_env(std::env::var(startup::RENDERER_ENV).ok().as_deref())
        || startup::cpu_renderer_env(backend_preference().as_deref());
    // Persist the one-start guard before any adapter, device or depth-format probe.
    // Recovery launches and explicit overrides must not consume a pending UI choice.
    let backend_override = std::env::var(startup::WGPU_BACKEND_ENV).is_ok_and(|v| !v.trim().is_empty());
    let backend_path = settings.as_ref().map(|dir| dir.join("graphics.json"));
    let may_try = !cpu_renderer && !backend_override;
    let prepare = |path: &std::path::PathBuf| {
        if beside && may_try { startup::backend_beside(path) } else { startup::prepare_backend_start(path, may_try) }
    };
    let backend_launch = match backend_path.as_ref().map(prepare).transpose() {
        Ok(launch) => launch.unwrap_or_default(),
        Err(reason) => {
            // A choice that could not be guarded must not load the requested driver.
            cpu_renderer = true;
            notes.push(reason);
            startup::BackendLaunch::default()
        }
    };
    // The choice before the one on trial can be the software renderer too.
    cpu_renderer |= startup::cpu_renderer_env(backend_launch.backend.as_deref());
    let backend_path_for_safe = backend_path.clone();
    let backend_attempt = backend_path.zip(backend_launch.attempt);
    let backend_note = backend_launch.note;
    // The launch before this one closed because its graphics device was lost (`App::watch_device`).
    let after_loss = device_lost::recent(std::env::var(device_lost::LOST_ENV).ok().as_deref(), device_lost::now_secs());
    let loss_reason = after_loss.then(|| std::env::var(device_lost::REASON_ENV).ok()).flatten();
    let loss_oom_flag = after_loss.then(|| std::env::var(device_lost::OOM_ENV).ok()).flatten();
    let after_oom_loss = after_loss && device_lost::was_out_of_memory(loss_oom_flag.as_deref(), loss_reason.as_deref());
    let after_driver_loss = after_loss && !after_oom_loss;
    // The launch before closed itself and couldn't keep every unsaved change (`App::on_exit`).
    let unkept = std::env::var(startup::UNKEPT_ENV).ok();
    if let Some(designs) = unkept.as_deref().filter(|u| !u.trim().is_empty()) {
        log::warn!("recovery: the last launch couldn't keep unsaved changes of {designs}");
    }
    if after_loss {
        if let Some(reason) = device_lost::reason(loss_reason.as_deref()) {
            log::warn!("graphics: the last launch lost its device ({reason})");
        }
        notes.push(device_lost::note(cpu_renderer, after_oom_loss, loss_reason.as_deref(), unkept.as_deref()));
    }
    // Safe graphics mode: after a launch that failed to come up or lost its device, or when asked
    // for, this one starts on the plain path (`startup::SafeGraphics`). Decided and saved before
    // any graphics device is created, so a launch that dies in the driver counts. An out-of-memory
    // loss does not force safe graphics / software rendering (#23651).
    // Failures are counted per app build and graphics drivers: an update of either tries the
    // graphics driver again (#24655).
    let tracked = control_port.is_none() && !beside;
    let previous_failed = failed_starts > 0 || after_driver_loss;
    // A launch beside another one is judged as that one is, though it is not tracked itself.
    let judged = control_port.is_none();
    let safe_build = format!("{} {}|{}", solidcraft_ui_egui::help::VERSION, solidcraft_ui_egui::help::commit(), gpu_probe::drivers_fingerprint());
    let safe_graphics = match backend_path_for_safe.as_ref() {
        Some(path) if beside => match startup::read_safe_graphics(path) {
            Ok(mut record) => {
                record.for_build(&safe_build);
                let reason = record.beside(previous_failed, judged, safe_mode);
                if reason == Some(startup::SafeGraphicsReason::Failed) && !previous_failed {
                    log::warn!(
                        "graphics: safe graphics mode, as the launch still starting beside this one after a failure; drawing on the software renderer"
                    );
                } else if let Some(reason) = reason {
                    log::warn!(
                        "graphics: {}; drawing on the software renderer",
                        startup::safe_graphics_why(reason, record.failures, failed_starts, after_driver_loss)
                    );
                }
                reason
            }
            Err(reason) => {
                log::warn!("graphics: safe graphics record not read: {reason}");
                (safe_mode || (judged && previous_failed)).then_some(startup::SafeGraphicsReason::Failed)
            }
        },
        Some(path) => match startup::update_safe_graphics(path, |record| {
            if let Some((failures, sticky)) = record.for_build(&safe_build) {
                log::info!(
                    "graphics: forgot {failures} failed full-graphics launch(es){} from another build or other graphics drivers; trying the graphics driver again",
                    if sticky { " that kept safe graphics mode on" } else { "" }
                );
            }
            let reason = record.begin(previous_failed, tracked, safe_mode);
            (reason, record.failures)
        }) {
            Ok((reason, failures)) => {
                if let Some(reason) = reason {
                    log::warn!(
                        "graphics: {}; drawing on the software renderer",
                        startup::safe_graphics_why(reason, failures, failed_starts, after_driver_loss)
                    );
                }
                reason
            }
            Err(reason) => {
                log::warn!("graphics: safe graphics record not saved: {reason}");
                (safe_mode || (tracked && previous_failed)).then_some(startup::SafeGraphicsReason::Failed)
            }
        },
        None => safe_mode.then_some(startup::SafeGraphicsReason::Asked),
    };
    if let Some(reason) = safe_graphics {
        solidcraft_engine::note!("SolidCraft graphics: safe graphics mode ({reason:?})");
    }
    let safe = safe_graphics.is_some();
    if safe_mode {
        notes.push("Safe mode: default settings (yours are kept for the next normal start), no recovery offer, software rendering.".into());
    }
    let fallback_note = std::env::var(startup::FALLBACK_NOTE_ENV).ok().map(|s| s.chars().take(4096).collect::<String>()).or(backend_note);
    if let Some(note) = &fallback_note {
        log::warn!("{note}");
        solidcraft_engine::note!("SolidCraft: {note}");
        notes.push(note.clone());
    }
    let saved_samples = if safe_mode { None } else { msaa() };
    // Safe graphics mode (asked for, or after a launch that failed to come up or lost its
    // device) runs on the software renderer, so a graphics driver that is broken can't stop the
    // window from opening.
    if safe {
        cpu_renderer = true;
    }
    // The graphics start-up test (`gpu_probe`): the device the window would get, made and drawn
    // with in a child process first. A driver that crashes, hangs or draws nothing there starts
    // this launch on the software renderer instead of taking the app down.
    // A launch that failed or lost its device: the next one on the graphics driver tests it again.
    if previous_failed {
        gpu_probe::forget(settings.as_deref());
    }
    let probe = if cpu_renderer {
        gpu_probe::Choice::default()
    } else {
        let build = format!("{} {}", solidcraft_ui_egui::help::VERSION, solidcraft_ui_egui::help::commit());
        let adapter = graphics().and_then(|v| v.get("adapter").and_then(serde_json::Value::as_str).map(str::to_string));
        let choice = gpu_probe::run_for_launch(settings.as_deref(), backend_launch.backend.as_deref(), adapter.as_deref(), &build, previous_failed);
        mark("graphics start-up test");
        if !choice.waited.is_zero() {
            solidcraft_engine::note!("SolidCraft graphics: start-up test took {:.0} ms", choice.waited.as_secs_f64() * 1000.0);
        }
        choice
    };
    let mut backend_attempt = backend_attempt;
    if probe.software {
        let why = probe.why.as_deref().unwrap_or_default();
        log::warn!("graphics: the start-up test failed ({why}); using the software renderer");
        solidcraft_engine::note!("SolidCraft graphics: start-up test failed ({why}); using the software renderer");
        cpu_renderer = true;
        // A newly chosen API that failed the test goes back to the one before; it is not
        // confirmed by a launch that ran on the software renderer.
        if let Some((path, attempt)) = backend_attempt.take()
            && let Err(reason) = startup::rollback_backend_start(&path, &attempt)
        {
            log::warn!("graphics: could not restore the previous graphics API: {reason}");
        }
    }
    let probe_note = probe
        .why
        .as_ref()
        .filter(|_| probe.software)
        .map(|why| format!("Using software rendering because the graphics driver failed a start-up test ({why})."));
    let fallback_note = match (fallback_note, probe_note) {
        (Some(note), Some(probe)) => Some(format!("{note} {probe}")),
        (note, probe) => note.or(probe),
    };
    let probe_failed = probe.software;
    // The full-graphics trial saved before the test is no attempt when the test picked software:
    // the next launch must not count it as a failed one (`startup::SafeGraphics`).
    if probe_failed
        && tracked
        && !safe
        && let Some(path) = backend_path_for_safe.as_ref()
        && let Err(reason) = startup::update_safe_graphics(path, startup::SafeGraphics::closed_normally)
    {
        log::warn!("graphics: safe graphics record not saved: {reason}");
    }
    let probe_confirm = probe.confirm.clone();
    // Automatic on Windows whose start-up test found no GPU on Direct3D 12 and passed on OpenGL's
    // (`gpu_probe::opengl_after_d3d12`) starts the window on OpenGL, this launch only; any other
    // launch starts the API it would have.
    let opengl = if probe.software {
        None
    } else {
        gpu_probe::window_api(cfg!(target_os = "windows"), backend_launch.backend.as_deref(), probe.adapter.as_deref())
    };
    if let Some(api) = opengl {
        log::info!("graphics: Direct3D 12 can't use the GPU here; starting {api} on {}", probe.adapter.as_deref().unwrap_or_default());
    }
    let mut start = gpu_probe::Start { software: cpu_renderer, tried_software: cpu_renderer, opengl, gl_auto_finish: probe.gl_auto_finish };
    // The 32-bit app: the software renderer is Direct3D 12 too, so test it before the window needs
    // it. OpenGL takes over when that draws instead; when neither does, say so rather than crash.
    if startup::PROGRAM_32_BIT && cpu_renderer && !backend_override {
        start = match start.after_software_test(gpu_probe::run_software()) {
            Ok(start) => start,
            Err(why) => return no_window(eframe::Error::AppCreation(why.into()), true, settings.as_deref(), beside, None),
        };
    }
    let cpu_renderer = start.software;
    let mut wgpu_options = wgpu_options(cpu_renderer, start.opengl.or(backend_launch.backend.as_deref()));
    if start.gl_auto_finish && !cpu_renderer {
        log::info!("graphics: OpenGL fences timed out during start-up test; using AutoFinish fence behaviour");
        gpu_probe::apply_gl_auto_finish(&mut wgpu_options);
    }
    // A start after a crash: the design files to reopen (those that stopped a start while being
    // reopened left out, #5064), and what to say: what happened and whether anything was lost,
    // from the crashed runs' records and the last one's journal, read before it becomes a report below.
    let mut restore_files = Vec::new();
    if let Some(restart) = &restart {
        let mut behind = None;
        if let (Some(runs), Some(dir)) = (&restore, solidcraft_engine::recovery::default_dir()) {
            let stuck = solidcraft_engine::recovery::stuck_reopen(&dir);
            if !stuck.is_empty() {
                solidcraft_engine::recovery::clear_reopen(&dir);
                notes.push(format!(
                    "The last session stopped while reopening {}. It was not reopened this time; open it yourself if you need it.",
                    stuck.join(", ")
                ));
            }
            let reopen = watchdog::files_to_reopen(&dir, runs, &stuck);
            behind = reopen.behind;
            restore_files = if reopen.recorded {
                reopen.files
            } else {
                launch_files.iter().map(|f| single_instance::absolute(f)).filter(|f| !stuck.contains(f)).collect()
            };
        }
        let dead = restart.crashed.last().and_then(watchdog::dead_session);
        let note = watchdog::note(restart, behind, dead.as_ref());
        log::warn!("{note}");
        notes.push(note);
    }
    // The administrator's policy, read once here: it may turn crash capture off, and the app
    // keeps it below.
    let policy = solidcraft_ui_egui::policy::load();
    // Crashes leave a report in the crash folder (solidcraft_engine::crash, docs/crash-reports.md),
    // unless the policy turns them off: then nothing is captured, natively either.
    let crashed = solidcraft_engine::crash::default_dir()
        .filter(|_| policy.allows("crash_reports"))
        .map(|dir| {
            let build = solidcraft_engine::crash::Build {
                version: solidcraft_ui_egui::help::VERSION,
                commit: solidcraft_ui_egui::help::commit(),
                built: solidcraft_ui_egui::help::build_date(),
            };
            solidcraft_engine::crash::install(dir, build)
        })
        .unwrap_or_default();
    // The recovery folder also holds the reopen guard marker (#5064); read once, reused below.
    let recovery_dir = solidcraft_engine::recovery::default_dir();
    // A crash in native code (a graphics driver) says where it happened: the exception or signal
    // and the module on Windows and macOS, and on every system the startup step the app was in.
    #[cfg(target_os = "windows")]
    native_crash::install();
    #[cfg(target_os = "macos")]
    native_crash_macos::install();
    #[cfg(target_os = "macos")]
    watchdog::start_helper(solidcraft_engine::crash::native_paths().map(|(native, _)| native), restart.as_ref());
    // OpenGL on Windows keeps it too: `native_frame::GlChildSurfaceHost` hosts OpenGL inside a
    // borderless child HWND (#2063).
    let custom_titlebar = CUSTOM_TITLEBAR && app_titlebar_wanted();
    solidcraft_engine::crash::phase("window");
    // The control channel's wake (#743): the event loop's waker, handed over when the loop
    // starts, so the control server serves requests without waiting for a GUI frame.
    let wake = control_server::Wake::default();
    if solidcraft_engine::geom::env::var_os("WINDOW_RUNNER").is_some() {
        let note = "SOLIDCRAFT_WINDOW_RUNNER is no longer used and is ignored: every start runs on the app's own window runner";
        // The log file, and stderr for a start from a terminal.
        log::warn!("{note}");
        solidcraft_engine::note!("SolidCraft: {note}");
    }
    let options = own_runner::Options {
        viewport: app_viewport(custom_titlebar)?,
        // Kept with the other settings, not in a folder named after the app id. Safe mode reads
        // and writes a scratch copy, leaving the user's settings as they were.
        settings: if safe_mode {
            let scratch = std::env::temp_dir().join(format!("solidcraft-safe-mode-{}.ron", std::process::id()));
            let _ = std::fs::remove_file(&scratch);
            Some(scratch)
        } else {
            settings.as_ref().map(|d| d.join("app.ron"))
        },
        persist_window: !safe_mode,
        wgpu: wgpu_options,
        x11: false,
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let x11 = {
        // SOLIDCRAFT_WAYLAND wins over Preferences › Graphics › Window system (#3083).
        let environment = solidcraft_engine::geom::env::var("WAYLAND");
        let preference = window_system_preference();
        let wayland_override = environment.as_deref().or(window_system_override(preference.as_deref()));
        let wayland_display = std::env::var_os("WAYLAND_DISPLAY").is_some();
        let x11 = prefer_x11(
            std::env::var_os("DISPLAY").is_some(),
            wayland_display,
            std::env::var("XDG_CURRENT_DESKTOP").ok().as_deref(),
            wayland_override,
        );
        // Without a Wayland socket winit opens on X11 anyway.
        let _ = WINDOW_SYSTEM.set(if x11 || !wayland_display { "x11" } else { "wayland" });
        x11
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let options = own_runner::Options { x11, ..options };
    // Files opened from Finder and the Dock arrive as events, not arguments.
    #[cfg(target_os = "macos")]
    open_documents::install();
    let created = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let created_in_app = created.clone();
    let starting = settings.clone().filter(|_| !beside);
    let instance_dir = settings.clone();
    let attempt_in_app = backend_attempt.clone();
    // A tracked full-graphics launch reports how it went (`startup::SafeGraphics`).
    // Not a launch the start-up test put on the software renderer: it says nothing of full graphics.
    let graphics_path_in_app = backend_path_for_safe.clone().filter(|_| !safe && tracked && !probe_failed);
    // A panic on the window's thread ends the app without `on_exit`; this disconnects from the
    // 3D mouse driver then too.
    #[cfg(target_os = "macos")]
    let _driver_client = DriverClient;
    // Windows touchpad two-finger scroll arrives as pixels, not wheel notches (#15353). winit reads
    // this when the event loop is built, so it is set before the runner builds it.
    #[cfg(target_os = "windows")]
    winit::platform::windows::set_touchpad_wheels(true);
    mark("run_native");
    let own_wake = wake.clone();
    #[cfg(target_os = "windows")]
    let gl_surface_host = Some(std::sync::Arc::new(native_frame::GlChildSurfaceHost::default()));
    #[cfg(target_os = "windows")]
    let gl_surface_host_in_app = gl_surface_host.clone();
    // `native_window`: the main window; the runner's `CreationContext` has none (`own_runner`).
    let make = move |cc: &eframe::CreationContext<'_>,
                     native_window: Option<std::sync::Arc<winit::window::Window>>|
          -> Result<App, Box<dyn std::error::Error + Send + Sync>> {
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        let creation_window: &dyn raw_window_handle::HasWindowHandle = match &native_window {
            Some(window) => window.as_ref(),
            None => cc,
        };
        created_in_app.store(true, std::sync::atomic::Ordering::SeqCst);
        solidcraft_engine::crash::phase("app setup");
        mark("window and device ready");
        solidcraft_ui_egui::install_logic_input_guard(&cc.egui_ctx);
        #[cfg(target_os = "macos")]
        macos_double_click_interval(&cc.egui_ctx, objc2_app_kit::NSEvent::doubleClickInterval());
        #[cfg(target_os = "windows")]
        solidcraft_ui_egui::revision_dialog::set_local_offset_source(local_zone::offset_seconds);
        solidcraft_ui_egui::fonts::setup_bundled_fonts(&cc.egui_ctx);
        solidcraft_ui_egui::fonts::load_system_fonts_in_background(&cc.egui_ctx);
        solidcraft_ui_egui::fonts::add_system_font_fallback(&cc.egui_ctx);
        mark("fonts");
        let dialog_folder = DialogFolder::default();
        // The file chooser that opens may not be the desktop's own: the session bus is asked
        // now, so the answer is there when a file is opened (#10159).
        #[cfg(target_os = "linux")]
        desktop_chooser::start(&cc.egui_ctx);
        let mut app = SolveApp::new(Session::new_design("Untitled"), services(cc, native_window.as_deref(), &dialog_folder));
        app.apply_off_thread = Some(solidcraft_ui_egui::dialogs::APPLY_AT_ONCE);
        // Windows with OpenGL when the child surface host could not attach: fall back to the system title bar (#22530, #2063).
        #[cfg(target_os = "windows")]
        let gl_surface_hosted = gl_surface_host_in_app.as_ref().is_some_and(|host| host.hosts_viewport(egui::ViewportId::ROOT));
        #[cfg(not(target_os = "windows"))]
        let gl_surface_hosted = false;
        let picked = cc.wgpu_render_state.as_ref().map(|rs| rs.adapter.get_info().backend);
        let opengl_window = picked.is_some_and(|b| startup::system_title_bar_for_adapter(cfg!(target_os = "windows"), b, gl_surface_hosted));
        let switch_to_system = custom_titlebar && opengl_window;
        let custom_titlebar = custom_titlebar && !opengl_window;
        if switch_to_system {
            cc.egui_ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(true));
            solidcraft_engine::note!("SolidCraft window: OpenGL adapter; using the system title bar");
        }
        app.custom_titlebar = custom_titlebar;
        #[cfg(target_os = "windows")]
        {
            // Windows: the taskbar button shows the mark even when slow first frames keep the
            // taskbar waiting for the window's icon.
            if !native_frame::set_class_icon(creation_window) {
                solidcraft_engine::note!("SolidCraft window: no class icon; the taskbar may show a generic one");
            }
            // Every window that draws SolidCraft's title bar hands it to Windows: the main
            // window here, a pop-out when it first draws its bar (#13996).
            native_frame::register(&cc.egui_ctx);
            // The OS hit test offers the resize border, at the window's DPI, from the first
            // message (#1381).
            app.native_resize_border = custom_titlebar && native_frame::install(creation_window);
            if custom_titlebar && !app.native_resize_border {
                solidcraft_engine::note!("SolidCraft window: no native resize border; egui edge zones instead");
            }
        }
        // macOS: AppKit must not move the window from a press on a tab or a bar button (#13005).
        #[cfg(target_os = "macos")]
        if !native_titlebar_macos::install(creation_window) {
            solidcraft_engine::note!("SolidCraft window: could not stop native title bar drags; tabs may move the window");
        }
        app.integrated_titlebar = cfg!(target_os = "macos");
        app.cpu_meshing = safe_mode || safe;
        app.safe_graphics = safe;
        app.graphics_probe_failed = probe_failed;
        app.graphics_fallback = fallback_note.clone();
        let stored_ui = cc.storage.and_then(|s| solidcraft_ui_egui::prefs::stored(|k| s.get_string(k)));
        restore_preferences(&mut app, stored_ui.as_deref(), graphics().as_ref(), safe_mode);
        // Plugin approvals live in the plugins folder's grant store, shared with the command
        // line and headless MCP; safe mode keeps to its own empty preferences.
        if !safe_mode {
            app.share_plugin_grants();
        }
        // The administrator's policy holds in safe mode too.
        app.policy = policy;
        solidcraft_ui_egui::policy::enforce(&mut app);
        // A person with no saved settings gets the organization's settings profile, once. Safe
        // mode keeps to the defaults, so it does not import the optional customization.
        if stored_ui.is_none() && !safe_mode {
            solidcraft_ui_egui::policy::apply_settings_profile(&mut app);
        }
        #[cfg(feature = "usage-stats")]
        app.load_usage_stats(cc.storage.and_then(|s| s.get_string(solidcraft_ui_egui::usage_stats::STORAGE_KEY)).as_deref());
        if let Some(path) = &theme_file
            && let Err(e) = solidcraft_ui_egui::prefs::follow_theme_file_for_run(&mut app, path)
        {
            app.set_status(format!("--theme-file: {e}"), true);
        }
        // Before the first frame: a drag can start as soon as the window shows.
        #[cfg(target_os = "windows")]
        let window_move = {
            let mut window_move = native_frame::WindowMove::default();
            window_move.follow(app.preferences.windows_smooth_window_drag);
            window_move
        };
        mark("app state and prefs");
        // The window device's one lost callback, kept where the panels, the blur and the
        // pictures drawn on it look (`gpu::window_device`). egui draws 1x (`multisampling`).
        // A GPU error before the 3D view's setup is logged, not wgpu's panic.
        if let Some(rs) = cc.wgpu_render_state.as_ref() {
            solidcraft_ui_egui::gpu::log_window_errors(rs);
            app.graphics.software = rs.adapter.get_info().device_type == eframe::wgpu::DeviceType::Cpu;
        }
        let gpu = cc.wgpu_render_state.as_ref().map(|rs| LostWatch {
            lost: solidcraft_ui_egui::gpu::watch_window(rs, 1).lost,
            after_loss: after_driver_loss,
            cpu_renderer: app.graphics.software,
            lost_at: None,
            reason: String::new(),
        });
        // The window's adapter is the one the start-up test passed on, or the next launch tests again.
        if let (Some(path), Some(rs)) = (&probe_confirm, cc.wgpu_render_state.as_ref()) {
            gpu_probe::confirm(path, &rs.adapter.get_info());
        }
        let gpu_setup = cc.wgpu_render_state.as_ref().map(|rs| gpu_setup(&mut app, rs, saved_samples, safe));
        // `--control`/the environment name a port for this run; otherwise the preference (off
        // by default) opens its port, and turning it off or on later takes effect at once
        // (docs/control-protocol.md).
        let ctx = cc.egui_ctx.clone();
        let control_wake = wake.clone();
        solidcraft_ui_egui::control_switch::launch(
            &mut app,
            Box::new(move |listen| control_server::start(listen, ctx.clone(), control_wake.clone())),
            control_port,
        );
        // The agent chat's MCP bridge reaches the app through an endpoint of its own, started
        // on a free port the first time the chat connects (docs/agent-chat.md).
        let ctx = cc.egui_ctx.clone();
        let agent_wake = wake.clone();
        app.agent_chat.control_starter = Some(Box::new(move |tx| control_server::listen_agent(tx, ctx.clone(), &agent_wake)));
        // Later launches with a file hand it to this window instead of opening another app. Not
        // when driven over the control channel or by `--new-instance`.
        if !new_instance && !sample && control_port.is_none() {
            single_instance::start(instance_dir.as_deref(), &cc.egui_ctx);
        }
        // `--read-only` covers the files named on the command line: the first this many of `files`.
        // Finder's come after them, and the designs reopened from the last session only when none was
        // named, so neither opens read-only.
        let read_only_count = if read_only { files.len() } else { 0 };
        // A launch from Finder: its files arrived before the window.
        #[cfg(target_os = "macos")]
        let files = {
            open_documents::set_ui(&cc.egui_ctx);
            [files, open_documents::take()].concat()
        };
        // No design given: the designs open at the last quit, when the preference asks (#5542).
        // Not when driven over the control channel, whose clients expect a fresh design.
        // A design that stopped the last session while it was being reopened is skipped this
        // time, so one bad file cannot brick every launch (#5064).
        app.reopen_guard_dir = recovery_dir.clone();
        // The effect may be what the driver gave up on; the first frame stores it off, so
        // another stop, even during the setup, cannot bring it back.
        let cleared_background = after_loss && !app.preferences.background_shader.is_empty();
        if cleared_background {
            let language = solidcraft_ui_text::Locale::for_language(&app.preferences.language);
            notes.push(solidcraft_ui_egui::tr!(language, "prefs.background_shader_after_loss", name = &app.preferences.background_shader));
            app.preferences.background_shader.clear();
        }
        // After a crash: the design files the crashed run had open (its unsaved ones are recovered
        // below), marked as reopening as the last session's are (#5064).
        let files = if let (Some(_), Some(dir)) = (&restore, recovery_dir.as_deref()) {
            solidcraft_engine::recovery::begin_reopen(dir, &restore_files);
            restore_files
        } else if files.is_empty() && !sample && control_port.is_none() {
            let (reopen, skipped) = solidcraft_ui_egui::documents::reopen_plan(&app, recovery_dir.as_deref());
            if !skipped.is_empty() {
                let names: Vec<String> = skipped
                    .iter()
                    .map(|p| std::path::Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.clone()))
                    .collect();
                notes.push(format!(
                    "The last session stopped while reopening {}. It was not reopened this time; open it yourself if you need it.",
                    names.join(", ")
                ));
            }
            reopen
        } else {
            files
        };
        // A shutdown or restart closes the app cleanly instead of killing it (#7345). The window
        // runs its logic when woken, as for a control request: a repaint alone waits for a frame
        // the compositor does not give a covered window on Wayland, and the app stayed open (#35638).
        #[cfg(unix)]
        {
            let ctx = cc.egui_ctx.clone();
            let quit_wake = wake.clone();
            if let Err(error) = system_quit::install(move || {
                ctx.request_repaint();
                quit_wake.run_logic_now();
            }) {
                log::warn!("shutdown signals: {error}");
            }
        }
        let nav_bridge = nav_bridge::NavBridge::start(&cc.egui_ctx);
        let openaxis = openaxis::OpenAxis::start(&cc.egui_ctx);
        // The rest is slow on some computers: it runs after the window shows, a step a frame,
        // behind the starting page (#1210).
        // The 3D view's shader compile starts with the first step and runs beside the app: the
        // start page does not wait for it (#1210).
        let opening = sample || !files.is_empty();
        // Driven over the control channel, the app still waits for it before it takes commands:
        // clients take pictures of the view as soon as they are connected.
        let mut setup = solidcraft_ui_egui::starting::Starting::default();
        if let Some(gpu_setup) = gpu_setup {
            if control_port.is_some() {
                setup = setup.until("", move |a: &mut App, ctx| view_step(a, ctx, &gpu_setup));
            } else {
                setup = setup.beside(move |a: &mut App, ctx| view_step(a, ctx, &gpu_setup));
            }
        }
        let mut scan = None;
        let setup = setup
            .then(if opening { "starting.design" } else { "" }, move |a: &mut App, _ctx| {
                solidcraft_engine::crash::phase("design");
                let app = &mut a.solve;
                if sample {
                    if let Err(e) = app.session.run_script(&solidcraft_engine::sample::script()) {
                        app.set_status(format!("sample: {e}"), true);
                    }
                    app.session.doc_mut().name = "Sample Plate".into();
                    app.session.mark_saved();
                    app.session.undo.clear();
                    // Built straight into the session, so nothing asked for a fit: frame it at the
                    // home view as any opened design is (#9195). The fit waits for the first layout.
                    app.cam.set_view(solidcraft_viewport::StandardView::Iso);
                    app.fit_view();
                }
                // Lock files next to open designs: a design open on another computer says so (#5467),
                // the files given at launch included.
                solidcraft_ui_egui::open_elsewhere::start(app);
                // After a crash, the files the first start opened read-only open read-only again.
                app.open_handed_files(files.iter().enumerate().map(|(i, f)| (f.clone(), i < read_only_count || launch_read_only.contains(f))));
                // No file and no sample: the empty design takes Units of new designs (#1205).
                // An opened file and the sample part keep the units they were saved or built with.
                if files.is_empty() && !sample {
                    solidcraft_ui_egui::prefs::apply_new_design(app);
                }
                // No design given: the start page (not when driven over the control channel, whose
                // clients expect the design view; `ui.home` shows it there).
                if app.preferences.home_on_launch(!files.is_empty(), sample, control_port.is_some()) {
                    let rev = app.session.revision;
                    app.home.show(rev);
                }
            })
            .until("starting.recovery", move |a: &mut App, _ctx| {
                solidcraft_engine::crash::phase("recovery");
                let app = &mut a.solve;
                // Autosave, and offer what crashed sessions left behind.
                if let Some(dir) = recovery_dir.as_ref() {
                    // Keep drawing the starting page during folder I/O. No autosave or
                    // restore runs against a partial scan, even on a slow drive.
                    if scan.is_none() {
                        match spawn_recovery_scan(dir.clone(), _ctx.clone(), wake.clone()) {
                            Ok(worker) => scan = Some(worker),
                            Err(error) => log::warn!("recovery: scanning on the window thread: {error}"),
                        }
                    }
                    let startup = match scan.as_ref().map(Worker::poll) {
                        Some(Poll::Running) => return false,
                        Some(Poll::Done(result)) => result,
                        Some(Poll::Failed) | None => Startup::scan(dir),
                    };
                    startup.install(app, std::time::Duration::MAX);
                    solidcraft_ui_egui::prefs::set_autosave(app);
                    // The copies follow every change, so a start after a crash loses nothing.
                    if let Some(autosave) = app.autosave.as_mut() {
                        autosave.keep_current = true;
                    }
                    // After a crash: its unsaved designs come back without asking.
                    if let Some(runs) = &restore {
                        solidcraft_ui_egui::recovery_ui::restore_after_crash(app, runs);
                    }
                    // Safe mode keeps autosaving but offers nothing: the entries wait for a normal start.
                    if safe_mode {
                        app.recoverable.clear();
                    }
                }
                // Tell the user about crashes since the last start (after the recovery offer is set up).
                // A start that restored the designs after a crash says so in its note instead of
                // opening the crash report; the report is listed there as any other.
                if restore.is_none() {
                    solidcraft_ui_egui::crash_ui::announce(app, &crashed);
                }
                if !notes.is_empty() {
                    app.set_status(notes.join(" "), true);
                }
                #[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
                {
                    a.space_mouse = Some(space_mouse::SpaceMouse::start(_ctx, a.nav_bridge.claim()));
                }
                #[cfg(target_os = "macos")]
                {
                    let app = &mut a.solve;
                    let native_menu = match native_menu::NativeMenu::new(app, _ctx) {
                        Ok(menu) => Some(menu),
                        Err(error) => {
                            app.set_status(format!("System menu: {error}"), true);
                            None
                        }
                    };
                    app.native_file_menu = native_menu.is_some();
                    a.native_menu = native_menu;
                }
                mark("app created");
                solidcraft_engine::crash::phase("first frame");
                true
            });
        Ok(App {
            // Before `app` moves: the settings as read, already on disk.
            prefs_writer: PrefsWriter::read(app.prefs()),
            clear_stored_background: cleared_background,
            settings_input: false,
            solve: app,
            setup,
            gpu_job: None,
            recovery: device_recovery::Recovery {
                software: Some(software_wgpu_options),
                inputs: device_recovery::Inputs { safe, safe_mode, cpu_renderer },
                ..Default::default()
            },
            starting,
            backend_attempt: attempt_in_app,
            safe_graphics_record: graphics_path_in_app,
            full_graphics_up: None,
            window_frames: 0,
            frames: 0,
            up: false,
            take_focus_unwanted: control_port.is_some(),
            come_forward: come_forward::ComeForward::default(),
            native_window,
            gpu,
            unkept: Vec::new(),
            #[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
            space_mouse: None,
            #[cfg(target_os = "macos")]
            native_menu: None,
            nav_bridge,
            openaxis,
            pointers: winit_pointers::WinitPointers::default(),
            dialog_folder,
            ctx: cc.egui_ctx.clone(),
            #[cfg(target_os = "windows")]
            window_move,
            #[cfg(target_os = "windows")]
            wheel_gestures: solidcraft_ui_egui::WebWheelGestures::every_point_swipes(),
            #[cfg(target_os = "windows")]
            gl_surface_host: gl_surface_host_in_app,
            #[cfg(target_os = "windows")]
            gl_backend_active: picked == Some(eframe::wgpu::Backend::Gl),
        })
    };
    #[cfg(target_os = "windows")]
    let surface_host: Option<std::sync::Arc<dyn solidcraft_window_gpu::SurfaceHost>> =
        gl_surface_host.map(|host| host as std::sync::Arc<dyn solidcraft_window_gpu::SurfaceHost>);
    #[cfg(not(target_os = "windows"))]
    let surface_host: Option<std::sync::Arc<dyn solidcraft_window_gpu::SurfaceHost>> = None;
    let mut kept = None;
    let result = own_runner::run(options, make, &own_wake, surface_host, &mut kept);
    control_server::remove_token_file();
    single_instance::stop();
    startup::launch_over();
    if result.is_ok()
        && let Some(app) = &mut kept
    {
        app.leave();
    }
    match result {
        Err(e) if !created.load(std::sync::atomic::Ordering::SeqCst) => {
            no_window(e, start.tried_software, settings.as_deref(), beside, backend_attempt.as_ref())
        }
        r => r,
    }
}

fn spawn_recovery_scan(folder: std::path::PathBuf, ctx: egui::Context, wake: control_server::Wake) -> std::io::Result<Worker<Startup>> {
    Worker::spawn_with_wake(
        "recovery scan",
        move || {
            // A control request can arrive while setup still blocks app logic. A covered
            // window may get no frame for a repaint, so resume logic directly too.
            wake.run_logic_now();
            ctx.request_repaint();
        },
        move || Startup::scan(&folder),
    )
}

#[test]
fn recovery_scan_wakes_logic_with_the_result_ready_without_a_frame() {
    solidcraft_engine_app::install();
    let h = solidcraft_ui_egui::scenario::Harness::new();
    let wake = control_server::Wake::default();
    let (tx, woken) = std::sync::mpsc::channel();
    wake.set(move || tx.send(()).unwrap());
    let scan = spawn_recovery_scan(h.dir.join("recovery"), h.ctx.clone(), wake).unwrap();
    woken.recv_timeout(std::time::Duration::from_secs(60)).unwrap();
    assert!(matches!(scan.poll(), Poll::Done(_)));
}

/// What the 3D view's setup step needs from the window's graphics device.
struct GpuSetup {
    rs: eframe::egui_wgpu::RenderState,
    /// The scene's depth buffer bits (a float one where every adapter has it).
    depth_bits: u8,
    /// The anti-aliasing the settings ask for.
    samples: u16,
    /// The sample counts the device draws the scene with.
    supported: Vec<u32>,
    /// The scene's sample count, from both.
    scene_samples: u32,
}

/// The window device's setup for the 3D view (adapters for Preferences, the API, the depth format
/// and the sample counts), at the start and for a new device after a lost one
/// (`device_recovery`). `saved_samples`: the anti-aliasing the settings ask for; `safe`: safe
/// graphics mode.
fn gpu_setup(app: &mut SolveApp, rs: &eframe::egui_wgpu::RenderState, saved_samples: Option<u16>, safe: bool) -> GpuSetup {
    app.services.graphics_adapters = rs
        .available_adapters
        .iter()
        .map(|adapter| {
            let info = adapter.get_info();
            (info.name.clone(), format!("{} ({:?}, {:?})", info.name, info.device_type, info.backend))
        })
        .collect();
    // The card saved when the window's adapter was chosen: read at the first setup and kept for
    // a new device after a lost one.
    if app.services.graphics_adapter_at_start.is_none() {
        app.services.graphics_adapter_at_start = Some(app.preferences.graphics_adapter.clone());
    }
    let info = rs.adapter.get_info();
    app.services.graphics_backend = match info.backend {
        eframe::wgpu::Backend::Vulkan => Some("vulkan"),
        eframe::wgpu::Backend::Dx12 => Some("dx12"),
        eframe::wgpu::Backend::Gl => Some("gl"),
        eframe::wgpu::Backend::Metal => Some("metal"),
        _ => None,
    };
    if !app.preferences.graphics_adapter.is_empty() && !solidcraft_ui_egui::prefs::same_graphics_card(&app.preferences.graphics_adapter, &info.name) {
        solidcraft_engine::note!(
            "SolidCraft graphics: preferred adapter {:?} was not used; using {:?} instead",
            app.preferences.graphics_adapter,
            info.name
        );
    }
    solidcraft_ui_egui::gpu::expect_look(&app.preferences);
    let samples = scene_msaa_request(saved_samples);
    // Read from the device itself: no second instance lists every adapter for it.
    let float_depth = !safe && rs.device.features().contains(startup::FLOAT_DEPTH_STENCIL);
    let depth_bits = if float_depth { FLOAT_DEPTH_BITS } else { DEPTH_BITS };
    let supported = scene_sample_choices(depth_bits, STENCIL_BITS, |depth| {
        solidcraft_ui_egui::gpu::supported_msaa_samples(&rs.adapter, &rs.device, rs.target_format, depth)
    });
    // Safe graphics draws the scene without anti-aliasing; the saved choice is kept. The
    // software renderer draws 1x unless a level was chosen (#3321).
    let software = info.device_type == eframe::wgpu::DeviceType::Cpu;
    let scene_samples =
        if safe { 1 } else { software_samples(scene_samples(info.backend, u32::from(samples), &supported), software, saved_samples.is_some()) };
    GpuSetup { rs: rs.clone(), depth_bits, samples, supported, scene_samples }
}

/// Whether the 3D view's pipelines may compile on a worker thread beside the window.
/// OpenGL shares one WGL/EGL context across the device: running shader compilation and `check_msaa`
/// on a worker thread bounces that context against the window thread while it paints.
fn compile_pipelines_off_thread(backend: eframe::wgpu::Backend) -> bool {
    backend != eframe::wgpu::Backend::Gl
}

/// The 3D view's setup (#1210): the shader compile runs on a [`Worker`] beside the window, whose
/// start page is usable meanwhile; a design opened before it is done says in its view that the
/// view is being prepared. The pipelines go in use the frame after it is done. `true` once it is
/// over: the view has its pipelines, or says it can't draw (the compile failed).
///
/// [`Worker`]: solidcraft_ui_egui::starting::Worker
fn view_step(a: &mut App, ctx: &egui::Context, gpu: &GpuSetup) -> bool {
    let gpu_meshing = !a.solve.cpu_meshing;
    let (scene_samples, depth_bits) = (gpu.scene_samples, gpu.depth_bits);
    let build = move |rs: &eframe::egui_wgpu::RenderState| {
        let built = SolveApp::build_wgpu_split(rs, depth_bits, STENCIL_BITS, scene_samples, gpu_meshing);
        solidcraft_ui_egui::gpu::install_picture_renderer(rs);
        built
    };
    let Some(job) = &a.gpu_job else {
        let info = gpu.rs.adapter.get_info();
        solidcraft_engine::note!(
            "SolidCraft graphics: {:?}, MSAA {scene_samples}x (requested {}x), {} ({:?})",
            info.backend,
            gpu.samples,
            info.name,
            info.device_type
        );
        // A new device after a loss is no startup step (`device_recovery`).
        if !a.up {
            solidcraft_engine::crash::phase("viewport pipelines (shader compile)");
        }
        // Home's pictures, drawn off the window thread, wait for the renderer the compile installs.
        solidcraft_engine::capture::coming(true);
        a.solve.viewport.gpu_preparing = true;
        if !compile_pipelines_off_thread(info.backend) {
            log::info!("viewport pipelines: {:?} uses one context; compiling on the window's thread", info.backend);
            gpu_ready(a, gpu, build(&gpu.rs));
            mark("viewport pipelines");
            return true;
        }
        let rs = gpu.rs.clone();
        match Worker::spawn("viewport pipelines", ctx.clone(), move || build(&rs)) {
            Ok(job) => a.gpu_job = Some(job),
            Err(e) => {
                log::warn!("viewport pipelines: no thread for them ({e}); compiling on the window's thread");
                gpu_ready(a, gpu, build(&gpu.rs));
                return true;
            }
        }
        return false;
    };
    match job.poll() {
        Poll::Running => return false,
        Poll::Done(built) => gpu_ready(a, gpu, built),
        // The compile panicked (its crash report is written): the view says it can't draw, rather
        // than staying empty.
        Poll::Failed => {
            a.solve.gpu_unavailable();
            solidcraft_engine::capture::coming(false);
        }
    }
    a.gpu_job = None;
    mark("viewport pipelines");
    true
}

/// The viewport's pipelines, compiled beside the window, in use.
fn gpu_ready(a: &mut App, gpu: &GpuSetup, built: solidcraft_ui_egui::WgpuBuilt) {
    let app = &mut a.solve;
    app.adopt_wgpu(&gpu.rs, built);
    let scene_samples = app.viewport.gpu.map_or(gpu.scene_samples, |g| g.samples);
    app.msaa_supported = gpu.supported.clone();
    app.preferences.msaa = u32::from(gpu.samples);
    // The graphics driver is loaded now; it may have put its own exception filter in front of ours.
    #[cfg(target_os = "windows")]
    native_crash::reinstall();
    // Reflect a confirmed probe fallback or an unsupported saved count in Graphics.
    solidcraft_ui_egui::prefs::check_msaa(app, u32::from(gpu.samples));
    // A new device after a lost one is set up with the choice saved by then (`recovery_msaa`).
    app.msaa_at_setup = Some(app.preferences.msaa);
    let info = gpu.rs.adapter.get_info();
    // As the adapter step names it (`startup_step`), so a report reads the API, adapter and driver
    // of the run that failed (`crash::graphics`).
    solidcraft_engine::crash::set_environment(&format!(
        "Renderer: {:?} {} ({:?}, driver {} {}), MSAA {scene_samples}x",
        info.backend, info.name, info.device_type, info.driver, info.driver_info
    ));
}

/// The software renderer's window setup, for a lost device replaced in this process
/// (`device_recovery`); made only then.
fn software_wgpu_options() -> eframe::egui_wgpu::WgpuConfiguration {
    wgpu_options(true, None)
}

/// The window's graphics setup: eframe's own (`WgpuConfiguration::default()`), which lets wgpu
/// pick the adapter (a high-performance one, `WGPU_POWER_PREF` aside), with wgpu's default
/// limits, flags and present mode. The backends are wgpu's (`WGPU_BACKEND`, else every one it
/// was built with), except on Windows, where Automatic starts D3D12 alone, as Firefox's WebGPU
/// does there (`startup::window_backends`). The D3D12 compiler uses viewport-gpu's shared
/// bundle policy, including for software recovery. Otherwise only two things are ours, both the user's
/// choice:
/// - `preference` (`graphics.json`'s `backend`, Preferences › Graphics › Graphics API: `dx12`,
///   `vulkan`, `gl` or a comma list) starts those backends, unless `WGPU_BACKEND` names others;
///   Preferences' adapter (or `WGPU_ADAPTER_NAME`) is taken when it is there.
/// - `cpu`, the software renderer (safe mode, `SOLIDCRAFT_RENDERER=cpu`, the `cpu` backend, or the
///   launch after one that failed): wgpu's fallback adapter (WARP, lavapipe, llvmpipe). On
///   Windows it starts D3D12 alone, WARP's API, so no other graphics driver is loaded beside it:
///   a driver that crashes the process can't stop the window from opening.
fn wgpu_options(cpu: bool, preference: Option<&str>) -> eframe::egui_wgpu::WgpuConfiguration {
    let mut options = eframe::egui_wgpu::WgpuConfiguration::default();
    if let eframe::egui_wgpu::WgpuSetup::CreateNew(setup) = &mut options.wgpu_setup {
        // egui-wgpu reads BackendOptions straight from the environment. Override only the
        // compiler so the main window and software recovery share the headless/probe policy:
        // Windows must never load an unrelated DXC from PATH.
        setup.instance_descriptor.backend_options.dx12.shader_compiler = solidcraft_viewport_gpu::dx12_compiler();
        // wgpu-types 30's `GlBackendOptions::from_env_or_default` omits `WGPU_GL_FENCE_BEHAVIOR`.
        setup.instance_descriptor.backend_options.gl.fence_behavior = setup.instance_descriptor.backend_options.gl.fence_behavior.with_env();
        let env_set = std::env::var(startup::WGPU_BACKEND_ENV).is_ok_and(|v| !v.trim().is_empty());
        if let Some(backends) = startup::window_backends(cfg!(target_os = "windows"), env_set, cpu, preference) {
            solidcraft_engine::note!("SolidCraft graphics: starting {backends:?}");
            setup.instance_descriptor.backends = backends;
        }
        let environment = std::env::var("WGPU_ADAPTER_NAME").ok();
        let adapter = graphics().and_then(|v| v.get("adapter").and_then(serde_json::Value::as_str).map(str::to_string));
        startup::configure_adapter(setup, cpu, environment, adapter);
        // egui-wgpu's own request, lowered only for an adapter below its limits, with the
        // adapter's own sample counts and 32-bit float depth with stencil where offered
        // (`window_device_request`).
        let base = setup.device_descriptor.clone();
        setup.device_descriptor = std::sync::Arc::new(move |adapter| solidcraft_viewport_gpu::window_device_request(adapter, base(adapter)));
    }
    options
}

/// A failed renderer returns here before app creation. A fresh process avoids reusing winit's
/// event loop or a failed device: a rejected Preferences choice goes back to the API before it,
/// else the launch starts once more on the software renderer (`tried_cpu`: this one was it).
/// `beside`: another launch is still starting, and the start marker is that one's.
fn no_window(
    error: eframe::Error,
    tried_cpu: bool,
    settings: Option<&std::path::Path>,
    beside: bool,
    backend_attempt: Option<&(std::path::PathBuf, startup::BackendAttempt)>,
) -> eframe::Result {
    log::error!("the window could not open: {error}");
    solidcraft_engine::note!("SolidCraft: the window could not open: {error}");
    // This failure was handled, so neither the marker nor the journal should call it a crash.
    if let Some(dir) = settings.filter(|_| !beside) {
        startup::started(dir);
    }
    solidcraft_engine::crash::end_session();
    // The launches below follow this one; it is not still starting beside them.
    startup::launch_over();
    // A rejected UI choice goes back to its previous API before the software renderer.
    // This is separate from startup::started: a handled failure is not confirmation.
    if let Some((path, attempt)) = backend_attempt {
        match startup::rollback_backend_start(path, attempt) {
            Ok(()) => {
                if let Ok(exe) = std::env::current_exe() {
                    let note = startup::backend_reverted_note(&attempt.requested, &attempt.previous);
                    let mut command = std::process::Command::new(exe);
                    command.args(std::env::args_os().skip(1)).env_remove(startup::RETRY_BACKEND_ENV).env(startup::FALLBACK_NOTE_ENV, note);
                    match command.status() {
                        Ok(status) if status.success() => return Ok(()),
                        Ok(_) => return Err(error),
                        Err(reason) => log::error!("could not restart with the previous graphics API: {reason}"),
                    }
                }
            }
            Err(reason) => log::warn!("could not restore the previous graphics API: {reason}"),
        }
    }
    let explicit = std::env::var(startup::WGPU_BACKEND_ENV).is_ok_and(|v| !v.trim().is_empty());
    if !explicit
        && !tried_cpu
        && let Ok(exe) = std::env::current_exe()
    {
        let previous = std::env::var(startup::FALLBACK_NOTE_ENV).unwrap_or_default();
        let note = startup::fallback_note(&previous, &error.to_string());
        log::warn!("{note}");
        solidcraft_engine::note!("SolidCraft: {note}");
        let mut command = std::process::Command::new(exe);
        command
            .args(std::env::args_os().skip(1))
            .env(startup::FALLBACK_NOTE_ENV, note)
            .env(startup::RENDERER_ENV, "cpu")
            .env_remove(startup::RETRY_BACKEND_ENV);
        match command.status() {
            Ok(status) if status.success() => return Ok(()),
            // The final try showed its own message.
            Ok(_) => return Err(error),
            Err(e) => log::error!("could not start again on the software renderer: {e}"),
        }
    }
    let system = std::env::var("PROCESSOR_ARCHITEW6432").ok();
    let message = if explicit {
        format!("SolidCraft could not open its window with WGPU_BACKEND.\n\n{error}\n\nChange or remove WGPU_BACKEND to try another graphics API.")
    } else if let Some(message) = startup::needs_64_bit_message(&error.to_string(), startup::PROGRAM_32_BIT, system.as_deref()) {
        message
    } else {
        startup::no_window_message(&error.to_string(), settings)
    };
    let _ = rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title("SolidCraft could not start")
        .set_description(message)
        .set_buttons(rfd::MessageButtons::Ok)
        .show();
    Err(error)
}

/// Linux: the window system this run opened with (`wayland` or `x11`), for Preferences (#3083).
#[cfg(all(unix, not(target_os = "macos")))]
static WINDOW_SYSTEM: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();

/// The window system this run uses, where there is a choice (Linux).
fn window_system_now() -> Option<&'static str> {
    #[cfg(all(unix, not(target_os = "macos")))]
    return WINDOW_SYSTEM.get().copied();
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    None
}

/// Preferences › Graphics › Window system (`graphics.json`'s `window_system`), read before the
/// window opens.
#[cfg(all(unix, not(target_os = "macos")))]
fn window_system_preference() -> Option<String> {
    graphics().and_then(|v| v.get("window_system").and_then(serde_json::Value::as_str).map(str::to_string))
}

/// The window system preference as the `SOLIDCRAFT_WAYLAND` value it stands for: `wayland` is
/// `1`, `x11` is `0`, and `auto` (or anything else) leaves the choice to [`prefer_x11`].
#[cfg(all(unix, not(target_os = "macos")))]
fn window_system_override(preference: Option<&str>) -> Option<&'static str> {
    match preference.map(str::trim) {
        Some("wayland") => Some("1"),
        Some("x11") => Some("0"),
        _ => None,
    }
}

/// Whether to run through XWayland rather than native Wayland. winit has no file drag-and-drop
/// on Wayland (only on X11), so dropping files from the file manager showed a "no" cursor: use
/// XWayland when it's there. Except on compositors where XWayland is a worse default: niri
/// (xwayland-satellite breaks maximize/restore) and Hyprland (fractional scale with
/// `force_zero_scaling` plus `GDK_SCALE` makes the UI ~2.5× oversized, #10480). Those stay on
/// native Wayland and give up file drops. `SOLIDCRAFT_WAYLAND=1` keeps native Wayland,
/// `SOLIDCRAFT_WAYLAND=0` forces XWayland.
#[cfg(all(unix, not(target_os = "macos")))]
fn prefer_x11(display: bool, wayland_display: bool, desktop: Option<&str>, wayland_override: Option<&str>) -> bool {
    match wayland_override.map(str::trim) {
        Some("0") => return display,
        Some(_) => return false,
        None => {}
    }
    display && !(native_wayland_desktop(desktop) && wayland_display)
}

/// Desktops that keep Automatic on native Wayland when a Wayland socket is present.
#[cfg(all(unix, not(target_os = "macos")))]
fn native_wayland_desktop(desktop: Option<&str>) -> bool {
    desktop.is_some_and(|d| {
        d.split(':').any(|name| {
            let name = name.trim();
            name.eq_ignore_ascii_case("niri") || name.eq_ignore_ascii_case("Hyprland")
        })
    })
}

#[cfg(all(unix, not(target_os = "macos")))]
const CHOOSER_NO_SESSION_BUS: &str = "file.open.portal_fallback.no_session_bus";
#[cfg(all(unix, not(target_os = "macos")))]
const CHOOSER_NO_PORTAL_SERVICE: &str = "file.open.portal_fallback.no_portal_service";
#[cfg(all(unix, not(target_os = "macos")))]
const CHOOSER_XWAYLAND: &str = "file.open.portal_fallback.xwayland";

/// No file chooser can open at all: neither the portal nor zenity is there (#34098).
#[cfg(all(unix, not(target_os = "macos")))]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
const CHOOSER_NONE: &str = "file.open.no_chooser";

/// A file or folder chooser is about to open: on Linux it may not be the desktop's own, or there
/// may be none, and the user is told (#10159, #34098).
fn note_file_window() {
    #[cfg(target_os = "linux")]
    desktop_chooser::note_opening();
}

/// What the status line says when the chooser is not the desktop's own for `reason`, and whether
/// that is an error: without the portal `rfd` runs `zenity`, and without that too nothing opens.
#[cfg(all(unix, not(target_os = "macos")))]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn chooser_message(reason: &'static str, zenity: bool) -> (&'static str, bool) {
    match reason {
        CHOOSER_NO_SESSION_BUS | CHOOSER_NO_PORTAL_SERVICE if !zenity => (CHOOSER_NONE, true),
        _ => (reason, false),
    }
}

/// Whether the chooser that opens is NOT the desktop's own, and why.
///
/// `rfd` opens the file chooser through the XDG desktop portal; when the portal is not there it
/// falls back to zenity, which opens a window that does not belong to SolidCraft and that the
/// application never mentions. The application has to know that: this decision is what the warning
/// is built on.
///
/// * `dbus_session`: the session bus is there (`DBUS_SESSION_BUS_ADDRESS`).
/// * `portal_service`: the file chooser portal answers on it.
/// * `wayland_display`: a Wayland session runs (`WAYLAND_DISPLAY`).
/// * `x11_display`: the window is an X11 one (`DISPLAY`, or XWayland).
///
/// `None` means the desktop's own chooser is the one that opens and there is nothing to say;
/// `Some` carries the reason to report.
#[cfg(all(unix, not(target_os = "macos")))]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn desktop_chooser_fallback(dbus_session: bool, portal_service: bool, wayland_display: bool, x11_display: bool) -> Option<&'static str> {
    // Without a session bus there is no bus to reach the portal on, so the chooser is not the
    // desktop's own whatever else is there.
    if !dbus_session {
        return Some(CHOOSER_NO_SESSION_BUS);
    }
    // The bus is there but the portal does not answer on it: `rfd` falls back to zenity.
    if !portal_service {
        return Some(CHOOSER_NO_PORTAL_SERVICE);
    }
    // Under XWayland the window is an X11 one while the session is a Wayland one, and the portal
    // refuses to parent its chooser to an X11 window: `rfd` falls back to zenity.
    if wayland_display && x11_display {
        return Some(CHOOSER_XWAYLAND);
    }
    None
}

#[cfg(all(test, unix, not(target_os = "macos")))]
mod backend_tests {
    use super::prefer_x11;

    #[test]
    fn xwayland_by_default_native_wayland_on_niri_hyprland_and_the_override_wins() {
        // XWayland whenever there's an X display, for file drag-and-drop.
        assert!(prefer_x11(true, true, Some("GNOME"), None));
        assert!(prefer_x11(true, false, None, None));
        assert!(!prefer_x11(false, true, Some("KDE"), None));
        // niri / Hyprland (alone or in a desktop list) under Wayland stays native.
        assert!(!prefer_x11(true, true, Some("niri"), None));
        assert!(!prefer_x11(true, true, Some("niri:GNOME"), None));
        assert!(!prefer_x11(true, true, Some("Hyprland"), None));
        assert!(!prefer_x11(true, true, Some("hyprland"), None));
        // Without a Wayland socket (nested X session) still uses X11.
        assert!(prefer_x11(true, false, Some("niri"), None));
        assert!(prefer_x11(true, false, Some("Hyprland"), None));
        // SOLIDCRAFT_WAYLAND: anything but 0 keeps Wayland, 0 forces XWayland (when present).
        assert!(!prefer_x11(true, true, Some("GNOME"), Some("1")));
        assert!(!prefer_x11(true, true, Some("GNOME"), Some("")));
        assert!(prefer_x11(true, true, Some("niri"), Some("0")));
        assert!(prefer_x11(true, true, Some("Hyprland"), Some("0")));
        assert!(!prefer_x11(false, true, Some("niri"), Some("0")));
    }

    /// Preferences › Graphics › Window system stands for the same values (#3083).
    #[test]
    fn the_window_system_preference_maps_to_the_override() {
        use super::window_system_override as over;
        assert_eq!(
            (over(Some("wayland")), over(Some("x11")), over(Some("auto")), over(None), over(Some("junk"))),
            (Some("1"), Some("0"), None, None, None)
        );
        // Wayland chosen on GNOME keeps native Wayland; X11 chosen on niri goes through XWayland.
        assert!(!prefer_x11(true, true, Some("GNOME"), over(Some("wayland"))));
        assert!(prefer_x11(true, true, Some("niri"), over(Some("x11"))));
    }

    /// The file chooser must say when it is NOT the desktop's own: `rfd` falls back to zenity
    /// when the XDG portal is not there, and the user gets a foreign window with no explanation.
    #[test]
    fn the_file_picker_says_when_it_is_not_the_desktops_own_chooser() {
        use super::desktop_chooser_fallback;
        // The normal case: the portal is there, the desktop's own chooser opens, nothing to say.
        assert_eq!(desktop_chooser_fallback(true, true, true, false), None);
        // No session bus: the portal can not be reached at all, so `rfd` falls back to zenity.
        assert!(
            desktop_chooser_fallback(false, true, true, false).is_some(),
            "without a D-Bus session bus the file chooser is not the desktop's own: the user has to be told"
        );
        // The bus is there but the portal service is not: same fallback, same warning.
        assert!(
            desktop_chooser_fallback(true, false, true, false).is_some(),
            "without the desktop portal service the file chooser is not the desktop's own: the user has to be told"
        );
        // XWayland: the parent window is an X11 one and the portal refuses it, so `rfd` falls back.
        assert!(
            desktop_chooser_fallback(true, true, true, true).is_some(),
            "under XWayland the portal rejects the parent window: the user has to be told"
        );
    }

    /// Without the portal and without zenity no file window opens: that is an error that says what
    /// is missing, never "the file chooser that opened" (#34098).
    #[test]
    fn a_file_picker_that_cannot_open_is_an_error() {
        use super::{CHOOSER_NONE, CHOOSER_XWAYLAND, chooser_message, desktop_chooser_fallback};
        for (bus, portal) in [(false, false), (true, false)] {
            let reason = desktop_chooser_fallback(bus, portal, false, true).unwrap();
            assert_eq!(chooser_message(reason, true), (reason, false));
            assert_eq!(chooser_message(reason, false), (CHOOSER_NONE, true));
        }
        // The portal answers: nothing says that its window fails to open.
        assert_eq!(chooser_message(CHOOSER_XWAYLAND, false), (CHOOSER_XWAYLAND, false));
    }

    #[test]
    fn the_desktops_title_bar_only_when_asked_for() {
        use super::titlebar_choice;
        // Nothing set: the application bar is the title bar, as before.
        assert!(titlebar_choice(None, None));
        // graphics.json's `titlebar`.
        assert!(!titlebar_choice(None, Some("system")));
        assert!(titlebar_choice(None, Some("app")));
        // SOLIDCRAFT_TITLEBAR wins over the file; empty counts as unset; case and spaces don't matter.
        assert!(!titlebar_choice(Some(" System "), Some("app")));
        assert!(titlebar_choice(Some("app"), Some("system")));
        assert!(!titlebar_choice(Some(""), Some("system")));
        // Anything unknown keeps the application bar.
        assert!(titlebar_choice(Some("ssd"), None));
    }
}

#[cfg(test)]
mod tickets_http_tests {
    use super::tickets_call;
    use solidcraft_ui_egui::agent_chat::backend::HttpRequest;
    use std::io::{Read, Write};

    /// A server that answers without a length and keeps the connection open unless the request
    /// asked to close it: the reply ends only when the connection does (#17932).
    #[test]
    fn a_ticket_reply_without_a_length_ends_without_waiting_for_the_timeout() {
        let Ok(listener) = std::net::TcpListener::bind("127.0.0.1:0") else { return };
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            // The whole request, body too: a connection closed with part of the request unread is
            // reset, and the client then gets an error instead of the reply (os error 22 on macOS)
            // whenever the body arrives after the headers were read.
            let mut request = Vec::new();
            let mut buf = [0u8; 4096];
            let whole = |request: &[u8]| {
                let Some(head) = request.windows(4).position(|w| w == b"\r\n\r\n") else { return false };
                let headers = String::from_utf8_lossy(&request[..head]).to_ascii_lowercase();
                let length = headers.lines().find_map(|l| l.strip_prefix("content-length:")).and_then(|v| v.trim().parse::<usize>().ok());
                request.len() >= head + 4 + length.unwrap_or(0)
            };
            while !whole(&request) {
                let n = stream.read(&mut buf).unwrap();
                assert!(n > 0, "the request ended early");
                request.extend_from_slice(&buf[..n]);
            }
            let reply = b"HTTP/1.1 201 Created\r\nContent-Type: application/json\r\n\r\n{\"id\":\"up1\"}";
            stream.write_all(reply).unwrap();
            let close = String::from_utf8_lossy(&request).to_ascii_lowercase().contains("connection: close");
            if !close {
                std::thread::sleep(std::time::Duration::from_secs(5));
            }
        });
        let request = HttpRequest {
            method: "POST",
            url: format!("http://127.0.0.1:{port}/api/uploads"),
            headers: vec![("Content-Type".into(), "application/json".into())],
            body: Some(b"{}".to_vec()),
            timeout_s: 3,
        };
        let started = std::time::Instant::now();
        let reply = tickets_call(&request);
        assert_eq!(reply, Ok((201, br#"{"id":"up1"}"#.to_vec())), "after {:?}", started.elapsed());
        assert!(started.elapsed() < std::time::Duration::from_secs(2), "the reply ended with the connection, not the timeout");
        server.join().unwrap();
    }
}

#[cfg(test)]
mod end_process_tests {
    use std::path::PathBuf;

    /// The file the process that ends writes to, and whether this is that process.
    const MARKER_ENV: &str = "SOLIDCRAFT_END_PROCESS_TEST";

    /// Memory a thread holds, which says when it is freed.
    struct Held(PathBuf);

    impl Drop for Held {
        fn drop(&mut self) {
            let _ = std::fs::write(&self.0, "freed");
        }
    }

    thread_local! {
        static HELD: std::cell::RefCell<Option<Held>> = const { std::cell::RefCell::new(None) };
    }

    /// The process that ends, started by the test below.
    #[test]
    fn ending() {
        let Some(marker) = std::env::var_os(MARKER_ENV).map(PathBuf::from) else { return };
        std::fs::write(&marker, "held").unwrap();
        HELD.with_borrow_mut(|held| *held = Some(Held(marker)));
        super::end_process();
    }

    /// Ending the process leaves the window thread's thread-locals as they are: freeing the
    /// models they keep took half a minute after a large design.
    #[test]
    fn ending_the_process_does_not_free_the_threads_memory_first() {
        let marker = std::env::temp_dir().join(format!("solidcraft-end-process-{}", std::process::id()));
        let ended = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "end_process_tests::ending", "--test-threads=1"])
            .env(MARKER_ENV, &marker)
            .output()
            .unwrap();
        let said = std::fs::read_to_string(&marker).unwrap_or_default();
        let _ = std::fs::remove_file(&marker);
        assert!(ended.status.success(), "{ended:?}");
        assert_eq!(said, "held", "{ended:?}");
    }
}

#[cfg(test)]
mod background_after_loss_tests {
    #[test]
    fn the_stored_background_is_cleared_and_nothing_else() {
        let stored = r#"{"preferences":{"background_shader":"dusk/dusk","language":"de"},"recent":["a"]}"#;
        let cleared: serde_json::Value = serde_json::from_str(&super::without_background(stored).unwrap()).unwrap();
        assert_eq!(cleared, serde_json::json!({"preferences": {"background_shader": "", "language": "de"}, "recent": ["a"]}));
        assert_eq!(super::without_background(r#"{"preferences":{"background_shader":""}}"#), None);
        assert_eq!(super::without_background(r#"{"background_shader":"dusk/dusk"}"#), None, "only the stored shape counts");
        assert_eq!(super::without_background(r#"{"preferences":{}}"#), None);
        assert_eq!(super::without_background("not json"), None);
    }
}

#[cfg(test)]
mod prefs_writer_tests {
    /// In-process MCP-to-UI integration, without opening a native window or socket session.
    #[test]
    fn app_management_mcp_tools_reach_the_real_ui_without_dialogs() {
        use serde_json::{Value, json};
        solidcraft_engine_app::install();
        struct Desktop(solidcraft_ui_egui::scenario::Harness);
        impl solidcraft_mcp::Backend for Desktop {
            fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
                let reply = self.0.call(method, params);
                if reply["ok"] == true {
                    Ok(reply["result"].clone())
                } else {
                    Err(reply["error"].as_str().unwrap_or("unexpected control reply").into())
                }
            }
            fn has_ui(&self) -> bool {
                true
            }
            fn describe(&self) -> String {
                "in-process desktop UI harness".into()
            }
        }
        fn call(b: &mut Desktop, tool: &str, args: Value, fails: bool) -> Value {
            let reply = solidcraft_mcp::call_tool(b, tool, &args);
            assert_eq!(reply["isError"] == true, fails, "{tool}: {reply}");
            assert!(b.0.app.docs.closing.is_none() && b.0.app.docs.quitting.is_none());
            assert!(!b.0.app.prefs_window.shell.open);
            reply
        }
        let mut b = Desktop(solidcraft_ui_egui::scenario::Harness::new());
        b.0.app.run("parameters.add", json!({"name": "width", "expression": "12 mm"})).unwrap();
        let original = b.0.app.session.document_id.clone();
        call(&mut b, "documents", json!({"action": "new"}), false);
        assert_eq!(b.0.app.docs.count(), 2);
        call(&mut b, "documents", json!({"action": "switch", "index": 0}), false);
        assert_eq!(b.0.app.session.document_id, original);
        call(&mut b, "documents", json!({"action": "close"}), true);
        call(&mut b, "quit_app", json!({}), true);
        assert!(!b.0.app.quit_requested && b.0.app.session.is_dirty());
        let before = b.0.app.preferences.theme.clone();
        call(&mut b, "preferences", json!({"open": "General", "theme": "light"}), true);
        assert_eq!(b.0.app.preferences.theme, before);
        call(&mut b, "preferences", json!({"theme": "light", "default_units": "cm"}), false);
        assert_eq!(b.0.app.preferences.theme, "light");
        let prefs = call(&mut b, "preferences", json!({}), false);
        assert!(prefs["content"][0]["text"].as_str().unwrap().contains("cm"));
        call(&mut b, "agent_cursor", json!({"show": true, "speed": "instant", "follow_camera": true}), false);
        assert!(b.0.app.ui.agent_cursor.show && b.0.app.ui.agent_cursor.follow_camera);
        assert_eq!(b.0.call("ui.agent_cursor", json!({}))["result"]["speed"], "instant");
        if let Ok(dir) = std::env::var("SOLIDCRAFT_APP_TOOLS_EVIDENCE") {
            // Real egui UI paint, not a native-window or geometry-rendering claim.
            let ctx = egui::Context::default();
            solidcraft_ui_egui::fonts::setup_bundled_fonts(&ctx);
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 1000.0));
            let mut textures = std::collections::HashMap::new();
            let mut shapes = Vec::new();
            for _ in 0..4 {
                let raw = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
                let output = ctx.run_ui(raw, |ui| {
                    b.0.app.logic(ui.ctx());
                    b.0.app.ui(ui);
                });
                solidcraft_ui_kit::test_textures_update(&mut textures, &output.textures_delta);
                shapes = output.shapes;
            }
            std::fs::create_dir_all(&dir).unwrap();
            solidcraft_ui_kit::test_raster(&ctx, shapes, 1.0, screen, &textures)
                .save(std::path::Path::new(&dir).join("app-tools-no-dialog.png"))
                .unwrap();
        }
        call(&mut b, "documents", json!({"action": "close", "force": true}), false);
        assert_eq!(b.0.app.docs.count(), 1);
        assert_ne!(b.0.app.session.document_id, original);
        call(&mut b, "quit_app", json!({}), false);
        assert!(b.0.app.quit_requested);
    }

    /// #23624: the Assistant tools reach the real per-tab Assistant through the app's own handler:
    /// they list and read it, a prompt that cannot start an agent is refused and taken back, and the
    /// person's message box is left alone.
    #[test]
    fn assistant_mcp_tools_reach_the_real_ui_and_leave_the_composer_alone() {
        use serde_json::{Value, json};
        solidcraft_engine_app::install();
        struct Desktop(solidcraft_ui_egui::scenario::Harness);
        impl solidcraft_mcp::Backend for Desktop {
            fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
                let reply = self.0.call(method, params);
                if reply["ok"] == true {
                    Ok(reply["result"].clone())
                } else {
                    Err(reply["error"].as_str().unwrap_or("unexpected control reply").into())
                }
            }
            fn has_ui(&self) -> bool {
                true
            }
            fn describe(&self) -> String {
                "in-process desktop UI harness".into()
            }
        }
        let text = |reply: &Value| reply["content"][0]["text"].as_str().unwrap_or_default().to_string();
        let mut b = Desktop(solidcraft_ui_egui::scenario::Harness::new());
        b.0.app.preferences.ai_features = true;
        b.0.app.agent_chat.input = "a half-written message".into();

        let list = solidcraft_mcp::call_tool(&mut b, "assistant_list", &json!({}));
        assert_ne!(list["isError"], true, "{list}");
        let listed: Value = serde_json::from_str(&text(&list)).unwrap();
        assert_eq!(listed["tabs"].as_array().map(Vec::len), Some(1), "{listed}");
        assert_eq!(listed["tabs"][0]["document"], json!(b.0.app.session.document_id));

        let read = solidcraft_mcp::call_tool(&mut b, "assistant_read", &json!({"include_model_summary": true}));
        assert_ne!(read["isError"], true, "{read}");
        let read: Value = serde_json::from_str(&text(&read)).unwrap();
        assert_eq!((read["items"].clone(), read["failures"].clone()), (json!([]), json!([])), "{read}");
        assert_eq!((read["model"]["bodies_count"].as_u64(), read["model"]["features_count"].as_u64()), (Some(0), Some(0)), "{read}");

        let wait = solidcraft_mcp::call_tool(&mut b, "assistant_wait", &json!({"timeout_ms": 5_000, "summary_only": true}));
        assert_ne!(wait["isError"], true, "{wait}");
        let waited: Value = serde_json::from_str(&text(&wait)).unwrap();
        assert_eq!(
            (waited["timed_out"].as_bool(), waited["closed"].as_bool(), waited["items"].clone()),
            (Some(false), Some(false), json!([])),
            "{waited}"
        );
        assert_eq!(waited["model"]["features_count"], 0, "{waited}");

        // No agent is installed or configured here: the start fails, so nothing was sent.
        let sent = solidcraft_mcp::call_tool(&mut b, "assistant_send", &json!({"prompt": "Add a 5 mm hole"}));
        assert_eq!(sent["isError"], true, "{sent}");
        assert!(text(&sent).contains("nothing was sent"), "{sent}");
        assert_eq!(b.0.app.agent_chat.input, "a half-written message");
        assert!(!b.0.app.agent_chat.items.iter().any(|i| matches!(i, solidcraft_ui_egui::agent_chat::Item::User { .. })));

        let stop = solidcraft_mcp::call_tool(&mut b, "assistant_stop", &json!({}));
        assert_ne!(stop["isError"], true, "{stop}");
        let reset = solidcraft_mcp::call_tool(&mut b, "assistant_reset", &json!({}));
        assert_ne!(reset["isError"], true, "{reset}");
        let reset_val: Value = serde_json::from_str(&text(&reset)).unwrap();
        assert_eq!(reset_val["reset"], true, "{reset_val}");
        assert_eq!(b.0.app.agent_chat.input, "a half-written message");
        // With the Assistant off, all six say so.
        b.0.app.preferences.ai_features = false;
        for (tool, args) in [
            ("assistant_list", json!({})),
            ("assistant_read", json!({})),
            ("assistant_send", json!({"prompt": "x"})),
            ("assistant_stop", json!({})),
            ("assistant_reset", json!({})),
            ("assistant_wait", json!({})),
        ] {
            let reply = solidcraft_mcp::call_tool(&mut b, tool, &args);
            assert_eq!(reply["isError"], true, "{tool}: {reply}");
            assert!(text(&reply).contains("turned off"), "{tool}: {reply}");
        }
    }

    use super::PrefsWriter;
    use solidcraft_ui_egui::prefs::{NavigatorStyle, STORAGE_KEY};
    use std::collections::HashMap;
    use std::time::{Duration, Instant};

    /// eframe's settings file: what was flushed to disk is what the next start reads.
    #[derive(Default)]
    struct Disk {
        pending: HashMap<String, String>,
        flushed: HashMap<String, String>,
        flushes: usize,
    }

    impl eframe::Storage for Disk {
        fn get_string(&self, key: &str) -> Option<String> {
            self.pending.get(key).cloned()
        }
        fn set_string(&mut self, key: &str, value: String) {
            self.pending.insert(key.into(), value);
        }
        fn remove_string(&mut self, key: &str) {
            self.pending.remove(key);
        }
        fn flush(&mut self) {
            self.flushed = self.pending.clone();
            self.flushes += 1;
        }
    }

    fn new_app() -> solidcraft_ui_egui::SolveApp {
        solidcraft_ui_egui::SolveApp::new(solidcraft_engine_app::session(), solidcraft_ui_egui::Services::default())
    }

    #[test]
    fn the_first_frame_after_a_lost_device_stores_the_background_off() {
        let mut app = new_app();
        app.preferences.background_shader = "dusk/dusk".into();
        app.preferences.language = "de".into();
        let mut disk = Disk::default();
        disk.pending.insert(STORAGE_KEY.into(), app.prefs());
        assert!(super::clear_stored_background(&mut disk), "a stored effect is turned off");
        assert_eq!(disk.flushes, 1);
        app.preferences.background_shader.clear();
        let expected: serde_json::Value = serde_json::from_str(&app.prefs()).unwrap();
        let flushed: serde_json::Value = serde_json::from_str(&disk.flushed[STORAGE_KEY]).unwrap();
        assert_eq!(flushed, expected, "only the effect changes");
        assert!(!super::clear_stored_background(&mut disk), "nothing more to turn off");
        assert_eq!(disk.flushes, 1);
    }

    /// #8275: Preferences' View navigator and Display quality, changed and confirmed, are on disk
    /// in that frame, so the next start has them even when this one never closes normally (ended
    /// from the Task Manager, a sign-out, a hang or crash in the graphics driver on the way out).
    #[test]
    fn changed_settings_reach_the_disk_in_the_frame_they_change() {
        let mut app = new_app();
        let mut disk = Disk::default();
        let mut writer = PrefsWriter::read(app.prefs());
        let now = Instant::now();
        assert_eq!(writer.store(&mut disk, app.prefs(), now), None);
        assert_eq!(disk.flushes, 0, "the settings read at start are not written again");
        app.preferences.navigation.navigator_style = NavigatorStyle::Custom;
        app.preferences.display_quality = "fine".into();
        assert!(writer.due(true, now), "a frame with input is checked");
        assert_eq!(writer.store(&mut disk, app.prefs(), now), None);
        assert_eq!(disk.flushes, 1, "flushed at once, not left for eframe's next save");
        assert_eq!(writer.store(&mut disk, app.prefs(), now + Duration::from_secs(5)), None);
        assert_eq!(disk.flushes, 1, "unchanged settings are not written again");

        // The next start reads them.
        let mut next = new_app();
        let stored = solidcraft_ui_egui::prefs::stored(|k| disk.flushed.get(k).cloned()).expect("settings on disk");
        next.load_prefs(&stored);
        assert_eq!(next.preferences.navigation.navigator_style, NavigatorStyle::Custom);
        assert_eq!(next.preferences.display_quality, "fine");
        assert!(disk.flushed.contains_key(STORAGE_KEY));
    }

    /// A frame without input is checked only right after one with input (whose clicks the UI
    /// handled in that frame); after that, idle frames cost nothing. Pointer motion, which comes
    /// every frame while the mouse moves, doesn't count as input.
    #[test]
    fn frames_are_checked_with_input_and_once_after_it() {
        let now = Instant::now();
        let mut writer = PrefsWriter::default();
        assert!(!writer.due(false, now));
        assert!(writer.due(true, now));
        assert!(writer.due(false, now), "the frame after input");
        assert!(!writer.due(false, now));

        let click = egui::Event::PointerButton {
            pos: egui::Pos2::ZERO,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        };
        assert!(super::changes_settings(&click));
        assert!(super::changes_settings(&egui::Event::Text("5".into())));
        assert!(!super::changes_settings(&egui::Event::PointerMoved(egui::Pos2::ZERO)));
        assert!(!super::changes_settings(&egui::Event::MouseMoved(egui::Vec2::X)));
    }

    /// A wheel or a pinch comes in every frame while the view zooms: its frames don't read the
    /// settings out, but one a second after it does, so a value stepped with the wheel is still
    /// on disk within a second, and an idle app gets a frame for it.
    #[test]
    fn wheel_frames_are_checked_once_a_second_after_not_each_frame() {
        let mut app = new_app();
        let mut disk = Disk::default();
        let mut writer = PrefsWriter::read(app.prefs());
        let start = Instant::now();
        let frame = Duration::from_millis(16);
        let wheel = egui::Event::MouseWheel {
            source: egui::MouseWheelSource::Unknown,
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, 1.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
        };
        assert!(!super::changes_settings(&wheel) && super::settles_settings_later(&wheel));
        assert!(super::settles_settings_later(&egui::Event::Zoom(1.1)));
        // Half a second of zooming: no frame reads the settings.
        let mut checked = 0;
        for n in 0..30u32 {
            let now = start + frame * n;
            assert!(writer.check_later(now) <= PrefsWriter::INTERVAL);
            if writer.due(false, now) {
                checked += 1;
            }
        }
        assert_eq!(checked, 0, "no frame of the zoom reads the settings");
        // A value stepped with the wheel in that time is written when the second is up.
        app.preferences.ui_scale = 1.5;
        let then = start + PrefsWriter::INTERVAL;
        assert!(writer.due(false, then), "the frame asked for a second after the wheel");
        assert_eq!(writer.store(&mut disk, app.prefs(), then), None);
        assert_eq!(disk.flushes, 1);
        assert!(!writer.due(false, then + frame), "nothing waits after it");
    }

    /// A window position in physical pixels is egui's points at the window's scale; a scale or
    /// position that is not a usable number answers nothing, so eframe's repaint stands.
    #[test]
    fn pointer_motion_is_read_in_points() {
        assert_eq!(super::pointer_in_points(300.0, 150.0, 2.0), Some(egui::pos2(150.0, 75.0)));
        assert_eq!(super::pointer_in_points(10.0, 20.0, 1.0), Some(egui::pos2(10.0, 20.0)));
        assert_eq!(super::pointer_in_points(10.0, 20.0, 0.0), None);
        assert_eq!(super::pointer_in_points(f64::NAN, 20.0, 1.0), None);
        assert_eq!(super::pointer_in_points(1e300, 20.0, 1.0), None);
    }

    /// A setting that changes in every frame (for example while a slider is dragged) doesn't
    /// write the file in every frame: at most once a second, and the last change is on disk at
    /// most a second after it was made, with a frame asked for then so an idle app writes it.
    #[test]
    fn a_continuous_change_is_written_once_a_second_and_its_end_soon_after() {
        let mut app = new_app();
        let mut disk = Disk::default();
        let mut writer = PrefsWriter::read(app.prefs());
        let start = Instant::now();
        let frame = Duration::from_millis(16);
        let mut asked = None;
        // 1.5 s of dragging at 60 frames a second, with input in every frame.
        for n in 0..94u32 {
            let now = start + frame * n;
            app.preferences.ui_scale = 1.25 + n as f32 / 100.0;
            assert!(writer.due(true, now));
            asked = writer.store(&mut disk, app.prefs(), now);
        }
        assert_eq!(disk.flushes, 2, "the first change at once, then one a second later");
        let wait = asked.expect("the last value waits, and a frame is asked for when it can be written");
        assert!(wait <= PrefsWriter::INTERVAL);

        // The drag ends: no more input. Frames before the wait is over don't even look.
        let end = start + frame * 93;
        assert!(writer.due(false, end + frame), "the frame right after input");
        assert!(!writer.due(false, end + frame * 2), "an idle frame before the wait is over");
        // The frame asked for writes the last value.
        let then = end + wait;
        assert!(writer.due(false, then));
        assert_eq!(writer.store(&mut disk, app.prefs(), then), None);
        assert_eq!(disk.flushes, 3);
        let mut next = new_app();
        let stored = solidcraft_ui_egui::prefs::stored(|k| disk.flushed.get(k).cloned()).expect("settings on disk");
        next.load_prefs(&stored);
        assert_eq!(next.preferences.ui_scale, 1.25 + 93.0 / 100.0, "the value the drag ended at");
        assert!(!writer.due(false, then + frame), "nothing waits any more");
    }
}

#[cfg(test)]
mod dialog_folder_tests {
    use super::{DialogFolder, DialogKind, SaveAsEnd};
    use std::path::{Path, PathBuf};

    /// Creo saves each version as a file of its own (`plate.prt.3`): the Open dialog lists them,
    /// and not another file with something else after the extension.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn the_open_dialog_lists_creo_versions() {
        let creo = super::case_variants(&["prt", "asm"]);
        // A pattern here is an extension, with at most one `*`, at its end.
        let listed = |name: &str| {
            creo.iter().any(|p| match p.strip_suffix('*') {
                Some(start) => name.contains(&format!(".{start}")),
                None => name.ends_with(&format!(".{p}")),
            })
        };
        for name in ["plate.prt", "plate.prt.3", "TOP.ASM.12", "plate.prt.104", "top.asm"] {
            assert!(listed(name), "{name}: {creo:?}");
        }
        for name in ["plate.prt.bak", "plate.prt.zip", "plate.3", "notes.txt"] {
            assert!(!listed(name), "{name}: {creo:?}");
        }
        assert_eq!(creo.first().map(String::as_str), Some("prt"), "the plain extension comes first");
        assert_eq!(super::case_variants(&["step"]), ["step", "STEP"]);
        assert_eq!(super::case_variants(&["stpz"]), ["stpz", "STPZ", "stpZ"]);
        assert!(super::any_case(&["prt"]).contains(&"prt.1*".to_string()), "the assistant's file picker too");
    }

    /// #37777: macOS's panel took a folder such as `spring_1.17x0.47` for a file, `47` being one
    /// of Creo's version numbers among the allowed extensions. It is given no list then.
    #[test]
    fn the_macos_dialog_gets_no_list_that_would_close_numbered_folders() {
        let filters = |ext: &str| vec![("Parts".to_string(), vec!["step".to_string()]), ("Creo".to_string(), vec![ext.to_string()])];
        assert!(super::dialog_filters(filters("47"), true).is_empty(), "one number anywhere closes folders");
        assert_eq!(super::dialog_filters(filters("47"), false), filters("47"), "other systems keep their list");
        // A digit among letters is no version number.
        for ext in ["3mf", "*", "prt.1*", ""] {
            assert_eq!(super::dialog_filters(filters(ext), true), filters(ext), "{ext:?}");
        }
    }

    /// #7756: a file dialog opens where the last one left off, not in the home folder.
    #[test]
    fn the_next_dialog_opens_in_the_folder_of_the_file_chosen_last() {
        let folder = DialogFolder::default();
        assert_eq!(folder.folder(), None, "before any choice the system decides");
        folder.chosen(Path::new("/work/prints/bracket.stl"));
        assert_eq!(folder.folder(), Some(PathBuf::from("/work/prints")));
        // A bare file name has no folder to remember.
        folder.chosen(Path::new("bracket.step"));
        assert_eq!(folder.folder(), Some(PathBuf::from("/work/prints")));
    }

    /// A folder picker remembers the folder itself. Remembering its parent would open the next
    /// dialog one level above the folder the user chose.
    #[test]
    fn a_folder_picker_remembers_the_picked_folder_itself() {
        let folder = DialogFolder::default();
        folder.chosen(Path::new("/work/project/assets"));
        assert_eq!(folder.folder(), Some(PathBuf::from("/work/project")), "a file's parent");
        folder.chosen_folder(Path::new("/work/project/assets"));
        assert_eq!(folder.folder(), Some(PathBuf::from("/work/project/assets")));
        folder.chosen_folder(Path::new(""));
        assert_eq!(folder.folder(), Some(PathBuf::from("/work/project/assets")), "an empty path leaves the last folder");
    }

    /// Save As starts beside the open design (#7756), and a folder chosen since wins until another
    /// design is opened or saved.
    #[test]
    fn the_open_design_moves_the_folder_only_when_it_changes() {
        let folder = DialogFolder::default();
        folder.design(Some("/work/lid/lid.solidcraft"));
        assert_eq!(folder.folder(), Some(PathBuf::from("/work/lid")));
        folder.chosen(Path::new("/exports/lid.3mf"));
        folder.design(Some("/work/lid/lid.solidcraft"));
        assert_eq!(folder.folder(), Some(PathBuf::from("/exports")), "the same design again leaves the export folder");
        folder.design(None);
        assert_eq!(folder.folder(), Some(PathBuf::from("/exports")), "a new, unsaved design has no folder of its own");
        folder.design(Some("/work/base/base.solidcraft"));
        assert_eq!(folder.folder(), Some(PathBuf::from("/work/base")));
    }

    /// #5522: with the folder settings empty, every kind of dialog opens where it did before.
    #[test]
    fn empty_folder_settings_keep_the_folder_last_used() {
        let folder = DialogFolder::default();
        folder.settings("", "  ");
        for kind in [DialogKind::Open, DialogKind::Design, DialogKind::Export] {
            assert_eq!(folder.folder_for(kind, |_| true), None, "{kind:?}: the system decides");
        }
        folder.design(Some("/work/lid/lid.solidcraft"));
        folder.picked(DialogKind::Export, Path::new("/exports/lid.3mf"));
        for kind in [DialogKind::Open, DialogKind::Design, DialogKind::Export] {
            assert_eq!(folder.folder_for(kind, |_| true), Some(PathBuf::from("/exports")), "{kind:?}");
        }
    }

    /// #5522: a design never saved is saved in the Designs folder; Save As for a saved design opens
    /// beside it; Open keeps the folder last used.
    #[test]
    fn a_design_never_saved_is_saved_in_the_designs_folder() {
        let folder = DialogFolder::default();
        folder.settings("/home/sam/Designs", "");
        folder.picked(DialogKind::Open, Path::new("/downloads/bracket.step"));
        assert_eq!(folder.folder_for(DialogKind::Design, |_| true), Some(PathBuf::from("/home/sam/Designs")));
        assert_eq!(folder.folder_for(DialogKind::Open, |_| true), Some(PathBuf::from("/downloads")));
        assert_eq!(folder.folder_for(DialogKind::Export, |_| true), Some(PathBuf::from("/downloads")), "no Exports folder");
        folder.design(Some("/work/lid/lid.solidcraft"));
        assert_eq!(folder.folder_for(DialogKind::Design, |_| true), Some(PathBuf::from("/work/lid")));
        folder.design(None);
        assert_eq!(folder.folder_for(DialogKind::Design, |_| true), Some(PathBuf::from("/home/sam/Designs")), "a new design");
    }

    /// #5522: exports open in the Exports folder, then in the folder last chosen for an export,
    /// whatever design is opened in between. A new Exports folder starts over.
    #[test]
    fn exports_open_in_the_exports_folder_until_another_is_chosen() {
        let folder = DialogFolder::default();
        folder.settings("", "/home/sam/Prints");
        folder.design(Some("/work/lid/lid.solidcraft"));
        assert_eq!(folder.folder_for(DialogKind::Export, |_| true), Some(PathBuf::from("/home/sam/Prints")));
        folder.picked(DialogKind::Export, Path::new("/home/sam/Prints/lids/lid.stl"));
        folder.design(Some("/work/base/base.solidcraft"));
        assert_eq!(folder.folder_for(DialogKind::Export, |_| true), Some(PathBuf::from("/home/sam/Prints/lids")));
        assert_eq!(folder.folder_for(DialogKind::Open, |_| true), Some(PathBuf::from("/work/base")));
        folder.settings("", "/home/sam/Prints");
        assert_eq!(folder.folder_for(DialogKind::Export, |_| true), Some(PathBuf::from("/home/sam/Prints/lids")), "same setting");
        folder.settings("", "/mnt/printer");
        assert_eq!(folder.folder_for(DialogKind::Export, |_| true), Some(PathBuf::from("/mnt/printer")));
    }

    /// #5522: a folder setting that names no folder (deleted, a drive not plugged in) is ignored.
    #[test]
    fn a_missing_folder_falls_back_to_the_folder_last_used() {
        let folder = DialogFolder::default();
        folder.settings("/gone/Designs", "/gone/Prints");
        folder.picked(DialogKind::Open, Path::new("/work/lid.solidcraft"));
        let exists = |f: &Path| !f.starts_with("/gone");
        assert_eq!(folder.folder_for(DialogKind::Design, exists), Some(PathBuf::from("/work")));
        assert_eq!(folder.folder_for(DialogKind::Export, exists), Some(PathBuf::from("/work")));
        // A folder chosen in an export dialog and deleted since gives way to the Exports folder.
        folder.settings("", "/home/sam/Prints");
        folder.picked(DialogKind::Export, Path::new("/gone/output/lid.stl"));
        assert_eq!(folder.folder_for(DialogKind::Export, exists), Some(PathBuf::from("/home/sam/Prints")));
    }

    /// #23906: Insert Design, STEP and Mesh open in the folder set for them, whatever was used last;
    /// one that is gone, or none, leaves the dialog where it opened before.
    #[test]
    fn a_folder_asked_for_comes_before_the_folder_last_used() {
        let folder = DialogFolder::default();
        assert_eq!(folder.folder_asked("", |_| true), None, "the system decides");
        folder.design(Some("/work/lid/lid.solidcraft"));
        let exists = |f: &Path| !f.starts_with("/gone");
        for (asked, opens_in) in [("", "/work/lid"), ("  ", "/work/lid"), ("/gone/parts", "/work/lid"), ("/home/sam/Parts", "/home/sam/Parts")] {
            assert_eq!(folder.folder_asked(asked, exists), Some(PathBuf::from(opens_in)), "{asked:?}");
        }
        assert_eq!(folder.folder(), Some(PathBuf::from("/work/lid")), "other dialogs open where they did");
    }

    /// #36253: choosing where to save a design is not yet a save. The folder may refuse the file,
    /// so the next dialog still opens in the folder used before.
    #[test]
    fn a_folder_chosen_for_a_design_is_not_remembered_before_the_save_is_written() {
        let folder = DialogFolder::default();
        folder.picked(DialogKind::Design, Path::new("/home/lid.sc"));
        assert_eq!(folder.folder_for(DialogKind::Design, |_| true), None, "nothing was remembered before");
        folder.picked(DialogKind::Open, Path::new("/work/bracket.step"));
        folder.picked(DialogKind::Design, Path::new("/home/lid.sc"));
        for kind in [DialogKind::Open, DialogKind::Design, DialogKind::Export] {
            assert_eq!(folder.folder_for(kind, |_| true), Some(PathBuf::from("/work")), "{kind:?}");
        }
    }

    /// #36253: a folder that took a design is remembered; one that refused it leaves the folder
    /// used before, or the one the message named when there was none.
    #[test]
    fn only_a_folder_that_took_the_design_is_remembered() {
        let folder = DialogFolder::default();
        let refused = || SaveAsEnd::Refused { try_folder: "/home/sam".into() };
        folder.save_as_ended(refused());
        assert_eq!(folder.folder(), Some(PathBuf::from("/home/sam")));
        folder.save_as_ended(SaveAsEnd::Written("/work/lid.sc".into()));
        assert_eq!(folder.folder(), Some(PathBuf::from("/work")));
        folder.save_as_ended(refused());
        assert_eq!(folder.folder(), Some(PathBuf::from("/work")));
    }
}

#[cfg(test)]
mod viewport_tests {
    #[cfg(target_os = "macos")]
    #[test]
    fn macos_uses_the_system_double_click_interval_when_available() {
        let ctx = eframe::egui::Context::default();
        for seconds in [0.15, 0.5] {
            super::macos_double_click_interval(&ctx, seconds);
            assert_eq!(ctx.options(|o| o.input_options.max_double_click_delay), seconds);
        }
        super::macos_double_click_interval(&ctx, 0.0);
        assert_eq!(ctx.options(|o| o.input_options.max_double_click_delay), 0.5);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_preserves_the_bundle_icon_instead_of_setting_a_runtime_bitmap() {
        let viewport = super::app_viewport(super::CUSTOM_TITLEBAR).expect("viewport");
        assert_eq!(viewport.icon.as_deref(), Some(&eframe::egui::IconData::default()));
        assert_eq!(viewport.app_id.as_deref(), Some(super::APP_ID));
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn desktop_viewport_supplies_the_original_mark_to_the_window() {
        let viewport = super::app_viewport(super::CUSTOM_TITLEBAR).expect("viewport");
        let icon = viewport.icon.expect("running window must have an icon");
        assert_eq!((icon.width, icon.height), (64, 64));
        assert_eq!(icon.rgba, super::app_icon::rgba(64).expect("original mark"));
        assert_eq!(viewport.app_id.as_deref(), Some(super::APP_ID));
    }

    /// Full screen keeps the application bar at the top of the window, with no strip reserved
    /// above it, and Undo and Redo in the bar keep working (#3643).
    #[test]
    fn fullscreen_bar_starts_at_the_top_and_undo_redo_keep_working() {
        use egui::{Event, PointerButton, Pos2, RawInput, Rect, ViewportId, vec2};
        use serde_json::json;
        use solidcraft_ui_egui::scenario::handle_at;

        for (zoom, retina) in [(1.0, 1.0), (1.0, 2.0), (1.5, 2.0), (2.0, 2.0)] {
            let ctx = egui::Context::default();
            solidcraft_ui_egui::fonts::setup_bundled_fonts(&ctx);
            ctx.set_zoom_factor(zoom);
            let mut app = super::SolveApp::new(solidcraft_engine_app::session(), Default::default());
            app.integrated_titlebar = true;
            app.preferences.language = "en".into();
            for (command, params) in [
                ("sketch.create", json!({"plane":"XY"})),
                ("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[40,30]})),
                ("sketch.finish", json!({})),
                ("solid.extrude", json!({"distance":15})),
            ] {
                app.run(command, params).unwrap();
            }
            let mut time = 0.0;
            let mut frame = |app: &mut super::SolveApp, fullscreen, events| {
                time += 0.05;
                let mut raw = RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1600.0, 1000.0))),
                    time: Some(time),
                    events,
                    ..Default::default()
                };
                let viewport = raw.viewports.get_mut(&ViewportId::ROOT).unwrap();
                viewport.fullscreen = Some(fullscreen);
                viewport.native_pixels_per_point = Some(retina);
                ctx.run_ui(raw, |ui| super::content_ui(app, ui)).textures_delta.clear();
            };
            // Enter, leave, and enter again: nothing stale when returning to a normal window.
            for fullscreen in [false, true, false, true] {
                frame(&mut app, fullscreen, vec![]);
                frame(&mut app, fullscreen, vec![]);
                for name in ["appbar:file", "appbar:undo", "appbar:redo", "appbar:help"] {
                    let at = handle_at(name).unwrap();
                    assert!((at.y - 17.0).abs() < 0.1, "{name}: {at:?}, fullscreen={fullscreen}, zoom={zoom}");
                }
                for (handle, bodies) in [("appbar:undo", 0), ("appbar:redo", 1)] {
                    let at = handle_at(handle).unwrap();
                    frame(&mut app, fullscreen, vec![Event::PointerMoved(at)]);
                    for pressed in [true, false] {
                        frame(
                            &mut app,
                            fullscreen,
                            vec![Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Default::default() }],
                        );
                    }
                    assert_eq!(app.session.model.state().bodies.len(), bodies, "{handle}, fullscreen={fullscreen}, zoom={zoom}");
                }
            }
        }
    }

    #[test]
    fn hidden_fullscreen_title_bar_lets_clicks_through_only_while_unseen() {
        assert!(super::hidden_title_bar_ignores_clicks(0.0));
        assert!(super::hidden_title_bar_ignores_clicks(f64::NAN));
        assert!(!super::hidden_title_bar_ignores_clicks(0.01));
        assert!(!super::hidden_title_bar_ignores_clicks(1.0));
    }
}

#[cfg(test)]
mod msaa_tests {
    /// The window's setup is eframe's own: wgpu's adapter choice, instance flags and present
    /// mode, and wgpu's backends except on Windows, where Automatic is D3D12 alone. The user's
    /// choice of API names the backends. The device request is egui-wgpu's with
    /// `window_device_request`'s targeted changes (limits clamping, adapter sample counts, and
    /// 32-bit float depth with stencil where offered; tested in viewport-gpu).
    #[test]
    fn the_window_uses_eframes_own_wgpu_setup() {
        let stock = eframe::egui_wgpu::WgpuConfiguration::default();
        let eframe::egui_wgpu::WgpuSetup::CreateNew(stock_setup) = &stock.wgpu_setup else { panic!("eframe creates its device") };
        let ours = super::wgpu_options(false, None);
        let eframe::egui_wgpu::WgpuSetup::CreateNew(setup) = &ours.wgpu_setup else { panic!("eframe creates its device") };
        if std::env::var_os("WGPU_ADAPTER_NAME").is_none() {
            assert!(setup.native_adapter_selector.is_none(), "wgpu picks the adapter");
        }
        if std::env::var_os(crate::startup::WGPU_BACKEND_ENV).is_none() && cfg!(target_os = "windows") {
            assert_eq!(setup.instance_descriptor.backends, eframe::wgpu::Backends::DX12, "Automatic on Windows: no Vulkan or OpenGL driver");
        } else {
            assert_eq!(setup.instance_descriptor.backends, stock_setup.instance_descriptor.backends);
        }
        assert_eq!(setup.instance_descriptor.flags, stock_setup.instance_descriptor.flags);
        assert_eq!(setup.power_preference, stock_setup.power_preference);
        assert_eq!(ours.surface.present_mode, stock.surface.present_mode);
        assert_eq!(ours.surface.desired_maximum_frame_latency, stock.surface.desired_maximum_frame_latency);
        if std::env::var_os(crate::startup::WGPU_BACKEND_ENV).is_none() {
            let eframe::egui_wgpu::WgpuSetup::CreateNew(chosen) = super::wgpu_options(false, Some("vulkan")).wgpu_setup else { panic!() };
            assert_eq!(chosen.instance_descriptor.backends, eframe::wgpu::Backends::VULKAN, "Preferences › Graphics › Graphics API");
        }
    }

    /// Both initial window creation and recovery must override egui-wgpu's environment-only
    /// compiler selection with the same bundle policy used by headless instances.
    #[test]
    fn window_and_recovery_use_the_shared_dx12_compiler() {
        let expected = format!("{:?}", solidcraft_viewport_gpu::dx12_compiler());
        let headless = solidcraft_viewport_gpu::instance_descriptor_from_env();
        assert_eq!(format!("{:?}", headless.backend_options.dx12.shader_compiler), expected);
        for options in [super::wgpu_options(false, None), super::wgpu_options(true, None), super::software_wgpu_options()] {
            let eframe::egui_wgpu::WgpuSetup::CreateNew(setup) = options.wgpu_setup else { panic!("the window creates its instance") };
            assert_eq!(format!("{:?}", setup.instance_descriptor.backend_options.dx12.shader_compiler), expected);
        }
    }

    /// The software renderer picks wgpu's fallback adapter, on D3D12 alone on Windows (WARP).
    #[test]
    fn the_software_renderer_picks_the_fallback_adapter() {
        let eframe::egui_wgpu::WgpuSetup::CreateNew(cpu) = super::wgpu_options(true, None).wgpu_setup else { panic!() };
        assert!(cpu.native_adapter_selector.is_some());
        if cfg!(target_os = "windows") && std::env::var_os(crate::startup::WGPU_BACKEND_ENV).is_none() {
            assert_eq!(cpu.instance_descriptor.backends, eframe::wgpu::Backends::DX12);
        }
    }

    /// Safe mode uses default UI settings but edits the real graphics.json for the next start.
    #[test]
    fn safe_mode_preserves_graphics_choices_when_changing_antialiasing() {
        use serde_json::{Value, json};
        use solidcraft_ui_egui::scenario::Harness;

        solidcraft_engine_app::install();
        for choice in ["wayland", "x11"] {
            let mut h = Harness::new();
            let path = h.dir.join("graphics.json");
            let saved = json!({"window_system": choice, "adapter": "Selected GPU", "backend": "vulkan", "msaa": 8});
            std::fs::write(&path, saved.to_string()).unwrap();
            h.app.services.graphics_path = Some(path.to_string_lossy().into_owned());
            let defaults = h.app.preferences.clone();
            let stored_ui = json!({"preferences": {"window_system": "auto", "graphics_adapter": "Stale GPU", "msaa": 2,
                "display_quality": "fine"}})
            .to_string();
            super::restore_preferences(&mut h.app, Some(&stored_ui), Some(&saved), true);

            assert_eq!(h.app.preferences.window_system, choice);
            assert_eq!(h.app.preferences.graphics_adapter, "Selected GPU");
            assert_eq!(h.app.preferences.msaa, defaults.msaa, "safe mode ignores saved anti-aliasing");
            assert_eq!(h.app.preferences.display_quality, defaults.display_quality, "safe mode ignores saved UI settings");
            assert_eq!(serde_json::from_str::<Value>(&std::fs::read_to_string(&path).unwrap()).unwrap(), saved, "startup does not write settings");

            assert_eq!(h.call("ui.prefs", json!({"open": "Graphics"}))["ok"], true);
            assert_eq!(h.call("ui.prefs", json!({"msaa": 1}))["ok"], true);
            assert_eq!(h.call("ui.prefs", json!({"button": "ok"}))["ok"], true);
            let after: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            assert_eq!(after, json!({"window_system": choice, "adapter": "Selected GPU", "backend": "vulkan", "msaa": 1}));

            let mut normal = Harness::new();
            super::restore_preferences(&mut normal.app, Some(&stored_ui), Some(&after), false);
            assert_eq!(normal.app.preferences.window_system, choice);
            assert_eq!(normal.app.preferences.graphics_adapter, "Selected GPU");
            assert_eq!(normal.app.preferences.display_quality, "fine", "normal startup still restores UI settings");
        }
    }

    /// A new device after a lost one takes the choice made during the session, not the one the
    /// app started with.
    #[test]
    fn a_recovered_device_takes_the_antialiasing_saved_now() {
        use serde_json::json;
        use solidcraft_ui_egui::scenario::Harness;

        solidcraft_engine_app::install();
        let mut h = Harness::new();
        let path = h.dir.join("graphics.json");
        std::fs::write(&path, json!({"msaa": 4}).to_string()).unwrap();
        let file = path.to_string_lossy().into_owned();
        h.app.services.graphics_path = Some(file.clone());
        super::restore_graphics_preferences(&mut h.app, Some(&json!({"msaa": 4})));
        assert_eq!(super::recovery_msaa(Some(&file), false), Some(4));

        assert_eq!(h.call("ui.prefs", json!({"msaa": 1}))["ok"], true);
        assert_eq!(super::recovery_msaa(Some(&file), false), Some(1));
        assert_eq!(super::recovery_msaa(Some(&file), true), None, "safe mode ignores the saved choice, as at the start");
        assert_eq!(super::recovery_msaa(None, false), None);
    }

    #[test]
    fn missing_or_invalid_startup_window_system_uses_automatic() {
        use serde_json::json;

        for saved in [None, Some(json!(null)), Some(json!({})), Some(json!({"window_system": 7})), Some(json!({"window_system": "unknown"}))] {
            let mut app = super::SolveApp::new(solidcraft_engine_app::session(), super::Services::default());
            app.preferences.window_system = "wayland".into();
            super::restore_graphics_preferences(&mut app, saved.as_ref());
            assert_eq!(app.preferences.window_system, "auto", "{saved:?}");
        }
    }

    /// A manual graphics.json choice wins over stale app.ron preferences and survives an
    /// unrelated graphics edit (#10116), including on a fresh launch with no saved UI state.
    #[test]
    fn startup_window_system_survives_changing_antialiasing() {
        use serde_json::{Value, json};
        use solidcraft_ui_egui::scenario::Harness;

        solidcraft_engine_app::install();
        for choice in ["wayland", "x11", "auto", " wayland ", " x11 "] {
            for stale in [None, Some("auto"), Some("wayland"), Some("x11")] {
                let mut h = Harness::new();
                if let Some(stale) = stale {
                    h.app.load_prefs(&json!({"preferences": {"window_system": stale}}).to_string());
                }
                let path = h.dir.join("graphics.json");
                std::fs::write(&path, json!({"window_system": choice, "backend": "vulkan", "adapter": "Selected GPU", "msaa": 4}).to_string())
                    .unwrap();
                h.app.services.graphics_path = Some(path.to_string_lossy().into_owned());
                let saved: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
                super::restore_graphics_preferences(&mut h.app, Some(&saved));

                let result = h.call("ui.prefs", json!({"msaa": 2}));
                assert_eq!(result["ok"], true, "{result}");
                let after: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
                assert_eq!(after["window_system"], choice.trim(), "saved choice {choice:?}, stale UI choice {stale:?}");
                assert_eq!(result["result"]["window_system"], choice.trim());
                assert_eq!(after["msaa"], 2);
                assert_eq!(after["backend"], "vulkan");
                assert_eq!(after["adapter"], "Selected GPU");
            }
        }
    }

    #[test]
    fn first_launch_adopts_the_previous_release_settings() {
        let d = std::env::temp_dir().join(format!("solidcraft-adopt-settings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let (current, old) = (d.join("solidcraft"), d.join("ai.storyteller.solidcraft"));
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("graphics.json"), r#"{"msaa":8}"#).unwrap();
        super::adopt_settings(&current, std::slice::from_ref(&old)).unwrap();
        assert_eq!(std::fs::read_to_string(current.join("graphics.json")).unwrap(), r#"{"msaa":8}"#);
        assert!(old.join("graphics.json").is_file());
        // Later launches leave the current settings alone.
        std::fs::write(current.join("graphics.json"), r#"{"msaa":2}"#).unwrap();
        super::adopt_settings(&current, &[old]).unwrap();
        assert_eq!(std::fs::read_to_string(current.join("graphics.json")).unwrap(), r#"{"msaa":2}"#);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn scene_sample_choices_include_the_scene_depth_format() {
        use eframe::wgpu::TextureFormat;
        for (bits, expected) in [(24, TextureFormat::Depth24PlusStencil8), (32, TextureFormat::Depth32FloatStencil8)] {
            // A synthetic colour target supports 8x, but the scene depth supports only 1x/4x.
            let supported = super::scene_sample_choices(bits, 8, |depth| match depth {
                Some(format) if format == expected => vec![1, 4],
                None => vec![1, 4, 8],
                other => panic!("unexpected scene depth: {other:?}"),
            });
            assert_eq!(supported, [1, 4]);
            assert_eq!(super::scene_samples(eframe::wgpu::Backend::Dx12, 8, &supported), 4);
        }
    }

    #[test]
    fn scene_msaa_keeps_four_samples_by_default_and_explicit_choices() {
        use eframe::wgpu::Backend;
        let default = super::scene_msaa_request(None);
        assert_eq!(default, 4);
        for backend in [Backend::Dx12, Backend::Vulkan, Backend::Metal] {
            assert_eq!(super::scene_samples(backend, u32::from(default), &[1, 4]), 4);
        }
        for saved in [1, 2, 4, 8] {
            assert_eq!(super::scene_msaa_request(Some(saved)), saved);
        }
    }

    /// The software renderer draws 1x by default, as it draws every sample on the CPU; a level
    /// chosen in Graphics still applies there, and a GPU keeps the default 4x (#3321).
    #[test]
    fn the_software_renderer_draws_one_sample_unless_a_level_was_chosen() {
        use eframe::wgpu::Backend;
        let default = u32::from(super::scene_msaa_request(None));
        for backend in [Backend::Dx12, Backend::Vulkan] {
            assert_eq!(super::software_samples(super::scene_samples(backend, default, &[1, 4]), true, false), 1);
            assert_eq!(super::software_samples(super::scene_samples(backend, default, &[1, 4]), false, false), 4, "a GPU");
        }
        assert_eq!(super::software_samples(4, true, true), 4, "chosen in Graphics");
        assert_eq!(super::software_samples(8, false, true), 8);
        assert_eq!(super::software_samples(1, true, true), 1);
    }

    #[test]
    fn the_scene_follows_the_backend_policy_too() {
        use eframe::wgpu::Backend;
        assert_eq!(super::scene_samples(Backend::Gl, 4, &[1, 4]), 1);
        assert_eq!(super::scene_samples(Backend::Gl, 4, &[]), 1);
        assert_eq!(super::scene_samples(Backend::Vulkan, 4, &[1, 4]), 4);
        assert_eq!(super::scene_samples(Backend::Dx12, 8, &[1, 2, 4]), 4);
    }

    #[test]
    fn opengl_compiles_viewport_pipelines_on_the_window_thread() {
        use eframe::wgpu::Backend;
        assert!(!super::compile_pipelines_off_thread(Backend::Gl));
        for backend in [Backend::Dx12, Backend::Vulkan, Backend::Metal] {
            assert!(super::compile_pipelines_off_thread(backend), "{backend:?}");
        }
    }
}
