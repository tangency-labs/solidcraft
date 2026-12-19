//! The router's planar fills ([`solidcraft_kernel_api::tessellate::Tessellate`]), as
//! `solidcraft_kernel::tessellate`: closed planar loops, or the union of planar regions, filled
//! with triangles.
// The stub build answers without reading the arguments.
#![cfg_attr(not(feature = "solidcore"), allow(unused_variables))]

use solidcraft_kernel_api::OpKind;
#[cfg(feature = "solidcore")]
use solidcraft_kernel_api::tessellate::Tessellate;

pub use solidcraft_kernel_api::tessellate::{PlanarFill, TessRefused};

#[cfg(not(feature = "solidcore"))]
use crate::stub::NO_KERNEL;
use crate::{Which, which};
#[cfg(feature = "solidcore")]
use solidcraft_kernel_solidcore::backend::Solidcore;

/// Closed planar boundary loops filled, their holes kept: the first loop is the outer boundary,
/// the rest are holes.
///
/// # Errors
/// The kernel's refusal, in its words.
pub fn triangulate_planar(loops: &[Vec<[f64; 2]>]) -> Result<PlanarFill, TessRefused> {
    match which(OpKind::Tessellate) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.triangulate_planar(loops),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(TessRefused(NO_KERNEL.into())),
    }
}

/// The union of planar regions filled, their holes kept: each region is its loops (the largest
/// its outline, the rest its holes); regions that overlap or abut come back as one surface.
///
/// # Errors
/// The kernel's refusal, in its words.
pub fn triangulate_union(regions: &[Vec<Vec<[f64; 2]>>]) -> Result<PlanarFill, TessRefused> {
    match which(OpKind::Tessellate) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.triangulate_union(regions),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(TessRefused(NO_KERNEL.into())),
    }
}

/// Thin a display mesh within the requested relative tolerances.
pub fn thin_mesh_to_fit(
    mesh: &solidcraft_kernel_api::Mesh,
    max_triangles: usize,
    fractions: &[f64],
    planar: &dyn Fn(u32) -> Option<bool>,
    accept: &dyn Fn(&solidcraft_kernel_api::Mesh) -> bool,
) -> Option<solidcraft_kernel_api::Mesh> {
    match which(OpKind::Tessellate) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.thin_mesh_to_fit(mesh, max_triangles, fractions, planar, accept),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}
