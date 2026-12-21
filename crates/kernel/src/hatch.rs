//! The router's hatching ([`solidcraft_kernel_api::hatch::Hatching`]), as
//! `solidcraft_kernel::hatch`: line families clipped to a region into marks, and a pen dot.
// The stub build answers without reading the arguments.
#![cfg_attr(not(feature = "solidcore"), allow(unused_variables))]

use solidcraft_kernel_api::OpKind;
#[cfg(feature = "solidcore")]
use solidcraft_kernel_api::hatch::Hatching;
use solidcraft_kernel_api::record::profile::line_family::{Invalid, LineFamily};
use solidcraft_kernel_api::record::{Region2, Vec2};

pub use solidcraft_kernel_api::record::profile::line_family::Mark;

#[cfg(not(feature = "solidcore"))]
use crate::stub::NO_KERNEL;
use crate::{Which, which};
#[cfg(feature = "solidcore")]
use solidcraft_kernel_solidcore::backend::Solidcore;

/// The most line families one clip takes: the kernel's
/// ([`solidcraft_kernel_api::hatch::Hatching::MAX_FAMILIES`]); none in the stub build, which clips
/// no families. A function, not a constant, so a caller's check reads the same in every build.
#[must_use]
pub fn max_families() -> usize {
    match which(OpKind::Hatch) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => <Solidcore as Hatching>::MAX_FAMILIES,
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => 0,
    }
}

/// Each family's lines clipped, in turn, to `region` under one work budget, or refused without
/// partial geometry.
///
/// # Errors
/// Invalid families, more than [`max_families`], an unsupported boundary, uncertain arithmetic or
/// an exhausted budget.
pub fn clip_line_family(families: &[LineFamily], region: &Region2) -> Result<Vec<Mark>, Invalid> {
    match which(OpKind::Hatch) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.clip_line_family(families, region),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(Invalid(NO_KERNEL)),
    }
}

/// A dot's filled disk, when its pen diameter `width` is representable at `at`.
#[must_use]
pub fn dot_region(at: Vec2, width: f64) -> Option<Region2> {
    match which(OpKind::Hatch) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.dot_region(at, width),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}
