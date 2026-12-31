//! Comparing two closed triangle meshes without a boolean of the two: how far each surface strays
//! from the other, and the places where only one of them has material.
//!
//! Each surface is sampled: the corners of its triangles, and inside the larger ones the corners
//! and centres of pieces at most `spacing` across. Every sample measures its distance to the other
//! surface (a [`TriangleTree`] over the other's triangles). Samples further away than the
//! tolerance are the deviating surface. One that lies outside the other mesh bounds material
//! only its own mesh has; one inside it bounds material only the other mesh has. The deviating
//! samples are clustered by distance into regions, and each region's volume is integrated along
//! a grid of parallel lines through its box: on each line, the stretches inside one mesh and
//! outside the other, found from where the line crosses the two surfaces. Nothing here
//! intersects the two surfaces, so bodies that share almost every face (two versions of one
//! part) compare as well as any others.
//!
//! Two B-reps are compared the same way from points of their exact faces ([`compare_samples`]):
//! the caller samples the faces, measures each point's distance to the other body and tells which
//! deviating points lie in it, all on the exact geometry, and measures the regions' volumes
//! itself, from cuts or along lines whose crossings it gives ([`line_volume`]). It hands the
//! points over in parts ([`Taken`]), of which only the deviating ones are kept.

use crate::prelude::*;
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use crate::{Aabb3, Mesh};
use cad_geom::simplify::closest_on_triangle;
use cad_values::Vec3;

/// Runs a job for every index below `n`: the jobs are independent, so any order and any number
/// of threads will do. [`serial`] runs them one after another; a caller with threads passes one
/// that spreads them. A job that did not run (it panicked on another thread) runs again on the
/// calling thread.
pub type Each<'a> = &'a (dyn Fn(usize, &(dyn Fn(usize) + Sync)) + Sync);

/// Poll checked periodically during [`compare_until`] to cancel long work.
pub type Stop<'a> = &'a (dyn Fn() -> bool + Sync);

fn stopped(stop: Option<Stop>) -> bool {
    stop.is_some_and(|s| s())
}

/// [`Each`] on the calling thread.
pub fn serial(n: usize, job: &(dyn Fn(usize) + Sync)) {
    (0..n).for_each(job);
}

/// How [`compare`] samples and measures.
#[derive(Clone, Copy, Debug)]
pub struct CompareOptions {
    /// Distances up to this are agreement (mm).
    pub tolerance: f64,
    /// The largest size of the pieces a triangle is sampled in (mm); raised when a mesh would
    /// need more than `max_points` samples.
    pub spacing: f64,
    /// Sample points per mesh, about (a mesh of more triangles than two thirds of this is
    /// sampled once per triangle, at its centre and corners, anyway).
    pub max_points: usize,
    /// Lines through a region for its volume, at most.
    pub max_lines: usize,
    /// Regions measured and listed, largest first; the rest are counted in
    /// [`Comparison::unlisted`].
    pub max_regions: usize,
}

impl Default for CompareOptions {
    fn default() -> Self {
        CompareOptions { tolerance: 0.01, spacing: 0.5, max_points: 8_000_000, max_lines: 40_000, max_regions: 50 }
    }
}

/// Which mesh has the material of a region.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// Material of `a` where `b` has none.
    OnlyInA,
    /// Material of `b` where `a` has none.
    OnlyInB,
}

/// How far one mesh's surface lies from the other's, over its samples.
#[derive(Clone, Copy, Debug, Default)]
pub struct Deviation {
    /// The largest distance (mm) and the sample where it was found.
    pub max: f64,
    pub at: Vec3,
    /// The mean distance, weighted by the surface each sample stands for (mm).
    pub mean: f64,
    /// The surface further than the tolerance from the other mesh, and all of it (mm²).
    pub beyond_area: f64,
    pub area: f64,
    /// Sample points measured.
    pub points: usize,
}

/// The lines a region's volume was integrated along.
#[derive(Clone, Copy, Debug, Default)]
pub struct Lines {
    /// The lines run along this axis (0 = X, 1 = Y, 2 = Z): the region box's shortest.
    pub axis: usize,
    /// Distance between neighbouring lines across the axis, along the next two axes in turn
    /// (for Z: X, then Y) (mm).
    pub spacing: [f64; 2],
    pub count: usize,
    /// Lines left out because they crossed a surface more or less often than they left it (a gap
    /// in it), or because the caller could not follow them ([`line_volume`]).
    pub skipped: usize,
}

/// A place where only one mesh has material.
#[derive(Clone, Debug)]
pub struct Region {
    pub side: Side,
    /// The volume of the material only one mesh has here, integrated along [`Region::lines`]
    /// (mm³; NaN when it would take too long to measure).
    pub volume: f64,
    /// That volume's centre and box; the deviating surface's when the lines found none.
    pub center: Vec3,
    pub bbox: Aabb3,
    /// The deviating surface of each mesh here (mm²).
    pub area_a: f64,
    pub area_b: f64,
    /// The largest distance between the surfaces here (mm), and where.
    pub max_deviation: f64,
    pub at: Vec3,
    /// The faces (the meshes' `tri_face` ids) the deviating surface lies on, each with its
    /// deviating area here (mm²); [`Comparison::face_area`] has each face's whole area.
    pub faces_a: Vec<(u32, f64)>,
    pub faces_b: Vec<(u32, f64)>,
    pub lines: Lines,
}

/// What [`compare`] found.
#[derive(Clone, Debug, Default)]
pub struct Comparison {
    pub a_to_b: Deviation,
    pub b_to_a: Deviation,
    /// Largest volume first.
    pub regions: Vec<Region>,
    /// Regions found beyond [`CompareOptions::max_regions`] (not measured).
    pub unlisted: usize,
    /// Samples further than the tolerance from the other surface that are in no region, because
    /// which body has the material there could not be told ([`Inside`]'s `None`); always 0 for
    /// two meshes.
    pub unplaced: usize,
    /// The sample spacing used (mm).
    pub spacing: f64,
    /// The sampled area of each face of `a` and of `b`, by `tri_face` id (mm²).
    pub face_area: [HashMap<u32, f64>; 2],
}

fn comp(v: Vec3, k: usize) -> f64 {
    match k {
        0 => v.x,
        1 => v.y,
        _ => v.z,
    }
}

/// The point with coordinate `ck` on axis `k`, and `cu`, `cv` on the next two axes in turn.
fn from_axes(k: usize, cu: f64, cv: f64, ck: f64) -> Vec3 {
    match k {
        0 => Vec3::new(ck, cu, cv),
        1 => Vec3::new(cv, ck, cu),
        _ => Vec3::new(cu, cv, ck),
    }
}

fn box_of(t: &[Vec3; 3]) -> Aabb3 {
    let mut b = Aabb3::EMPTY;
    t.iter().for_each(|p| b.add(*p));
    b
}

/// Squared distance from `p` to the box (0 inside it).
fn box_dist2(b: &Aabb3, p: Vec3) -> f64 {
    (b.min - p).max(p - b.max).max(Vec3::ZERO).len2()
}

/// Do the boxes overlap on every axis but `skip` (none when `skip > 2`)?
fn boxes_meet(a: &Aabb3, b: &Aabb3, skip: usize) -> bool {
    (0..3).filter(|&k| k != skip).all(|k| comp(a.min, k) <= comp(b.max, k) && comp(b.min, k) <= comp(a.max, k))
}

/// Triangles in a leaf of [`TriangleTree`], at most (unless they all share a centre).
const LEAF: usize = 4;

/// A bounding-volume hierarchy over a mesh's triangles: the nearest point of the surface, and
/// the triangles a line can cross.
pub struct TriangleTree {
    /// The mesh's triangles with finite corners, in tree order.
    tris: Vec<[Vec3; 3]>,
    /// Each one's index in the mesh.
    ids: Vec<u32>,
    nodes: Vec<Node>,
}

#[derive(Clone, Copy)]
struct Node {
    bbox: Aabb3,
    /// A leaf holds `tris[a..b]`; an inner node has the children `a` and `b`.
    a: u32,
    b: u32,
    leaf: bool,
}

impl TriangleTree {
    pub fn new(mesh: &Mesh) -> TriangleTree {
        let mut tris = Vec::with_capacity(mesh.triangles.len());
        let mut ids = Vec::with_capacity(mesh.triangles.len());
        for (i, t) in mesh.triangles.iter().enumerate() {
            if let (Some(tri), Ok(i)) = (mesh.tri(t), u32::try_from(i))
                && tri.iter().all(|p| p.is_finite())
            {
                tris.push(tri);
                ids.push(i);
            }
        }
        let centres: Vec<Vec3> = tris.iter().map(|t| (t[0] + t[1] + t[2]) / 3.0).collect();
        let mut order: Vec<u32> = (0..u32::try_from(tris.len()).unwrap_or(u32::MAX)).collect();
        let n = order.len();
        let empty = Node { bbox: Aabb3::EMPTY, a: 0, b: 0, leaf: true };
        let mut nodes = vec![empty];
        let mut work = vec![(0usize, 0usize, n)];
        while let Some((ni, lo, hi)) = work.pop() {
            let Some(range) = order.get_mut(lo..hi) else { continue };
            let (mut bbox, mut cb) = (Aabb3::EMPTY, Aabb3::EMPTY);
            for &i in range.iter() {
                if let (Some(t), Some(c)) = (tris.get(i as usize), centres.get(i as usize)) {
                    bbox = bbox.union(&box_of(t));
                    cb.add(*c);
                }
            }
            let size = cb.size();
            let axis = if size.x >= size.y && size.x >= size.z {
                0
            } else if size.y >= size.z {
                1
            } else {
                2
            };
            let node = if hi - lo <= LEAF || comp(size, axis) <= 0.0 {
                Node { bbox, a: lo as u32, b: hi as u32, leaf: true }
            } else {
                let mid = (hi - lo) / 2;
                range.select_nth_unstable_by(mid, |x, y| {
                    let c = |i: &u32| centres.get(*i as usize).map_or(0.0, |c| comp(*c, axis));
                    c(x).total_cmp(&c(y))
                });
                let (left, right) = (nodes.len(), nodes.len() + 1);
                nodes.push(empty);
                nodes.push(empty);
                work.push((left, lo, lo + mid));
                work.push((right, lo + mid, hi));
                Node { bbox, a: left as u32, b: right as u32, leaf: false }
            };
            if let Some(slot) = nodes.get_mut(ni) {
                *slot = node;
            }
        }
        let tris_in_order = order.iter().filter_map(|&i| tris.get(i as usize).copied()).collect();
        let ids_in_order = order.iter().filter_map(|&i| ids.get(i as usize).copied()).collect();
        TriangleTree { tris: tris_in_order, ids: ids_in_order, nodes }
    }

    pub fn len(&self) -> usize {
        self.tris.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tris.is_empty()
    }

    /// The distance from `p` to the nearest point of the surface, and the index in the mesh of
    /// the triangle it lies on (`None` for an empty mesh or a point that isn't finite).
    pub fn nearest(&self, p: Vec3) -> Option<(f64, u32)> {
        if !p.is_finite() || self.tris.is_empty() {
            return None;
        }
        let (mut best2, mut hit) = (f64::INFINITY, None);
        let mut stack: Vec<u32> = Vec::with_capacity(64);
        stack.push(0);
        while let Some(ni) = stack.pop() {
            let Some(node) = self.nodes.get(ni as usize) else { continue };
            if box_dist2(&node.bbox, p) >= best2 {
                continue;
            }
            if node.leaf {
                for k in node.a..node.b {
                    let Some([a, b, c]) = self.tris.get(k as usize).copied() else { continue };
                    let d2 = (closest_on_triangle(p, a, b, c) - p).len2();
                    if d2 < best2 {
                        best2 = d2;
                        hit = self.ids.get(k as usize).copied();
                    }
                }
                continue;
            }
            let d = |i: u32| self.nodes.get(i as usize).map_or(f64::INFINITY, |n| box_dist2(&n.bbox, p));
            let (da, db) = (d(node.a), d(node.b));
            // The nearer child is searched first (pushed last).
            let (near, far, dn, df) = if da <= db { (node.a, node.b, da, db) } else { (node.b, node.a, db, da) };
            if df < best2 {
                stack.push(far);
            }
            if dn < best2 {
                stack.push(near);
            }
        }
        hit.map(|i| (best2.sqrt(), i))
    }

    /// Every triangle (by its place in the tree) whose box overlaps `bx` on the two axes other
    /// than `axis`: the triangles a line along `axis` through `bx` can cross.
    fn column(&self, bx: &Aabb3, axis: usize) -> Vec<usize> {
        let mut out = Vec::new();
        let mut stack: Vec<u32> = if self.tris.is_empty() { Vec::new() } else { vec![0] };
        while let Some(ni) = stack.pop() {
            let Some(node) = self.nodes.get(ni as usize) else { continue };
            if !boxes_meet(&node.bbox, bx, axis) {
                continue;
            }
            if node.leaf {
                out.extend((node.a..node.b).map(|k| k as usize).filter(|&k| self.tris.get(k).is_some_and(|t| boxes_meet(&box_of(t), bx, axis))));
            } else {
                stack.push(node.a);
                stack.push(node.b);
            }
        }
        out
    }

    /// Where the line through `at` along `axis` (0 = X, 1 = Y, 2 = Z) crosses the mesh, for
    /// [`line_volume`]: (coordinate along the axis, +1 in / -1 out) for each triangle it crosses,
    /// by the test the volumes of two meshes' regions take.
    pub fn crossings(&self, at: Vec3, axis: usize) -> Vec<(f64, i8)> {
        let point = Aabb3 { min: at, max: at };
        let across = (comp(at, (axis + 1) % 3), comp(at, (axis + 2) % 3));
        let tris = self.column(&point, axis).into_iter().filter_map(|i| self.tris.get(i));
        tris.filter_map(|t| Some((line_meets(t, axis, across)?, entering(t, axis)?))).collect()
    }
}

/// Whether a line towards +`k` enters (+1) or leaves (-1) the mesh through triangle `t`: it enters
/// where the outward normal points against it. `None` for a triangle along the line.
fn entering(t: &[Vec3; 3], k: usize) -> Option<i8> {
    let nk = comp((t[1] - t[0]).cross(t[2] - t[0]), k);
    (nk != 0.0 && nk.is_finite()).then_some(if nk < 0.0 { 1 } else { -1 })
}

/// Where the line along axis `k` at (`pu`, `pv`) across it (the next two axes in turn) crosses
/// triangle `t`: the coordinate along the axis. Watertight edge tests (Woop, Benthin & Wald, JCGT
/// 2013) in the plane across the axis: two triangles get exactly opposite values on the edge they
/// share.
fn line_meets(t: &[Vec3; 3], k: usize, (pu, pv): (f64, f64)) -> Option<f64> {
    let (ku, kv) = ((k + 1) % 3, (k + 2) % 3);
    let at = |p: Vec3| (comp(p, ku) - pu, comp(p, kv) - pv);
    let ((ax, ay), (bx2, by), (cx, cy)) = (at(t[0]), at(t[1]), at(t[2]));
    let u = cx * by - cy * bx2;
    let v = ax * cy - ay * cx;
    let w = bx2 * ay - by * ax;
    if (u < 0.0 || v < 0.0 || w < 0.0) && (u > 0.0 || v > 0.0 || w > 0.0) {
        return None;
    }
    let det = u + v + w;
    if det == 0.0 {
        return None;
    }
    let along = (u * comp(t[0], k) + v * comp(t[1], k) + w * comp(t[2], k)) / det;
    along.is_finite().then_some(along)
}

fn longest_edge(t: &[Vec3; 3]) -> f64 {
    t[0].dist(t[1]).max(t[1].dist(t[2])).max(t[2].dist(t[0]))
}

/// Pieces one triangle is sampled in, at most.
const MAX_PIECES: usize = 1 << 22;

/// About how many pieces [`for_each_sample`] cuts the triangle into.
fn pieces_estimate(t: &[Vec3; 3], h: f64) -> f64 {
    let l = longest_edge(t);
    if !(l > h) {
        return 1.0;
    }
    let area = (t[1] - t[0]).cross(t[2] - t[0]).len() * 0.5;
    (4.0 * area / (h * h)).max(2.0 * l / h).clamp(1.0, MAX_PIECES as f64)
}

/// Calls `f` with every sample point of the triangle and the area it stands for. The triangle is
/// halved across its longest side until every piece's sides are at most `h` long; the centre of
/// each piece stands for the piece, its corners (which find what lies along the edges) for none.
fn for_each_sample(t: &[Vec3; 3], h: f64, stack: &mut Vec<[Vec3; 3]>, mut f: impl FnMut(Vec3, f64)) {
    stack.clear();
    stack.push(*t);
    let mut pieces = 0usize;
    while let Some([a, b, c]) = stack.pop() {
        let (lab, lbc, lca) = (a.dist(b), b.dist(c), c.dist(a));
        let l = lab.max(lbc).max(lca);
        pieces += 1;
        if !(l > h) || pieces + stack.len() >= MAX_PIECES {
            for p in [a, b, c] {
                f(p, 0.0);
            }
            f((a + b + c) / 3.0, (b - a).cross(c - a).len() * 0.5);
            continue;
        }
        // Midpoints are computed from the same two corners on both sides of an inner edge, so
        // the pieces either side share them exactly.
        if lab >= lbc && lab >= lca {
            let m = (a + b) * 0.5;
            stack.push([a, m, c]);
            stack.push([m, b, c]);
        } else if lbc >= lca {
            let m = (b + c) * 0.5;
            stack.push([a, b, m]);
            stack.push([a, m, c]);
        } else {
            let m = (c + a) * 0.5;
            stack.push([a, b, m]);
            stack.push([m, b, c]);
        }
    }
}

/// The spacing at which `mesh` needs about `max` sample points (at least `want`; a mesh whose
/// triangles alone need more gets one piece per triangle).
fn spacing_for(mesh: &Mesh, want: f64, max: usize, stop: Option<Stop>) -> Option<f64> {
    if stopped(stop) {
        return None;
    }
    let tris: Vec<[Vec3; 3]> = mesh.triangles.iter().filter_map(|t| mesh.tri(t)).filter(|t| t.iter().all(|p| p.is_finite())).collect();
    // Every piece is sampled at its centre and its corners, each corner once: a triangulated
    // surface has about half as many corners as triangles, so 1.5 samples a piece.
    let fewest = 1.5 * tris.len() as f64;
    let max = max.max(1) as f64;
    let coarser = |h: f64, total: f64| h * (total / max).sqrt() * 1.02;
    let mut h = if want.is_finite() && want > 0.0 { want } else { 1.0 };
    // A spacing known to need too many, to close in on from above.
    let mut over = None;
    // First from the estimate, cheaply; then from the exact count, which the estimate can be
    // a few times under (long thin triangles, the halving's steps).
    for _ in 0..40 {
        if stopped(stop) {
            return None;
        }
        let total = tris.iter().map(|t| 1.5 * pieces_estimate(t, h)).sum::<f64>();
        if total <= max || total <= fewest * 1.001 {
            break;
        }
        over = Some(h);
        h = coarser(h, total);
    }
    let mut stack = Vec::new();
    let mut count = |h: f64| -> Option<f64> {
        let mut pieces = 0usize;
        for (i, t) in tris.iter().enumerate() {
            if i & 1023 == 0 && stopped(stop) {
                return None;
            }
            for_each_sample(t, h, &mut stack, |_, w| pieces += usize::from(w > 0.0));
        }
        Some(1.5 * pieces as f64)
    };
    let mut total = count(h)?;
    for _ in 0..12 {
        if total <= max || total <= fewest * 1.001 {
            break;
        }
        over = Some(h);
        h = coarser(h, total);
        total = count(h)?;
    }
    // The count falls in steps (each halving doubles a triangle's pieces), so the last step may
    // have gone a step too far: the finest spacing within the budget lies between.
    if let Some(mut lo) = over.filter(|_| total <= max) {
        for _ in 0..10 {
            let mid = (lo * h).sqrt();
            if count(mid)? <= max {
                h = mid;
            } else {
                lo = mid;
            }
        }
    }
    Some(h)
}

/// Triangles one job samples.
const CHUNK: usize = 1024;

/// A sample further than the tolerance from the other surface.
#[derive(Clone, Copy)]
struct Off {
    p: Vec3,
    d: f64,
    w: f64,
    face: u32,
    /// Whether it lies in the other body, where a sample's measure told it ([`Sample::inside`]).
    inside: Option<bool>,
}

#[derive(Default)]
struct Part {
    max: f64,
    at: Vec3,
    sum: f64,
    weight: f64,
    beyond: f64,
    points: usize,
    off: Vec<Off>,
    face_area: HashMap<u32, f64>,
}

impl Part {
    /// Adds one sample to the sums; it comes back where it lies further than `tol` from the other
    /// surface.
    fn count(&mut self, s: Sample, tol: f64) -> Option<Off> {
        let Sample { point: p, area: w, face, distance: d, inside } = s;
        self.points += 1;
        if w > 0.0 {
            *self.face_area.entry(face).or_default() += w;
        }
        self.sum += w * d;
        self.weight += w;
        if d > self.max {
            self.max = d;
            self.at = p;
        }
        (d > tol).then(|| {
            self.beyond += w;
            Off { p, d, w, face, inside }
        })
    }
}

/// Runs `job` for every index below `n` through `each` and returns the results in order, or
/// `None` if `stop` fires (skipping any inline fallback for unfinished items).
fn gather<T: Send + Sync>(n: usize, each: Each, stop: Option<Stop>, job: impl Fn(usize) -> Option<T> + Sync) -> Option<Vec<T>> {
    if stopped(stop) {
        return None;
    }
    let slots: Vec<OnceLock<Option<T>>> = (0..n).map(|_| OnceLock::new()).collect();
    each(n, &|i| {
        if stopped(stop) {
            return;
        }
        if let Some(slot) = slots.get(i) {
            let _ = slot.set(job(i));
        }
    });
    if stopped(stop) {
        return None;
    }
    slots.into_iter().enumerate().map(|(i, s)| s.into_inner().unwrap_or_else(|| if stopped(stop) { None } else { job(i) })).collect()
}

/// `mesh`'s triangles, [`CHUNK`] at a time, each time with the index of the first.
fn triangle_chunks(mesh: &Mesh) -> Vec<(usize, &[[u32; 3]])> {
    mesh.triangles.chunks(CHUNK).enumerate().map(|(k, some)| (k * CHUNK, some)).collect()
}

/// Calls `f` with every sample of a chunk of `mesh`'s triangles ([`triangle_chunks`]): the point,
/// the area it stands for and the triangle's face. A corner is shared by the pieces around it:
/// given once. `None` once `stop` fires.
fn chunk_samples(mesh: &Mesh, (first, some): (usize, &[[u32; 3]]), h: f64, stop: Option<Stop>, mut f: impl FnMut(Vec3, f64, u32)) -> Option<()> {
    let mut seen: HashSet<[u64; 3]> = HashSet::new();
    let mut stack = Vec::new();
    for (ti, t) in (first..).zip(some) {
        if (ti & 63) == 0 && stopped(stop) {
            return None;
        }
        let Some(t) = mesh.tri(t).filter(|t| t.iter().all(|p| p.is_finite())) else { continue };
        let face = mesh.tri_face.get(ti).copied().unwrap_or(0);
        for_each_sample(&t, h, &mut stack, |p, w| {
            if w != 0.0 || seen.insert([p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]) {
                f(p, w, face);
            }
        });
    }
    Some(())
}

/// How far the samples of `from` lie from the other surface, as `to` measures a point's
/// distance to it (capped at `cap`).
fn deviate(from: &Mesh, to: &(dyn Fn(Vec3) -> f64 + Sync), h: f64, tol: f64, cap: f64, each: Each, stop: Option<Stop>) -> Option<Part> {
    let chunks = triangle_chunks(from);
    let parts = gather(chunks.len(), each, stop, |k| {
        let mut part = Part::default();
        chunk_samples(from, *chunks.get(k)?, h, stop, |p, w, face| {
            let d = to(p).min(cap);
            if let Some(off) = part.count(Sample { point: p, area: w, face, distance: d, inside: None }, tol) {
                part.off.push(off);
            }
        })?;
        Some(part)
    })?;
    let mut all = Part::default();
    for p in parts {
        if p.max > all.max {
            all.max = p.max;
            all.at = p.at;
        }
        all.sum += p.sum;
        all.weight += p.weight;
        all.beyond += p.beyond;
        all.points += p.points;
        all.off.extend(p.off);
        for (f, w) in p.face_area {
            *all.face_area.entry(f).or_default() += w;
        }
    }
    Some(all)
}

fn deviation(p: &Part) -> Deviation {
    Deviation {
        max: p.max,
        at: p.at,
        mean: if p.weight > 0.0 { p.sum / p.weight } else { 0.0 },
        beyond_area: p.beyond,
        area: p.weight,
        points: p.points,
    }
}

/// Deviating samples kept for the regions, at most (beyond it, every k-th, standing for k).
const MAX_OFF: usize = 4_000_000;

/// A deviating sample and the side of the material it bounds.
#[derive(Clone, Copy)]
struct Pt {
    off: Off,
    from_a: bool,
    side: Side,
}

/// The deviating samples of `from` with their sides: outside the other mesh, they bound
/// material only `from` has; inside it, material only the other has.
fn sided(mut off: Vec<Off>, other: &Mesh, from_a: bool, each: Each, stop: Option<Stop>) -> Option<Vec<Pt>> {
    if off.len() > MAX_OFF {
        let k = off.len().div_ceil(MAX_OFF);
        off = off.into_iter().step_by(k).map(|o| Off { w: o.w * k as f64, ..o }).collect();
    }
    if off.is_empty() {
        return Some(Vec::new());
    }
    if stopped(stop) {
        return None;
    }
    let inside = other.inside_index();
    let off = &off;
    let parts = gather(off.len().div_ceil(CHUNK), each, stop, |k| {
        if stopped(stop) {
            return None;
        }
        let mut out = Vec::with_capacity(CHUNK.min(off.len().saturating_sub(k * CHUNK)));
        for (idx, o) in off.iter().skip(k * CHUNK).take(CHUNK).enumerate() {
            if idx & 63 == 0 && stopped(stop) {
                return None;
            }
            let within = inside.contains(o.p);
            let side = if within == from_a { Side::OnlyInB } else { Side::OnlyInA };
            out.push(Pt { off: *o, from_a, side });
        }
        Some(out)
    })?;
    Some(parts.into_iter().flatten().collect())
}

fn find(parent: &mut [usize], mut i: usize) -> usize {
    for _ in 0..parent.len() {
        let Some(&p) = parent.get(i) else { return i };
        if p == i {
            return i;
        }
        let gp = parent.get(p).copied().unwrap_or(p);
        if let Some(slot) = parent.get_mut(i) {
            *slot = gp;
        }
        i = gp;
    }
    i
}

fn union(parent: &mut [usize], a: usize, b: usize) -> bool {
    let (ra, rb) = (find(parent, a), find(parent, b));
    if ra == rb {
        return false;
    }
    if let Some(slot) = parent.get_mut(ra.max(rb)) {
        *slot = ra.min(rb);
    }
    true
}

/// Groups of samples (indices into `pts`), one side each: samples in the same or neighbouring
/// cells of a grid of `cell` join, and so do groups of one side whose boxes, grown by `cell`,
/// overlap (so that no two regions measure the same material).
fn clusters(pts: &[Pt], cell: f64, stop: Option<Stop>) -> Option<Vec<Vec<usize>>> {
    if stopped(stop) {
        return None;
    }
    let key = |p: Vec3| ((p.x / cell).floor() as i64, (p.y / cell).floor() as i64, (p.z / cell).floor() as i64);
    let mut cells: HashMap<(bool, i64, i64, i64), usize> = HashMap::new();
    let mut of_point = Vec::with_capacity(pts.len());
    for (i, pt) in pts.iter().enumerate() {
        if i & 1023 == 0 && stopped(stop) {
            return None;
        }
        let (x, y, z) = key(pt.off.p);
        let next = cells.len();
        of_point.push(*cells.entry((pt.side == Side::OnlyInA, x, y, z)).or_insert(next));
    }
    let mut parent: Vec<usize> = (0..cells.len()).collect();
    for (ci, (&(s, x, y, z), &id)) in cells.iter().enumerate() {
        if ci & 1023 == 0 && stopped(stop) {
            return None;
        }
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    if let Some(&o) = cells.get(&(s, x + dx, y + dy, z + dz)) {
                        union(&mut parent, id, o);
                    }
                }
            }
        }
    }
    let groups_of = |parent: &mut [usize]| -> Vec<usize> { of_point.iter().map(|&c| find(parent, c)).collect() };
    // Join groups of one side whose grown boxes overlap, until none do (sort and sweep along X).
    for _ in 0..16 {
        if stopped(stop) {
            return None;
        }
        let groups = groups_of(&mut parent);
        let mut boxes: HashMap<usize, (Side, Aabb3)> = HashMap::new();
        for (pt, g) in pts.iter().zip(&groups) {
            boxes.entry(*g).or_insert((pt.side, Aabb3::EMPTY)).1.add(pt.off.p);
        }
        let mut list: Vec<(usize, Side, Aabb3)> = boxes.into_iter().map(|(g, (s, b))| (g, s, b.inflated(cell))).collect();
        list.sort_by(|a, b| a.2.min.x.total_cmp(&b.2.min.x).then(a.0.cmp(&b.0)));
        let mut joined = false;
        for (k, (ga, sa, ba)) in list.iter().enumerate() {
            for (gb, sb, bb) in list.iter().skip(k + 1) {
                if bb.min.x > ba.max.x {
                    break;
                }
                if sa == sb && boxes_meet(ba, bb, 3) {
                    joined |= union(&mut parent, *ga, *gb);
                }
            }
        }
        if !joined {
            break;
        }
    }
    let mut by: HashMap<usize, Vec<usize>> = HashMap::new();
    for (i, g) in groups_of(&mut parent).into_iter().enumerate() {
        by.entry(g).or_default().push(i);
    }
    let mut out: Vec<Vec<usize>> = by.into_values().collect();
    out.sort_by_key(|g| g.first().copied().unwrap_or(0));
    Some(out)
}

/// Line and triangle pairs tested for one region, at most; beyond it, its volume is not measured.
const MAX_LINE_WORK: usize = 200_000_000;

/// Where the lines lie in their cells, across the axis (off the middle, so that lines through
/// the edges and corners of a mesh are rare).
const LINE_OFFSET: [f64; 2] = [0.513_72, 0.527_18];

enum VolumeResult {
    Done((f64, Vec3, Aabb3, Lines)),
    OverWork,
    Cancelled,
    /// Not measured here: the caller measures the region's volume itself ([`compare_samples`]).
    Skipped,
}

/// The lines a region's volume is integrated along: `nu` × `nv` lines along axis `k` (the box's
/// shortest) through the box, `du` and `dv` apart across it, from `t0` to `t1` along it.
struct LineGrid {
    k: usize,
    ku: usize,
    kv: usize,
    nu: usize,
    nv: usize,
    du: f64,
    dv: f64,
    u0: f64,
    v0: f64,
    t0: f64,
    t1: f64,
    /// The box's centre: the centre of a region the lines find no material in.
    centre: Vec3,
}

impl LineGrid {
    fn new(bx: &Aabb3, max_lines: usize) -> LineGrid {
        let size = bx.size();
        let k = if size.x <= size.y && size.x <= size.z {
            0
        } else if size.y <= size.z {
            1
        } else {
            2
        };
        let (ku, kv) = ((k + 1) % 3, (k + 2) % 3);
        let (eu, ev) = (comp(size, ku), comp(size, kv));
        let max_lines = max_lines.max(1);
        let ds = (eu * ev / max_lines as f64).sqrt();
        let count = |e: f64| if ds > 0.0 && ds.is_finite() { (e / ds).ceil().clamp(1.0, max_lines as f64) as usize } else { 1 };
        let (nu, nv) = (count(eu), count(ev));
        let (du, dv) = (eu / nu as f64, ev / nv as f64);
        LineGrid {
            k,
            ku,
            kv,
            nu,
            nv,
            du,
            dv,
            u0: comp(bx.min, ku),
            v0: comp(bx.min, kv),
            t0: comp(bx.min, k),
            t1: comp(bx.max, k),
            centre: bx.center(),
        }
    }

    fn u(&self, i: usize) -> f64 {
        self.u0 + (i as f64 + LINE_OFFSET[0]) * self.du
    }

    fn v(&self, j: usize) -> f64 {
        self.v0 + (j as f64 + LINE_OFFSET[1]) * self.dv
    }
}

/// The volume of the material only `side`'s mesh has inside `bx`, from lines along the box's
/// shortest axis: `Done`, `OverWork` when that would take too much work, or `Cancelled`.
fn region_volume(trees: [&TriangleTree; 2], bx: &Aabb3, side: Side, max_lines: usize, stop: Option<Stop>) -> VolumeResult {
    let g = LineGrid::new(bx, max_lines);
    let (k, ku, kv, nu, nv, du, dv, u0, v0) = (g.k, g.ku, g.kv, g.nu, g.nv, g.du, g.dv, g.u0, g.v0);
    // The lines whose positions fall in [lo, hi].
    let span = |lo: f64, hi: f64, origin: f64, step: f64, offset: f64, n: usize| -> Option<(usize, usize)> {
        if !(step > 0.0) {
            return Some((0, 0));
        }
        let a = ((lo - origin) / step - offset).ceil().max(0.0);
        let b = ((hi - origin) / step - offset).floor().min(n as f64 - 1.0);
        (a <= b).then_some((a as usize, b as usize))
    };
    // Where each line crosses each mesh: (line, coordinate along the axis, +1 in / -1 out, mesh).
    let mut hits: Vec<(u32, f64, i8, u8)> = Vec::new();
    let mut work = 0usize;
    for (m, tree) in trees.iter().enumerate() {
        for (idx, ti) in tree.column(bx, k).into_iter().enumerate() {
            if idx & 63 == 0 && stopped(stop) {
                return VolumeResult::Cancelled;
            }
            let Some(t) = tree.tris.get(ti) else { continue };
            let Some(sign) = entering(t, k) else { continue };
            let tb = box_of(t);
            let (Some((i0, i1)), Some((j0, j1))) = (
                span(comp(tb.min, ku), comp(tb.max, ku), u0, du, LINE_OFFSET[0], nu),
                span(comp(tb.min, kv), comp(tb.max, kv), v0, dv, LINE_OFFSET[1], nv),
            ) else {
                continue;
            };
            work = work.saturating_add((i1 - i0 + 1).saturating_mul(j1 - j0 + 1));
            if work > MAX_LINE_WORK {
                return VolumeResult::OverWork;
            }
            for i in i0..=i1 {
                let pu = g.u(i);
                for j in j0..=j1 {
                    let pv = g.v(j);
                    if let (Some(along), Ok(line)) = (line_meets(t, k, (pu, pv)), u32::try_from(i * nv + j)) {
                        hits.push((line, along, sign, m as u8));
                    }
                }
            }
        }
    }
    integrate(&g, hits, side, 0, stop)
}

/// The material only `side`'s body has along the lines of `g`, from where each line crosses the
/// two bodies (`hits`: line, coordinate along the axis, +1 in / -1 out, body 0 = a or 1 = b), in
/// any order; `skipped` lines were left out already. `Done`, or `Cancelled`.
fn integrate(g: &LineGrid, mut hits: Vec<(u32, f64, i8, u8)>, side: Side, skipped: usize, stop: Option<Stop>) -> VolumeResult {
    let (k, nv, du, dv, t0, t1) = (g.k, g.nv, g.du, g.dv, g.t0, g.t1);
    hits.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let wanted = |w: [i32; 2]| match side {
        Side::OnlyInA => w[0] > 0 && w[1] <= 0,
        Side::OnlyInB => w[1] > 0 && w[0] <= 0,
    };
    let (mut length, mut moment, mut found, mut skipped) = (0.0, Vec3::ZERO, Aabb3::EMPTY, skipped);
    let mut pieces: Vec<(f64, f64)> = Vec::new();
    let mut rest = hits.as_slice();
    let mut line_steps = 0usize;
    while let Some(first) = rest.first() {
        if line_steps & 255 == 0 && stopped(stop) {
            return VolumeResult::Cancelled;
        }
        line_steps += 1;
        let line = first.0;
        let (this, after) = rest.split_at(rest.iter().take_while(|h| h.0 == line).count());
        rest = after;
        let (pu, pv) = (g.u(line as usize / nv), g.v(line as usize % nv));
        let (mut w, mut last) = ([0i32; 2], [None::<(f64, i8)>; 2]);
        let mut prev = f64::NEG_INFINITY;
        pieces.clear();
        for &(_, along, sign, m) in this {
            let m = usize::from(m.min(1));
            // A line through an edge or corner shared by several triangles crosses there once.
            let eps = 1e-9 * (1.0 + along.abs());
            if last.get(m).copied().flatten().is_some_and(|(t, s)| s == sign && (along - t).abs() <= eps) {
                continue;
            }
            if wanted(w) {
                let (s0, s1) = (prev.max(t0), along.min(t1));
                // Where the two surfaces meet, rounding leaves pieces of no length between them.
                if s1 - s0 > 1e-9 * (1.0 + s1.abs()) {
                    pieces.push((s0, s1));
                }
            }
            if let Some(x) = w.get_mut(m) {
                *x += i32::from(sign);
            }
            if let Some(x) = last.get_mut(m) {
                *x = Some((along, sign));
            }
            prev = along;
        }
        // A line that leaves a mesh more or less often than it enters passed through a gap.
        if w != [0, 0] {
            skipped += 1;
            continue;
        }
        for &(s0, s1) in &pieces {
            let l = s1 - s0;
            length += l;
            moment += from_axes(k, pu, pv, (s0 + s1) * 0.5) * l;
            found.add(from_axes(k, pu - du * 0.5, pv - dv * 0.5, s0));
            found.add(from_axes(k, pu + du * 0.5, pv + dv * 0.5, s1));
        }
    }
    let centre = if length > 0.0 { moment / length } else { g.centre };
    VolumeResult::Done((length * du * dv, centre, found, Lines { axis: k, spacing: [du, dv], count: g.nu * nv, skipped }))
}

/// Where one line crosses one body, for [`line_volume`]: (coordinate along the line's axis, +1
/// where the line enters the body, -1 where it leaves), over the whole line, in any order; `None`
/// for a line that could not be followed, which is left out.
pub type Crossed = Option<Vec<(f64, i8)>>;

/// Where lines cross the two bodies, for [`line_volume`]: given a point of each line and their
/// axis, each body's answer for each line, in order; `None` to stop.
pub type Crossings<'a> = &'a dyn Fn(&[Vec3], usize) -> Option<[Vec<Crossed>; 2]>;

/// Lines [`line_volume`] asks about at once.
const LINES_AT_ONCE: usize = 1024;

/// A region's volume measured along lines ([`line_volume`]).
#[derive(Clone, Copy, Debug)]
pub struct LineVolume {
    /// The volume (mm³), its centre and box.
    pub volume: f64,
    pub center: Vec3,
    pub bbox: Aabb3,
    pub lines: Lines,
}

/// The volume of the material only `side`'s body has inside `bx`, from about `max_lines` lines
/// along the box's shortest axis, as [`compare`] measures a region's: `crossings` gives, for the
/// lines through some points along an axis (0 = X, 1 = Y, 2 = Z), where each crosses each body.
/// `None` once `stop` fires or `crossings` gives none.
pub fn line_volume(bx: &Aabb3, side: Side, max_lines: usize, stop: Stop, crossings: Crossings) -> Option<LineVolume> {
    let g = LineGrid::new(bx, max_lines);
    let mut hits: Vec<(u32, f64, i8, u8)> = Vec::new();
    let mut skipped = 0;
    let lines: Vec<(u32, Vec3)> = (0..g.nu)
        .flat_map(|i| (0..g.nv).map(move |j| (i, j)))
        .filter_map(|(i, j)| Some((u32::try_from(i * g.nv + j).ok()?, from_axes(g.k, g.u(i), g.v(j), g.t0))))
        .collect();
    for some in lines.chunks(LINES_AT_ONCE) {
        if stop() {
            return None;
        }
        let at: Vec<Vec3> = some.iter().map(|l| l.1).collect();
        let [in_a, in_b] = crossings(&at, g.k)?;
        let mut answers = in_a.into_iter().zip(in_b);
        for &(line, _) in some {
            let Some((Some(a), Some(b))) = answers.next() else {
                skipped += 1;
                continue;
            };
            for (m, list) in [(0, a), (1, b)] {
                hits.extend(list.into_iter().filter(|(t, _)| t.is_finite()).map(|(t, sign)| (line, t, sign, m)));
            }
        }
    }
    match integrate(&g, hits, side, skipped, Some(stop)) {
        VolumeResult::Done((volume, center, bbox, lines)) => Some(LineVolume { volume, center, bbox, lines }),
        _ => None,
    }
}

/// Compare the closed meshes `a` and `b` (in one frame): see the module documentation.
pub fn compare(a: &Mesh, b: &Mesh, o: &CompareOptions, each: Each) -> Comparison {
    compare_inner(a, b, o, each, None).unwrap_or_default()
}

/// Like [`compare`], stopping early and returning `None` once `stop()` turns true.
pub fn compare_until(a: &Mesh, b: &Mesh, o: &CompareOptions, each: Each, stop: Stop) -> Option<Comparison> {
    compare_inner(a, b, o, each, Some(stop))
}

fn compare_inner(a: &Mesh, b: &Mesh, o: &CompareOptions, each: Each, stop: Option<Stop>) -> Option<Comparison> {
    let tol = tolerance_of(o);
    let max_points = o.max_points.max(1);
    let h = spacing_for(a, o.spacing, max_points, stop)?.max(spacing_for(b, o.spacing, max_points, stop)?);
    let cap = a.bounds().union(&b.bounds()).diagonal().max(1.0);
    let Ok([ta, tb]) = <[TriangleTree; 2]>::try_from(gather(2, each, stop, |i| Some(TriangleTree::new(if i == 0 { a } else { b })))?) else {
        return Some(Comparison::default());
    };
    let near = |tree: &TriangleTree, p: Vec3| tree.nearest(p).map_or(cap, |(d, _)| d);
    let mut pa = deviate(a, &|p| near(&tb, p), h, tol, cap, each, stop)?;
    let mut pb = deviate(b, &|p| near(&ta, p), h, tol, cap, each, stop)?;
    let (a_to_b, b_to_a) = (deviation(&pa), deviation(&pb));
    let face_area = [std::mem::take(&mut pa.face_area), std::mem::take(&mut pb.face_area)];
    let mut pts = sided(pa.off, b, true, each, stop)?;
    pts.extend(sided(pb.off, a, false, each, stop)?);
    // Samples on one surface are at most `h` apart, and the two surfaces at a region's rim come
    // within the tolerance of each other: cells of that size keep a region together.
    let cell = h.max(3.0 * tol).max(1e-6);
    let (regions, unlisted) = regions_of(&pts, cell, o, each, stop, &|bx, side| region_volume([&ta, &tb], bx, side, o.max_lines, stop))?;
    Some(Comparison { a_to_b, b_to_a, regions, unlisted, unplaced: 0, spacing: h, face_area })
}

/// The regions the deviating samples `pts` make (clustered in cells of `cell`), largest first,
/// the most [`CompareOptions::max_regions`] of them, each measured by `volume` on its box grown
/// by `cell`; with how many more there are. `None` once `stop` fires.
fn regions_of(
    pts: &[Pt],
    cell: f64,
    o: &CompareOptions,
    each: Each,
    stop: Option<Stop>,
    volume: &(dyn Fn(&Aabb3, Side) -> VolumeResult + Sync),
) -> Option<(Vec<Region>, usize)> {
    struct Found {
        side: Side,
        area: [f64; 2],
        bbox: Aabb3,
        max: f64,
        at: Vec3,
        faces: [Vec<(u32, f64)>; 2],
        weight: f64,
    }
    let mut found: Vec<Found> = clusters(pts, cell, stop)?
        .iter()
        .filter_map(|g| {
            let first = pts.get(*g.first()?)?;
            let mut f = Found {
                side: first.side,
                area: [0.0; 2],
                bbox: Aabb3::EMPTY,
                max: 0.0,
                at: first.off.p,
                faces: [Vec::new(), Vec::new()],
                weight: 0.0,
            };
            let mut faces: [HashMap<u32, f64>; 2] = Default::default();
            for pt in g.iter().filter_map(|&i| pts.get(i)) {
                let m = usize::from(!pt.from_a);
                if let Some(x) = f.area.get_mut(m) {
                    *x += pt.off.w;
                }
                if let Some(x) = faces.get_mut(m) {
                    *x.entry(pt.off.face).or_default() += pt.off.w;
                }
                f.bbox.add(pt.off.p);
                f.weight += pt.off.w * pt.off.d;
                if pt.off.d > f.max {
                    f.max = pt.off.d;
                    f.at = pt.off.p;
                }
            }
            for (to, from) in f.faces.iter_mut().zip(faces) {
                *to = from.into_iter().collect();
                to.sort_unstable_by_key(|x| x.0);
            }
            Some(f)
        })
        .collect();
    // Which to measure: largest first by the volume the surfaces suggest (area × distance).
    found.sort_by(|x, y| y.weight.total_cmp(&x.weight).then(y.max.total_cmp(&x.max)));
    let unlisted = found.len().saturating_sub(o.max_regions);
    found.truncate(o.max_regions);
    let measured = gather(found.len(), each, stop, |i| {
        let res = match found.get(i) {
            Some(f) => volume(&f.bbox.inflated(cell), f.side),
            None => VolumeResult::OverWork,
        };
        match res {
            VolumeResult::Cancelled => None,
            VolumeResult::OverWork | VolumeResult::Skipped => Some(None),
            VolumeResult::Done(v) => Some(Some(v)),
        }
    })?;
    let mut regions: Vec<Region> = found
        .into_iter()
        .zip(measured)
        .map(|(f, m)| {
            let (volume, center, bbox, lines) = match m {
                Some((v, c, b, l)) if v > 0.0 => (v, c, b, l),
                Some((v, _, _, l)) => (v, f.bbox.center(), f.bbox, l),
                None => (f64::NAN, f.bbox.center(), f.bbox, Lines::default()),
            };
            let [faces_a, faces_b] = f.faces;
            Region {
                side: f.side,
                volume,
                center,
                bbox,
                area_a: f.area[0],
                area_b: f.area[1],
                max_deviation: f.max,
                at: f.at,
                faces_a,
                faces_b,
                lines,
            }
        })
        .collect();
    let key = |r: &Region| if r.volume.is_finite() { r.volume } else { -1.0 };
    regions.sort_by(|x, y| key(y).total_cmp(&key(x)).then(y.max_deviation.total_cmp(&x.max_deviation)));
    Some((regions, unlisted))
}

/// A point of one body's surface for [`compare_samples`]: where it lies, the area of the
/// surface it stands for (mm²), its face, its distance to the other body's surface (mm), and
/// whether it lies in that body where the distance's measure told it.
#[derive(Clone, Copy, Debug)]
pub struct Sample {
    pub point: Vec3,
    pub area: f64,
    pub face: u32,
    pub distance: f64,
    pub inside: Option<bool>,
}

/// The spacing [`mesh_samples`] of `mesh` are taken at: `spacing`, or coarser so that there are
/// about `max_points` of them. `None` once `stop` fires.
pub fn mesh_spacing(mesh: &Mesh, spacing: f64, max_points: usize, stop: Stop) -> Option<f64> {
    spacing_for(mesh, spacing, max_points.max(1), Some(stop))
}

/// The samples of a closed mesh's surface as [`compare`] takes them, for [`compare_samples`] (a
/// mesh body, whose triangles are its surface): the corners of its triangles (once each, standing
/// for no area) and the centres of pieces at most `spacing` across ([`mesh_spacing`]). They go to
/// `take` in parts of `about` (at least one), their distances left NaN for it to fill. `None`
/// once `stop` fires or `take` gives none.
pub fn mesh_samples(mesh: &Mesh, spacing: f64, about: usize, stop: Stop, take: &mut dyn FnMut(Vec<Sample>) -> Option<()>) -> Option<()> {
    let about = about.max(1);
    let mut part = Vec::new();
    // `None` once `take` gave none: the rest of the chunk is passed over.
    let mut going = Some(());
    for chunk in triangle_chunks(mesh) {
        chunk_samples(mesh, chunk, spacing, Some(stop), |point, area, face| {
            if going.is_none() {
                return;
            }
            part.push(Sample { point, area, face, distance: f64::NAN, inside: None });
            if part.len() >= about {
                going = take(std::mem::take(&mut part));
            }
        })?;
        going?;
    }
    if part.is_empty() { Some(()) } else { take(part) }
}

/// The samples of one body for [`compare_samples`], taken in parts ([`Taken::add`]): the sums over
/// all of them, and those that lie further than the tolerance from the other body. The others are
/// not kept, and of the deviating ones about [`MAX_OFF`] at most: beyond it every second is
/// dropped, those left standing for them, as often as it takes.
pub struct Taken {
    tol: f64,
    part: Part,
    /// The deviating samples kept, at most.
    most: usize,
    /// Of the deviating samples every `every`th is kept, `turn` of them met so far.
    every: usize,
    turn: usize,
}

impl Taken {
    /// None yet, to be compared with `o`'s tolerance.
    pub fn new(o: &CompareOptions) -> Taken {
        Taken { tol: tolerance_of(o), part: Part::default(), most: MAX_OFF, every: 1, turn: 0 }
    }

    /// Takes `samples`, the next of the body's, their distances measured.
    pub fn add(&mut self, samples: &[Sample]) {
        for s in samples {
            let Some(off) = self.part.count(*s, self.tol) else { continue };
            if self.turn.is_multiple_of(self.every) {
                self.part.off.push(Off { w: off.w * self.every as f64, ..off });
            }
            self.turn += 1;
            if self.part.off.len() > self.most {
                let mut at = 0usize;
                self.part.off.retain_mut(|o| {
                    o.w *= 2.0;
                    at += 1;
                    at % 2 == 1
                });
                self.every *= 2;
            }
        }
    }

    /// How many were taken.
    pub fn points(&self) -> usize {
        self.part.points
    }
}

/// The tolerance `o` asks for, 0.01 mm for one that is no number.
fn tolerance_of(o: &CompareOptions) -> f64 {
    if o.tolerance.is_finite() { o.tolerance.max(0.0) } else { 0.01 }
}

/// Whether points lie in the other body, for [`compare_samples`]: given `true` for points of `a`
/// (asking about `b`) and `false` for points of `b` (asking about `a`), and how far each lies from
/// the other body's surface, one answer a point, in order (`None` for a point it cannot tell, such as one within the other body's own tolerance of
/// its surface: counted in [`Comparison::unplaced`]); `None` to stop the comparison.
pub type Inside<'a> = &'a (dyn Fn(bool, &[Vec3], &[f64]) -> Option<Vec<Option<bool>>> + Sync);

/// Compare two bodies from points of their surfaces: `a` and `b` are each body's samples, about
/// `spacing` apart, each with the area it stands for and its distance to the other body, measured
/// by the caller (on the exact surfaces), taken in parts ([`Taken`]). Samples further than the tolerance from the other body
/// are the deviating surface; `inside` tells which of those lie in the other body, where their
/// measure did not, and so which body has the material there, as [`compare`] does with a mesh;
/// they make the regions as there.
/// The regions' volumes are not measured here (NaN, with their surfaces' box and its centre): the
/// caller measures them, exactly or with [`line_volume`]. `None` once `stop` fires or `inside`
/// gives none.
pub fn compare_samples(a: Taken, b: Taken, spacing: f64, o: &CompareOptions, each: Each, stop: Stop, inside: Inside) -> Option<Comparison> {
    let tol = tolerance_of(o);
    let (mut pa, mut pb) = (a.part, b.part);
    let (a_to_b, b_to_a) = (deviation(&pa), deviation(&pb));
    let face_area = [std::mem::take(&mut pa.face_area), std::mem::take(&mut pb.face_area)];
    let (mut pts, mut unplaced) = (Vec::new(), 0);
    for (mut off, from_a) in [(pa.off, true), (pb.off, false)] {
        if stop() {
            return None;
        }
        // The points whose measure did not tell their side are asked about.
        let (at, far): (Vec<Vec3>, Vec<f64>) = off.iter().filter(|o| o.inside.is_none()).map(|o| (o.p, o.d)).unzip();
        if !at.is_empty() {
            let told = inside(from_a, &at, &far)?;
            off.iter_mut().filter(|o| o.inside.is_none()).zip(told).for_each(|(o, w)| o.inside = w);
        }
        unplaced += off.iter().filter(|o| o.inside.is_none()).count();
        // A sample in the other body bounds material only the other has; outside it, its own.
        pts.extend(
            off.into_iter().filter_map(|o| o.inside.map(|w| Pt { off: o, from_a, side: if w == from_a { Side::OnlyInB } else { Side::OnlyInA } })),
        );
    }
    let h = if spacing.is_finite() && spacing > 0.0 { spacing } else { o.spacing };
    let cell = h.max(3.0 * tol).max(1e-6);
    let (regions, unlisted) = regions_of(&pts, cell, o, each, Some(stop), &|_, _| VolumeResult::Skipped)?;
    Some(Comparison { a_to_b, b_to_a, regions, unlisted, unplaced, spacing: h, face_area })
}

#[cfg(test)]
#[path = "compare_tests.rs"]
mod tests;
