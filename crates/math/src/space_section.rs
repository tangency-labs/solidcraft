//! Curves in space known by their points (main's `cad_geom::space_section`, whose sections are the
//! kernel's here).

use solidcraft_values::Vec3;

use crate::vec::Vec3Geom;

/// Whether `points` (a curve known only as its points) lie on the line through the first and
/// the last of them, each within 1e-9 of their span: then the chords between them are the
/// curve. Two points always do; points all in one place, or not finite, do not.
#[must_use]
pub fn points_on_one_line(points: &[Vec3]) -> bool {
    let (Some(&a), Some(&b)) = (points.first(), points.last()) else {
        return false;
    };
    let len = a.dist(b);
    if !(len > 0.0 && len.is_finite()) {
        return false;
    }
    let along = (b - a) * (1.0 / len);
    points.iter().all(|p| p.dist(a + along * (*p - a).dot(along)) <= 1e-9 * len)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A curve known only as points stands for its chords where its points lie on one line (#32026):
    /// a straight run of points and a two-point line do; a bent run, points all in one place, a
    /// point that is not a number, and no points do not.
    #[test]
    fn points_lie_on_one_line_only_where_their_chords_are_it() {
        let p = |x: f64, y: f64, z: f64| Vec3::new(x, y, z);
        assert!(points_on_one_line(&[p(0.0, 0.0, 0.0), p(1.0, 1.0, 1.0), p(2.0, 2.0, 2.0), p(5.0, 5.0, 5.0)]));
        assert!(points_on_one_line(&[p(0.0, 0.0, 0.0), p(3.0, 4.0, 0.0)]));
        assert!(!points_on_one_line(&[p(0.0, 0.0, 0.0), p(1.0, 0.1, 0.0), p(2.0, 0.0, 0.0)]));
        assert!(!points_on_one_line(&[p(1.0, 1.0, 1.0), p(1.0, 1.0, 1.0)]));
        assert!(!points_on_one_line(&[p(0.0, 0.0, 0.0), p(f64::NAN, 0.0, 0.0), p(2.0, 0.0, 0.0)]));
        assert!(!points_on_one_line(&[]));
    }
}
