//! How sharply two faces may turn across an edge they share for the two images of that edge,
//! each moved along its own face's normal, to lie near enough to be one edge again.

use crate::det::DetMath;

/// The turns between two faces at which the two images of an edge they share lie within a
/// tolerance of each other ([`sewable_turn`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SewableTurn {
    /// Every turn up to a right angle.
    Any,
    /// Turns up to this angle, in (0, π/2).
    UpTo(f64),
    /// None: the images are farther apart than the tolerance across a gentle edge.
    Never,
}

impl SewableTurn {
    /// The turns that both allow.
    #[must_use]
    pub fn tighter(self, other: SewableTurn) -> SewableTurn {
        match (self, other) {
            (SewableTurn::Never, _) | (_, SewableTurn::Never) => SewableTurn::Never,
            (SewableTurn::UpTo(x), SewableTurn::UpTo(y)) => SewableTurn::UpTo(x.min(y)),
            (SewableTurn::Any, turn) | (turn, SewableTurn::Any) => turn,
        }
    }
}

/// The turns across a shared edge at which its images, moved by `a` along one face's normal and by
/// `z` along the other's, lie within `tol` of each other. Normals turned by θ put them
/// √((a − z)² + 4·a·z·sin²(θ/2)) apart; at one distance d that is 2·|d|·sin(θ/2), so θ goes up to
/// 2·asin(tol / (2·|d|)). Distances `tol` or more apart never meet across a gentle edge, whatever
/// their sides (moved to opposite sides, faces turning sharply could: not told sound, so left
/// unsewn).
/// Two faces not moved, or moved to different sides by less than `tol` together, meet at any turn.
#[must_use]
pub fn sewable_turn(a: f64, z: f64, tol: f64) -> SewableTurn {
    let gap = (a - z).abs();
    if gap >= tol {
        return SewableTurn::Never;
    }
    if a * z <= 0.0 {
        return SewableTurn::Any;
    }
    let sin_half = if a == z {
        tol / (2.0 * a.abs())
    } else {
        ((tol - gap) * (tol + gap) / (a * z)).sqrt() / 2.0
    };
    if sin_half < std::f64::consts::FRAC_1_SQRT_2 {
        SewableTurn::UpTo(2.0 * sin_half.det_asin())
    } else {
        SewableTurn::Any
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The turn at which a shared edge's two images can still be sewn, from the two faces' own
    /// distances (#34044), at a tolerance of 0.01. At one distance d it is 2·asin(0.01 / (2·|d|)),
    /// either way moved: by ±2, 2·asin(0.0025). By 2 and 2.006 the images of a turn θ are
    /// √(0.006² + 4·2·2.006·sin²(θ/2)) apart, which is 0.01 at sin(θ/2) = 0.008 / (2·√4.012).
    /// By 2 and 2.5, 2 and 4, 0 and 4, or 2 and −3 they are more than 0.01 apart at any gentle
    /// turn; both at 0, or by 0.004 to each side, within it at any turn.
    #[test]
    fn the_turn_that_sews_follows_from_the_two_faces_distances() {
        let angle = |a: f64, z: f64| match sewable_turn(a, z, 0.01) {
            SewableTurn::UpTo(angle) => angle,
            other => panic!("{a}, {z}: {other:?}"),
        };
        for d in [2.0, -2.0] {
            assert!(
                (angle(d, d) - 2.0 * 0.0025_f64.det_asin()).abs() < 1e-15,
                "{d}"
            );
        }
        let near = 2.0 * (0.008 / (2.0 * 4.012_f64.sqrt())).det_asin();
        assert!((angle(2.0, 2.006) - near).abs() < 1e-12);
        assert!((angle(-2.006, -2.0) - near).abs() < 1e-12);
        for (a, z) in [(2.0, 2.5), (2.0, 4.0), (0.0, 4.0), (2.0, -3.0), (-2.0, 2.0)] {
            assert_eq!(sewable_turn(a, z, 0.01), SewableTurn::Never, "{a}, {z}");
            assert_eq!(sewable_turn(z, a, 0.01), SewableTurn::Never, "{z}, {a}");
        }
        for (a, z) in [(0.0, 0.0), (0.004, -0.004), (0.0, 0.005), (0.005, 0.005)] {
            assert_eq!(sewable_turn(a, z, 0.01), SewableTurn::Any, "{a}, {z}");
        }
    }

    /// Of two, the turns both allow: the smaller angle, and none where either allows none.
    #[test]
    fn the_tighter_of_two_turns_is_what_both_allow() {
        use SewableTurn::{Any, Never, UpTo};
        for (a, b, both) in [
            (Any, Any, Any),
            (Any, UpTo(0.2), UpTo(0.2)),
            (UpTo(0.1), UpTo(0.2), UpTo(0.1)),
            (UpTo(0.1), Never, Never),
            (Any, Never, Never),
        ] {
            assert_eq!((a.tighter(b), b.tighter(a)), (both, both), "{a:?}, {b:?}");
        }
    }
}
