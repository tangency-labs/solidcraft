//! (not upstream) The plan of a round whose convex rim touches the foot of a wall standing on
//! the rim's face and runs on past it, for an application that builds the rim's round first and
//! the foot's on what it leaves.
//!
//! Upstream: none. A post as wide as the bar it stands on, away from the bar's end: each long
//! rim comes in along the bar, touches the post's foot tangentially at a point `V` and leaves
//! again. Four edge ends meet at `V`: the rim's two (convex, running straight on into each
//! other) and the foot's two (concave, likewise), and either side of `V` the bar's top closes
//! to a point between a rim's end and a foot's end.
//!
//! **The shape.** At the bar's end the same rim stops at the post, and only one side of `V` has
//! a top face. That corner is the Roll-over's cusp
//! ([`RollOverKind::Cusp`](crate::blend::blend_corner::rollover::RollOverKind::Cusp)): the
//! convex round goes first and is cut off by the wall carried on down, then the concave round's
//! ball rolls off the top onto the convex round and down it, and dies out where that round meets
//! the wall's tangent line. Away from the end the bar is, either side of the plane through `V`
//! square to the rim, that body and its mirror image, so the round is the same on each side: two
//! foot rounds that both die out at one point, under `V` by the radius. No patch spans `V`.
//!
//! **The turns.** So the rims go first, all of the picked chain's convex edges together, on the
//! part without the wall ([`crate::blend::round_into_wall`], which gives the wall back carried
//! down through the round); then the foot's remainders with the convex round's end arcs on the
//! wall, grown by [`concave_chain`](crate::blend::blend_corner::rollover::concave_chain).
//!
//! | Rust            | What                                                              |
//! |-----------------|-------------------------------------------------------------------|
//! | [`plan`]        | which picked edges go first, where a rim touches a foot so        |
//! | [`middles`]     | each edge's middle point and convexity, on the body the first turn left |
//! | [`lying_on`]    | which picked edge of the body as it was each of those lies on     |
//!
//! **What is planned.** A vertex where exactly four edge ends meet, all of picked edges: two
//! convex that run on into each other, and two concave that each leave along one of the convex
//! ones, on a face both bound; a wall's seam ending there is no edge of the touch. The first
//! turn takes the convex edges of every run of picked edges (joined at their vertices) that
//! holds such a vertex; every other picked edge goes second. Anything else is not planned and
//! is blended as before.
//!
//! Deviations: not a port. No recursion: the runs are joined by passes over the picked edges, at
//! most one per edge.

use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::topology::{edge, vertex, Brep, EdgeId, VertexId};

/// The unit tangents of `e`'s curve at its ends on `v`, each pointing away from `v`: two for an
/// edge closed at `v`, none where the curve has no tangent there.
///
/// # Errors
/// Those of the topology reads and the curve's evaluation.
pub(crate) fn leaving_ends(k: &Kernel, b: &Brep, e: EdgeId, v: VertexId) -> Result<Vec<Vec3>> {
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(Vec::new());
    };
    let interval = edge::interval(b, e)?;
    let (start, end) = edge::start_end_vertices(b, e)?;
    let mut out = Vec::new();
    for (at, t, sense) in [(start, interval.min(), 1.0), (end, interval.max(), -1.0)] {
        if at != Some(v) {
            continue;
        }
        let derivatives = curve.evaluate(k, t, 1, true, true)?;
        if let Some(d) = derivatives.get(1).and_then(|&d| (d * sense).unitize().ok()) {
            out.push(d);
        }
    }
    Ok(out)
}

/// The edges at `v` but the seams of closed faces: a seam bounds nothing, and where it lies is an
/// accident of how the wall was made (a post turned about its axis can have it end at the touch).
///
/// # Errors
/// Those of the topology reads.
fn ends_at(b: &Brep, v: VertexId) -> Result<Vec<EdgeId>> {
    let mut out = Vec::new();
    for e in vertex::edges(b, v, None)? {
        if !vertex::is_seam_edge(b, e)? {
            out.push(e);
        }
    }
    Ok(out)
}

/// Whether the four edge ends at `v` are a rim touching a foot (module docs, "What is
/// planned"), for `picked` edges with their convexity `concave`; directions compared within
/// `angle` radians.
fn touches_at(
    k: &Kernel,
    b: &Brep,
    v: VertexId,
    picked: &[EdgeId],
    concave: &[bool],
    angle: f64,
) -> Result<bool> {
    // each end at V: its edge, whether it is concave, the way it leaves
    let mut ends: Vec<(EdgeId, bool, Vec3)> = Vec::new();
    for e in ends_at(b, v)? {
        let flag = picked
            .iter()
            .position(|&p| p == e)
            .and_then(|i| concave.get(i).copied());
        let Some(flag) = flag else {
            return Ok(false);
        };
        for d in leaving_ends(k, b, e, v)? {
            if !ends.iter().any(|&(x, _, y)| x == e && y == d) {
                ends.push((e, flag, d));
            }
        }
    }
    let of = |want: bool| -> Vec<(EdgeId, Vec3)> {
        ends.iter()
            .filter(|&&(_, c, _)| c == want)
            .map(|&(e, _, d)| (e, d))
            .collect()
    };
    let (rims, feet) = (of(false), of(true));
    let ([r0, r1], [f0, f1]) = (rims.as_slice(), feet.as_slice()) else {
        return Ok(false);
    };
    let along = crate::math::det::cos(angle);
    if r0.1.dot(r1.1) > -along {
        return Ok(false);
    }
    let closes = |r: &(EdgeId, Vec3), f: &(EdgeId, Vec3)| -> Result<bool> {
        if r.1.dot(f.1) < along {
            return Ok(false);
        }
        let on = edge::faces(b, r.0, None)?;
        Ok(edge::faces(b, f.0, None)?.iter().any(|x| on.contains(x)))
    };
    Ok((closes(r0, f0)? && closes(r1, f1)?) || (closes(r0, f1)? && closes(r1, f0)?))
}

/// Which of the edges `picked` go first where a rim among them touches a foot among them and
/// runs on past it (module docs), one flag per edge; `None` where none does. `angle`: the
/// angle, in radians, within which two ends leave a vertex one way.
///
/// # Errors
/// Those of the topology reads, the curves' evaluations and the convexity tests.
pub fn plan(k: &Kernel, b: &mut Brep, picked: &[EdgeId], angle: f64) -> Result<Option<Vec<bool>>> {
    if picked.len() < 3 {
        return Ok(None);
    }
    let mut ends: Vec<Vec<VertexId>> = Vec::with_capacity(picked.len());
    let mut at: Vec<VertexId> = Vec::new();
    for &e in picked {
        let (start, end) = edge::start_end_vertices(b, e)?;
        let mut on: Vec<VertexId> = [start, end].into_iter().flatten().collect();
        on.dedup();
        for &v in &on {
            if !at.contains(&v) {
                at.push(v);
            }
        }
        ends.push(on);
    }
    // the convexity tests cost more than the walk: only where a vertex has the edges for it
    let mut crowded = Vec::new();
    for v in at {
        let here = ends_at(b, v)?;
        if (here.len() == 3 || here.len() == 4) && here.iter().all(|e| picked.contains(e)) {
            crowded.push(v);
        }
    }
    if crowded.is_empty() {
        return Ok(None);
    }
    let mut concave = Vec::with_capacity(picked.len());
    for &e in picked {
        concave.push(is_concave_edge(k, b, e)?);
    }
    // the runs of picked edges holding such a vertex, grown over shared vertices
    let mut reached: Vec<VertexId> = Vec::new();
    for v in crowded {
        if touches_at(k, b, v, picked, &concave, angle)? {
            reached.push(v);
        }
    }
    if reached.is_empty() {
        return Ok(None);
    }
    let mut held = vec![false; picked.len()];
    let mut grown = true;
    while grown {
        grown = false;
        for (on, held) in ends.iter().zip(held.iter_mut()) {
            if !*held && on.iter().any(|v| reached.contains(v)) {
                *held = true;
                grown = true;
                reached.extend(on.iter().copied());
            }
        }
    }
    Ok(Some(
        held.iter()
            .zip(&concave)
            .map(|(&held, &concave)| held && !concave)
            .collect(),
    ))
}

/// The middle point of an edge, and whether it is concave ([`middles`]).
pub type Middle = (Point3, bool);

/// Each edge of `b`, in its edge order: its middle point and whether it is concave; `None` for
/// an edge without a curve or between fewer than two faces.
///
/// # Errors
/// Those of the topology reads, the curves' evaluations and the convexity tests.
pub fn middles(k: &Kernel, b: &mut Brep) -> Result<Vec<Option<Middle>>> {
    let mut out = Vec::new();
    for e in b.edge_list().to_vec() {
        let at = match edge::curve(b, e)? {
            Some(c) if edge::is_manifold(b, e)? => {
                Some(c.evaluate_point(k, edge::interval(b, e)?.evaluate(0.5))?)
            }
            _ => None,
        };
        out.push(match at {
            Some(p) => Some((p, is_concave_edge(k, b, e)?)),
            None => None,
        });
    }
    Ok(out)
}

/// For each of `middles` (of the body the first turn left), the first of the edges `picked` of
/// `b`, the body as it was, that it lies on and whose convexity it has, as its place in
/// `picked`: what is left of that edge. Within `tolerance`, or `b`'s own where that is wider.
///
/// # Errors
/// Those of the convexity tests and the closest-point solves.
pub fn lying_on(
    k: &Kernel,
    b: &mut Brep,
    picked: &[EdgeId],
    middles: &[Option<Middle>],
    tolerance: f64,
) -> Result<Vec<Option<usize>>> {
    let tolerance = vertex::corner::xsect_tol_3d_of_brep(k, b).max(tolerance);
    let mut concave = Vec::with_capacity(picked.len());
    for &e in picked {
        concave.push(is_concave_edge(k, b, e)?);
    }
    let mut out = Vec::with_capacity(middles.len());
    for middle in middles {
        let mut found = None;
        if let Some((p, turn)) = middle {
            for (i, (&e, c)) in picked.iter().zip(&concave).enumerate() {
                if c == turn
                    && crate::query::edge::closest_point(k, b, e, *p)?
                        .is_some_and(|c| c.distance <= tolerance)
                {
                    found = Some(i);
                    break;
                }
            }
        }
        out.push(found);
    }
    Ok(out)
}
