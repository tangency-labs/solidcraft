//! Where a dimension's extension line starts beside a rounded corner (#44296): past the round its
//! edge runs into, where the outline has moved a gap aside, so the gap before the line can be seen.

use cad_geom::det::DetMath;
use cad_geom::in_line::ALONG_MM;
use cad_values::{Seg2, Vec2};
use solidcraft_math::prelude::*;
use std::f64::consts::{FRAC_PI_2, TAU};

/// The most pieces of one circle followed from a point, as drawn end to end.
const MOST_PIECES: usize = 64;

/// The turn from radius angle `at` in the direction `dir` (1 anticlockwise, -1 clockwise) that the
/// arc from `start` over `sweep` still covers, a turn within `eps` of its ends counted as on it.
/// None when `at` isn't on it.
fn turn_left(start: f64, sweep: f64, at: f64, dir: f64, eps: f64) -> Option<f64> {
    let whole = sweep.abs();
    if whole >= TAU - eps {
        return Some(TAU);
    }
    let begin = if sweep * dir >= 0.0 { start } else { start + sweep };
    let done = (dir * (at - begin)).rem_euclid(TAU);
    let done = if done > TAU - eps { 0.0 } else { done };
    (done <= whole + eps).then(|| (whole - done).max(0.0))
}

/// How far from `p` along the unit direction `u` the arcs of `lines` that leave `p` along `u` stay
/// within `clear` of the line through `p`: up to where the arc has moved `clear` aside, or to where it
/// ends or turns back when it doesn't get that far (a round smaller than `clear`). An arc drawn in
/// pieces is followed over them. Zero when no arc leaves `p` along `u`.
fn beside_round<'a, I>(p: Vec2, u: Vec2, lines: &I, clear: f64) -> f64
where
    I: IntoIterator<Item = &'a Seg2> + Clone,
{
    let arcs = || {
        lines.clone().into_iter().filter_map(|seg| match *seg {
            Seg2::Arc { center, radius, start, sweep } if radius > ALONG_MM => Some((center, radius, start, sweep)),
            _ => None,
        })
    };
    let mut farthest = 0.0_f64;
    for (center, radius, ..) in arcs() {
        // Tangent to `u` at `p`: `p` is a quarter turn behind the circle's point farthest along `u`,
        // anticlockwise or clockwise.
        let out = p - center;
        let (ahead, quarter) = (u * radius, out.perp());
        let dir = if quarter.dist(ahead) <= ALONG_MM {
            1.0
        } else if quarter.dist(-ahead) <= ALONG_MM {
            -1.0
        } else {
            continue;
        };
        let from = out.y.det_atan2(out.x);
        let eps = ALONG_MM / radius;
        let mut covered = 0.0_f64;
        for _ in 0..MOST_PIECES {
            let on = arcs().filter(|(c, r, ..)| c.dist(center) <= ALONG_MM && (r - radius).abs() <= ALONG_MM);
            let more = on.filter_map(|(_, _, start, sweep)| turn_left(start, sweep, from + dir * covered, dir, eps)).fold(0.0, f64::max);
            covered += more;
            if more <= eps || covered >= FRAC_PI_2 {
                break;
            }
        }
        // The turn at which the arc is `clear` aside, radius * (1 - cos), at most a quarter turn.
        let cos = (1.0 - clear / radius).max(0.0);
        let sin = (1.0 - cos * cos).sqrt();
        let along = if covered >= sin.det_atan2(cos) { radius * sin } else { radius * covered.det_sin() };
        farthest = farthest.max(along);
    }
    farthest
}

/// The stretch `reach` an extension line starts past, along the unit direction `across`, made longer at
/// each end by the round of `lines` its edge runs into there, up to where that round has moved
/// `clear` aside. None when no round leaves either end along `across`.
pub fn past_rounds<'a, I>(reach: (Vec2, Vec2), across: Vec2, lines: &I, clear: f64) -> Option<(Vec2, Vec2)>
where
    I: IntoIterator<Item = &'a Seg2> + Clone,
{
    let length = reach.0.dist(reach.1);
    let forward = (reach.0 + across * length).dist(reach.1) <= length;
    let (low, high) = if forward { reach } else { (reach.1, reach.0) };
    let (down, up) = (beside_round(low, -across, lines, clear), beside_round(high, across, lines, clear));
    (down > 0.0 || up > 0.0).then(|| (low - across * down, high + across * up))
}

#[cfg(test)]
#[path = "round_gap_tests.rs"]
mod tests;
