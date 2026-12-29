//! Kernel adapter services used by the geometry foundation. These operate on portable
//! values and have no dependency on SolidCraft bodies or the operation router.
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub use solidcore_ops::eval_surface;
pub use solidcore_ops::form_cage;
pub use solidcore_ops::form_clearance;
pub use solidcore_ops::form_curves;
pub use solidcore_ops::form_fill;
pub use solidcore_ops::form_match;
pub use solidcore_ops::form_subdivision;
pub use solidcore_ops::form_symmetry;
pub use solidcore_ops::forms_view_queries;
pub use solidcore_ops::ordered_solve;
/// The result rules this thread builds by, for the adapters below the kernel interface.
pub use solidcraft_kernel_api::result_rules;

/// The record's geometry evaluated (moved from solidcraft-geom, docs/design/kernel-layer.md §12 step 6).
pub mod brep;
/// The plan evaluator's glue in `cad_values` (moved from solidcraft-geom's `tess`).
pub mod plan_glue;
