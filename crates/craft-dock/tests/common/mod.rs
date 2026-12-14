//! What the two-process tests share: the app their guests run, and the host's GPU, polling and
//! pixel checks.

// Each test binary uses part of it; the helpers print why a test was skipped and which GPU ran it.
#![allow(dead_code, clippy::print_stderr)]

use std::process::Command;
use std::time::{Duration, Instant};

use craft_dock::app::{AppEnv, DockableApp};
use craft_dock::session::AppInfo;
use craft_dock::{Host, HostConfig, HostEvent, ToolSet};

pub const SIZE: (u32, u32) = (64, 64);
pub const TIMEOUT: Duration = Duration::from_secs(30);
/// egui-wgpu dithers by default, which moves a channel by up to one step.
pub const TOLERANCE: u8 = 2;

// ---------------------------------------------------------------------------------------------
// The test app the guests run (through craft_dock::app::run, the docked shell)
// ---------------------------------------------------------------------------------------------

pub const BASE: egui::Color32 = egui::Color32::from_rgb(200, 100, 50);
pub const CLICKED: egui::Color32 = egui::Color32::from_rgb(50, 200, 100);
pub const CLICKED_TYPED: egui::Color32 = egui::Color32::from_rgb(100, 50, 200);
pub const BLUE_SET: egui::Color32 = egui::Color32::from_rgb(20, 40, 220);

/// Fills the whole panel with one colour that says what it has seen: a click, the text "x", and
/// whether the host switched on the "blue" tool set. A click also switches on the "clicked" tool
/// set from inside, which the shell reports to the host.
#[derive(Default)]
pub struct TestApp {
    clicked: bool,
    typed: bool,
}

impl DockableApp for TestApp {
    fn name(&self) -> &'static str {
        "TestApp"
    }

    fn tool_sets(&self) -> Vec<ToolSet> {
        ["base", "blue", "clicked"].into_iter().map(|id| ToolSet { id: id.into(), name: id.into(), description: format!("the {id} set") }).collect()
    }

    fn docked_default(&self) -> Vec<String> {
        vec!["base".into()]
    }

    fn ui(&mut self, ui: &mut egui::Ui, env: &mut AppEnv) {
        let rect = ui.max_rect();
        let response = ui.interact(rect, egui::Id::unique("test area"), egui::Sense::click());
        if response.clicked() {
            self.clicked = true;
            env.set_enabled("clicked", true);
        }
        if ui.input(|input| input.events.iter().any(|event| matches!(event, egui::Event::Text(text) if text == "x"))) {
            self.typed = true;
        }
        let colour = if env.is_enabled("blue") {
            BLUE_SET
        } else {
            match (self.clicked, self.typed) {
                (false, _) => BASE,
                (true, false) => CLICKED,
                (true, true) => CLICKED_TYPED,
            }
        };
        ui.painter().rect_filled(rect, 0.0, colour);
    }
}

/// The guest side of every test that runs the app shell.
pub fn run_app_guest() {
    craft_dock::app::run(TestApp::default(), None).expect("docked app");
}

/// The colour as the shared `Bgra8Unorm` texture stores it.
pub fn bgra(colour: egui::Color32) -> [u8; 4] {
    [colour.b(), colour.g(), colour.r(), colour.a()]
}

// ---------------------------------------------------------------------------------------------
// Host-side helpers
// ---------------------------------------------------------------------------------------------

pub fn backend() -> wgpu::Backends {
    if cfg!(windows) {
        wgpu::Backends::DX12
    } else if cfg!(target_vendor = "apple") {
        wgpu::Backends::METAL
    } else {
        wgpu::Backends::VULKAN
    }
}

pub struct Gpu {
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
}

/// The host's GPU on the platform's sharing backend, or `None` (and the test is skipped) on a
/// machine without one.
pub fn host_gpu() -> Option<Gpu> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor { backends: backend(), ..wgpu::InstanceDescriptor::new_without_display_handle() });
    let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
        eprintln!("skipped: no {:?} adapter on this machine", backend());
        return None;
    };
    eprintln!("host GPU: {} ({:?})", adapter.get_info().name, adapter.get_info().backend);
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("host device");
    Some(Gpu { instance, adapter, device, queue })
}

/// This test binary, filtered to `test`, to start as the guest.
pub fn guest_command(test: &str) -> Command {
    let mut command = Command::new(std::env::current_exe().expect("test binary path"));
    command.args(["--exact", test, "--nocapture", "--test-threads=1"]);
    command
}

/// Who a test's app is.
pub fn app(name: &str) -> AppInfo {
    AppInfo::new(name, env!("CARGO_PKG_VERSION"))
}

pub fn config(width: u32, height: u32, tool_sets: Vec<String>) -> HostConfig {
    HostConfig { app: app("TestHost"), width, height, pixels_per_point: 1.0, dark_mode: true, tool_sets }
}

pub fn spawn(gpu: &Gpu, test: &str, config: HostConfig) -> Host {
    Host::spawn(guest_command(test), &gpu.device, &gpu.queue, &gpu.adapter, config, || {}).expect("spawn guest")
}

/// Poll `step` until it returns something, failing after [`TIMEOUT`] with `what`.
pub fn until<T>(what: &str, step: impl FnMut() -> Option<T>) -> T {
    until_within(TIMEOUT, what, step)
}

/// [`until`], failing after `timeout`.
pub fn until_within<T>(timeout: Duration, what: &str, mut step: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(value) = step() {
            return value;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// One host frame without a window, in the order a host window runs it: read what the guest
/// sent (frames, and its request for the next), then let it draw if it asked to.
pub fn pump(host: &mut Host) -> Vec<HostEvent> {
    let events = host.poll();
    host.begin_frame();
    events
}

/// One host frame; any `Warning` or `Exited` fails the test.
pub fn poll(host: &mut Host, seen: &mut Vec<HostEvent>) {
    for event in pump(host) {
        match &event {
            HostEvent::Warning(message) => panic!("host warning: {message}"),
            HostEvent::Exited(reason) => panic!("guest exited: {reason}"),
            _ => {}
        }
        seen.push(event);
    }
}

/// Copy the top-left `width` × `height` pixels of a BGRA texture into memory, tightly packed.
pub fn read_back(gpu: &Gpu, texture: &wgpu::Texture, width: u32, height: u32) -> Vec<u8> {
    let row = width * 4;
    let padded = row.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("read back"),
        size: u64::from(padded * height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(padded), rows_per_image: Some(height) },
        },
        wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
    );
    gpu.queue.submit([encoder.finish()]);
    buffer.slice(..).map_async(wgpu::MapMode::Read, |result| result.expect("map read-back buffer"));
    gpu.device.poll(wgpu::PollType::wait_indefinitely()).expect("wait for read-back");
    let mapped = buffer.slice(..).get_mapped_range().expect("mapped range");
    mapped.chunks_exact(padded as usize).flat_map(|line| line[..row as usize].iter().copied()).collect()
}

pub fn pixel(pixels: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let at = ((y * width + x) * 4) as usize;
    pixels[at..at + 4].try_into().expect("four bytes")
}

pub fn close_to(got: [u8; 4], want: [u8; 4]) -> bool {
    got.iter().zip(want).all(|(got, want)| got.abs_diff(want) <= TOLERANCE)
}

/// Every pixel at least two pixels in from the edge (egui feathers the edges of a filled rect).
pub fn inner_pixels(pixels: &[u8], width: u32, height: u32) -> impl Iterator<Item = [u8; 4]> + '_ {
    (2..height - 2).flat_map(move |y| (2..width - 2).map(move |x| pixel(pixels, width, x, y)))
}

/// Wait until the host shows a frame of `size` whose inside is `want` everywhere.
pub fn until_frame(gpu: &Gpu, host: &mut Host, size: (u32, u32), want: [u8; 4], what: &str) {
    let mut seen = Vec::new();
    let mut last = None;
    let deadline = Instant::now() + TIMEOUT;
    loop {
        poll(host, &mut seen);
        if let Some(frame) = host.frame()
            && (frame.width, frame.height) == size
        {
            let pixels = read_back(gpu, frame.view.texture(), frame.width, frame.height);
            let centre = pixel(&pixels, size.0, size.0 / 2, size.1 / 2);
            if inner_pixels(&pixels, size.0, size.1).all(|p| close_to(p, want)) {
                return;
            }
            last = Some(centre);
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}: last centre pixel {last:?}, want {want:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Ask the guest to close and wait until the host reports that it has.
pub fn close(host: &mut Host) {
    host.close();
    until("the guest to leave after session.close", || {
        let exited = pump(host).into_iter().any(|event| matches!(event, HostEvent::Exited(_)));
        exited.then_some(())
    });
}
