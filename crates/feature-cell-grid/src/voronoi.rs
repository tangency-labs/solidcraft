//! Voronoi cells: irregular convex cells around the hexagonal grid's centres, each centre moved by
//! a pseudo-random offset.
//!
//! # The sites
//! Site `(i, j)` is the hexagonal lattice centre `(i, j)` (see the module docs of the cell grid)
//! moved by an offset worked out from `(seed, i, j)` alone by a small integer hash: a direction and
//! a distance below `irregularity` times half the pitch `p`, the distance between neighbouring
//! centres. Two neighbouring sites therefore never coincide, and a site is the same whatever the
//! field, so a grid split over two parts lines up as the other shapes do. With irregularity 0 the
//! sites are the lattice centres and the cells are the hexagon grid's cells.
//!
//! # A cell
//! The points nearer its site than any other site, less half a web along every side: the site's
//! starting square cut by one half-plane per neighbouring site, the bisector moved half a web
//! towards the site.
//!
//! # Which sites cut a cell
//! A site is at most `d = irregularity * p / 2 <= p / 2` from its lattice centre, and no point of
//! the plane is farther than `p / sqrt 3` from the nearest lattice centre. So every point has a
//! site within `r = p / sqrt 3 + d`, and every point of a cell is within `r` of its own site. A
//! bisector that meets the cell is therefore within `r` of the site: only sites nearer than
//! `2 r <= 2.155 p` give the cell a side. Moving every bisector by the same half web adds no
//! side: a point of the cell half a web or more from all its sides is that far from every other
//! bisector too.
//!
//! The lattice centres of ring `k` (hexagonal distance `k`) are at least `k p sqrt 3 / 2` from
//! the cell's centre, so their sites are at least `k p sqrt 3 / 2 - 2 d` from its site. At
//! irregularity 1 that is `1.598 p` for ring 3, near enough to cut, and `2.464 p` for ring 4, too
//! far: the first [`RINGS`] rings are all of them, at every irregularity.
//!
//! # Clipping
//! A voronoi cell has no lattice lines to snap to. `Whole` keeps only the cells entirely inside
//! the field and `Free` trims a cell to the field as drawn, as with the other shapes. `Snap` fills
//! the field: a cell is trimmed to the field's outline moved in by one web, so the rim along the
//! outline (and around a keep-out) is as wide as the web between two cells.
//!
//! The outline is moved piece by piece ([`inset_loops`]): a line sideways, an arc to a radius one
//! web smaller or larger. At a corner that turns towards the field the moved pieces cross and
//! are cut there; at one that turns away they are joined by an arc of one web about the corner
//! (two lines that turn only a little are lengthened until they meet). A piece the move uses up
//! (an edge or a radius shorter than the web allows) is not handled: on a field's outline the grid
//! then keeps whole cells only and says so. A keep-out that cannot be moved, or whose moved loop
//! would cross another moved loop or nest differently (one within two webs of the outline or of
//! another keep-out), is left as drawn instead: the rest of the field is still filled, and a cell
//! that would come within a web of that keep-out is left solid, with one warning for all of them.
//! Only when the loops still cross with such keep-outs left as drawn does the grid keep whole cells
//! only. Where the field is narrower than two webs the moved outline crosses itself, so every
//! cell, whole or trimmed, is measured against the outline as drawn and left solid when it comes
//! nearer than a web.

use cad_geom::det::DetMath;
use solidcraft_math::SliceSort as _;
use std::collections::BTreeMap;
use std::f64::consts::{PI, TAU};

use cad_values::Loop2;
use cad_values::Vec2;
use solidcraft_math::prelude::*;

use super::exact;
use super::free::{self, Cell as FreeCell, intersections};
use super::lattice::Lattice;
use super::region::{Bounds, Convex, Loop, Prim, Region, clip_halfplane, keepout_loops, poly_area, poly_centroid};
use super::region::{ring_next, ring_prev};
use super::{CellGridError, CellGridPlan, CellGridSpec, CellKind, Clip, lattice_loops, points_to_prims, push};

/// Rings of lattice neighbours a cell is cut against: enough at irregularity 1, the largest (see
/// the module docs).
pub(crate) const RINGS: i64 = 3;
/// The starting square of a cell reaches this many pitches from its site, beyond every cut.
const START_REACH: f64 = 4.0;
/// Smallest area (mm²) of an opening kept.
const MIN_AREA: f64 = 1e-9;
/// A corner radius is at most this fraction of the distance from a cell's centroid to its nearest
/// side, so the cell keeps a core to round about.
const ROUND_MOST: f64 = 0.9;
/// Sides of a rounded cell's core shorter than this (mm), and corners turning less than this
/// (radians), are left out: their arcs and lines would be too short to build.
const ROUND_TOL: f64 = 1e-6;
/// Two lines of an outline that turn away from the field by less than this (radians) are
/// lengthened until they meet when the outline is moved in; a sharper corner gets an arc.
const MITER_MOST: f64 = 0.05;
/// A trimmed cell may come this much (mm) nearer the outline as drawn than one web.
const RIM_TOL: f64 = 1e-6;
/// The mantissa bits of an `f64`: a hash's top 53 bits as a fraction in `[0, 1)`.
const MANTISSA_BITS: u32 = 53;

#[cfg(test)]
thread_local! {
    /// Calls of [`loops_cross`] on this thread, to count the work in tests.
    static LOOPS_CROSS_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
#[path = "voronoi_tests.rs"]
mod tests;

/// The splitmix64 finaliser: every bit of the input moves about half the bits of the output.
fn mix(mut x: u64) -> u64 {
    x ^= x >> 30;
    x = x.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

/// A hash's top bits as a fraction in `[0, 1)`.
fn unit(h: u64) -> f64 {
    (h >> (u64::BITS - MANTISSA_BITS)) as f64 / (1u64 << MANTISSA_BITS) as f64
}

/// Site `(i, j)` in the lattice frame.
fn site(lat: &Lattice, spec: &CellGridSpec, i: i64, j: i64) -> Vec2 {
    let c = lat.center(i, j);
    if spec.irregularity <= 0.0 {
        return c;
    }
    // The indices' bits as they are: a negative index hashes to its own pattern.
    let h = mix(mix(mix(u64::from(spec.seed)) ^ i as u64) ^ j as u64);
    let angle = TAU * unit(h);
    // The square root spreads the sites evenly over the disc they may move in.
    let reach = unit(mix(h)).sqrt() * spec.irregularity * lat.p / 2.0;
    c + Vec2::new(angle.det_cos(), angle.det_sin()) * reach
}

/// Cell `(i, j)` in the lattice frame, counter-clockwise, with its site; `None` when the web
/// leaves nothing of it.
pub(crate) fn cell_polygon(lat: &Lattice, spec: &CellGridSpec, i: i64, j: i64) -> Option<(Vec2, Vec<Vec2>)> {
    cell_polygon_within(lat, spec, i, j, RINGS)
}

/// [`cell_polygon`] cut against the sites of the first `rings` rings of neighbours.
pub(crate) fn cell_polygon_within(lat: &Lattice, spec: &CellGridSpec, i: i64, j: i64, rings: i64) -> Option<(Vec2, Vec<Vec2>)> {
    let s = site(lat, spec, i, j);
    let reach = START_REACH * lat.p;
    let mut poly = vec![s + Vec2::new(-reach, -reach), s + Vec2::new(reach, -reach), s + Vec2::new(reach, reach), s + Vec2::new(-reach, reach)];
    for di in -rings..=rings {
        for dj in -rings..=rings {
            // The hexagonal distance of the neighbour: its ring.
            let ring = di.abs().max(dj.abs()).max((di + dj).abs());
            if ring == 0 || ring > rings {
                continue;
            }
            let t = site(lat, spec, i.checked_add(di)?, j.checked_add(dj)?);
            let Some(n) = (s - t).normalized() else {
                continue;
            };
            // Keep the side of the bisector towards `s`, half a web in from it.
            poly = clip_halfplane(&poly, n, n.dot((s + t) / 2.0) + lat.w / 2.0);
            if poly.len() < 3 {
                return None;
            }
        }
    }
    Some((s, poly))
}

/// The distance from the convex polygon's centroid to its nearest side.
fn centroid_clearance(poly: &[Vec2]) -> f64 {
    let n = poly.len();
    let c = poly_centroid(poly);
    (0..n)
        .filter_map(|k| {
            let (a, b) = (*poly.get(k)?, *poly.get(ring_next(k, n))?);
            let d = (b - a).normalized()?;
            Some(d.cross(c - a))
        })
        .fold(f64::INFINITY, f64::min)
}

/// The polygon without the corners that end a side shorter than [`ROUND_TOL`] or turn less than
/// [`ROUND_TOL`].
fn without_slivers(poly: &[Vec2]) -> Vec<Vec2> {
    let mut pts: Vec<Vec2> = Vec::new();
    for &p in poly {
        if pts.last().is_none_or(|q| q.distance(p) > ROUND_TOL) {
            pts.push(p);
        }
    }
    while pts.len() > 1 && matches!((pts.first(), pts.last()), (Some(a), Some(b)) if a.distance(*b) <= ROUND_TOL) {
        pts.pop();
    }
    let n = pts.len();
    (0..n)
        .filter_map(|k| {
            let (prev, at, next) = (*pts.get(ring_prev(k, n))?, *pts.get(k)?, *pts.get(ring_next(k, n))?);
            let (u, v) = ((at - prev).normalized()?, (next - at).normalized()?);
            (u.cross(v).det_atan2(u.dot(v)).abs() > ROUND_TOL).then_some(at)
        })
        .collect()
}

/// A convex polygon with its corners rounded: its core (the polygon moved in by `r` on every
/// side, so a side too short for the radius goes), the radius, the outline as lines and arcs (the
/// points within `r` of the core), and the area. The radius is at most [`ROUND_MOST`] of the
/// centroid's clearance. `None` when no core is left.
fn rounded(poly: &[Vec2], r: f64) -> Option<(Convex, f64, Vec<Prim>, f64)> {
    let r = r.min(centroid_clearance(poly) * ROUND_MOST);
    if !(r > ROUND_TOL) {
        return None;
    }
    let n = poly.len();
    let mut core = poly.to_vec();
    for k in 0..n {
        let (a, b) = (*poly.get(k)?, *poly.get(ring_next(k, n))?);
        let d = (b - a).normalized()?;
        let inward = Vec2::new(-d.y, d.x);
        core = clip_halfplane(&core, inward, inward.dot(a) + r);
    }
    let core = Convex::new(without_slivers(&core))?;
    let m = core.pts.len();
    let mut prims = Vec::new();
    let mut perimeter = 0.0;
    let outward = |k: usize| -> Option<Vec2> {
        let d = (*core.pts.get(ring_next(k, m))? - *core.pts.get(k)?).normalized()?;
        Some(Vec2::new(d.y, -d.x))
    };
    for k in 0..m {
        let (a, b) = (*core.pts.get(k)?, *core.pts.get(ring_next(k, m))?);
        let (n0, n1) = (outward(k)?, outward(ring_next(k, m))?);
        perimeter += a.distance(b);
        prims.push(Prim::line(a + n0 * r, b + n0 * r));
        // The corner at `b`, from this side's normal round to the next side's.
        let sweep = n0.cross(n1).det_atan2(n0.dot(n1));
        prims.push(Prim::arc(b, r, n0.y.det_atan2(n0.x), sweep));
    }
    let area = poly_area(&core.pts) + perimeter * r + PI * r * r;
    Some((core, r, prims, area))
}

/// The piece moved `w` to its left (`None` for an arc whose radius the move uses up).
fn moved_left(p: &Prim, w: f64) -> Option<Prim> {
    match *p {
        Prim::Line { a, b, .. } => {
            let d = (b - a).normalized()?;
            let n = Vec2::new(-d.y, d.x) * w;
            Some(Prim::line(a + n, b + n))
        }
        Prim::Arc { c, r, a0, sweep, .. } => {
            // A counter-clockwise arc has its centre on the left.
            let r = if sweep >= 0.0 { r - w } else { r + w };
            (r > ROUND_TOL).then(|| Prim::arc(c, r, a0, sweep))
        }
    }
}

/// The moved piece `p` between the points `from` and `to` on it; `None` when nothing of it is
/// left that runs the way it did.
fn between(p: &Prim, from: Vec2, to: Vec2) -> Option<Prim> {
    match *p {
        Prim::Line { a, b, .. } => {
            let d = (b - a).normalized()?;
            ((to - from).dot(d) > ROUND_TOL).then(|| Prim::line(from, to))
        }
        Prim::Arc { c, r, a0, sweep, .. } => {
            let turn = sweep.signum();
            // How far round the arc a point is, from just before its start to just past its end.
            let along = |x: Vec2| {
                let t = (((x.y - c.y).det_atan2(x.x - c.x) - a0) * turn).rem_euclid(TAU);
                if t > (sweep.abs() + TAU) / 2.0 { t - TAU } else { t }
            };
            // A whole circle starts and ends at one point.
            let (t0, t1) =
                if from.distance(to) <= ROUND_TOL && sweep.abs() >= TAU - ROUND_TOL { (0.0, sweep.abs()) } else { (along(from), along(to)) };
            ((t1 - t0) * r > ROUND_TOL).then(|| Prim::arc(c, r, a0 + t0 * turn, (t1 - t0) * turn).with_start(from))
        }
    }
}

/// The loop (the field on its left) moved in by `w`: see the module docs. `None` when a piece is
/// used up or two moved pieces that should cross do not.
fn inset_loop(lp: &Loop, w: f64) -> Option<Loop> {
    // A rounded corner of the field no wider than the move leaves a sharp corner: its
    // neighbours meet.
    let kept: Vec<&Prim> = lp.prims.iter().filter(|p| !matches!(**p, Prim::Arc { r, sweep, .. } if sweep > 0.0 && r <= w + ROUND_TOL)).collect();
    let n = kept.len();
    if n < 2 && n < lp.prims.len() {
        return None;
    }
    let moved: Vec<Prim> = kept.iter().map(|p| moved_left(p, w)).collect::<Option<_>>()?;
    // For the corner after each piece: where the piece now ends, a joining arc if there is one,
    // and where the next piece now starts.
    let mut joints: Vec<(Vec2, Option<Prim>, Vec2)> = Vec::new();
    for k in 0..n {
        let (p, q) = (*kept.get(k)?, *kept.get(ring_next(k, n))?);
        let (mp, mq) = (moved.get(k)?, moved.get(ring_next(k, n))?);
        let corner = p.end();
        let joined = corner.distance(q.start()) <= ROUND_TOL;
        let (u, v) = (p.direction_at(corner), q.direction_at(q.start()));
        let turn = u.cross(v).det_atan2(u.dot(v));
        let (e, s) = (mp.end(), mq.start());
        let lines = matches!((p, q), (Prim::Line { .. }, Prim::Line { .. }));
        let joint = if e.distance(s) <= ROUND_TOL {
            (e, None, e)
        } else if lines && joined && turn > -MITER_MOST {
            // Both lines moved by `w`: they meet on the corner's bisector.
            let (nu, nv) = (Vec2::new(-u.y, u.x), Vec2::new(-v.y, v.x));
            // A corner that turns back on itself has no meeting point.
            if 1.0 + nu.dot(nv) <= 1e-9 {
                return None;
            }
            let x = corner + (nu + nv) * (w / (1.0 + nu.dot(nv)));
            (x, None, x)
        } else if turn > 0.0 || !joined {
            let x = intersections(mp, mq).into_iter().min_by(|a, b| a.distance(corner).total_cmp(&b.distance(corner)))?;
            (x, None, x)
        } else {
            let from = e - corner;
            (e, Some(Prim::arc(corner, w, from.y.det_atan2(from.x), turn).with_start(e)), s)
        };
        joints.push(joint);
    }
    let mut prims = Vec::new();
    for k in 0..n {
        let (before, after) = (joints.get(ring_prev(k, n))?, joints.get(k)?);
        prims.push(between(moved.get(k)?, before.2, after.0)?);
        prims.extend(after.1);
    }
    Loop::new(prims, Some(lp.flattened))
}

/// The loops with the fields' outlines (`fields`) and the keep-outs' (`keepouts`) moved by `w`
/// into the field, each as asked; the others as they are. A keep-out that cannot be moved, or
/// whose moved loop would cross another or nest differently, is left as drawn and returned again
/// in the second list (see the module docs). `None` when an outline cannot be moved, or the loops
/// still cross with every keep-out left as drawn.
fn inset_loops(loops: &[Loop], (fields, keepouts): (bool, bool), w: f64) -> Option<(Vec<Loop>, Vec<Loop>)> {
    let roles = keepout_loops(loops);
    let mut moved: Vec<Option<Loop>> = Vec::new();
    for (lp, &keepout) in loops.iter().zip(&roles) {
        if !(if keepout { keepouts } else { fields }) {
            moved.push(None);
            continue;
        }
        // The field is on the left of a counter-clockwise outline and of a clockwise keep-out.
        let m = inset_loop(&lp.clone().oriented(!keepout), w)
            // An outline that turns inside out has no field left.
            .filter(|m| (m.signed_area() > 0.0) != keepout);
        match m {
            Some(m) => moved.push(Some(m)),
            None if keepout => moved.push(None),
            None => return None,
        }
    }
    // Keep-outs left as drawn although asked to move.
    let mut stuck: Vec<bool> = roles.iter().zip(&moved).map(|(&k, m)| k && keepouts && m.is_none()).collect();
    let mut now: Vec<Loop> = loops
        .iter()
        .zip(&moved)
        .zip(&stuck)
        .map(|((lp, m), &s)| match m {
            Some(m) if !s => m.clone(),
            _ => lp.clone(),
        })
        .collect();
    // Whether two loops cross depends on those two loops alone, and a loop only changes when it is
    // left as drawn: what was found for a pair stands until one of the two is blamed.
    let mut known: BTreeMap<(usize, usize), bool> = BTreeMap::new();
    loop {
        let role = |k: usize| roles.get(k).copied().unwrap_or(false);
        let is_moved = |k: usize| moved.get(k).is_some_and(Option::is_some) && !stuck.get(k).copied().unwrap_or(true);
        // A moved keep-out that crosses another loop, or nests differently, would turn a
        // keep-out into field: it is left as drawn.
        let mut blame: Vec<usize> = Vec::new();
        for (i, j) in bounds_overlapping(&now) {
            let (Some(a), Some(b)) = (now.get(i), now.get(j)) else { continue };
            let crossed = match known.get(&(i, j)) {
                Some(&c) => c,
                None => {
                    let c = loops_cross(a, b);
                    known.insert((i, j), c);
                    c
                }
            };
            if crossed {
                let mine = [i, j].into_iter().filter(|&k| role(k) && is_moved(k));
                let before = blame.len();
                blame.extend(mine);
                if blame.len() == before {
                    return None;
                }
            }
        }
        if blame.is_empty() {
            let nested = keepout_loops(&now);
            if nested == roles {
                let left = (0..loops.len()).filter(|&i| stuck.get(i).copied().unwrap_or(false)).filter_map(|i| loops.get(i).cloned()).collect();
                return Some((now, left));
            }
            let changed = |k: &usize| nested.get(*k) != roles.get(*k);
            blame = (0..loops.len()).filter(|&k| role(k) && is_moved(k)).collect();
            if blame.iter().any(changed) {
                blame.retain(changed);
            }
            if blame.is_empty() {
                return None;
            }
        }
        for k in blame {
            if let Some(s) = stuck.get_mut(k) {
                *s = true;
            }
            if let (Some(slot), Some(lp)) = (now.get_mut(k), loops.get(k)) {
                *slot = lp.clone();
            }
            known.retain(|&(i, j), _| i != k && j != k);
        }
    }
}

/// The pairs `(i, j)`, `i < j`, in that order, of loops whose bounds overlap: the only pairs
/// [`loops_cross`] can find crossing (it starts by the same test on the same bounds). A sweep along
/// x finds them; bounds that are not finite fall back to every pair.
fn bounds_overlapping(loops: &[Loop]) -> Vec<(usize, usize)> {
    let bounds: Vec<Bounds> = loops.iter().map(Loop::bounds).collect();
    let mut pairs = Vec::new();
    if !bounds.iter().all(|b| [b.x0, b.y0, b.x1, b.y1].iter().all(|v| v.is_finite())) {
        for i in 0..loops.len() {
            for j in i + 1..loops.len() {
                pairs.push((i, j));
            }
        }
        return pairs;
    }
    let mut order: Vec<usize> = (0..bounds.len()).collect();
    order.sort_by_erased(|&a, &b| match (bounds.get(a), bounds.get(b)) {
        (Some(p), Some(q)) => p.x0.total_cmp(&q.x0).then(a.cmp(&b)),
        _ => a.cmp(&b),
    });
    for (n, &i) in order.iter().enumerate() {
        let Some(bi) = bounds.get(i) else { continue };
        for &j in order.iter().skip(n + 1) {
            let Some(bj) = bounds.get(j) else { continue };
            if bj.x0 > bi.x1 {
                break;
            }
            if bi.overlaps(bj, 0.0) {
                pairs.push((i.min(j), i.max(j)));
            }
        }
    }
    pairs.sort_erased();
    pairs
}

/// Whether two loops cross or touch.
fn loops_cross(a: &Loop, b: &Loop) -> bool {
    #[cfg(test)]
    LOOPS_CROSS_CALLS.with(|c| c.set(c.get() + 1));
    a.bounds().overlaps(&b.bounds(), 0.0)
        && a.prims.iter().any(|p| b.prims.iter().any(|q| p.bounds().overlaps(&q.bounds(), 0.0) && !intersections(p, q).is_empty()))
}

/// The corners of an opening's loop (the opening on its left) that a bit of radius `r` cannot
/// cut: sharp ones, and rounds tighter than `r`. A corner or round at a point `drawn` accepts
/// follows an edge as it was drawn, and is not counted.
fn tight_corners(prims: &[Prim], r: f64, drawn: &dyn Fn(Vec2) -> bool) -> (usize, usize) {
    let n = prims.len();
    let sharp = (0..n)
        .filter(|&k| {
            let (Some(p), Some(q)) = (prims.get(k), prims.get(ring_next(k, n))) else { return false };
            let (u, v) = (p.direction_at(p.end()), q.direction_at(q.start()));
            u.cross(v).det_atan2(u.dot(v)) > MITER_MOST && !drawn(p.end())
        })
        .count();
    let small = prims
        .iter()
        .filter(|p| matches!(**p, Prim::Arc { r: at, sweep, .. } if sweep > MITER_MOST && at < r - ROUND_TOL))
        .filter(|p| !(drawn(p.start()) && drawn(p.end())))
        .count();
    (sharp, small)
}

/// A trimmed cell's piece as a convex polygon, when it is one of straight sides.
fn convex_piece(prims: &[Prim]) -> Option<Vec<Vec2>> {
    if !prims.iter().all(|p| matches!(p, Prim::Line { .. })) {
        return None;
    }
    let pts = without_slivers(&prims.iter().map(Prim::start).collect::<Vec<_>>());
    let n = pts.len();
    let convex = n >= 3
        && (0..n).all(|k| {
            matches!(
                (pts.get(ring_prev(k, n)), pts.get(k), pts.get(ring_next(k, n))),
                (Some(&a), Some(&b), Some(&c)) if (b - a).cross(c - b) > 0.0
            )
        });
    convex.then_some(pts)
}

/// The points of `p` among which lies its nearest point to `q` when the two do not cross: its
/// ends, and where it faces the centre of an arc `q` (the foot of the perpendicular on a segment;
/// the two points on an arc's line of centres that lie within its sweep).
fn facing_points(p: &Prim, q: &Prim) -> [Option<Vec2>; 4] {
    let facing = match (*p, *q) {
        (Prim::Line { a, b, .. }, Prim::Arc { c, .. }) => {
            let d = b - a;
            let l = d.dot(d);
            let t = (c - a).dot(d) / l;
            [(l > 0.0 && (0.0..=1.0).contains(&t)).then(|| a + d * t), None]
        }
        (Prim::Arc { c: pc, r, .. }, Prim::Arc { c, .. }) if pc.distance(c) > 0.0 => {
            let toward = (c.y - pc.y).det_atan2(c.x - pc.x);
            [toward, toward + PI].map(|ang| {
                let (s, co) = ang.det_sin_cos();
                p.contains_angle(ang, 0.0).then(|| pc + Vec2::new(co, s) * r)
            })
        }
        _ => [None, None],
    };
    let [f0, f1] = facing;
    [Some(p.start()), Some(p.end()), f0, f1]
}

/// The closest approach of two pieces that do not cross: two segments come closest at an end of
/// one, and a segment or an arc comes closest to an arc at an end or on the arc's line of centres
/// (`facing_points`).
fn closest_approach(p: &Prim, q: &Prim) -> f64 {
    let one_way = |p: &Prim, q: &Prim| facing_points(p, q).into_iter().flatten().map(|x| q.distance(x)).fold(f64::INFINITY, f64::min);
    one_way(p, q).min(one_way(q, p))
}

/// Whether every piece keeps `w` clear of the outline as drawn (by the closest approach of each
/// of its pieces to each outline piece, and never crossing it), for the fields' outlines
/// (`fields`) and the keep-outs' (`keepouts`) as asked.
pub(crate) fn keeps_rim(outline: &Region, (fields, keepouts): (bool, bool), pieces: &[(Vec<Prim>, f64)], w: f64) -> bool {
    pieces.iter().flat_map(|p| p.0.iter()).all(|p| {
        let near = outline.near(&p.bounds().grown(w));
        near.iter()
            .filter(|&&i| match outline.keepout.get(i) {
                Some(true) => keepouts,
                _ => fields,
            })
            .filter_map(|&i| outline.prims.get(i))
            .all(|o| intersections(p, o).is_empty() && closest_approach(p, o) >= w - RIM_TOL)
    })
}

/// The cells of a voronoi grid over a field given as closed loops (see the module docs).
pub(crate) fn plan(field: &[Loop2], spec: &CellGridSpec) -> Result<CellGridPlan, CellGridError> {
    let lat = spec.lattice()?;
    // A voronoi grid has no lattice lines for a field edge to move in along: its snapped rim is
    // one web wide.
    if spec.snap_inset > 0 {
        return Err(CellGridError::Parameter(
            "a snap inset is not for voronoi cells: they have no lattice lines to move the \
             field's edges in along"
                .into(),
        ));
    }
    let mut warnings = Vec::new();
    let (loops, edges, flattened) = lattice_loops(field, spec, &mut warnings)?;
    let mut field_clip = spec.clip;
    let mut keepout_clip = spec.keepout_clip.unwrap_or(spec.clip);
    // `Snap` fills the field up to a rim of one web: the cells are trimmed to the outline moved
    // in by the web (see the module docs).
    let fills = (field_clip == Clip::Snap, keepout_clip == Clip::Snap);
    let mut rim = None;
    // The keep-outs left as drawn: no cell comes within a web of them.
    let mut stuck = None;
    let mut loops = loops;
    // Whether each loop is a keep-out, when the field's curves stay as drawn while the keep-outs
    // move.
    let mut drawn = None;
    if (fills.0 || fills.1) && lat.w > 0.0 {
        if let Some((moved, left)) = inset_loops(&loops, fills, lat.w) {
            if !fills.0 && flattened {
                drawn = Some(keepout_loops(&loops));
            }
            rim = Some(Region::from_loops(loops, lat.p));
            loops = moved;
            if !left.is_empty() {
                warnings.push(
                    "a keep-out could not be moved out by the web, so the cells near it were \
                     left solid"
                        .into(),
                );
                stuck = Some(Region::from_loops(left, lat.p));
            }
            if spec.margin > 0.0 {
                warnings.push("the margin is not used where the field is filled up to a rim of one web".into());
            }
        } else {
            warnings.push(
                "the field's outline could not be moved in by the web, so only whole cells were \
                 kept"
                    .into(),
            );
            let whole = |c: Clip| if c == Clip::Snap { Clip::Whole } else { c };
            (field_clip, keepout_clip) = (whole(field_clip), whole(keepout_clip));
        }
    }
    let region = Region::from_loops(loops, lat.p);
    // Curves other than lines and arcs and a margin are decided on the exact edges. A filled
    // field is decided on its moved outline, which has no exact edges; when only the keep-outs
    // moved, the field's own curves are still decided on their exact edges (no margin).
    let field_only = drawn.is_some();
    let exact = match drawn {
        Some(roles) => {
            // `lattice_loops` gives one edge per segment, loop by loop.
            let mut on_field = field.iter().zip(&roles).flat_map(|(lp, &k)| std::iter::repeat_n(!k, lp.segs.len()));
            let mut edges = edges;
            edges.retain(|_| on_field.next().unwrap_or(false));
            Some((exact::ExactField::new(edges, lat.p), 0.0))
        }
        None => ((flattened || spec.margin > 0.0) && rim.is_none()).then(|| (exact::ExactField::new(edges, lat.p), spec.margin)),
    };
    let mut out = CellGridPlan { warnings, ..CellGridPlan::default() };
    let Some(bounds) = region.bounds() else {
        return Ok(out);
    };
    let (mut sharp, mut small) = (0, 0);
    // Whether `x` lies on an edge that is trimmed freely, as it was drawn.
    let drawn = |x: Vec2| {
        region.prims.iter().zip(&region.keepout).any(|(p, &k)| (if k { keepout_clip } else { field_clip }) == Clip::Free && p.distance(x) <= RIM_TOL)
    };
    let mut count = |pieces: &[(Vec<Prim>, f64)]| {
        for (prims, _) in pieces {
            let (a, b) = tight_corners(prims, spec.corner_radius, &drawn);
            (sharp, small) = (sharp + a, small + b);
        }
    };
    // A cell reaches up to a pitch past its lattice cell.
    for (i, j) in lat.cells_in(&bounds.grown(lat.p))? {
        let Some((c, poly)) = cell_polygon(&lat, spec, i, j) else {
            continue;
        };
        let Some(convex) = Convex::new(poly) else {
            continue;
        };
        let round = if spec.corner_radius > 0.0 { rounded(&convex.pts, spec.corner_radius) } else { None };
        // The straight polygon holds the rounded one: what misses it misses the rounded cell.
        let mut hits = region.hits(&convex);
        if let Some((exact, margin)) = &exact {
            // The hits the exact edges decide: all of them, or the field's when they hold only
            // the field's edges (a moved keep-out's hits stand).
            let decided = |h: &usize| !field_only || !region.keepout.get(*h).copied().unwrap_or(false);
            if !exact.meets(&exact::CellOutline::Polygon(&convex), *margin) {
                hits.retain(|h| !decided(h));
            } else if !hits.iter().any(decided) {
                hits.push(usize::MAX);
            }
        }
        // The straight polygon reaches past its rounded corners: when the outline meets only
        // those, the rounded cell is still whole (trimmed, it comes back as one loop of its own
        // area).
        if let (Some((core, r, prims, area)), None) = (&round, &exact)
            && !hits.is_empty()
        {
            let cell = FreeCell::Rounded { core, r: *r, prims: prims.clone() };
            let fits = free::clip_cell(&region, &cell).is_some_and(|p| matches!(p.as_slice(), [(_, a)] if (a - area).abs() <= 1e-9 * area.max(1.0)));
            if fits {
                hits.clear();
            }
        }
        let whole = || match &round {
            Some((_, _, prims, area)) => (vec![prims.clone()], *area),
            None => (vec![points_to_prims(&convex.pts)], poly_area(&convex.pts)),
        };
        // Keeps a web clear of every keep-out left as drawn, or is dropped.
        let clear = |pieces: &[(Vec<Prim>, f64)]| stuck.as_ref().is_none_or(|s| keeps_rim(s, (true, true), pieces, lat.w));
        if hits.is_empty() {
            if region.contains(poly_centroid(&convex.pts)) {
                let (loops, area) = whole();
                let pieces: Vec<(Vec<Prim>, f64)> = loops.iter().map(|l| (l.clone(), 0.0)).collect();
                if !clear(&pieces) {
                    continue;
                }
                // Inside the moved outline is a web clear of the outline as drawn only where the
                // moved outline does not cross itself (a field narrower than two webs).
                if rim.as_ref().is_some_and(|o| !keeps_rim(o, fills, &pieces, lat.w)) {
                    out.warnings.push(format!("cell ({i}, {j}) would leave a rim thinner than the web and was left solid"));
                    continue;
                }
                if spec.corner_radius > 0.0 {
                    count(&pieces);
                }
                push(&mut out, spec, (i, j, c), CellKind::Whole, loops, area);
            }
            continue;
        }
        // A cell is clipped by the mode of the loops it meets; one that meets both kinds gets
        // the stricter.
        let on_keepout = |h: &usize| region.keepout.get(*h).copied().unwrap_or(false);
        let clip = match (hits.iter().any(|h| !on_keepout(h)), hits.iter().any(on_keepout)) {
            (false, true) => keepout_clip,
            (_, false) => field_clip,
            (true, true) if field_clip != Clip::Whole && keepout_clip != Clip::Whole => {
                // Trimmed by both; the rim is checked when either has one.
                if field_clip == Clip::Snap { field_clip } else { keepout_clip }
            }
            (true, true) => Clip::Whole,
        };
        if clip == Clip::Whole {
            continue;
        }
        let cell = match &round {
            Some((core, r, prims, _)) => FreeCell::Rounded { core, r: *r, prims: prims.clone() },
            None => FreeCell::Polygon(&convex),
        };
        let mut pieces = free::clip_cell(&region, &cell);
        if pieces.as_ref().is_some_and(|p| !clear(p)) {
            continue;
        }
        if let (Clip::Snap, Some(outline)) = (clip, &rim) {
            // A corner the rim cut is rounded like the others when the piece allows it.
            if round.is_some() {
                let straight = free::clip_cell(&region, &FreeCell::Polygon(&convex));
                if let Some([(prims, _)]) = straight.as_deref()
                    && let Some((_, _, prims, area)) = convex_piece(prims).and_then(|pts| rounded(&pts, spec.corner_radius))
                {
                    pieces = Some(vec![(prims, area)]);
                }
            }
            if pieces.as_ref().is_some_and(|p| !clear(p)) {
                continue;
            }
            if pieces.as_ref().is_some_and(|p| !keeps_rim(outline, fills, p, lat.w)) {
                out.warnings.push(format!("cell ({i}, {j}) would leave a rim thinner than the web and was left solid"));
                continue;
            }
        }
        match pieces {
            Some(pieces) => {
                let area: f64 = pieces.iter().map(|p| p.1).sum();
                if area > MIN_AREA {
                    if spec.corner_radius > 0.0 {
                        count(&pieces);
                    }
                    push(&mut out, spec, (i, j, c), CellKind::Free, pieces.into_iter().map(|p| p.0).collect(), area);
                }
            }
            None => out.warnings.push(format!("cell ({i}, {j}) could not be trimmed to the field and was left solid")),
        }
    }
    if sharp + small > 0 {
        out.warnings.push(format!(
            "{sharp} corners are sharp and {small} are rounded under the corner radius of {} mm: a bit of that radius cannot cut them (clip `whole` leaves out the cells at the edge)",
            spec.corner_radius
        ));
    }
    Ok(out)
}
