//! How the pieces of a sheet's flat meet a flange laid out in a hole (an internal flange, or
//! tongue): the middle of a bend's zone, whether two bends' lines cross, how far a piece hanging
//! from a bend runs into another across that bend, and which way the straight edges two pieces
//! share run. An application refuses a tongue whose flat does not lie clear in its hole from
//! these; the pieces' common part comes from its planar booleans.
//!
//! Not upstream (SolidCraft's tongue check, `crates/doc`'s `refuse_overlaps` and `meeting`, moved
//! into the kernel so the layers above compute no geometry, docs/layers.md §1).
//!
//! Deviations: none (no upstream counterpart). No recursion. [`shared_edge_ways`] reads each pair
//! of its regions' lines once; [`overlap_across`] reads each segment of its regions' outer loops
//! once, halving a curve's span until its reach is known to [`REACH`]
//! ([`Region2::extent_along`], at most the kernel's piece limit).

use super::layout::loop_box;
use super::{Joint, JointKind, Lap, Sheet, Zone};
use cad_values::Vec2;
use cad_values::{Region2, Seg2};
use solidcraft_math::prelude::*;

/// How far (mm) a point may lie off a line and still lie on it, and how long a stretch two
/// edges share must be to count: the planar booleans' rounding of the edges they cut.
const ON_LINE: f64 = 1e-7;

/// How closely (mm) [`overlap_across`] measures how far a curved edge reaches across a bend: well
/// inside [`ON_LINE`], the planar booleans' rounding.
const REACH: f64 = 1e-9;

/// The sine of the angle below which two bends' lines are parallel ([`zones_cross`]).
const PARALLEL: f64 = 1e-6;

/// How far (the sine or the cosine of the angle) an edge may turn from a bend's line and still
/// run along it or across it ([`shared_edge_ways`]).
const SQUARE: f64 = 0.1;

/// The middle of a bend's zone in the flat: the mean of its edges' ends.
#[must_use]
pub fn zone_middle(zone: &Zone) -> Vec2 {
    let ([n0, n1], [f0, f1]) = (zone.near, zone.far);
    (n0 + n1 + f0 + f1) * 0.25
}

/// The way along a bend's zone: along its near edge, from the end at the anchors' origin to the
/// other. `None` for an edge of no length.
fn way(zone: &Zone) -> Option<Vec2> {
    let [n0, n1] = zone.near;
    (n1 - n0).normalized()
}

/// Whether the lines of two bends in the flat cross: both have a length, and they are not
/// parallel (the sine of the angle between them above [`PARALLEL`]).
#[must_use]
pub fn zones_cross(a: &Zone, b: &Zone) -> bool {
    match (way(a), way(b)) {
        (Some(d), Some(e)) => d.cross(e).abs() > PARALLEL,
        _ => false,
    }
}

/// How piece `a` of a flat, hanging from the bend whose zone is `zone`, runs into another piece
/// where they overlap (`common`, their common part): measured across the bend, away from it on
/// `a`'s side (the side its box's middle lies on), how far `a`'s far end lies past where `common`
/// begins (its overrun), and how far `common` reaches (their overlap). Each is 0 at least, and
/// read off the regions' own edges, curves included, not a curve's control points. `None` for a
/// zone of no length, or a region whose reach is not measured ([`Region2::extent_along`]).
#[must_use]
pub fn overlap_across(a: &Region2, common: &[Region2], zone: &Zone) -> Option<(f64, f64)> {
    let e = way(zone)?;
    let m = zone_middle(zone);
    let reach = loop_box(&a.outer);
    let centre = (reach.min + reach.max) * 0.5;
    let side = if (centre - m).dot(e.perp()) < 0.0 { -1.0 } else { 1.0 };
    let n = e.perp() * side;
    // Along `n`: where `a` ends, and where `common` begins and ends (holes lie inside an outline).
    let (_, far) = solidcraft_kernel::affine::region_extent_along(a, n, REACH)?;
    let (lo, hi) = common.iter().try_fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), r| {
        let (l, h) = solidcraft_kernel::affine::region_extent_along(r, n, REACH)?;
        Some((lo.min(l), hi.max(h)))
    })?;
    Some(((far - lo).max(0.0), (hi - lo).max(0.0)))
}

/// How long the straight edges that pieces `a` and `b` of a flat share run along the bend whose
/// zone is `zone` (a piece's tip on another's edge), and across it (a piece's sides along
/// another's): `(along, across)`, each within [`SQUARE`] of the bend's line or of square to it.
/// Two edges share what of them lies on one line, within [`ON_LINE`]. `None` for a zone of no
/// length.
#[must_use]
pub fn shared_edge_ways(a: &Region2, b: &Region2, zone: &Zone) -> Option<(f64, f64)> {
    let e = way(zone)?;
    let lines = |r: &Region2| -> Vec<(Vec2, Vec2)> {
        r.loops()
            .flat_map(|l| &l.segs)
            .filter_map(|s| match *s {
                Seg2::Line { a, b } => Some((a, b)),
                _ => None,
            })
            .collect()
    };
    let others = lines(b);
    let (mut along, mut across) = (0.0, 0.0);
    for (p, q) in lines(a) {
        let Some(d) = (q - p).normalized() else {
            continue;
        };
        let len = p.dist(q);
        for &(u, v) in &others {
            if d.cross(u - p).abs() > ON_LINE || d.cross(v - p).abs() > ON_LINE {
                continue;
            }
            let (s, t) = ((u - p).dot(d), (v - p).dot(d));
            let common = s.max(t).min(len) - s.min(t).max(0.0);
            if common > ON_LINE {
                if d.cross(e).abs() < SQUARE {
                    along += common;
                } else if d.dot(e).abs() < SQUARE {
                    across += common;
                }
            }
        }
    }
    Some((along, across))
}

/// Widest mitre gap (mm) that a rip joint closing two straight-sided flanges can take without
/// cutting either flange back past its existing outline before the corner closed.
///
/// Returns `(limit, slope, panel, edge_start)` for the tightest flange of `joint`, or `None`
/// when `joint` is not a mitre rip, a panel's outline has non-line segments, or a flange already
/// ends nearer the mitre line than a zero-gap mitre cuts it.
#[must_use]
pub fn rip_gap_limit(before: &Sheet, joint: &Joint, t: f64) -> Option<(f64, f64, usize, Vec2)> {
    let JointKind::Rip(rip) = &joint.kind else { return None };
    if !matches!(rip.lap, Lap::Miter { .. }) {
        return None;
    }
    let turn = *rip.turns.first()?;
    let (none, one) = (Lap::Miter { gap: 0.0 }.cuts(turn, t), Lap::Miter { gap: 1.0 }.cuts(turn, t));
    let mut best: Option<(f64, f64, usize, Vec2)> = None;
    for (panel, edge, base, slope) in [(joint.a.panel, &rip.edges.0, none.0, one.0 - none.0), (joint.b.panel, &rip.edges.1, none.1, one.1 - none.1)] {
        // A flange cut back at no angle to its line (the lap cuts nothing) bounds nothing.
        if !(slope > 1e-9) {
            continue;
        }
        let (start, end) = (*edge.first()?, *edge.last()?);
        let way = (end - start).normalized()?;
        let region = &before.panels.get(panel)?.region;
        let toward = if (region.outer.centroid() - start).dot(way.perp()) < 0.0 { -way.perp() } else { way.perp() };
        let mut reach = f64::INFINITY;
        for seg in &region.outer.segs {
            let Seg2::Line { a, .. } = seg else { return None };
            reach = reach.min((*a - start).dot(toward));
        }
        let limit = (reach - base) / slope;
        if !(limit > 0.0 && limit.is_finite()) {
            return None;
        }
        if best.is_none_or(|(l, ..)| limit < l) {
            best = Some((limit, slope, panel, start));
        }
    }
    best
}
