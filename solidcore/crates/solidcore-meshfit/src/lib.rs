//! Open meshes from height samples, and closed, manifold triangle meshes rebuilt as solids of
//! certified planes and circular cylinders, or of their own facets when no analytic fit is certified.
//! It sits above `solidcore-kernel`; the `solidcore` facade re-exports both modules.
//!
//! Not upstream: SolidCraft's Convert Mesh builder (crates/feature-mesh-fit), moved into the
//! kernel so the application computes no geometry (docs/layers.md §3).
#![forbid(unsafe_code)]

pub mod mesh_reconstruction;
pub mod scan_mesh;
