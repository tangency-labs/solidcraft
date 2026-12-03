//! A proved lower bound of a region's outline along a direction, in outward-rounded interval
//! arithmetic ([`solidcore::blend::fillet_section::interval::Ivl`]).

use solidcore::blend::fillet_section::interval::Ivl;
use solidcore_record::{Region2, Seg2, Vec2};

use crate::{Error, Result};

const OP: &str = "region_inward_bound";
/// The reason of [`Error::Refused`] for an outline the bound cannot cover.
pub const REFUSED_OUTLINE: &str = "the outline is not finite or not a curve the bound covers";

fn refused() -> Error {
    Error::Refused {
        operation: OP,
        reason: REFUSED_OUTLINE,
    }
}

fn inward(region: &Region2, at: Vec2, dx: Ivl, dy: Ivl) -> Result<f64> {
    let mut lo = f64::INFINITY;
    let project =
        |p: Vec2| (Ivl::from(p.x) - Ivl::from(at.x)) * dx + (Ivl::from(p.y) - Ivl::from(at.y)) * dy;
    let extend = |p: Vec2| {
        if !p.x.is_finite() || !p.y.is_finite() {
            return Err(refused());
        }
        let bound = project(p);
        if !bound.is_finite() {
            return Err(refused());
        }
        Ok(bound.lo)
    };
    for seg in &region.outer.segs {
        match *seg {
            Seg2::Line { a, b } => {
                lo = lo.min(extend(a)?).min(extend(b)?);
            }
            Seg2::Arc {
                center,
                radius,
                start,
                sweep,
            } => {
                if !radius.is_finite() || !start.is_finite() || !sweep.is_finite() {
                    return Err(refused());
                }
                // The supporting circle's directional minimum is c.d - r|d|: it encloses every
                // angle of an arc and is tight for a full circle.
                extend(center)?;
                let bound = project(center) - Ivl::from(radius.abs()) * (dx * dx + dy * dy).sqrt();
                if !bound.is_finite() {
                    return Err(refused());
                }
                lo = lo.min(bound.lo);
            }
            Seg2::Cubic { p0, p1, p2, p3 } => {
                for p in [p0, p1, p2, p3] {
                    lo = lo.min(extend(p)?);
                }
            }
            Seg2::Conic { a, apex, b, w } if w.is_finite() && w > 0.0 => {
                for p in [a, apex, b] {
                    lo = lo.min(extend(p)?);
                }
            }
            Seg2::Bezier { n, ref p } => {
                for &p in p.get(..=usize::from(n)).ok_or_else(refused)? {
                    lo = lo.min(extend(p)?);
                }
            }
            Seg2::Conic { .. } => return Err(refused()),
        }
    }
    if !lo.is_finite() {
        return Err(refused());
    }
    Ok(lo.min(0.0))
}

/// A lower bound, at most 0, of `(p - at) . (dx, dy)` over the region's outer outline, proved by
/// the control hulls of its segments and the supporting circles of its arcs.
///
/// # Errors
/// [`Error::Refused`] with [`REFUSED_OUTLINE`] for a number not finite or a segment the bound
/// does not cover.
pub fn region_inward_bound(region: &Region2, at: Vec2, dx: f64, dy: f64) -> Result<f64> {
    inward(region, at, Ivl::from(dx), Ivl::from(dy))
}

/// As [`region_inward_bound`] along the direction `(x . radial, y . radial)`, each dot product
/// taken in interval arithmetic so the bound still holds for the rounding of its components.
///
/// # Errors
/// As [`region_inward_bound`].
pub fn region_inward_bound_dotted(
    region: &Region2,
    at: Vec2,
    x: [f64; 3],
    y: [f64; 3],
    radial: [f64; 3],
) -> Result<f64> {
    let dot = |v: [f64; 3]| {
        Ivl::from(v[0]) * Ivl::from(radial[0])
            + Ivl::from(v[1]) * Ivl::from(radial[1])
            + Ivl::from(v[2]) * Ivl::from(radial[2])
    };
    inward(region, at, dot(x), dot(y))
}
