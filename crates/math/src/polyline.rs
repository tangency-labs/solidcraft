//! A point against a segment in the plane, and the stretches of a polyline between its corners
//! ([`smooth_runs`]): main's `cad_geom::polyline`; the points along a polyline by length are the
//! kernel's, `solidcraft_kernel::point_path`.

use solidcraft_values::{Vec2, Vec3};

use crate::det::DetMath;
use crate::vec::{Vec2Geom, Vec3Geom};

/// The stretches of `line` between its corners: where it turns by more than `turn` (radians) from
/// one piece to the next, one stretch ends and the next starts at that point. Points on top of the
/// one before them are left out, and so is a stretch of fewer than two points. A curve known only
/// as points is smooth between its corners, and a spline through all of them would round those off.
#[must_use]
pub fn smooth_runs(line: &[Vec3], turn: f64) -> Vec<Vec<Vec3>> {
    let least = turn.det_cos();
    let mut runs: Vec<Vec<Vec3>> = Vec::new();
    let mut run: Vec<Vec3> = Vec::new();
    let mut way: Option<Vec3> = None;
    for &p in line {
        let Some(&last) = run.last() else {
            run.push(p);
            continue;
        };
        let Some(next) = (p - last).normalized() else {
            continue;
        };
        if way.is_some_and(|way| way.dot(next) < least) {
            runs.push(std::mem::replace(&mut run, vec![last]));
        }
        run.push(p);
        way = Some(next);
    }
    if run.len() > 1 {
        runs.push(run);
    }
    runs
}

/// The distance from `p` to the segment from `a` to `b`.
#[must_use]
pub fn point_segment_distance(p: Vec2, a: Vec2, b: Vec2) -> f64 {
    let ab = b - a;
    let l2 = ab.len2();
    let t = if l2 > 0.0 { ((p - a).dot(ab) / l2).clamp(0.0, 1.0) } else { 0.0 };
    (p - (a + ab * t)).len()
}

/// 1 when `p` is on the left of the segment from `a` to `b` or in line with it, else -1.
#[must_use]
pub fn segment_side(p: Vec2, a: Vec2, b: Vec2) -> f64 {
    if (b - a).cross(p - a) >= 0.0 { 1.0 } else { -1.0 }
}

#[cfg(test)]
mod tests {
    use super::smooth_runs;
    use crate::det::DetMath;
    use solidcraft_values::Vec3;

    /// #40200: a polyline of samples along an arc is one stretch, and one that turns a square
    /// corner is two that meet there. A point given twice is no corner, and points in one place are
    /// no stretch.
    #[test]
    fn a_polyline_breaks_at_its_corners_only() {
        let arc: Vec<Vec3> = (0..=18)
            .map(|i| {
                let t = f64::from(i) * 5.0_f64.to_radians();
                Vec3::new(10.0 * t.det_cos(), 10.0 * t.det_sin(), 0.0)
            })
            .collect();
        let turn = 30.0_f64.to_radians();
        assert_eq!(smooth_runs(&arc, turn), std::slice::from_ref(&arc));
        let corner = arc.last().copied().unwrap();
        let end = corner + Vec3::Z * 5.0;
        let mut bent = arc.clone();
        bent.extend([corner, end]);
        assert_eq!(smooth_runs(&bent, turn), [arc, vec![corner, end]]);
        assert!(smooth_runs(&[end, end], turn).is_empty());
    }
}
