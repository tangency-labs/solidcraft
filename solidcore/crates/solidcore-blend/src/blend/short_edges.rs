//! Which blends asked together are built apart, where an edge between two of them is so short that
//! the corners at its ends take all of it.
//!
//! Not upstream (solidcore's; tangency-labs/solidcraft#17995). The rim of a face is blended, and
//! one edge of the rim is shorter than what the blends beside it take of it: the top of a block
//! with a small chamfer on an upright, every top edge rounded by more than the chamfer. The ball
//! rolls from one long edge straight on to the next and never touches the short side:
//! ```text
//!        top                          top
//!   ___________                  ___________
//!              \  short edge               /\   the long edges' blends meet here,
//!               |                         |  |  the short side ends in the point below
//! ```
//! The blends' own corners have nothing left of the short edge to end on, and the kernel refuses
//! them together.
//!
//! Every blend here is of a convex edge and so only takes material off, and at a corner of two
//! blended edges with a convex third one the material taken by both together is what the one or
//! the other takes alone: the surfaces cross, and what lies outside of either goes. So the body
//! blended in groups, each on a copy, and the copies intersected is the body with all of them
//! blended, wherever the groups part at such corners. [`groups`] lays the groups out so that no
//! short edge has both of the corners that take it in one group with the rest of the rim:
//! - a short edge with a corner at both ends makes a group with its two neighbours, the open
//!   chain of three that the kernel builds;
//! - one that runs on smoothly at one end (a flat that goes over into an arc) parts from the
//!   neighbour at its other end, which gets a group of its own.
//!
//! Edges that run smoothly into each other stay in one group. What a corner takes of an edge is
//! worked out in the plane of the two edges, from the angle between them and how far each blend
//! reaches from its edge: `(p + e cos a) / sin a`, `e` and `p` the reaches on the edge and its
//! neighbour, `a` the angle between them. It only selects the edges; whether the groups build is
//! for the caller to see.

use crate::blend::blend_corner::end::leaving_vertex;
use crate::blend::chamfer_side::outward;
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::Point3;
use crate::topology::{edge, vertex, Brep, EdgeId, VertexId};

/// The cosine under which two edges leaving a vertex run smoothly into each other: ten degrees
/// off a straight line is a corner.
const SMOOTH: f64 = -0.985;

/// One end of a picked edge.
#[derive(Debug, Clone, Copy, PartialEq)]
enum End {
    /// No other picked edge ends there.
    Free,
    /// The picked edge at this place in the picks runs on smoothly.
    Smooth(usize),
    /// A corner with the picked edge at place `with`, which takes `takes` of this edge.
    Corner { with: usize, takes: f64 },
    /// Anything else: more picked edges, more edges, a concave third edge.
    Other,
}

/// The kind of blend and its size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Size {
    /// A round of this radius.
    Radius(f64),
    /// A chamfer of this distance along both faces.
    Distance(f64),
}

/// Five points of each of `picks`, evenly along its curve's parameter from end to end, by which it is
/// known again though its ends stay where they are (an arc in the place of another); `None` where
/// one has no curve.
///
/// # Errors
/// The kernel's errors from the edge lookups and the evaluations.
pub fn along(k: &Kernel, b: &Brep, picks: &[EdgeId]) -> Result<Option<Vec<[Point3; 5]>>> {
    let mut found = Vec::with_capacity(picks.len());
    for &e in picks {
        let record = b.edge(e)?;
        let Some(curve) = record.curve.as_ref() else {
            return Ok(None);
        };
        let mut points = [Point3::ZERO; 5];
        for (at, t) in points.iter_mut().zip([0.0, 0.25, 0.5, 0.75, 1.0]) {
            *at = curve.evaluate_point(k, record.interval.evaluate(t))?;
        }
        found.push(points);
    }
    Ok(Some(found))
}

/// How far the blend of `e` reaches from the edge along its faces at `v`; `None` where `e` is not
/// between two faces.
fn reach(k: &Kernel, b: &mut Brep, e: EdgeId, v: VertexId, size: Size) -> Result<Option<f64>> {
    let radius = match size {
        Size::Distance(d) => return Ok(Some(d)),
        Size::Radius(r) => r,
    };
    let faces = edge::faces(b, e, None)?;
    let &[one, other] = faces.as_slice() else {
        return Ok(None);
    };
    let (Some(u0), Some(u1)) = (
        edge::edgeuse_of_face(b, e, Some(one))?,
        edge::edgeuse_of_face(b, e, Some(other))?,
    ) else {
        return Ok(None);
    };
    let at_start = edge::start_vertex(b, e)? == Some(v);
    let t = b
        .edge(e)?
        .interval
        .evaluate(if at_start { 0.0 } else { 1.0 });
    let (_, n0) = outward(k, b, u0, t)?;
    let (_, n1) = outward(k, b, u1, t)?;
    // the tangent of half the ball's turn from the one face to the other
    Ok(Some(radius * (n0 - n1).length() / (n0 + n1).length()))
}

/// The end of pick `index` at `v`.
fn end_at(
    k: &Kernel,
    b: &mut Brep,
    picks: &[EdgeId],
    index: usize,
    v: VertexId,
    size: Size,
) -> Result<End> {
    let Some(&e) = picks.get(index) else {
        return Ok(End::Other);
    };
    let around = vertex::edges(b, v, None)?;
    let others: Vec<usize> = picks
        .iter()
        .enumerate()
        .filter(|&(i, p)| i != index && around.contains(p))
        .map(|(i, _)| i)
        .collect();
    let with = match others.as_slice() {
        [] => return Ok(End::Free),
        &[with] => with,
        _ => return Ok(End::Other),
    };
    let Some(&p) = picks.get(with) else {
        return Ok(End::Other);
    };
    let (Some(along), Some(beside)) = (leaving_vertex(k, b, e, v)?, leaving_vertex(k, b, p, v)?)
    else {
        return Ok(End::Other);
    };
    let cos = along.dot(beside);
    if cos < SMOOTH {
        return Ok(End::Smooth(with));
    }
    if around.len() != 3 {
        return Ok(End::Other);
    }
    for third in around.into_iter().filter(|x| !picks.contains(x)) {
        if is_concave_edge(k, b, third)? {
            return Ok(End::Other);
        }
    }
    let sin = along.cross(beside).length();
    let (Some(own), Some(next)) = (reach(k, b, e, v, size)?, reach(k, b, p, v, size)?) else {
        return Ok(End::Other);
    };
    let takes = (next + own * cos) / sin;
    Ok(if takes.is_finite() {
        End::Corner { with, takes }
    } else {
        End::Other
    })
}

/// `seed` and every pick that runs smoothly into one of it, in the order of the picks.
fn run_of(ends: &[[End; 2]], seed: &[usize]) -> Vec<usize> {
    let mut run = seed.to_vec();
    let mut next = 0;
    while let Some(&i) = run.get(next) {
        next += 1;
        for end in ends.get(i).into_iter().flatten() {
            if let &End::Smooth(j) = end {
                if !run.contains(&j) {
                    run.push(j);
                }
            }
        }
    }
    run.sort_unstable();
    run
}

/// The groups, by place in `picks`, in which the blends of one `size` on `picks` are built apart
/// (the module's note); `None` where no edge of them is taken whole by its corners, an edge is
/// concave, or the groups would part anywhere but at a corner of two of them with a convex third
/// edge. A pick may be in several groups; none holds them all.
///
/// # Errors
/// The kernel's errors from the topology walks and the evaluations; a cancellation.
pub fn groups(
    k: &Kernel,
    b: &mut Brep,
    picks: &[EdgeId],
    size: Size,
) -> Result<Option<Vec<Vec<usize>>>> {
    let mut ends = Vec::with_capacity(picks.len());
    let mut lengths = Vec::with_capacity(picks.len());
    for (i, &e) in picks.iter().enumerate() {
        k.check_cancelled("short_edges")?;
        let (Some(v0), Some(v1)) = edge::start_end_vertices(b, e)? else {
            return Ok(None);
        };
        if v0 == v1 || is_concave_edge(k, b, e)? {
            return Ok(None);
        }
        ends.push([
            end_at(k, b, picks, i, v0, size)?,
            end_at(k, b, picks, i, v1, size)?,
        ]);
        lengths.push((vertex::point(b, v1)? - vertex::point(b, v0)?).length());
    }
    let mut found: Vec<Vec<usize>> = Vec::new();
    // the picks that are not needed in the rest: those a group has at both of their ends
    let mut apart: Vec<usize> = Vec::new();
    for (i, (end, &length)) in ends.iter().zip(&lengths).enumerate() {
        match *end {
            [End::Corner { with: p, takes: a }, End::Corner { with: q, takes: c }]
                if p != q && length <= a + c =>
            {
                found.push(run_of(&ends, &[p, i, q]));
                apart.extend([p, i, q]);
            }
            [End::Corner { with, takes }, End::Smooth(_)]
            | [End::Smooth(_), End::Corner { with, takes }]
                if length <= takes =>
            {
                let run = run_of(&ends, &[with]);
                apart.extend(&run);
                found.push(run);
            }
            _ => {}
        }
    }
    if found.is_empty() {
        return Ok(None);
    }
    let rest: Vec<usize> = (0..picks.len()).filter(|i| !apart.contains(i)).collect();
    if !rest.is_empty() {
        found.push(run_of(&ends, &rest));
    }
    found.sort();
    found.dedup();
    if found.len() < 2 || found.iter().any(|g| g.len() == picks.len()) {
        return Ok(None);
    }
    // two picks that meet are in one group, or part at a corner
    for (i, end) in ends.iter().enumerate() {
        let alone = |j: usize| !found.iter().any(|g| g.contains(&i) && g.contains(&j));
        for end in end {
            match *end {
                End::Free | End::Corner { .. } => {}
                End::Smooth(j) if !alone(j) => {}
                End::Smooth(_) | End::Other => return Ok(None),
            }
        }
    }
    Ok(Some(found))
}
