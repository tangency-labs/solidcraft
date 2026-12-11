//! World rays against many bodies at once (`view.pick` with `rays`, #24499): where each ray first
//! meets each body, decided on the bodies' exact faces, edges and vertices ([`Body::fire_ray`]),
//! never on a mesh. A body a ray cannot meet is left out by its box (the exact one when measured,
//! else the loose one, [`Body::ray_bounds_entry`], kept with the body); where only the nearest
//! hit counts, a ray is fired at its bodies nearest box first and never at a body whose box
//! starts beyond the nearest hit it has. A body's rays are fired together ([`Body::fire_rays`]:
//! the search structure of its solidcore form and the record's faces a hit reads are kept with
//! the body, not made once a ray or a call; the structure is made again only after a ray's solve
//! changed what it reads), and different bodies on different threads.

use std::collections::BTreeMap;

use solidcore_record::Vec3;

use crate::{Body, KernelError, RayPick, Result};

/// Most threads one call spreads its bodies over.
const THREADS: usize = 16;

/// One body's answer to one ray of [`fire_rays_at`].
#[derive(Clone, Debug, PartialEq)]
pub struct BodyRayHit {
    /// The body's index in the bodies given.
    pub body: usize,
    /// Where the ray first meets it ([`Body::fire_ray`]), or the error firing at it failed with.
    pub hit: Result<RayPick>,
}

/// For each of `rays` (`(origin, dir)`), in order, the bodies of `bodies` it meets, each with its
/// exact hit ([`Body::fire_ray`]) or the error firing at it failed with, in the order of
/// `bodies`; a body the ray misses is not listed. The answers are those of firing each ray at
/// each body alone, one ray after another.
///
/// With `nearest`, only each ray's nearest hit counts: a body whose exact box the ray enters
/// beyond the nearest hit found so far is not fired at (no hit of it can be nearer,
/// [`Body::ray_bounds_entry`]). Every body whose hit is the nearest, or at the nearest's
/// distance, is still listed, so the nearest hit and the first body at a tie are the ones the
/// whole list gives; bodies behind it may be left out, with their hits and their errors.
pub fn fire_rays_at(bodies: &[&Body], rays: &[(Vec3, Vec3)], nearest: bool) -> Vec<Vec<BodyRayHit>> {
    // Each body's box (`Body::ray_box`: the exact one when measured, else the loose one), worked
    // out once and kept with the body: those not known yet, side by side.
    let cold: Vec<&Body> = bodies.iter().copied().filter(|b| !b.has_cached_bounds()).collect();
    if cold.len() > 1 {
        crate::par::for_each_on_threads(&cold, THREADS, |b| {
            let _ = b.ray_box();
        });
    }
    // Each ray's bodies whose boxes it enters, nearest entry first (in the bodies' order at a tie).
    let queues: Vec<Vec<(f64, usize)>> = rays
        .iter()
        .map(|&(origin, dir)| {
            let mut queue: Vec<(f64, usize)> =
                bodies.iter().enumerate().filter_map(|(i, b)| b.ray_bounds_entry(origin, dir).map(|entry| (entry, i))).collect();
            queue.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            queue
        })
        .collect();
    let mut out: Vec<Vec<BodyRayHit>> = rays.iter().map(|_| Vec::new()).collect();
    // A hit or an error goes on its ray's list (a miss does not); a hit's depth comes back.
    let keep = |out: &mut Vec<Vec<BodyRayHit>>, ray: usize, body: usize, hit: Result<Option<RayPick>>| -> Option<f64> {
        let hit = match hit {
            Ok(None) => return None,
            Ok(Some(p)) => Ok(p),
            Err(e) => Err(e),
        };
        let depth = hit.as_ref().ok().map(|p| p.depth);
        if let Some(list) = out.get_mut(ray) {
            list.push(BodyRayHit { body, hit });
        }
        depth
    };
    if nearest {
        // Rounds: each ray still open fires at the next body along it, unless that body's box
        // starts beyond the nearest hit it has (then so does every body after it).
        let mut best: Vec<Option<f64>> = vec![None; rays.len()];
        let mut next: Vec<usize> = vec![0; rays.len()];
        loop {
            let mut round: Vec<(usize, usize)> = Vec::new();
            for (ray, queue) in queues.iter().enumerate() {
                let (Some(at), Some(near)) = (next.get_mut(ray), best.get(ray)) else { continue };
                let Some(&(entry, body)) = queue.get(*at) else { continue };
                if near.is_some_and(|t| entry > t) {
                    *at = queue.len();
                    continue;
                }
                *at += 1;
                round.push((ray, body));
            }
            if round.is_empty() {
                break;
            }
            for (ray, body, hit) in fire_by_body(bodies, rays, &round) {
                if let (Some(depth), Some(near)) = (keep(&mut out, ray, body, hit), best.get_mut(ray)) {
                    *near = Some(near.map_or(depth, |t| t.min(depth)));
                }
            }
        }
    } else {
        let pairs: Vec<(usize, usize)> = queues.iter().enumerate().flat_map(|(ray, queue)| queue.iter().map(move |&(_, body)| (ray, body))).collect();
        for (ray, body, hit) in fire_by_body(bodies, rays, &pairs) {
            let _ = keep(&mut out, ray, body, hit);
        }
    }
    for list in &mut out {
        list.sort_by_key(|h| h.body);
    }
    out
}

/// Fires each `(ray, body)` of `pairs`: a body's rays together ([`Body::fire_rays`]), different
/// bodies side by side. Each pair's answer, a body's pairs in the order given.
fn fire_by_body(bodies: &[&Body], rays: &[(Vec3, Vec3)], pairs: &[(usize, usize)]) -> Vec<(usize, usize, Result<Option<RayPick>>)> {
    let mut by_body: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for &(ray, body) in pairs {
        by_body.entry(body).or_default().push(ray);
    }
    let jobs: Vec<(usize, Vec<usize>)> = by_body.into_iter().collect();
    let answers = crate::par::map_on_threads(&jobs, THREADS, |(body, these)| {
        let Some(b) = bodies.get(*body) else { return Vec::new() };
        let these: Vec<(Vec3, Vec3)> = these.iter().filter_map(|&ray| rays.get(ray).copied()).collect();
        b.fire_rays(&these)
    });
    let mut out = Vec::new();
    for ((body, these), answers) in jobs.iter().zip(answers) {
        // A body whose firing panicked answers each of its rays with that.
        let mut answers = answers.unwrap_or_default().into_iter();
        for &ray in these {
            let hit = answers.next().unwrap_or_else(|| Err(KernelError::Internal("ray: firing at the body stopped".into())));
            out.push((ray, *body, hit));
        }
    }
    out
}
