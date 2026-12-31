//! Edges of solids that touch in one body and lie on each other (#43775): where two halves of a cut
//! block are stitched to one body, each half has its own edge along the cut's rim. A pick there
//! means the edge of both, and a blend is made on each solid by itself.

use solidcore_record::Vec3;
use solidcraft_geom::prelude::*;

use crate::body::Body;
use crate::history::EdgeOrigin;
use crate::swept_face::{Together, solids_apart, stopped, unless_stopped};
use crate::{KernelError, Result};

/// Where along an edge it is compared with another one, as parts of its interval.
const COMPARED: [f64; 7] = [0.0, 0.13, 0.29, 0.5, 0.67, 0.86, 1.0];

/// How far apart two edges of `body` that lie on each other may run.
fn on_each_other(body: &Body) -> f64 {
    body.tolerance().max(body.size() * 1e-6)
}

/// Whether edges `a` and `b` of `body` run along each other from end to end.
fn same_run(body: &Body, a: usize, b: usize) -> bool {
    let tolerance = on_each_other(body);
    let along = |a: usize, b: usize| {
        let Some(curve) = body.edge_curve(a) else { return false };
        let [t0, t1] = curve.interval();
        COMPARED.iter().all(|part| {
            let Some(p) = curve.point(t0 + (t1 - t0) * part).filter(|p| p.is_finite()) else { return false };
            // Deliberate: an edge that can't be measured is not known to lie there.
            matches!(crate::curvature_comb::edge_distance(body, b, p), Ok(Some(d)) if d <= tolerance)
        })
    };
    along(a, b) && along(b, a)
}

/// The two ends of edge `e` of `body`.
fn ends(body: &Body, e: usize) -> Option<[Vec3; 2]> {
    let curve = body.edge_curve(e)?;
    let [t0, t1] = curve.interval();
    Some([curve.point(t0)?, curve.point(t1)?])
}

/// The edges of `body` that run along its edge `e` from end to end, `e` itself not among them,
/// `passed_over` telling which no blend takes (a seam or a smooth join).
fn runs_along(body: &Body, e: usize, passed_over: &[bool]) -> Vec<usize> {
    let tolerance = on_each_other(body);
    let Some([p, q]) = ends(body, e) else { return Vec::new() };
    let closed = p.dist(q) <= tolerance;
    let may = |other: usize| {
        ends(body, other).is_some_and(|[a, b]| {
            let meets = |a: Vec3, b: Vec3| a.dist(p) <= tolerance && b.dist(q) <= tolerance;
            // (a closed edge may start anywhere along itself)
            if closed { a.dist(b) <= tolerance } else { meets(a, b) || meets(b, a) }
        })
    };
    (0..body.edge_count())
        .filter(|&other| other != e && !passed_over.get(other).copied().unwrap_or(false) && may(other) && same_run(body, e, other))
        .collect()
}

/// `body`'s solids, and per solid which edge of `body` each of its edges is. `None` where that is
/// not told.
fn solids_with_edges(body: &Body) -> Result<Option<Vec<(Body, Vec<Option<usize>>)>>> {
    let Some(solids) = unless_stopped(body.lumps())? else { return Ok(None) };
    Ok(solids
        .into_iter()
        .map(|solid| {
            let of = |origins: &[EdgeOrigin]| match origins {
                [EdgeOrigin::Edge { operand: 0, edge }] => Some(*edge),
                _ => None,
            };
            let edges = solid.history()?.edges.iter().map(|e| of(&e.origins)).collect();
            Some((solid, edges))
        })
        .collect())
}

/// Whether `edges` of `body` (their indices in the body's edge order) lie on each other from end to
/// end, each the edge of another solid of the body: a pick there means the one edge the solids share
/// to look at, and [`crate::fillet`] and [`crate::chamfer`] blend it on each of them.
///
/// # Errors
/// A stop.
pub fn edges_of_touching_solids(body: &Body, edges: &[usize]) -> Result<bool> {
    let [first, others @ ..] = edges else { return Ok(false) };
    if others.is_empty() || body.is_mesh() || body.held_body().is_some() || body.material_region_count() < 2 {
        return Ok(false);
    }
    if !others.iter().all(|&e| same_run(body, *first, e)) {
        return Ok(false);
    }
    let Some(solids) = solids_with_edges(body)? else { return Ok(false) };
    let of_one = |own: &[Option<usize>]| own.iter().flatten().filter(|e| edges.contains(e)).count();
    let counts: Vec<usize> = solids.iter().map(|(_, own)| of_one(own)).collect();
    Ok(counts.iter().all(|&n| n < 2) && counts.iter().sum::<usize>() == edges.len())
}

/// The blend of the edges `picked` of `body`, where one of them has the edge of a touching solid
/// lying on it: `on_one` blends one solid, given the picks it has an edge at (their places in
/// `picked`) and a point on each of those edges, and says which of them a larger blend removed whole.
/// A pick is one of those when every solid it was on says so. `None` where no picked edge has
/// another lying on it.
///
/// # Errors
/// What `on_one` refuses, a stop, or that the solids can't be blended by themselves.
pub(crate) fn blended_on_each_solid(
    body: &Body,
    picked: &[usize],
    passed_over: &[bool],
    on_one: impl Fn(&Body, &[usize], &[Vec3]) -> Result<(Body, Vec<bool>)>,
) -> Result<Option<(Body, Vec<bool>)>> {
    if body.is_mesh() || body.held_body().is_some() || body.material_region_count() < 2 {
        return Ok(None);
    }
    let with: Vec<Vec<usize>> = picked.iter().map(|&e| [vec![e], runs_along(body, e, passed_over)].concat()).collect();
    if with.iter().all(|edges| edges.len() < 2) {
        return Ok(None);
    }
    let Some(mut solids) = solids_with_edges(body)? else { return Err(by_themselves()) };
    // (two edges of one solid on each other, the sides of a closed slit, are no touching solids)
    let of_solids = |edges: &[usize]| solids.iter().filter(|(_, own)| own.iter().flatten().any(|e| edges.contains(e))).count();
    if with.iter().all(|edges| of_solids(edges) < 2) {
        return Ok(None);
    }
    let on = picked_on(&solids, &with);
    let mut blended = std::collections::BTreeSet::new();
    // the first solid the blend is too large for, and its picks
    let mut too_large: Option<(String, Vec<usize>)> = None;
    let (mut asked, mut dropped) = (vec![0usize; picked.len()], vec![0usize; picked.len()]);
    for (k, (solid, own)) in solids.iter_mut().enumerate() {
        let (mut group, mut at, mut taken) = (Vec::new(), Vec::new(), Vec::new());
        for (i, edges) in with.iter().enumerate().filter(|(i, _)| on.get(*i).is_none_or(|on| on.contains(&k))) {
            for e in own.iter().enumerate().filter(|(_, from)| from.is_some_and(|from| edges.contains(&from))).map(|(e, _)| e) {
                // (picked twice: once by each of the solids' edges)
                if taken.contains(&e) {
                    continue;
                }
                taken.push(e);
                let middle = crate::blend_smlib::exact_middle(solid, e).ok_or_else(by_themselves)?;
                group.push(i);
                at.push(middle);
            }
        }
        if group.is_empty() {
            continue;
        }
        let (made, gone) = match on_one(solid, &group, &at) {
            Ok(done) => done,
            Err(e) if stopped() => return Err(e),
            Err(e) => match (e, too_large) {
                // (the others are still asked: what to do depends on whether one of them takes it)
                (KernelError::TooLarge(why), None) => {
                    too_large = Some((why, group));
                    continue;
                }
                (_, Some((why, _))) => return Err(KernelError::TooLarge(why)),
                (e, None) => return Err(e),
            },
        };
        for (&i, gone) in group.iter().zip(gone) {
            if let (Some(asked), Some(dropped)) = (asked.get_mut(i), dropped.get_mut(i)) {
                *asked += 1;
                *dropped += usize::from(gone);
            }
        }
        *solid = crate::record::after(made, solid, &crate::record::counts(&[body]));
        blended.insert(k);
    }
    if let Some((why, group)) = too_large {
        let another = group.iter().any(|&i| asked.get(i).is_some_and(|&n| n > 0));
        return Err(KernelError::TooLarge(if another { format!("{why}; {ANOTHER_TAKES_IT}") } else { why }));
    }
    let solids: Vec<Body> = solids.into_iter().map(|(solid, _)| solid).collect();
    let Together::Made(made, history) = solids_apart(&solids, &blended)? else { return Err(by_themselves()) };
    let made = made.with_checked_history(history, &crate::record::counts(&[body]));
    Ok(Some((made, asked.iter().zip(&dropped).map(|(asked, gone)| *asked > 0 && asked == gone).collect())))
}

/// Per pick the solids it is on, `with` the edges of the body that run along each pick. A pick whose
/// edge runs on smoothly, over other picks, to one that is a single solid's edge is on that solid
/// alone: a round along a box's front edge doesn't take the foot of a smaller box standing flush on
/// it. Any other pick is on every solid that has an edge there.
fn picked_on(solids: &[(Body, Vec<Option<usize>>)], with: &[Vec<usize>]) -> Vec<Vec<usize>> {
    let mut on: Vec<Vec<usize>> = vec![Vec::new(); with.len()];
    let mut alone: Vec<Vec<usize>> = vec![Vec::new(); with.len()];
    for (k, (solid, own)) in solids.iter().enumerate() {
        // the solid's edges at the picks
        let at: Vec<(usize, usize)> = with
            .iter()
            .enumerate()
            .flat_map(|(i, edges)| {
                own.iter().enumerate().filter(|(_, from)| from.is_some_and(|from| edges.contains(&from))).map(move |(e, _)| (i, e))
            })
            .collect();
        let mut reached: Vec<bool> = at
            .iter()
            .map(|&(i, _)| with.get(i).is_some_and(|edges| own.iter().flatten().filter(|e| edges.contains(e)).count() == edges.len()))
            .collect();
        let mut from: Vec<usize> = reached.iter().enumerate().filter(|(_, r)| **r).map(|(n, _)| n).collect();
        while let Some(n) = from.pop() {
            let Some(&(_, e)) = at.get(n) else { continue };
            for (m, &(_, other)) in at.iter().enumerate() {
                if let Some(seen) = reached.get_mut(m).filter(|seen| !**seen)
                    && runs_on(solid, e, other)
                {
                    *seen = true;
                    from.push(m);
                }
            }
        }
        for (&(i, _), reached) in at.iter().zip(reached) {
            for list in [Some(&mut on), reached.then_some(&mut alone)].into_iter().flatten() {
                if let Some(list) = list.get_mut(i).filter(|list| !list.contains(&k)) {
                    list.push(k);
                }
            }
        }
    }
    on.into_iter().zip(alone).map(|(on, alone)| if alone.is_empty() { on } else { alone }).collect()
}

/// Whether edges `a` and `b` of `solid` meet at an end of both and run on into each other there
/// smoothly.
fn runs_on(solid: &Body, a: usize, b: usize) -> bool {
    let tolerance = on_each_other(solid);
    // each end of an edge, and the way the edge leaves it
    let leaving = |e: usize| {
        let curve = solid.edge_curve(e)?;
        let [t0, t1] = curve.interval();
        Some([(curve.point(t0)?, curve.tangent(t0)?), (curve.point(t1)?, -curve.tangent(t1)?)])
    };
    let (Some(of_a), Some(of_b)) = (leaving(a), leaving(b)) else { return false };
    let on = -solidcraft_geom::TANGENT_CHAIN.cos();
    of_a.into_iter().any(|(p, way)| of_b.into_iter().any(|(q, other)| p.dist(q) <= tolerance && way.dot(other) <= on))
}

/// What helps where the blend is too large for one of the solids that touch along its edge, and
/// another one takes it.
const ANOTHER_TAKES_IT: &str = "solids of the body touch along the edge, and another one of them takes this blend: split the body into \
     its solids, blend that one, then join them again";

/// How a blend is refused where solids touch along its edge and it can't be made on each of them.
fn by_themselves() -> KernelError {
    KernelError::Failed(
        "solids of the body touch along the edge, and the body can't take the blend on each of them: \
         split the body into its solids, blend each, then join them again"
            .into(),
    )
}
