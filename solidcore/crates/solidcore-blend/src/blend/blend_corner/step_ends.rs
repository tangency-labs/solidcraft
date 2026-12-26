//! Run-on step corners: separate Ends on the face between two sections.
//!
//! The end-face mitre classifier identifies rails that run side by side at the vertex.
//! Each End is built on the original body. Convex Ends remove material, so their joint
//! result is the intersection of those bodies; concave Ends add material and take the
//! union. The boolean trims the end ribs and the intervening face together, including
//! crossings of the ribs on that face. No mitre or rail crossing is invented.
//!
//! Two blended edges opposite each other at a vertex of four edges share no face
//! ([`plan_opposite`]): a spout's upright edge and the sloping edge of the funnel below it.
//! Where the side edges between them are of the other convexity, each blend ends on a face
//! of the other edge, as it does alone, and the two are combined the same way.
//!
//! Deviations: native construction, no recursion.

use crate::blend::blend_corner::separate_ends::SectionKind;
use crate::blend::fillet_corner::topology::check_tangential_edgeuse_at_vertex;
use crate::blend::fillet_executive::session::{FilletSession, BAND_CHAIN_TANGENCY};
use crate::blend::fillet_solver::p1::FilletSurfaceGeneratorType;
use crate::blend::fillet_solver::p5::{is_concave_edge, is_convex_edge};
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::rad_to_deg;
use crate::surface::procedural_blend::chamfer::ChamferSize;
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};

/// Groups whose ordinary corners stay together, separated at run-on steps.
pub struct StepEnds {
    /// Positions in the caller's selection, each built on the original body.
    pub groups: Vec<Vec<usize>>,
    /// Concave Ends add material; convex Ends remove it.
    pub concave: bool,
}

/// Plan the independent Ends of run-on steps. Recognition uses the end-face mitre's
/// second-order rail test and its own tangency tolerance, including curved supports.
/// Other selected corners retain their joint construction.
///
/// # Errors
/// Cancellation and failures preparing or classifying the selected blends.
pub fn plan(
    k: &mut Kernel,
    b: &mut Brep,
    picked: &[EdgeId],
    sizes: &[f64],
    kind: SectionKind,
) -> Result<Option<StepEnds>> {
    let mut ordinary = Vec::new();
    let mut candidates = Vec::new();
    for (i, &a) in picked.iter().enumerate() {
        k.check_cancelled("blend::blend_corner::step_ends::plan")?;
        for (j, &z) in picked.iter().enumerate().take(i) {
            for v in [edge::start_vertex(b, a)?, edge::end_vertex(b, a)?]
                .into_iter()
                .flatten()
            {
                if edge::start_vertex(b, z)? != Some(v) && edge::end_vertex(b, z)? != Some(v) {
                    continue;
                }
                let af = edge::faces(b, a, None)?;
                let zf = edge::faces(b, z, None)?;
                if vertex::edges(b, v, None)?.len() == 4
                    && af.iter().filter(|f| zf.contains(f)).count() == 1
                {
                    candidates.push([i, j]);
                } else {
                    ordinary.push([i, j]);
                }
            }
        }
    }
    if candidates.is_empty() {
        return Ok(None);
    }
    // This construction combines removals or additions. A mixed selection belongs to
    // its own corner events (notably the Roll-over), whose preparation must be left to
    // their planner. Qualify the signs before asking a session to create any corners.
    let sign = b.with_rollback_untouched(
        |b| {
            let mut sign = None;
            for &e in picked {
                let concave = is_concave_edge(k, b, e)?;
                if sign.is_some_and(|s| s != concave) {
                    return Ok(None);
                }
                sign = Some(concave);
            }
            Ok(sign)
        },
        |_| false,
    )?;
    let Some(concave) = sign else {
        return Ok(None);
    };
    let pairs = {
        let mut session = FilletSession::new(k, b)?;
        match kind {
            SectionKind::Round => session.prepare_per_edge_constant_radius(
                k,
                picked,
                sizes,
                &[FilletSurfaceGeneratorType::Circular],
                1,
                1.0,
            )?,
            SectionKind::Chamfer => {
                let sizes: Vec<_> = sizes
                    .iter()
                    .map(|&d| ChamferSize::Distances([d, d]))
                    .collect();
                session.prepare_chamfers_along(k, picked, &sizes, &[])?;
            }
        }
        session.create_corners(k, None)?;
        session.step_end_pairs(k)?
    };
    let mut steps = Vec::new();
    for [i, j] in candidates {
        let pair = match (picked.get(i), picked.get(j)) {
            (Some(&a), Some(&z)) => [a, z],
            _ => return Ok(None),
        };
        if pairs.iter().any(|&p| p == pair || p == [pair[1], pair[0]]) {
            steps.push([i, j]);
        } else {
            ordinary.push([i, j]);
        }
    }
    if steps.is_empty() {
        return Ok(None);
    }
    Ok(groups(picked.len(), &ordinary, &steps, concave))
}

/// Plan the independent Ends of blends that meet only across a vertex of four edges, their
/// edges opposite each other there, where both side edges are of the other convexity than the
/// blends (a spout's upright edges with the funnel's sloping edges below them, or the same
/// cut into a block). What a blend takes off (or, concave, adds) then lies on its own side of
/// the faces it ends on, so each is the End its edge has when blended alone. Where a side
/// edge is smooth or of the blends' own convexity they run into each other, and the corner is
/// a Join's or a Turn's.
///
/// Smooth is within the tangency tolerance a corner's Ends are chosen by (10 degrees), not only
/// exactly so. Below it the Ends are not each on a face of the other edge: two edges nearly in
/// line each end square at the vertex ([`super::end::end_at_smooth_vertex`]), and their
/// combination would keep a thin web between the two flat ends.
///
/// Every other two edges that meet stay together, and no two blends parted may share a face:
/// nothing would check that their bands on it are clear of each other.
///
/// # Errors
/// Cancellation, and those of the topology queries and the convexity tests.
pub fn plan_opposite(k: &Kernel, b: &mut Brep, picked: &[EdgeId]) -> Result<Option<StepEnds>> {
    let faces = picked
        .iter()
        .map(|&e| edge::faces(b, e, None))
        .collect::<Result<Vec<_>>>()?;
    let mut ordinary = Vec::new();
    let mut candidates = Vec::new();
    for (i, (&a, af)) in picked.iter().zip(&faces).enumerate() {
        k.check_cancelled("blend::blend_corner::step_ends::plan_opposite")?;
        for (j, (&z, zf)) in picked.iter().zip(&faces).enumerate().take(i) {
            for v in [edge::start_vertex(b, a)?, edge::end_vertex(b, a)?]
                .into_iter()
                .flatten()
            {
                if edge::start_vertex(b, z)? != Some(v) && edge::end_vertex(b, z)? != Some(v) {
                    continue;
                }
                match opposite_sides(b, v, [a, z], [af, zf])? {
                    Some(sides) => candidates.push(([i, j], v, sides)),
                    None => ordinary.push([i, j]),
                }
            }
        }
    }
    if candidates.is_empty() {
        return Ok(None);
    }
    let judged = b.with_rollback_untouched(
        |b| {
            let mut sign = None;
            for &e in picked {
                let concave = is_concave_edge(k, b, e)?;
                if sign.is_some_and(|s| s != concave) {
                    return Ok(None);
                }
                sign = Some(concave);
            }
            let Some(concave) = sign else {
                return Ok(None);
            };
            let mut steps = Vec::new();
            for (pair, v, [s, t]) in candidates {
                let mut other = |e: EdgeId| -> Result<bool> {
                    let Some(side) = edge::edgeuses(b, e, None, None)?.first().copied() else {
                        return Ok(false);
                    };
                    let tolerance = rad_to_deg(BAND_CHAIN_TANGENCY);
                    if check_tangential_edgeuse_at_vertex(k, b, side, v, tolerance)? {
                        return Ok(false);
                    }
                    if concave {
                        is_convex_edge(k, b, e)
                    } else {
                        is_concave_edge(k, b, e)
                    }
                };
                if other(s)? && other(t)? {
                    steps.push(pair);
                } else {
                    ordinary.push(pair);
                }
            }
            Ok(Some((concave, steps)))
        },
        |_| false,
    )?;
    let Some((concave, steps)) = judged else {
        return Ok(None);
    };
    if steps.is_empty() {
        return Ok(None);
    }
    let Some(plan) = groups(picked.len(), &ordinary, &steps, concave) else {
        return Ok(None);
    };
    let groups = fewest(plan.groups, &steps);
    let on = |group: &[usize]| -> Vec<FaceId> {
        group
            .iter()
            .filter_map(|&i| faces.get(i))
            .flatten()
            .copied()
            .collect()
    };
    for (n, group) in groups.iter().enumerate() {
        let own = on(group);
        if groups
            .iter()
            .take(n)
            .any(|other| on(other).iter().any(|f| own.contains(f)))
        {
            return Ok(None);
        }
    }
    Ok(Some(StepEnds { groups, concave }))
}

/// The two side edges at `v` where `pair`, on the faces `faces`, are opposite each other round
/// a vertex of four edges: each side edge lies between a face of the one and a face of the
/// other. `None` at any other vertex.
fn opposite_sides(
    b: &Brep,
    v: VertexId,
    pair: [EdgeId; 2],
    faces: [&[FaceId]; 2],
) -> Result<Option<[EdgeId; 2]>> {
    let [af, zf] = faces;
    let all = vertex::edges(b, v, None)?;
    if all.len() != 4 || af.iter().any(|f| zf.contains(f)) {
        return Ok(None);
    }
    let sides: Vec<EdgeId> = all.into_iter().filter(|e| !pair.contains(e)).collect();
    let &[s, t] = sides.as_slice() else {
        return Ok(None);
    };
    for side in [s, t] {
        let between = edge::faces(b, side, None)?;
        if between.len() != 2
            || !between.iter().any(|f| af.contains(f))
            || !between.iter().any(|f| zf.contains(f))
        {
            return Ok(None);
        }
    }
    Ok(Some([s, t]))
}

/// `groups` put together where no step parts them, so blends that do not meet are built, and
/// checked against each other, in one: a spout's upright edges in one group and the sloping
/// edges in the other.
fn fewest(groups: Vec<Vec<usize>>, steps: &[[usize; 2]]) -> Vec<Vec<usize>> {
    let mut out: Vec<Vec<usize>> = Vec::new();
    for group in groups {
        let clear = out.iter_mut().find(|other| {
            !steps.iter().any(|[i, j]| {
                (group.contains(i) && other.contains(j)) || (group.contains(j) && other.contains(i))
            })
        });
        if let Some(other) = clear {
            other.extend(group);
        } else {
            out.push(group);
        }
    }
    for group in &mut out {
        group.sort_unstable();
    }
    out
}

/// Preserve every ordinary joint corner when partitioning the independent Ends.
fn groups(
    count: usize,
    ordinary: &[[usize; 2]],
    steps: &[[usize; 2]],
    concave: bool,
) -> Option<StepEnds> {
    // Other selected corners retain their ordinary joint construction.
    let mut component: Vec<usize> = (0..count).collect();
    for &[i, j] in ordinary {
        let (Some(&ci), Some(&cj)) = (component.get(i), component.get(j)) else {
            return None;
        };
        for c in &mut component {
            if *c == ci {
                *c = cj;
            }
        }
    }
    if steps
        .iter()
        .any(|[i, j]| component.get(*i) == component.get(*j))
    {
        return None;
    }
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for (i, &c) in component.iter().enumerate() {
        if component.iter().take(i).any(|&old| old == c) {
            continue;
        }
        groups.push(
            component
                .iter()
                .enumerate()
                .filter_map(|(j, &d)| (c == d).then_some(j))
                .collect(),
        );
    }
    Some(StepEnds { groups, concave })
}

#[cfg(test)]
mod tests {
    use super::fewest;

    /// A spout's uprights 0 and 1, each over its own sloping edge 2 and 3: two groups, not four.
    #[test]
    fn blends_no_step_parts_are_built_in_one_group() {
        let alone = vec![vec![0], vec![1], vec![2], vec![3]];
        let steps = [[2, 0], [3, 1]];
        assert_eq!(fewest(alone, &steps), [vec![0, 1], vec![2, 3]]);
    }

    /// Three storeys, 0 over 1 over 2: only the two that meet are parted.
    #[test]
    fn a_step_parts_only_the_two_blends_that_meet_there() {
        let alone = vec![vec![0], vec![1], vec![2]];
        assert_eq!(fewest(alone, &[[1, 0], [2, 1]]), [vec![0, 2], vec![1]]);
    }
}
