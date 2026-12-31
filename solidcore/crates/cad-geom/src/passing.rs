//! How two straight members pass each other: whether they meet or pass beside one another, and
//! whether they do so where their lines cross.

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

/// Whether the line from `p` along `d` lies within the width of its own member, seen in the plane it
/// shares with `other`: one placed off its line does not cross others where the lines do. The section
/// is given by its corners, placed anywhere along the member. True for parallel directions.
#[must_use]
pub fn within_width((p, d): (Vec3, Vec3), section: &[Vec3], other: Vec3, tol: f64) -> bool {
    let Some(w) = d.cross(other).cross(d).normalized() else {
        return true;
    };
    let at = |q: &Vec3| (*q - p).dot(w);
    section.iter().any(|q| at(q) <= tol) && section.iter().any(|q| at(q) >= -tol)
}

/// Whether a member along `a` that ends at `end` comes wholly out of the far side of the one along `b`,
/// having crossed it at `at`: level with that side, or with part of its end still inside, it does not.
/// Each section is given by its corners, `a`'s at its end, `b`'s anywhere along it. True for parallel
/// directions.
#[must_use]
pub fn comes_out(
    (a, end): (Vec3, &[Vec3]),
    (b, b_section): (Vec3, &[Vec3]),
    at: Vec3,
    tol: f64,
) -> bool {
    // Square to `b` in the plane of the two, the way `a` runs.
    let Some(w) = b.cross(a).cross(b).normalized() else {
        return true;
    };
    let far = |q: &Vec3| (*q - at).dot(w);
    let side = b_section.iter().map(far).fold(f64::NEG_INFINITY, f64::max);
    end.iter().map(far).fold(f64::INFINITY, f64::min) > side + tol
}

/// How far a member's section, given by its corners, reaches from the line it runs along, from `p`
/// along `d`: 0 for a line with no direction.
#[must_use]
pub fn stands_off((p, d): (Vec3, Vec3), section: &[Vec3]) -> f64 {
    let Some(d) = d.normalized() else { return 0.0 };
    section
        .iter()
        .map(|q| (*q - p).cross(d).len())
        .fold(0.0, f64::max)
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
    fn a_member_placed_off_its_line_does_not_hold_it() {
        let holds = |x: f64, other: Vec3| {
            let section = square(Vec3::new(x, 0.0, 70.0), Vec3::X, Vec3::Z);
            within_width((Vec3::ZERO, Vec3::Y), &section, other, 1e-6)
        };
        assert!(holds(0.0, Vec3::X), "however high it stands");
        assert!(holds(20.0, Vec3::X), "its side on the line");
        assert!(!holds(21.0, Vec3::X));
        assert!(!holds(-21.0, Vec3::new(1.0, 1.0, 0.0)));
        assert!(holds(21.0, Vec3::Y), "parallel");
    }

    #[test]
    fn a_member_comes_out_only_past_the_whole_far_side() {
        let b = square(Vec3::new(300.0, 0.0, 0.0), Vec3::Y, Vec3::Z);
        let out = |a: Vec3, past: f64| {
            let u = a.cross(Vec3::Z);
            comes_out(
                (a, &square(a * past, u, Vec3::Z)),
                (Vec3::X, &b),
                Vec3::ZERO,
                1e-6,
            )
        };
        for (past, want) in [(10.0, false), (20.0, false), (20.1, true)] {
            assert_eq!(out(Vec3::Y, past), want, "{past}");
            assert_eq!(out(-Vec3::Y, past), want, "{past}, the other way");
        }
        // At 45° its near corner is out once its line is 20 past the point it leaves the side at.
        let slant = Vec3::new(1.0, 1.0, 0.0).normalized().unwrap();
        let level = 20.0 * 2.0_f64.sqrt() + 20.0;
        assert!(!out(slant, level - 0.1) && out(slant, level + 0.1));
        assert!(out(Vec3::X, 1.0), "parallel");
    }

    #[test]
    fn a_section_stands_off_its_line_by_its_farthest_corner() {
        let section = square(Vec3::new(10.0, 500.0, 20.0), Vec3::X, Vec3::Z);
        assert_eq!(stands_off((Vec3::ZERO, Vec3::Y * 7.0), &section), 50.0);
        assert_eq!(stands_off((Vec3::ZERO, Vec3::ZERO), &section), 0.0);
    }
}
