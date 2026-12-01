//! Revolve-to-plane sweep angle and the sweep end-cap test.
//!
//! Geometry lives in solidcore. This module only forwards [`solidcore_ops::revolve_plane`],
//! because the document may call the kernel and not solidcore-ops.

pub use solidcore_ops::revolve_plane::{Fallback, SweepToPlane};

/// Where the outer loop of `region` on `sketch`, revolved about the axis through
/// `axis_origin` along `axis_dir`, first meets the plane through `target_origin` with unit
/// normal `target_normal`.
#[must_use]
pub fn sweep_to_plane(
    sketch: &solidcore_record::Plane,
    axis_origin: solidcore_record::Vec2,
    axis_dir: solidcore_record::Vec2,
    region: &solidcore_record::Region2,
    target_origin: solidcore_record::Vec3,
    target_normal: solidcore_record::Vec3,
) -> SweepToPlane {
    solidcore_ops::revolve_plane::sweep_to_plane(
        sketch,
        axis_origin,
        axis_dir,
        region,
        target_origin,
        target_normal,
    )
}
