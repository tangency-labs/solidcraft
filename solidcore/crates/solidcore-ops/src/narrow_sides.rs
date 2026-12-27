//! The narrow sides of an imported body whose edges lie off their faces by about their own length
//! ([`widened`]): a four-sided face a few thousandths of a millimetre wide whose short edge lies
//! off a face beside it. The edge's tolerance covers its gap and so its whole length, and past that
//! size the edge no longer has a meaning of its own (docs/validity-and-tolerances.md §8). Such a side
//! is the one edge its two long edges both are, which is what the heal makes of it
//! ([`crate::heal::heal_tolerance_defects`]: the short edges squeezed into a vertex each, the long
//! ones made one). But the heal grows no tolerance, and the edges beside the short one, whose gaps
//! are small, hold too little for their ends to move across the gap.
//!
//! The gap is the file's own, so a tolerance may grow to cover it (§8), with a proved bound: every
//! edge at the side's four corners is given the tolerance its end needs once moved. Only those
//! tolerances are written. No curve, surface, point or pcurve changes, and nothing away from the side.

use solidcore::heal::tolerance_defects::short_edge_bound;
use solidcore_record::brep::{Brep as Record, Curve, Edge, Loop};

use crate::body::Body;
use crate::curve_gap::GapCurve;
use crate::order::Order;
use crate::session::read_body;
use crate::Result;

/// What a vertex's tolerance is to its distance from a face it is on: the check holds that distance
/// to a quarter of the tolerance (`SmBrep` tests #1 and #3).
const VERTEX_GAP_SHARE: f64 = 0.25;

/// The most an edge's tolerance may be to its body's, with the heal's 1% margin under the check's
/// limit (`SmBrep` test #59: 1000).
const MOST_TO_THE_BODY: f64 = 990.0;

/// The scale of the gaps' proofs, as a fraction of the tolerance the edge holds: a tighter bound
/// changes nothing.
const GAP_FLOOR: f64 = 1e-2;

/// A side [`widened`] gave the tolerance it needs to become one edge.
#[derive(Clone, Debug, PartialEq)]
pub struct NarrowSide {
    /// Its record face.
    pub face: usize,
    /// A bound of how wide it is, mm: twice how far its longer short edge reaches from its middle.
    pub width: f64,
    /// A bound of how far the edges at its corners lie off their faces, mm.
    pub gap: f64,
    /// The tolerance those edges and corners now hold, mm.
    pub tolerance: f64,
}

/// `record` with the edges at the corners of each of its narrow sides given the tolerance they need
/// (module docs), and those sides; `None` where it has none. `body` and `order` are the record's own.
///
/// A narrow side is a face of one loop of four edges between four corners, two opposite ones each
/// proved shorter than the tolerance the short edge already holds, the other two not. The tolerance is
/// four times the largest proved gap of the edges at its corners plus how far a corner moves
/// ([`VERTEX_GAP_SHARE`]). A side is left as it is where a gap is not proved, where that tolerance is
/// past `most`, or where it reaches what it does not bound: another vertex of the body, or the whole
/// of an edge that is no part of the side's two ends.
///
/// The body's tolerance is raised only where the ratio to an edge's asks for it
/// ([`MOST_TO_THE_BODY`]); every edge and vertex then holds at least that.
///
/// # Errors
/// The kernel's (a dangling entity in `order`, a cancel, no fuel).
pub fn widened(
    record: &Record,
    body: &Body,
    order: &Order,
    most: f64,
) -> Result<Option<(Record, Vec<NarrowSide>)>> {
    // A side has an edge no longer than its tolerance: most bodies have none, told by the corners.
    if !record
        .edges
        .iter()
        .any(|e| chord(record, e).is_some_and(|c| c < e.tolerance))
    {
        return Ok(None);
    }
    let reach = reaches(body, order)?;
    let mut out = record.clone();
    let mut sides = Vec::new();
    for (face, f) in record.faces.iter().enumerate() {
        let [Loop::Edges { edges }] = f.loops.as_slice() else {
            continue;
        };
        let [a, b, c, d] = edges.as_slice() else {
            continue;
        };
        let around = [a.edge, b.edge, c.edge, d.edge];
        let Some(ends) = narrow_ends(record, &reach, around) else {
            continue;
        };
        if let Some(side) = widen(record, body, order, &reach, face, ends, most, &mut out)? {
            sides.push(side);
        }
    }
    if sides.is_empty() {
        return Ok(None);
    }
    let widest = sides.iter().map(|s| s.tolerance).fold(0.0, f64::max);
    out.tolerance = out.tolerance.max(widest / MOST_TO_THE_BODY);
    let least = out.tolerance;
    for t in (out.edges.iter_mut().map(|e| &mut e.tolerance))
        .chain(out.vertices.iter_mut().map(|v| &mut v.tolerance))
    {
        *t = t.max(least);
    }
    Ok(Some((out, sides)))
}

/// The two ends of a narrow side: its short edges and their corners.
struct Ends {
    edges: [u32; 2],
    corners: [u32; 4],
    /// How far the longer one reaches from its middle: a bound, mm.
    reach: f64,
}

/// The distance between an edge's two vertices, mm; `None` for a closed one.
fn chord(record: &Record, e: &Edge) -> Option<f64> {
    let [v, w] = e.vertices;
    let (p, q) = (
        record.vertices.get(v as usize)?,
        record.vertices.get(w as usize)?,
    );
    (v != w).then(|| distance(p.point, q.point))
}

fn distance([a, b, c]: [f64; 3], [x, y, z]: [f64; 3]) -> f64 {
    let (dx, dy, dz) = (a - x, b - y, c - z);
    (dx * dx + dy * dy + dz * dz).sqrt()
}

/// How far each record edge's whole curve reaches from the middle of its two vertices, a proved
/// bound ([`short_edge_bound`]): an edge is no longer than twice it only where it is that short from
/// end to end, never where its ends alone are close. `None` for a closed edge, or one not enclosed.
fn reaches(body: &Body, order: &Order) -> Result<Vec<Option<f64>>> {
    read_body("narrow_sides::reaches", body, |_, b| {
        order
            .edges
            .iter()
            .map(|&e| short_edge_bound(b, e, None).map(std::result::Result::ok))
            .collect::<solidcore::Result<Vec<_>>>()
            .map(Some)
    })
    .map(Option::unwrap_or_default)
}

/// The ends of the face whose loop runs `around`, where it is a narrow side ([`widened`]).
fn narrow_ends(record: &Record, reach: &[Option<f64>], around: [u32; 4]) -> Option<Ends> {
    let edge = |i: u32| record.edges.get(i as usize);
    let reach = |i: u32| reach.get(i as usize).copied().flatten();
    let [a, b, c, d] = around;
    [([a, c], [b, d]), ([b, d], [a, c])]
        .into_iter()
        .find_map(|(ends, long)| {
            let [s, o] = ends;
            let holds = edge(s)?.tolerance.max(edge(o)?.tolerance);
            let far = reach(s)?.max(reach(o)?);
            // (a long edge whose reach is not known is not known to be short)
            let long = long
                .into_iter()
                .all(|i| reach(i).is_none_or(|r| 2.0 * r > holds));
            let ([p, q], [r, t]) = (edge(s)?.vertices, edge(o)?.vertices);
            let corners = [p, q, r, t];
            let apart = (corners.iter().enumerate())
                .all(|(i, v)| corners.iter().skip(i + 1).all(|w| w != v));
            (long && apart && 2.0 * far < holds).then_some(Ends {
                edges: ends,
                corners,
                reach: far,
            })
        })
}

/// Gives the edges at the corners of `face`, a narrow side with these `ends`, their tolerance in
/// `out`; `None`, nothing written, where [`widened`] leaves the side as it is.
#[allow(clippy::too_many_arguments)]
fn widen(
    record: &Record,
    body: &Body,
    order: &Order,
    reach: &[Option<f64>],
    face: usize,
    ends: Ends,
    most: f64,
    out: &mut Record,
) -> Result<Option<NarrowSide>> {
    let at_corners: Vec<usize> = (record.edges.iter().enumerate())
        .filter(|(_, e)| e.vertices.iter().any(|v| ends.corners.contains(v)))
        .map(|(i, _)| i)
        .collect();
    let mut gap = 0.0f64;
    for &i in &at_corners {
        match edge_gap(record, body, order, i)? {
            Some(g) => gap = gap.max(g),
            None => return Ok(None),
        }
    }
    let tolerance = (gap + ends.reach) / VERTEX_GAP_SHARE;
    // (refuses a NaN too)
    if !(tolerance <= most && is_clear(record, reach, &ends, &at_corners, tolerance)) {
        return Ok(None);
    }
    for i in at_corners {
        if let Some(e) = out.edges.get_mut(i) {
            e.tolerance = e.tolerance.max(tolerance);
        }
    }
    for v in ends.corners {
        if let Some(v) = out.vertices.get_mut(v as usize) {
            v.tolerance = v.tolerance.max(tolerance);
        }
    }
    Ok(Some(NarrowSide {
        face,
        width: 2.0 * ends.reach,
        gap,
        tolerance,
    }))
}

/// Whether `tolerance` round the corners reaches no other vertex's own, nor the whole of an edge at a
/// corner that is not one of the side's two ends.
fn is_clear(
    record: &Record,
    reach: &[Option<f64>],
    ends: &Ends,
    at_corners: &[usize],
    tolerance: f64,
) -> bool {
    let corners: Vec<[f64; 3]> = (ends.corners.iter())
        .filter_map(|v| record.vertices.get(*v as usize).map(|v| v.point))
        .collect();
    let vertices = (record.vertices.iter().zip(0u32..))
        .filter(|(_, i)| !ends.corners.contains(i))
        .all(|(v, _)| {
            (corners.iter()).all(|c| distance(*c, v.point) > tolerance + v.tolerance.max(tolerance))
        });
    let edges = (at_corners.iter())
        .filter(|i| !ends.edges.iter().any(|e| *e as usize == **i))
        .all(|i| {
            reach
                .get(*i)
                .copied()
                .flatten()
                .is_none_or(|r| r > tolerance)
        });
    vertices && edges
}

/// A proved bound of how far record edge `edge` lies off the faces it bounds, mm: the largest over
/// its uses. `None` where one is not enclosed, or for a curve with no exact spline (a traced
/// intersection, a polyline).
fn edge_gap(record: &Record, body: &Body, order: &Order, edge: usize) -> Result<Option<f64>> {
    let Some(e) = record.edges.get(edge) else {
        return Ok(None);
    };
    let Some((curve, interval)) = spline_of(e)? else {
        return Ok(None);
    };
    let floor = GAP_FLOOR * e.tolerance;
    let mut largest = 0.0f64;
    for u in &e.uses {
        match body.curve_face_gap_bound(order, u.face as usize, &curve, interval, floor)? {
            Some(g) => largest = largest.max(g),
            None => return Ok(None),
        }
    }
    Ok(Some(largest))
}

/// The edge's curve as a spline, with its interval there.
fn spline_of(e: &Edge) -> Result<Option<(GapCurve, [f64; 2])>> {
    match e.parameters() {
        // the line is start + t (end - start): a spline of degree 1 on [0, 1], carried over the interval
        Curve::Line { start, end } => {
            let [t0, t1] = e.interval;
            let at = |t: f64| {
                let [a, b, c] = *start;
                let [x, y, z] = *end;
                [a + t * (x - a), b + t * (y - b), c + t * (z - c)]
            };
            let line = Curve::Spline {
                knots: vec![t0, t0, t1, t1],
                points: vec![at(t0), at(t1)],
            };
            Ok(GapCurve::new(&line).map(|c| (c, e.interval)))
        }
        c @ (Curve::Circle { .. } | Curve::Ellipse { .. }) => GapCurve::of_conic(c, e.interval),
        c => Ok(GapCurve::new(c).map(|c| (c, e.interval))),
    }
}
