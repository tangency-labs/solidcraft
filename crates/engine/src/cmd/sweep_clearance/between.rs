//! What a sweep cannot see between two tried positions (`inspect.sweep_clearance`): a pair is
//! measured only at the positions tried, and the bodies go on moving between two of them. The
//! distance between two bodies changes no faster than they travel, so the distances at two
//! consecutive positions and how far the bodies travel from one to the next give a floor under
//! how near the pair came in between.

use cad_geom::det::DetMath;
use solidcraft_doc::{Mat, apply_point, mat_inverse, mat_mul};
use solidcraft_geom::Aabb3;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::record::Vec3;

/// A body in the world at one position: the frame that places it, and its box.
#[derive(Clone, Copy)]
pub(super) struct Placed {
    frame: Mat,
    bounds: Aabb3,
}

impl Placed {
    pub(super) fn new(frame: Mat, bounds: Aabb3) -> Self {
        Self { frame, bounds }
    }

    /// How far a point of the body, inside its box here, travels in getting to where `next`
    /// puts it: the farthest corner's straight move, lengthened to the arc when the body turns
    /// (the move is read as one turn about an axis, with a slide along it). Infinite when the
    /// box is empty or a frame cannot be inverted.
    pub(super) fn travel_to(&self, next: &Placed) -> f64 {
        let Some(back) = mat_inverse(&self.frame) else { return f64::INFINITY };
        if self.bounds.is_empty() {
            return f64::INFINITY;
        }
        let step = mat_mul(&next.frame, &back);
        let (lo, hi) = (self.bounds.min, self.bounds.max);
        let mut far = 0.0_f64;
        for x in [lo.x, hi.x] {
            for y in [lo.y, hi.y] {
                for z in [lo.z, hi.z] {
                    let p = Vec3::new(x, y, z);
                    far = far.max(p.dist(apply_point(&step, p)));
                }
            }
        }
        // The turn of the move: a point at the chord's end has gone the arc, which is longer.
        let turn = (((step[0][0] + step[1][1] + step[2][2]) - 1.0) / 2.0).clamp(-1.0, 1.0).det_acos();
        let arc = if turn < 1e-9 { 1.0 } else { (turn / 2.0) / (turn / 2.0).det_sin() };
        let travel = far * arc;
        if travel.is_finite() { travel } else { f64::INFINITY }
    }
}

/// Why how far the bodies travel between two positions is not known.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Unknown {
    /// A turn of 180 degrees or more: the poses cannot tell it from a shorter one.
    Turn,
    /// Joints coupled by a motion link or a closed loop: a body can go round more than once
    /// while the joint that is driven goes a little.
    Coupled,
    /// The sweep is too large for the travel between positions to be kept.
    Large,
}

/// The least a pair may have been apart between two consecutive positions.
#[derive(Clone, Copy)]
pub(super) struct Dip {
    /// The floor (mm), at least 0.
    pub(super) floor: f64,
    /// How far the two bodies travel from one position to the next, together (mm); infinite
    /// when that cannot be told.
    pub(super) travel: f64,
    pub(super) why: Option<Unknown>,
    pub(super) from: f64,
    pub(super) to: f64,
}

/// The pair's dip between two positions `from` and `to`, where it is at least `d0` and `d1` apart
/// (a distance measured, or the gap of the bodies' boxes, which is not more) and the bodies travel
/// `travel` (infinite when not known, `why`) in all. The distance stays within `travel` of what
/// it is at either end, so it is at least `(d0 + d1 - travel) / 2`, never above the nearer end,
/// and never less than 0.
pub(super) fn dip(from: f64, to: f64, (d0, d1): (f64, f64), travel: f64, why: Option<Unknown>) -> Dip {
    let floor = if travel.is_finite() { (((d0 + d1) - travel) / 2.0).min(d0.min(d1)).max(0.0) } else { 0.0 };
    Dip { floor, travel, why, from, to }
}

/// What the reply says when pairs clear at every position tried may still have come as near as
/// `threshold` between two of them: the nearest of them, named, with its numbers.
pub(super) fn warning(unproven: &[(String, String, Dip)], threshold: f64, step: f64) -> Option<String> {
    let (a, b, worst) = unproven.iter().min_by(|x, y| x.2.floor.total_cmp(&y.2.floor))?;
    let more = match unproven.len() {
        1 => String::new(),
        n => format!(" and {} more pair(s)", n - 1),
    };
    let risk = if threshold > 0.0 { format!("coming closer than the clearance of {threshold} mm") } else { "contact".to_string() };
    let travel = match worst.why {
        None if worst.travel.is_finite() => format!("travel up to {:.2} mm from one position to the next", worst.travel),
        Some(Unknown::Turn) => "may turn once round or more from one position to the next".to_string(),
        Some(Unknown::Large) => "travel a distance that is not kept for a sweep of this many bodies and positions".to_string(),
        _ => "are moved by coupled joints (a motion link or a closed loop): how far they travel from one position to the next cannot be told"
            .to_string(),
    };
    Some(format!(
        "The sweep only samples the travel: `{a}` and `{b}`{more} were clear at every position tried, but could have been as near as {:.2} mm \
         between {} and {} (the bodies {travel}), so it cannot rule out {risk}. Use a smaller `step` (now {step}).",
        worst.floor, worst.from, worst.to
    ))
}
