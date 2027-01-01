//! The kernel's side of the portable B-rep record ([`solidcraft_kernel_api::record::brep`]) that geom keeps:
//! splitting a record's edges ([`split_edges`]). Evaluation, exact NURBS forms of analytic geometry
//! and normal sections are the kernel services' (`solidcraft_kernel_services::brep`; app crates take
//! them as `solidcraft_kernel::services::brep`, docs/design/kernel-layer.md §12 step 6). The record
//! itself is data: see SolidCraft's docs/native-brep.md.

mod split;
pub use split::split_edges;
