//! A convex and a concave chamfer meeting at a vertex of three edges, the third edge not
//! chamfered, built in two passes: first the chamfer of the third edge's convexity, then the
//! other one.
//!
//! At such a vertex `V` the three edges are two of one convexity and one of the other (the
//! odd edge): the L block's inner top corner (the concave upright, two convex top edges), or
//! the same with material and space exchanged (a pillar's convex upright and two concave foot
//! edges). Two of them are chamfered, so the odd edge is chamfered with one edge of the pair;
//! the third edge, sharp, is the pair's other edge. The corner is the chamfer planes run on
//! until they meet (tangency-labs/solidcraft#23136, case 2): in the L block's frame at `V`
//! (`u` along the convex chamfered edge, the walls `A: v = 0` beside it and `B: u = 0` across
//! the sharp top edge, `w` the depth), the convex chamfer's plane `v = w - s` runs on over the
//! concave chamfer's wedge `u, v > 0, u + v < c` until it meets the plane of `B`; the concave
//! chamfer ends on the convex chamfer's plane along the line from `X = (c, 0, s)` (the rails'
//! crossing on `A`) to `Q = (0, c, s + c)` (on `B`), and the triangle the convex chamfer leaves
//! in `B`'s plane joins `B`.
//!
//! That is what two ordinary passes build, the pair's chamfer first. Alone at `V` it is an End
//! on `B`'s plane (the face across the sharp edge, continued past `V`, its cap the triangle
//! `P = (0, -s, 0)`, `V`, `(0, 0, s)` in that plane). The odd chamfer is then an End at the
//! end of what is left of its edge, `(0, 0, s)`, a vertex of three edges again: its edge, the
//! first chamfer's rail on `A` and its rib on `B`'s plane. Its end face is the first chamfer's
//! plane, its rib that plane's line with the odd chamfer's, `X`-`Q`, and its cap the triangle
//! `(0, 0, s)`, `X`, `Q` in that plane: the convex chamfer's face runs on to `Q`. The other
//! order is another solid: the pair's chamfer made second ends on the odd chamfer's face, not
//! on `B`'s plane (`solidcore-ops/tests/blend_chamfer_corner.rs` measures both orders against
//! the closed form of the volume, at the L block and at the pillar's foot). With material and
//! space exchanged the passes are exchanged with them, so the rule is the third edge's
//! convexity, not the chamfers': the chamfer of that convexity goes first.
//!
//! Upstream: none. Pinned SMLib builds such a vertex as `SmFillet3x2MixedConvexityCorner`,
//! the corner of rounds; with chamfers its edges do not match the fillet B-rep's and the
//! blend fails (status 1001).
//!
//! Only straight chamfered edges between planes, each at one distance on both faces, are
//! planned at such a vertex. The other picks go with the picks they share a vertex with (the
//! split vertices aside), so every corner the joint construction builds between picks is
//! built by it in one pass; a group that two split vertices would put in both passes leaves
//! the selection to the joint construction. Without a split vertex the plan is
//! [`CrossingEndPlan::NotApplicable`].
//!
//! | Rust     | Role                                              |
//! |----------|---------------------------------------------------|
//! | [`plan`] | the two passes of a chamfer selection, or none    |
//!
//! Deviations: not a port. No recursion: the grouping is a union of the picks over their
//! shared vertices, at most the picked edges.

use super::crossing_ends::{pick, reserve, CrossingEndPasses, CrossingEndPlan, Pick};
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::error::Result;
use crate::kernel::Kernel;
use crate::topology::{vertex, Brep, EdgeId, VertexId};

const OP: &str = "blend::blend_corner::mixed_ends::plan";

/// A vertex where the picks are split: `first` (the pick of the third edge's convexity)
/// goes in the first pass, `second` (the odd one) in the second.
struct Split {
    at: VertexId,
    first: usize,
    second: usize,
}

/// The split at `v` of the picks `i` and `j` (indices into `picks`, both ending at `v`):
/// `None` unless `v` is a vertex of three edges, the third not picked, and the two picks
/// are of opposite convexity. Convexity is classified on `copy`.
fn split_at(
    k: &Kernel,
    copy: &mut Brep,
    picked: &[EdgeId],
    picks: &[Option<Pick>],
    v: VertexId,
    [i, j]: [usize; 2],
) -> Result<Option<Split>> {
    let (Some(Some(p)), Some(Some(q))) = (picks.get(i), picks.get(j)) else {
        return Ok(None);
    };
    let mut edges = vertex::edges(copy, v, None)?;
    edges.sort_unstable();
    edges.dedup();
    if edges.len() != 3 {
        return Ok(None);
    }
    let mut others = edges.iter().filter(|&&e| e != p.edge && e != q.edge);
    let (Some(&third), None) = (others.next(), others.next()) else {
        return Ok(None);
    };
    if picked.contains(&third) {
        return Ok(None);
    }
    let concave_p = is_concave_edge(k, copy, p.edge)?;
    if concave_p == is_concave_edge(k, copy, q.edge)? {
        return Ok(None);
    }
    let third_concave = is_concave_edge(k, copy, third)?;
    let (first, second) = if concave_p == third_concave {
        (i, j)
    } else {
        (j, i)
    };
    Ok(Some(Split {
        at: v,
        first,
        second,
    }))
}

/// Plan the passes of chamfering `picked` at `sizes` (one for all, or one per edge): the two
/// passes where a convex and a concave pick meet at a vertex of three edges whose third edge
/// is not picked, else [`CrossingEndPlan::NotApplicable`].
///
/// # Errors
/// Cancellation, allocation and failures reading the B-rep or classifying an edge's
/// convexity (on a copy: the target is left as it was).
pub fn plan(k: &Kernel, b: &mut Brep, picked: &[EdgeId], sizes: &[f64]) -> Result<CrossingEndPlan> {
    k.check_cancelled(OP)?;
    let count = picked.len();
    if count < 2 || (sizes.len() != 1 && sizes.len() != count) {
        return Ok(CrossingEndPlan::NotApplicable);
    }
    let mut picks: Vec<Option<Pick>> = Vec::new();
    reserve(&mut picks, count)?;
    let mut ends: Vec<Vec<VertexId>> = Vec::new();
    reserve(&mut ends, count)?;
    for (i, &e) in picked.iter().enumerate() {
        k.check_cancelled(OP)?;
        let Some(&size) = sizes.get(i).or_else(|| sizes.first()) else {
            return Ok(CrossingEndPlan::NotApplicable);
        };
        if picked.iter().take(i).any(|&earlier| earlier == e) {
            return Ok(CrossingEndPlan::NotApplicable);
        }
        // a pick that is no straight edge between planes takes no part in a split, but
        // still groups with the picks it meets
        let p = pick(b, e, size)?;
        let mut at: Vec<VertexId> = if let Some(p) = &p {
            p.ends.to_vec()
        } else {
            let (start, end) = crate::topology::edge::start_end_vertices(b, e)?;
            start.into_iter().chain(end).collect()
        };
        at.dedup();
        picks.push(p);
        ends.push(at);
    }

    // the vertices two straight picks share, each with the two
    let mut shared = Vec::new();
    for i in 0..count {
        for j in 0..i {
            let (Some(Some(p)), Some(Some(q))) = (picks.get(i), picks.get(j)) else {
                continue;
            };
            for v in p.ends {
                if q.ends.contains(&v) {
                    shared.push((v, [j, i]));
                }
            }
        }
    }
    if shared.is_empty() {
        return Ok(CrossingEndPlan::NotApplicable);
    }

    // Classifying convexity may populate UV trims: on a copy.
    let splits = b.with_rollback_untouched(
        |copy| {
            let mut found = Vec::new();
            for &(v, pair) in &shared {
                k.check_cancelled(OP)?;
                // a vertex where three or more picks meet is the joint construction's
                let picks_there = ends.iter().filter(|at| at.contains(&v)).count();
                if picks_there != 2 {
                    continue;
                }
                if let Some(split) = split_at(k, copy, picked, &picks, v, pair)? {
                    found.push(split);
                }
            }
            Ok(found)
        },
        |_| false,
    )?;
    if splits.is_empty() {
        return Ok(CrossingEndPlan::NotApplicable);
    }

    // picks sharing a vertex go together, but for the split vertices: each pick's group,
    // named by its first member
    let mut group: Vec<usize> = (0..count).collect();
    for i in 0..count {
        for j in 0..i {
            let (Some(a), Some(z)) = (ends.get(i), ends.get(j)) else {
                continue;
            };
            let joined = a.iter().any(|v| {
                z.contains(v)
                    && !splits
                        .iter()
                        .any(|s| s.at == *v && [s.first, s.second].contains(&i))
            });
            if !joined {
                continue;
            }
            let (Some(&gi), Some(&gj)) = (group.get(i), group.get(j)) else {
                continue;
            };
            let (keep, merge) = (gi.min(gj), gi.max(gj));
            for g in &mut group {
                if *g == merge {
                    *g = keep;
                }
            }
        }
    }

    // each group's pass: the second where a split puts one of its picks there, the first
    // otherwise; a group a split puts in both passes is not split
    let mut second_group = vec![None; count];
    for s in &splits {
        let (Some(&gf), Some(&gs)) = (group.get(s.first), group.get(s.second)) else {
            return Ok(CrossingEndPlan::NotApplicable);
        };
        for (g, later) in [(gf, false), (gs, true)] {
            match second_group.get(g).copied().flatten() {
                Some(was) if was != later => return Ok(CrossingEndPlan::NotApplicable),
                Some(_) => {}
                None => {
                    if let Some(slot) = second_group.get_mut(g) {
                        *slot = Some(later);
                    }
                }
            }
        }
    }

    let mut first = Vec::new();
    let mut second = Vec::new();
    reserve(&mut first, count)?;
    reserve(&mut second, count)?;
    for (i, &e) in picked.iter().enumerate() {
        let Some(&size) = sizes.get(i).or_else(|| sizes.first()) else {
            return Ok(CrossingEndPlan::NotApplicable);
        };
        let later = group
            .get(i)
            .and_then(|&g| second_group.get(g).copied().flatten())
            .unwrap_or(false);
        if later {
            second.push((e, size));
        } else {
            first.push((e, size));
        }
    }
    if first.is_empty() || second.is_empty() {
        return Ok(CrossingEndPlan::NotApplicable);
    }
    Ok(CrossingEndPlan::Passes(CrossingEndPasses::new(
        first, second,
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boolean::api_brep::{boolean_difference, boolean_union};
    use crate::math::Point3;
    use crate::primitive::api_primitives::create_box;
    use crate::query::api_queries::get_edges;
    use crate::topology::edge;

    /// The straight edge from `a` to `b`, either way round.
    fn edge_between(b: &Brep, p: [f64; 3], q: [f64; 3]) -> EdgeId {
        let (p, q) = (Point3::new(p[0], p[1], p[2]), Point3::new(q[0], q[1], q[2]));
        get_edges(b)
            .unwrap()
            .into_iter()
            .find(|&e| {
                let (s, t) = edge::start_end_vertices(b, e).unwrap();
                let s = b.vertex(s.unwrap()).unwrap().point;
                let t = b.vertex(t.unwrap()).unwrap().point;
                (s.distance(p) < 1e-9 && t.distance(q) < 1e-9)
                    || (s.distance(q) < 1e-9 && t.distance(p) < 1e-9)
            })
            .unwrap()
    }

    /// The 40 x 30 x 20 box less the notch `x > 20, y > 15`: at (20, 15, 20) the upright is
    /// concave, the top edges convex.
    fn l_block(k: &mut Kernel) -> Brep {
        let block = create_box(k, Point3::new(0.0, 0.0, 0.0), 40.0, 30.0, 20.0).unwrap();
        let cut = create_box(k, Point3::new(20.0, 15.0, -1.0), 21.0, 16.0, 22.0).unwrap();
        boolean_difference(k, block, cut).unwrap()
    }

    fn passes(plan: CrossingEndPlan) -> Option<(Vec<EdgeId>, Vec<EdgeId>)> {
        match plan {
            CrossingEndPlan::NotApplicable => None,
            CrossingEndPlan::Passes(p) => Some(p.edges()),
        }
    }

    #[test]
    fn the_l_block_s_convex_top_chamfer_goes_before_its_concave_upright() {
        let mut k = Kernel::default();
        let mut b = l_block(&mut k);
        let upright = edge_between(&b, [20.0, 15.0, 0.0], [20.0, 15.0, 20.0]);
        let top_x = edge_between(&b, [20.0, 15.0, 20.0], [40.0, 15.0, 20.0]);
        let top_y = edge_between(&b, [20.0, 15.0, 20.0], [20.0, 30.0, 20.0]);
        // either order of the picks
        for picked in [[upright, top_x], [top_x, upright]] {
            let got = passes(plan(&k, &mut b, &picked, &[2.0]).unwrap());
            assert_eq!(got, Some((vec![top_x], vec![upright])));
        }
        // every edge at the vertex chamfered: the joint construction's mitre
        let all = [upright, top_x, top_y];
        assert!(passes(plan(&k, &mut b, &all, &[2.0]).unwrap()).is_none());
        // two convex top edges: no split
        assert!(passes(plan(&k, &mut b, &[top_x, top_y], &[2.0]).unwrap()).is_none());
    }

    /// The pillar's foot (material and space exchanged): the sharp edge is a concave foot
    /// edge, so the concave foot chamfer goes first and the convex upright second.
    #[test]
    fn the_pillar_s_concave_foot_chamfer_goes_before_its_convex_upright() {
        let mut k = Kernel::default();
        let plate = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 40.0, 40.0, 4.0).unwrap();
        let pillar = create_box(&mut k, Point3::new(0.0, 0.0, 4.0), 20.0, 20.0, 20.0).unwrap();
        let mut b = boolean_union(&mut k, plate, pillar).unwrap();
        let upright = edge_between(&b, [20.0, 20.0, 4.0], [20.0, 20.0, 24.0]);
        let foot = edge_between(&b, [0.0, 20.0, 4.0], [20.0, 20.0, 4.0]);
        let got = passes(plan(&k, &mut b, &[upright, foot], &[2.0, 1.0]).unwrap());
        assert_eq!(got, Some((vec![foot], vec![upright])));
    }

    /// A pick that meets a split pick at its other end goes in that pick's pass.
    #[test]
    fn a_pick_meeting_a_split_pick_elsewhere_goes_in_its_pass() {
        let mut k = Kernel::default();
        let mut b = l_block(&mut k);
        let upright = edge_between(&b, [20.0, 15.0, 0.0], [20.0, 15.0, 20.0]);
        let top_x = edge_between(&b, [20.0, 15.0, 20.0], [40.0, 15.0, 20.0]);
        let end_x = edge_between(&b, [40.0, 15.0, 20.0], [40.0, 15.0, 0.0]);
        let got = passes(plan(&k, &mut b, &[upright, top_x, end_x], &[2.0]).unwrap());
        assert_eq!(got, Some((vec![top_x, end_x], vec![upright])));
    }
}
