//! An agent on SolidCraft's MCP server uses the tools of the app docked in SolidCraft's window:
//! a minimal MCP client, the MCP server bridged to the window's control channel, the window
//! (a [`Harness`] driven frame by frame), and the docked app, which is this test binary started
//! again by the window. Its only test, it runs with no arguments, as the window starts an app.
//! The docked app's unsaved work counts as the window's, and the window's Save saves it.
//!
//! Unix only: on Windows a docked app's channel is its stdout, where the test runner writes.

#![cfg(unix)]
// The skip message when this machine has no GPU to share textures on.
#![allow(clippy::print_stderr)]

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::process::Command;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use craft_dock::envelope::Failure;
use craft_dock::locate::FIELDCRAFT;
use craft_dock::mcp::{Call, Running, Tools};
use egui_wgpu::wgpu;
use serde_json::{Value, json};
use solidcraft_control::server::{Hub, Protocol, Summary};
use solidcraft_ui_egui::SolveApp;
use solidcraft_ui_egui::scenario::Harness;

/// How long each step may take.
const TIMEOUT: Duration = Duration::from_secs(60);
/// The longest control line the window takes, as the app's own control channel.
const MAX_LINE: usize = solidcraft_engine::MAX_LINE;

#[test]
fn an_agent_lists_calls_follows_and_cancels_the_docked_apps_tools() {
    if craft_dock::is_docked() {
        docked_app();
        return;
    }
    // The window finds the app it docks by FieldCraft's variable: this binary, started again
    // with it set, is the window's side.
    let exe = std::env::current_exe().expect("test binary path");
    if std::env::var_os(FIELDCRAFT.env).is_none() {
        let name = "an_agent_lists_calls_follows_and_cancels_the_docked_apps_tools";
        let status = Command::new(&exe).args(["--exact", name, "--nocapture"]).env(FIELDCRAFT.env, &exe).status().expect("the window's side");
        assert!(status.success(), "the window's side failed: {status}");
        return;
    }
    window_and_agent();
}

/// The tools the docked app serves: `echo` answers with its arguments, `slow` reports progress
/// and waits until it is cancelled.
struct TestTools;

impl Tools for TestTools {
    fn tools(&self) -> Vec<Value> {
        vec![
            json!({"name": "echo", "description": "echo", "inputSchema": {"type": "object", "properties": {"x": {"type": "integer"}}}}),
            json!({"name": "slow", "description": "slow", "inputSchema": {"type": "object"}}),
        ]
    }

    fn call(&self, call: Call, running: &Running) -> Result<Value, Failure> {
        if call.name == "echo" {
            return Ok(json!({"content": [{"type": "text", "text": call.arguments.to_string()}]}));
        }
        let (stop, stopped) = channel();
        running.on_cancel(move || {
            let _ = stop.send(());
        });
        running.progress(1.0, Some(4.0), Some("step 1".into()));
        stopped.recv_timeout(TIMEOUT).map_err(|_| Failure::refused("test.never", "never cancelled"))?;
        Err(Failure::cancelled())
    }
}

/// The docked app's own work: unsaved until the host's save, which it answers as saved.
#[derive(Default)]
struct Study {
    saved: bool,
}

impl eframe::App for Study {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx();
        while let Some(request) = craft_dock::document::take_save_request(ctx) {
            self.saved = true;
            let path = std::env::temp_dir().join("docked-agents-study.fieldcraft").to_string_lossy().into_owned();
            craft_dock::document::answer_save(ctx, request.req, Ok(craft_dock::protocol::SaveOutcome::Saved { path }));
        }
        craft_dock::document::set_modified(ctx, !self.saved);
    }
}

/// The docked app, as FieldCraft: it serves [`TestTools`].
fn docked_app() {
    let options = craft_dock::eframe_guest::Options { mcp: true, document: true, ..Default::default() };
    let creator: craft_dock::eframe_guest::Creator<'_> = Box::new(|cc| {
        craft_dock::mcp::serve(&cc.egui_ctx, Arc::new(TestTools));
        Ok(Box::new(Study::default()))
    });
    let app = craft_dock::AppInfo::new("FieldCraft", env!("CARGO_PKG_VERSION"));
    craft_dock::eframe_guest::run(&app, Vec::new(), options, creator).expect("docked app");
}

/// What the window's control channel says of its requests: only what the MCP server asks of it.
struct Window;

impl Protocol for Window {
    fn summary(&self, method: &str, _params: &Value) -> Summary {
        Summary { what: format!("`{method}`"), effect: solidcraft_control::Effect::Changes, command: None, steps: None, long: false }
    }
    fn document(&self) -> &'static str {
        "design"
    }
    fn change_event(&self) -> &'static str {
        "design.changed"
    }
    fn revision_method(&self) -> &'static str {
        "document.revision"
    }
    fn docs(&self) -> &'static str {
        "docs/control-protocol.md"
    }
    fn capabilities(&self) -> Value {
        json!({"version": env!("CARGO_PKG_VERSION"), "docked_tools": true})
    }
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

/// The MCP server's lines, as the agent reads them, and the window's frames while it waits.
struct Agent {
    to_server: std::io::PipeWriter,
    from_server: Receiver<Value>,
    seen: Vec<Value>,
}

impl Agent {
    fn send(&mut self, message: Value) {
        writeln!(self.to_server, "{message}").expect("the MCP server's input");
    }

    /// Run the window's frames until the server says something `wanted`.
    fn until(&mut self, h: &mut Harness, what: &str, wanted: impl Fn(&Value) -> bool) -> Value {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            h.frame();
            while let Ok(message) = self.from_server.try_recv() {
                self.seen.push(message.clone());
                if wanted(&message) {
                    return message;
                }
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}; the server said {:#?}", self.seen);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Ask `method` as request `id` and wait for its answer.
    fn ask(&mut self, h: &mut Harness, id: u64, method: &str, params: Value) -> Value {
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        self.until(h, method, |message| message["id"] == id)
    }
}

fn text(reply: &Value) -> &str {
    reply["result"]["content"][0]["text"].as_str().unwrap_or_default()
}

fn window_and_agent() {
    let Some(render_state) = render_state() else { return };
    let mut h = Harness::new();
    h.app.adopt_wgpu(&render_state, SolveApp::build_wgpu_split(&render_state, 24, 0, 1, false));
    h.frame();

    let listener = TcpListener::bind("127.0.0.1:0").expect("a loopback port");
    let addr = listener.local_addr().expect("its address").to_string();
    let token = solidcraft_control::server::new_token().expect("a token");
    let hub = Arc::new(Hub::new(Window, || {}, MAX_LINE));
    let _stop = hub.listen_stoppable(listener, token.clone(), h.requests(), false).expect("the control channel");

    let opened = h.call("engine.execute", json!({"command": "app.dock.open", "params": {}}));
    assert_eq!(opened["ok"], true, "{opened}");
    let deadline = Instant::now() + TIMEOUT;
    while h.call("mcp.docked.tools", json!({}))["result"]["apps"][0]["tools"].as_array().is_none_or(Vec::is_empty) {
        assert!(Instant::now() < deadline, "the docked app's tools never came");
        h.frame();
        std::thread::sleep(Duration::from_millis(5));
    }

    let (server_in, to_server) = std::io::pipe().expect("a pipe");
    let (from_server_out, server_out) = std::io::pipe().expect("a pipe");
    std::thread::spawn(move || {
        let remote = solidcraft_mcp::Remote::connect_with_token(&addr, Some(&token)).expect("the MCP server reaches the window");
        let mut server = solidcraft_mcp::Server::new(Box::new(remote));
        let _ = server.serve(BufReader::new(server_in), server_out);
    });
    let (lines, from_server) = channel();
    std::thread::spawn(move || {
        for line in BufReader::new(from_server_out).lines().map_while(Result::ok) {
            if lines.send(serde_json::from_str::<Value>(&line).expect("a JSON-RPC line")).is_err() {
                break;
            }
        }
    });
    let mut agent = Agent { to_server, from_server, seen: Vec::new() };

    agent.ask(
        &mut h,
        1,
        "initialize",
        json!({"protocolVersion": solidcraft_mcp::PROTOCOL_VERSION, "capabilities": {}, "clientInfo": {"name": "test", "version": "1"}}),
    );
    agent.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));

    let listed = agent.ask(&mut h, 2, "tools/list", json!({}));
    let names: Vec<&str> = listed["result"]["tools"].as_array().into_iter().flatten().filter_map(|tool| tool["name"].as_str()).collect();
    assert!(names.contains(&"fieldcraft_echo") && names.contains(&"fieldcraft_slow"), "{names:?}");

    let echoed = agent.ask(&mut h, 3, "tools/call", json!({"name": "fieldcraft_echo", "arguments": {"x": 1}}));
    assert_ne!(echoed["result"]["isError"], true, "{echoed}");
    assert_eq!(text(&echoed), json!({"x": 1}).to_string(), "{echoed}");

    agent.send(json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "fieldcraft_slow", "arguments": {}, "_meta": {"progressToken": "slow"}}}));
    let progress = agent.until(&mut h, "the slow call's progress", |message| {
        message["method"] == "notifications/progress"
            && message["params"]["progressToken"] == "slow"
            && message["params"]["message"].as_str().is_some_and(|m| m.contains("step 1"))
    });
    assert!(progress["params"]["message"].as_str().is_some_and(|m| m.contains("1 of 4")), "{progress}");
    agent.send(json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": 4, "reason": "the user stopped it"}}));
    let cancelled = agent.until(&mut h, "the slow call's answer", |message| message["id"] == 4);
    assert_eq!(cancelled["result"]["isError"], true, "{cancelled}");
    assert!(text(&cancelled).starts_with("cancelled:"), "{cancelled}");

    // The docked app's unsaved work is the window's too: quitting asks about it, Save saves both,
    // and the window goes once the app has answered its save.
    let design = std::env::temp_dir().join(format!("docked-agents-{}.solidcraft", std::process::id()));
    let named = h.call("engine.execute", json!({"command": "file.save_as", "params": {"path": design}}));
    assert_eq!(named["ok"], true, "{named}");
    frames_until(&mut h, "the docked app's unsaved work", |h| solidcraft_ui_egui::documents::any_dirty(&h.app));
    solidcraft_ui_egui::documents::request_quit(&mut h.app);
    h.frames(4);
    assert!(!h.app.quit_requested, "quitting asks about the docked app's unsaved work first");
    solidcraft_ui_egui::documents::answer_prompt(&mut h.app, solidcraft_ui_egui::documents::Answer::Save);
    frames_until(&mut h, "the quit, once both are saved", |h| h.app.quit_requested);
    assert!(!solidcraft_ui_egui::documents::any_dirty(&h.app), "saved, the docked app has no unsaved work");
    let _ = std::fs::remove_file(design);
}

/// Run the window's frames until `done`.
fn frames_until(h: &mut Harness, what: &str, done: impl Fn(&Harness) -> bool) {
    let deadline = Instant::now() + TIMEOUT;
    while !done(h) {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        h.frame();
        std::thread::sleep(Duration::from_millis(5));
    }
}
