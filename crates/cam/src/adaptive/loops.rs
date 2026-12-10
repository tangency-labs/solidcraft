//! Circular loops: the cut where no step along the boundary can hold the limit.
//!
//! A loop is a full turn about a centre in cleared ground, entered from the point on its far
//! side — the point furthest from material, where the engaged arc is smallest — and left where it
//! began. Its radius and its bite are sized from the measurement, not from a closed form: the
//! candidates are tried largest first and the first whose every move measures under the limit is
//! the one taken, so a loop is never emitted over the limit.
//!
//! A full turn is two half-turn arcs: [`Move::Arc`] cannot express a circle that ends where it
//! starts, and [`crate::verify`] requires an arc's ends to be the same distance from its centre.

use solidcore_record::Vec2;
use solidcraft_geom::prelude::*;

use crate::path::Move;

/// The radii a loop is tried at, as multiples of the tool radius: a full turn narrower than the
/// tool is a lobed sweep the stock's own sweep refuses, so the first candidate is just above it.
pub(crate) const RADII: [f64; 4] = [1.05, 1.25, 1.6, 2.2];

/// A full turn about `c` of radius `rho` at depth `z`, from `from` (which must be on the circle),
/// as two half-turn arcs. `ccw` follows the climb direction.
pub(crate) fn full_turn(from: Vec2, c: Vec2, z: f64, ccw: bool, feed: f64) -> Option<Vec<Move>> {
    let a = from - c;
    let rho = a.len();
    if !(rho > 1e-9) || !rho.is_finite() || !from.is_finite() || !c.is_finite() {
        return None;
    }
    let mid = c - a;
    Some(vec![Move::Arc { to: mid.extend(z), center: c, ccw, feed }, Move::Arc { to: from.extend(z), center: c, ccw, feed }])
}

/// The point of the circle about `c` with radius `rho` furthest from the material, `dir` being
/// the direction away from it: the start of a loop entered from cleared ground.
pub(crate) fn far_point(c: Vec2, rho: f64, dir: Vec2) -> Vec2 {
    c + dir * rho
}
