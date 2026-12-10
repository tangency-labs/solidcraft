//! Colour rules and data shared by every crate: the sRGB transfer function ([`srgb`]), colours as `#rrggbb` text
//! ([`hex`]) and the surface analysis palette ([`AnalysisColors`]). No app types and no dependencies, so the renderer,
//! the document and the theme all read the same rule and the same colours.
// Display only: drawing, colour and interaction maths that never reaches a design, so the
// platform's libm is fine here (the workspace bans it elsewhere, #13866).
#![allow(clippy::disallowed_methods)]

mod analysis;
pub mod hex;
mod identification;
mod kernel_kinds;
pub mod srgb;

pub use analysis::AnalysisColors;
pub use identification::PALETTE as IDENTIFICATION_PALETTE;
pub use kernel_kinds::KernelKindColors;

/// Shared compile-time input: `crates/color/inputs/palette.toml`.
pub const ICON_PALETTE: &str = include_str!("../inputs/palette.toml");
/// Path for file-based readers of `crates/color/inputs/palette.toml`.
pub const ICON_PALETTE_PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/inputs/palette.toml");
