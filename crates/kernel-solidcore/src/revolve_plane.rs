//! Revolve-to-plane sweep angle and the sweep end-cap test.
//!
//! Geometry lives in solidcore. This module only forwards [`solidcore_ops::revolve_plane`],
//! because the document may call the kernel and not solidcore-ops, and answers in kernel-api's
//! values ([`solidcraft_kernel_api::op_values::SweepToPlane`]), which the stub build names too.

use solidcore_ops::revolve_plane as ops;

pub use solidcraft_kernel_api::op_values::{PlaneExtremum as Extremum, PlaneFallback as Fallback, SweepToPlane};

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
    adopt(ops::sweep_to_plane(sketch, axis_origin, axis_dir, region, target_origin, target_normal))
}

/// solidcore-ops' answer in kernel-api's words, variant for variant.
fn adopt(s: ops::SweepToPlane) -> SweepToPlane {
    match s {
        ops::SweepToPlane::ThroughAxis { attempts, fallback } => SweepToPlane::ThroughAxis { attempts, fallback: adopt_fallback(fallback) },
        ops::SweepToPlane::Extremum(e) => SweepToPlane::Extremum(extremum(e)),
        ops::SweepToPlane::OnAxis => SweepToPlane::OnAxis,
        ops::SweepToPlane::ProfileInPlane => SweepToPlane::ProfileInPlane,
        ops::SweepToPlane::TooClose => SweepToPlane::TooClose,
        ops::SweepToPlane::OutOfReach => SweepToPlane::OutOfReach,
        ops::SweepToPlane::Invalid => SweepToPlane::Invalid,
    }
}

fn adopt_fallback(f: ops::Fallback) -> Fallback {
    match f {
        ops::Fallback::Extremum(e) => Fallback::Extremum(extremum(e)),
        ops::Fallback::TooClose => Fallback::TooClose,
        ops::Fallback::ProfileInPlane => Fallback::ProfileInPlane,
        ops::Fallback::OutOfReach => Fallback::OutOfReach,
    }
}

fn extremum(e: ops::Extremum) -> Extremum {
    Extremum { radians: e.radians, start_positive: e.start_positive }
}
