//! solidcore's mesh fitting: a closed, manifold triangle mesh rebuilt as a solid of certified
//! planes and circular cylinders, or of its own planar facets when no analytic fit is certified.
//! It sits above `solidcore-kernel`; the `solidcore` facade re-exports [`mesh_reconstruction`].
//!
//! Not upstream: SolidCraft's Convert Mesh builder (crates/feature-mesh-fit), moved into the
//! kernel so the application computes no geometry (docs/layers.md §3).
#![forbid(unsafe_code)]

pub mod mesh_reconstruction;
