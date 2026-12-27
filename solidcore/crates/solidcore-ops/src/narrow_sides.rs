//! The narrow sides of an imported body whose edges lie off their faces by more than half their own
//! length ([`widened`]): a four-sided face a few thousandths of a millimetre wide whose short edge lies
//! off a face beside it. The tolerance that covers the edge's gap is longer than the edge, and the
//! check refuses such an edge (`SmEdge` test #7): past that size it has no meaning of its own
//! (docs/validity-and-tolerances.md §8). Such a side is the one edge its two long edges both are, which
//! is what the heal makes of it ([`crate::heal::heal_tolerance_defects`]: the short edges squeezed into
//! a vertex each, the long ones made one). But the heal grows no tolerance, and the edges beside the
//! short one, whose gaps are small, hold too little for their ends to move across the side.
//!
//! The gap is the file's own, so a tolerance may grow to cover it (§8), with a proved bound: each edge
//! at the side's four corners is given what its own gap and the move of its end ask for. An edge holds
//! one tolerance along its whole length, so the healed body is asked whether those tubes and balls stay
//! clear of everything else ([`stays_clear`]). Only tolerances are written, no curve, surface, point or
//! pcurve. In a body whose own tolerance is under a 990th of one of them, the body's is raised to that,
//! and so is every edge's and vertex's below it.

use solidcore::heal::tolerance_defects::short_edge_bound;
use solidcore::topology::brep::validation::{edge_tube_reaches_trimmed, vertex_ball_reaches};
use solidcore_record::brep::{Brep as Record, Curve, Edge, Loop};

use crate::body::Body;
use crate::curve_gap::GapCurve;
use crate::order::Order;
use crate::session::{read_body, with_body};
use crate::Result;

/// What a vertex's distance from a curve or face it is on may be to its record tolerance: the kernel
/// holds half a record tolerance, and the check allows a gap of half of that (`SmBrep` tests #0 to #3).
const VERTEX_GAP_SHARE: f64 = 0.25;

/// The most an edge's tolerance may be to its body's, with the heal's 1% margin under the check's
/// limit (`SmBrep` test #59: 1000).
const MOST_TO_THE_BODY: f64 = 990.0;

/// The scale of the gaps' proofs, as a fraction of the tolerance the edge holds (at most three times
/// its gap as the reader gives it): the proved bound is then under a hundredth above the gap.
const GAP_FLOOR: f64 = 2.5e-3;

/// The check refuses an edge shorter than twice its gap. A side is taken where its edge is shorter by
/// more than the hundredth the gap's bound may be over it ([`GAP_FLOOR`]), so never one that passes.
const SURELY_SHORT: f64 = 0.99;

/// A side [`widened`] gave the tolerance it needs to become one edge.
#[derive(Clone, Debug, PartialEq)]
pub struct NarrowSide {
    /// Its record face.
    pub face: usize,
    /// A bound of how wide it is, mm: twice how far its longer short edge reaches from its middle.
    pub width: f64,
    /// A bound of how far its short edge lies off a face it bounds, mm.
    pub gap: f64,
    /// The largest tolerance the edges and vertices at its corners now hold, mm.
    pub tolerance: f64,
    /// Where its four corners are.
    pub corners: [[f64; 3]; 4],
}

/// `record` with the edges at the corners of each of its narrow sides given the tolerance they need
/// (module docs), and those sides; `None` where it has none. `body` and `order` are the record's own.
///
/// A narrow side is a face of one loop of four edges between four corners: one edge proved shorter than
/// twice its proved gap (the check refuses it), the opposite one proved shorter than the tolerance the
/// first holds, the other two not. Each edge at a corner is given four times its own proved gap plus
/// how far a corner moves ([`VERTEX_GAP_SHARE`]), the two long ones, which become one, the larger of
/// theirs, and a corner the largest of its edges'. A side is left as it is where a gap is not proved,
/// where a tolerance would pass `most`, or where it reaches another vertex, the side's other end or the
/// whole of an edge that is no part of its ends. What the tubes reach along their length is
/// [`stays_clear`]'s to tell, of the healed body.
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
        if let Some(side) = widen(record, body, order, face, ends, most, &mut out)? {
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
    /// The short edge first whose own gap is to be longer than half of it.
    edges: [u32; 2],
    long: [u32; 2],
    corners: [u32; 4],
    /// How far each short edge reaches from its middle: bounds, mm.
    reach: [f64; 2],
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
/// bound ([`short_edge_bound`]): it is small only where the edge is short from end to end, never where
/// its ends alone are close. `None` for a closed edge, or one not enclosed.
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

/// The ends of the face whose loop runs `around`, where its shape is a narrow side's ([`widened`]).
fn narrow_ends(record: &Record, reach: &[Option<f64>], around: [u32; 4]) -> Option<Ends> {
    let edge = |i: u32| record.edges.get(i as usize);
    let reach = |i: u32| reach.get(i as usize).copied().flatten();
    let [a, b, c, d] = around;
    [([a, c], [b, d]), ([b, d], [a, c]), ([c, a], [d, b]), ([d, b], [c, a])]
        .into_iter()
        .filter_map(|(edges, long)| {
            let [s, o] = edges;
            let holds = edge(s)?.tolerance;
            let far = [reach(s)?, reach(o)?];
            let apart = |i: u32| edge(i).and_then(|e| chord(record, e)).is_some_and(|c| c > holds);
            let ([p, q], [r, t]) = (edge(s)?.vertices, edge(o)?.vertices);
            let corners = [p, q, r, t];
            let distinct = (corners.iter().enumerate())
                .all(|(i, v)| corners.iter().skip(i + 1).all(|w| w != v));
            let short = far.into_iter().all(|r| 2.0 * r < holds);
            (short && distinct && long.into_iter().all(apart)).then_some(Ends {
                edges,
                long,
                corners,
                reach: far,
            })
        })
        // the one of its two short edges that holds more, whose gap is the larger
        .reduce(|x, y| {
            let holds = |e: &Ends| edge(e.edges[0]).map_or(0.0, |e| e.tolerance);
            if holds(&y) > holds(&x) { y } else { x }
        })
}

/// Gives the edges at the corners of `face`, a side of a narrow one's shape with these `ends`, their
/// tolerance in `out`; `None`, nothing written, where [`widened`] leaves the side as it is.
fn widen(
    record: &Record,
    body: &Body,
    order: &Order,
    face: usize,
    ends: Ends,
    most: f64,
    out: &mut Record,
) -> Result<Option<NarrowSide>> {
    let [short, _] = ends.edges;
    let [short_reach, other_reach] = ends.reach;
    let Some(gap) = edge_gap(record, body, order, short as usize)? else {
        return Ok(None);
    };
    // (refuses a NaN too)
    if !(short_reach < SURELY_SHORT * gap) {
        return Ok(None);
    }
    let reach = short_reach.max(other_reach);
    let mut wide: Vec<(usize, f64)> = Vec::new();
    for (i, _) in (record.edges.iter().enumerate())
        .filter(|(_, e)| e.vertices.iter().any(|v| ends.corners.contains(v)))
    {
        let Some(g) = edge_gap(record, body, order, i)? else {
            return Ok(None);
        };
        wide.push((i, (g + reach) / VERTEX_GAP_SHARE));
    }
    let is_long = |i: usize| ends.long.iter().any(|l| *l as usize == i);
    let long = (wide.iter().filter(|w| is_long(w.0))).fold(0.0, |m: f64, w| m.max(w.1));
    for w in wide.iter_mut().filter(|w| is_long(w.0)) {
        w.1 = long;
    }
    let tolerance = wide.iter().fold(0.0, |m: f64, w| m.max(w.1));
    let corners = ends
        .corners
        .map(|v| record.vertices.get(v as usize).map(|v| v.point));
    let [Some(p), Some(q), Some(r), Some(t)] = corners else {
        return Ok(None);
    };
    let corners = [p, q, r, t];
    if !(tolerance <= most && is_clear(record, &ends, &corners, &wide, tolerance)) {
        return Ok(None);
    }
    for &(i, t) in &wide {
        let Some(e) = out.edges.get_mut(i) else {
            continue;
        };
        e.tolerance = e.tolerance.max(t);
        let (holds, at) = (e.tolerance, e.vertices);
        for v in at {
            if let Some(v) = out.vertices.get_mut(v as usize) {
                v.tolerance = v.tolerance.max(holds);
            }
        }
    }
    Ok(Some(NarrowSide {
        face,
        width: 2.0 * reach,
        gap,
        tolerance,
        corners,
    }))
}

/// Whether `tolerance` round the corners reaches no other vertex's own, nor the side's other end, nor
/// the whole of an edge of `wide` that is not one of the side's two ends.
fn is_clear(
    record: &Record,
    ends: &Ends,
    corners: &[[f64; 3]; 4],
    wide: &[(usize, f64)],
    tolerance: f64,
) -> bool {
    let [p, q, r, t] = *corners;
    let across = [(p, r), (p, t), (q, r), (q, t)]
        .into_iter()
        .all(|(a, b)| distance(a, b) > 2.0 * tolerance);
    let vertices = (record.vertices.iter().zip(0u32..))
        .filter(|(_, i)| !ends.corners.contains(i))
        .all(|(v, _)| {
            (corners.iter()).all(|c| distance(*c, v.point) > tolerance + v.tolerance.max(tolerance))
        });
    let edges = (wide.iter())
        .filter(|(i, _)| !ends.edges.iter().any(|e| *e as usize == *i))
        .all(|(i, _)| {
            (record.edges.get(*i).and_then(|e| chord(record, e)))
                .is_some_and(|c| c > 2.0 * tolerance)
        });
    across && vertices && edges
}

/// Whether what the edges and vertices at each of `sides` hold in the healed `body` (`record` and
/// `order` are its own) stays clear of everything they do not bound: the kernel's proofs of an edge's
/// tube along its whole length and of a vertex's ball, the ones its own repair of gaps asks for. A
/// proof that fails counts as reaching. They are asked of the healed body, where the side's two ends
/// are one vertex each: before, each corner lies in the other's ball. The body is left as it was.
///
/// # Errors
/// The kernel's (a dangling entity in `order`, a cancel, no fuel).
pub fn stays_clear(
    record: &Record,
    body: &Body,
    order: &Order,
    sides: &[NarrowSide],
) -> Result<bool> {
    let at_a_side: Vec<bool> = (record.vertices.iter())
        .map(|v| {
            (sides.iter()).any(|s| {
                s.corners
                    .iter()
                    .any(|c| distance(*c, v.point) <= s.tolerance)
            })
        })
        .collect();
    let at = |v: u32| at_a_side.get(v as usize).copied().unwrap_or(false);
    let edges: Vec<_> = (record.edges.iter().zip(&order.edges))
        .filter(|(e, _)| e.vertices.iter().any(|v| at(*v)))
        .map(|(e, id)| (e.vertices, *id))
        .collect();
    let vertices: Vec<_> = (order.vertices.iter().zip(0u32..))
        .filter(|(_, i)| edges.iter().any(|(ends, _)| ends.contains(i)))
        .map(|(id, _)| *id)
        .collect();
    let reaches = with_body("narrow_sides::stays_clear", body, |k, b| {
        for &(_, e) in &edges {
            if b.with_rollback_untouched(|b| edge_tube_reaches_trimmed(k, b, e), |_| false)? {
                return Ok(Some(true));
            }
        }
        for &v in &vertices {
            if b.with_rollback_untouched(|b| vertex_ball_reaches(k, b, v), |_| false)? {
                return Ok(Some(true));
            }
        }
        Ok(Some(false))
    })?;
    Ok(reaches == Some(false))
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
