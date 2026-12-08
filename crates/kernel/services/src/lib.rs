//! Kernel adapter services used by the geometry foundation. These operate on portable
//! values and have no dependency on SolidCraft bodies or the operation router.
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub use solidcore_ops::eval_surface;
pub use solidcore_ops::form_cage;
pub use solidcore_ops::form_curves;
pub use solidcore_ops::form_fill;
pub use solidcore_ops::form_match;
pub use solidcore_ops::form_pipe;
pub use solidcore_ops::form_subdivision;
pub use solidcore_ops::forms_view_queries;
pub use solidcore_ops::ordered_solve;
/// Display levels of detail for triangle meshes (solidcore-tess's simplification; geom re-exports
/// it as `simplify`, docs/design/kernel-layer.md §12 step 6).
pub use solidcore_tess::simplify;

/// The record's geometry evaluated (moved from solidcraft-geom, docs/design/kernel-layer.md §12 step 6).
pub mod brep;
/// The plan evaluator's glue in `cad_values` (moved from solidcraft-geom's `tess`).
pub mod plan_glue;
