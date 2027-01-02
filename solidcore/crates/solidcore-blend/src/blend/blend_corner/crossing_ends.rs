//! Chamfers whose Ends meet across an unblended edge, built in passes.
//!
//! Two chamfered edges `E_i` and `E_j` on a face `A` end at the two vertices `V_i`,
//! `V_j` of an edge `e` of `A` that is not chamfered (a box's top edges after its upright
//! edges were chamfered: `e` is the short top edge of an upright chamfer `F`). Each End is
//! the ordinary single-edge End on `F`, built per vertex. Where the two bands reach across
//! `e` past each other, the two End ribs cross on `F` and the two rails cross on `A`: the
//! result needs a vertex on `F` where both chamfer planes meet it, and an edge between the
//! chamfers from there to the rails' crossing, which no per-vertex End makes.
//!
//! Upstream: none. A chamfer here is a plane between two planes: near the corner it keeps
//! the half-space on the material's side of its plane, and the part it leaves is the
//! intersection of the part with those half-spaces. Intersections commute, so the edges
//! chamfered in passes, no two edges of one pass meeting this way, build the same solid
//! as the joint chamfer would: each End of a later pass is the single-edge End on an
//! earlier pass's chamfer, the chamfer planes meeting along their common line (#17026,
//! SolidCraft #16831; the boxes of `solidcore-ops/tests/blend_chamfer_corner.rs` match
//! the closed forms of their volumes in either order).
//!
//! Where the bands meet. Along `e`, from `V_i` towards `V_j` (unit `u`, length `L`), the
//! band of `E_i` on `A` reaches `d_i / sin(theta_i)`, `theta_i` the angle between `E_i` and
//! `e` at `V_i` and `d_i` the chamfer's setback on `A`. The two bands overlap across `e`
//! where `d_i / sin(theta_i) + d_j / sin(theta_j) > L`, past the body's tolerance; at
//! equality the short edge collapses and the joint construction builds it. The pair is
//! taken only where the overlap is local to the corner: each edge runs away from the
//! other's band (its direction has a positive part along the other band's inward normal
//! in `A`), so parallel or converging edges (a thin wall's two top edges, whose bands
//! overlap along their whole length) stay with the joint construction and its refusal.
//!
//! Only a selection of straight convex edges between two planes is planned, each at its
//! own distance on both faces. A meeting end is a vertex of three edges (the picked edge,
//! `e` and a side edge), with `A`'s corner convex there; `e` is straight and not picked,
//! its other face a plane. Picked edges that share a vertex go in one pass (a run), so
//! every corner the joint construction would build between picked edges is built by it in
//! that pass, except where a run links the two picks of a meeting (a box's four top edges
//! after one upright edge was chamfered: the chain's two ends meet across that chamfer's
//! short edge). There the later pick of the meeting, in the selection's order, leaves its
//! run and goes alone (the earlier one where the later runs straight on into another pick,
//! two edges in line, which built apart would split their chamfer in two), and its corners
//! with the run are built in turns: the later pass's End is the single-edge End on the
//! chamfer the earlier one made, the same solid as the joint corner, by the same commuting
//! half-spaces (measured also where that corner is a part's inner corner, its third edge
//! concave: the L prism of the tests above). Asked for facets, a pick ending at a corner
//! whose every edge is picked never goes alone (in turns that corner would be the mitre):
//! the other pick of the meeting does, or, where it cannot either, the plan is
//! [`CrossingEndPlan::NotApplicable`]. The runs are then coloured over the
//! meetings breadth first, each taking the first pass its coloured neighbours do not:
//! two passes, or more where the meetings close an odd ring (a box's top edges after three
//! of its upright edges were chamfered). With no meeting pair the plan is
//! [`CrossingEndPlan::NotApplicable`].
//!
//! Deviations: not a port. No recursion: the grouping is a breadth-first walk over at most
//! the picked edges, and each detachment takes one more pick out of the runs.

use crate::blend::blend_corner::mixed::leaving;
use crate::blend::fillet_overflow::outward_plane;
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::blend::BlendFailure;
use crate::error::topology::TopologyFailure;
use crate::error::{EntityRef, Failure, Result, SolidError};
use crate::geom::attribute::{ids, Attribute, AttributeHandlers, Behavior};
use crate::kernel::Kernel;
use crate::math::Vec3;
use crate::nurbs::math::gamma;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::face::p2 as face2;
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};

const OP: &str = "blend::blend_corner::crossing_ends::plan";

/// How to build a chamfer selection whose Ends may meet across an unblended edge.
pub enum CrossingEndPlan {
    /// No Ends meet that way: the ordinary joint construction.
    NotApplicable,
    /// The passes, in order, each built with the ordinary construction.
    Passes(CrossingEndPasses),
}

/// The picked edges, with their distances, of each pass in order (two or more).
pub struct CrossingEndPasses {
    passes: Vec<Vec<(EdgeId, f64)>>,
}

// A temporary kernel attribute below the applications' range, the ops overflow mark and
// the separate Ends' trailing mark.
pub(super) const LATER_ID: u64 = ids::USER_1 - 3;

/// A pick of a later pass (`pass`, its index `pick` there), carried through the passes before
/// it.
#[derive(Debug, Clone, PartialEq)]
struct Later {
    pass: usize,
    pick: usize,
}

impl AttributeHandlers for Later {}

fn reserve<T>(vec: &mut Vec<T>, count: usize) -> Result<()> {
    vec.try_reserve_exact(count)
        .map_err(|_| SolidError::topology(OP, TopologyFailure::AllocationFailed))
}

/// `item` pushed on `vec`, its room grown as `Vec` grows it (by doubling), the allocation
/// checked.
fn push<T>(vec: &mut Vec<T>, item: T) -> Result<()> {
    vec.try_reserve(1)
        .map_err(|_| SolidError::topology(OP, TopologyFailure::AllocationFailed))?;
    vec.push(item);
    Ok(())
}

/// `count` copies of `value`, the allocation checked.
fn filled<T: Clone>(count: usize, value: T) -> Result<Vec<T>> {
    let mut vec = Vec::new();
    reserve(&mut vec, count)?;
    vec.resize(count, value);
    Ok(vec)
}

/// A picked edge as the plan reads it: a straight edge between two planes.
struct Pick {
    edge: EdgeId,
    size: f64,
    ends: [VertexId; 2],
    faces: [FaceId; 2],
}

/// A candidate meeting: picks `i` and `j` (indices), the vertex of each at the unpicked
/// edge `e` between them, and the face `A` they share along `e`.
struct Candidate {
    picks: [usize; 2],
    at: [VertexId; 2],
    e: EdgeId,
    face: FaceId,
}

fn is_plane(b: &Brep, face: FaceId) -> Result<bool> {
    Ok(matches!(
        face2::surface(b, face)?.map(Surface::kind),
        Some(SurfaceKind::Plane(_))
    ))
}

fn straight(b: &Brep, e: EdgeId) -> Result<bool> {
    Ok(edge::is_manifold(b, e)?
        && matches!(
            edge::curve(b, e)?.map(Curve::kind),
            Some(CurveKind::Line(_))
        ))
}

fn pick(b: &Brep, edge: EdgeId, size: f64) -> Result<Option<Pick>> {
    if !(size.is_finite() && size > 0.0 && straight(b, edge)?) {
        return Ok(None);
    }
    let (Some(start), Some(end)) = edge::start_end_vertices(b, edge)? else {
        return Ok(None);
    };
    if start == end {
        return Ok(None);
    }
    let faces = edge::faces(b, edge, None)?;
    let [a, z] = faces[..] else {
        return Ok(None);
    };
    if a == z || !is_plane(b, a)? || !is_plane(b, z)? {
        return Ok(None);
    }
    Ok(Some(Pick {
        edge,
        size,
        ends: [start, end],
        faces: [a, z],
    }))
}

/// The pick's face other than `face`.
fn other_face(pick: &Pick, face: FaceId) -> Option<FaceId> {
    match pick.faces {
        [a, z] if a == face => Some(z),
        [a, z] if z == face => Some(a),
        _ => None,
    }
}

/// Every candidate meeting of picks `i` and `j`, from topology alone, added to `found`: an
/// end of each joined by an unpicked straight edge `e`, each end a vertex of three edges,
/// `e` on a face both picks lie on, its other face a plane. Every such connector is a
/// candidate, since which of them the bands reach across does not follow from topology and
/// must not depend on the edges' orientations.
fn candidates_of(
    b: &Brep,
    picks: &[Pick],
    i: usize,
    j: usize,
    found: &mut Vec<Candidate>,
) -> Result<()> {
    let (Some(p), Some(q)) = (picks.get(i), picks.get(j)) else {
        return Ok(());
    };
    for vi in p.ends {
        for vj in q.ends {
            if vi == vj
                || vertex::edges(b, vi, None)?.len() != 3
                || vertex::edges(b, vj, None)?.len() != 3
            {
                continue;
            }
            for e in vertex::common_edges(b, vi, Some(vj), None)? {
                if picks.iter().any(|other| other.edge == e) || !straight(b, e)? {
                    continue;
                }
                let faces = edge::faces(b, e, None)?;
                let [f, g] = faces[..] else {
                    continue;
                };
                for (face, end_face) in [(f, g), (g, f)] {
                    if other_face(p, face).is_some()
                        && other_face(q, face).is_some()
                        && is_plane(b, end_face)?
                    {
                        found.push(Candidate {
                            picks: [i, j],
                            at: [vi, vj],
                            e,
                            face,
                        });
                    }
                }
            }
        }
    }
    Ok(())
}

/// The meeting end of a pick at `v` towards the unpicked edge `e` on `face`: the pick's
/// unit direction away from `v`, its band's inward unit normal on `face` and the reach of
/// its band along `e` from `v` (`None` where the face's corner at `v` is not convex).
fn meeting_end(
    k: &Kernel,
    b: &Brep,
    pick: &Pick,
    v: VertexId,
    e: EdgeId,
    face: FaceId,
    roundoff: f64,
) -> Result<Option<(Vec3, Vec3, f64)>> {
    let Some(beside) = other_face(pick, face) else {
        return Ok(None);
    };
    let (_, beside) = outward_plane(k, b, beside)?;
    let t = leaving(k, b, pick.edge, v, OP)?;
    let u = leaving(k, b, e, v, OP)?;
    // u's part square to the edge, in the face: into the face where its corner is convex,
    // which the material's side of the edge's other face confirms
    let across = u - t * u.dot(t);
    let sine = across.length();
    if !(sine.is_finite() && sine > roundoff) {
        return Ok(None);
    }
    let inward = across * (1.0 / sine);
    let side = inward.dot(beside);
    if side.is_nan() || side >= -roundoff {
        return Ok(None);
    }
    Ok(Some((t, inward, pick.size / sine)))
}

/// Whether the candidate's bands reach past each other across its edge, locally: each
/// edge runs away from the other's band, and the reaches along the edge add up to more
/// than its length by more than the body's tolerance.
fn meets(k: &Kernel, b: &Brep, picks: &[Pick], c: &Candidate, roundoff: f64) -> Result<bool> {
    let [i, j] = c.picks;
    let [vi, vj] = c.at;
    let (Some(p), Some(q)) = (picks.get(i), picks.get(j)) else {
        return Ok(false);
    };
    let (Some((tp, mp, reach_p)), Some((tq, mq, reach_q))) = (
        meeting_end(k, b, p, vi, c.e, c.face, roundoff)?,
        meeting_end(k, b, q, vj, c.e, c.face, roundoff)?,
    ) else {
        return Ok(false);
    };
    if !(tp.dot(mq) > roundoff && tq.dot(mp) > roundoff) {
        return Ok(false);
    }
    let length = (vertex::point(b, vj)? - vertex::point(b, vi)?).length();
    let overlap = reach_p + reach_q - length;
    Ok(overlap.is_finite() && overlap > b.tolerance())
}

/// Plan the passes of chamfering `picked` at `sizes` (one for all, or one per edge). With
/// `facet` (the corner type [`crate::blend::blend_corner::BlendChamferCorner::Facet`]) no
/// pass splits a corner whose every edge is picked, so the joint construction builds its
/// facet; where that leaves no pick to go alone the plan is
/// [`CrossingEndPlan::NotApplicable`].
///
/// # Errors
/// Cancellation, allocation and failures reading the B-rep or classifying an edge's
/// convexity (on a copy: the target is left as it was).
pub fn plan(
    k: &Kernel,
    b: &mut Brep,
    picked: &[EdgeId],
    sizes: &[f64],
    facet: bool,
) -> Result<CrossingEndPlan> {
    k.check_cancelled(OP)?;
    let count = picked.len();
    if count < 2 || (sizes.len() != 1 && sizes.len() != count) {
        return Ok(CrossingEndPlan::NotApplicable);
    }
    let mut picks: Vec<Pick> = Vec::new();
    reserve(&mut picks, count)?;
    for (i, &e) in picked.iter().enumerate() {
        k.check_cancelled(OP)?;
        let Some(&size) = sizes.get(i).or_else(|| sizes.first()) else {
            return Ok(CrossingEndPlan::NotApplicable);
        };
        if picks.iter().any(|p| p.edge == e) {
            return Ok(CrossingEndPlan::NotApplicable);
        }
        let Some(p) = pick(b, e, size)? else {
            return Ok(CrossingEndPlan::NotApplicable);
        };
        picks.push(p);
    }

    let mut candidates = Vec::new();
    for i in 0..count {
        for j in 0..i {
            k.check_cancelled(OP)?;
            candidates_of(b, &picks, i, j, &mut candidates)?;
        }
    }
    if candidates.is_empty() {
        return Ok(CrossingEndPlan::NotApplicable);
    }

    // Classifying convexity may populate UV trims: on a copy.
    let convex = b.with_rollback_untouched(
        |copy| {
            for p in &picks {
                if is_concave_edge(k, copy, p.edge)? {
                    return Ok(false);
                }
            }
            Ok(true)
        },
        |_| false,
    )?;
    if !convex {
        return Ok(CrossingEndPlan::NotApplicable);
    }

    let roundoff = gamma(64);
    let mut meetings: Vec<[usize; 2]> = Vec::new();
    for c in &candidates {
        k.check_cancelled(OP)?;
        if meets(k, b, &picks, c, roundoff)? && !meetings.contains(&c.picks) {
            push(&mut meetings, c.picks)?;
        }
    }
    if meetings.is_empty() {
        return Ok(CrossingEndPlan::NotApplicable);
    }

    // The pairs of picks that share a vertex, and the picks that run straight on there into
    // another pick (two edges in line: a side split in two, or an imported part's).
    let mut adjacent: Vec<[usize; 2]> = Vec::new();
    let mut in_line = filled(count, false)?;
    for i in 0..count {
        k.check_cancelled(OP)?;
        for j in 0..i {
            let (Some(p), Some(q)) = (picks.get(i), picks.get(j)) else {
                continue;
            };
            let mut touch = false;
            for v in p.ends {
                if !q.ends.contains(&v) {
                    continue;
                }
                touch = true;
                let across = leaving(k, b, p.edge, v, OP)?
                    .cross(leaving(k, b, q.edge, v, OP)?)
                    .length();
                // in line, or no direction to tell (NaN): kept with its run
                if across.is_nan() || across <= roundoff {
                    for x in [i, j] {
                        if let Some(line) = in_line.get_mut(x) {
                            *line = true;
                        }
                    }
                }
            }
            if touch {
                push(&mut adjacent, [i, j])?;
            }
        }
    }

    // Picks sharing a vertex go together, so the joint construction builds their corner.
    // Where such a run links the two picks of a meeting (a box's four top edges after one
    // upright edge was chamfered: a chain whose two ends meet across the upright chamfer's
    // short edge), the later pick of the meeting leaves the run and goes on its own; the
    // earlier one where the later runs straight on into another pick (built apart, it would
    // end in the middle of the straight edge and split the chamfer there).
    // Asked for facets, a pick that ends at a corner whose every edge is picked stays in its
    // run: built in turns, that corner would be the mitre, not the facet asked for.
    let mut keeps_corner = filled(count, false)?;
    if facet {
        for (i, p) in picks.iter().enumerate() {
            k.check_cancelled(OP)?;
            for v in p.ends {
                let at = vertex::edges(b, v, None)?.len();
                let picked_at = picks.iter().filter(|q| q.ends.contains(&v)).count();
                if at >= 3 && picked_at == at {
                    if let Some(keep) = keeps_corner.get_mut(i) {
                        *keep = true;
                    }
                }
            }
        }
    }
    let mut detached = filled(count, false)?;
    let mut component = components(count, &adjacent, &detached)?;
    while let Some(&[i, j]) = meetings
        .iter()
        .find(|[i, j]| component.get(*i) == component.get(*j))
    {
        k.check_cancelled(OP)?;
        let Some(alone) = [i.max(j), i.min(j)].into_iter().find(|&p| {
            in_line.get(p) == Some(&false)
                && keeps_corner.get(p) == Some(&false)
                && detached.get(p) == Some(&false)
        }) else {
            return Ok(CrossingEndPlan::NotApplicable);
        };
        let Some(slot) = detached.get_mut(alone) else {
            return Ok(CrossingEndPlan::NotApplicable);
        };
        *slot = true;
        component = components(count, &adjacent, &detached)?;
    }

    // Colour the components over the meetings, breadth first from the earliest, each the
    // first pass none of its coloured neighbours takes: two passes where the meetings close
    // no odd ring, a third where they do.
    let mut pass_of: Vec<Option<usize>> = filled(count, None)?;
    let mut seen = filled(count, false)?;
    let mut queue = Vec::new();
    let mut taken = Vec::new();
    reserve(&mut queue, count)?;
    for start in 0..count {
        if component.get(start) != Some(&start) || seen.get(start) != Some(&false) {
            continue;
        }
        if let Some(s) = seen.get_mut(start) {
            *s = true;
        }
        queue.clear();
        queue.push(start);
        let mut next = 0;
        while let Some(&at) = queue.get(next) {
            next += 1;
            k.check_cancelled(OP)?;
            taken.clear();
            for &[a, z] in &meetings {
                let (Some(&ca), Some(&cz)) = (component.get(a), component.get(z)) else {
                    return Ok(CrossingEndPlan::NotApplicable);
                };
                let other = if ca == at {
                    cz
                } else if cz == at {
                    ca
                } else {
                    continue;
                };
                if let Some(pass) = pass_of.get(other).copied().flatten() {
                    push(&mut taken, pass)?;
                } else if let Some(s) = seen.get_mut(other).filter(|s| !**s) {
                    *s = true;
                    push(&mut queue, other)?;
                }
            }
            // at most `count` passes are taken, so one of `0..=count` is free
            let (Some(free), Some(slot)) = (
                (0..=count).find(|pass| !taken.contains(pass)),
                pass_of.get_mut(at),
            ) else {
                return Ok(CrossingEndPlan::NotApplicable);
            };
            *slot = Some(free);
        }
    }

    // each pick's pass, then the passes in order, each sized before it is filled
    let mut pass_index = Vec::new();
    reserve(&mut pass_index, count)?;
    for i in 0..count {
        let Some(n) = component
            .get(i)
            .and_then(|&c| pass_of.get(c).copied().flatten())
        else {
            return Ok(CrossingEndPlan::NotApplicable);
        };
        pass_index.push(n);
    }
    let Some(&last) = pass_index.iter().max() else {
        return Ok(CrossingEndPlan::NotApplicable);
    };
    if last == 0 {
        return Ok(CrossingEndPlan::NotApplicable);
    }
    let mut passes: Vec<Vec<(EdgeId, f64)>> = Vec::new();
    for n in 0..=last {
        k.check_cancelled(OP)?;
        let size = pass_index.iter().filter(|&&m| m == n).count();
        if size == 0 {
            return Ok(CrossingEndPlan::NotApplicable);
        }
        let mut pass = Vec::new();
        reserve(&mut pass, size)?;
        for (p, _) in picks.iter().zip(&pass_index).filter(|&(_, &m)| m == n) {
            pass.push((p.edge, p.size));
        }
        push(&mut passes, pass)?;
    }
    Ok(CrossingEndPlan::Passes(CrossingEndPasses { passes }))
}

/// Each pick's component, named by its first member: picks sharing a vertex (the pairs
/// `adjacent`) go together, except that a detached pick stands alone.
fn components(count: usize, adjacent: &[[usize; 2]], detached: &[bool]) -> Result<Vec<usize>> {
    let mut component = Vec::new();
    reserve(&mut component, count)?;
    component.extend(0..count);
    for &[i, j] in adjacent {
        if detached.get(i) != Some(&false) || detached.get(j) != Some(&false) {
            continue;
        }
        let (Some(&ci), Some(&cj)) = (component.get(i), component.get(j)) else {
            continue;
        };
        if ci == cj {
            continue;
        }
        let (keep, merge) = (ci.min(cj), ci.max(cj));
        for c in &mut component {
            if *c == merge {
                *c = keep;
            }
        }
    }
    Ok(component)
}

impl CrossingEndPasses {
    /// Run the passes in order with the caller's ordinary chamfer construction, each on what
    /// the passes before it left of its picked edges (every piece of each, tracked through
    /// them). The caller supplies its normal transaction so a refusal or cancellation undoes
    /// them all.
    ///
    /// # Errors
    /// A cancelled operation, allocation or topology failure, a picked edge of a later pass
    /// an earlier one took off whole ([`BlendFailure::CornerRefused`] there), or the errors
    /// of any pass.
    pub fn build<E>(
        self,
        k: &mut Kernel,
        b: &mut Brep,
        mut pass: impl FnMut(
            &mut Kernel,
            &mut Brep,
            &[EdgeId],
            &[f64],
        ) -> Result<std::result::Result<(), E>>,
    ) -> Result<std::result::Result<(), E>> {
        for (n, picks) in self.passes.iter().enumerate().skip(1) {
            for (i, &(e, _)) in picks.iter().enumerate() {
                k.check_cancelled(OP)?;
                b.add_attribute(
                    EntityRef::Edge(e),
                    Attribute::application(LATER_ID, Behavior::Copy, Later { pass: n, pick: i }),
                )?;
            }
        }
        for (n, picks) in self.passes.iter().enumerate() {
            k.check_cancelled(OP)?;
            let (edges, sizes): (Vec<EdgeId>, Vec<f64>) = if n == 0 {
                picks.iter().copied().unzip()
            } else {
                carried(k, b, n, picks)?
            };
            if let Err(refusal) = pass(k, b, &edges, &sizes)? {
                return Ok(Err(refusal));
            }
        }
        Ok(Ok(()))
    }
}

/// What the passes before pass `n` left of its `picks`, with their distances, their marks
/// taken off.
fn carried(
    k: &Kernel,
    b: &mut Brep,
    n: usize,
    picks: &[(EdgeId, f64)],
) -> Result<(Vec<EdgeId>, Vec<f64>)> {
    let mut tagged = Vec::new();
    for &e in b.edge_list() {
        k.check_cancelled(OP)?;
        for (handle, attribute) in b.entity_attributes(EntityRef::Edge(e)) {
            if attribute.attribute_id() != LATER_ID {
                continue;
            }
            if let Some(&Later { pass, pick }) = attribute.application_value::<Later>() {
                if pass == n {
                    push(&mut tagged, (e, handle, pick))?;
                }
            }
        }
    }
    let mut found = filled(picks.len(), false)?;
    let mut edges = Vec::new();
    let mut sizes = Vec::new();
    reserve(&mut edges, tagged.len())?;
    reserve(&mut sizes, tagged.len())?;
    for (e, handle, i) in tagged {
        b.remove_attribute(EntityRef::Edge(e), handle)?;
        let (Some(&(_, size)), Some(seen)) = (picks.get(i), found.get_mut(i)) else {
            continue;
        };
        *seen = true;
        if !edges.contains(&e) {
            edges.push(e);
            sizes.push(size);
        }
    }
    if let Some(lost) = found.iter().position(|seen| !seen) {
        let failure = Failure::new(OP, BlendFailure::CornerRefused);
        return Err(match picks.get(lost) {
            Some(&(e, _)) => failure.at(EntityRef::Edge(e)).into_error(),
            None => failure.into_error(),
        });
    }
    Ok((edges, sizes))
}
