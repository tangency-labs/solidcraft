//! The router's hatching ([`solidcraft_kernel_api::hatch::Hatching`]), as
//! `solidcraft_kernel::hatch`: line families clipped to a region into marks, and a pen dot.

use solidcraft_kernel_api::OpKind;
use solidcraft_kernel_api::hatch::Hatching;
use solidcraft_kernel_api::record::profile::line_family::{Invalid, LineFamily};
use solidcraft_kernel_api::record::{Region2, Vec2};

pub use solidcraft_kernel_api::record::profile::line_family::Mark;

use crate::{Which, which};
use solidcraft_kernel_solidcore::backend::Solidcore;

/// The most line families one clip takes: the kernel's. This build holds solidcore only.
pub const MAX_FAMILIES: usize = <Solidcore as Hatching>::MAX_FAMILIES;

/// Each family's lines clipped, in turn, to `region` under one work budget, or refused without
/// partial geometry.
///
/// # Errors
/// Invalid families, more than [`MAX_FAMILIES`], an unsupported boundary, uncertain arithmetic or
/// an exhausted budget.
pub fn clip_line_family(families: &[LineFamily], region: &Region2) -> Result<Vec<Mark>, Invalid> {
    match which(OpKind::Hatch) {
        Which::Solidcore => Solidcore.clip_line_family(families, region),
    }
}

/// A dot's filled disk, when its pen diameter `width` is representable at `at`.
#[must_use]
pub fn dot_region(at: Vec2, width: f64) -> Option<Region2> {
    match which(OpKind::Hatch) {
        Which::Solidcore => Solidcore.dot_region(at, width),
    }
}
