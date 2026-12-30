//! Not upstream: the short edges of an imported B-rep that [`super::tolerance_defects`] would make a
//! vertex, but for an edge beside them that holds too little ([`short_edges`]). The check refuses an
//! edge shorter than its tolerance (`SmEdge` test #7): past that size it has no meaning of its own
//! (`docs/validity-and-tolerances.md` §8). Squeezing it moves the end of every edge beside it, by
//! half its length or so, and the heal grows no tolerance: where such an edge already lies off a face
//! by its own gap, the two together can pass what it holds, and the short edge stays.
//!
//! Both are the file's own, so a tolerance may grow to cover them (§8), with a proved bound: this
//! module works out what each edge at the short edge's ends needs. It writes nothing, and what the
//! wider tubes and balls reach is asked of the healed B-rep ([`super::narrow_sides::stay_clear`]).

use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::Point3;
use crate::topology::brep::p1;
use crate::topology::face::p4 as face4;
use crate::topology::{edge, vertex, Brep, EdgeId, VertexId};

use super::narrow_sides::{chord, edge_gap, two_ends, GAP_SHARE, MOST_TO_THE_BODY};
use super::stitch::bounds;
use super::tolerance_defects::{curve_of, midpoint, short_edge_bound, within};

const OP: &str = "heal::short_edges";

/// The fewest edges of a face that keeps its shape without one of them.
const FEWEST_EDGES: usize = 4;

/// What an edge is given, over twice its gap and its end's move. The heal proves the moved curve's gap
/// anew, and its bound can pass the sum of these two by rounding, so some room is needed; one per cent is
/// a choice, far more than rounding takes. It accepts nothing: the heal's own proof does.
const ROOM_FOR_THE_PROOF: f64 = 1.01;

/// A short edge that can become a vertex once the edges beside it hold what they need.
#[derive(Clone, Debug, PartialEq)]
pub struct ShortEdge {
    /// The edge.
    pub edge: EdgeId,
    /// Where its two ends are.
    pub points: [Point3; 2],
    /// A bound of how long it is, mm: twice how far it reaches from its middle.
    pub length: f64,
    /// A bound of how far an edge at its ends lies off a face it bounds, mm.
    pub gap: f64,
    /// Each edge at its ends with the tolerance it needs, mm.
    pub edges: Vec<(EdgeId, f64)>,
    /// The largest of those.
    pub tolerance: f64,
}

/// The edges of `b` among those `refused` tells, which the check refuses for being shorter than their
/// tolerance, that some edge beside them keeps from becoming a vertex; in the order of `b`'s edges.
///
/// Each edge at the short one's ends needs twice the sum of its own proved gap and how far its end
/// moves ([`GAP_SHARE`]), and a hundredth more ([`ROOM_FOR_THE_PROOF`]). The move is from where its curve
/// ends, which can lie off the vertex, and counts as no less than the short edge reaches from its middle.
/// A short edge is left out where every edge beside it holds that already (then
/// something else is in the way), where a gap is not proved, where a tolerance would pass `most` or
/// [`MOST_TO_THE_BODY`], where it would reach another vertex or the whole of an edge beside it, and
/// where a face on it has fewer than four edges and would lose its shape.
///
/// # Errors
///
/// [`crate::error::SolidError::Cancelled`]; those of the topology read and of the gap bound.
pub fn short_edges(
    k: &Kernel,
    b: &Brep,
    refused: &dyn Fn(EdgeId) -> bool,
    most: f64,
) -> Result<Vec<ShortEdge>> {
    let most = most.min(MOST_TO_THE_BODY * b.tolerance());
    let vertices = p1::vertices(b, None)?;
    let mut out = Vec::new();
    for e in p1::edges(b, None)? {
        k.check_cancelled(OP)?;
        if refused(e) {
            out.extend(short_at(k, b, e, most, &vertices)?);
        }
    }
    Ok(out)
}

/// Whether a short edge was made a vertex at each of `places` in the healed `b`: a single vertex lies
/// within the tolerance given there of where the edge's ends were. An edge that stayed still has both
/// of its own there, unless a squeeze of another edge moved one further than that tolerance; any other
/// vertex is over two such tolerances away ([`short_edges`]).
///
/// # Errors
///
/// Those of the topology read.
pub fn made_vertices(b: &Brep, places: &[([Point3; 2], f64)]) -> Result<bool> {
    let mut found = vec![0_usize; places.len()];
    for v in p1::vertices(b, None)? {
        let at = vertex::point(b, v)?;
        for (n, (ends, tolerance)) in found.iter_mut().zip(places) {
            *n += usize::from(ends.iter().any(|p| p.distance(at) <= *tolerance));
        }
    }
    Ok(found.iter().all(|&n| n == 1))
}

/// What the edges beside `short` need ([`short_edges`]).
fn short_at(
    k: &Kernel,
    b: &Brep,
    short: EdgeId,
    most: f64,
    vertices: &[VertexId],
) -> Result<Option<ShortEdge>> {
    let Some(ends) = two_ends(b, short)? else {
        return Ok(None);
    };
    let Ok(reach) = short_edge_bound(b, short, None)? else {
        return Ok(None);
    };
    if !within(reach, edge::tolerance(b, short)?) {
        return Ok(None);
    }
    for f in edge::faces(b, short, None)? {
        if face4::edges(b, f, None, false, None)?.len() < FEWEST_EDGES {
            return Ok(None);
        }
    }
    let [v, w] = ends;
    let points = [vertex::point(b, v)?, vertex::point(b, w)?];
    let [at_v, at_w] = points;
    let middle = midpoint(at_v, at_w);
    let mut beside: Vec<(EdgeId, f64)> = Vec::new();
    for x in ends {
        for e in vertex::edges(b, x, None)?
            .into_iter()
            .filter(|&e| e != short)
        {
            // Every need is at least `reach / GAP_SHARE`, and an edge must be over four times the largest
            // need long (below): one that is not even that long is refused before the costly gap proofs.
            let long = chord(b, e)? > 4.0 * reach / GAP_SHARE;
            if !long || beside.iter().any(|y| y.0 == e) {
                return Ok(None);
            }
            let range = edge::interval(b, e)?;
            let starts = edge::start_end_vertices(b, e)?.0 == Some(x);
            let end = if starts { range.min() } else { range.max() };
            let Ok(moves) = bounds::point_at_curve(middle, curve_of(b, e)?, end) else {
                return Ok(None);
            };
            beside.push((e, moves));
        }
    }
    let mut edges: Vec<(EdgeId, f64)> = Vec::new();
    let (mut gap, mut lacking) = (0.0f64, false);
    for (e, moves) in beside {
        let Some(g) = edge_gap(k, b, e)? else {
            return Ok(None);
        };
        let needs = ROOM_FOR_THE_PROOF * (g + moves.max(reach)) / GAP_SHARE;
        gap = gap.max(g);
        lacking |= needs > edge::tolerance(b, e)?;
        edges.push((e, needs));
    }
    let tolerance = edges.iter().fold(0.0, |t: f64, x| t.max(x.1));
    if !lacking || !within(tolerance, most) {
        return Ok(None);
    }
    for &(e, _) in &edges {
        let long = chord(b, e)? > 4.0 * tolerance;
        if !long {
            return Ok(None);
        }
    }
    for &x in vertices.iter().filter(|x| !ends.contains(x)) {
        let at = vertex::point(b, x)?;
        let own = 2.0 * (tolerance + vertex::tolerance(b, x)?.max(tolerance));
        if !points.iter().all(|p| p.distance(at) > own) {
            return Ok(None);
        }
    }
    Ok(Some(ShortEdge {
        edge: short,
        points,
        length: 2.0 * reach,
        gap,
        edges,
        tolerance,
    }))
}
