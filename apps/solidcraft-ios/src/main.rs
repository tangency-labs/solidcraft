//! Native iPad entry point. UIKit's event loop and Metal are supplied by winit/eframe;
//! modelling, touch navigation and the interface use the same Rust app as the desktop.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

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
}

impl IpadApp {
    fn new(cc: &eframe::CreationContext<'_>, documents: std::path::PathBuf, recovery: &std::path::Path) -> Self {
        solidcraft_ui_egui::fonts::setup_fonts(&cc.egui_ctx);
        let files = files::Files::new(documents, cc.egui_ctx.clone());
        let mut app = Box::new(SolveApp::new(Session::default(), files.services()));
        let prefs = cc.storage.and_then(|storage| solidcraft_ui_egui::prefs::stored(|key| storage.get_string(key)));
        if let Some(prefs) = prefs {
            app.load_prefs(&prefs);
        } else {
            app.preferences.tablet_layout = true;
            app.preferences.pencil_mode = true;
            app.preferences.touchscreen_navigation = true;
        }
        solidcraft_ui_egui::prefs::apply_new_design(&mut app);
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
        Self { app, ctx: cc.egui_ctx.clone(), pointers: winit_pointers::WinitPointers::default(), files }
    }
}

impl eframe::App for IpadApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.app.logic(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        // eframe's root Ui covers the whole drawable surface. Keep controls inside UIKit's
        // safe area so the status bar and home indicator never cover CAD actions.
        let content = ui.ctx().content_rect();
        ui.scope_builder(egui::UiBuilder::new().max_rect(content), |ui| {
            ui.set_clip_rect(content);
            self.app.ui(ui);
        });
        self.app.retain_view_pictures(frame.wgpu_render_state());
        self.files.show();
    }

    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        self.app.raw_input_hook_with_input(ctx, raw, self.pointers.take());
    }

    fn repaint_on_window_event(&mut self, event: &winit::event::WindowEvent) -> Option<bool> {
        self.pointers.note(event, self.ctx.pixels_per_point());
        None
    }

    fn on_exit(&mut self) {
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

fn main() -> eframe::Result {
    if !cfg!(target_os = "ios") {
        return Err(eframe::Error::AppCreation("Run solidcraft-ios in an iPad Simulator or on a signed iPad".into()));
    }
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
    let documents = home.join("Documents");
    std::fs::create_dir_all(&documents).map_err(|error| eframe::Error::AppCreation(Box::new(error)))?;
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_app_id("io.solidcraft.ipad.dev").with_title("SolidCraft"),
        renderer: eframe::Renderer::Wgpu,
        run_and_return: false,
        persistence_path: Some(home.join("Library/Application Support/SolidCraft/app.ron")),
        persist_window: false,
        wgpu_options,
        ..Default::default()
    };
    let recovery = home.join("Library/Application Support/SolidCraft/recovery");
    eframe::run_native("SolidCraft", options, Box::new(move |cc| Ok(Box::new(IpadApp::new(cc, documents, &recovery)))))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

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
