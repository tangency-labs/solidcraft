//! Geometry on already-captured triangle coordinates, without mesh, body or
//! renderer state. Keep packed binary32 and captured binary64 arithmetic
//! separate: accepting a new packed winding needs agreement between them.

use crate::vec_geom::Vec3Geom as _;
use cad_values::Vec3;

/// Twice the triangle area and its signed six-volume contribution about the
/// supplied origin. Translating the volume reference does not change a closed
/// oriented shell's total, but a nearby origin reduces cancellation.
#[must_use]
pub fn area_and_signed_volume6([a, b, c]: [Vec3; 3], origin: Vec3) -> (f64, f64) {
    (
        (b - a).cross(c - a).len(),
        (a - origin).dot((b - origin).cross(c - origin)),
    )
}

type Packed = [f32; 3];

fn sub(a: Packed, b: Packed) -> Packed {
    let [ax, ay, az] = a;
    let [bx, by, bz] = b;
    [ax - bx, ay - by, az - bz]
}

fn cross(a: Packed, b: Packed) -> Packed {
    let [ax, ay, az] = a;
    let [bx, by, bz] = b;
    [ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx]
}

fn dot(a: Packed, b: Packed) -> f32 {
    a.into_iter().zip(b).map(|(a, b)| a * b).sum()
}

/// Recover a packed triangle whose initial binary32 edge subtraction lost its
/// area, by trying only the other two cyclic corner orders. Returns the corner
/// permutation and its oriented, unnormalized packed normal, or refuses if
/// neither order agrees with its binary64 capture. Never changes positions or
/// fabricates area for a pair of collapsed stored vertices.
#[must_use]
pub fn stable_packed_winding(
    packed: [Packed; 3],
    [a64, b64, c64]: [Vec3; 3],
) -> Option<([usize; 3], Packed)> {
    let cross64 = (b64 - a64).cross(c64 - a64);
    let area_sq = cross64.dot(cross64);
    if !area_sq.is_finite() || area_sq <= 1e-20 {
        return None;
    }
    let mut best = None;
    let mut max_error_sq = area_sq / 64.0; // 12.5% relative vector error, not a feature-size claim.
    let [a, b, c] = packed;
    for (order, [p0, p1, p2]) in [([1, 2, 0], [b, c, a]), ([2, 0, 1], [c, a, b])] {
        let normal = cross(sub(p1, p0), sub(p2, p0));
        if dot(normal, normal) <= 1e-20 {
            continue;
        }
        let diff = Vec3::new(
            f64::from(normal[0]),
            f64::from(normal[1]),
            f64::from(normal[2]),
        ) - cross64;
        let error = diff.dot(diff);
        if error < max_error_sq {
            max_error_sq = error;
            best = Some((order, normal));
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    fn widen(p: Packed) -> Vec3 {
        Vec3::new(f64::from(p[0]), f64::from(p[1]), f64::from(p[2]))
    }

    #[test]
    fn shell_contribution_respects_winding_and_keeps_area() {
        let points = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]].map(widen);
        let origin = widen([0.; 3]);
        let (area, volume) = area_and_signed_volume6(points, origin);
        assert_eq!(area.to_bits(), crate::det::sqrt(3.).to_bits());
        assert_eq!(volume.to_bits(), 1_f64.to_bits());
        let (reversed_area, reversed_volume) =
            area_and_signed_volume6([points[1], points[0], points[2]], origin);
        assert_eq!(reversed_area.to_bits(), area.to_bits());
        assert_eq!(reversed_volume.to_bits(), (-1_f64).to_bits());
    }

    #[test]
    fn far_corner_subtraction_recovers_only_a_valid_cyclic_winding() {
        let points = [[100., 100., 0.], [1., 1., 0.], [1. + f32::EPSILON, 1., 0.]];
        assert_eq!(
            cross(sub(points[1], points[0]), sub(points[2], points[0])),
            [0.; 3]
        );
        let (order, normal) = stable_packed_winding(points, points.map(widen)).unwrap();
        assert_eq!(order, [1, 2, 0]);
        assert_eq!(normal[2].to_bits(), (99. * f32::EPSILON).to_bits());
        let collapsed = [points[0], points[1], points[1]];
        assert!(stable_packed_winding(collapsed, points.map(widen)).is_none());
    }
}
