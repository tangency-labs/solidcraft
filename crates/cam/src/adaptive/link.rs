//! Retreats and links between passes.
//!
//! A link is never a sideways rapid below the retract height: [`crate::verify`] rejects one, and
//! a rapid through material is a crash. Where the straight line between the two ends lies in
//! cleared ground — every point of it at least a tool radius from the remaining material and
//! within the allowed area — the link is a `Move::Feed` at the depth; otherwise the tool retracts
//! to the clearance height and rapids in air, and enters the next cut from above.

use solidcore_record::Vec2;
use solidcraft_geom::prelude::*;

use crate::offset::Shape;
use crate::region::Region;

/// Most samples a link's own clearance is checked at. A link is a policy decision, not a cut:
/// the sampling only has to be fine enough to catch material crossing it.
const MAX_LINK_SAMPLES: usize = 4000;

/// Whether the tool can feed straight from `a` to `b` at the cut depth without touching material:
/// every point of the segment is outside the remaining region, at least a tool radius from its
/// boundary, and at least the wall clearance from the operation's own boundary.
///
/// `remaining_shape` is `remaining`'s boundary as a [`Shape`], passed in because building it is
/// the caller's per-pass work, not a per-link one.
pub(crate) fn straight_is_clear(remaining: &Region, remaining_shape: &Shape, walls: &Shape, a: Vec2, b: Vec2, wall: f64, r: f64) -> bool {
    let length = a.dist(b);
    if !length.is_finite() {
        return false;
    }
    let n = ((length / (r * 0.25).max(1e-3)).ceil()).clamp(1.0, MAX_LINK_SAMPLES as f64) as usize;
    for i in 0..=n {
        let p = a.lerp(b, i as f64 / n as f64);
        if remaining.contains(p) || !walls.clear(p, (wall - 1e-4).max(0.0)) {
            return false;
        }
        if remaining_shape.dist(p) < r - 1e-4 {
            return false;
        }
    }
    true
}
