//! Clipping a ray against the half-spaces of a section.

use crate::vec_geom::Vec3Geom as _;
use cad_values::Vec3;

/// The open interval of depths retained by all planes, and the index of its entry plane.
/// Each pair gives a normal and the remaining signed distance along that normal at the ray
/// origin. Depths may be negative. Coincident entry planes keep the first plane's index.
pub fn ray_span(
    dir: Vec3,
    planes: impl IntoIterator<Item = (Vec3, f64)>,
) -> Option<([f64; 2], Option<usize>)> {
    let (mut lo, mut hi) = (f64::NEG_INFINITY, f64::INFINITY);
    let mut entry = None;
    for (i, (normal, remaining)) in planes.into_iter().enumerate() {
        let slope = normal.dot(dir);
        if slope.abs() < 1e-12 {
            if remaining < 0.0 {
                return None;
            }
        } else if slope > 0.0 {
            hi = hi.min(remaining / slope);
        } else if remaining / slope > lo {
            lo = remaining / slope;
            entry = Some(i);
        }
    }
    (lo < hi).then_some(([lo, hi], entry))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn section_ray_retains_both_limits_and_the_first_entry_plane() {
        assert_eq!(
            ray_span(Vec3::X, []),
            Some(([f64::NEG_INFINITY, f64::INFINITY], None))
        );
        // Along +x these half-spaces keep x <= 4, x >= 1 and x >= 1.
        let planes = [(Vec3::X, 4.0), (-Vec3::X, -1.0), (-Vec3::X, -1.0)];
        assert_eq!(ray_span(Vec3::X, planes), Some(([1.0, 4.0], Some(1))));
        assert_eq!(ray_span(Vec3::X, [(Vec3::X, 1.0), (-Vec3::X, -2.0)]), None);
        assert_eq!(ray_span(Vec3::X, [(Vec3::X, 1.0), (-Vec3::X, -1.0)]), None);
        assert_eq!(ray_span(Vec3::Y, [(Vec3::X, -1.0)]), None);
    }
}
