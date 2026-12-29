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

/// Whether a member built on along `toward` from its end `section` (its corners there) runs into the
/// side of another, which runs from `c` to `d` and on past them by `past` (before `c`, after `d`),
/// `side` its section's corners placed anywhere along it: `Some(true)` where all of the member does,
/// through to the far side, `Some(false)` where part of it does, `None` where it passes the other's
/// end by, or the two are parallel.
#[must_use]
pub fn runs_into(
    (section, toward): (&[Vec3], Vec3),
    (c, d): (Vec3, Vec3),
    side: &[Vec3],
    past: (f64, f64),
    tol: f64,
) -> Option<bool> {
    let (t, u) = (toward.normalized()?, (d - c).normalized()?);
    // Square to the other member, the way this one runs.
    let w = (t - u * t.dot(u)).normalized()?;
    let (near, far) = side
        .iter()
        .map(|q| (*q - c).dot(w))
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), h| {
            (lo.min(h), hi.max(h))
        });
    let (first, last) = (-past.0, c.dist(d) + past.1);
    // What the member as a whole meets: a narrow one may lie between its corners.
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for p in section {
        // Where along the other the line on from this corner reaches its near and far sides.
        let along = |h: f64| {
            let at = *p - c;
            at.dot(u) + t.dot(u) * (h - at.dot(w)) / t.dot(w)
        };
        let (s, e) = (along(near), along(far));
        (lo, hi) = (lo.min(s).min(e), hi.max(s).max(e));
    }
    (hi > first + tol && lo < last - tol).then_some(lo >= first - tol && hi <= last + tol)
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
    fn a_member_runs_into_another_only_along_its_length() {
        let (c, d) = (Vec3::ZERO, Vec3::X * 600.0);
        let side = square(Vec3::Y * -100.0, Vec3::Y, Vec3::Z);
        let down = |x: f64, past: (f64, f64)| {
            let section = square(Vec3::X * x, Vec3::X, Vec3::Z);
            runs_into((&section, -Vec3::Y), (c, d), &side, past, 1e-6)
        };
        assert_eq!(down(300.0, (0.0, 0.0)), Some(true));
        assert_eq!(down(10.0, (0.0, 0.0)), Some(false));
        assert_eq!(down(10.0, (10.0, 0.0)), Some(true), "built on by 10");
        assert_eq!(down(-20.0, (0.0, 0.0)), None, "beside its end");
        assert_eq!(down(620.0, (0.0, 0.0)), None);
        // At 45 degrees from over its first 30 mm: past its end before it gets there.
        let slant = square(Vec3::X * 30.0, Vec3::new(0.6, -0.6, 0.0), Vec3::Z);
        let toward = Vec3::new(-1.0, -1.0, 0.0);
        assert_eq!(
            runs_into((&slant, toward), (c, d), &side, (0.0, 0.0), 1e-6),
            None
        );
        assert_eq!(
            runs_into((&slant, Vec3::X), (c, d), &side, (0.0, 0.0), 1e-6),
            None
        );
    }

    #[test]
    fn a_section_stands_off_its_line_by_its_farthest_corner() {
        let section = square(Vec3::new(10.0, 500.0, 20.0), Vec3::X, Vec3::Z);
        assert_eq!(stands_off((Vec3::ZERO, Vec3::Y * 7.0), &section), 50.0);
        assert_eq!(stands_off((Vec3::ZERO, Vec3::ZERO), &section), 0.0);
    }

    /// A member wider than the other is long meets it between its corners.
    #[test]
    fn runs_into_one_shorter_than_it_is_wide() {
        let post = square(Vec3::ZERO, Vec3::X, Vec3::Z);
        let rail = square(Vec3::new(0.0, -100.0, 0.0), Vec3::Y, Vec3::Z);
        let run = |half: f64, at: f64| {
            let line = (
                Vec3::new(at - half, 0.0, 0.0),
                Vec3::new(at + half, 0.0, 0.0),
            );
            runs_into((&post, Vec3::Y * -1.0), line, &rail, (0.0, 0.0), 1e-6)
        };
        assert_eq!(run(5.0, 0.0), Some(false));
        assert_eq!(run(30.0, 0.0), Some(true));
        assert_eq!(run(5.0, 30.0), None);
    }
}
