//! A ball's cap on a round face: `h` high over the middle of a cylinder's wall of radius `r`, its rim on that
//! wall `a` out, across the axis and along it. The wall falls away from the cap at its sides (`falls`, the
//! outside of a rod) or rises (the hollow of a bore).

use crate::det::DetMath;

/// How far a wall of radius `r` lies off its level at the middle, `a` out across its axis (`a` up to `r`).
#[must_use]
pub fn sag(r: f64, a: f64) -> f64 {
    r - (r * r - a * a).sqrt()
}

/// How far out the wall of a hollow of radius `r` has risen by `h` (0 where the hollow is not that deep):
/// a cap `h` high must end before it.
#[must_use]
pub fn level_rim(r: f64, h: f64) -> f64 {
    (h * (2.0 * r - h)).max(0.0).sqrt()
}

/// How far round a wall of radius `r` a point lies that is `aside` of the middle, seen straight on (rad).
/// `None` from a quarter turn on.
#[must_use]
pub fn turn_to(r: f64, aside: f64) -> Option<f64> {
    (aside < r).then(|| aside.det_atan2((r * r - aside * aside).sqrt()))
}

/// The cap as part of a squeezed ball: how far its centre lies under the wall, its radius along the axis and
/// up, and its radius across the axis.
#[must_use]
pub fn squeezed(r: f64, falls: bool, a: f64, h: f64) -> (f64, f64, f64) {
    let ball = (a * a + h * h) / (2.0 * h);
    let down = ball - h;
    let off = if falls { sag(r, a) } else { -sag(r, a) };
    let level = (down - off) / ball;
    (down, ball, a / (1.0 - level * level).sqrt())
}

/// The cap as one section carried along the axis: the radius of its round, and how much that is drawn out
/// across the axis to meet a hollow's risen wall `a` out (1 where the wall falls: the round itself reaches it).
#[must_use]
pub fn along(r: f64, falls: bool, a: f64, h: f64) -> (f64, f64) {
    let off = sag(r, a);
    let full = if falls { h + off } else { h };
    let ball = (a * a + full * full) / (2.0 * full);
    if falls {
        return (ball, 1.0);
    }
    let level = (ball - h + off) / ball;
    (ball, a / (ball * (1.0 - level * level).sqrt()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// On a wall of radius 25, 7 out: it is 25 - 24 = 1 off its level there. The caps' rims lie on it.
    #[test]
    fn a_cap_s_rim_lies_on_the_wall() {
        assert!((sag(25.0, 7.0) - 1.0).abs() < 1e-12);
        assert!((level_rim(25.0, 1.0) - 7.0).abs() < 1e-12);
        assert!(level_rim(1.0, 3.0).abs() < 1e-12);
        // half the radius aside is a twelfth of a turn
        assert!(
            turn_to(30.0, 15.0)
                .is_some_and(|turn| (turn - std::f64::consts::FRAC_PI_6).abs() < 1e-12)
        );
        assert!(turn_to(30.0, 30.0).is_none());
        for (falls, off) in [(true, 1.0), (false, -1.0)] {
            // the height of each round over the wall's level, 7 out, is as far off as the wall
            let (down, up, across) = squeezed(25.0, falls, 7.0, 2.0);
            let out = 7.0 / across;
            assert!(
                (up * (1.0 - out * out).sqrt() - down + off).abs() < 1e-9,
                "squeezed, falls {falls}"
            );
            let (ball, drawn) = along(25.0, falls, 7.0, 2.0);
            let out = 7.0 / drawn;
            assert!(
                ((ball * ball - out * out).sqrt() - (ball - 2.0) + off).abs() < 1e-9,
                "along, falls {falls}"
            );
        }
    }
}
