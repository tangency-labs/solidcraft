//! Two levels of occlusion acceleration: an instance tree over projected bounds, and one
//! triangle hierarchy per shared mesh. Per-placement node bounds are small; projected
//! triangle coordinates are evaluated only in visited leaves. Covered line intervals prune
//! subsequent nodes and instances, including the entire query once coverage is complete.
use solidcraft_geom::prelude::*;
use std::collections::{BTreeMap, HashMap};
use std::mem::size_of;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use web_time::Instant;

use cad_values::{Vec2, Vec3};
use solidcraft_doc::{apply_point, apply_vector};
use solidcraft_geom::{Aabb3, Mesh};

use super::Refused;
use super::meshes::{Placement, Scene, claim, every_core, mesh_budget, transformed_bounds};
use super::progress::Stage;
use super::projection::{Drawing, Line, Origin, Owner, Part, Path, View, bounds, clip, key, merge_lines, occluded, overlap, track, xy};

const MAX_LINES: usize = 1_000_000;
const MAX_SEGMENTS: usize = 4_000_000;
const WORK: usize = 200_000_000;
/// The occlusion work each projected segment adds to [`WORK`]: a scene of many bodies makes many
/// segments, each tested against what lies in front of it (about 100 to 200 each in an assembly
/// of 2,244 bodies), so its views get the work they need, up to [`MAX_SEGMENTS`] of them.
const WORK_PER_SEGMENT: usize = 400;
/// The cosine under which a surface normal (or a facet's) counts as square to the view: well above
/// the rounding of an exactly side-on view and the lean a mesh's chord error gives a thin facet.
const EDGE_ON: f64 = 1e-3;
/// A scene whose meshes hold at most this many triangles is indexed whatever memory is free, as it
/// always was (#33179).
const ALWAYS_INDEXED: usize = 2_000_000;
/// What an index may take where the free memory can't be read.
const INDEX_BYTES: usize = 1 << 30;

/// The memory a scene's index may take while it is built: three quarters of what the computer has
/// free now, its meshes already held. The rest is for the view's projection.
fn index_budget() -> usize {
    solidcraft_kernel::available_memory_bytes().map_or(INDEX_BYTES, |free| usize::try_from(free / 4 * 3).unwrap_or(usize::MAX))
}

/// What the scenes being indexed and drawn now have taken. Several views are drawn at the same time
/// (#43319): without this each would plan with the same free memory (#33179).
#[derive(Default)]
struct Taken {
    /// Scenes being indexed or drawn.
    scenes: usize,
    /// What those being indexed may still take, in bytes.
    bytes: usize,
}

/// The memory the scenes drawn at the same time share.
#[derive(Default)]
struct Memory {
    taken: Mutex<Taken>,
    freed: Condvar,
}
static MEMORY: Memory = Memory { taken: Mutex::new(Taken { scenes: 0, bytes: 0 }), freed: Condvar::new() };

/// One scene's part of [`Memory`], given back when dropped.
struct MemoryPart<'a> {
    memory: &'a Memory,
    bytes: usize,
    /// What the scene's index may take.
    budget: usize,
    /// Whether other scenes were being indexed or drawn when this one began.
    beside: bool,
}

impl Memory {
    fn lock(&self) -> MutexGuard<'_, Taken> {
        self.taken.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn take(&self, mut taken: MutexGuard<'_, Taken>, bytes: usize, budget: usize) -> MemoryPart<'_> {
        let beside = taken.scenes > 0;
        taken.scenes += 1;
        taken.bytes = taken.bytes.saturating_add(bytes);
        MemoryPart { memory: self, bytes, budget, beside }
    }

    /// The part of a scene whose index takes `need` at most: what the others being indexed leave free.
    /// What they have taken already is counted twice, once here and once as no longer free: that can
    /// only refuse, and a scene refused beside others is tried again alone ([`Self::alone`]).
    fn share(&self, need: usize) -> MemoryPart<'_> {
        let taken = self.lock();
        let budget = index_budget().saturating_sub(taken.bytes);
        self.take(taken, need.min(budget), budget)
    }

    /// The part of a scene being drawn from its index: it asks for nothing here, but what it holds is
    /// not free for the others.
    fn drawn(&self) -> MemoryPart<'_> {
        self.take(self.lock(), 0, 0)
    }

    /// All the free memory, once no other scene is being indexed or drawn.
    fn alone(&self, progress: &Stage) -> Result<MemoryPart<'_>, Refused> {
        let mut taken = self.lock();
        while taken.scenes > 0 {
            progress.check()?;
            taken = self.freed.wait_timeout(taken, std::time::Duration::from_millis(20)).unwrap_or_else(PoisonError::into_inner).0;
        }
        let budget = index_budget();
        Ok(self.take(taken, usize::MAX, budget))
    }
}

impl MemoryPart<'_> {
    /// Whether another scene has been indexed or drawn beside this one, which can have taken the
    /// memory this one was refused.
    fn shared(&self) -> bool {
        self.beside || self.memory.lock().scenes > 1
    }
}

impl Drop for MemoryPart<'_> {
    fn drop(&mut self) {
        let mut taken = self.memory.lock();
        taken.scenes = taken.scenes.saturating_sub(1);
        taken.bytes = taken.bytes.saturating_sub(self.bytes);
        self.memory.freed.notify_all();
    }
}

/// The memory one mesh's index may take. An allocation that fails ends the program, so what a step
/// needs is asked for here first.
#[derive(Clone, Copy)]
struct Room(usize);
impl Room {
    fn check(self, bytes: usize) -> Result<(), Refused> {
        if bytes > self.0 { Err(Refused::IndexMemory(bytes.div_ceil(1 << 20))) } else { Ok(()) }
    }
}

/// An empty list with room for exactly `n`: a refusal, not a crash, where the computer has none.
fn list<T>(n: usize) -> Result<Vec<T>, Refused> {
    let mut list = Vec::new();
    list.try_reserve_exact(n).map_err(|_| Refused::IndexMemory(n.saturating_mul(size_of::<T>()).div_ceil(1 << 20)))?;
    Ok(list)
}

fn parallel<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> Result<R, Refused> + Sync) -> Result<Vec<R>, Refused> {
    solidcraft_kernel::map_on_threads(items, every_core(), f).into_iter().map(|r| r.ok_or("export worker failed")?).collect()
}

struct Node {
    bounds: Aabb3,
    start: usize,
    end: usize,
    children: Option<(usize, usize)>,
}
struct Bvh {
    nodes: Vec<Node>,
    ids: Vec<usize>,
}
impl Bvh {
    fn new(boxes: &[Aabb3], flat: bool) -> Self {
        let mut tree = Self { nodes: Vec::with_capacity(Self::nodes_of(boxes.len())), ids: (0..boxes.len()).collect() };
        if !boxes.is_empty() {
            tree.build(boxes, 0, boxes.len(), flat);
        }
        tree
    }
    /// How many nodes the tree of `n` boxes has.
    fn nodes_of(n: usize) -> usize {
        if n > 8 { 1 + Self::nodes_of(n / 2) + Self::nodes_of(n - n / 2) } else { n.min(1) }
    }
    /// The heap the tree of `n` boxes holds.
    fn bytes_of(n: usize) -> usize {
        Self::nodes_of(n).saturating_mul(size_of::<Node>()).saturating_add(n.saturating_mul(size_of::<usize>()))
    }
    fn build(&mut self, boxes: &[Aabb3], start: usize, end: usize, flat: bool) -> usize {
        let b = self.ids.get(start..end).into_iter().flatten().filter_map(|i| boxes.get(*i)).fold(Aabb3::EMPTY, |b, t| b.union(t));
        let index = self.nodes.len();
        self.nodes.push(Node { bounds: b, start, end, children: None });
        if end - start > 8 {
            let size = b.size();
            let axis = if !flat && size.z > size.x.max(size.y) {
                2
            } else if size.x > size.y {
                0
            } else {
                1
            };
            let value = |i: &usize| {
                boxes.get(*i).map(|b| b.center()).map_or(0., |p| match axis {
                    0 => p.x,
                    1 => p.y,
                    _ => p.z,
                })
            };
            let mid = start + (end - start) / 2;
            if let Some(ids) = self.ids.get_mut(start..end) {
                ids.select_nth_unstable_by(mid - start, |a, b| value(a).total_cmp(&value(b)).then_with(|| a.cmp(b)));
            }
            let left = self.build(boxes, start, mid, flat);
            let right = self.build(boxes, mid, end, flat);
            if let Some(node) = self.nodes.get_mut(index) {
                node.children = Some((left, right));
            }
        }
        index
    }
}

struct Edge {
    vertices: [u32; 2],
    start: usize,
    end: usize,
}
/// One side of a triangle while its edges are found: its welded ends (`key`, indices into the weld's
/// points, lower point first), its own vertices in that order and its triangle. 20 bytes a side, so a
/// mesh's sides take 60 bytes a triangle while they are sorted (#33179).
struct Side {
    key: [u32; 2],
    vertices: [u32; 2],
    triangle: u32,
}
struct Shared {
    mesh: Arc<Mesh>,
    tree: Bvh,
    edges: Vec<Edge>,
    /// Each edge's triangles, `edges` holding the ranges.
    incident: Vec<u32>,
}
impl Shared {
    /// The heap it holds: its mesh's buffers, its tree and its edges' triangles.
    fn heap_bytes(&self) -> usize {
        super::meshes::kept_buffer_bytes(&self.mesh) + self.index_bytes()
    }

    /// The heap it holds beside its mesh's.
    fn index_bytes(&self) -> usize {
        self.tree.nodes.capacity() * size_of::<Node>()
            + self.tree.ids.capacity() * size_of::<usize>()
            + self.edges.capacity() * size_of::<Edge>()
            + self.incident.capacity() * size_of::<u32>()
    }

    /// The most memory making it of `mesh` takes at once, `cells` being the welded points there is
    /// room for: the points, the sides and the tree, with either the triangles' boxes or the edges
    /// and their triangles (at most one edge for each side).
    fn sorting_bytes(mesh: &Mesh, cells: usize) -> usize {
        let triangles = mesh.triangle_count();
        let sides = triangles.saturating_mul(3);
        let edges = sides.saturating_mul(size_of::<Edge>() + size_of::<u32>());
        [
            mesh.positions.len().saturating_mul(size_of::<u32>()),
            cells.saturating_mul(size_of::<[i64; 3]>()),
            sides.saturating_mul(size_of::<Side>()),
            Bvh::bytes_of(triangles),
            edges.max(triangles.saturating_mul(size_of::<Aabb3>())),
        ]
        .into_iter()
        .fold(0, usize::saturating_add)
    }

    /// The most memory making it of `mesh` can take, were no two of its positions the same point.
    fn most_bytes(mesh: &Mesh) -> usize {
        let positions = mesh.positions.len();
        welding_bytes(positions, positions, positions).max(Self::sorting_bytes(mesh, table_points(positions)))
    }

    fn new(mesh: &Arc<Mesh>, eps: f64, room: Room, progress: &Stage) -> Result<Self, Refused> {
        // Refused before any work where even one point for all positions would not do.
        room.check(Self::sorting_bytes(mesh, 0))?;
        let Welded { cells, points: welded } = weld(&mesh.positions, eps, room, progress)?;
        room.check(Self::sorting_bytes(mesh, cells.capacity()))?;
        let cell = |k: u32| cells.get(k as usize).copied().unwrap_or([i64::MAX; 3]);
        let mut boxes = list(mesh.triangles.len())?;
        let mut sides = list(mesh.triangle_count().saturating_mul(3))?;
        for (i, indices) in mesh.triangles.iter().enumerate() {
            if i.is_multiple_of(1024) {
                progress.check()?;
            }
            let points = mesh.tri(indices).ok_or("invalid export triangle")?;
            if points.iter().any(|p| !p.is_finite()) {
                return Err(Refused::Invalid("the model contains invalid coordinates"));
            }
            boxes.push(bounds(points));
            let triangle = u32::try_from(i).map_err(|_| Refused::Invalid("too many export triangles"))?;
            for (a, b) in [(0, 1), (1, 2), (2, 0)] {
                let (Some(ia), Some(ib)) = (indices.get(a), indices.get(b)) else {
                    return Err(Refused::Invalid("invalid export edge"));
                };
                let (Some(ka), Some(kb)) = (welded.get(*ia as usize).copied(), welded.get(*ib as usize).copied()) else {
                    return Err(Refused::Invalid("invalid export edge"));
                };
                if ka == kb {
                    continue;
                }
                let (key, vertices) = if cell(ka) < cell(kb) { ([ka, kb], [*ia, *ib]) } else { ([kb, ka], [*ib, *ia]) };
                sides.push(Side { key, vertices, triangle });
            }
        }
        let tree = Bvh::new(&boxes, false);
        drop(boxes);
        // In the order of the ends' rounding cells, as when the sides held the cells themselves.
        let order = |side: &Side| (cell(side.key[0]), cell(side.key[1]), side.triangle);
        sides.sort_unstable_by(|a, b| if a.key == b.key { a.triangle.cmp(&b.triangle) } else { order(a).cmp(&order(b)) });
        let ends = sides.windows(2).filter(|pair| matches!(pair, [a, b] if a.key != b.key)).count();
        let mut edges: Vec<Edge> = list(ends + 1)?;
        let mut incident = list(sides.len())?;
        let mut previous = None;
        for side in sides {
            if previous != Some(side.key) {
                edges.push(Edge { vertices: side.vertices, start: incident.len(), end: incident.len() });
                previous = Some(side.key);
            }
            incident.push(side.triangle);
            if let Some(e) = edges.last_mut() {
                e.end = incident.len();
            }
        }
        Ok(Self { mesh: mesh.clone(), tree, edges, incident })
    }
}

/// A mesh's positions welded: the rounding cell of each welded point, and each position's point.
struct Welded {
    cells: Vec<[i64; 3]>,
    points: Vec<u32>,
}

/// The slots of a standard hash table with room for `points`: a power of two, eight or
/// more, at most seven in eight of them taken.
fn table_slots(points: usize) -> usize {
    points.saturating_mul(8).div_ceil(7).checked_next_power_of_two().unwrap_or(usize::MAX).max(8)
}

/// The points such a table then has room for.
fn table_points(points: usize) -> usize {
    (table_slots(points) / 8).saturating_mul(7).max(points)
}

/// The memory [`weld`] holds while its table for `from` points grows to hold `to`: both tables, both
/// lists of cells, and each position's point. A slot of the table has a byte beside it.
fn welding_bytes(positions: usize, from: usize, to: usize) -> usize {
    let table = |points: usize| table_slots(points).saturating_mul(size_of::<([i64; 3], (Vec3, u32))>() + 1);
    let cells = table_points(from).saturating_add(table_points(to)).saturating_mul(size_of::<[i64; 3]>());
    [table(from), table(to), cells, positions.saturating_mul(size_of::<u32>())].into_iter().fold(0, usize::saturating_add)
}

/// How many of the first meshes, of the memory `needs` each, are indexed together in `left`: as many
/// as fit, and one at least.
fn together(needs: impl Iterator<Item = usize>, left: usize) -> usize {
    let mut sum = 0usize;
    let fit = needs.take_while(|need| {
        sum = sum.saturating_add(*need);
        sum <= left
    });
    fit.count().max(1)
}

/// Each position's welded point. Positions within `eps` of one another are one point: a position
/// takes the point of the first one near it, in its own rounding cell or a neighbouring one, so two
/// copies of a vertex either side of a cell boundary still meet.
///
/// The table starts with room for one point in six positions, what a closed mesh whose triangles
/// each hold their own corners (an STL's) welds to, and doubles from there, within `room` (#33179).
fn weld(positions: &[Vec3], eps: f64, room: Room, progress: &Stage) -> Result<Welded, Refused> {
    let mut first: HashMap<[i64; 3], (Vec3, u32)> = HashMap::new();
    // Each welded point's rounding cell.
    let mut found = Vec::new();
    let grow = |first: &mut HashMap<[i64; 3], (Vec3, u32)>, found: &mut Vec<[i64; 3]>, points: usize| {
        let bytes = welding_bytes(positions.len(), first.capacity(), points);
        room.check(bytes)?;
        let none = |_| Refused::IndexMemory(bytes.div_ceil(1 << 20));
        first.try_reserve(points.saturating_sub(first.len())).map_err(none)?;
        // Every point the table has room for, or the list would grow by itself, uncounted.
        found.try_reserve_exact(first.capacity().saturating_sub(found.len())).map_err(none)
    };
    grow(&mut first, &mut found, (positions.len() / 6 + 1).min(positions.len()))?;
    let mut keys = list(positions.len())?;
    for (i, p) in positions.iter().enumerate() {
        if i.is_multiple_of(1 << 16) {
            progress.check()?;
        }
        let own = key(*p, eps);
        let mut cells = (-1..=1i64).flat_map(|x| (-1..=1i64).flat_map(move |y| (-1..=1i64).map(move |z| (x, y, z))));
        let near = if first.contains_key(&own) {
            Some(own)
        } else {
            cells.find_map(|(x, y, z)| {
                let cell = [own[0].saturating_add(x), own[1].saturating_add(y), own[2].saturating_add(z)];
                first.get(&cell).is_some_and(|(q, _)| q.dist(*p) <= eps).then_some(cell)
            })
        };
        let point = match near.and_then(|cell| first.get(&cell)) {
            Some((_, point)) => *point,
            None => {
                let point = u32::try_from(found.len()).map_err(|_| Refused::Invalid("too many export positions"))?;
                if first.len() == first.capacity() {
                    let points = first.capacity().saturating_mul(2).min(positions.len());
                    grow(&mut first, &mut found, points)?;
                }
                first.insert(own, (*p, point));
                found.push(own);
                point
            }
        };
        keys.push(point);
    }
    Ok(Welded { cells: found, points: keys })
}

/// A placed triangle in the view.
fn triangle(view: &View, shared: &Shared, placed: &Placement, id: usize) -> Result<[Vec3; 3], Refused> {
    let indices = shared.mesh.triangles.get(id).ok_or("invalid export triangle")?;
    let [a, b, c] = shared.mesh.tri(indices).ok_or("invalid export triangle")?;
    Ok([
        view.project(apply_point(&placed.transform, a))?,
        view.project(apply_point(&placed.transform, b))?,
        view.project(apply_point(&placed.transform, c))?,
    ])
}

/// Which way a placed triangle faces the view.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Facing {
    Front,
    Back,
    /// On a surface seen exactly side on, where the sign of the projected area says nothing
    /// about which side of the surface faces the eye.
    EdgeOn,
}
impl Facing {
    /// Triangle `id` of `placed`, `p` being its corners in the view (`View::project`).
    fn of(view: &View, shared: &Shared, placed: &Placement, id: usize, p: [Vec3; 3]) -> Self {
        // A positive projective scale preserves the projected winding. A facet seen edge on, its
        // normal at most `EDGE_ON` (cosine) toward the view, faces neither way whatever sign the
        // mesh's own error gives it. So does one whose surface is edge on at each corner: a thin
        // triangle's facet leans by the mesh's chord error over its own width, which can be far
        // past that.
        let n = (p[1] - p[0]).cross(p[2] - p[0]);
        if n.z.abs() <= EDGE_ON * n.len() || edge_on(view, shared, placed, id) {
            Self::EdgeOn
        } else if n.z > 0. {
            Self::Front
        } else {
            Self::Back
        }
    }
}

/// Whether the surface under triangle `id` is seen exactly side on: the surface normal at each
/// of its corners is square to the view. Such a triangle's facet can still tilt either way (a
/// surface swept along the view, like a bend seen along its axis, is meshed with triangles whose
/// corners lie at different points of its curve), so its winding is no guide to a silhouette.
fn edge_on(view: &View, shared: &Shared, placed: &Placement, id: usize) -> bool {
    let mesh = &shared.mesh;
    mesh.triangles.get(id).is_some_and(|t| {
        t.iter().all(|i| {
            let (Some(p), Some(n)) = (mesh.positions.get(*i as usize), mesh.normals.get(*i as usize)) else { return false };
            let n = apply_vector(&placed.transform, *n);
            let toward = view.toward(apply_point(&placed.transform, *p));
            let scale = n.len() * toward.len();
            scale > 0. && n.dot(toward).abs() <= EDGE_ON * scale
        })
    })
}

struct Projected {
    nodes: Vec<Aabb3>,
    segments: Vec<(Vec3, Vec3, Option<Owner>)>,
}
impl Projected {
    /// Placement `index`'s triangle tree bounds and line segments in `view`, each segment with its
    /// owner when the scene keeps sources.
    fn new(
        shared: &Shared,
        placed: &Placement,
        index: Option<u32>,
        view: &View,
        eps: f64,
        segments: &AtomicUsize,
        progress: &Stage,
    ) -> Result<Self, Refused> {
        let mut nodes = vec![Aabb3::EMPTY; shared.tree.nodes.len()];
        // Exact projected leaf bounds avoid false near-eye errors from empty corners of a
        // rotated model-space box. Interior bounds are just unions of the child bounds.
        let mut facing = vec![Facing::EdgeOn; shared.mesh.triangles.len()];
        for (i, node) in shared.tree.nodes.iter().enumerate().rev() {
            if i.is_multiple_of(1024) {
                progress.check()?;
            }
            let mut b = Aabb3::EMPTY;
            if let Some((left, right)) = node.children {
                b = nodes.get(left).ok_or("invalid export tree")?.union(nodes.get(right).ok_or("invalid export tree")?);
            } else {
                for id in shared.tree.ids.get(node.start..node.end).ok_or("invalid export tree")? {
                    let p = triangle(view, shared, placed, *id)?;
                    b = b.union(&bounds(p));
                    if let Some(f) = facing.get_mut(*id) {
                        *f = Facing::of(view, shared, placed, *id, p);
                    }
                }
            }
            if let Some(slot) = nodes.get_mut(i) {
                *slot = b;
            }
        }
        let mut result = Vec::new();
        let mut add = |a: Vec3, b: Vec3, origin: Origin| -> Result<(), Refused> {
            let (a, b) = (view.project(apply_point(&placed.transform, a))?, view.project(apply_point(&placed.transform, b))?);
            if xy(a).dist(xy(b)) > eps {
                if !claim(segments, 1, MAX_SEGMENTS) {
                    return Err(Refused::Work);
                }
                result.push((a, b, index.map(|placement| Owner { placement, origin })));
            }
            Ok(())
        };
        for (i, edge) in shared.mesh.edges.iter().enumerate() {
            if !placed.visibility.get(i).copied().unwrap_or(false) {
                continue;
            }
            let origin = Origin::Edge(u32::try_from(i).map_err(|_| Refused::Work)?);
            for w in edge.windows(2) {
                let &[a, b] = w else { continue };
                let Some(kept) = placed.edge_clips.get(&i) else {
                    add(a, b, origin)?;
                    continue;
                };
                let height = |point: Vec3| (point - kept.origin).dot(kept.axis);
                let (s, t) = (height(a), height(b));
                let first = kept.kept.partition_point(|span| span[1] < s.min(t));
                for &[lo, hi] in kept.kept.iter().skip(first).take_while(|span| span[0] <= s.max(t)) {
                    let (mut start, mut end) = (0.0, 1.0);
                    if clip(&mut start, &mut end, s - lo, t - lo) && clip(&mut start, &mut end, hi - s, hi - t) {
                        add(a + (b - a) * start, a + (b - a) * end, origin)?;
                    }
                }
            }
        }
        for edge in &shared.edges {
            let mut front = false;
            let mut other = false;
            // The face of a triangle that faces the view names the silhouette (the first one's).
            let mut named = None;
            for &id in shared.incident.get(edge.start..edge.end).ok_or("invalid export adjacency")? {
                let id = id as usize;
                if facing.get(id).copied().ok_or("invalid export adjacency")? == Facing::Front {
                    front = true;
                    named = named.or(Some(id));
                } else {
                    other = true;
                }
            }
            // The outline of the front-facing surface: where a front triangle meets a back or an
            // edge-on one. Edges inside a surface seen edge-on are not silhouettes; each one
            // projects onto the outline its boundary edges already draw (#16814). A side between two faces whose edges are all drawn lies on one of them: the line is that
            // edge's, drawn from its own curve.
            let face = |t: &u32| shared.mesh.tri_face.get(*t as usize).copied();
            let on_drawn_edge = match shared.incident.get(edge.start..edge.end) {
                Some([s, t]) => face(s).zip(face(t)).is_some_and(|(f, g)| f != g && placed.joins.binary_search(&[f.min(g), f.max(g)]).is_ok()),
                _ => false,
            };
            if ((front && other) || edge.end - edge.start == 1) && !on_drawn_edge {
                let a = shared.mesh.positions.get(edge.vertices[0] as usize).ok_or("invalid silhouette")?;
                let b = shared.mesh.positions.get(edge.vertices[1] as usize).ok_or("invalid silhouette")?;
                let triangle = named.or_else(|| shared.incident.get(edge.start).map(|t| *t as usize));
                let face = triangle.and_then(|t| shared.mesh.tri_face.get(t)).copied().unwrap_or(0);
                let origin = Origin::Silhouette(face);
                if placed.silhouette_clips.is_empty() {
                    add(*a, *b, origin)?;
                } else {
                    let ranges = placed.silhouette_clips.iter().fold(vec![[0.0, 1.0]], |ranges, clip| clip.remaining(*a, *b, ranges));
                    for [lo, hi] in ranges {
                        add(*a + (*b - *a) * lo, *a + (*b - *a) * hi, origin)?;
                    }
                }
            }
        }
        Ok(Self { nodes, segments: result })
    }
}

/// A sorted union, updated as occluders are found. A node's line interval already covered by
/// nearer triangles cannot change the result and is skipped before visiting its children.
#[derive(Default)]
struct Coverage {
    spans: Vec<(f64, f64)>,
}
impl Coverage {
    fn contains(&self, lo: f64, hi: f64) -> bool {
        self.spans.iter().any(|(a, b)| *a <= lo && *b >= hi)
    }
    fn add(&mut self, mut lo: f64, mut hi: f64) -> Result<(), Refused> {
        let first = self.spans.partition_point(|(_, b)| *b + 1e-9 < lo);
        let mut end = first;
        while let Some((a, b)) = self.spans.get(end) {
            if *a > hi + 1e-9 {
                break;
            }
            lo = lo.min(*a);
            hi = hi.max(*b);
            end += 1;
        }
        if first == end && self.spans.len() >= MAX_LINES / 2 {
            return Err(Refused::Work);
        }
        self.spans.splice(first..end, [(lo, hi)]);
        Ok(())
    }
}

fn rectangle(a: Vec3, b: Vec3, box_: &Aabb3) -> Option<(f64, f64)> {
    let (mut lo, mut hi) = (0., 1.);
    for (v0, v1) in [
        (a.x - box_.min.x, b.x - box_.min.x),
        (box_.max.x - a.x, box_.max.x - b.x),
        (a.y - box_.min.y, b.y - box_.min.y),
        (box_.max.y - a.y, box_.max.y - b.y),
    ] {
        if !clip(&mut lo, &mut hi, v0, v1) {
            return None;
        }
    }
    Some((lo, hi))
}

struct Budget<'a> {
    global: &'a AtomicUsize,
    progress: &'a Stage,
    local: usize,
    spent: usize,
}
impl<'a> Budget<'a> {
    fn new(global: &'a AtomicUsize, progress: &'a Stage) -> Self {
        Self { global, progress, local: 0, spent: 0 }
    }
    fn spend(&mut self) -> Result<(), Refused> {
        if self.local == 0 {
            self.progress.check()?;
            let mut old = self.global.load(Ordering::Relaxed);
            loop {
                let granted = old.min(4096);
                if granted == 0 {
                    return Err(Refused::Work);
                }
                match self.global.compare_exchange_weak(old, old - granted, Ordering::Relaxed, Ordering::Relaxed) {
                    Ok(_) => {
                        self.local = granted;
                        break;
                    }
                    Err(current) => old = current,
                }
            }
        }
        self.local -= 1;
        self.spent += 1;
        Ok(())
    }
}

// Reservations are shared by body chunks and sketch runs. Only completed tests count.
// A chunk can end with up to 4095 tests still reserved, even on the early return paths.
impl Drop for Budget<'_> {
    fn drop(&mut self) {
        if self.local != 0 {
            self.global.fetch_add(self.local, Ordering::Relaxed);
        }
    }
}

struct Query<'a, 'b> {
    shared: &'a [Arc<Shared>],
    scene: &'a Scene,
    projected: &'a [Projected],
    instances: &'a Bvh,
    view: &'a View,
    depth_eps: f64,
    a: Vec3,
    b: Vec3,
    bounds: Aabb3,
    /// This line is the model's, in a scene where reference parts don't cover it.
    sees_through_reference: bool,
    /// Only bodies whose lines are drawn cover it here ([`Placement::edgeless`]).
    sees_through_left_out: bool,
    covered: Coverage,
    budget: &'b mut Budget<'a>,
}
impl Query<'_, '_> {
    fn relevant(&self, b: &Aabb3) -> bool {
        if b.max.z <= self.a.z.min(self.b.z) + self.depth_eps || !overlap(b, &self.bounds) {
            return false;
        }
        rectangle(self.a, self.b, b).is_some_and(|(lo, hi)| !self.covered.contains(lo, hi))
    }
    fn instance_node(&mut self, index: usize) -> Result<(), Refused> {
        self.budget.spend()?;
        let node = self.instances.nodes.get(index).ok_or("invalid instance tree")?;
        if !self.relevant(&node.bounds) {
            return Ok(());
        }
        if let Some((left, right)) = node.children {
            let depth = |i: usize| self.instances.nodes.get(i).map_or(f64::NEG_INFINITY, |n| n.bounds.max.z);
            let (near, far) = if depth(left) >= depth(right) { (left, right) } else { (right, left) };
            self.instance_node(near)?;
            if !self.covered.contains(0., 1.) {
                self.instance_node(far)?;
            }
        } else {
            for id in self.instances.ids.get(node.start..node.end).ok_or("invalid instance tree")? {
                let through = |p: &Placement| self.sees_through_reference && p.reference || self.sees_through_left_out && p.edgeless;
                if self.scene.placements.get(*id).is_some_and(through) {
                    continue;
                }
                self.mesh_node(*id, 0)?;
                if self.covered.contains(0., 1.) {
                    break;
                }
            }
        }
        Ok(())
    }
    fn mesh_node(&mut self, instance: usize, index: usize) -> Result<(), Refused> {
        self.budget.spend()?;
        let placed = self.scene.placements.get(instance).ok_or("invalid instance")?;
        let shared = self.shared.get(placed.mesh).ok_or("invalid shared geometry")?;
        let projected = self.projected.get(instance).ok_or("invalid instance bounds")?;
        let b = projected.nodes.get(index).ok_or("invalid mesh tree")?;
        if !self.relevant(b) {
            return Ok(());
        }
        let node = shared.tree.nodes.get(index).ok_or("invalid mesh tree")?;
        if let Some((left, right)) = node.children {
            let depth = |i: usize| projected.nodes.get(i).map_or(f64::NEG_INFINITY, |b| b.max.z);
            let (near, far) = if depth(left) >= depth(right) { (left, right) } else { (right, left) };
            self.mesh_node(instance, near)?;
            if !self.covered.contains(0., 1.) {
                self.mesh_node(instance, far)?;
            }
        } else {
            for id in shared.tree.ids.get(node.start..node.end).ok_or("invalid mesh tree")? {
                self.budget.spend()?;
                let points = triangle(self.view, shared, placed, *id)?;
                if let Some((lo, hi)) = occluded(self.a, self.b, points, self.depth_eps) {
                    self.covered.add(lo, hi)?;
                    if self.covered.contains(0., 1.) {
                        break;
                    }
                }
            }
        }
        Ok(())
    }
}

/// Whether `owner` is a reference part of `scene`.
fn is_reference(scene: &Scene, owner: Owner) -> bool {
    scene.placements.get(owner.placement as usize).is_some_and(|p| p.reference)
}

/// What finds a scene's lines whatever the view: its merge tolerance, and each mesh welded, with
/// its triangles' tree and its edges' triangles. Views of one scene share it ([`drawing_from`]).
pub(crate) struct Index {
    eps: f64,
    shared: Vec<Arc<Shared>>,
}

/// What the last [`index_kept`] made of each mesh, at its merge tolerance: the next index of a scene
/// holding a mesh with the same contents at the same tolerance takes it as it is, so after a design
/// change only the meshes it changed are welded and sorted again. Meshes are matched by their
/// contents, compared whole ([`same_mesh`]). Kept only while the scene's meshes hold at most
/// [`KEPT_INDEX_BYTES`].
#[derive(Default)]
pub(crate) struct KeptIndex {
    kept: Vec<(u64, Arc<Shared>)>,
}

/// The mesh buffers an index is kept for at most ([`KeptIndex`]).
const KEPT_INDEX_BYTES: usize = 256 << 20;

/// Whether `a` and `b` hold the same mesh: every buffer an index reads, or a scene's lines do,
/// equal element for element. Nothing is measured.
fn same_mesh(a: &Mesh, b: &Mesh) -> bool {
    let Mesh { positions: p0, normals: n0, triangles: t0, tri_face: f0, edges: e0, edge_faces: a0, .. } = a;
    let Mesh { positions: p1, normals: n1, triangles: t1, tri_face: f1, edges: e1, edge_faces: a1, .. } = b;
    p0.len() == p1.len() && t0.len() == t1.len() && t0 == t1 && p0 == p1 && n0 == n1 && f0 == f1 && e0 == e1 && a0 == a1
}

impl KeptIndex {
    /// The heap what is kept holds: each mesh's buffers and what was built on them.
    pub(crate) fn bytes(&self) -> usize {
        self.kept.iter().map(|(_, shared)| shared.heap_bytes()).fold(0, usize::saturating_add)
    }

    /// Lets go of what was made of the first meshes until what is kept holds at most `most` bytes.
    pub(crate) fn trim(&mut self, most: usize) {
        let mut bytes = self.bytes();
        let mut first = 0;
        while bytes > most
            && let Some((_, old)) = self.kept.get(first)
        {
            bytes = bytes.saturating_sub(old.heap_bytes());
            first += 1;
        }
        self.kept.drain(..first);
    }

    /// What was made of a mesh the same as `mesh` at `eps`.
    fn find(&self, mesh: &Mesh, eps: f64) -> Option<Arc<Shared>> {
        self.kept.iter().find(|(at, kept)| *at == eps.to_bits() && same_mesh(&kept.mesh, mesh)).map(|(_, kept)| kept.clone())
    }
}

/// The lines of `scene`'s placed meshes and of the `sketch` runs, seen from `view`.
pub(crate) fn drawing(scene: &Scene, sketch: &[Part], view: &View) -> Result<Drawing, Refused> {
    let start = Instant::now();
    let index = index(scene, sketch)?;
    let indexed_ms = start.elapsed().as_secs_f64() * 1000.;
    let (mut drawing, _) = drawing_from(scene, &index, sketch, view, true, false)?;
    drawing.projection_ms += indexed_ms;
    Ok(drawing)
}

/// The [`Index`] of `scene` drawn with the `sketch` runs.
pub(crate) fn index(scene: &Scene, sketch: &[Part]) -> Result<Index, Refused> {
    index_kept(scene, sketch, &mut KeptIndex::default())
}

/// [`index`], taking what `kept` holds of a mesh the same as one of the scene's, and keeping what it
/// made there in place of the rest.
pub(crate) fn index_kept(scene: &Scene, sketch: &[Part], kept: &mut KeptIndex) -> Result<Index, Refused> {
    index_limited(scene, sketch, kept, ALWAYS_INDEXED)
}

/// [`index_kept`], refusing no scene of at most `always` triangles for the memory its index takes.
fn index_limited(scene: &Scene, sketch: &[Part], kept: &mut KeptIndex, always: usize) -> Result<Index, Refused> {
    index_within(scene, sketch, kept, always, &MEMORY)
}

/// [`index_limited`], sharing `memory` with the other scenes drawn at the same time. A scene refused
/// for its memory beside others waits for them and is tried once more alone.
fn index_within(scene: &Scene, sketch: &[Part], kept: &mut KeptIndex, always: usize, memory: &Memory) -> Result<Index, Refused> {
    let scale = scene
        .placements
        .iter()
        .filter_map(|p| scene.meshes.get(p.mesh).map(|m| transformed_bounds(m, &p.transform)))
        .chain(sketch.iter().map(|p| bounds(p.points.iter().copied())))
        .fold(Aabb3::EMPTY, |b, p| b.union(&p))
        .diagonal()
        .max(1.);
    if !scale.is_finite() {
        return Err(Refused::Invalid("the model contains invalid coordinates"));
    }
    let eps = scale * 1e-8;
    // No count of triangles refuses a view (#33179): the memory its index needs does. Meshes are
    // indexed side by side as far as they are sure to fit together, and one that may not fit on
    // its own is indexed alone, each step refused once it needs more than is left.
    let triangles = scene.meshes.iter().map(|m| m.triangle_count()).fold(0usize, usize::saturating_add);
    let progress = Stage::new("dxf_index", scene.meshes.len());
    // The indexes the last draw left are already gone from the free memory: they take no room.
    let last: &KeptIndex = kept;
    let found = parallel(&scene.meshes, |m| {
        let found = last.find(m, eps);
        progress.advance(usize::from(found.is_some()))?;
        Ok(found)
    })?;
    let fill = |mut shared: Vec<Option<Arc<Shared>>>, budget: usize| -> Result<Vec<Arc<Shared>>, Refused> {
        let mut held = 0usize;
        loop {
            let missing: Vec<(usize, &Arc<Mesh>)> =
                shared.iter().zip(&scene.meshes).enumerate().filter(|(_, (s, _))| s.is_none()).map(|(i, (_, m))| (i, m)).collect();
            if missing.is_empty() {
                break;
            }
            let left = budget.saturating_sub(held);
            let room = Room(if triangles <= always { usize::MAX } else { left });
            let count = together(missing.iter().map(|(_, m)| Shared::most_bytes(m)), left);
            let made = parallel(missing.get(..count).unwrap_or(&missing), |(i, m)| {
                progress.check()?;
                let made = Arc::new(Shared::new(m, eps, room, &progress)?);
                progress.advance(1)?;
                Ok((*i, made))
            })?;
            for (i, made) in made {
                held = held.saturating_add(made.index_bytes());
                if let Some(slot) = shared.get_mut(i) {
                    *slot = Some(made);
                }
            }
        }
        Ok(shared.into_iter().flatten().collect())
    };
    let need = found.iter().zip(&scene.meshes).filter(|(s, _)| s.is_none()).map(|(_, m)| Shared::most_bytes(m)).fold(0, usize::saturating_add);
    let part = memory.share(need);
    let shared = match fill(found.clone(), part.budget) {
        Err(Refused::IndexMemory(_)) if part.shared() => {
            drop(part);
            let part = memory.alone(&progress)?;
            fill(found, part.budget)?
        }
        made => made?,
    };
    // Each placement's projected tree bounds: half what the meshes may take ([`mesh_budget`]).
    let nodes_bytes = mesh_budget() / 2;
    let count = scene.placements.iter().try_fold(0usize, |n, p| n.checked_add(shared.get(p.mesh)?.tree.nodes.len()));
    if count.is_none_or(|n| n > nodes_bytes / std::mem::size_of::<Aabb3>()) {
        return Err(Refused::ViewNodes(nodes_bytes >> 20));
    }
    let bytes = scene.meshes.iter().map(|m| super::meshes::kept_buffer_bytes(m)).fold(0usize, usize::saturating_add);
    kept.kept = if bytes <= KEPT_INDEX_BYTES { shared.iter().map(|s| (eps.to_bits(), s.clone())).collect() } else { Vec::new() };
    Ok(Index { eps, shared })
}

/// Stretches of straight lines in the view, by the line each lies on ([`track`]): on one line in order
/// along it, those that meet joined.
#[derive(Default)]
struct Stretches(BTreeMap<[i64; 3], Vec<(f64, f64)>>);

impl Stretches {
    fn new(lines: impl Iterator<Item = (Vec2, Vec2)>, eps: f64) -> Self {
        let mut on: BTreeMap<[i64; 3], Vec<(f64, f64)>> = BTreeMap::new();
        for (a, b) in lines {
            let (line, from, to) = along(a, b, eps);
            on.entry(line).or_default().push((from, to));
        }
        for stretches in on.values_mut() {
            stretches.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
            stretches.dedup_by(|next, last| {
                let joined = next.0 <= last.1;
                if joined {
                    last.1 = last.1.max(next.1);
                }
                joined
            });
        }
        Self(on)
    }

    /// Whether more than `eps` of the line from `a` to `b` lies on one of them.
    fn meet(&self, a: Vec2, b: Vec2, eps: f64) -> bool {
        let (line, from, to) = along(a, b, eps);
        let Some(stretches) = self.0.get(&line) else { return false };
        let next = stretches.partition_point(|(_, end)| *end <= from + eps);
        stretches.get(next).is_some_and(|(start, _)| *start < to - eps)
    }
}

/// The straight line `a` to `b` lies on, and where along it the two lie: by the axis it runs along more.
fn along(a: Vec2, b: Vec2, eps: f64) -> ([i64; 3], f64, f64) {
    let (line, dir) = track(a, b, eps);
    let (p, q) = if dir.x.abs() > dir.y.abs() { (a.x, b.x) } else { (a.y, b.y) };
    (line, p.min(q), p.max(q))
}

/// A sheet can reuse the stretches before the merge when it switches hidden lines.
/// A hidden stretch can change where the merge splits a visible one and which owners
/// it counts as covered. Filter before merging, in the original order, on every switch.
pub(crate) struct Intervals {
    lines: Vec<Line>,
    segments: usize,
    eps: f64,
}

impl Intervals {
    pub(crate) fn bytes(&self) -> usize {
        self.lines.capacity().saturating_mul(size_of::<Line>())
    }

    pub(crate) fn replay(&self, hidden: bool) -> Result<Drawing, Refused> {
        let start = Instant::now();
        let progress = Stage::new("dxf_occlusion", self.segments);
        progress.check()?;
        let lines = merge_lines(self.lines.iter().filter(|line| hidden || !line.hidden).cloned(), self.eps, |_| false);
        progress.advance(self.segments)?;
        Ok(Drawing {
            lines,
            work: 0,
            segments: self.segments,
            projection_ms: 0.,
            occlusion_ms: start.elapsed().as_secs_f64() * 1000.,
            sketch: Vec::new(),
            eps: self.eps,
        })
    }
}

/// [`drawing`] with the scene's `index`, made for it and the same `sketch` runs ([`index`]). Without
/// `hidden`, the scene's lines come without their hidden pieces: none is made, so none counts
/// against [`MAX_LINES`]. Only a successful projection including hidden lines can supply both modes.
/// A sheet can keep it when there is just the model, with no sketch or separate reference merge.
pub(crate) fn drawing_from(
    scene: &Scene,
    index: &Index,
    sketch: &[Part],
    view: &View,
    hidden: bool,
    retain: bool,
) -> Result<(Drawing, Option<Intervals>), Refused> {
    // Counted while it is drawn, not while the caller keeps its lines: a scene waiting for its turn
    // may hold what the caller takes next.
    let _part = MEMORY.drawn();
    let start = Instant::now();
    let (eps, shared) = (index.eps, index.shared.as_slice());
    let count = AtomicUsize::new(0);
    let progress = Stage::new("dxf_projection", scene.placements.len());
    let indexed: Vec<(usize, &Placement)> = scene.placements.iter().enumerate().collect();
    let projected = parallel(&indexed, |(i, p)| {
        progress.check()?;
        let index = if scene.sources { Some(u32::try_from(*i).map_err(|_| Refused::Work)?) } else { None };
        let projected = Projected::new(shared.get(p.mesh).ok_or("missing shared geometry")?, p, index, view, eps, &count, &progress)?;
        progress.advance(1)?;
        Ok(projected)
    })?;
    let boxes = projected.iter().map(|p| p.nodes.first().copied().unwrap_or(Aabb3::EMPTY)).collect::<Vec<_>>();
    let mut instances = Bvh::new(&boxes, true);
    // The view is fixed for the entire drawing. Sort the at-most-eight members of each
    // instance leaf once, rather than allocating/sorting on every line query.
    for node in instances.nodes.iter().filter(|n| n.children.is_none()) {
        if let Some(ids) = instances.ids.get_mut(node.start..node.end) {
            ids.sort_unstable_by(|a, b| {
                boxes
                    .get(*b)
                    .map_or(f64::NEG_INFINITY, |b| b.max.z)
                    .total_cmp(&boxes.get(*a).map_or(f64::NEG_INFINITY, |b| b.max.z))
                    .then_with(|| a.cmp(b))
            });
        }
    }
    let segment_count = count.load(Ordering::Relaxed);
    let projection_ms = start.elapsed().as_secs_f64() * 1000.;
    let start = Instant::now();
    let depth_eps = view.depth_eps(eps);
    let global = AtomicUsize::new(WORK.max(segment_count.saturating_mul(WORK_PER_SEGMENT)));
    let output = AtomicUsize::new(0);
    let hidden_pieces = AtomicUsize::new(0);
    let left_out = |owner: Option<Owner>| owner.and_then(|o| scene.placements.get(o.placement as usize)).is_some_and(|p| p.edgeless);
    let any_left_out = scene.placements.iter().any(|p| p.edgeless);
    let too_many = || Refused::Pieces { most: MAX_LINES, hidden: hidden_pieces.load(Ordering::Relaxed) };
    let chunks_of = |edgeless: bool| {
        let of = projected.iter().zip(&scene.placements).filter(move |(_, placement)| placement.edgeless == edgeless);
        of.flat_map(|(p, _)| p.segments.chunks(128)).collect::<Vec<_>>()
    };
    let progress = Stage::new("dxf_occlusion", segment_count);
    // The visible stretches of the chunk's lines, and the hidden ones the drawing can need: all with
    // hidden lines, else those that only left out bodies hide and that lie on a stretch of `bared`.
    let intervals_of = |chunk: &[(Vec3, Vec3, Option<Owner>)], bared: &Stretches| {
        progress.check()?;
        let mut budget = Budget::new(&global, &progress);
        let mut lines = Vec::new();
        for &(a, b, owner) in chunk {
            let is_reference = owner.is_some_and(|o| is_reference(scene, o));
            let mut covered_by = |sees_through_left_out: bool| -> Result<Vec<(f64, f64)>, Refused> {
                let mut query = Query {
                    shared,
                    scene,
                    projected: &projected,
                    instances: &instances,
                    view,
                    depth_eps,
                    a,
                    b,
                    bounds: bounds([a, b]),
                    sees_through_reference: !scene.reference_hides_model && !is_reference,
                    sees_through_left_out,
                    covered: Coverage::default(),
                    budget: &mut budget,
                };
                query.instance_node(0)?;
                Ok(query.covered.spans)
            };
            let covered = covered_by(false)?;
            // What the bodies whose lines are drawn cover of it, where a left out line lies on it: the
            // rest of its hidden stretches is drawn where that line was visible.
            let lies_under = !covered.is_empty() && !left_out(owner) && bared.meet(xy(a), xy(b), eps);
            let kept = if lies_under { covered_by(true)? } else { vec![(0., 1.)] };
            let mut cursor = 0.;
            let mut emit = |lo: f64, hi: f64, is_hidden: bool, behind_left_out: bool| -> Result<(), Refused> {
                let (p, q) = (xy(a + (b - a) * lo), xy(a + (b - a) * hi));
                if p.dist(q) > eps && (hidden || !is_hidden || behind_left_out && bared.meet(p, q, eps)) {
                    if !claim(&output, 1, MAX_LINES) {
                        return Err(too_many());
                    }
                    if is_hidden {
                        hidden_pieces.fetch_add(1, Ordering::Relaxed);
                    }
                    let depth = a.z + (b.z - a.z) * (lo + hi) / 2.;
                    lines.push(Line { a: p, b: q, hidden: is_hidden, behind_left_out, owner, covered: false, depth });
                }
                Ok(())
            };
            for (lo, hi) in covered {
                emit(cursor, lo, false, false)?;
                cursor = lo;
                for (from, to) in kept.iter().map(|(from, to)| (from.max(lo), to.min(hi))).filter(|(from, to)| from < to) {
                    emit(cursor, from, true, true)?;
                    emit(from, to, true, false)?;
                    cursor = to;
                }
                emit(cursor, hi, true, true)?;
                cursor = hi;
            }
            emit(cursor, 1., false, false)?;
        }
        progress.advance(chunk.len())?;
        Ok((lines, budget.spent))
    };
    let mut results = parallel(&chunks_of(true), |chunk| intervals_of(chunk, &Stretches::default()))?;
    let visible = results.iter().flat_map(|(lines, _)| lines).filter(|line| !line.hidden);
    let bared = Stretches::new(visible.map(|line| (line.a, line.b)), eps);
    results.extend(parallel(&chunks_of(false), |chunk| intervals_of(chunk, &bared))?);
    let work = results.iter().map(|(_, n)| *n).sum();
    // Apart, so a reference line on one stretch with a model line never takes the model's place.
    let (reference, model): (Vec<Line>, Vec<Line>) =
        results.into_iter().flat_map(|(lines, _)| lines).partition(|line| line.owner.is_some_and(|o| is_reference(scene, o)));
    let (mut lines, intervals) = if retain && hidden && sketch.is_empty() && !scene.placements.iter().any(|p| p.reference) {
        let lines = merge_lines(model.iter().cloned(), eps, |_| false);
        (lines, Some(Intervals { lines: model, segments: segment_count, eps }))
    } else {
        (merge_lines(model, eps, left_out), None)
    };
    lines.extend(merge_lines(reference, eps, left_out));
    if any_left_out && !hidden {
        lines.retain(|line| !line.hidden);
    }
    progress.check()?;
    // Shown sketch curves: finished sketches are split where bodies cover them, like body
    // edges; the active sketch is drawn on top, as in the viewport. Each curve run stays one
    // path per visible or hidden stretch, so a circle remains one polyline.
    let progress = Stage::new("dxf_occlusion", sketch.len());
    let results = parallel(sketch, |part| {
        progress.check()?;
        let mut budget = Budget::new(&global, &progress);
        let mut paths: Vec<Path> = Vec::new();
        let mut whole = part.closed;
        let mut previous: Option<Vec3> = None;
        for p in &part.points {
            let b = view.project(*p)?;
            let Some(a) = previous.replace(b) else { continue };
            if xy(a).dist(xy(b)) <= eps {
                whole = false;
                continue;
            }
            if !claim(&count, 1, MAX_SEGMENTS) {
                return Err(Refused::Work);
            }
            let mut covered = Coverage::default();
            if !part.on_top && !instances.nodes.is_empty() {
                let mut query = Query {
                    shared,
                    scene,
                    projected: &projected,
                    instances: &instances,
                    view,
                    depth_eps,
                    a,
                    b,
                    bounds: bounds([a, b]),
                    // A sketch curve is the model's: a reference part hides it only as it hides the model.
                    sees_through_reference: !scene.reference_hides_model,
                    sees_through_left_out: false,
                    covered,
                    budget: &mut budget,
                };
                query.instance_node(0)?;
                covered = query.covered;
            }
            whole &= covered.spans.is_empty();
            let mut cursor = 0.;
            let mut emit = |lo: f64, hi: f64, hidden: bool| -> Result<(), Refused> {
                let (p, q) = (xy(a + (b - a) * lo), xy(a + (b - a) * hi));
                if p.dist(q) <= eps {
                    whole = false;
                    return Ok(());
                }
                if let Some(path) = paths.last_mut().filter(|path| path.hidden == hidden && path.points.last().is_some_and(|e| e.dist(p) <= eps)) {
                    path.points.push(q);
                } else {
                    if !claim(&output, 1, MAX_LINES) {
                        return Err(too_many());
                    }
                    if hidden {
                        hidden_pieces.fetch_add(1, Ordering::Relaxed);
                    }
                    paths.push(Path { points: vec![p, q], closed: false, hidden });
                }
                Ok(())
            };
            for (lo, hi) in covered.spans {
                emit(cursor, lo, false)?;
                emit(lo, hi, true)?;
                cursor = hi;
            }
            emit(cursor, 1., false)?;
        }
        if whole
            && paths.len() == 1
            && let Some(path) = paths.first_mut()
        {
            path.closed = true;
        }
        progress.advance(1)?;
        Ok((paths, budget.spent))
    })?;
    let work = results.iter().fold(work, |n: usize, (_, spent)| n.saturating_add(*spent));
    let sketch = results.into_iter().flat_map(|(paths, _)| paths).collect();
    progress.check()?;
    let drawing = Drawing {
        lines,
        work,
        segments: count.load(Ordering::Relaxed),
        projection_ms,
        occlusion_ms: start.elapsed().as_secs_f64() * 1000.,
        sketch,
        eps,
    };
    Ok((drawing, intervals))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::det::DetMath;
    use solidcraft_viewport::Camera;
    /// A rear edge behind the middle of a front edge changes only the covered flag.
    /// Dropping hidden strokes from a finished drawing would leave the wrong flag.
    #[test]
    fn mesh_intervals_merge_only_owners_in_the_requested_mode() {
        let edge = |id| Some(Owner { placement: 0, origin: Origin::Edge(id) });
        let line = |id, a, b, hidden| Line {
            a: cad_values::Vec2::new(a, 0.),
            b: cad_values::Vec2::new(b, 0.),
            owner: edge(id),
            depth: if hidden { 0. } else { 1. },
            hidden,
            behind_left_out: false,
            covered: false,
        };
        let intervals = Intervals { lines: vec![line(0, 3., 7., true), line(1, 0., 10., false)], segments: 2, eps: 1e-8 };
        for hidden in [true, false, true] {
            let drawing = intervals.replay(hidden).unwrap();
            assert_eq!(drawing.lines.len(), 1);
            let stroke = &drawing.lines[0];
            assert_eq!((stroke.a.x, stroke.b.x, stroke.owner, stroke.hidden, stroke.covered), (0., 10., edge(1), false, hidden));
        }
    }

    /// Beside a stretch on the same endless line, end to end with it, or on another line nothing meets it.
    #[test]
    fn only_a_line_on_a_stretch_meets_it() {
        let v = cad_values::Vec2::new;
        let on = Stretches::new([(v(6., 1.), v(4., 1.)), (v(0., 1.), v(2., 1.)), (v(5., 1.), v(8., 1.))].into_iter(), 1e-8);
        let meets = |from: f64, to: f64, y: f64| on.meet(v(from, y), v(to, y), 1e-8);
        assert!(meets(7., 9., 1.) && meets(1., 3., 1.) && meets(9., 3., 1.) && meets(-1., 10., 1.));
        assert!(!meets(2., 4., 1.) && !meets(8., 9., 1.) && !meets(-2., 0., 1.) && !meets(5., 6., 2.));
        assert!(!on.meet(v(5., 0.), v(5., 3.), 1e-8), "across it");
    }

    #[test]
    fn occlusion_reservations_only_charge_work_actually_done() {
        let global = AtomicUsize::new(4099);
        let progress = Stage::new("dxf_occlusion", 2);
        {
            let mut first = Budget::new(&global, &progress);
            first.spend().unwrap();
            // A second worker can reserve just the last three tokens.
            {
                let mut second = Budget::new(&global, &progress);
                second.spend().unwrap();
                second.spend().unwrap();
                assert_eq!(global.load(Ordering::Relaxed), 0);
            }
            assert_eq!(global.load(Ordering::Relaxed), 1);
        }
        assert_eq!(global.load(Ordering::Relaxed), 4096);

        // One short sketch per reservation used to exhaust the entire pool on the first run.
        for _ in 0..4096 {
            Budget::new(&global, &progress).spend().unwrap();
        }
        assert!(matches!(Budget::new(&global, &progress).spend(), Err(Refused::Work)));
        assert_eq!(global.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn coverage_handles_disjoint_spans_and_early_complete_coverage() {
        let mut c = Coverage::default();
        c.add(0.4, 0.6).unwrap();
        c.add(0., 0.2).unwrap();
        assert!(c.contains(0.05, 0.15));
        assert!(!c.contains(0., 1.));
        c.add(0.2, 0.9).unwrap();
        c.add(0.8, 1.).unwrap();
        assert_eq!(c.spans, vec![(0., 1.)]);
    }

    #[test]
    fn projection_keeps_closure_only_for_a_whole_source_curve() {
        let mut scene = Scene { meshes: Vec::new(), placements: Vec::new(), triangles: 0, bytes: 0, sources: false, reference_hides_model: true };
        let points = vec![
            Vec3::new(-1., 3., 0.),
            Vec3::new(4., 3., 0.),
            Vec3::new(9., 3., 0.),
            Vec3::new(9., 8., 0.),
            Vec3::new(-1., 8., 0.),
            Vec3::new(-1., 3., 0.),
        ];
        let view = View::orthographic(&cad_values::Plane::XY);
        for closed in [false, true] {
            let parts = [Part { points: points.clone(), closed, on_top: false }];
            let paths = drawing(&scene, &parts, &view).unwrap().sketch;
            assert_eq!(paths.len(), 1);
            assert_eq!(paths[0].closed, closed, "endpoint equality does not invent source closure");
        }
        scene.meshes.push(Arc::new(box_mesh()));
        scene.placements.push(Placement {
            mesh: 0,
            transform: solidcraft_doc::IDENTITY,
            visibility: Vec::new(),
            edge_clips: std::collections::BTreeMap::new(),
            silhouette_clips: Vec::new(),
            tangent: Vec::new(),
            joins: Vec::new(),
            reference: false,
            edgeless: false,
        });
        let parts = [Part { points, closed: true, on_top: false }];
        let paths = drawing(&scene, &parts, &view).unwrap().sketch;
        assert!(paths.iter().any(|p| p.hidden));
        assert!(paths.iter().any(|p| !p.hidden));
        assert!(paths.iter().all(|p| !p.closed));
    }

    /// A view whose meshes hold more than the 2,000,000 triangles that once refused it draws
    /// (#33179): a sheet of 1,000 x 1,000 squares (2,000,000 triangles) beside a box, seen from
    /// above, gives the sheet's outline and the box's, nothing refused. While the index is built,
    /// a triangle's three sides take 60 bytes.
    #[test]
    fn a_view_of_more_than_two_million_triangles_draws() {
        const N: u32 = 1000;
        let at = |x: u32, y: u32| y * (N + 1) + x;
        let sheet = Mesh {
            positions: (0..=N).flat_map(|y| (0..=N).map(move |x| Vec3::new(f64::from(x), f64::from(y), 0.))).collect(),
            triangles: (0..N)
                .flat_map(|y| (0..N).flat_map(move |x| [[at(x, y), at(x + 1, y), at(x + 1, y + 1)], [at(x, y), at(x + 1, y + 1), at(x, y + 1)]]))
                .collect(),
            ..Default::default()
        };
        let place = |mesh: usize, offset: Vec3| Placement {
            mesh,
            transform: solidcraft_doc::rigid(offset, Vec3::ZERO, Vec3::Z, 0.),
            visibility: vec![true; 12],
            edge_clips: Default::default(),
            silhouette_clips: Vec::new(),
            tangent: Vec::new(),
            joins: Vec::new(),
            reference: false,
            edgeless: false,
        };
        let triangles = sheet.triangles.len() + 12;
        assert!(triangles > 2_000_000);
        let scene = Scene {
            meshes: vec![Arc::new(sheet), Arc::new(box_mesh())],
            placements: vec![place(0, Vec3::ZERO), place(1, Vec3::new(1100., 0., 0.))],
            triangles,
            bytes: 0,
            sources: false,
            reference_hides_model: true,
        };
        let drawing = drawing(&scene, &[], &View::orthographic(&cad_values::Plane::XY)).unwrap();
        let length = |hidden: bool, x: std::ops::Range<f64>| -> f64 {
            drawing.lines.iter().filter(|l| l.hidden == hidden && x.contains(&l.a.x) && x.contains(&l.b.x)).map(|l| l.a.dist(l.b)).sum()
        };
        // The sheet's outline, 4 x 1,000 mm, and the box's top, 2 x (8 + 6) mm, all seen.
        assert!((length(false, -1.0..1001.0) - 4000.).abs() < 1e-6, "{}", length(false, -1.0..1001.0));
        assert!((length(false, 1099.0..1109.0) - 28.).abs() < 1e-6, "{}", length(false, 1099.0..1109.0));
        assert_eq!(std::mem::size_of::<Side>(), 20);
    }

    /// `side` x `side` squares of 1 mm, two triangles each, every triangle with its own three
    /// corners as an STL has them; `apart` moves each square off its neighbours, so few corners meet.
    fn loose_sheet(side: u32, apart: f64) -> Mesh {
        let corners = |x: u32, y: u32| {
            let at = |dx: f64, dy: f64| Vec3::new(f64::from(x) * (1. + apart) + dx, f64::from(y) * (1. + apart) + dy, 0.);
            [at(0., 0.), at(1., 0.), at(1., 1.), at(0., 0.), at(1., 1.), at(0., 1.)]
        };
        Mesh {
            positions: (0..side).flat_map(|y| (0..side).flat_map(move |x| corners(x, y))).collect(),
            triangles: (0..side * side * 2).map(|t| [3 * t, 3 * t + 1, 3 * t + 2]).collect(),
            ..Default::default()
        }
    }

    #[cfg(feature = "solidcore")]
    fn sheets(meshes: Vec<Mesh>) -> Scene {
        let place = |mesh: usize| Placement {
            mesh,
            transform: solidcraft_doc::rigid(Vec3::new(1000. * mesh as f64, 0., 0.), Vec3::ZERO, Vec3::Z, 0.),
            visibility: Vec::new(),
            edge_clips: Default::default(),
            silhouette_clips: Vec::new(),
            tangent: Vec::new(),
            joins: Vec::new(),
            reference: false,
            edgeless: false,
        };
        Scene {
            placements: (0..meshes.len()).map(place).collect(),
            triangles: meshes.iter().map(|m| m.triangles.len()).sum(),
            meshes: meshes.into_iter().map(Arc::new).collect(),
            bytes: 0,
            sources: false,
            reference_hides_model: true,
        }
    }

    /// A mesh the scene has room for but whose index the free memory has none for is refused, saying
    /// so, before the memory is taken; with more memory free it draws. A view of no more triangles
    /// than were always drawn is never refused for it (#33179).
    #[cfg(feature = "solidcore")]
    #[test]
    fn an_index_the_free_memory_has_no_room_for_is_refused() {
        let with = |free: u64, scene: &Scene, always: usize| {
            solidcraft_kernel::with_available_memory_for_test(Some(free), || {
                assert!(scene.meshes.iter().map(|m| super::super::meshes::kept_buffer_bytes(m)).sum::<usize>() <= mesh_budget());
                index_limited(scene, &[], &mut KeptIndex::default(), always)
            })
        };
        // 80,000 triangles on 40,401 points: the sides alone take 4.8 MB.
        let sheet = sheets(vec![loose_sheet(200, 0.)]);
        assert!(matches!(with(4 << 20, &sheet, 0), Err(Refused::IndexMemory(_))));
        let index = with(1 << 30, &sheet, 0).unwrap();
        assert_eq!(index.shared[0].edges.len(), 2 * 200 * 201 + 200 * 200);
        let view = View::orthographic(&cad_values::Plane::XY);
        let length = |scene: &Scene, index: &Index| -> f64 {
            let (drawing, _) = drawing_from(scene, index, &[], &view, true, false).unwrap();
            drawing.lines.iter().map(|l| l.a.dist(l.b)).sum()
        };
        assert!((length(&sheet, &index) - 800.).abs() < 1e-6);
        assert!((length(&sheet, &with(4 << 20, &sheet, 80_000).unwrap()) - 800.).abs() < 1e-6);

        // Squares apart: 40,000 points of 60,000 positions, so the table of the points outgrows what
        // the sides need, and that is what is refused.
        let apart = loose_sheet(100, 0.5);
        let free = 8 << 20;
        let budget = solidcraft_kernel::with_available_memory_for_test(Some(free), index_budget);
        assert!(Shared::sorting_bytes(&apart, 0) < budget && welding_bytes(60_000, 20_000, 40_000) > budget);
        assert!(matches!(with(free, &sheets(vec![apart]), 0), Err(Refused::IndexMemory(_))));
    }

    /// Scenes indexed at the same time never plan with the same free memory, and each gives its part
    /// back (#33179).
    #[cfg(feature = "solidcore")]
    #[test]
    fn scenes_indexed_at_the_same_time_share_the_free_memory() {
        solidcraft_kernel::with_available_memory_for_test(Some(1000), || {
            let memory = Memory::default();
            let first = memory.share(500);
            assert_eq!((first.budget, first.beside), (750, false));
            let second = memory.share(500);
            assert_eq!((second.budget, second.beside), (250, true));
            assert_eq!(memory.share(1).budget, 0);
            drop(first);
            assert_eq!(memory.share(1).budget, 500);
            drop(second);
            assert!(!memory.share(1).shared());
            assert_eq!(memory.alone(&Stage::new("dxf_index", 1)).unwrap().budget, 750);
        });
    }

    /// A scene refused for its memory while another holds it waits for that one and is indexed then,
    /// as it is on its own. One too large on its own is still refused (#33179).
    #[cfg(feature = "solidcore")]
    #[test]
    fn a_scene_refused_beside_another_is_tried_again_alone() {
        let index = |free: u64, memory: &Memory| {
            let scene = sheets(vec![loose_sheet(60, 0.)]);
            solidcraft_kernel::with_available_memory_for_test(Some(free), || index_within(&scene, &[], &mut KeptIndex::default(), 0, memory))
        };
        let (enough, few) = (64 << 20, 64 << 10);
        assert!(index(enough, &Memory::default()).is_ok());
        for (free, fits) in [(enough, true), (few, false)] {
            let memory = Memory::default();
            let other = solidcraft_kernel::with_available_memory_for_test(Some(enough), || memory.share(usize::MAX));
            std::thread::scope(|scope| {
                let (tx, made) = std::sync::mpsc::channel();
                let memory = &memory;
                scope.spawn(move || tx.send(index(free, memory)).unwrap());
                let early = made.recv_timeout(std::time::Duration::from_millis(300)).is_ok();
                drop(other);
                let made = made.recv_timeout(std::time::Duration::from_secs(60)).unwrap();
                assert!(!early, "answered while the other scene held the memory");
                assert!(if fits { made.is_ok() } else { matches!(made, Err(Refused::IndexMemory(_))) });
            });
            let left = memory.lock();
            assert_eq!((left.scenes, left.bytes), (0, 0));
        }
    }

    /// Bodies whose indexes don't fit in memory side by side are indexed a few at a time, and give
    /// the same lines; the index already made of the first ones counts (#33179).
    #[cfg(feature = "solidcore")]
    #[test]
    fn bodies_are_indexed_as_many_at_a_time_as_fit() {
        assert_eq!(together([5, 5, 5].into_iter(), 10), 2);
        assert_eq!(together([20, 1].into_iter(), 10), 1);
        assert_eq!(together([1, 2].into_iter(), 10), 2);
        let scene = sheets((0..4).map(|_| loose_sheet(60, 0.)).collect());
        let most = Shared::most_bytes(&scene.meshes[0]);
        let made = |free: usize| {
            solidcraft_kernel::with_available_memory_for_test(Some(free as u64), || index_limited(&scene, &[], &mut KeptIndex::default(), 0))
        };
        let (all, few) = (made(1 << 30).unwrap(), made(most * 2).unwrap());
        let budget = most * 2 / 4 * 3;
        assert!(together(scene.meshes.iter().map(|m| Shared::most_bytes(m)), budget) < 4);
        let held = few.shared[0].index_bytes();
        assert!(held > 0 && made(held * 4).is_err());
        let view = View::orthographic(&cad_values::Plane::XY);
        let lines = |index: &Index| canonical(drawing_from(&scene, index, &[], &view, true, false).unwrap().0.lines);
        assert!(!lines(&all).is_empty());
        assert_eq!(lines(&all), lines(&few));
    }

    /// The indexes kept from the last draw are not counted against the memory free now, which they
    /// are already gone from: when one of two bodies changes, the view draws wherever the changed
    /// body alone fits (#33179).
    #[cfg(feature = "solidcore")]
    #[test]
    fn an_index_kept_from_the_last_draw_takes_no_room() {
        const STEP: u64 = 64 << 10;
        let (kept_body, before) = (loose_sheet(60, 0.), loose_sheet(60, 0.));
        let mut changed = loose_sheet(60, 0.);
        changed.positions[3000].x += 0.25;
        let made = |free: u64, scene: &Scene, kept: &mut KeptIndex| {
            solidcraft_kernel::with_available_memory_for_test(Some(free), || index_limited(scene, &[], kept, 0))
        };
        // The least free memory the changed body alone is indexed in.
        let alone = sheets(vec![changed.clone()]);
        let least = (1..4096).map(|n| n * STEP).find(|free| made(*free, &alone, &mut KeptIndex::default()).is_ok()).unwrap();
        assert!(least > STEP);

        let mut kept = KeptIndex::default();
        let first = made(1 << 30, &sheets(vec![kept_body.clone(), before]), &mut kept).unwrap();
        assert!(first.shared[0].index_bytes() as u64 > STEP);
        let now = sheets(vec![kept_body, changed]);
        assert!(matches!(made(least, &now, &mut KeptIndex::default()), Err(Refused::IndexMemory(_))));
        let index = made(least, &now, &mut kept).unwrap();
        assert!(Arc::ptr_eq(&index.shared[0], &first.shared[0]));
        assert_eq!(index.shared.len(), 2);
        assert!(!Arc::ptr_eq(&index.shared[1], &first.shared[1]));
    }

    /// The welded points' table and their list never have more room than was counted.
    #[test]
    fn a_table_of_points_has_the_room_that_was_counted() {
        for n in [1, 3, 4, 7, 8, 14, 15, 28, 29, 1000, 57_344, 57_345] {
            let mut table: HashMap<[i64; 3], (Vec3, u32)> = HashMap::new();
            table.try_reserve(n).unwrap();
            assert!((n..=table_points(n)).contains(&table.capacity()), "{n}: {} of {}", table.capacity(), table_points(n));
            assert!(n < 8 || table.capacity() == table_points(n), "{n}: {} is not {}", table.capacity(), table_points(n));
        }
        let sheet = loose_sheet(60, 0.5);
        let welded = weld(&sheet.positions, 1e-6, Room(usize::MAX), &Stage::new("dxf_index", 1)).unwrap();
        assert!(welded.cells.len() > sheet.positions.len() / 6, "the table grew");
        assert!(welded.cells.capacity() <= table_points(sheet.positions.len()));
    }

    /// The tree has as many nodes as it asked room for.
    #[test]
    fn a_tree_takes_the_room_it_asked_for() {
        for n in [0, 1, 8, 9, 17, 1000, 4097] {
            let boxes = vec![Aabb3::EMPTY; n];
            assert_eq!(Bvh::new(&boxes, false).nodes.len(), Bvh::nodes_of(n), "{n}");
        }
    }

    fn box_mesh() -> Mesh {
        let mut mesh = Mesh::default();
        mesh.positions = vec![
            Vec3::new(0., 0., 0.),
            Vec3::new(8., 0., 0.),
            Vec3::new(8., 6., 0.),
            Vec3::new(0., 6., 0.),
            Vec3::new(0., 0., 3.),
            Vec3::new(8., 0., 3.),
            Vec3::new(8., 6., 3.),
            Vec3::new(0., 6., 3.),
        ];
        mesh.triangles =
            vec![[0, 2, 1], [0, 3, 2], [4, 5, 6], [4, 6, 7], [0, 1, 5], [0, 5, 4], [1, 2, 6], [1, 6, 5], [2, 3, 7], [2, 7, 6], [3, 0, 4], [3, 4, 7]];
        mesh.edges = [(0, 1), (1, 2), (2, 3), (3, 0), (4, 5), (5, 6), (6, 7), (7, 4), (0, 4), (1, 5), (2, 6), (3, 7)]
            .into_iter()
            .map(|(a, b)| vec![mesh.positions[a], mesh.positions[b]])
            .collect();
        mesh
    }

    fn canonical(lines: Vec<Line>) -> Vec<([i64; 2], [i64; 2], bool)> {
        let k = |p: cad_values::Vec2| [(p.x * 1e6).round() as i64, (p.y * 1e6).round() as i64];
        let mut result = lines
            .into_iter()
            .map(|l| {
                let (a, b) = (k(l.a), k(l.b));
                if a < b { (a, b, l.hidden) } else { (b, a, l.hidden) }
            })
            .collect::<Vec<_>>();
        result.sort_unstable();
        result
    }

    #[test]
    fn shared_rotated_instances_match_flat_occlusion_in_orthographic_and_perspective_views() {
        use std::sync::Arc;
        let mesh = box_mesh();
        let mut placements = Vec::new();
        let mut flat = Vec::new();
        for (offset, angle) in [(Vec3::ZERO, 0.), (Vec3::new(3., 2., 4.), 0.3), (Vec3::new(2., 1., -4.), -0.6)] {
            let transform = solidcraft_doc::rigid(offset, Vec3::ZERO, Vec3::Z, angle);
            placements.push(Placement {
                mesh: 0,
                transform,
                edge_clips: Default::default(),
                silhouette_clips: Vec::new(),
                visibility: vec![true; mesh.edges.len()],
                tangent: Vec::new(),
                joins: Vec::new(),
                reference: false,
                edgeless: false,
            });
            let mut placed = mesh.clone();
            placed.positions = placed.positions.iter().map(|p| apply_point(&transform, *p)).collect();
            placed.edges = placed.edges.iter().map(|e| e.iter().map(|p| apply_point(&transform, *p)).collect()).collect();
            flat.push(placed);
        }
        let scene = Scene { meshes: vec![Arc::new(mesh)], placements, triangles: 36, bytes: 0, sources: false, reference_hides_model: true };
        for (yaw, pitch, roll) in [(0., std::f64::consts::FRAC_PI_2, 0.), (0.7, 0.4, 0.2), (0., 0., 0.)] {
            for fov in [0., 0.6] {
                let cam = Camera { target: Vec3::new(4., 3., 1.), yaw, pitch, roll, fov, distance: 100., ..Default::default() };
                let expected = canonical(super::super::projection::reference_drawing(&flat, &cam).unwrap());
                let actual = drawing(&scene, &[], &View::from_camera(&cam)).unwrap();
                assert_eq!(canonical(actual.lines), expected, "yaw={yaw}, pitch={pitch}, fov={fov}");
                // Without hidden pieces: the same visible ones, and nothing else.
                let index = index(&scene, &[]).unwrap();
                let (visible, _) = drawing_from(&scene, &index, &[], &View::from_camera(&cam), false, false).unwrap();
                let mut expected = expected;
                assert!(expected.iter().any(|(.., hidden)| *hidden), "yaw={yaw}, pitch={pitch}, fov={fov}: the boxes hide each other");
                expected.retain(|(.., hidden)| !hidden);
                assert_eq!(canonical(visible.lines), expected, "yaw={yaw}, pitch={pitch}, fov={fov}");
            }
        }
    }

    /// A scene's index takes what the last one made of a mesh with the same contents (a copy, not
    /// the same buffers) at the same merge tolerance, and draws the same lines from it; a mesh that
    /// changed is indexed again, and so is every mesh once the scene's size, and so its merge
    /// tolerance, changes.
    #[test]
    fn an_index_takes_what_was_made_of_the_same_mesh() {
        let placement = |x: f64| Placement {
            mesh: 0,
            transform: solidcraft_doc::rigid(Vec3::new(x, 0., 0.), Vec3::ZERO, Vec3::Z, 0.),
            edge_clips: Default::default(),
            silhouette_clips: Vec::new(),
            visibility: vec![true; 12],
            tangent: Vec::new(),
            joins: Vec::new(),
            reference: false,
            edgeless: false,
        };
        let scene = |mesh: Mesh, far: f64| Scene {
            meshes: vec![Arc::new(mesh)],
            placements: vec![placement(0.), placement(far)],
            triangles: 24,
            bytes: 0,
            sources: false,
            reference_hides_model: true,
        };
        let view = View::from_camera(&Camera { target: Vec3::new(4., 3., 1.), yaw: 0.7, pitch: 0.4, distance: 100., ..Default::default() });
        let mut kept = KeptIndex::default();
        let first = scene(box_mesh(), 5.);
        let made = index_kept(&first, &[], &mut kept).unwrap();
        let again = scene(box_mesh(), 5.);
        let taken = index_kept(&again, &[], &mut kept).unwrap();
        assert!(Arc::ptr_eq(&made.shared[0], &taken.shared[0]));
        let lines = |scene: &Scene, index: &Index| canonical(drawing_from(scene, index, &[], &view, true, false).unwrap().0.lines);
        assert_eq!(lines(&again, &taken), lines(&again, &index(&again, &[]).unwrap()));
        let mut moved = box_mesh();
        moved.positions[6].z += 0.5;
        let changed = index_kept(&scene(moved, 5.), &[], &mut kept).unwrap();
        assert!(!Arc::ptr_eq(&taken.shared[0], &changed.shared[0]));
        let wider = index_kept(&scene(box_mesh(), 50.), &[], &mut kept).unwrap();
        assert!(!Arc::ptr_eq(&made.shared[0], &wider.shared[0]) && wider.eps != made.eps);
    }

    #[test]
    fn a_surface_seen_side_on_draws_no_silhouettes_however_its_triangles_tilt() {
        // #16814: half a cylinder about Y, seen from the front along its axis. Its middle row
        // of points sits halfway between the end rows' angles, so every triangle has corners
        // at three different angles and tilts toward the eye or away from it by turns.
        use solidcraft_viewport::StandardView;
        use std::sync::Arc;
        const N: usize = 8;
        let mut mesh = Mesh::default();
        let mut rows = Vec::new();
        for (y, half) in [(0., false), (5., true), (10., false)] {
            let mut angles = (0..=N).map(|k| k as f64).collect::<Vec<_>>();
            if half {
                angles = std::iter::once(0.).chain((0..N).map(|k| k as f64 + 0.5)).chain([N as f64]).collect();
            }
            let mut row = Vec::new();
            for a in angles {
                let a = a * std::f64::consts::PI / N as f64;
                row.push((a, mesh.positions.len() as u32));
                mesh.positions.push(Vec3::new(5. * a.det_cos(), y, 5. * a.det_sin()));
                mesh.normals.push(Vec3::new(a.det_cos(), 0., a.det_sin()));
            }
            rows.push(row);
        }
        for pair in rows.windows(2) {
            let (a, b) = (&pair[0], &pair[1]);
            let (mut i, mut j) = (0, 0);
            while i + 1 < a.len() || j + 1 < b.len() {
                if j + 1 >= b.len() || (i + 1 < a.len() && a[i + 1].0 <= b[j + 1].0) {
                    mesh.triangles.push([a[i].1, a[i + 1].1, b[j].1]);
                    i += 1;
                } else {
                    mesh.triangles.push([a[i].1, b[j + 1].1, b[j].1]);
                    j += 1;
                }
            }
        }
        let scene = Scene {
            meshes: vec![Arc::new(mesh)],
            placements: vec![Placement {
                mesh: 0,
                transform: solidcraft_doc::IDENTITY,
                edge_clips: Default::default(),
                silhouette_clips: Vec::new(),
                visibility: Vec::new(),
                tangent: Vec::new(),
                joins: Vec::new(),
                reference: false,
                edgeless: false,
            }],
            triangles: 0,
            bytes: 0,
            sources: false,
            reference_hides_model: true,
        };
        let mut cam = Camera { fov: 0., distance: 100., ..Default::default() };
        cam.set_view(StandardView::Front);
        let result = drawing(&scene, &[], &View::from_camera(&cam)).unwrap();
        // Only the open strip's boundary is drawn: N chords at each end, which project onto
        // each other. Its straight sides project to points.
        assert_eq!(result.segments, 2 * N);
        assert_eq!(result.lines.len(), N);
    }

    #[test]
    fn repeated_surface_over_one_million_triangles_keeps_one_mesh_and_exports_all_placements() {
        use solidcraft_viewport::StandardView;
        use std::sync::Arc;
        let mut mesh = Mesh::default();
        for y in 0..=100 {
            for x in 0..=100 {
                mesh.positions.push(Vec3::new(x as f64 / 10., y as f64 / 10., 0.));
            }
        }
        for y in 0..100u32 {
            for x in 0..100u32 {
                let a = y * 101 + x;
                mesh.triangles.extend([[a, a + 1, a + 102], [a, a + 102, a + 101]]);
            }
        }
        mesh.edges = vec![
            vec![Vec3::ZERO, Vec3::new(10., 0., 0.)],
            vec![Vec3::new(10., 0., 0.), Vec3::new(10., 10., 0.)],
            vec![Vec3::new(10., 10., 0.), Vec3::new(0., 10., 0.)],
            vec![Vec3::new(0., 10., 0.), Vec3::ZERO],
        ];
        let placements = (0..60)
            .map(|i| Placement {
                mesh: 0,
                transform: solidcraft_doc::rigid(Vec3::new((i % 10) as f64 * 20., (i / 10) as f64 * 20., 0.), Vec3::ZERO, Vec3::Z, 0.),
                edge_clips: Default::default(),
                silhouette_clips: Vec::new(),
                visibility: vec![true; 4],
                tangent: Vec::new(),
                joins: Vec::new(),
                reference: false,
                edgeless: false,
            })
            .collect();
        let scene = Scene { meshes: vec![Arc::new(mesh)], placements, triangles: 1_200_000, bytes: 0, sources: false, reference_hides_model: true };
        let mut cam = Camera { target: Vec3::new(95., 55., 0.), fov: 0., distance: 300., ..Default::default() };
        cam.set_view(StandardView::Top);
        let result = drawing(&scene, &[], &View::from_camera(&cam)).unwrap();
        assert_eq!(scene.meshes.len(), 1);
        assert_eq!(result.lines.len(), 240);
        assert!(result.lines.iter().all(|l| !l.hidden));
    }
}
