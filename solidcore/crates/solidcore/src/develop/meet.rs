//! How the pieces of a sheet's flat meet a flange laid out in a hole (an internal flange, or
//! tongue): the middle of a bend's zone, whether two bends' lines cross, how far a piece hanging
//! from a bend runs into another across that bend, and which way the straight edges two pieces
//! share run. An application refuses a tongue whose flat does not lie clear in its hole from
//! these; the pieces' common part comes from its planar booleans.
//!
//! Not upstream (SolidCraft's tongue check, `crates/doc`'s `refuse_overlaps` and `meeting`, moved
//! into the kernel so the layers above compute no geometry, docs/layers.md §1).
//!
//! Deviations: none (no upstream counterpart). No recursion. Each call reads every segment of its
//! regions once, and [`shared_edge_ways`] each pair of their lines once.

use super::layout::{extremes, loop_box};
use super::plane::Planar;
use super::Zone;
use crate::math::Vec2;
use crate::prism::profile::{Region2, Seg2};

/// How far (mm) a point may lie off a line and still lie on it, and how long a stretch two
/// edges share must be to count: the planar booleans' rounding of the edges they cut.
const ON_LINE: f64 = 1e-7;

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
/// begins (its overrun), and how far `common` reaches (their overlap). Each is 0 at least. `None`
/// for a zone of no length.
#[must_use]
pub fn overlap_across(a: &Region2, common: &[Region2], zone: &Zone) -> Option<(f64, f64)> {
    let e = way(zone)?;
    let m = zone_middle(zone);
    let reach = loop_box(&a.outer);
    let centre = (reach.min + reach.max) * 0.5;
    let side = if (centre - m).dot(e.perp()) < 0.0 {
        -1.0
    } else {
        1.0
    };
    let n = e.perp() * side;
    let span = |rs: &[Region2]| {
        rs.iter()
            .flat_map(Region2::loops)
            .flat_map(|l| &l.segs)
            .flat_map(|s| extremes(s, &[n]))
            .map(|p| (p - m).dot(n))
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
                (lo.min(v), hi.max(v))
            })
    };
    let ((_, far), (lo, hi)) = (span(std::slice::from_ref(a)), span(common));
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
