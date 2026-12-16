//! craft-dock: run one egui/wgpu app inside another, as a separate process.
//!
//! The guest draws its whole interface with its own code into GPU textures that both processes
//! can see; the host shows the latest one in a panel and forwards input. A small private channel
//! carries lifecycle, frame handoff, input and tool sets. Every app links this one crate and can
//! play either role, so A can open B and B can open A.
//!
//! Layers, bottom up:
//!
//! - [`transport`]: whole messages between the two apps; [`transport::desktop`] is the inherited,
//!   private channel and how a guest is started.
//! - [`envelope`]: requests, their answers and notes; cancel, progress and failures.
//! - [`session`]: the handshake that agrees the features, how a session ends, and [`session::Peer`],
//!   one side's dispatch: every feature's requests and notes pass through it, typed by
//!   [`session::Message`].
//! - [`protocol`]: the methods and notes of the presentation and the features, each side's joined
//!   into the one list the session reads (`AnyHostRequest`, …).
//! - [`commands`]: feature `commands`, the catalogues and runs both ways, in a module of its own:
//!   its wire and each side's state of it, and the app's side through its egui context.
//! - [`surface`]: shared GPU textures (Vulkan on Linux, Direct3D 12 on Windows, Metal on macOS).
//! - [`locate`]: finding another Craft app's program on this computer.
//! - [`guest`] / [`host`]: the two roles, independent of any UI toolkit beyond `egui::Event`.
//! - [`input`]: the host's egui input as the protocol's pointer and key notes, and back; egui's
//!   shortcuts as the protocol's chords.
//! - [`handoff`]: the host's requests an app takes through its egui context ([`look`], [`keys`]),
//!   handed over the same way whatever runs the session.
//! - [`eframe_guest`]: a real `eframe::App` run as a guest, with its window's MSAA and depth.
//! - [`ui`]: egui glue: draw an egui interface offscreen (guest), show a guest in a panel (host).
//! - `window`: the guest's own window while its host has undocked it ([`undock`]).
//! - [`stats`]: frame-rate counters in the log.
//! - [`app`]: a ready-made shell so one `ui` function runs standalone, hosts, or is hosted.
//!
//! In the browser (wasm32) only the layers that do not depend on processes and shared textures
//! build: the transport (its `web` binding), the envelope, the session (with its web token and
//! liveness), the protocol and its `commands`, and `iframe`, the presentation on the web.

#[cfg(not(target_arch = "wasm32"))]
pub mod app;
pub mod commands;
pub mod design;
pub mod document;
#[cfg(not(target_arch = "wasm32"))]
pub mod eframe_guest;
pub mod envelope;
#[cfg(not(target_arch = "wasm32"))]
pub mod guest;
pub mod handoff;
#[cfg(not(target_arch = "wasm32"))]
pub mod host;
pub mod host_session;
#[cfg(any(target_arch = "wasm32", test))]
pub mod iframe;
pub mod input;
pub mod keys;
pub mod locate;
pub mod look;
pub mod mcp;
/// The guest's surfaces in the host's interface: shared textures on the desktop, the guest's page
/// placed and clipped in the browser.
#[cfg_attr(target_arch = "wasm32", path = "panel_web.rs")]
pub mod panel;
pub mod protocol;
pub mod session;
#[cfg(not(target_arch = "wasm32"))]
pub mod stats;
#[cfg(not(target_arch = "wasm32"))]
pub mod surface;
pub mod surfaces;
pub mod tool_sets;
pub mod transport;
#[cfg(not(target_arch = "wasm32"))]
pub mod ui;
pub mod undock;
pub mod view;
#[cfg(not(target_arch = "wasm32"))]
mod window;

use std::fmt;

/// Anything that can go wrong setting up or running a docking.
#[derive(Debug)]
pub struct Error(pub String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error(format!("channel: {e}"))
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl From<surface::SurfaceError> for Error {
    fn from(e: surface::SurfaceError) -> Self {
        Error(format!("shared texture: {e}"))
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// A failed browser call as text: `call` and the browser's message.
#[cfg(target_arch = "wasm32")]
pub(crate) fn js_failure(call: &str, e: &wasm_bindgen::JsValue) -> String {
    use wasm_bindgen::JsCast as _;
    let message = match e.dyn_ref::<js_sys::Error>() {
        Some(error) => String::from(error.message()),
        None => e.as_string().unwrap_or_else(|| format!("{e:?}")),
    };
    format!("{call}: {message}")
}

#[cfg(not(target_arch = "wasm32"))]
pub use guest::{Guest, GuestEvent};
#[cfg(not(target_arch = "wasm32"))]
pub use host::Host;
pub use host_session::{DesignId, HostConfig, HostEvent, HostSession};
pub use protocol::ToolSet;
pub use session::AppInfo;
#[cfg(target_arch = "wasm32")]
pub use session::web::host::Host;
/// What the platform's host speaks over: a socket (or standard input and output) on the desktop, a
/// `MessagePort` in the browser.
#[cfg(not(target_arch = "wasm32"))]
pub use transport::desktop::Sender as HostSender;
#[cfg(not(target_arch = "wasm32"))]
pub use transport::desktop::is_docked;
#[cfg(target_arch = "wasm32")]
pub use transport::web::Sender as HostSender;
