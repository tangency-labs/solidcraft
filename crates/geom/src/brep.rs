//! The kernel's side of the portable B-rep record ([`solidcore_record::brep`]): what computes
//! from its coordinates. Evaluation ([`eval`]), exact NURBS forms of analytic geometry
//! ([`form`]), pcurves ([`pcurve`]), the record's geometric checks ([`check`]: frames, planes,
//! placements; [`geometry`]: that the geometry agrees with the topology), what its labels mean
//! in their own parameters ([`label`]) and splitting edges ([`split_edges`]). Rigid and affine
//! motions of a record are the kernel adapter's (`solidcraft_kernel`). The record itself is data: see SolidCraft's docs/native-brep.md.

/// Evaluation, exact forms and normal sections of the record's geometry: the kernel services' own
/// (`solidcraft_kernel_services::brep`), under their old paths.
pub use solidcraft_kernel_services::brep::{eval, form, normal_section};
mod split;
pub use split::split_edges;
