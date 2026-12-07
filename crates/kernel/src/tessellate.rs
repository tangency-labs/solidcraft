//! The router's planar fills ([`solidcraft_kernel_api::tessellate::Tessellate`]), as
//! `solidcraft_kernel::tessellate`: closed planar loops, or the union of planar regions, filled
//! with triangles.

use solidcraft_kernel_api::OpKind;
use solidcraft_kernel_api::tessellate::Tessellate;

pub use solidcraft_kernel_api::tessellate::{PlanarFill, TessRefused};

use crate::{Which, which};
use solidcraft_kernel_solidcore::backend::Solidcore;

/// Closed planar boundary loops filled, their holes kept: the first loop is the outer boundary,
/// the rest are holes.
///
/// # Errors
/// The kernel's refusal, in its words.
pub fn triangulate_planar(loops: &[Vec<[f64; 2]>]) -> Result<PlanarFill, TessRefused> {
    match which(OpKind::Tessellate) {
        Which::Solidcore => Solidcore.triangulate_planar(loops),
    }
}

/// The union of planar regions filled, their holes kept: each region is its loops (the largest
/// its outline, the rest its holes); regions that overlap or abut come back as one surface.
///
/// # Errors
/// The kernel's refusal, in its words.
pub fn triangulate_union(regions: &[Vec<Vec<[f64; 2]>>]) -> Result<PlanarFill, TessRefused> {
    match which(OpKind::Tessellate) {
        Which::Solidcore => Solidcore.triangulate_union(regions),
    }
}
