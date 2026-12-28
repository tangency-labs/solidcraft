//! Closes the tip of a face thinner than the tolerance, where the other operand cuts across it.
//!
//! Not upstream (solidcraft#39657). Two walls of one body that cross at a hair's angle leave a
//! wedge of the face they both stand on: a box joined flush to a turned block, whose corners were
//! typed with four decimals, crosses the block's side at 1e-6 rad, and the top of the box runs out
//! into a tip 28 mm long and 3e-5 wide. A wall of the other operand that cuts across the wedge
//! where it is narrower than the tolerance meets both its sides at one common vertex. No common
//! edge parts the face there, since it would have no length, so its loop runs through the vertex,
//! up one side of the tip, back down the other and through the vertex again.
//!
//! The merge classifies faces in floods that only common edges stop
//! (`docs/booleans.md` §4.1). The two sides of the tip are no common edges, so a flood goes from
//! the walls in the cut over the tip to the face beyond it: the faces on both sides of the cut
//! get the class of the first one read, and a piece of the body is lost without a word.
//!
//! The tip has no area the tolerance can tell. Its two edges are one edge, as those of a two-edge
//! face of no area are ([`crate::topology::brep::p3::collapse_zero_area_two_edge_faces`]): the
//! face's loop goes straight on at the vertex, and the walls on the two sides meet at the edge
//! that stays. The vertex is then where the face ends, and the flood stops.
//!
//! The other operand's wall is cut along the same tip. The edges cut into it run round the part in
//! the body and end at the two sides of the tip, whose two vertices there were made one, with no
//! edge between them for the cut to close with: the wall stays one face, whose loop goes round
//! both parts and through the vertex twice. The flood goes over it too, and the part that should
//! close the piece beyond the cut is lost. Where the wall crosses two tips, the edge between them is
//! joined to the others at neither end: it is a loop of its own that shares both vertices with the
//! loop round it. Such a face is split at the vertex, or at the two ([`split_pinched_faces_at`]).
//!
//! A tip is closed only where
//! - the loop is at the vertex, runs over one edge to a second vertex and over another edge back,
//!   and goes on;
//! - each of the two edges bounds one other face, not the same one;
//! - their curves are proved within the sum of their tolerances over their whole length;
//! - the face lies between the two, read at three points of one of them. Where it lies round them
//!   instead, they are the sides of a crack in the face, which bounds something else;
//! - the edge that stays does not run on past the vertex as a common edge with it. Where it does, the
//!   other operand lies along that whole side of the wedge and does not cut across it: the flood stops at
//!   the side, and the wall on the tip's other side, a hair off, is a part of the result (the narrow wall
//!   between the two places of a round side that a solid is turned from and to).
//!
//! | Rust | Upstream |
//! |---|---|
//! | [`close_sliver_tips_at`] | (not upstream) |
//! | [`split_pinched_faces_at`] | (not upstream) |
//!
//! Deviations: none (not upstream). Work: the vertex uses of the vertex, once more per tip
//! closed or face split; no recursion.

use std::collections::{BTreeMap, BTreeSet};

use crate::boolean::api_brep::coincidence_bound;
use crate::error::Result;
use crate::geom::tol;
use crate::kernel::Kernel;
use crate::topology::brep::p3::{join_sliver_edges, other_face_edge_uses};
use crate::topology::brep::p9::{split_face_at_pinch, split_face_at_two_touches};
use crate::topology::edge::{self, NotifyEnv};
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::edgeuse::p3::{
    evaluate_binormal, get_or_create_uv_trim_curve, BinormalOptions,
};
use crate::topology::face::p2::upward_faceuse;
use crate::topology::{
    loopuse, vertex, Brep, EdgeId, EdgeuseId, FaceId, LoopuseId, LoopuseStart, VertexId,
    VertexuseOwner,
};

/// Where along an edge [`face_between`] reads the side the face lies on.
const SIDE_SAMPLES: [f64; 3] = [0.25, 0.5, 0.75];

/// A tip: the face's two edge uses, away from the vertex and back, in its primary loop use.
struct Tip {
    face: FaceId,
    out: EdgeuseId,
    back: EdgeuseId,
    /// The edge that stays and the one that goes.
    keep: EdgeId,
    gone: EdgeId,
    /// The proved bound of the distance between the two edges.
    gap: f64,
}

/// Closes the tips of `b`'s faces that end at the common vertex `v` ([module](self)); whether
/// there was one. An edge of `common`, which the other operand has too, stays; a tip between two
/// of them is left as it is.
///
/// # Errors
///
/// The B-rep walks'; those of the edge destruction and of the trims made for the uses that move;
/// a cancellation.
pub(crate) fn close_sliver_tips_at(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    v: VertexId,
    common: &BTreeSet<EdgeId>,
) -> Result<bool> {
    let mut closed = false;
    // each pass closes one, which takes four of the vertex's uses
    for _ in 0..vertex::vertexuses(b, v)?.len() {
        let Some(tip) = find_tip(k, b, v, common)? else {
            break;
        };
        if !close(k, b, env, &tip)? {
            break;
        }
        closed = true;
    }
    Ok(closed)
}

/// Splits each face of `b` whose loop runs through the common vertex `v` twice, or that has two
/// loops through `v` and through a second vertex, where the pieces bound two areas with an edge
/// between them ([module](self)); whether there was one. One of the edges the loops come and go over at `v` is
/// in `common`: a touch the operand had, away from the cut, stays.
///
/// # Errors
///
/// The B-rep walks'; those of [`split_face_at_pinch`]; a cancellation.
pub(crate) fn split_pinched_faces_at(
    k: &Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    v: VertexId,
    common: &BTreeSet<EdgeId>,
) -> Result<bool> {
    let mut split = false;
    // each split leaves the loops one pass fewer through the vertex
    for _ in 0..vertex::vertexuses(b, v)?.len() {
        if !split_once(k, b, env, v, common)? {
            break;
        }
        split = true;
    }
    Ok(split)
}

/// One split of [`split_pinched_faces_at`]; whether there was one to make.
fn split_once(
    k: &Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    v: VertexId,
    common: &BTreeSet<EdgeId>,
) -> Result<bool> {
    let faces = passes(b, v, common)?;
    for loops in faces.values() {
        for uses in loops.values() {
            for (i, &(first, one)) in uses.iter().enumerate() {
                for &(second, two) in uses.iter().skip(i + 1) {
                    if (one || two) && split_face_at_pinch(k, b, (first, second), env)?.is_some() {
                        return Ok(true);
                    }
                }
            }
        }
        // two loops with one pass each through `v`
        let once: Vec<(LoopuseId, EdgeuseId, bool)> = loops
            .iter()
            .filter_map(|(&lu, uses)| match uses.as_slice() {
                &[(eu, on_common)] => Some((lu, eu, on_common)),
                _ => None,
            })
            .collect();
        for (i, &(lu, at, one)) in once.iter().enumerate() {
            for &(other, other_at, two) in once.iter().skip(i + 1) {
                if !(one || two) {
                    continue;
                }
                let outer_second = match b.loopuse(other)?.loop_ {
                    Some(l) => loopuse::is_outer_loop(b, l)?,
                    None => continue,
                };
                // the outer loop, if one is, is the one that stays
                let ((lu, at), (other, other_at)) = if outer_second {
                    ((other, other_at), (lu, at))
                } else {
                    ((lu, at), (other, other_at))
                };
                for (to, other_to) in met_once(b, v, lu, other)? {
                    let (stay, go) = ((at, to), (other_at, other_to));
                    if split_face_at_two_touches(k, b, stay, go, env)?.is_some() {
                        return Ok(true);
                    }
                }
            }
        }
    }
    Ok(false)
}

/// The edge uses of the loop uses `lu` and `other` that start at one vertex other than `v`, where
/// both loops pass the vertex once.
fn met_once(
    b: &Brep,
    v: VertexId,
    lu: LoopuseId,
    other: LoopuseId,
) -> Result<Vec<(EdgeuseId, EdgeuseId)>> {
    let starts = |lu: LoopuseId| -> Result<BTreeMap<VertexId, Vec<EdgeuseId>>> {
        let mut starts: BTreeMap<VertexId, Vec<EdgeuseId>> = BTreeMap::new();
        for eu in loopuse::edgeuses(b, lu, None, None)? {
            if let Some(at) = start(b, eu)? {
                starts.entry(at).or_default().push(eu);
            }
        }
        Ok(starts)
    };
    let (one, two) = (starts(lu)?, starts(other)?);
    Ok(two
        .iter()
        .filter(|&(&w, _)| w != v)
        .filter_map(
            |(w, uses)| match (one.get(w)?.as_slice(), uses.as_slice()) {
                (&[a], &[c]) => Some((a, c)),
                _ => None,
            },
        )
        .collect())
}

/// The edge uses that start at a vertex, by the loop use of an upward face use they are of, and
/// whether the loop comes or goes over a common edge there.
type Passes = BTreeMap<LoopuseId, Vec<(EdgeuseId, bool)>>;

/// The [`Passes`] of each face through `v`.
fn passes(b: &Brep, v: VertexId, common: &BTreeSet<EdgeId>) -> Result<BTreeMap<FaceId, Passes>> {
    let mut passes: BTreeMap<FaceId, Passes> = BTreeMap::new();
    for vu in vertex::vertexuses(b, v)? {
        let VertexuseOwner::Edgeuse(Some(out)) = b.vertexuse(vu)?.owner else {
            continue;
        };
        let Some(lu) = eu1::loopuse(b, out)? else {
            continue;
        };
        let (Some(face), Some(fu)) = (eu1::face(b, out)?, b.loopuse(lu)?.faceuse) else {
            continue;
        };
        if upward_faceuse(b, face)? != Some(fu) {
            continue;
        }
        let mut on_common = false;
        for eu in [Some(out), eu1::cw_edgeuse(b, out)?].into_iter().flatten() {
            on_common |= eu1::edge(b, eu)?.is_some_and(|e| common.contains(&e));
        }
        let loops = passes.entry(face).or_default();
        loops.entry(lu).or_default().push((out, on_common));
    }
    Ok(passes)
}

fn start(b: &Brep, eu: EdgeuseId) -> Result<Option<VertexId>> {
    match eu1::vertexuse(b, eu)? {
        Some(vu) => Ok(b.vertexuse(vu)?.vertex),
        None => Ok(None),
    }
}

fn find_tip(
    k: &Kernel,
    b: &mut Brep,
    v: VertexId,
    common: &BTreeSet<EdgeId>,
) -> Result<Option<Tip>> {
    for vu in vertex::vertexuses(b, v)? {
        let VertexuseOwner::Edgeuse(Some(out)) = b.vertexuse(vu)?.owner else {
            continue;
        };
        let Some(lu) = eu1::loopuse(b, out)? else {
            continue;
        };
        // each loop is read on its primary side
        let Some(l) = b.loopuse(lu)?.loop_ else {
            continue;
        };
        if b.loop_(l)?.loopuse != Some(lu) {
            continue;
        }
        let Some(back) = eu1::ccw_edgeuse(b, out)? else {
            continue;
        };
        let Some(next) = eu1::ccw_edgeuse(b, back)? else {
            continue;
        };
        if back == out || next == out || start(b, next)? != Some(v) || start(b, back)? == Some(v) {
            continue;
        }
        if let Some(tip) = judge(k, b, out, back, common)? {
            return Ok(Some(tip));
        }
    }
    Ok(None)
}

/// The tip of the edge uses `out` and `back`, where the two edges are one ([module](self)).
fn judge(
    k: &Kernel,
    b: &mut Brep,
    out: EdgeuseId,
    back: EdgeuseId,
    common: &BTreeSet<EdgeId>,
) -> Result<Option<Tip>> {
    let (Some(face), Some(e1), Some(e2)) =
        (eu1::face(b, out)?, eu1::edge(b, out)?, eu1::edge(b, back)?)
    else {
        return Ok(None);
    };
    if e1 == e2 {
        return Ok(None);
    }
    let (t1, t2) = (b.edge(e1)?.tolerance, b.edge(e2)?.tolerance);
    let first = match (common.contains(&e1), common.contains(&e2)) {
        (true, true) => return Ok(None),
        (false, false) => t1 <= t2,
        (first, _) => first,
    };
    let (keep, gone) = if first { (e1, e2) } else { (e2, e1) };
    // the loop's edge on the same side of the wedge, before the vertex or after it
    let beside = if first {
        eu1::cw_edgeuse(b, out)?
    } else {
        eu1::ccw_edgeuse(b, back)?
    };
    if let (true, Some(beside)) = (common.contains(&keep), beside) {
        if eu1::edge(b, beside)?.is_some_and(|e| common.contains(&e)) {
            return Ok(None);
        }
    }
    let (Some(keeps), Some(goes)) = (
        other_face_edge_uses(b, keep, face)?,
        other_face_edge_uses(b, gone, face)?,
    ) else {
        return Ok(None);
    };
    if eu1::face(b, keeps[0])? == eu1::face(b, goes[0])? {
        return Ok(None);
    }
    let bound = tol::constructed_gap_bound(k, t1, t2);
    if !(bound.is_finite() && bound > 0.0) {
        return Ok(None);
    }
    let gap = {
        let (a, c) = (b.edge(e1)?, b.edge(e2)?);
        let (Some(ca), Some(cc)) = (a.curve.as_ref(), c.curve.as_ref()) else {
            return Ok(None);
        };
        match coincidence_bound(ca, &a.interval, cc, &c.interval) {
            Some(gap) => gap,
            None => match ca.proved_together(k, &a.interval, cc, &c.interval, bound, &[]) {
                Ok(true) => bound,
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Ok(false) | Err(_) => return Ok(None),
            },
        }
    };
    if tol::gap_past_bound(gap, bound) || !face_between(k, b, out, e1, e2)? {
        return Ok(None);
    }
    Ok(Some(Tip {
        face,
        out,
        back,
        keep,
        gone,
        gap,
    }))
}

/// Whether the face of the edge use `out` of `e1` lies between `e1` and `e2`: at each of
/// [`SIDE_SAMPLES`], `e2`'s nearest point lies on the side the face leaves `e1` on, by more than
/// the rounding of the two points at one of them at least, and at none on the other side.
fn face_between(k: &Kernel, b: &mut Brep, out: EdgeuseId, e1: EdgeId, e2: EdgeId) -> Result<bool> {
    let interval = b.edge(e1)?.interval;
    let mut seen = false;
    for s in SIDE_SAMPLES {
        let side = (|| -> Result<Option<(f64, f64)>> {
            let t = interval.evaluate(s);
            let into = evaluate_binormal(k, b, out, t, true, &BinormalOptions::default())?.binormal;
            let (Some(c1), Some(c2)) = (b.edge(e1)?.curve.as_ref(), b.edge(e2)?.curve.as_ref())
            else {
                return Ok(None);
            };
            let p = c1.evaluate_point(k, t)?;
            let Some(near) = crate::query::edge::closest_point(k, b, e2, p)? else {
                return Ok(None);
            };
            let q = c2.evaluate_point(k, near.parameter)?;
            let size = p.x.abs().max(p.y.abs()).max(p.z.abs());
            // 64 roundings of a coordinate: the two evaluations and the difference
            Ok(Some((
                (q - p).dot(into),
                64.0 * f64::EPSILON * (1.0 + size),
            )))
        })();
        let (side, noise) = match side {
            Ok(Some(read)) => read,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Ok(None) | Err(_) => return Ok(false),
        };
        if side.is_nan() || side < -noise {
            return Ok(false);
        }
        seen |= side > noise;
    }
    Ok(seen)
}

/// Closes `tip`; `false`, with nothing changed, where its links are not those of a tip.
fn close(k: &mut Kernel, b: &mut Brep, env: &mut NotifyEnv<'_>, tip: &Tip) -> Result<bool> {
    let &Tip {
        face,
        out,
        back,
        keep,
        gone,
        gap,
    } = tip;
    let (Some(before), Some(after)) = (eu1::cw_edgeuse(b, out)?, eu1::ccw_edgeuse(b, back)?) else {
        return Ok(false);
    };
    let (Some(out_m), Some(back_m), Some(before_m), Some(after_m)) = (
        eu1::mate(b, out)?,
        eu1::mate(b, back)?,
        eu1::mate(b, before)?,
        eu1::mate(b, after)?,
    ) else {
        return Ok(false);
    };
    let (Some(lu), Some(lm)) = (eu1::loopuse(b, out)?, eu1::loopuse(b, out_m)?) else {
        return Ok(false);
    };
    // the mate loop use runs back along the loop
    if eu1::ccw_edgeuse(b, after_m)? != Some(back_m)
        || eu1::ccw_edgeuse(b, back_m)? != Some(out_m)
        || eu1::ccw_edgeuse(b, out_m)? != Some(before_m)
    {
        return Ok(false);
    }
    let ends = edge::start_end_vertices(b, keep)?;
    let gone_ends = edge::start_end_vertices(b, gone)?;
    if ends != gone_ends {
        if ends != (gone_ends.1, gone_ends.0) {
            return Ok(false);
        }
        edge::reverse_orientation(k, b, gone)?;
    }
    // the edge that stays covers the other one with its tolerance
    // (`docs/validity-and-tolerances.md` §8), rounded up
    let tolerance = b
        .edge(keep)?
        .tolerance
        .max((gap + b.edge(gone)?.tolerance) * (1.0 + 2.0 * f64::EPSILON));
    let moved = join_sliver_edges(k, b, env, face, (keep, gone), tolerance, |k, b, env| {
        for (first, second) in [(before, after), (after_m, before_m)] {
            b.edgeuse_mut(first)?.ccw = Some(second);
            b.edgeuse_mut(second)?.cw = Some(first);
        }
        b.loopuse_mut(lu)?.start = LoopuseStart::Edgeuse(Some(after));
        b.loopuse_mut(lm)?.start = LoopuseStart::Edgeuse(Some(before_m));
        if let Some(l) = b.loopuse(lu)?.loop_ {
            b.loop_mut(l)?
                .edges
                .retain(|used| used.edge != keep && used.edge != gone);
        }
        for eu in [out, back, out_m, back_m] {
            if let Some(e) = eu1::edge(b, eu)? {
                b.edge_mut(e)?.edgeuses.retain(|&x| x != eu);
            }
            if let Some(vu) = eu1::vertexuse(b, eu)? {
                if let Some(v) = b.vertexuse(vu)?.vertex {
                    b.vertex_mut(v)?.vertexuses.retain(|&x| x != vu);
                }
            }
        }
        for eu in [out, back, out_m, back_m] {
            crate::topology::edgeuse::p2::destroy(k, b, eu, env)?;
        }
        Ok(())
    })?;
    let Some(moved) = moved else {
        return Ok(false);
    };
    // the uses that moved are trimmed along the edge they are on now
    for eu in moved {
        eu1::delete_uv_trim_curve(b, eu)?;
    }
    for eu in moved {
        if eu1::uv_trim_curve(b, eu)?.0.is_none() {
            get_or_create_uv_trim_curve(k, b, eu, false, false, true)?.status?;
        }
    }
    Ok(true)
}
