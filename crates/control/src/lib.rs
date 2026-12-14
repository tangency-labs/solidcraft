//! The control channel any app may share (docs/control-protocol.md): the per-launch token and its
//! files ([`auth`]), the loopback server that admits a connection by the token and hands each
//! request to the window ([`server`]), the client that talks to it ([`client`]), the request the
//! window answers ([`ControlRequest`]), the document watch subscribed connections wait on
//! ([`DocumentWatch`]), and what a request still running does when it finishes ([`Effect`]). It
//! needs no UI toolkit; the window's own requests over egui (`ui.screenshot`, `ui.resize`) are
//! `solidcraft-control-egui`.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

pub mod auth;
mod cancel;
#[cfg(not(target_arch = "wasm32"))]
pub mod client;
mod delegated;
mod effect;
mod request;
#[cfg(not(target_arch = "wasm32"))]
pub mod server;

pub use cancel::Cancel;
pub use cancel::Progress;
pub use cancel::Ticket;
pub use delegated::{Delegated, Delegations};
pub use effect::Effect;
pub use request::ControlRequest;
pub use request::ControlResponse;
pub use request::DOCUMENT_WATCH;
pub use request::DesignGuard;
pub use request::DocumentWatch;
pub use request::FeatureChanges;
pub use request::FeatureRef;
pub use request::KeptFeature;
pub use request::Subscriber;
pub use request::cancelled_chat_response;
pub use request::chat_turn_cancelled;

/// How long a long request (a batch, or any request on a patient connection) waits for the app's
/// reply before the server says it is still running (the server's `Waits::long` by default): the
/// control channel's ceiling for a request.
pub const LONG_WAIT: std::time::Duration = std::time::Duration::from_secs(3600);

/// How an error from the client (`client`, native only) starts when a request is still running
/// in the app after the wait. Outside the client so callers on every target can test for it.
pub const STILL_RUNNING: &str = "still running:";

/// How an app reply's error starts when the app ran nothing for the request (the user declined it,
/// or its agent chat turn ended). A caller must not say the request may have run.
pub const NOT_RUN: &str = "not run:";

/// The event a subscribed connection is sent when the tools of the apps docked in the app changed
/// (`mcp.docked.tools` lists them): an app docked, left, or changed its tools.
pub const DOCKED_TOOLS_CHANGED: &str = "mcp.docked_tools.changed";
