//! The router's evaluation of a record surface at a parameter
//! ([`solidcraft_kernel_api::Queries::surface_at`]), as `solidcraft_kernel::evaluate`: a feature
//! that builds faces on a surface's form reads its points here, in every build. A curve's points
//! are [`crate::curves::curve_at`].
// The stub build answers without reading the arguments.
#![cfg_attr(not(feature = "solidcore"), allow(unused_variables))]

use solidcraft_kernel_api::OpKind;
#[cfg(feature = "solidcore")]
use solidcraft_kernel_api::Queries;
pub use solidcraft_kernel_api::query::QueryRefused;
use solidcraft_kernel_api::record::Vec3;
use solidcraft_kernel_api::record::brep::Surface;

#[cfg(not(feature = "solidcore"))]
use crate::stub::NO_KERNEL;
use crate::{Which, which};
#[cfg(feature = "solidcore")]
use solidcraft_kernel_solidcore::backend::Solidcore;

/// The point of `surface` at the parameters `uv`; `None` where it has none there (see
/// [`solidcraft_kernel_api::Queries::surface_at`]).
///
/// # Errors
/// [`QueryRefused`]: a record the kernel cannot evaluate; always in the stub build.
pub fn surface_at(surface: &Surface, uv: [f64; 2]) -> Result<Option<Vec3>, QueryRefused> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.surface_at(surface, uv),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(QueryRefused(NO_KERNEL.into())),
    }
}
