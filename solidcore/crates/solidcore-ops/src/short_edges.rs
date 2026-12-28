//! The short edges of an imported body that can become a vertex once the edges beside them hold what
//! their gaps ask for (`solidcore::heal::short_edges`, where every bound is proved), written on the
//! body's record as [`crate::narrow_sides`] writes a side's. Only tolerances are written; what makes
//! the edge a vertex is the heal that follows ([`crate::heal::heal_tolerance_defects`]).

use solidcore::heal::short_edges as kernel;
use solidcore::math::Point3;
use solidcore::topology::EdgeId;
use solidcore_record::brep::Brep as Record;

use crate::body::Body;
use crate::narrow_sides::{clear_at, raise};
use crate::order::Order;
use crate::session::read_body;
use crate::Result;

/// An edge [`widened`] gave its neighbours the tolerance to do without.
#[derive(Clone, Debug, PartialEq)]
pub struct ShortEdge {
    /// A bound of how long it is, mm.
    pub length: f64,
    /// A bound of how far an edge beside it lies off a face it bounds, mm.
    pub gap: f64,
    /// The largest tolerance the kernel holds at its ends now, mm (half the record's).
    pub tolerance: f64,
    /// Where its two ends were.
    ends: [Point3; 2],
}

/// `record` with the edges beside each of its short edges given the tolerance they need and their
/// vertices at least that, and those short edges; `None` where it has none. The arguments are
/// [`crate::narrow_sides::widened`]'s.
///
/// # Errors
/// The kernel's (a dangling entity in `order`, a cancel, no fuel).
pub fn widened(
    record: &Record,
    body: &Body,
    order: &Order,
    refused: &[u32],
    most: f64,
) -> Result<Option<(Record, Vec<ShortEdge>)>> {
    if refused.is_empty() {
        return Ok(None);
    }
    let found = read_body("short_edges::widened", body, |k, b| {
        let named = |e: EdgeId| refused.contains(&e.index());
        kernel::short_edges(k, b, &named, most).map(Some)
    })?;
    let Some(found) = found.filter(|edges| !edges.is_empty()) else {
        return Ok(None);
    };
    let mut out = record.clone();
    let mut edges = Vec::new();
    for e in found {
        raise(&mut out, order, &e.edges);
        edges.push(ShortEdge {
            length: e.length,
            gap: e.gap,
            tolerance: e.tolerance,
            ends: e.points,
        });
    }
    Ok(Some((out, edges)))
}

/// Whether what the edges and vertices hold where each of `edges` was in the healed `body` is proved
/// clear of everything they do not bound ([`crate::narrow_sides::stay_clear`]).
///
/// # Errors
/// The kernel's (a cancel, no fuel).
pub fn stay_clear(body: &Body, edges: &[ShortEdge]) -> Result<bool> {
    let places: Vec<_> = (edges.iter())
        .map(|e| {
            let [p, q] = e.ends;
            ([p, q, p, q], e.tolerance)
        })
        .collect();
    clear_at(body, &places)
}
