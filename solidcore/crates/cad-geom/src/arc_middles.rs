//! Whether points are the middles of arcs that together make up one arc or circle, end to end.
//! A kernel that stores a round edge in pieces leaves only the middle of each piece behind.

use std::f64::consts::TAU;

use cad_values::Vec3;

use crate::det::DetMath;
use crate::vec_geom::Vec3Geom;

/// How far the laid-out pieces may miss an end, in radians (0.06 degrees).
const SLACK: f64 = 1e-3;

/// The least half length of a piece, in radians: far above the rounding of saved points, far below
/// any piece a model has.
const LEAST_HALF: f64 = 1e-6;

/// Whether `middles` are the middles of pieces that fill an arc without a gap or an overlap.
///
/// The arc runs by `angle` (radians, 2π for a whole circle) from `start`, counter-clockwise about
/// the unit `axis` through `center`. The middles need not lie on it: they may lie on another
/// circle about the same axis, all of them at one radius and one height, to within `tol`.
///
/// On an open arc the pieces are laid out from its start: each reaches as far past its middle as
/// it began before it, and the last has to end where the arc does. On a whole circle the first
/// may begin anywhere, so long as every piece has a length and the last closes the circle. A
/// single middle on a whole circle is not enough: any piece of the circle could have it.
#[must_use]
pub fn middles_fill_arc(
    center: Vec3,
    axis: Vec3,
    start: Vec3,
    angle: f64,
    middles: &[Vec3],
    tol: f64,
) -> bool {
    let from = start - center;
    let Some(zero) = (from - axis * from.dot(axis)).normalized() else {
        return false;
    };
    let side = axis.cross(zero);
    // Each middle as its turn from the start, its radius and its height.
    let placed = |p: &Vec3| {
        let v = *p - center;
        let (x, y) = (v.dot(zero), v.dot(side));
        (
            y.det_atan2(x).rem_euclid(TAU),
            crate::det::hypot(x, y),
            v.dot(axis),
        )
    };
    let Some((_, radius, height)) = middles.first().map(placed) else {
        return false;
    };
    let mut turns = Vec::with_capacity(middles.len());
    for (turn, r, h) in middles.iter().map(placed) {
        // Written so that a coordinate that is not a number fails.
        let on_circle = r > tol && (r - radius).abs() <= tol && (h - height).abs() <= tol;
        if !on_circle {
            return false;
        }
        turns.push(turn);
    }
    turns.sort_by(f64::total_cmp);
    if angle < TAU - SLACK {
        fills_open(&turns, angle)
    } else {
        fills_circle(&turns)
    }
}

/// As [`middles_fill_arc`], for the sorted turns of the middles on an open arc of `angle`.
fn fills_open(turns: &[f64], angle: f64) -> bool {
    let mut end = 0.0;
    for turn in turns {
        let half = turn - end;
        if half <= LEAST_HALF {
            return false;
        }
        end = turn + half;
    }
    (end - angle).abs() <= SLACK
}

/// As [`middles_fill_arc`], for the sorted turns of the middles on a whole circle. Neighbouring
/// pieces' half lengths add up to the turn between their middles. With the first half length `h`,
/// every other one is `known + h` or `known - h` by turns, and the first has to come out again.
fn fills_circle(turns: &[f64]) -> bool {
    let (Some(first), true) = (turns.first(), turns.len() > 1) else {
        return false;
    };
    // The least and the most the first half length can be.
    let (mut least, mut most) = (0.0f64, TAU);
    let (mut known, mut adds) = (0.0, true);
    for (i, turn) in turns.iter().enumerate() {
        if adds {
            least = least.max(-known);
        } else {
            most = most.min(known);
        }
        let next = turns.get(i + 1).copied().unwrap_or(first + TAU);
        known = next - turn - known;
        adds = !adds;
    }
    // Round the circle once: `h = known + h` for an even number of pieces, `h = known - h` for odd.
    if adds {
        known.abs() <= SLACK && most - least > 2.0 * LEAST_HALF
    } else {
        let h = known / 2.0;
        h - least > LEAST_HALF && most - h > LEAST_HALF
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const Z: Vec3 = Vec3 {
        x: 0.0,
        y: 0.0,
        z: 1.0,
    };

    fn at(radius: f64, height: f64, degrees: f64) -> Vec3 {
        let (s, c) = degrees.to_radians().det_sin_cos();
        Vec3::new(5.0 + radius * c, -2.0 + radius * s, 3.0 + height)
    }

    /// Whether pieces with these middles (degrees from the start) fill an arc of `angle` degrees.
    fn fill(angle: f64, middles: &[f64]) -> bool {
        let points: Vec<Vec3> = middles.iter().map(|d| at(8.0, 0.0, 30.0 + d)).collect();
        middles_fill_arc(
            at(0.0, 0.0, 0.0),
            Z,
            at(8.0, 0.0, 30.0),
            angle.to_radians(),
            &points,
            1e-6,
        )
    }

    #[test]
    fn pieces_fill_an_open_arc_only_from_end_to_end() {
        assert!(fill(200.0, &[100.0]));
        // 0 to 40, 40 to 180, 180 to 200, in any order.
        assert!(fill(200.0, &[110.0, 190.0, 20.0]));
        // One of them missing, at either end or between.
        assert!(!fill(200.0, &[110.0, 20.0]));
        assert!(!fill(200.0, &[110.0, 190.0]));
        assert!(!fill(200.0, &[20.0, 190.0]));
        assert!(!fill(200.0, &[50.0]));
        assert!(!fill(200.0, &[]));
        // One piece named twice.
        assert!(!fill(200.0, &[100.0, 100.0]));
        // 0 to 0.1 and 0.1 to 200: a short piece counts, and is missed.
        assert!(fill(200.0, &[0.05, 100.05]));
        assert!(!fill(200.0, &[0.05]));
    }

    #[test]
    fn pieces_fill_a_circle_wherever_the_first_begins() {
        assert!(fill(360.0, &[90.0, 270.0]));
        assert!(fill(360.0, &[10.0, 130.0, 250.0]));
        // Quarters, and four pieces of 60, 120, 60 and 120 degrees.
        assert!(fill(360.0, &[45.0, 135.0, 225.0, 315.0]));
        assert!(fill(360.0, &[30.0, 120.0, 210.0, 300.0]));
        // Pieces of 0.1, 180 and 179.9 degrees, and of 0.1, 0.1, 180 and 179.8.
        assert!(fill(360.0, &[0.05, 90.1, 270.05]));
        assert!(fill(360.0, &[0.05, 0.15, 90.2, 270.1]));
        // A half alone, two of three thirds, three of four quarters.
        assert!(!fill(360.0, &[90.0]));
        assert!(!fill(360.0, &[10.0, 130.0]));
        assert!(!fill(360.0, &[45.0, 135.0, 225.0]));
        assert!(!fill(360.0, &[90.0, 270.0, 270.0]));
    }

    #[test]
    fn the_middles_may_lie_on_another_circle_about_the_axis_but_on_one() {
        let check = |points: &[Vec3]| {
            middles_fill_arc(at(0.0, 0.0, 0.0), Z, at(8.0, 0.0, 0.0), TAU, points, 1e-6)
        };
        assert!(check(&[
            at(9.0, 4.0, 60.0),
            at(9.0, 4.0, 180.0),
            at(9.0, 4.0, 300.0)
        ]));
        assert!(!check(&[
            at(9.0, 4.0, 60.0),
            at(8.0, 4.0, 180.0),
            at(9.0, 4.0, 300.0)
        ]));
        assert!(!check(&[
            at(9.0, 4.0, 60.0),
            at(9.0, 0.0, 180.0),
            at(9.0, 4.0, 300.0)
        ]));
        assert!(!check(&[
            at(9.0, 4.0, 60.0),
            Vec3::new(f64::NAN, 0.0, 0.0),
            at(9.0, 4.0, 300.0)
        ]));
        // Another pocket's rim beside this one, and points on the axis itself.
        assert!(!check(&[at(30.0, 0.0, 0.0), at(38.0, 0.0, 0.0)]));
        assert!(!check(&[at(0.0, 0.0, 0.0), at(0.0, 0.0, 0.0)]));
    }
}
