//! How far a planar region reaches along a direction, as a certified lower bound: the least
//! `(p - at)·d` over its outer loop, enclosed with outward rounding ([`Ivl`]). A line counts its
//! ends, an arc its supporting circle (`c·d - r|d|`, which holds for every angle of the arc and
//! does not grow as the direction turns), a cubic, conic or Bézier its control points (its hull).
//! A query: it answers with a proved bound or not at all.
//!
//! Not upstream: SolidCraft's frame members' bend clearance read it first; it is a general
//! support query of a profile.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use crate::blend::fillet_section::interval::Ivl;
use crate::math::{Point2, Vec3};
use crate::prism::profile::{Region2, Seg2};

/// The plane direction `(x·onto, y·onto)` of the 3D direction `onto` seen in a plane whose axes
/// are `x` and `y`, each dot product enclosed with outward rounding.
#[must_use]
pub fn projected_direction(x: Vec3, y: Vec3, onto: Vec3) -> (Ivl, Ivl) {
    let dot = |v: Vec3| {
        Ivl::from(v.x) * Ivl::from(onto.x)
            + Ivl::from(v.y) * Ivl::from(onto.y)
            + Ivl::from(v.z) * Ivl::from(onto.z)
    };
    (dot(x), dot(y))
}

/// The certified lower bound of how far `region`'s outer loop reaches from `at` along the plane
/// direction `(dx, dy)` (the module docs). `None` for a coordinate, radius or angle that is not
/// finite, a conic whose weight is not finite and positive, an enclosure that is not finite, or
/// an empty loop.
#[must_use]
pub fn region_reach_lower(region: &Region2, at: Point2, dx: Ivl, dy: Ivl) -> Option<f64> {
    let mut lo = f64::INFINITY;
    let project = |p: Point2| {
        (Ivl::from(p.x) - Ivl::from(at.x)) * dx + (Ivl::from(p.y) - Ivl::from(at.y)) * dy
    };
    let extend = |p: Point2| {
        if !p.x.is_finite() || !p.y.is_finite() {
            return None;
        }
        let bound = project(p);
        bound.is_finite().then_some(bound.lo)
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
                    return None;
                }
                extend(center)?;
                let bound = project(center) - Ivl::from(radius.abs()) * (dx * dx + dy * dy).sqrt();
                if !bound.is_finite() {
                    return None;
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
                for &p in p.get(..=usize::from(n))? {
                    lo = lo.min(extend(p)?);
                }
            }
            // Positive weights keep the curve in its control points' hull, as a conic's.
            Seg2::Rational { n, ref p, ref w }
                if w.iter()
                    .take(usize::from(n) + 1)
                    .all(|k| k.is_finite() && *k > 0.0) =>
            {
                for &p in p.get(..=usize::from(n))? {
                    lo = lo.min(extend(p)?);
                }
            }
            Seg2::Conic { .. } | Seg2::Rational { .. } => return None,
        }
    }
    lo.is_finite().then_some(lo)
}
