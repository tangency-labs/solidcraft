//! McMaster-Carr in SolidCraft: Insert > McMaster-Carr opens mcmaster.com in a window of the
//! system's own web view, and every 3-D STEP the user downloads there goes into the open design
//! as a part named `<part number> <description>`.
//!
//! - [`partinfo`]: a download's part number, description and name (pure).
//! - [`library`]: the parts folder and its recent list.
//! - [`protocol`]: the lines the window and the app send each other.
//! - [`launcher`]: the app's side, which starts the window as a child process (desktop only).
//! - `browser` (feature `webview`): the window itself.
//!
//! The user browses and signs in themselves: nothing is read from McMaster's pages, no request is
//! made on the user's behalf, and no credential passes through SolidCraft.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

#[cfg(all(feature = "webview", not(target_arch = "wasm32")))]
pub mod browser;
#[cfg(not(target_arch = "wasm32"))]
pub mod launcher;
pub mod library;
pub mod partinfo;
pub mod protocol;

/// The site, for the browser build (which opens it in a new tab) and the window's first page.
pub const SITE: &str = "https://www.mcmaster.com/";
