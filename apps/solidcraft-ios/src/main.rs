//! Native iPad entry point. UIKit's event loop and Metal are supplied by winit/eframe;
//! modelling, touch navigation and the interface use the same Rust app as the desktop.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

#[cfg(target_os = "ios")]
mod agent;
#[cfg(any(target_os = "ios", test))]
mod embedded;
mod files;

#[path = "../../solidcraft/src/winit_pointers.rs"]
mod winit_pointers;

use solidcraft_engine::Session;
use solidcraft_ui_egui::SolveApp;

struct IpadApp {
    // Keep the large shared state off UIKit's 1 MiB main-thread stack, including
    // while the host is moved into eframe's boxed app at launch.
    app: Box<SolveApp>,
    ctx: egui::Context,
    pointers: winit_pointers::WinitPointers,
    files: files::Files,
    checkpoint: Option<solidcraft_ui_egui::recovery_ui::Checkpoint>,
}

impl IpadApp {
    fn new(cc: &eframe::CreationContext<'_>, documents: std::path::PathBuf, recovery: &std::path::Path) -> Self {
        solidcraft_ui_egui::fonts::setup_fonts(&cc.egui_ctx);
        let files = files::Files::new(documents, cc.egui_ctx.clone());
        #[allow(unused_mut)]
        let mut services = files.services();
        #[cfg(target_os = "ios")]
        {
            services.agent_http = Some(std::sync::Arc::new(agent::http));
            services.agent_mcp = Some(std::sync::Arc::new(embedded::transport));
            services.secrets = Some(std::sync::Arc::new(agent::Keychain));
            services.new_window = Some(Box::new(winit::platform::ios::request_new_scene));
            // The floating tablet header sits directly over the model, like the wireframe.
            // UIKit still supplies safe areas for window controls and the home indicator.
            if let Some(window) = cc.winit_window() {
                use winit::platform::ios::WindowExtIOS as _;
                window.set_prefers_status_bar_hidden(true);
            }
        }
        let mut session = Session::default();
        files.configure_session(&mut session);
        let mut app = Box::new(SolveApp::new(session, services));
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
        // Start the tablet workspace with room for the model. The real panels remain
        // available through their corner buttons and retain their saved contents.
        if prefs.is_none() {
            app.ui.show_browser = false;
            app.ui.show_timeline = false;
        }
        // Explicit development launch option, matching the desktop's sample model.
        if std::env::args().any(|arg| arg == "--sample") {
            match app.session.run_script(&solidcraft_engine::sample::script()) {
                Ok(_) => {
                    app.session.doc_mut().name = "Sample Plate".into();
                    app.session.mark_saved();
                    app.session.undo.clear();
                    app.fit_view();
                }
                Err(error) => app.set_status(format!("sample: {error}"), true),
            }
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
        Self { app, ctx: cc.egui_ctx.clone(), pointers: winit_pointers::WinitPointers::default(), files, checkpoint: None }
    }

    #[cfg(target_os = "ios")]
    fn checkpoint_scene(&mut self) {
        let lease = winit::platform::ios::BackgroundTask::begin("SolidCraft document checkpoint");
        if let Some(checkpoint) = &mut self.checkpoint {
            if !checkpoint.refresh(&mut self.app, &self.ctx, move || drop(lease)) {
                self.checkpoint = None;
            }
        } else {
            self.checkpoint = solidcraft_ui_egui::recovery_ui::checkpoint(&mut self.app, &self.ctx, move || drop(lease));
        }
    }
}

impl eframe::App for IpadApp {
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
        // eframe's root Ui covers the whole drawable surface. Keep controls inside UIKit's
        // safe area so window controls and the home indicator never cover CAD actions.
        let content = ui.ctx().content_rect();
        ui.scope_builder(egui::UiBuilder::new().max_rect(content), |ui| {
            ui.set_clip_rect(content);
            self.app.ui(ui);
        });
        self.app.retain_view_pictures(frame.wgpu_render_state());
        self.files.show();
        if let Some(error) = self.files.take_error() {
            self.app.set_status(error, true);
        }
    }

    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        self.app.raw_input_hook_with_input(ctx, raw, self.pointers.take());
    }

    fn repaint_on_window_event(&mut self, event: &winit::event::WindowEvent) -> Option<bool> {
        self.pointers.note(event, self.ctx.pixels_per_point());
        None
    }

    #[cfg(target_os = "ios")]
    fn on_scene_event(&mut self, event: eframe::IosSceneEvent) {
        use eframe::IosSceneEvent;
        if let Some(checkpoint) = &mut self.checkpoint
            && checkpoint.poll(&mut self.app)
        {
            self.checkpoint = None;
        }
        if matches!(event, IosSceneEvent::Background | IosSceneEvent::Disconnected | IosSceneEvent::Discarded) {
            self.checkpoint_scene();
        }
    }

    fn on_exit(&mut self) {
        #[cfg(target_os = "ios")]
        {
            self.checkpoint_scene();
            // The worker retains the latest snapshot and finite UIKit lease after this scene
            // is dropped. A disconnected scene never enters this exit path.
            self.checkpoint.take();
        }
        #[cfg(not(target_os = "ios"))]
        for error in solidcraft_ui_egui::recovery_ui::close(&mut self.app) {
            solidcraft_engine::note!("SolidCraft iPad recovery: {error}");
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        let previous = solidcraft_ui_egui::prefs::stored(|key| storage.get_string(key));
        match self.app.prefs_with_stored_panel_layout(previous.as_deref()) {
            Ok(prefs) => storage.set_string(solidcraft_ui_egui::prefs::STORAGE_KEY, prefs),
            Err(error) => solidcraft_engine::note!("SolidCraft iPad preferences: {error}"),
        }
    }
}

#[cfg(any(feature = "ui-tests", test))]
fn ui_test_root(home: &std::path::Path, run_id: Option<&str>) -> Result<std::path::PathBuf, &'static str> {
    let id = run_id.ok_or("This UI-test build requires --ui-test-run <unique-id>")?;
    if id.is_empty() || id.len() > 64 || !id.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-') {
        return Err("The UI-test run ID must contain 1–64 ASCII letters, digits or hyphens");
    }
    Ok(home.join("Library/Caches/UIKitTests").join(id))
}

fn main() -> eframe::Result {
    if !cfg!(target_os = "ios") {
        return Err(eframe::Error::AppCreation("Run solidcraft-ios in an iPad Simulator or on a signed iPad".into()));
    }
    solidcraft_engine_app::install();
    solidcraft_engine::kernel::start();
    solidcraft_engine::kernel::rigor::follow_designs();
    solidcraft_engine::io::set_source_commit(env!("SOLIDCRAFT_COMMIT"));
    solidcraft_ui_egui::help::set_build(env!("SOLIDCRAFT_SHORT_COMMIT"), env!("SOLIDCRAFT_BUILD_DATE"));
    solidcraft_ui_egui::i18n::install();
    solidcraft_look::install_tables();
    solidcraft_ui_egui::workspace::install_tabs();
    solidcraft_ui_egui::navigation_slots::install();
    solidcraft_ui_egui::gpu::install_cpu_picture_renderer();
    let mut wgpu_options = eframe::egui_wgpu::WgpuConfiguration::default();
    if let eframe::egui_wgpu::WgpuSetup::CreateNew(setup) = &mut wgpu_options.wgpu_setup {
        setup.instance_descriptor.backends = wgpu::Backends::METAL;
        let base = setup.device_descriptor.clone();
        setup.device_descriptor = std::sync::Arc::new(move |adapter| solidcraft_viewport_gpu::window_device_request(adapter, base(adapter)));
    }
    let home = std::env::home_dir().ok_or_else(|| eframe::Error::AppCreation("iPad sandbox home is unavailable".into()))?;
    #[cfg(feature = "ui-tests")]
    let home = {
        let run_id = std::env::args().skip_while(|arg| arg != "--ui-test-run").nth(1);
        ui_test_root(&home, run_id.as_deref()).map_err(|error| eframe::Error::AppCreation(error.into()))?
    };
    // Public Documents remains available in Files. Live models and export staging are private:
    // provider copies are only published through UIKit's coordinated export picker.
    std::fs::create_dir_all(home.join("Documents")).map_err(|error| eframe::Error::AppCreation(Box::new(error)))?;
    let documents = home.join("Library/Application Support/SolidCraft/Documents");
    std::fs::create_dir_all(&documents).map_err(|error| eframe::Error::AppCreation(Box::new(error)))?;
    solidcraft_engine::plugin::configure_process_plugins(Some(home.join("Library/Application Support/SolidCraft/plugins")), true)
        .map_err(|error| eframe::Error::AppCreation(Box::new(error)))?;
    #[allow(unused_mut)]
    let mut options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_app_id("io.solidcraft.ipad.dev").with_title("SolidCraft"),
        renderer: eframe::Renderer::Wgpu,
        run_and_return: false,
        persistence_path: Some(home.join("Library/Application Support/SolidCraft/app.ron")),
        persist_window: false,
        wgpu_options,
        ..Default::default()
    };
    let recovery = home.join("Library/Application Support/SolidCraft/recovery");
    #[cfg(target_os = "ios")]
    {
        let documents = documents.clone();
        let recovery = recovery.clone();
        options.ios_scene_app_creator = Some(std::sync::Arc::new(move |scene, cc| {
            let scene_recovery = recovery.join(winit::platform::ios::scene_storage_key(scene));
            let mut app = IpadApp::new(cc, documents.clone(), &scene_recovery);
            app.files.set_scene(scene.to_owned());
            solidcraft_ui_egui::recovery_ui::discover_scene_recovery(&mut app.app, &recovery);
            Ok(Box::new(app))
        }));
    }
    eframe::run_native("SolidCraft", options, Box::new(move |cc| Ok(Box::new(IpadApp::new(cc, documents, &recovery)))))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn ipad_ui_test_runs_use_separate_data_roots_and_reject_paths() {
        let home = std::path::Path::new("/sandbox");
        for id in [None, Some(""), Some("../Documents"), Some("/tmp/test"), Some("test/run"), Some("test\\run"), Some("test:run")] {
            assert!(ui_test_root(home, id).is_err());
        }
        assert!(ui_test_root(home, Some(&"a".repeat(65))).is_err());
        let first = ui_test_root(home, Some("test-A-123")).unwrap();
        assert_eq!(first, home.join("Library/Caches/UIKitTests/test-A-123"));
        assert_ne!(first, ui_test_root(home, Some("test-B-123")).unwrap());
        assert_eq!(first, ui_test_root(home, Some("test-A-123")).unwrap(), "relaunch can verify persistence in the same run");
    }

    #[test]
    fn ipad_launch_and_drop_fit_the_device_main_thread_stack() {
        let root = std::env::temp_dir().join(format!("solidcraft-ipad-startup-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let sandbox = root.clone();
        // TestFlight build 1 overflowed the physical iPad's 1008 KiB main stack.
        // Simulator's larger main stack and the normal test stack hid the failure.
        std::thread::Builder::new()
            .stack_size(1008 * 1024)
            .spawn(move || {
                let cc = eframe::CreationContext::_new_kittest(egui::Context::default());
                let app = Box::new(IpadApp::new(&cc, sandbox.join("Documents"), &sandbox.join("recovery")));
                assert!(app.app.preferences.tablet_layout);
                assert!(app.app.preferences.pencil_mode);
                assert!(app.app.preferences.touchscreen_navigation);
                assert!(app.app.autosave.as_ref().is_some_and(|autosave| autosave.keep_current));
                drop(app);
            })
            .unwrap()
            .join()
            .unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }
}
