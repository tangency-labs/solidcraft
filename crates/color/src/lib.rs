//! Colour rules and data shared by every crate: the sRGB transfer function ([`srgb`]), colours as `#rrggbb` text
//! ([`hex`]), the surface analysis palette ([`AnalysisColors`]) and a drawing sheet's line colours ([`SheetLines`]).
//! No app types and no dependencies, so the renderer, the document, the paper writers and the theme all read the same
//! rule and the same colours.
// Display only: drawing, colour and interaction maths that never reaches a design, so the
// platform's libm is fine here (the workspace bans it elsewhere, #13866).
#![allow(clippy::disallowed_methods)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

mod analysis;
pub mod hex;
mod identification;
mod kernel_kinds;
mod sheet_lines;
pub mod srgb;

pub use analysis::AnalysisColors;
pub use identification::PALETTE as IDENTIFICATION_PALETTE;
pub use kernel_kinds::KernelKindColors;
pub use sheet_lines::SheetLines;

/// Shared compile-time input: `crates/color/inputs/palette.toml`.
pub const ICON_PALETTE: &str = include_str!("../inputs/palette.toml");
/// Path for file-based readers of `crates/color/inputs/palette.toml`.
pub const ICON_PALETTE_PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/inputs/palette.toml");
