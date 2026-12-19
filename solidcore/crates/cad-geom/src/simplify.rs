//! Triangle mesh simplification, for drawing a large mesh coarser where it is small on screen
//! (display levels of detail). Display only: nothing measured, exported or picked reads a
//! simplified mesh.
//!
//! Edge collapse ordered by quadric error (Garland and Heckbert, "Surface Simplification Using
//! Quadric Error Metrics", SIGGRAPH 1997): each vertex carries the sum of the squared-distance
//! quadrics of the planes of its faces; the edge whose two ends merge at the point of least
//! summed squared distance goes first. A collapse that would fold a face over (its normal turning
//! by more than about 80°) or join two sheets of the surface (the ends sharing more neighbours
//! than the faces between them) is skipped. Open boundaries carry extra planes across them, so
//! they keep their place.
//!
//! [`levels`] simplifies once, keeping a copy of the mesh each time it reaches the next target
//! triangle count, with its error measured both ways: how far its vertices and the centres of its
//! triangles lie from the original surface, and how far the original's lie from it, at most. The
//! second way counts what a level leaves out, as where a thin plate keeps part of a face (#32627).

use std::cmp::Ordering;
use std::collections::BinaryHeap;

use crate::det;
use crate::hash::BitsMap;
use crate::vec_geom::Vec3Geom as _;
use cad_values::Vec3;
use nearest::{Aabb3, Bvh, closest_on_triangle};

pub(crate) mod nearest;

/// An empty `Vec` with room for `n` items, or `None` where that much cannot be reserved (where
/// `Vec::with_capacity` would panic).
fn with_room<T>(n: usize) -> Option<Vec<T>> {
    let mut v = Vec::new();
    v.try_reserve(n).ok()?;
    Some(v)
}

/// Most triangles [`levels`] simplifies (more: no levels).
pub const MAX_TRIANGLES: usize = 50_000_000;

/// How much more an open boundary's planes count than a face's.
const BOUNDARY_WEIGHT: f64 = 10.0;
/// A collapse may turn a face's normal by at most this (cosine): about 80°.
const MIN_TURN_COS: f64 = 0.2;

/// A simplified copy of a mesh.
#[derive(Clone, Debug, Default)]
pub struct Level {
    /// The vertices that remain.
    pub positions: Vec<Vec3>,
    /// The triangles that remain, as indices into `positions`.
    pub triangles: Vec<[u32; 3]>,
    /// How far (mm) its vertices and triangle centres lie from the original surface, and the
    /// original's from it, at most.
    pub error: f64,
}

/// The mesh (`positions`, and `triangles` indexing them; corners at the same position are one
/// vertex) simplified to each of `targets` triangles in turn (largest first), one [`Level`] per
/// target reached. Simplification stops early when no edge can collapse any more; the levels made
/// by then are returned, but none that is not at least a fifth smaller than the one before it.
/// Triangles with an index out of range or a point not finite are left out; an empty or oversized
/// mesh ([`MAX_TRIANGLES`]) has no levels.
pub fn levels(positions: &[Vec3], triangles: &[[u32; 3]], targets: &[usize]) -> Vec<Level> {
    make_levels(positions, triangles, targets, WeldOrder::Positions)
}

/// Simplify indexed facets as if their positions were stored once per corner in facet order.
/// Weld each referenced source position once, keeping the facet order's vertex IDs so equally
/// costly collapses give the same result as on expanded facets.
pub fn levels_from_indexed_facets(
    positions: &[Vec3],
    triangles: &[[u32; 3]],
    targets: &[usize],
) -> Vec<Level> {
    make_levels(positions, triangles, targets, WeldOrder::Facets)
}

#[derive(Clone, Copy)]
enum WeldOrder {
    Positions,
    Facets,
}

fn make_levels(
    positions: &[Vec3],
    triangles: &[[u32; 3]],
    targets: &[usize],
    order: WeldOrder,
) -> Vec<Level> {
    if triangles.is_empty() || triangles.len() > MAX_TRIANGLES {
        return Vec::new();
    }
    let Some((mut m, source_vertices)) = Collapser::new(positions, triangles, order) else {
        return Vec::new();
    };
    let Some(original) = Surface::new(positions, source_vertices, &m.tris) else {
        return Vec::new();
    };
    let mut out: Vec<Level> = Vec::new();
    let mut previous = m.live_triangles;
    for &target in targets {
        if target >= previous {
            continue;
        }
        m.collapse_to(target);
        if m.live_triangles * 5 > previous * 4 {
            break;
        }
        previous = m.live_triangles;
        let (mut level, seeds, near) = m.level();
        // Never less than a coarser level's own error.
        let strays = original
            .deviation(&level, &seeds)
            .max(out.last().map_or(0.0, |l| l.error));
        // What the level leaves out: how far the original lies from it, where that is more. A
        // level that cannot be measured so (none of its triangles left) is not drawn, nor any
        // coarser one.
        let error = Surface::of_level(&level)
            .map(|drawn| original.farthest_from(&drawn, &near, strays))
            .filter(|e| e.is_finite());
        let Some(error) = error else {
            break;
        };
        level.error = error;
        out.push(level);
    }
    out
}

/// Where each original triangle went in a level: the level's vertex its first corner merged
/// into (`u32::MAX`: none), and the level's triangles around each vertex.
struct Fans {
    vertex: Vec<u32>,
    /// Where each vertex's triangles start in `around` (one more entry than vertices).
    start: Vec<u32>,
    around: Vec<u32>,
}

impl Fans {
    /// The level's triangles around where original triangle `t` went (none when unknown).
    fn of(&self, t: usize) -> &[u32] {
        let Some(&v) = self.vertex.get(t) else {
            return &[];
        };
        // `v` is u32::MAX when the triangle went nowhere: `v + 1` would overflow a 32-bit usize.
        let i = v as usize;
        let (Some(&a), Some(&b)) = (
            self.start.get(i),
            i.checked_add(1).and_then(|j| self.start.get(j)),
        ) else {
            return &[];
        };
        self.around.get(a as usize..b as usize).unwrap_or(&[])
    }
}

/// The original surface, for measuring how far a level strays from it.
struct Surface<'a> {
    positions: &'a [Vec3],
    tris: Vec<[u32; 3]>,
    bvh: Bvh,
}

impl<'a> Surface<'a> {
    fn new(positions: &'a [Vec3], source_vertices: Vec<u32>, welded: &[[u32; 3]]) -> Option<Self> {
        // Keep the original welded faces in their original order for the BVH and search seeds.
        // The vertices they used are still in the input, so each face needs only three indices.
        let mut tris = with_room(welded.len())?;
        let mut boxes = with_room(welded.len())?;
        for &[a, b, c] in welded {
            let tri = [
                *source_vertices.get(a as usize)?,
                *source_vertices.get(b as usize)?,
                *source_vertices.get(c as usize)?,
            ];
            let mut bounds = Aabb3::EMPTY;
            for i in tri {
                bounds.add(*positions.get(i as usize)?);
            }
            tris.push(tri);
            boxes.push(bounds);
        }
        drop(source_vertices);
        Some(Self {
            bvh: Bvh::new(&boxes),
            positions,
            tris,
        })
    }

    /// `level`'s own surface, to measure how far the original lies from it.
    fn of_level(level: &'a Level) -> Option<Self> {
        let mut tris = with_room(level.triangles.len())?;
        let mut boxes = with_room(level.triangles.len())?;
        for &tri in &level.triangles {
            let mut bounds = Aabb3::EMPTY;
            for i in tri {
                bounds.add(*level.positions.get(i as usize)?);
            }
            tris.push(tri);
            boxes.push(bounds);
        }
        Some(Self {
            bvh: Bvh::new(&boxes),
            positions: &level.positions,
            tris,
        })
    }

    /// How far this surface's vertices and triangle centres lie from `other`, at most, or `floor`
    /// where that is more (a point within `floor` needs no closer search): infinite when `other`
    /// has no triangles. `near`: where each of this surface's triangles went in `other`, so the
    /// search starts among the triangles there. Each vertex is measured once, from its first
    /// triangle.
    fn farthest_from(&self, other: &Surface, near: &Fans, floor: f64) -> f64 {
        if other.tris.is_empty() {
            return f64::INFINITY;
        }
        let mut seen = vec![false; self.positions.len()];
        let mut worst = floor;
        let mut measure = |p: Vec3, start: &[u32]| {
            worst = worst.max(other.distance_beyond(p, worst, start));
        };
        for (t, &tri) in self.tris.iter().enumerate() {
            let start = near.of(t);
            let corners = tri.map(|i| self.positions.get(i as usize).copied());
            if let [Some(a), Some(b), Some(c)] = corners {
                measure((a + b + c) * (1.0 / 3.0), start);
            }
            for (i, p) in tri.into_iter().zip(corners) {
                let Some(p) = p else { continue };
                if let Some(slot) = seen.get_mut(i as usize).filter(|s| !**s) {
                    *slot = true;
                    measure(p, start);
                }
            }
        }
        worst
    }

    fn to_triangle(&self, p: Vec3, t: u32) -> f64 {
        let Some(&[a, b, c]) = self.tris.get(t as usize) else {
            return f64::INFINITY;
        };
        let at = |i: u32| self.positions.get(i as usize).copied();
        match (at(a), at(b), at(c)) {
            (Some(a), Some(b), Some(c)) => closest_on_triangle(p, a, b, c).dist(p),
            _ => f64::INFINITY,
        }
    }

    /// How far `p` lies from the surface, when that is more than `beyond`; otherwise
    /// `beyond` or less (the search stops at the first triangle within `beyond`). `near`:
    /// triangles `p` is likely near (where it came from), so the search starts close.
    fn distance_beyond(&self, p: Vec3, beyond: f64, near: &[u32]) -> f64 {
        let first = near
            .iter()
            .map(|&t| self.to_triangle(p, t))
            .fold(f64::INFINITY, f64::min);
        let best = std::cell::Cell::new(first);
        let gap = |b: &Aabb3| {
            let d = |v: f64, lo: f64, hi: f64| (lo - v).max(v - hi).max(0.0);
            Vec3::new(
                d(p.x, b.min.x, b.max.x),
                d(p.y, b.min.y, b.max.y),
                d(p.z, b.min.z, b.max.z),
            )
            .len()
        };
        self.bvh.visit(
            |b| best.get() > beyond && gap(b) < best.get(),
            |t| best.set(best.get().min(self.to_triangle(p, t))),
        );
        best.get()
    }

    /// How far `level`'s vertices and triangle centres lie from the surface, at most (`seeds`:
    /// an original triangle each vertex came from).
    fn deviation(&self, level: &Level, seeds: &[u32]) -> f64 {
        let at = |i: u32| {
            level
                .positions
                .get(i as usize)
                .copied()
                .unwrap_or(Vec3::ZERO)
        };
        let seed = |i: u32| seeds.get(i as usize).copied().unwrap_or(0);
        let vertices = level.positions.iter().copied().zip(seeds.iter().copied());
        let centres = level.triangles.iter().map(|t| {
            let [a, b, c] = t.map(at);
            ((a + b + c) * (1.0 / 3.0), seed(t[0]))
        });
        let worst = vertices.chain(centres).fold(0.0, |worst: f64, (p, near)| {
            worst.max(self.distance_beyond(p, worst, std::slice::from_ref(&near)))
        });
        if worst.is_finite() { worst } else { 0.0 }
    }
}

/// A symmetric 4 × 4 quadric: a a, a b, a c, a d, b b, b c, b d, c c, c d, d d.
#[derive(Clone, Copy, Default)]
struct Quadric([f64; 10]);

impl Quadric {
    /// The squared distance to the plane n · p + d = 0 (`n` unit), times `w`.
    fn plane(n: [f64; 3], d: f64, w: f64) -> Quadric {
        let [a, b, c] = n;
        Quadric([
            a * a * w,
            a * b * w,
            a * c * w,
            a * d * w,
            b * b * w,
            b * c * w,
            b * d * w,
            c * c * w,
            c * d * w,
            d * d * w,
        ])
    }

    fn add(&mut self, o: &Quadric) {
        for (x, y) in self.0.iter_mut().zip(o.0) {
            *x += y;
        }
    }

    fn sum(&self, o: &Quadric) -> Quadric {
        let mut q = *self;
        q.add(o);
        q
    }

    /// The summed squared distance at `p`.
    fn at(&self, p: [f64; 3]) -> f64 {
        let [aa, ab, ac, ad, bb, bc, bd, cc, cd, dd] = self.0;
        let [x, y, z] = p;
        (aa * x * x
            + 2.0 * ab * x * y
            + 2.0 * ac * x * z
            + 2.0 * ad * x
            + bb * y * y
            + 2.0 * bc * y * z
            + 2.0 * bd * y
            + cc * z * z
            + 2.0 * cd * z
            + dd)
            .max(0.0)
    }

    /// The point of least summed squared distance, when it is well defined.
    fn best(&self) -> Option<[f64; 3]> {
        let [aa, ab, ac, ad, bb, bc, bd, cc, cd, _] = self.0;
        let det = aa * (bb * cc - bc * bc) - ab * (ab * cc - bc * ac) + ac * (ab * bc - bb * ac);
        let scale = det::powi(aa.abs() + bb.abs() + cc.abs(), 3);
        if det.abs().partial_cmp(&(1e-12 * scale)) != Some(Ordering::Greater) {
            return None;
        }
        let (r0, r1, r2) = (-ad, -bd, -cd);
        let x =
            (r0 * (bb * cc - bc * bc) - ab * (r1 * cc - bc * r2) + ac * (r1 * bc - bb * r2)) / det;
        let y =
            (aa * (r1 * cc - bc * r2) - r0 * (ab * cc - bc * ac) + ac * (ab * r2 - r1 * ac)) / det;
        let z =
            (aa * (bb * r2 - r1 * bc) - ab * (ab * r2 - r1 * ac) + r0 * (ab * bc - bb * ac)) / det;
        [x, y, z].iter().all(|v| v.is_finite()).then_some([x, y, z])
    }
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn unit(a: [f64; 3]) -> Option<[f64; 3]> {
    let l = dot(a, a).sqrt();
    (l > 0.0 && l.is_finite()).then(|| [a[0] / l, a[1] / l, a[2] / l])
}

/// A candidate collapse: its cost, its ends, and their versions when it was costed (a later
/// change to either end makes it stale).
#[derive(Clone, Copy)]
struct Candidate {
    cost: f64,
    u: u32,
    v: u32,
    stamps: (u32, u32),
}

impl PartialEq for Candidate {
    fn eq(&self, o: &Self) -> bool {
        self.cmp(o) == Ordering::Equal
    }
}
impl Eq for Candidate {}
impl PartialOrd for Candidate {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Candidate {
    /// The cheapest first (the heap pops the greatest), ties by the ends, so the result never
    /// depends on the heap's order.
    fn cmp(&self, o: &Self) -> Ordering {
        o.cost
            .total_cmp(&self.cost)
            .then_with(|| (o.u, o.v).cmp(&(self.u, self.v)))
    }
}

/// The lists a collapse works with, kept between collapses.
#[derive(Default)]
struct Scratch {
    at_u: Vec<u32>,
    at_v: Vec<u32>,
    shared: Vec<u32>,
    nu: Vec<u32>,
    nv: Vec<u32>,
}

impl Scratch {
    fn clear(&mut self) {
        for l in [
            &mut self.at_u,
            &mut self.at_v,
            &mut self.shared,
            &mut self.nu,
            &mut self.nv,
        ] {
            l.clear();
        }
    }
}

struct Collapser {
    pos: Vec<[f64; 3]>,
    quadric: Vec<Quadric>,
    alive: Vec<bool>,
    stamp: Vec<u32>,
    tris: Vec<[u32; 3]>,
    tri_alive: Vec<bool>,
    /// The triangles at each vertex (dead ones are dropped lazily).
    around: Vec<Vec<u32>>,
    /// An original triangle at each vertex (where it came from), to start a search near it.
    seed: Vec<u32>,
    /// The vertex each one merged into (itself while alive), to find where an original vertex
    /// went.
    merged: Vec<usize>,
    /// Lists a collapse reuses.
    scratch: Scratch,
    heap: BinaryHeap<Candidate>,
    live_triangles: usize,
}

impl Collapser {
    fn new(
        positions: &[Vec3],
        triangles: &[[u32; 3]],
        order: WeldOrder,
    ) -> Option<(Collapser, Vec<u32>)> {
        // Weld corners at the same position.
        let mut index = BitsMap::default();
        // Estimate unique corners from the faces: a closed triangular surface typically has
        // about one vertex per two faces, even if the source stores every corner separately.
        index
            .try_reserve(positions.len().min(triangles.len().div_ceil(2)))
            .ok()?;
        let mut remap = with_room(positions.len())?;
        let mut source_vertices = Vec::new();
        let mut weld = |source: u32, p: &Vec3| {
            if !p.is_finite() {
                return None;
            }
            let next = u32::try_from(source_vertices.len()).ok()?;
            let key = [
                (p.x + 0.0).to_bits(),
                (p.y + 0.0).to_bits(),
                (p.z + 0.0).to_bits(),
            ];
            Some(*index.entry(key).or_insert_with(|| {
                source_vertices.push(source);
                next
            }))
        };
        match order {
            WeldOrder::Positions => {
                // The input's indices are u32, so positions after this range are unused.
                for (source, p) in (0..=u32::MAX).zip(positions) {
                    remap.push(weld(source, p));
                }
            }
            WeldOrder::Facets => {
                remap.resize(positions.len(), None);
                for &[a, b, c] in triangles {
                    if a.max(b).max(c) as usize >= positions.len() {
                        continue;
                    }
                    for source in [a, b, c] {
                        let slot = remap.get_mut(source as usize)?;
                        if slot.is_none() {
                            *slot = weld(source, positions.get(source as usize)?);
                        }
                    }
                }
            }
        }
        drop(index);
        // Proven: capacity of allocated `triangles`' length, with the same element type.
        let mut tris: Vec<[u32; 3]> = Vec::with_capacity(triangles.len());
        for t in triangles {
            let r = |i: u32| remap.get(i as usize).copied().flatten();
            let (Some(a), Some(b), Some(c)) = (r(t[0]), r(t[1]), r(t[2])) else {
                continue;
            };
            if a != b && b != c && c != a {
                tris.push([a, b, c]);
            }
        }
        if tris.is_empty() {
            return None;
        }
        // Only surviving faces need collapse state. Reuse the source remap to compact their
        // welded indices in encounter order, retaining the first representative's coordinates.
        remap.truncate(source_vertices.len());
        remap.fill(None);
        let mut used = 0;
        for &i in tris.iter().flatten() {
            let slot = remap.get_mut(i as usize)?;
            if slot.is_none() {
                *slot = Some(0);
                used += 1;
            }
        }
        if used < source_vertices.len() {
            let mut kept = with_room(used)?;
            for (source, slot) in source_vertices.into_iter().zip(&mut remap) {
                if slot.is_some() {
                    *slot = Some(u32::try_from(kept.len()).ok()?);
                    kept.push(source);
                }
            }
            for i in tris.iter_mut().flatten() {
                *i = remap.get(*i as usize).copied().flatten()?;
            }
            source_vertices = kept;
        }
        drop(remap);
        let n = source_vertices.len();
        let mut pos = with_room(n)?;
        for &i in &source_vertices {
            let p = positions.get(i as usize)?;
            pos.push([p.x, p.y, p.z]);
        }
        let mut quadric = vec![Quadric::default(); n];
        let mut around: Vec<Vec<u32>> = vec![Vec::new(); n];
        let mut sides: Vec<(u32, u32, u32)> = with_room(tris.len().checked_mul(3)?)?;
        for (ti, t) in tris.iter().enumerate() {
            let ti = u32::try_from(ti).ok()?;
            let [a, b, c] = t.map(|i| pos.get(i as usize).copied().unwrap_or_default());
            if let Some(nrm) = unit(cross(sub(b, a), sub(c, a))) {
                let q = Quadric::plane(nrm, -dot(nrm, a), 1.0);
                for &i in t {
                    if let Some(x) = quadric.get_mut(i as usize) {
                        x.add(&q);
                    }
                }
            }
            // Each corner with the next one round the triangle.
            for (&i, &j) in t.iter().zip(t.iter().cycle().skip(1)) {
                if let Some(list) = around.get_mut(i as usize) {
                    list.push(ti);
                }
                sides.push((i.min(j), i.max(j), ti));
            }
        }
        // Open boundaries (sides of one triangle only): a plane across each, weighted, so the
        // boundary keeps its place.
        sides.sort_unstable();
        for run in sides.chunk_by(|x, y| x.0 == y.0 && x.1 == y.1) {
            if let &[(a, b, t)] = run
                && let (Some(pa), Some(pb), Some(tri)) = (
                    pos.get(a as usize),
                    pos.get(b as usize),
                    tris.get(t as usize),
                )
            {
                let [p0, p1, p2] = tri.map(|i| pos.get(i as usize).copied().unwrap_or_default());
                let face = cross(sub(p1, p0), sub(p2, p0));
                if let Some(across) = unit(cross(sub(*pb, *pa), face)) {
                    let q = Quadric::plane(across, -dot(across, *pa), BOUNDARY_WEIGHT);
                    for i in [a, b] {
                        if let Some(x) = quadric.get_mut(i as usize) {
                            x.add(&q);
                        }
                    }
                }
            }
        }
        let live_triangles = tris.len();
        let seed: Vec<u32> = around
            .iter()
            .map(|list| list.first().copied().unwrap_or(0))
            .collect();
        let mut m = Collapser {
            alive: vec![true; n],
            stamp: vec![0; n],
            tri_alive: vec![true; tris.len()],
            // Proven: the divisor is the constant 2, not zero.
            heap: BinaryHeap::with_capacity(sides.len() / 2 + 1),
            pos,
            quadric,
            tris,
            around,
            seed,
            merged: (0..n).collect(),
            scratch: Scratch::default(),
            live_triangles,
        };
        let mut last = None;
        for &(a, b, _) in &sides {
            if last != Some((a, b)) {
                m.offer(a, b);
                last = Some((a, b));
            }
        }
        Some((m, source_vertices))
    }

    /// Where `u` and `v` would merge, and its cost.
    fn target(&self, u: u32, v: u32) -> Option<([f64; 3], f64)> {
        let (qu, qv) = (self.quadric.get(u as usize)?, self.quadric.get(v as usize)?);
        let q = qu.sum(qv);
        let (pu, pv) = (*self.pos.get(u as usize)?, *self.pos.get(v as usize)?);
        let mid = [
            (pu[0] + pv[0]) * 0.5,
            (pu[1] + pv[1]) * 0.5,
            (pu[2] + pv[2]) * 0.5,
        ];
        // The best point when it lies near the edge; else the best of its ends and middle.
        let reach = dot(sub(pu, pv), sub(pu, pv)) * 4.0;
        let best = q
            .best()
            .filter(|p| dot(sub(*p, mid), sub(*p, mid)) <= reach);
        best.into_iter()
            .chain([pu, pv, mid])
            .map(|p| (p, q.at(p)))
            .min_by(|a, b| a.1.total_cmp(&b.1))
    }

    fn offer(&mut self, u: u32, v: u32) {
        let Some((_, cost)) = self.target(u, v) else {
            return;
        };
        let stamps = (
            self.stamp.get(u as usize).copied().unwrap_or(0),
            self.stamp.get(v as usize).copied().unwrap_or(0),
        );
        self.heap.push(Candidate { cost, u, v, stamps });
    }

    /// The live vertices sharing a live triangle with `v`.
    fn neighbours(&self, v: u32, out: &mut Vec<u32>) {
        out.clear();
        out.extend(
            self.around
                .get(v as usize)
                .into_iter()
                .flatten()
                .filter(|t| self.tri_alive.get(**t as usize).copied().unwrap_or(false))
                .filter_map(|t| self.tris.get(*t as usize))
                .flat_map(|t| t.iter().copied())
                .filter(|i| *i != v),
        );
        out.sort_unstable();
        out.dedup();
    }

    fn collapse_to(&mut self, target: usize) {
        while self.live_triangles > target {
            let Some(c) = self.heap.pop() else { return };
            let current = |i: u32| self.alive.get(i as usize).copied().unwrap_or(false);
            let stamp = |i: u32| self.stamp.get(i as usize).copied().unwrap_or(u32::MAX);
            if !current(c.u) || !current(c.v) || (stamp(c.u), stamp(c.v)) != c.stamps {
                continue;
            }
            self.collapse(c.u, c.v);
        }
    }

    /// Merge `v` into `u` at their best point, unless that would fold a face over or join two
    /// sheets of the surface.
    fn collapse(&mut self, u: u32, v: u32) {
        let Some((p, _)) = self.target(u, v) else {
            return;
        };
        let live = |t: &u32| self.tri_alive.get(*t as usize).copied().unwrap_or(false);
        let mut s = std::mem::take(&mut self.scratch);
        s.clear();
        s.at_v.extend(
            self.around
                .get(v as usize)
                .into_iter()
                .flatten()
                .copied()
                .filter(live),
        );
        s.at_u.extend(
            self.around
                .get(u as usize)
                .into_iter()
                .flatten()
                .copied()
                .filter(live),
        );
        s.shared.extend(s.at_v.iter().copied().filter(|t| {
            self.tris
                .get(*t as usize)
                .is_some_and(|tri| tri.contains(&u))
        }));
        let done = self.collapse_with(u, v, p, &mut s);
        self.scratch = s;
        if done {
            self.reoffer(u);
        }
    }

    /// [`Collapser::collapse`] with its lists in `s`: whether it collapsed.
    fn collapse_with(&mut self, u: u32, v: u32, p: [f64; 3], s: &mut Scratch) -> bool {
        if s.shared.is_empty() {
            return false;
        }
        // Two sheets meeting only at these ends would be joined.
        self.neighbours(u, &mut s.nu);
        self.neighbours(v, &mut s.nv);
        let common =
            s.nu.iter()
                .filter(|x| s.nv.binary_search(x).is_ok())
                .count();
        if common > s.shared.len() {
            return false;
        }
        // No face folds over.
        for &t in s
            .at_u
            .iter()
            .chain(&s.at_v)
            .filter(|t| !s.shared.contains(t))
        {
            let Some(tri) = self.tris.get(t as usize) else {
                continue;
            };
            let corners = tri.map(|i| self.pos.get(i as usize).copied().unwrap_or_default());
            let moved = tri.map(|i| {
                if i == u || i == v {
                    p
                } else {
                    self.pos.get(i as usize).copied().unwrap_or_default()
                }
            });
            let before = cross(sub(corners[1], corners[0]), sub(corners[2], corners[0]));
            let after = cross(sub(moved[1], moved[0]), sub(moved[2], moved[0]));
            let (lb, la) = (dot(before, before).sqrt(), dot(after, after).sqrt());
            if la.partial_cmp(&0.0) != Some(Ordering::Greater)
                || (lb > 0.0 && dot(before, after) < MIN_TURN_COS * lb * la)
            {
                return false;
            }
        }
        for t in &s.shared {
            if let Some(a) = self.tri_alive.get_mut(*t as usize) {
                *a = false;
            }
            self.live_triangles = self.live_triangles.saturating_sub(1);
        }
        let mut list = self
            .around
            .get_mut(u as usize)
            .map(std::mem::take)
            .unwrap_or_default();
        let tri_alive = &self.tri_alive;
        list.retain(|t| tri_alive.get(*t as usize).copied().unwrap_or(false));
        for &t in s.at_v.iter().filter(|t| !s.shared.contains(t)) {
            if let Some(tri) = self.tris.get_mut(t as usize) {
                for i in tri.iter_mut() {
                    if *i == v {
                        *i = u;
                    }
                }
                list.push(t);
            }
        }
        if let Some(slot) = self.around.get_mut(u as usize) {
            *slot = list;
        }
        if let Some(slot) = self.around.get_mut(v as usize) {
            *slot = Vec::new();
        }
        let qv = self.quadric.get(v as usize).copied().unwrap_or_default();
        if let Some(q) = self.quadric.get_mut(u as usize) {
            q.add(&qv);
        }
        if let Some(x) = self.pos.get_mut(u as usize) {
            *x = p;
        }
        if let Some(a) = self.alive.get_mut(v as usize) {
            *a = false;
        }
        if let Some(m) = self.merged.get_mut(v as usize) {
            *m = u as usize;
        }
        for i in [u, v] {
            if let Some(stamp) = self.stamp.get_mut(i as usize) {
                *stamp = stamp.wrapping_add(1);
            }
        }
        true
    }

    /// Cost again every edge at `u` (it moved).
    fn reoffer(&mut self, u: u32) {
        let mut around = std::mem::take(&mut self.scratch.nu);
        self.neighbours(u, &mut around);
        for &w in &around {
            self.offer(u.min(w), u.max(w));
        }
        self.scratch.nu = around;
    }

    /// The mesh as it is now, and an original triangle each of its vertices came from.
    /// The mesh as it stands, with an original triangle each of its vertices came from, and
    /// where each original triangle went: its triangles around the vertex the original's first
    /// corner merged into (searches start there).
    fn level(&self) -> (Level, Vec<u32>, Fans) {
        let mut index: Vec<Option<u32>> = vec![None; self.pos.len()];
        let mut out = Level::default();
        let mut seeds = Vec::new();
        out.triangles.reserve(self.live_triangles);
        for (t, alive) in self.tris.iter().zip(&self.tri_alive) {
            if !alive {
                continue;
            }
            let mut tri = [0u32; 3];
            for (corner, &i) in tri.iter_mut().zip(t) {
                let Some(slot) = index.get_mut(i as usize) else {
                    continue;
                };
                *corner = *slot.get_or_insert_with(|| {
                    let p = self.pos.get(i as usize).copied().unwrap_or_default();
                    out.positions.push(Vec3::new(p[0], p[1], p[2]));
                    seeds.push(self.seed.get(i as usize).copied().unwrap_or(0));
                    u32::try_from(out.positions.len() - 1).unwrap_or(u32::MAX)
                });
            }
            out.triangles.push(tri);
        }
        // The triangles around each of the level's vertices, one list after another.
        let mut start = vec![0u32; out.positions.len() + 1];
        for &i in out.triangles.iter().flatten() {
            if let Some(n) = start.get_mut(i as usize + 1) {
                *n += 1;
            }
        }
        let mut sum = 0u32;
        for n in &mut start {
            sum = sum.saturating_add(*n);
            *n = sum;
        }
        let mut fill = start.clone();
        let mut around = vec![0u32; start.last().copied().unwrap_or(0) as usize];
        for (t, tri) in out.triangles.iter().enumerate() {
            for &i in tri {
                if let Some(at) = fill.get_mut(i as usize)
                    && let Some(slot) = around.get_mut(*at as usize)
                {
                    *slot = u32::try_from(t).unwrap_or(0);
                    *at += 1;
                }
            }
        }
        let mut parent = self.merged.clone();
        let vertex = self
            .tris
            .iter()
            .map(|t| {
                let survivor = root(&mut parent, t[0] as usize);
                index.get(survivor).copied().flatten().unwrap_or(u32::MAX)
            })
            .collect();
        (
            out,
            seeds,
            Fans {
                vertex,
                start,
                around,
            },
        )
    }
}

/// Two triangles whose normals turn by more than this (cosine of 35°) meet at a crease, not on a
/// curved surface: [`Level::smoothed`] keeps that edge sharp. A display mesh's neighbouring
/// facets turn by 20° at most, so a curved face stays smooth.
const CREASE_COS: f64 = 0.819_152_044_288_991_8;

/// The representative of `x`'s set in the union-find `parent` (halving the path as it goes).
fn root(parent: &mut [usize], mut x: usize) -> usize {
    while let Some(&p) = parent.get(x) {
        if p == x {
            break;
        }
        let up = parent.get(p).copied().unwrap_or(p);
        if let Some(slot) = parent.get_mut(x) {
            *slot = up;
        }
        x = up;
    }
    x
}

impl Level {
    /// This level as a mesh with a normal at each corner, for a level of a smooth mesh. At each
    /// vertex the triangles are split into smoothing fans: triangles that share an edge there
    /// and turn from each other by less than 35° belong to one fan. Every corner of a fan gets
    /// the one normal summed over the fan, so lighting is continuous across an edge that is not
    /// a crease, and a sharp edge stays sharp. A triangle with an index out of range, a point
    /// not finite or no area is left out; a small triangle with an area is kept.
    #[must_use]
    pub fn smoothed(&self) -> cad_mesh::Mesh {
        // A vector's direction, however short (the general `normalized` cuts off at 1e-9).
        let unit = |v: Vec3| {
            let length = v.dot(v).sqrt();
            (length.is_finite() && length > 0.0)
                .then(|| Vec3::new(v.x / length, v.y / length, v.z / length))
        };
        // Each triangle's corners, its area-weighted normal (twice its area long) and direction.
        let tris: Vec<Option<([Vec3; 3], Vec3, Vec3)>> = self
            .triangles
            .iter()
            .map(|t| {
                let [a, b, c] = [
                    *self.positions.get(t[0] as usize)?,
                    *self.positions.get(t[1] as usize)?,
                    *self.positions.get(t[2] as usize)?,
                ];
                let n = (b - a).cross(c - a);
                Some(([a, b, c], n, unit(n)?))
            })
            .collect();
        // The corner of triangle `i` at vertex `v` (corner `3 * i + k`) and its fan, by union-find.
        let corner = |i: usize, v: u32| {
            let t = self.triangles.get(i)?;
            Some(3 * i + t.iter().position(|x| *x == v)?)
        };
        let mut parent: Vec<usize> = (0..3 * self.triangles.len()).collect();
        let mut sides: Vec<(u32, u32, usize)> = Vec::new();
        for (i, t) in self.triangles.iter().enumerate() {
            if tris.get(i).is_some_and(Option::is_some) {
                for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                    sides.push((a.min(b), a.max(b), i));
                }
            }
        }
        sides.sort_unstable();
        for side in sides.chunk_by(|a, b| (a.0, a.1) == (b.0, b.1)) {
            // An edge more than a few triangles meet at is not a surface's: left unsmoothed.
            if side.len() > 16 {
                continue;
            }
            for (x, &(a, b, i)) in side.iter().enumerate() {
                for &(_, _, j) in side.iter().skip(x + 1) {
                    let (Some(Some((_, _, ui))), Some(Some((_, _, uj)))) =
                        (tris.get(i), tris.get(j))
                    else {
                        continue;
                    };
                    if ui.dot(*uj) < CREASE_COS {
                        continue;
                    }
                    for end in [a, b] {
                        if let (Some(p), Some(q)) = (corner(i, end), corner(j, end)) {
                            let (rp, rq) = (root(&mut parent, p), root(&mut parent, q));
                            if let Some(slot) = parent.get_mut(rp.max(rq)) {
                                *slot = rp.min(rq);
                            }
                        }
                    }
                }
            }
        }
        // One normal per fan: the sum of its triangles' area-weighted normals.
        let mut sums = vec![Vec3::new(0.0, 0.0, 0.0); parent.len()];
        for (i, tri) in tris.iter().enumerate() {
            let Some((_, n, _)) = tri else { continue };
            for k in 0..3 {
                let r = root(&mut parent, 3 * i + k);
                if let Some(sum) = sums.get_mut(r) {
                    *sum += *n;
                }
            }
        }
        // A normal along an axis is exactly along it: the viewport's studio lighting reads a
        // compass direction from what is left over, so rounding noise would shade each triangle
        // of a flat top differently.
        let clean = |n: Vec3| {
            // The cutoff: on a 10 mm cylinder's flat top the leftover was up to 3e-13, so 1e-9
            // clears it with room to spare. A real tilt that small (1e-9 radians) cannot be seen.
            let zero = |x: f64| if x.abs() < 1e-9 { 0.0 } else { x };
            Vec3::new(zero(n.x), zero(n.y), zero(n.z))
        };
        let mut out = cad_mesh::Mesh::default();
        for (i, tri) in tris.iter().enumerate() {
            let Some((points, _, own)) = tri else {
                continue;
            };
            let base = u32::try_from(out.positions.len()).unwrap_or(u32::MAX);
            for (k, point) in points.iter().enumerate() {
                let r = root(&mut parent, 3 * i + k);
                out.positions.push(*point);
                let normal = sums.get(r).and_then(|s| unit(*s)).unwrap_or(*own);
                out.normals.push(clean(normal));
            }
            out.triangles.push([base, base + 1, base + 2]);
        }
        out
    }
}

#[cfg(test)]
mod tests;
