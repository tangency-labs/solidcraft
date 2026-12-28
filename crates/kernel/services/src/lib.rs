//! Kernel services used by the geometry foundation: scx's, under the module names SolidCraft has
//! always called them by. These operate on portable values and have no dependency on SolidCraft
//! bodies or the operation router.
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

/// What a forms service refuses (scx-forms).
pub use scx_forms::FormsError;
/// Subdivision control cages (scx-forms `cage`), and main's cage services scx does not have.
pub mod form_cage;
/// Ordered source-curve controls and rim tests (scx-forms `curves`).
pub use scx_forms::curves as form_curves;
/// Fills: Coons nets, quad caps, recharting, linkage and regularity (scx-forms `fill`).
pub use scx_forms::fill as form_fill;
/// Match samples and their control responses (scx-forms `matching`).
pub use scx_forms::matching as form_match;
/// Pipe networks (scx-forms `pipe`).
pub use scx_forms::pipe as form_pipe;
/// Subdivision limits, trims and steps (scx-forms `subdivision`).
pub use scx_forms::subdivision as form_subdivision;
/// View queries for the forms workspace (scx-forms `view_queries`).
pub use scx_forms::view_queries as forms_view_queries;
/// The Forms fits that hold boundary tangents (the shared tangent plane at a star point).
pub mod form_fit;
/// A Form sheet's controls offset so that its limit surface is (main's #40710; scx has none).
pub mod form_offset;
/// Forms Pull's landing and offset proof: main's interface, unported (scx has no Pull maths).
pub mod form_pull;
/// Display levels of detail for triangle meshes (scx-mesh `levels`).
pub mod mesh_levels;
/// Ordered banded and block solves (scx-num).
pub use scx_num::ordered_solve;
/// Exact spline restrictions (scx-nurbs-surface).
pub use scx_nurbs_surface::parameter_line;
/// Continuous bounds on paired rational rims (scx-nurbs-surface `rim_coincidence`).
pub use scx_nurbs_surface::rim_coincidence as rational_rim;
