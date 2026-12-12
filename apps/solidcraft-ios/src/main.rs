//! SPIKE: SolidCraft on iPadOS. The same `SolveApp` the desktop and web apps run, hosted by
//! eframe's native runner on UIKit (winit's iOS backend) and drawn with wgpu on Metal. No
//! plugins, file pickers, processes or updater: just the app, the sample part and touch input.
#![allow(clippy::print_stderr)]

#[path = "../../solidcraft/src/winit_pointers.rs"]
#[allow(dead_code)]
mod winit_pointers;

use solidcraft_engine::Session;
use solidcraft_ui_egui::{Services, SolveApp};

const DEPTH_BITS: u8 = 32;

struct Shell {
    app: SolveApp,
    pointers: winit_pointers::WinitPointers,
    ctx: egui::Context,
}

impl eframe::App for Shell {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.app.logic(ctx);
    }
    fn repaint_on_window_event(&mut self, event: &winit::event::WindowEvent) -> Option<bool> {
        self.pointers.note(event, self.ctx.pixels_per_point());
        None
    }
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        solidcraft_ui_egui::window_chrome::release_stale_input(ctx, raw);
        self.app.raw_input_hook_with_pointers(ctx, raw, self.pointers.take());
    }
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.app.ui(ui);
        self.app.retain_view_pictures(frame.wgpu_render_state());
    }
}

fn main() {
    eprintln!("solidcraft-ios: starting");
    solidcraft_engine_app::install();
    solidcraft_engine::io::set_source_commit(env!("SOLIDCRAFT_COMMIT"));
    solidcraft_ui_egui::help::set_build(env!("SOLIDCRAFT_SHORT_COMMIT"), env!("SOLIDCRAFT_BUILD_DATE"));
    solidcraft_engine::kernel::start();
    solidcraft_engine::kernel::rigor::follow_designs();
    solidcraft_ui_egui::i18n::install();
    solidcraft_look::install_tables();
    solidcraft_ui_egui::workspace::install_tabs();
    solidcraft_ui_egui::navigation_slots::install();

    let mut options = eframe::NativeOptions { depth_buffer: 0, ..Default::default() };
    if let eframe::egui_wgpu::WgpuSetup::CreateNew(create) = &mut options.wgpu_options.wgpu_setup {
        let base = create.device_descriptor.clone();
        create.device_descriptor = std::sync::Arc::new(move |adapter| solidcraft_viewport_gpu::window_device_request(adapter, base(adapter)));
    }
    let result = eframe::run_native(
        "SolidCraft",
        options,
        Box::new(|cc| {
            solidcraft_ui_egui::install_logic_input_guard(&cc.egui_ctx);
            solidcraft_ui_egui::fonts::setup_fonts(&cc.egui_ctx);
            solidcraft_ui_egui::gpu::install_cpu_picture_renderer();
            let mut app = SolveApp::new(Session::default(), Services::default());
            if let Some(rs) = &cc.wgpu_render_state {
                solidcraft_ui_egui::gpu::watch_window(rs, 1);
                let backend = rs.adapter.get_info().backend;
                let depth = eframe::egui_wgpu::depth_format_from_bits(DEPTH_BITS, 0);
                let supported = solidcraft_ui_egui::gpu::supported_msaa_samples(&rs.adapter, &rs.device, rs.target_format, depth);
                let requested = solidcraft_ui_egui::gpu::scene_samples(backend, app.preferences.msaa, &supported);
                let drawn = app.set_wgpu_split(rs, DEPTH_BITS, 0, requested);
                app.msaa_supported = solidcraft_ui_egui::gpu::scene_sample_choices(backend, supported);
                eprintln!("solidcraft-ios: graphics {backend:?}, MSAA {drawn}x");
            }
            // Fingers move the view on a tablet.
            app.preferences.touchscreen_navigation = true;
            if let Err(e) = app.session.run_script(&solidcraft_engine::sample::script()) {
                app.set_status(format!("sample: {e}"), true);
            }
            app.session.doc_mut().name = "Sample Plate".into();
            app.session.mark_saved();
            eprintln!("solidcraft-ios: sample built");
            Ok(Box::new(Shell { app, pointers: winit_pointers::WinitPointers::default(), ctx: cc.egui_ctx.clone() }))
        }),
    );
    eprintln!("solidcraft-ios: exited {result:?}");
}
