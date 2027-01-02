//! Edges of solids that touch in one body and lie on each other (#43775): where two halves of a cut
//! block are stitched to one body, each half has its own edge along the cut's rim. A pick there
//! means the edge of both, and a blend is made on each solid by itself.

use cad_geom::det::DetMath;
use cad_geom::vector::directions_aligned;
use solidcore_record::Vec3;
use solidcraft_geom::prelude::*;

use crate::body::Body;
use crate::history::EdgeOrigin;
use crate::swept_face::{Together, solids_apart, solids_first, stopped, unless_stopped};
use crate::text::point_text;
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
/// `passed_over` telling which no blend takes (a seam or a smooth join) and `ends` the ends of each
/// edge.
///
/// # Errors
/// A stop.
fn runs_along(body: &Body, e: usize, passed_over: &[bool], ends: &[Option<[Vec3; 2]>]) -> Result<Vec<usize>> {
    unless_asked_to_stop()?;
    let tolerance = on_each_other(body);
    let at = |e: usize| ends.get(e).copied().flatten();
    let Some([p, q]) = at(e) else { return Ok(Vec::new()) };
    let closed = p.dist(q) <= tolerance;
    let may = |other: usize| {
        at(other).is_some_and(|[a, b]| {
            let meets = |a: Vec3, b: Vec3| a.dist(p) <= tolerance && b.dist(q) <= tolerance;
            // (a closed edge may start anywhere along itself)
            if closed { a.dist(b) <= tolerance } else { meets(a, b) || meets(b, a) }
        })
    };
    Ok((0..ends.len())
        .filter(|&other| other != e && !passed_over.get(other).copied().unwrap_or(false) && may(other) && same_run(body, e, other))
        .collect())
}

/// Per list of picked edges of `body`: the edges of its other solids that lie on them from end to
/// end and are not picked themselves. A pick there is the edge of each of those solids, so a tangent
/// chain is to run on along each of them, not only along the one the pick happened to take.
///
/// # Errors
/// A stop.
pub(crate) fn on_other_solids(body: &Body, picked: &[Vec<usize>], passed_over: &[bool]) -> Result<Vec<Vec<usize>>> {
    if body.is_mesh() || body.held_body().is_some() || body.material_region_count() < 2 {
        return Ok(vec![Vec::new(); picked.len()]);
    }
    let ends: Vec<Option<[Vec3; 2]>> = (0..body.edge_count()).map(|e| ends(body, e)).collect();
    let mut solids: Option<Vec<Vec<usize>>> = None;
    let mut others = Vec::with_capacity(picked.len());
    for picked in picked {
        let mut out: Vec<usize> = Vec::new();
        for &e in picked {
            let along = runs_along(body, e, passed_over, &ends)?;
            if along.is_empty() {
                continue;
            }
            let solids = match &mut solids {
                Some(solids) => solids,
                none => none.insert(solids_of_edges(body)?),
            };
            let of = |e: usize| solids.get(e).map_or(&[][..], Vec::as_slice);
            let of_another = |other: usize| matches!((of(e), of(other)), ([k], [l]) if k != l);
            for other in along.into_iter().filter(|&other| of_another(other)) {
                if !picked.contains(&other) && !out.contains(&other) {
                    out.push(other);
                }
            }
        }
        others.push(out);
    }
    Ok(others)
}

/// # Errors
/// A stop, where the caller asked for one.
fn unless_asked_to_stop() -> Result<()> {
    if crate::watch::stopped() {
        return Err(KernelError::Stopped("edges of touching solids cancelled".into()));
    }
    Ok(())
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

/// Per pair of lists of edges of `body`: those of the first that an edge of the second lies on, each
/// the edge of another solid of the body ([`edges_of_touching_solids`]). Of edges that lie on each
/// other the first alone is given, and the search ends when it has `at_most`. The solids are told apart once for all of them, and two edges
/// whose boxes are out of each other's reach are not measured: a rim can have thousands of edges.
///
/// # Errors
/// A stop.
pub fn edges_shared_by_touching_solids(body: &Body, lists: &[(Vec<usize>, Vec<usize>)], at_most: usize) -> Result<Vec<usize>> {
    if body.is_mesh() || body.held_body().is_some() || body.material_region_count() < 2 {
        return Ok(Vec::new());
    }
    let record = body.record();
    let boxes: Vec<_> = record.edges.iter().map(crate::intersection::edge_box).collect();
    // twice the reach: room for rounding
    let reach = 2.0 * on_each_other(body);
    let apart = |a: usize, b: usize| {
        let of = |e: usize| boxes.get(e).copied().flatten();
        of(a).zip(of(b)).is_some_and(|(a, b)| crate::body::shell_groups::boxes_separate(a, b, reach))
    };
    // per edge the solids it is an edge of
    let mut solids: Option<Vec<Vec<usize>>> = None;
    let mut lies_on_one_of = |a: usize, among: &[usize]| -> Result<bool> {
        for &b in among.iter().filter(|&&b| a != b && !apart(a, b)) {
            unless_asked_to_stop()?;
            if !same_run(body, a, b) {
                continue;
            }
            let solids = match &mut solids {
                Some(solids) => solids,
                none => none.insert(solids_of_edges(body)?),
            };
            let of = |e: usize| solids.get(e).map_or(&[][..], Vec::as_slice);
            if matches!((of(a), of(b)), ([k], [l]) if k != l) {
                return Ok(true);
            }
        }
        Ok(false)
    };
    let mut shared = Vec::new();
    for (edges, others) in lists {
        for &e in edges {
            if shared.len() >= at_most {
                return Ok(shared);
            }
            unless_asked_to_stop()?;
            if !shared.contains(&e) && lies_on_one_of(e, others)? && !lies_on_one_of(e, &shared)? {
                shared.push(e);
            }
        }
    }
    Ok(shared)
}

/// Per edge of `body` which of its solids it is an edge of; none where that is not told.
///
/// # Errors
/// A stop.
fn solids_of_edges(body: &Body) -> Result<Vec<Vec<usize>>> {
    #[cfg(test)]
    TAKEN_APART.with(|n| n.set(n.get() + 1));
    let mut of = vec![Vec::new(); body.edge_count()];
    for (k, (_, own)) in solids_with_edges(body)?.into_iter().flatten().enumerate() {
        for e in own.into_iter().flatten() {
            if let Some(of) = of.get_mut(e) {
                of.push(k);
            }
        }
    }
    Ok(of)
}

#[cfg(test)]
thread_local! {
    /// How often [`solids_of_edges`] took a body apart on this thread.
    static TAKEN_APART: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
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
    let ends: Vec<Option<[Vec3; 2]>> = (0..body.edge_count()).map(|e| ends(body, e)).collect();
    let with: Vec<Vec<usize>> = picked.iter().map(|&e| Ok([vec![e], runs_along(body, e, passed_over, &ends)?].concat())).collect::<Result<_>>()?;
    if with.iter().all(|edges| edges.len() < 2) {
        return Ok(None);
    }
    let Some(mut solids) = solids_with_edges(body)? else { return Err(by_themselves()) };
    // (two edges of one solid on each other, the sides of a closed slit, are no touching solids)
    let of_solids = |edges: &[usize]| solids.iter().filter(|(_, own)| own.iter().flatten().any(|e| edges.contains(e))).count();
    if with.iter().all(|edges| of_solids(edges) < 2) {
        return Ok(None);
    }
    let on = picked_on(&solids, &with)?;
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
            Err(e) => match (crate::failure::and_said(e, &which_solid(solid)), too_large) {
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
        return Err(KernelError::TooLarge(if another { format!("{why}; {}", another_takes_it()) } else { why }));
    }
    let solids: Vec<Body> = solids.into_iter().map(|(solid, _)| solid).collect();
    let (made, history) = match solids_apart(&solids, &blended)? {
        Together::Made(made, history) => (made, history),
        Together::Overlap => return Err(not_together("the blended solids would share space")),
        Together::Unproved => return Err(not_together("it isn't certain that the blended solids stay clear of each other")),
    };
    let made = made.with_checked_history(history, &crate::record::counts(&[body]));
    Ok(Some((made, asked.iter().zip(&dropped).map(|(asked, gone)| *asked > 0 && asked == gone).collect())))
}

/// Per pick the solids it is on, `with` the edges of the body that run along each pick. A pick whose
/// edge runs on smoothly, over other picks, to one that is a single solid's edge is on that solid
/// alone: a round along a box's front edge doesn't take the foot of a smaller box standing flush on
/// it. Any other pick is on every solid that has an edge there, and so is an edge picked more than
/// once: a chain that runs on along each of the solids gives it once for each
/// ([`crate::tangent_chains`]).
///
/// # Errors
/// A stop.
fn picked_on(solids: &[(Body, Vec<Option<usize>>)], with: &[Vec<usize>]) -> Result<Vec<Vec<usize>>> {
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
            unless_asked_to_stop()?;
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
    let again = |i: usize| {
        let same = |edges: &Vec<usize>| with.get(i).is_some_and(|own| own.iter().any(|e| edges.contains(e)));
        with.iter().enumerate().any(|(j, edges)| j != i && same(edges))
    };
    Ok(on.into_iter().zip(alone).enumerate().map(|(i, (on, alone))| if alone.is_empty() || again(i) { on } else { alone }).collect())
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
    let least = solidcraft_geom::TANGENT_CHAIN.det_cos();
    of_a.into_iter()
        .any(|(p, way)| of_b.into_iter().any(|(q, other)| p.dist(q) <= tolerance && directions_aligned(way.into(), (-other).into(), least, false)))
}

/// What helps where the blend is too large for one of the solids that touch along its edge, and
/// another one takes it.
fn another_takes_it() -> String {
    format!("solids of the body touch along the edge, and another one of them takes this blend: {}", solids_first("blend that one"))
}

/// What a refusal of one solid's blend says about where that solid is: it has no name of its own in
/// the body.
fn which_solid(solid: &Body) -> String {
    let around = solid.outline_bounds();
    format!(" (this is the solid from {} to {}, one of those of the body that touch along the edge)", point_text(around.min), point_text(around.max))
}

/// How a blend is refused that each of the solids touching along its edge takes, where they aren't
/// one body again after it: `why`.
fn not_together(why: &str) -> KernelError {
    KernelError::Failed(format!("solids of the body touch along the edge, and each of them takes this blend, but {why}: {APART}"))
}

/// What helps where the blended solids can't be one body: Combine doesn't join them either where two
/// curvature-continuous rounds meet along the edge.
const APART: &str = "unstitch the body, stitch the faces of each solid on their own and blend each; they then stay bodies of their own";

/// How a blend is refused where solids touch along its edge and it can't be made on each of them.
fn by_themselves() -> KernelError {
    KernelError::Failed(format!("solids of the body touch along the edge, and the body can't take the blend on each of them: {APART}"))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};

    use super::*;

    /// Twelve-sided pillars standing on each other, sewn from their faces.
    fn pillars() -> Body {
        let corner = |k: usize| {
            let a = std::f64::consts::TAU * k as f64 / 12.0;
            Vec2::new(10.0 * a.det_cos(), 10.0 * a.det_sin())
        };
        let outer = Loop2 { segs: (0..12).map(|k| Seg2::Line { a: corner(k), b: corner(k + 1) }).collect() };
        let regions = [Region2 { outer, holes: vec![] }];
        let faces: Vec<Body> = [(0.0, 5.0), (5.0, 12.0)]
            .into_iter()
            .flat_map(|(from, to)| crate::extrude(&Plane::XY, &regions, from, to).unwrap())
            .flat_map(|solid| crate::unstitch(&solid, &[]).unwrap().0)
            .collect();
        let sewn = crate::surfaces::stitch_at_requested_tolerance(&faces.iter().collect::<Vec<_>>(), 0.0).unwrap();
        assert_eq!((sewn.material_region_count(), sewn.edge_count()), (2, 72));
        sewn
    }

    /// The edges touching solids share, asked for in one go, are those asked for pair by pair
    /// ([`edges_of_touching_solids`]), in the same order; and the body is taken apart once, not once
    /// for each edge of the rim.
    #[test]
    fn shared_edges_asked_in_one_go_are_those_asked_pair_by_pair() {
        let body = pillars();
        let all: Vec<usize> = (0..body.edge_count()).collect();
        let (even, odd): (Vec<usize>, Vec<usize>) = all.iter().partition(|e| **e % 2 == 0);
        let lists = [(all.clone(), all.clone()), (even.clone(), odd.clone()), (odd, even), (vec![0, 999], all)];
        let on = |a: usize, b: usize| edges_of_touching_solids(&body, &[a, b]).unwrap();
        for (n, lists) in [&lists[..1], &lists[1..2], &lists[1..3], &lists[3..], &[]].into_iter().enumerate() {
            let mut want: Vec<usize> = Vec::new();
            for (edges, others) in lists {
                for &e in edges {
                    if !want.contains(&e) && others.iter().any(|&o| on(e, o)) && !want.iter().any(|&o| on(e, o)) {
                        want.push(e);
                    }
                }
            }
            let before = TAKEN_APART.with(std::cell::Cell::get);
            assert_eq!(edges_shared_by_touching_solids(&body, lists, usize::MAX).unwrap(), want, "{n}");
            assert!(TAKEN_APART.with(std::cell::Cell::get) - before <= 1, "{n}");
            let first: Vec<usize> = want.iter().copied().take(2).collect();
            assert_eq!(edges_shared_by_touching_solids(&body, lists, 2).unwrap(), first, "{n}, two at most");
            if n == 0 {
                assert_eq!(want.len(), 12, "one for each side of the rim");
            }
        }
    }

    /// Asked to stop, both searches along a rim end with the stop.
    #[test]
    fn a_search_along_a_rim_can_be_stopped() {
        let body = pillars();
        let all: Vec<usize> = (0..body.edge_count()).collect();
        let stop = solidcraft_smlib::stop::Stop::new();
        stop.stop();
        let lists = [(all.clone(), all)];
        let (shared, along) = stop.within(|| (edges_shared_by_touching_solids(&body, &lists, usize::MAX), runs_along(&body, 0, &[], &[])));
        assert!(matches!(shared, Err(KernelError::Stopped(_))), "{shared:?}");
        assert!(matches!(along, Err(KernelError::Stopped(_))), "{along:?}");
    }
}
