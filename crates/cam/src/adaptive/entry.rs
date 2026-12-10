//! Where a level is entered, and how the tool gets down into it.
//!
//! A closed pocket is entered at the centre of the largest circle that fits in the region the
//! tool centre may occupy — the safest place in the pocket — and the first pass starts at the
//! wall ring's point nearest it, so a move or a turn of the input moves or turns the entry with
//! it. An open one is entered from its open side; the same rule finds that, because the largest
//! inscribed circle of an open region sits towards its open side.
//!
//! The descent itself is chosen from the measurement, as [`crate::limited`] does: a plunge only
//! where the plunge's own engaged arc, with the loops already cut at that depth in the path
//! before it, is under the limit; otherwise a ramp down the first pass at the caller's angle, or
//! a shallow default when none was asked for.

use solidcore_record::{Seg2, Vec2};
use solidcraft_geom::prelude::*;

use crate::offset::Shape;
use crate::region::Region;
use crate::{Result, invalid};

/// How many directions the pole search samples (compass points, in a fixed order).
const DIRECTIONS: usize = 16;
/// Most grid cells the coarse stage of the pole search may examine per axis.
const MAX_GRID: usize = 160;
/// Bisection steps of one slide along the near-largest set.
const BISECT: usize = 40;
/// Most slides along the near-largest set at one refinement step.
const SLIDES: usize = 8;
/// How much of the largest inscribed circle a more central point may give up, in mm. A rectangle's
/// midline is a plateau: every point on it holds the same circle, and this is what makes the
/// entry choose the same one however the input is turned.
const TIE: f64 = 1e-3;
/// Shallowest descent used where a plunge would engage over the limit and no ramp was asked for
/// (radians): a full-width plunge into uncleared material is never taken silently.
const SHALLOW_RAMP: f64 = 2.0 * std::f64::consts::PI / 180.0;

/// The centre of the largest circle that fits inside `region` and stays `wall` from `walls`: the
/// point of `region` furthest from the operation's boundary.
///
/// The search is a grid over the region's box, then a hill climb with a halving step. Both are
/// deterministic, and both are covariant under translation and rotation: the score is a distance
/// to the same boundary, and the sampled directions have no preferred frame.
pub(crate) fn pole(region: &Region, walls: &Shape, wall: f64, r: f64) -> Result<Vec2> {
    let Some((lo, hi)) = bounds(region) else {
        return invalid("there is no region to enter");
    };
    if !(hi.x > lo.x) || !(hi.y > lo.y) {
        return invalid("the region has no extent to enter");
    }
    // The search is anchored to the region's own box, so moving the input moves every sample with
    // it and the same point comes out. Its choice among equally large circles is the point nearest
    // the region's own centroid, which turns with the input: a rectangle's whole midline holds the
    // same circle, and without that rule which point of it is picked is an accident of the grid.
    let centre = centroid(region);
    // The coarse grid: a quarter of the tool radius, capped so the work stays bounded.
    let cell = ((r * 0.25).max(0.05)).max(((hi.x - lo.x) / MAX_GRID as f64).max((hi.y - lo.y) / MAX_GRID as f64));
    if !(cell > 0.0) || !cell.is_finite() {
        return invalid("the region has no usable extent");
    }
    let nx = (((hi.x - lo.x) / cell).ceil() as usize).min(MAX_GRID);
    let ny = (((hi.y - lo.y) / cell).ceil() as usize).min(MAX_GRID);
    let mut best = f64::NEG_INFINITY;
    for i in 0..=nx {
        for j in 0..=ny {
            let p = Vec2::new(lo.x + i as f64 * cell, lo.y + j as f64 * cell);
            if region.contains(p) {
                best = best.max(walls.dist(p));
            }
        }
    }
    if !best.is_finite() {
        return invalid("the tool does not fit the area: there is no point to enter at");
    }
    if best < wall {
        // The grid missed the only fit — the region is a sliver between two cells. Fall back on
        // its own boundary, a hair to the side the region is on.
        let Some(p) = boundary_point(region) else {
            return invalid("the tool does not fit the area: there is no point to enter at");
        };
        return Ok(p);
    }
    // Among the circles as large as the largest (to within a micron), the one nearest the middle.
    let near_best = best - TIE;
    let mut at = centre;
    let mut reach = f64::INFINITY;
    let mut found = false;
    for i in 0..=nx {
        for j in 0..=ny {
            let p = Vec2::new(lo.x + i as f64 * cell, lo.y + j as f64 * cell);
            if !region.contains(p) || walls.dist(p) < near_best - 1e-9 {
                continue;
            }
            let d = p.dist(centre);
            if !found || d < reach {
                at = p;
                reach = d;
                found = true;
            }
        }
    }
    // Climb to the top of the circle from there, then slide along the near-largest set towards
    // the middle. The slide's direction is the tangent of the nearest wall — the way the circle
    // keeps its size — and its length is bisected to the furthest point that still holds the
    // circle, so where it stops is a property of the geometry and does not depend on where the
    // climb started, or on how the input was moved.
    let mut step = cell;
    while step >= 1e-4 {
        loop {
            let mut moved = false;
            for k in 0..DIRECTIONS {
                let angle = std::f64::consts::TAU * k as f64 / DIRECTIONS as f64;
                let q = at + Vec2::from_angle(angle) * step;
                if region.contains(q) && walls.dist(q) > walls.dist(at) + 1e-12 {
                    at = q;
                    moved = true;
                }
            }
            if !moved {
                break;
            }
        }
        best = best.max(walls.dist(at));
        let near_best = best - TIE;
        for _ in 0..SLIDES {
            let Some(q) = super::nearest_on(walls, at) else { break };
            let Some(away) = (at - q).normalized() else { break };
            let tangent = away.perp();
            let run = (centre - at).dot(tangent);
            if run.abs() <= 1e-9 {
                break;
            }
            let (mut lo, mut hi) = (0.0f64, run);
            let mut moved = false;
            for _ in 0..BISECT {
                let mid = 0.5 * (lo + hi);
                let cand = at + tangent * mid;
                if region.contains(cand) && walls.dist(cand) >= near_best - 1e-9 && cand.dist(centre) < at.dist(centre) - 1e-12 {
                    lo = mid;
                    moved = true;
                } else {
                    hi = mid;
                }
            }
            if !moved {
                break;
            }
            at += tangent * lo;
        }
        step *= 0.5;
    }
    if walls.dist(at) < wall - 1e-6 {
        return invalid("the tool does not fit the area: there is no point to enter at");
    }
    Ok(at)
}

/// The area centroid of a region, from its boundary loops (holes subtract).
fn centroid(region: &Region) -> Vec2 {
    let (mut a, mut cx, mut cy) = (0.0f64, 0.0f64, 0.0f64);
    let mut add = |p: Vec2, q: Vec2| {
        let cross = p.x * q.y - q.x * p.y;
        a += cross;
        cx += (p.x + q.x) * cross;
        cy += (p.y + q.y) * cross;
    };
    for face in region.to_regions() {
        for lp in std::iter::once(&face.outer).chain(face.holes.iter()) {
            let pts = lp.polyline(1e-3);
            for w in pts.windows(2) {
                if let [p, q] = *w {
                    add(p, q);
                }
            }
            // `polyline` gives the points, not the closing edge: without it the shoelace is the
            // area of an open chain and the centroid drifts off the shape.
            if let (Some(first), Some(last)) = (pts.first(), pts.last())
                && first.dist(*last) > 1e-9
            {
                add(*last, *first);
            }
        }
    }
    if a.abs() > 1e-12 {
        return Vec2::new(cx / (3.0 * a), cy / (3.0 * a));
    }
    // No area to speak of: the middle of its box.
    bounds(region).map_or(Vec2::ZERO, |(lo, hi)| (lo + hi) * 0.5)
}

/// A point just inside `region` on its longest straight boundary piece. The loops keep the
/// region on their left, so the left normal points into it.
fn boundary_point(region: &Region) -> Option<Vec2> {
    let mut best: Option<(f64, Vec2, Vec2)> = None;
    for face in region.to_regions() {
        for lp in std::iter::once(&face.outer).chain(face.holes.iter()) {
            for seg in &lp.segs {
                if let Seg2::Line { a, b } = *seg {
                    let len = a.dist(b);
                    let Some(dir) = (b - a).normalized() else { continue };
                    if best.as_ref().is_none_or(|(l, _, _)| len > *l) {
                        best = Some((len, a.lerp(b, 0.5), dir));
                    }
                }
            }
        }
    }
    let (_, mid, dir) = best?;
    Some(mid + dir.perp() * 1e-3)
}

/// The lowest corner of the region's box: the origin the generator states positions relative to,
/// so a decision between equals does not depend on where the input sits.
pub(crate) fn origin(region: &Region) -> Vec2 {
    bounds(region).map_or(Vec2::ZERO, |(lo, _)| lo)
}

/// The box the region spans.
fn bounds(region: &Region) -> Option<(Vec2, Vec2)> {
    let mut lo = Vec2::new(f64::INFINITY, f64::INFINITY);
    let mut hi = Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY);
    let mut any = false;
    for face in region.to_regions() {
        for lp in std::iter::once(&face.outer).chain(face.holes.iter()) {
            for p in lp.polyline(1e-3) {
                lo = Vec2::new(lo.x.min(p.x), lo.y.min(p.y));
                hi = Vec2::new(hi.x.max(p.x), hi.y.max(p.y));
                any = true;
            }
        }
    }
    if any { Some((lo, hi)) } else { None }
}

/// How a level is entered at a point whose plunge measures `plunge`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Descent {
    /// Straight down.
    Plunge,
    /// Along the first pass at this angle (radians).
    Ramp(f64),
}

/// The descent chosen from the measured plunge, as [`crate::limited`] does.
pub(crate) fn descent(plunge: f64, bound: f64, ramp_angle: f64) -> Descent {
    if plunge <= bound {
        return Descent::Plunge;
    }
    Descent::Ramp(if ramp_angle > 0.0 { ramp_angle } else { SHALLOW_RAMP })
}
