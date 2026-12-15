//! SolidCraft's workspace while the app docked in it moves into a window of its own and back: the
//! window (a [`Harness`] driven frame by frame) and the docked app, which is this test binary
//! started again by the window.
//!
//! A window's event loop must be made on the main thread (winit), which libtest's tests never run
//! on, so this binary has its own harness: started by the window as its docked app
//! (`craft_dock::is_docked`), it runs the app on its main thread; started normally, it runs the
//! window's side, as libtest would. It opens a window: run with `--ignored` under a desktop, a
//! nested Weston or Xvfb.
//!
//! Unix only: on Windows a docked app's channel is its stdout, where the test runner writes.

// The skip message when this machine has no GPU to share textures on, and the harness's lines.
#![allow(clippy::print_stderr, clippy::print_stdout)]

#[cfg(unix)]
mod unix {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use craft_dock::locate::FIELDCRAFT;
    use egui_wgpu::wgpu;
    use serde_json::{Value, json};
    use solidcraft_ui_egui::scenario::Harness;
    use solidcraft_ui_egui::{SolveApp, dock_workspace};

    /// How long each step may take.
    const TIMEOUT: Duration = Duration::from_secs(60);
    /// The test's name, as `--list` gives it and `--exact` selects it.
    const NAME: &str = "undock_leaves_the_workspace_and_dock_brings_it_back";

    pub fn main() {
        if craft_dock::is_docked() {
            return docked_app();
        }
        let args: Vec<String> = std::env::args().skip(1).collect();
        let flag = |name: &str| args.iter().any(|arg| arg == name);
        // The values of `--format`, `--test-threads` and the like are not filters.
        let valued = ["--format", "--test-threads", "--skip", "--color", "-Z"];
        let filter = args
            .iter()
            .enumerate()
            .find(|(at, arg)| !arg.starts_with('-') && !(*at > 0 && valued.contains(&args[at - 1].as_str())))
            .map(|(_, arg)| arg);
        let named = filter.is_none_or(|filter| if flag("--exact") { NAME == filter.as_str() } else { NAME.contains(filter.as_str()) });
        // It opens a window, so it runs only when asked for.
        if !named || !(flag("--ignored") || flag("--include-ignored")) {
            return;
        }
        if flag("--list") {
            println!("{NAME}: test");
            return;
        }
        // The window finds the app it docks by FieldCraft's variable: this binary, started again
        // with it set, runs the window's side, and started once more by the window, the docked app.
        if std::env::var_os(FIELDCRAFT.env).is_none() {
            let exe = std::env::current_exe().expect("test binary path");
            let status = std::process::Command::new(&exe).args(&args).env(FIELDCRAFT.env, &exe).status().expect("the window's side");
            std::process::exit(status.code().unwrap_or(101));
        }
        let passed = std::panic::catch_unwind(window).is_ok();
        println!("test {NAME} ... {}", if passed { "ok" } else { "FAILED" });
        if !passed {
            std::process::exit(101);
        }
    }

    struct Idle;

    impl eframe::App for Idle {
        fn ui(&mut self, _ui: &mut egui::Ui, _frame: &mut eframe::Frame) {}
    }

    /// The docked app, as FieldCraft: it moves into a window of its own when asked.
    fn docked_app() {
        let options = craft_dock::eframe_guest::Options { undock: true, ..Default::default() };
        let creator: craft_dock::eframe_guest::Creator<'_> = Box::new(|_| Ok(Box::new(Idle)));
        let app = craft_dock::AppInfo::new("FieldCraft", env!("CARGO_PKG_VERSION"));
        craft_dock::eframe_guest::run(&app, Vec::new(), options, creator).expect("docked app");
    }

    /// The window's GPU on the platform's sharing backend, as the window's renderer has it, or
    /// `None` (and the test is skipped) on a machine without one.
    fn render_state() -> Option<egui_wgpu::RenderState> {
        let backends = if cfg!(target_vendor = "apple") { wgpu::Backends::METAL } else { wgpu::Backends::VULKAN };
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor { backends, ..wgpu::InstanceDescriptor::new_without_display_handle() });
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
            eprintln!("skipped: no {backends:?} adapter on this machine");
            return None;
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: solidcraft_viewport_gpu::depth_features(&adapter),
            required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
            ..Default::default()
        }))
        .expect("the window's device");
        let renderer = egui_wgpu::Renderer::new(&device, craft_dock::surface::FORMAT, egui_wgpu::RendererOptions::default());
        Some(egui_wgpu::RenderState {
            available_adapters: vec![adapter.clone()],
            adapter,
            instance,
            device,
            queue,
            target_format: craft_dock::surface::FORMAT,
            renderer: Arc::new(egui::mutex::RwLock::new(renderer)),
        })
    }

    /// Run the window's frames until `done` holds.
    fn until(h: &mut Harness, what: &str, done: impl Fn(&mut Harness) -> bool) {
        let deadline = Instant::now() + TIMEOUT;
        while !done(h) {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            h.frame();
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Send control request `method` through the window's queue, as its control channel does, and
    /// run frames until it is answered.
    fn ask(h: &mut Harness, method: &str, params: Value) -> Value {
        let (req, answer) = solidcraft_control::ControlRequest::new(method, params);
        h.requests().send(req).expect("the window's request queue");
        let deadline = Instant::now() + TIMEOUT;
        loop {
            h.frame();
            if let Ok(reply) = answer.try_recv() {
                return reply;
            }
            assert!(Instant::now() < deadline, "timed out waiting for the answer to {method}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The workspace shown, as the control channel's `ui.workspace` says.
    fn workspace(h: &mut Harness) -> Value {
        h.call("ui.workspace", json!({}))["result"]["workspace"].clone()
    }

    /// Design shows, with no Simulation workspace or ribbon.
    fn assert_design(h: &mut Harness, after: &str) {
        assert_eq!(workspace(h), "design", "{after}");
        assert!(!dock_workspace::active(&h.app), "Simulation still shows {after}");
        assert!(solidcraft_ui_egui::scenario::handle_at("dock:undock").is_none(), "the Simulation ribbon still shows {after}");
    }

    /// The way out shows in Simulation's ribbon once the app inside can move.
    fn until_undockable(h: &mut Harness, after: &str) {
        until(h, &format!("the undock button {after}"), |_| solidcraft_ui_egui::scenario::handle_at("dock:undock").is_some());
        assert_eq!(workspace(h), dock_workspace::WORKSPACE, "{after}");
    }

    /// Undocked (by the control channel or by Simulation's ribbon button), the window returns to Design
    /// with no Simulation workspace or ribbon; docked back (by the control channel or by Workspace ›
    /// Simulation), Simulation shows again with the app inside.
    fn window() {
        let Some(render_state) = render_state() else { return };
        let mut h = Harness::new();
        h.app.adopt_wgpu(&render_state, SolveApp::build_wgpu_split(&render_state, 24, 0, 1, false));
        h.frame();

        let opened = h.call("engine.execute", json!({"command": "app.dock.open", "params": {}}));
        assert_eq!(opened["ok"], true, "{opened}");
        until_undockable(&mut h, "after the app opened");

        let out = ask(&mut h, "engine.execute", json!({"command": "app.dock.undock", "params": {}}));
        assert_eq!(out["ok"], true, "{out}");
        assert_eq!(out["result"]["undocked"], true, "{out}");
        h.frames(2);
        assert_design(&mut h, "after the control channel's undock");

        let back = ask(&mut h, "engine.execute", json!({"command": "app.dock.dock", "params": {}}));
        assert_eq!(back["ok"], true, "{back}");
        assert_eq!(back["result"]["undocked"], false, "{back}");
        until_undockable(&mut h, "after the control channel's dock");

        h.step(&json!({"click": {"handle": "dock:undock"}})).expect("the undock button");
        until(&mut h, "Design after the undock button", |h| !dock_workspace::active(&h.app));
        h.frames(2);
        assert_design(&mut h, "after the undock button");

        let entered = h.call("ui.workspace", json!({"workspace": "simulation"}));
        assert_ne!(entered["ok"], false, "{entered}");
        until_undockable(&mut h, "after Workspace › Simulation");

        let closed = h.call("engine.execute", json!({"command": "app.dock.close", "params": {}}));
        assert_eq!(closed["ok"], true, "{closed}");
        h.frames(2);
        assert!(!dock_workspace::active(&h.app), "Simulation still shows after the app closed");
    }
}

fn main() {
    #[cfg(unix)]
    unix::main();
}
