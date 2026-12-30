//! Not upstream: the narrow sides of an imported B-rep whose edges lie off their faces by more than
//! half their own length ([`narrow_sides`]): a four-sided face a few thousandths of a millimetre wide
//! whose short edge lies off a face beside it. The tolerance that covers the edge's gap is longer than
//! the edge, and the check refuses such an edge (`SmEdge` test #7): past that size it has no meaning of
//! its own (`docs/validity-and-tolerances.md` §8). Such a side is the one edge its two long edges both
//! are, which is what [`super::tolerance_defects`] makes of it: the short edges squeezed into a vertex
//! each, the long ones made one. But that heal grows no tolerance, and the edges beside the short one,
//! whose gaps are small, hold too little for their ends to move across the side.
//!
//! The gap is the file's own, so a tolerance may grow to cover it (§8), with a proved bound: this
//! module works out what each edge at the side's four corners needs for its own gap and the move of its
//! end. It writes nothing. An edge holds one tolerance along its whole length, so the healed B-rep is
//! asked whether those tubes and balls stay clear of everything else ([`stay_clear`]).

use crate::error::Result;
use crate::geom::tol::LARGE_SMALL_SIZE_RATIO;
use crate::kernel::Kernel;
use crate::math::Point3;
use crate::query::curve_surface_gap::curve_closed_face_gap_bound;
use crate::topology::brep::p1;
use crate::topology::brep::validation::{edge_tube_reaches_trimmed, vertex_ball_reaches};
use crate::topology::face::{p2 as face2, p4 as face4};
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};

use super::tolerance_defects::{b_spline_of, curve_of, short_edge_bound, within};

const OP: &str = "heal::narrow_sides";

/// What an edge's distance from a face, or a vertex's from a curve or face, may be to its tolerance:
/// the check allows half (`SmBrep` tests #0 to #4), and the heal the same.
pub(super) const GAP_SHARE: f64 = 0.5;

/// The scale of the gaps' proofs, as a fraction of the tolerance the edge holds: a tighter bound
/// changes nothing.
const GAP_FLOOR: f64 = 5e-3;

/// The most an edge's tolerance may be to its body's: the check refuses 1000 times
/// (`SmBrep` test #59), here with a hundredth of room.
pub(super) const MOST_TO_THE_BODY: f64 = 0.99 * LARGE_SMALL_SIZE_RATIO;

/// A side that can become one edge once the edges at its corners hold what they need.
#[derive(Clone, Debug, PartialEq)]
pub struct NarrowSide {
    /// Its face.
    pub face: FaceId,
    /// Its four corners.
    pub corners: [VertexId; 4],
    /// Where they are.
    pub points: [Point3; 4],
    /// A bound of how wide it is, mm: twice how far its longer short edge reaches from its middle.
    pub width: f64,
    /// A bound of how far the short edge the check refuses lies off a face it bounds, mm.
    pub gap: f64,
    /// Each edge at its corners with the tolerance it needs, mm.
    pub edges: Vec<(EdgeId, f64)>,
    /// The largest of those.
    pub tolerance: f64,
}

/// The narrow sides of `b`, in the order of its faces. `refused` tells the edges the check refuses for
/// being shorter than their tolerance.
///
/// A narrow side is a face of one loop of four edges between four corners: one of `refused`, its whole
/// curve proved within its own gap of its middle; the opposite one proved shorter than the tolerance
/// the first holds; the ends of the other two over twice that apart. Each edge at a corner
/// needs twice the sum of its own proved gap and how far a corner moves ([`GAP_SHARE`]), and the two
/// long ones, which become one, the larger of theirs. A side is left out where a gap is not proved,
/// where a tolerance would pass `most` or [`MOST_TO_THE_BODY`], or where it would reach another vertex,
/// the side's other end or the whole of an edge that is not one of its ends; so a part no larger than a
/// few times such a tolerance has none. What the tubes reach along their length is [`stay_clear`]'s to
/// tell.
///
/// # Errors
///
/// [`crate::error::SolidError::Cancelled`]; those of the topology read and of the gap bound.
pub fn narrow_sides(
    k: &Kernel,
    b: &Brep,
    refused: &dyn Fn(EdgeId) -> bool,
    most: f64,
) -> Result<Vec<NarrowSide>> {
    let most = most.min(MOST_TO_THE_BODY * b.tolerance());
    let mut out = Vec::new();
    let vertices = p1::vertices(b, None)?;
    for f in p1::faces(b, None)? {
        k.check_cancelled(OP)?;
        let edges = face4::edges(b, f, None, false, None)?;
        let Ok(around) = <[EdgeId; 4]>::try_from(edges) else {
            continue;
        };
        if !around.iter().any(|&e| refused(e)) || face2::loops(b, f, false, None)?.len() != 1 {
            continue;
        }
        // where the check refuses both short edges, the one farther off its faces speaks for the side
        let mut found: Option<NarrowSide> = None;
        for short in around.into_iter().filter(|&e| refused(e)) {
            let side = side_at(k, b, f, around, short, most, &vertices)?;
            if let Some(side) = side.filter(|s| found.as_ref().is_none_or(|x| s.gap > x.gap)) {
                found = Some(side);
            }
        }
        out.extend(found);
    }
    Ok(out)
}

/// A tolerance the kernel holds, as a record states it: the kernel takes half of a record's.
#[must_use]
pub fn stated(tolerance: f64) -> f64 {
    2.0 * tolerance
}

/// An edge's two distinct vertices, `None` for a closed edge.
pub(super) fn two_ends(b: &Brep, e: EdgeId) -> Result<Option<[VertexId; 2]>> {
    Ok(match edge::start_end_vertices(b, e)? {
        (Some(v), Some(w)) if v != w => Some([v, w]),
        _ => None,
    })
}

/// The distance between an edge's ends, 0 for a closed one.
pub(super) fn chord(b: &Brep, e: EdgeId) -> Result<f64> {
    Ok(match two_ends(b, e)? {
        Some([v, w]) => vertex::point(b, v)?.distance(vertex::point(b, w)?),
        None => 0.0,
    })
}

/// The narrow side `f` is, `around` it these edges and `short` the one the check refuses
/// ([`narrow_sides`]).
fn side_at(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    around: [EdgeId; 4],
    short: EdgeId,
    most: f64,
    vertices: &[VertexId],
) -> Result<Option<NarrowSide>> {
    let Some([p, q]) = two_ends(b, short)? else {
        return Ok(None);
    };
    let holds = edge::tolerance(b, short)?;
    let mut across = None;
    let mut long = Vec::new();
    for e in around.into_iter().filter(|&e| e != short) {
        let Some([v, w]) = two_ends(b, e)? else {
            return Ok(None);
        };
        if [v, w].iter().any(|x| *x == p || *x == q) {
            long.push(e);
        } else {
            across = Some((e, [v, w]));
        }
    }
    let (Some((other, [r, t])), [l, m]) = (across, long.as_slice()) else {
        return Ok(None);
    };
    let (l, m) = (*l, *m);
    let (Ok(reach), Ok(other_reach)) = (
        short_edge_bound(b, short, None)?,
        short_edge_bound(b, other, None)?,
    ) else {
        return Ok(None);
    };
    let Some(gap) = edge_gap(k, b, short)? else {
        return Ok(None);
    };
    // (each refuses a NaN too)
    let shaped = reach < gap
        && 2.0 * other_reach < holds
        && chord(b, l)? > 2.0 * holds
        && chord(b, m)? > 2.0 * holds;
    if !shaped {
        return Ok(None);
    }
    let reach = reach.max(other_reach);
    let corners = [p, q, r, t];
    let mut edges: Vec<(EdgeId, f64)> = Vec::new();
    for v in corners {
        for e in vertex::edges(b, v, None)? {
            if edges.iter().any(|x| x.0 == e) {
                continue;
            }
            let Some(g) = edge_gap(k, b, e)? else {
                return Ok(None);
            };
            edges.push((e, (g + reach) / GAP_SHARE));
        }
    }
    let largest = |of: &dyn Fn(EdgeId) -> bool| {
        (edges.iter().filter(|x| of(x.0))).fold(0.0, |t: f64, x| t.max(x.1))
    };
    let (tolerance, both) = (largest(&|_| true), largest(&|e| e == l || e == m));
    for x in edges.iter_mut().filter(|x| x.0 == l || x.0 == m) {
        x.1 = both;
    }
    if !within(tolerance, most) {
        return Ok(None);
    }
    let points = [
        vertex::point(b, p)?,
        vertex::point(b, q)?,
        vertex::point(b, r)?,
        vertex::point(b, t)?,
    ];
    let [at_p, at_q, at_r, at_t] = points;
    // the two ends, and every edge that is not one of them, are more than two such tolerances long
    let room = 4.0 * tolerance;
    let apart = [(at_p, at_r), (at_p, at_t), (at_q, at_r), (at_q, at_t)];
    if !apart.into_iter().all(|(x, y)| x.distance(y) > room) {
        return Ok(None);
    }
    for &(e, _) in edges.iter().filter(|x| x.0 != short && x.0 != other) {
        let long = chord(b, e)? > room;
        if !long {
            return Ok(None);
        }
    }
    for &v in vertices.iter().filter(|v| !corners.contains(v)) {
        let at = vertex::point(b, v)?;
        let own = 2.0 * (tolerance + vertex::tolerance(b, v)?.max(tolerance));
        if !points.iter().all(|x| x.distance(at) > own) {
            return Ok(None);
        }
    }
    Ok(Some(NarrowSide {
        face: f,
        corners,
        points,
        width: 2.0 * reach,
        gap,
        edges,
        tolerance,
    }))
}

/// A proved bound of how far edge `e` lies off the faces it bounds, mm; `None` where one is not
/// enclosed, or for a curve with no spline of its own.
pub(super) fn edge_gap(k: &Kernel, b: &Brep, e: EdgeId) -> Result<Option<f64>> {
    let Some(curve) = b_spline_of(curve_of(b, e)?) else {
        return Ok(None);
    };
    let interval = edge::interval(b, e)?;
    let range = [interval.min(), interval.max()];
    let floor = GAP_FLOOR * edge::tolerance(b, e)?;
    let mut largest = 0.0f64;
    for f in edge::faces(b, e, None)? {
        match curve_closed_face_gap_bound(k, b, f, curve, range, floor)? {
            Some(g) => largest = largest.max(g),
            None => return Ok(None),
        }
    }
    Ok(Some(largest))
}

/// Whether what the edges at each of `places` hold in the healed `b`, and the vertices at both their
/// ends, stays clear of everything they do not bound: an edge's tube along its whole length
/// ([`edge_tube_reaches_trimmed`]) and a vertex's ball ([`vertex_ball_reaches`]). A place is where a
/// side's corners were and the tolerance they were given: a corner moved by less than half of it,
/// and no other vertex is within two ([`narrow_sides`]). A proof that fails counts as reaching. The proof
/// for a tube passes over the faces and edges that share a vertex with its edge, as it does for the
/// tolerance heal and the check, so one that turns back to the middle of the edge is not found. Asked of
/// the healed B-rep, where each of the side's ends is one vertex: before, its corners lie in each
/// other's balls. Only what the proofs keep in `b` is written, so `b` should be a copy.
///
/// # Errors
///
/// As [`edge_tube_reaches_trimmed`].
pub fn stay_clear(k: &Kernel, b: &mut Brep, places: &[([Point3; 4], f64)]) -> Result<bool> {
    let mut edges: Vec<EdgeId> = Vec::new();
    let mut vertices: Vec<VertexId> = Vec::new();
    for v in p1::vertices(b, None)? {
        let at = vertex::point(b, v)?;
        if !places
            .iter()
            .any(|(corners, t)| corners.iter().any(|c| c.distance(at) <= *t))
        {
            continue;
        }
        for e in vertex::edges(b, v, None)? {
            if !edges.contains(&e) {
                edges.push(e);
                vertices.extend(two_ends(b, e)?.into_iter().flatten());
            }
        }
        vertices.push(v);
    }
    vertices.sort_unstable();
    vertices.dedup();
    for e in edges {
        k.check_cancelled(OP)?;
        if edge_tube_reaches_trimmed(k, b, e)? {
            return Ok(false);
        }
    }
    for v in vertices {
        k.check_cancelled(OP)?;
        if vertex_ball_reaches(k, b, v)? {
            return Ok(false);
        }
    }
    Ok(true)
}
