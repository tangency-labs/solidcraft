//! Where points fall along a line segment: the cut parameters of a profile edge that other edges
//! run along (touching profiles are joined by cutting each edge where its neighbours start and end).

/// The parameters (0 to 1 along `a` to `b`, ascending, two within `tol` of each other counted
/// once) of the `points` that lie on the segment, at least `tol` from either end and within `tol`
/// of its line. A segment no longer than `tol`, or a number that is not finite, has none.
#[must_use]
pub fn points_along_segment(a: [f64; 2], b: [f64; 2], points: &[[f64; 2]], tol: f64) -> Vec<f64> {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len = crate::math::det::hypot(dx, dy);
    let mut ts: Vec<f64> = Vec::new();
    if len.is_finite() && tol.is_finite() && len > tol {
        for v in points {
            let (vx, vy) = (v[0] - a[0], v[1] - a[1]);
            let t = (vx * dx + vy * dy) / (len * len);
            if t * len > tol && (1.0 - t) * len > tol && (vx * dy - vy * dx).abs() <= tol * len {
                ts.push(t);
            }
        }
    }
    solidcore_kernel::sort::f64_total(&mut ts);
    ts.dedup_by(|x, y| (*x - *y).abs() * len <= tol);
    ts
}

/// The endpoints of an opposing segment projected onto its support.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OpposedSegmentSplits {
    /// The projected mate for each endpoint.
    pub feet: [[f64; 2]; 2],
    /// The parameter of each cut, when it belongs to the support's interior.
    pub cuts: [Option<f64>; 2],
}

/// Where both ends of an oppositely directed segment meet a support segment within `tol`.
/// Returns the two projected points and the parameters of cuts at least `tol` from either
/// support endpoint and each existing cut. A pair that does not call for a split returns `None`.
#[must_use]
pub fn opposed_segment_splits(
    [a, b]: [[f64; 2]; 2],
    mate: [[f64; 2]; 2],
    existing: &[f64],
    tol: f64,
) -> Option<OpposedSegmentSplits> {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len = crate::math::det::hypot(dx, dy);
    let len2 = dx * dx + dy * dy;
    let [p, q] = mate;
    let orientation = (q[0] - p[0]) * dx + (q[1] - p[1]) * dy;
    if !(tol > 0.0 && tol.is_finite() && len > tol && len2.is_finite() && orientation < 0.0) {
        return None;
    }
    let parameters = mate.map(|p| ((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2);
    let feet = parameters.map(|t| [a[0] + dx * t.clamp(0.0, 1.0), a[1] + dy * t.clamp(0.0, 1.0)]);
    let meets = mate
        .into_iter()
        .zip(feet)
        .all(|(p, foot)| crate::math::det::hypot(p[0] - foot[0], p[1] - foot[1]) < tol);
    let mut previous = None;
    let cuts = parameters.map(|t| {
        if t * len > tol
            && (1.0 - t) * len > tol
            && existing
                .iter()
                .chain(&previous)
                .all(|old| (*old - t).abs() * len >= tol)
        {
            previous = Some(t);
            Some(t)
        } else {
            None
        }
    });
    (meets && cuts.iter().any(Option::is_some)).then_some(OpposedSegmentSplits { feet, cuts })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn points_on_the_segment_are_cut_once_and_the_ends_and_off_line_points_are_not() {
        let (a, b) = ([0.0, 0.0], [10.0, 0.0]);
        let pts = [
            [0.0, 0.0],
            [10.0, 0.0],
            [4.0, 0.0],
            [4.0, 0.0],
            [7.0, 0.5],
            [12.0, 0.0],
        ];
        assert_eq!(points_along_segment(a, b, &pts, 1e-6), vec![0.4]);
        assert!(points_along_segment(a, a, &pts, 1e-6).is_empty());
    }

    #[test]
    fn an_opposed_mate_splits_only_interior_ends_on_its_support() {
        let support = [[0.0, 0.0], [10.0, 0.0]];
        let tolerance = 1e-6;
        let mate = [[10.0, 0.5e-6], [4.0, 0.5e-6]];
        assert_eq!(
            opposed_segment_splits(support, mate, &[], tolerance),
            Some(OpposedSegmentSplits {
                feet: [[10.0, 0.0], [4.0, 0.0]],
                cuts: [None, Some(0.4)],
            })
        );
        assert!(opposed_segment_splits(support, mate, &[0.4], tolerance).is_none());
        assert!(opposed_segment_splits(support, [mate[1], mate[0]], &[], tolerance).is_none());
        assert!(
            opposed_segment_splits(support, [[11.0, 0.0], [4.0, 0.0]], &[], tolerance).is_none()
        );
        assert!(
            opposed_segment_splits(support, [[10.0, 1.5e-6], [4.0, 0.0]], &[], tolerance).is_none()
        );
    }
}
