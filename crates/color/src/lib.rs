//! Colour rules and data shared by every crate: the sRGB transfer function ([`srgb`]), colours as `#rrggbb` text
//! ([`hex`]), the surface analysis palette ([`AnalysisColors`]) and a drawing sheet's line colours ([`SheetLines`]).
//! No app types and no dependencies, so the renderer, the document, the paper writers and the theme all read the same
//! rule and the same colours.

mod analysis;
pub mod hex;
mod sheet_lines;
pub mod srgb;

pub use analysis::AnalysisColors;
pub use sheet_lines::SheetLines;
