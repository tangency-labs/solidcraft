//! The narrow sides of an imported body that can become one edge once the edges at their corners hold
//! what their gaps ask for (`solidcore::heal::narrow_sides`, where every bound is proved), written on
//! the body's record. Only tolerances are written, no curve, surface, point or pcurve; what makes the
//! side one edge is the heal that follows ([`crate::heal::heal_tolerance_defects`]).

use solidcore::heal::narrow_sides as kernel;
use solidcore::math::Point3;
use solidcore_record::brep::Brep as Record;

use crate::body::Body;
use crate::order::Order;
use crate::session::{measure_body, read_body};
use crate::Result;

/// A side [`widened`] gave the tolerance it needs to become one edge.
#[derive(Clone, Debug, PartialEq)]
pub struct NarrowSide {
    /// Its record face.
    pub face: usize,
    /// A bound of how wide it is, mm.
    pub width: f64,
    /// A bound of how far its short edge lies off a face it bounds, mm.
    pub gap: f64,
    /// The largest tolerance the kernel holds at its corners now, mm (half the record's).
    pub tolerance: f64,
    /// Where its four corners were.
    corners: [Point3; 4],
}

/// `record` with the edges at the corners of each of its narrow sides given the tolerance they need
/// and their vertices at least that, and those sides in the order of their faces; `None` where it has
/// none. `body` and `order` are the record's own, `refused` the edges its check refuses for being
/// shorter than their tolerance (`EdgeId::index`, as the check names them), `most` the largest
/// tolerance the kernel may hold for it, mm.
///
/// Where one of them is more than a 990th of the body's tolerance over, the body's is raised to that
/// (the check's limit is 1000, `SmBrep` test #59), and every edge's and vertex's below it with it.
///
/// # Errors
/// The kernel's (a dangling entity in `order`, a cancel, no fuel).
pub fn widened(
    record: &Record,
    body: &Body,
    order: &Order,
    refused: &[u32],
    most: f64,
) -> Result<Option<(Record, Vec<NarrowSide>)>> {
    if refused.is_empty() {
        return Ok(None);
    }
    let found = read_body("narrow_sides::widened", body, |k, b| {
        let named = |e: solidcore::topology::EdgeId| refused.contains(&e.index());
        kernel::narrow_sides(k, b, &named, most).map(|sides| {
            let least = kernel::least_body_tolerance(&sides);
            Some((sides, least))
        })
    })?;
    let Some((found, least)) = found.filter(|(sides, _)| !sides.is_empty()) else {
        return Ok(None);
    };
    let mut out = record.clone();
    let mut sides = Vec::new();
    for side in found {
        for &(id, tolerance) in &side.edges {
            for (e, _) in (out.edges.iter_mut().zip(&order.edges)).filter(|(_, i)| **i == id) {
                e.tolerance = e.tolerance.max(kernel::stated(tolerance));
                for v in e.vertices {
                    if let Some(v) = out.vertices.get_mut(v as usize) {
                        v.tolerance = v.tolerance.max(e.tolerance);
                    }
                }
            }
        }
        let Some(face) = order.faces.iter().position(|f| *f == side.face) else {
            return Ok(None);
        };
        sides.push(NarrowSide {
            face,
            width: side.width,
            gap: side.gap,
            tolerance: side.tolerance,
            corners: side.points,
        });
    }
    sides.sort_by_key(|s| s.face);
    out.tolerance = out.tolerance.max(kernel::stated(least));
    let least = out.tolerance;
    for t in (out.edges.iter_mut().map(|e| &mut e.tolerance))
        .chain(out.vertices.iter_mut().map(|v| &mut v.tolerance))
    {
        *t = t.max(least);
    }
    Ok(Some((out, sides)))
}

/// Whether what the edges and vertices at each of `sides` hold in the healed `body` is proved clear of
/// everything they do not bound (`solidcore::heal::narrow_sides::stay_clear`), on a copy of it.
///
/// # Errors
/// The kernel's (a cancel, no fuel).
pub fn stay_clear(body: &Body, sides: &[NarrowSide]) -> Result<bool> {
    let places: Vec<_> = sides.iter().map(|s| (s.corners, s.tolerance)).collect();
    measure_body("narrow_sides::stay_clear", body, |k, b| {
        kernel::stay_clear(k, b, &places).map(Some)
    })
    .map(|clear| clear == Some(true))
}
