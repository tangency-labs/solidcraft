//! The kernel's side of the portable B-rep record ([`solidcore_record::brep`]) that geom keeps:
//! splitting a record's edges ([`split_edges`]). Evaluation, exact NURBS forms of analytic geometry
//! and normal sections are the kernel services' (`solidcraft_kernel_services::brep`; app crates take
//! them as `solidcraft_kernel::services::brep`, docs/design/kernel-layer.md §12 step 6). The record
//! itself is data: see SolidCraft's docs/native-brep.md.

/// The services' evaluation, forms and normal sections under their old paths, for the callers
/// that open pull requests still touch (they move with them; then this goes).
pub use solidcraft_kernel_services::brep::{eval, form, normal_section};
mod split;
pub use split::split_edges;
