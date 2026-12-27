//! How far the metal of a bend gets ahead of the straight side it ends on ([`ahead_of_side`]):
//! folded, on the outside of the bend, and laid flat.

use crate::det::DetMath;
use std::f64::consts::{FRAC_PI_2, PI};

/// Halvings that find where a rate passes 0 on at most half a turn, to the last bit of the angle.
const HALVINGS: u32 = 60;

/// The most by which a bend turning `angle` gets ahead of its end's own line, square to its axis;
/// 0 where it never does.
///
/// A bend's end is the straight side of the panel it bends from, carried on to the sharp, where
/// the two panels' planes cross, and then the wall's: a point of the bend `a` round lies straight
/// out from the bend's axis on the panel's plane, `sharp` · tan `a` past the tangent line, and in
/// the second half on the wall's plane, as far short of its own tangent line. `sharp` is the
/// radius of the face those planes hold: the bend's outside where it turns toward the material,
/// else its inside. The metal is `outside` · sin `a` past the tangent line there, folded, and
/// `neutral` · `a`, laid flat. `outside` is the radius of the bend's outer face.
///
/// A side that runs back from a corner's bisector clears it by as much less as this is, times the
/// cosine of half the corner's angle.
#[must_use]
pub fn ahead_of_side(angle: f64, sharp: f64, neutral: f64, outside: f64) -> f64 {
    if !(angle > 0.0
        && angle < PI
        && [sharp, neutral, outside]
            .iter()
            .all(|r| *r >= 0.0 && r.is_finite()))
    {
        return 0.0;
    }
    let half = 0.5 * angle;
    // How far out on its plane a point `a` from the tangent line is, and how fast it moves there.
    let out = |a: f64| sharp * a.det_tan();
    let pace = |a: f64| sharp / (a.det_cos() * a.det_cos());
    let run = 2.0 * out(half);
    // Where a rate that only falls passes 0 between `lo` and `hi`: `hi` if it never does, `lo` if
    // it already has.
    let top = |rate: &dyn Fn(f64) -> f64, mut lo: f64, mut hi: f64| {
        for _ in 0..HALVINGS {
            let mid = 0.5 * (lo + hi);
            if rate(mid) > 0.0 { lo = mid } else { hi = mid }
        }
        hi
    };
    // On the panel's plane, folded and laid flat: sin and an even run against tan, one top each.
    let folded = top(&|a| outside * a.det_cos() - pace(a), 0.0, half);
    let flat = top(&|a| neutral - pace(a), 0.0, half);
    // On the wall's, laid flat, the lead is least somewhere between the ends, so it is most at
    // one: the sharp, taken above, or the wall. Folded, it can rise again to a second top, before
    // a quarter turn: past where its rate is highest.
    let last = angle.min(FRAC_PI_2);
    let highest = top(
        &|a| 2.0 * pace(angle - a) * (angle - a).det_tan() - outside * a.det_sin(),
        half,
        last,
    );
    let second = top(&|a| outside * a.det_cos() - pace(angle - a), highest, last);
    [
        outside * folded.det_sin() - out(folded),
        neutral * flat - out(flat),
        outside * second.det_sin() + out(angle - second) - run,
        neutral * angle - run,
    ]
    .into_iter()
    .fold(0.0, f64::max)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The most `outside` · sin a and `neutral` · a get ahead of the side, by going round the bend
    /// in small steps.
    fn stepped(angle: f64, sharp: f64, neutral: f64, outside: f64) -> f64 {
        const STEPS: usize = 40_000;
        (0..=STEPS).fold(0.0, |most, i| {
            let a = angle * i as f64 / STEPS as f64;
            let side = if a <= angle / 2.0 {
                sharp * a.det_tan()
            } else {
                2.0 * sharp * (angle / 2.0).det_tan() - sharp * (angle - a).det_tan()
            };
            f64::max(most, (outside * a.det_sin()).max(neutral * a) - side)
        })
    }

    #[test]
    fn it_is_the_most_found_by_stepping_round_the_bend() {
        for degrees in [
            5.0, 30.0, 45.0, 60.0, 65.0, 70.0, 74.0, 76.0, 90.0, 105.0, 120.0, 150.0, 175.0_f64,
        ] {
            for (radius, thickness) in [(0.1, 2.0), (1.0, 2.0), (2.0, 2.0), (4.0, 2.0), (20.0, 1.0)]
            {
                for k in [0.0, 0.33, 0.44, 0.5, 1.0] {
                    for sharp in [radius, radius + thickness] {
                        let (angle, neutral, outside) = (
                            degrees.to_radians(),
                            radius + k * thickness,
                            radius + thickness,
                        );
                        let (got, want) = (
                            ahead_of_side(angle, sharp, neutral, outside),
                            stepped(angle, sharp, neutral, outside),
                        );
                        let case = format!(
                            "{degrees} degrees, R {radius}, T {thickness}, K {k}, sharp {sharp}"
                        );
                        assert!(
                            got >= want - 1e-12 && got - want < 1e-6 * outside,
                            "{case}: {got}, stepped {want}"
                        );
                    }
                }
            }
        }
    }

    /// By hand. Up to the sharp, outside · sin a - sharp · tan a is most where cos³ a = sharp /
    /// outside, and is (outside^⅔ - sharp^⅔)^1.5 there (an astroid's tangent): 0.900393 for 4 and
    /// 2. At 45 degrees that lies past the sharp, and the most is at the wall: 4 sin 45° less
    /// 4 tan 22.5°. A bend toward the material is never ahead, as its sharp lies on its outside.
    #[test]
    fn its_tops_are_the_ones_worked_by_hand() {
        let astroid = (4.0_f64.det_powf(2.0 / 3.0) - 2.0_f64.det_powf(2.0 / 3.0)).det_powf(1.5);
        assert!(
            (ahead_of_side(FRAC_PI_2, 2.0, 3.0, 4.0) - astroid).abs() < 1e-12
                && (astroid - 0.900_393).abs() < 1e-6
        );
        let (sin, tan) = (0.5_f64.sqrt(), 2.0_f64.sqrt() - 1.0);
        assert!(
            (ahead_of_side(FRAC_PI_2 / 2.0, 2.0, 3.0, 4.0) - (4.0 * sin - 4.0 * tan)).abs() < 1e-12
        );
        assert_eq!(ahead_of_side(FRAC_PI_2, 4.0, 3.0, 4.0), 0.0);
    }

    #[test]
    fn nothing_is_ahead_where_there_is_no_bend_or_no_sharp() {
        for angle in [0.0, -1.0, PI, 4.0, f64::NAN, f64::INFINITY] {
            assert_eq!(ahead_of_side(angle, 1.0, 1.5, 2.0), 0.0, "{angle}");
        }
        assert_eq!(ahead_of_side(1.0, f64::NAN, 1.5, 2.0), 0.0);
        assert_eq!(ahead_of_side(1.0, 1.0, f64::INFINITY, 2.0), 0.0);
        assert_eq!(ahead_of_side(1.0, -1.0, 1.5, 2.0), 0.0);
    }
}
