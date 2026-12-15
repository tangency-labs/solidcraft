//! Native Android tablet host. The CAD engine, touch presenters, themes and
//! navigation are the same modules used by the native iPad application.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

// Host tests exercise portable boundaries without an Android Activity.
#[cfg(any(target_os = "android", test))]
#[cfg_attr(all(test, not(target_os = "android")), allow(dead_code))]
mod files;
#[cfg(any(target_os = "android", test))]
#[cfg_attr(all(test, not(target_os = "android")), allow(dead_code))]
mod platform;
#[cfg(any(target_os = "android", test))]
#[path = "../../solidcraft/src/winit_pointers.rs"]
mod winit_pointers;

#[cfg(target_os = "android")]
mod host {
    use super::{files, window_insets, winit_pointers};
    use solidcraft_engine::Session;
    use solidcraft_ui_egui::SolveApp;
    use std::path::{Path, PathBuf};
    use winit::platform::android::activity::AndroidApp;

    struct TabletApp {
        app: Box<SolveApp>,
        android: AndroidApp,
        ctx: egui::Context,
        pointers: winit_pointers::WinitPointers,
        files: files::Files,
        checkpoint: Option<solidcraft_ui_egui::recovery_ui::Checkpoint>,
    }

    impl TabletApp {
        fn new(cc: &eframe::CreationContext<'_>, android: AndroidApp, documents: PathBuf, recovery: &Path) -> Result<Self, String> {
            solidcraft_ui_egui::fonts::setup_fonts(&cc.egui_ctx);
            let files = files::Files::new(android.clone(), documents, cc.egui_ctx.clone())?;
            let mut session = Session::default();
            files.configure_session(&mut session);
            let mut app = Box::new(SolveApp::new(session, files.services()));
            let prefs = cc.storage.and_then(|storage| solidcraft_ui_egui::prefs::stored(|key| storage.get_string(key)));
            if let Some(prefs) = prefs.as_ref() {
                app.load_prefs(prefs);
            } else {
                app.preferences.tablet_layout = true;
                app.preferences.pencil_mode = true;
                app.preferences.touchscreen_navigation = true;
            }
            app.set_ui_host(solidcraft_ui_egui::UiHost::Touch);
            solidcraft_ui_egui::prefs::apply_new_design(&mut app);
            if prefs.is_none() {
                app.ui.show_browser = false;
                app.ui.show_timeline = false;
            }
            solidcraft_ui_egui::recovery_ui::start(&mut app, recovery, std::time::Duration::MAX);
            solidcraft_ui_egui::prefs::set_autosave(&mut app);
            if let Some(autosave) = &mut app.autosave {
                autosave.keep_current = true;
            }
            if let Some(rs) = cc.wgpu_render_state.as_ref() {
                solidcraft_ui_egui::gpu::watch_window(rs, 1);
                let backend = rs.adapter.get_info().backend;
                let depth = eframe::egui_wgpu::depth_format_from_bits(24, 0);
                let supported = solidcraft_ui_egui::gpu::supported_msaa_samples(&rs.adapter, &rs.device, rs.target_format, depth);
                let requested = solidcraft_ui_egui::gpu::scene_samples(backend, app.preferences.msaa, &supported);
                app.set_wgpu_split(rs, 24, 0, requested);
                app.msaa_supported = solidcraft_ui_egui::gpu::scene_sample_choices(backend, supported);
            }
            Ok(Self { app, android, ctx: cc.egui_ctx.clone(), pointers: winit_pointers::WinitPointers::default(), files, checkpoint: None })
        }

        fn checkpoint(&mut self) {
            if let Some(checkpoint) = &mut self.checkpoint {
                if !checkpoint.refresh(&mut self.app, &self.ctx, || {}) {
                    self.checkpoint = None;
                }
            } else {
                self.checkpoint = solidcraft_ui_egui::recovery_ui::checkpoint(&mut self.app, &self.ctx, || {});
            }
        }
    }

    impl eframe::App for TabletApp {
        fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
            if let Some(checkpoint) = &mut self.checkpoint
                && checkpoint.poll(&mut self.app)
            {
                self.checkpoint = None;
            }
            self.files.guard_session(&mut self.app.session);
            self.app.logic(ctx);
            self.files.guard_session(&mut self.app.session);
        }

        fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
            let content = ui.ctx().content_rect();
            ui.scope_builder(egui::UiBuilder::new().max_rect(content), |ui| {
                ui.set_clip_rect(content);
                self.app.ui(ui);
            });
            self.app.retain_view_pictures(frame.wgpu_render_state());
            self.files.show();
            let ime = ui.ctx().output_mut(|output| output.ime.take());
            self.files.keyboard(ime);
            if let Some(error) = self.files.take_error() {
                self.app.set_status(error, true);
            }
        }

        fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
            self.files.input(raw);
            // Android's system Back follows the shared Escape/tool-cancel path.
            // Hardware Backspace remains an editing key.
            for event in &mut raw.events {
                if let egui::Event::Key { key, .. } = event
                    && *key == egui::Key::BrowserBack
                {
                    *key = egui::Key::Escape;
                }
            }
            let screen = raw.screen_rect.unwrap_or_else(|| ctx.viewport_rect());
            let content = self.android.content_rect();
            let system = self.files.system_insets().unwrap_or_else(|error| {
                log::warn!("Cannot read Android window insets: {error}");
                None
            });
            raw.safe_area_insets = window_insets(screen, [content.left, content.top, content.right, content.bottom], system, ctx.pixels_per_point());
            self.app.raw_input_hook_with_input(ctx, raw, self.pointers.take());
        }

        fn repaint_on_window_event(&mut self, event: &winit::event::WindowEvent) -> Option<bool> {
            self.pointers.note(event, self.ctx.pixels_per_point());
            if matches!(event, winit::event::WindowEvent::Focused(false)) {
                self.files.keyboard(None);
                self.checkpoint();
            }
            None
        }

        fn save(&mut self, storage: &mut dyn eframe::Storage) {
            // eframe calls save when Android suspends the surface. The shared
            // checkpoint worker also preserves unsaved designs if Android kills us.
            self.checkpoint();
            let previous = solidcraft_ui_egui::prefs::stored(|key| storage.get_string(key));
            match self.app.prefs_with_stored_panel_layout(previous.as_deref()) {
                Ok(prefs) => storage.set_string(solidcraft_ui_egui::prefs::STORAGE_KEY, prefs),
                Err(error) => log::error!("Android preferences: {error}"),
            }
        }

        fn on_exit(&mut self) {
            self.checkpoint();
            // Preserve the record of open designs for the next Android launch.
            self.checkpoint.take();
        }
    }

    fn initialize_process(root: &Path) -> Result<(), String> {
        // Android can destroy and recreate NativeActivity in the same process.
        // Registries and plugin policy are process state, not Activity state.
        static INITIALIZED: std::sync::OnceLock<Result<(), String>> = std::sync::OnceLock::new();
        INITIALIZED
            .get_or_init(|| {
                // Install command families moved out of the core engine before
                // constructing a Session or performing the first command lookup.
                solidcraft_engine_app::install();
                solidcraft_engine::io::set_source_commit(env!("SOLIDCRAFT_COMMIT"));
                solidcraft_ui_egui::help::set_build(env!("SOLIDCRAFT_SHORT_COMMIT"), env!("SOLIDCRAFT_BUILD_DATE"));
                solidcraft_engine::kernel::start();
                solidcraft_engine::kernel::rigor::follow_designs();
                solidcraft_ui_egui::i18n::install();
                solidcraft_look::install_tables();
                solidcraft_ui_egui::workspace::install_tabs();
                solidcraft_ui_egui::navigation_slots::install();
                solidcraft_ui_egui::gpu::install_cpu_picture_renderer();
                solidcraft_engine::plugin::configure_process_plugins(Some(root.join("plugins")), true).map_err(|error| error.to_string())
            })
            .clone()
    }

    pub fn run(android: AndroidApp) -> eframe::Result {
        let root = android
            .internal_data_path()
            .ok_or_else(|| eframe::Error::AppCreation("Android private storage is unavailable".into()))?
            .join("SolidCraft");
        let documents = root.join("Documents");
        std::fs::create_dir_all(&documents).map_err(|error| eframe::Error::AppCreation(Box::new(error)))?;
        initialize_process(&root).map_err(|error| eframe::Error::AppCreation(error.into()))?;
        let mut wgpu_options = eframe::egui_wgpu::WgpuConfiguration::default();
        if let eframe::egui_wgpu::WgpuSetup::CreateNew(setup) = &mut wgpu_options.wgpu_setup {
            // ANativeWindow permits only one surface owner. Enabling Vulkan and
            // GL together creates both surfaces before adapter selection and
            // makes EGL fail when Vulkan has already connected to the window.
            // GLES 3 matches the preview's declared minimum GPU capability.
            setup.instance_descriptor.backends = wgpu::Backends::GL;
            let base = setup.device_descriptor.clone();
            setup.device_descriptor = std::sync::Arc::new(move |adapter| solidcraft_viewport_gpu::window_device_request(adapter, base(adapter)));
        }
        let options = eframe::NativeOptions {
            android_app: Some(android.clone()),
            viewport: egui::ViewportBuilder::default().with_app_id("com.solidcraft.app").with_title("SolidCraft"),
            renderer: eframe::Renderer::Wgpu,
            // Return to NativeActivity on destruction. Exiting the whole process
            // would interrupt the recovery worker and other Android components.
            run_and_return: true,
            persistence_path: Some(root.join("app.ron")),
            persist_window: false,
            wgpu_options,
            ..Default::default()
        };
        let recovery = root.join("recovery");
        eframe::run_native(
            "SolidCraft",
            options,
            Box::new(move |cc| {
                TabletApp::new(cc, android, documents, &recovery).map(|app| Box::new(app) as Box<dyn eframe::App>).map_err(Into::into)
            }),
        )
    }
}

/// NativeActivity's documented Rust entry point; no pointers cross this boundary.
#[cfg(target_os = "android")]
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
fn android_main(app: winit::platform::android::activity::AndroidApp) {
    android_logger::init_once(android_logger::Config::default().with_tag("SolidCraft").with_max_level(log::LevelFilter::Info));
    if let Err(error) = host::run(app) {
        log::error!("Cannot start SolidCraft: {error}");
    }
}

/// NativeActivity reports physical window coordinates; egui consumes logical points.
#[cfg(any(target_os = "android", test))]
fn safe_insets(screen: egui::Rect, content: [i32; 4], scale: f32) -> Option<egui::SafeAreaInsets> {
    if !screen.is_finite() || !screen.is_positive() || !scale.is_finite() || scale <= 0.0 {
        return None;
    }
    let [left, top, right, bottom] = content;
    if right <= left || bottom <= top {
        return None;
    }
    let content =
        egui::Rect::from_min_max(egui::pos2(left as f32 / scale, top as f32 / scale), egui::pos2(right as f32 / scale, bottom as f32 / scale));
    let content = content.intersect(screen);
    if !content.is_positive() {
        return None;
    }
    Some(egui::SafeAreaInsets(egui::epaint::MarginF32 {
        left: content.left() - screen.left(),
        top: content.top() - screen.top(),
        right: screen.right() - content.right(),
        bottom: screen.bottom() - content.bottom(),
    }))
}

/// Edge-to-edge Android windows report system/IME occlusion separately from
/// NativeActivity's content rectangle. Both describe the same excluded area.
#[cfg(any(target_os = "android", test))]
fn window_insets(screen: egui::Rect, content: [i32; 4], system: Option<[i32; 4]>, scale: f32) -> Option<egui::SafeAreaInsets> {
    if !screen.is_finite() || !screen.is_positive() || !scale.is_finite() || scale <= 0.0 {
        return None;
    }
    let base = safe_insets(screen, content, scale);
    let Some([left, top, right, bottom]) = system else { return base };
    if [left, top, right, bottom].iter().any(|side| *side < 0) {
        return base;
    }
    let base = base.unwrap_or_default().0;
    let combined = egui::epaint::MarginF32 {
        left: base.left.max(left as f32 / scale),
        top: base.top.max(top as f32 / scale),
        right: base.right.max(right as f32 / scale),
        bottom: base.bottom.max(bottom as f32 / scale),
    };
    // Rotation can briefly pair the old insets with the new window dimensions.
    if combined.left + combined.right >= screen.width() || combined.top + combined.bottom >= screen.height() {
        return Some(egui::SafeAreaInsets(base));
    }
    Some(egui::SafeAreaInsets(combined))
}

#[cfg(test)]
mod tests {
    use super::{safe_insets, window_insets};

    #[test]
    fn edge_to_edge_bars_and_ime_are_reserved_once() {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0));
        let bars = window_insets(screen, [0, 0, 2560, 1600], Some([0, 48, 0, 64]), 2.0);
        assert_eq!(bars.map(|i| (i.0.top, i.0.bottom)), Some((24.0, 32.0)));
        let keyboard = window_insets(screen, [0, 48, 2560, 1000], Some([0, 48, 0, 600]), 2.0);
        assert_eq!(keyboard.map(|i| i.0.bottom), Some(300.0), "overlapping content and IME padding must not be added");
        let stale = window_insets(screen, [0, 48, 2560, 1552], Some([0, 0, 0, 2000]), 2.0);
        assert_eq!(stale.map(|i| i.0.bottom), Some(24.0));
    }

    #[test]
    fn system_bars_and_keyboard_follow_the_window_and_density() {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0));
        let bars = safe_insets(screen, [0, 48, 2560, 1552], 2.0);
        assert_eq!(bars.map(|i| (i.0.top, i.0.bottom)), Some((24.0, 24.0)));
        let keyboard = safe_insets(screen, [0, 48, 2560, 1000], 2.0);
        assert_eq!(keyboard.map(|i| i.0.bottom), Some(300.0));
        let rotated = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 1280.0));
        assert_eq!(safe_insets(rotated, [0, 48, 1600, 2512], 2.0).map(|i| i.0.bottom), Some(24.0));
        assert_eq!(safe_insets(screen, [0, 0, 2560, 1600], 2.0).map(|i| i.0.bottom), Some(0.0));
    }

    #[test]
    fn invalid_or_outdated_content_rect_does_not_hide_the_workspace() {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0));
        for content in [[0, 0, 0, 0], [100, 100, 20, 20], [3000, 3000, 4000, 4000]] {
            assert!(safe_insets(screen, content, 2.0).is_none());
        }
        for scale in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            assert!(safe_insets(screen, [0, 0, 2560, 1600], scale).is_none());
        }
    }
}
