//! How two straight members pass each other: whether they meet or pass beside one another, and
//! whether one line runs on from another's end.

use crate::vec_geom::Vec3Geom;
use cad_values::Vec3;

/// Whether a member running along `a` meets one along `b`, both without end: `None` where they
/// pass beside each other (or share less than `tol`) or run parallel, else whether `b`'s covers the
/// whole side of `a`'s, within `tol`. Each section is given by its corners, placed anywhere along
/// its member.
#[must_use]
pub fn covers_side(
    (a, a_section): (Vec3, &[Vec3]),
    (b, b_section): (Vec3, &[Vec3]),
    tol: f64,
) -> Option<bool> {
    // The one direction square to both: apart along it, they never meet.
    let n = a.cross(b).normalized()?;
    let span = |ps: &[Vec3]| {
        ps.iter()
            .map(|p| p.dot(n))
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), h| {
                (lo.min(h), hi.max(h))
            })
    };
    let ((lo, hi), (over_lo, over_hi)) = (span(a_section), span(b_section));
    (hi.min(over_hi) - lo.max(over_lo) > tol).then_some(over_lo <= lo + tol && over_hi >= hi - tol)
}

/// How far the line between `p` and `q` runs on from `end` in the direction `toward`: its length
/// where one of its ends lies within `tol` of `end` and it runs that way, else `None`.
#[must_use]
pub fn runs_on(end: Vec3, toward: Vec3, (p, q): (Vec3, Vec3), tol: f64) -> Option<f64> {
    /// How far two unit directions taken as one may differ.
    const SAME_WAY: f64 = 1e-6;
    let t = toward.normalized()?;
    let from = |p: Vec3, q: Vec3| {
        p.dist(end) < tol && (q - p).normalized().is_some_and(|u| u.dist(t) < SAME_WAY)
    };
    (from(p, q) || from(q, p)).then(|| p.dist(q))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 40 mm square section at `at`, square to the axis that isn't `u` or `v`.
    fn square(at: Vec3, u: Vec3, v: Vec3) -> [Vec3; 4] {
        [(-20.0, -20.0), (20.0, -20.0), (20.0, 20.0), (-20.0, 20.0)]
            .map(|(a, b)| at + u * a + v * b)
    }

    #[test]
    fn a_member_covers_part_of_the_side_or_passes_beside_it() {
        let a = square(Vec3::ZERO, Vec3::X, Vec3::Z);
        let at = |x: f64, z: f64| {
            let b = square(Vec3::new(x, 7.0, z), Vec3::Y, Vec3::Z);
            covers_side((Vec3::Y, &a), (Vec3::X, &b), 1e-6)
        };
        assert_eq!(at(0.0, 0.0), Some(true));
        assert_eq!(at(500.0, 0.0), Some(true), "anywhere along it");
        assert_eq!(at(0.0, 30.0), Some(false));
        assert_eq!(at(0.0, 40.0), None, "touching");
        assert_eq!(at(0.0, -50.0), None);
        assert_eq!(
            covers_side((Vec3::Y, &a), (Vec3::Y, &a), 1e-6),
            None,
            "parallel"
        );
    }

    #[test]
    fn a_line_runs_on_from_the_end_it_starts_at_whichever_way_it_is_drawn() {
        let (end, far) = (Vec3::X * 100.0, Vec3::X * 300.0);
        let on = |p: Vec3, q: Vec3| runs_on(end, Vec3::X * 5.0, (p, q), 1e-3);
        assert_eq!(on(end, far), Some(200.0));
        assert_eq!(on(far, end), Some(200.0));
        assert_eq!(on(end, Vec3::ZERO), None, "back along the member itself");
        assert_eq!(on(end, end + Vec3::Y * 50.0), None);
        assert_eq!(on(end + Vec3::X, far), None);
        assert_eq!(runs_on(end, Vec3::ZERO, (end, far), 1e-3), None);
    }
}
