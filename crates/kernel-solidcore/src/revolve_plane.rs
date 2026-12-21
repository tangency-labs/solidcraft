//! Revolve-to-plane sweep angle and the sweep end-cap test.
//!
//! Geometry lives in solidcore. This module only forwards [`solidcore_ops::revolve_plane`],
//! because the document may call the kernel and not solidcore-ops. Its answer is kernel-api's
//! value ([`solidcraft_kernel_api::op_values::SweepToPlane`]), so the stub build names it too.

pub use solidcraft_kernel_api::op_values::{Extremum, Fallback, SweepToPlane};

use solidcore_ops::revolve_plane as ops;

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
    decision(ops::sweep_to_plane(sketch, axis_origin, axis_dir, region, target_origin, target_normal))
}

fn extremum(end: ops::Extremum) -> Extremum {
    Extremum { radians: end.radians, start_positive: end.start_positive }
}

fn fallback(fallback: ops::Fallback) -> Fallback {
    match fallback {
        ops::Fallback::Extremum(end) => Fallback::Extremum(extremum(end)),
        ops::Fallback::TooClose => Fallback::TooClose,
        ops::Fallback::ProfileInPlane => Fallback::ProfileInPlane,
        ops::Fallback::OutOfReach => Fallback::OutOfReach,
    }
}

fn decision(decision: ops::SweepToPlane) -> SweepToPlane {
    match decision {
        ops::SweepToPlane::ThroughAxis { attempts, fallback: rest } => SweepToPlane::ThroughAxis { attempts, fallback: fallback(rest) },
        ops::SweepToPlane::Extremum(end) => SweepToPlane::Extremum(extremum(end)),
        ops::SweepToPlane::OnAxis => SweepToPlane::OnAxis,
        ops::SweepToPlane::ProfileInPlane => SweepToPlane::ProfileInPlane,
        ops::SweepToPlane::TooClose => SweepToPlane::TooClose,
        ops::SweepToPlane::OutOfReach => SweepToPlane::OutOfReach,
        ops::SweepToPlane::Invalid => SweepToPlane::Invalid,
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::FRAC_PI_2;

    use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};

    use super::*;

    /// The square (2, 0)-(4, 2) on the front sketch (XZ), revolved about world +Z (sketch
    /// direction (0, -1) through the sketch origin): positive turns carry +X toward +Y.
    fn square() -> Region2 {
        let p = |x: f64, y: f64| Vec2::new(x, y);
        let corners = [p(2.0, 0.0), p(4.0, 0.0), p(4.0, 2.0), p(2.0, 2.0)];
        let segs = (0..4).map(|i| Seg2::Line { a: corners[i], b: corners[(i + 1) % 4] }).collect();
        Region2 { outer: Loop2 { segs }, holes: Vec::new() }
    }

    fn ask(axis_dir: Vec2, target_origin: Vec3, target_normal: Vec3) -> (SweepToPlane, String) {
        let at = (&Plane::XZ, Vec2::new(0.0, 0.0), axis_dir, &square(), target_origin, target_normal);
        let ours = sweep_to_plane(at.0, at.1, at.2, at.3, at.4, at.5);
        // The same names, fields and order on both sides, so the debug text matches exactly
        // when every variant and number is carried over.
        let theirs = format!("{:?}", ops::sweep_to_plane(at.0, at.1, at.2, at.3, at.4, at.5));
        (ours, theirs)
    }

    /// The adapter answers what solidcore-ops answers, in kernel-api's values: no axis is
    /// Invalid; the plane y = 3 (off the axis) stops the square at the extremum of its signed
    /// distance r·sin(θ) − 3, a quarter turn round; the plane x = 0 (through the axis) gives the
    /// two half-turn attempts.
    #[test]
    fn sweep_to_plane_carries_every_answer_over() {
        let (none, theirs) = ask(Vec2::new(0.0, 0.0), Vec3::new(0.0, 3.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
        assert_eq!(none, SweepToPlane::Invalid);
        assert_eq!(format!("{none:?}"), theirs);

        let (off_axis, theirs) = ask(Vec2::new(0.0, -1.0), Vec3::new(0.0, 3.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
        let SweepToPlane::Extremum(end) = off_axis else { panic!("an extremum, got {off_axis:?}") };
        assert!((end.radians - FRAC_PI_2).abs() < 1e-9, "{end:?}");
        assert!(!end.start_positive, "the square starts on y = 0, below the plane y = 3");
        assert_eq!(format!("{off_axis:?}"), theirs);

        let (through, theirs) = ask(Vec2::new(0.0, -1.0), Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0));
        assert!(matches!(through, SweepToPlane::ThroughAxis { .. }), "{through:?}");
        assert_eq!(format!("{through:?}"), theirs);
    }
}
