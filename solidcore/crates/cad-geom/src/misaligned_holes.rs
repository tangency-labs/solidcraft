//! How far a hole's axis has to move sideways when two parts are held by concentric holes that are
//! spaced a little differently. One pair of holes is exact; the first other pair whose holes lie
//! off that axis sets the turn about it; every pair's offset is what that turn leaves.

use crate::prelude::*;
use cad_values::Vec3;

/// A hole's axis: a point on it and its unit direction.
pub type HoleAxis = (Vec3, Vec3);

/// The offset one pair of holes needs, as its lengths along `axes` (unit directions square to it),
/// and its whole length.
///
/// `exact_a` and `exact_b` are the exact pair's axes on parts a and b; `reversed` turns part b's
/// direction round, for axes that face each other once joined. `others` holds a point on the axis
/// of each other pair, on part a and on part b, in order. `own` is the pair asked about in
/// `others`, or `None` for the exact pair. With `share`, the exact pair and the one that sets the
/// turn each take half of the difference in their spacing.
///
/// `None` when no other pair lies more than `tolerance` off the exact axis on both parts, or `own`
/// is not in `others`.
#[must_use]
pub fn hole_offset(
    exact_a: HoleAxis,
    exact_b: HoleAxis,
    reversed: bool,
    others: &[(Vec3, Vec3)],
    own: Option<usize>,
    share: bool,
    axes: [Vec3; 2],
    tolerance: f64,
) -> Option<([f64; 2], f64)> {
    let (n_a, n_b) = (
        exact_a.1,
        if reversed {
            exact_b.1 * -1.0
        } else {
            exact_b.1
        },
    );
    // From the exact pair's axis to another's, square to it.
    let radial = |p: Vec3, (at, z): HoleAxis| {
        let d = p - at;
        d - z * d.dot(z)
    };
    let apart = |&(a, b): &(Vec3, Vec3)| (radial(a, exact_a), radial(b, exact_b));
    let (clock_a, clock_b) = others
        .iter()
        .map(apart)
        .find(|(a, b)| a.length() > tolerance && b.length() > tolerance)?;
    let (len_a, len_b) = (clock_a.length(), clock_b.length());
    let (u_a, u_b) = (clock_a * (1.0 / len_a), clock_b * (1.0 / len_b));
    let mut d = if share {
        u_a * ((len_a - len_b) / 2.0)
    } else {
        Vec3::new(0.0, 0.0, 0.0)
    };
    if let Some(i) = own {
        let (v_a, v_b) = apart(others.get(i)?);
        // Part b's hole as part a sees it once the parts are turned onto each other.
        let turned = u_a * v_b.dot(u_b) + n_a.cross(u_a) * v_b.dot(n_b.cross(u_b));
        d = d + turned - v_a;
    }
    Some(([d.dot(axes[0]), d.dot(axes[1])], d.length()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const Z: Vec3 = Vec3::new(0.0, 0.0, 1.0);
    const AXES: [Vec3; 2] = [Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0)];
    const O: Vec3 = Vec3::new(0.0, 0.0, 0.0);

    fn offset(others: &[(Vec3, Vec3)], own: Option<usize>, share: bool) -> Option<([f64; 2], f64)> {
        hole_offset((O, Z), (O, Z), false, others, own, share, AXES, 1e-4)
    }

    #[test]
    fn the_second_pair_takes_the_difference_in_spacing_or_shares_it() {
        let holes = [(Vec3::new(50.0, 0.0, 0.0), Vec3::new(50.02, 0.0, 5.0))];
        let (xy, len) = offset(&holes, Some(0), false).unwrap();
        assert!((xy[0] - 0.02).abs() < 1e-9 && xy[1].abs() < 1e-9 && (len - 0.02).abs() < 1e-9);
        let (xy, _) = offset(&holes, None, true).unwrap();
        assert!((xy[0] + 0.01).abs() < 1e-9);
    }

    #[test]
    fn a_pair_on_the_exact_axis_does_not_set_the_turn() {
        let holes = [
            (Vec3::new(0.0, 0.0, 10.0), Vec3::new(0.0, 0.0, 10.0)),
            (Vec3::new(50.0, 0.0, 0.0), Vec3::new(50.02, 0.0, 0.0)),
        ];
        let (xy, _) = offset(&holes, Some(1), false).unwrap();
        assert!((xy[0] - 0.02).abs() < 1e-9);
        assert_eq!(offset(&holes[..1], Some(0), false), None);
    }
}
