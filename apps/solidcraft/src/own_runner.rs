//! The window on our own runner (`solidcraft_window_gpu::runner`), in every graphics mode, safe
//! graphics and the software renderer included.
//!
//! The app is an `eframe::App`, as in the browser: this adapter runs it on our runner's hooks, so
//! pop-out windows present without waiting for vsync and the blur draws through our own painter,
//! with egui-wgpu as it ships. What eframe does around the app, it does too: the settings file
//! (`app.ron`, written beside the window, `settings_writer`), egui's memory in it, saving every
//! `auto_save_interval` and at exit, the main window's size and place (`persist_window`), and the
//! control channel's logic passes (#743). eframe's `Frame::storage_mut` is `None` here; the app is
//! handed the settings file after each pass instead (`App::write_settings`).

use std::collections::HashMap;
use std::path::PathBuf;

use eframe::App as _;
use solidcraft_window_gpu::runner::{self, Created, Frame, RunOptions};

use crate::settings_writer::{self, Writer};

/// What the window opens with.
pub struct Options {
    pub viewport: egui::ViewportBuilder,
    pub wgpu: eframe::egui_wgpu::WgpuConfiguration,
    /// The settings file (`app.ron`).
    pub settings: Option<PathBuf>,
    /// The main window's size and place are kept in it.
    pub persist_window: bool,
    /// Starts winit on X11 (Linux).
    pub x11: bool,
}

/// The settings file, in eframe's format: a RON map of strings.
struct Settings {
    writer: Option<Writer>,
    kv: HashMap<String, String>,
}

impl Settings {
    fn open(path: Option<PathBuf>) -> Self {
        let kv = path
            .as_deref()
            .and_then(|p| crate::settings_file::read(p).ok())
            .and_then(|text| ron::from_str::<HashMap<String, String>>(&text).ok())
            .unwrap_or_default();
        Self { writer: path.map(Writer::new), kv }
    }

    /// The window is closing: its last save is on disk before the next start reads it (#9044).
    fn finish(&mut self) {
        if let Some(writer) = &mut self.writer {
            writer.finish(settings_writer::CLOSING_WAIT);
        }
    }

    /// egui's memory as the last run saved it; `None` when there is none or it doesn't read.
    fn saved_memory(&self) -> Option<egui::Memory> {
        self.kv.get(EGUI_MEMORY).and_then(|m| ron::from_str::<egui::Memory>(m).ok())
    }

    /// The scale of the monitor the main window was on when its size and place were saved.
    /// [`WindowSettings`](solidcraft_window_gpu::egui_winit::WindowSettings) keeps it to itself.
    fn saved_scale(&self) -> Option<f32> {
        #[derive(serde::Deserialize)]
        struct Window {
            normal_geometry: Geometry,
        }
        #[derive(serde::Deserialize)]
        struct Geometry {
            scale_factor: f32,
        }
        let window = ron::from_str::<Window>(self.kv.get(WINDOW)?).ok()?;
        Some(window.normal_geometry.scale_factor).filter(|scale| scale.is_finite() && *scale > 0.0)
    }
}

impl eframe::Storage for Settings {
    fn get_string(&self, key: &str) -> Option<String> {
        self.kv.get(key).cloned()
    }
    fn set_string(&mut self, key: &str, value: String) {
        self.kv.insert(key.to_owned(), value);
    }
    fn remove_string(&mut self, key: &str) {
        self.kv.remove(key);
    }
    fn flush(&mut self) {
        if let Some(writer) = &mut self.writer {
            writer.save(&self.kv);
        }
    }
}

/// egui's memory in the settings file, under eframe's key.
const EGUI_MEMORY: &str = "egui";

/// The main window's size and place in the settings file, under eframe's key.
const WINDOW: &str = "window";

/// The app on our runner.
struct OnRunner<'a> {
    app: &'a mut crate::App,
    frame: eframe::Frame,
    settings: Settings,
    ctx: egui::Context,
    /// [`Options::persist_window`].
    persist_window: bool,
}

impl OnRunner<'_> {
    fn sync(&mut self, frame: &Frame<'_>) {
        if self.frame.wgpu_render_state.is_none() {
            self.frame.wgpu_render_state = frame.render_state().cloned();
        }
    }
}

impl runner::App for OnRunner<'_> {
    fn logic(&mut self, ctx: &egui::Context, frame: &Frame<'_>) {
        self.sync(frame);
        self.app.logic(ctx, &mut self.frame);
    }
    fn ui(&mut self, ui: &mut egui::Ui, frame: &Frame<'_>) {
        self.sync(frame);
        self.app.ui(ui, &mut self.frame);
        // eframe's `Frame::storage_mut` is the settings file during a pass; here the app is
        // handed ours after it (#8275: a changed setting is written soon, not at the next save).
        self.app.write_settings(ui.ctx(), &mut self.settings, std::time::Instant::now());
    }
    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        self.app.clear_color(visuals)
    }
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        self.app.raw_input_hook(ctx, raw);
    }
    fn repaint_on_window_event(&mut self, event: &winit::event::WindowEvent) -> Option<bool> {
        self.app.window_event_repaints(event)
    }
    fn repaint_on_device_event(&mut self, event: &winit::event::DeviceEvent) -> Option<bool> {
        self.app.device_event_repaints(event)
    }
    fn window_settings(&mut self, settings: solidcraft_window_gpu::egui_winit::WindowSettings) {
        if self.persist_window {
            eframe::set_value(&mut self.settings, WINDOW, &settings);
        }
    }
    fn save(&mut self) {
        if self.app.persist_egui_memory() {
            let memory = self.ctx.memory(|m| ron::to_string(m).ok());
            if let Some(memory) = memory {
                eframe::Storage::set_string(&mut self.settings, EGUI_MEMORY, memory);
            }
        }
        self.app.save(&mut self.settings);
        eframe::Storage::flush(&mut self.settings);
    }
    fn auto_save_interval(&self) -> std::time::Duration {
        self.app.auto_save_interval()
    }
    fn closing(&mut self) {
        #[cfg(windows)]
        self.app.closing();
    }
    fn on_exit(&mut self) {
        // The last save (`save`, just before) is written while the app ends its own work.
        self.app.on_exit();
        self.settings.finish();
    }
    fn device_recreated(&mut self, _ctx: &egui::Context, render_state: Option<&eframe::egui_wgpu::RenderState>) {
        self.frame.wgpu_render_state = render_state.cloned();
        self.app.device_recreated(render_state);
    }
}

/// Run the window on our own runner with the app `creator` makes. The app is kept in `kept`, so it outlives the window and the caller decides how it ends.
pub fn run(
    options: Options,
    creator: impl FnOnce(
        &eframe::CreationContext<'_>,
        Option<std::sync::Arc<winit::window::Window>>,
    ) -> Result<crate::App, Box<dyn std::error::Error + Send + Sync>>,
    wake: &crate::control_server::Wake,
    surface_host: Option<std::sync::Arc<dyn solidcraft_window_gpu::SurfaceHost>>,
    kept: &mut Option<Box<crate::App>>,
) -> eframe::Result {
    solidcraft_engine::note!("SolidCraft: the window runs on its own runner");
    let Options { viewport, wgpu, settings, persist_window, x11 } = options;
    // The window's pass (egui's) has no depth and one sample: the viewport draws its scene
    // offscreen with its own depth and MSAA, then blits it, so the UI pass pays for neither.
    let renderer = eframe::egui_wgpu::RendererOptions { msaa_samples: 1, depth_stencil_format: None, dithering: true, ..Default::default() };
    let transparent = viewport.transparent.unwrap_or(false);
    type BuildEventLoop = Box<dyn FnOnce(&mut winit::event_loop::EventLoopBuilder<runner::UserEvent>)>;
    #[cfg(all(unix, not(target_os = "macos")))]
    let event_loop_builder: Option<BuildEventLoop> = x11.then(|| {
        Box::new(|b: &mut winit::event_loop::EventLoopBuilder<runner::UserEvent>| {
            use winit::platform::x11::EventLoopBuilderExtX11;
            b.with_x11();
        }) as BuildEventLoop
    });
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    let event_loop_builder: Option<BuildEventLoop> = {
        let _ = x11;
        None
    };
    let settings = Settings::open(settings);
    let window_settings =
        if persist_window { eframe::get_value::<solidcraft_window_gpu::egui_winit::WindowSettings>(&settings, WINDOW) } else { None };
    let saved_scale = settings.saved_scale();
    // In the context before the main window opens: the window's saved size is in points at the
    // saved zoom (#33467).
    let memory = settings.saved_memory();
    let run_options = RunOptions { viewport, wgpu, renderer, transparent, event_loop_builder, window_settings, saved_scale, surface_host, memory };
    let failed: std::rc::Rc<std::cell::RefCell<Option<String>>> = std::rc::Rc::default();
    let failed_in_create = failed.clone();
    let wake = wake.clone();
    let ran = runner::run(run_options, move |created: Created| {
        let Created { ctx, render_state, waker, window, reset } = created;
        wake.set(move || waker.run_logic());
        let mut cc = eframe::CreationContext::_new_kittest(ctx.clone());
        cc.storage = Some(&settings);
        cc.wgpu_render_state = render_state.clone();
        // eframe's `CreationContext` has no window here; the app takes ours.
        let made = creator(&cc, window);
        drop(cc);
        let mut frame = eframe::Frame::_new_kittest();
        frame.wgpu_render_state = render_state;
        match made {
            Ok(mut app) => {
                // A lost device is replaced here, not by a restart (`device_recovery`).
                app.recovery.reset = Some(reset);
                Box::new(OnRunner { app: kept.insert(Box::new(app)), frame, settings, ctx, persist_window })
            }
            Err(e) => {
                *failed_in_create.borrow_mut() = Some(e.to_string());
                Box::new(Closing)
            }
        }
    });
    if let Some(e) = failed.borrow_mut().take() {
        return Err(eframe::Error::AppCreation(e.into()));
    }
    ran.map_err(|e| eframe::Error::AppCreation(e.to_string().into()))
}

/// What runs when the app could not be made: it closes the window at once.
struct Closing;

impl runner::App for Closing {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &Frame<'_>) {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
    }
}

#[cfg(test)]
mod tests {
    /// The settings file reads back what it wrote, in eframe's format.
    #[test]
    fn the_settings_file_keeps_what_was_saved() {
        let dir = std::env::temp_dir().join(format!("solidcraft-own-runner-{}", std::process::id()));
        let path = dir.join("app.ron");
        let mut settings = super::Settings::open(Some(path.clone()));
        eframe::Storage::set_string(&mut settings, "key", "value".into());
        eframe::Storage::flush(&mut settings);
        settings.finish();
        let read = super::Settings::open(Some(path));
        assert_eq!(eframe::Storage::get_string(&read, "key").as_deref(), Some("value"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #19251: the scale the window's place was saved at is read beside egui-winit's own settings.
    #[test]
    fn the_scale_of_the_window_s_monitor_is_read_from_the_settings() {
        let mut settings = super::Settings { writer: None, kv: Default::default() };
        assert_eq!(settings.saved_scale(), None, "nothing saved");
        let saved = |scale: &str| {
            format!(
                "(normal_geometry:(outer_position_pixels:Some((x:1920.0,y:27.0)),scale_factor:{scale},inner_size_points:(x:960.0,y:600.0)),fullscreen:false,maximized:false)"
            )
        };
        eframe::Storage::set_string(&mut settings, super::WINDOW, saved("3.0"));
        assert!(
            eframe::get_value::<solidcraft_window_gpu::egui_winit::WindowSettings>(&settings, super::WINDOW).is_some(),
            "egui-winit reads the same entry"
        );
        assert_eq!(settings.saved_scale(), Some(3.0));
        for bad in ["0.0", "-1.0", "inf", "NaN"] {
            eframe::Storage::set_string(&mut settings, super::WINDOW, saved(bad));
            assert_eq!(settings.saved_scale(), None, "scale {bad}");
        }
        eframe::Storage::set_string(&mut settings, super::WINDOW, "(not a window".into());
        assert_eq!(settings.saved_scale(), None, "an entry that doesn't read");
    }

    /// #33467: egui's saved memory, with the interface scale's zoom in it, is read from the
    /// settings file for the runner, which puts it in the context before the main window opens.
    /// None saved or an entry that doesn't read: no memory, the runner starts at zoom 1.
    #[test]
    fn egui_memory_is_read_from_the_settings_for_the_runner() {
        let mut memory = egui::Memory::default();
        memory.options.zoom_factor = 1.1;
        let mut settings = super::Settings { writer: None, kv: Default::default() };
        assert!(settings.saved_memory().is_none(), "nothing saved");
        eframe::Storage::set_string(&mut settings, super::EGUI_MEMORY, "(not memory".into());
        assert!(settings.saved_memory().is_none(), "an entry that doesn't read");
        let saved = ron::to_string(&memory).unwrap_or_default();
        eframe::Storage::set_string(&mut settings, super::EGUI_MEMORY, saved);
        let zoom = settings.saved_memory().map(|m| m.options.zoom_factor);
        assert!(zoom.is_some_and(|z| (z - 1.1).abs() < f32::EPSILON), "the saved zoom, got {zoom:?}");
    }
}
