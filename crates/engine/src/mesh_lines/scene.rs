//! Two levels of occlusion acceleration: an instance tree over projected bounds, and one
//! triangle hierarchy per shared mesh. Per-placement node bounds are small; projected
//! triangle coordinates are evaluated only in visited leaves. Covered line intervals prune
//! subsequent nodes and instances, including the entire query once coverage is complete.
use solidcraft_geom::prelude::*;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use web_time::Instant;

use cad_geom::retained_triangle::area_and_signed_volume6;
use cad_values::Vec3;
use solidcraft_doc::{apply_point, apply_vector};
use solidcraft_geom::{Aabb3, Mesh};

use super::Refused;
use super::meshes::{Placement, Scene, claim, every_core, transformed_bounds};
use super::progress::Stage;
use super::projection::{Drawing, Line, Origin, Owner, Part, Path, View, bounds, clip, key, merge_key, merge_lines, occluded, overlap, xy};

const MAX_LINES: usize = 1_000_000;
const MAX_SEGMENTS: usize = 4_000_000;
const MAX_SHARED_TRIANGLES: usize = 2_000_000;
const VIEW_NODES_MIB: usize = 256;
const MAX_VIEW_NODES: usize = VIEW_NODES_MIB * 1024 * 1024 / std::mem::size_of::<Aabb3>();
const WORK: usize = 200_000_000;
/// The occlusion work each projected segment adds to [`WORK`]: a scene of many bodies makes many
/// segments, each tested against what lies in front of it (about 100 to 200 each in an assembly
/// of 2,244 bodies), so its views get the work they need, up to [`MAX_SEGMENTS`] of them.
const WORK_PER_SEGMENT: usize = 400;
/// The cosine under which a surface normal (or a facet's) counts as square to the view: well above
/// the rounding of an exactly side-on view and the lean a mesh's chord error gives a thin facet.
const EDGE_ON: f64 = 1e-3;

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
        let mut tree = Self { nodes: Vec::new(), ids: (0..boxes.len()).collect() };
        if !boxes.is_empty() {
            tree.build(boxes, 0, boxes.len(), flat);
        }
        tree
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
struct Side {
    key: [[i64; 3]; 2],
    vertices: [u32; 2],
    triangle: usize,
    /// The triangle runs along it from the lesser key to the greater.
    forward: bool,
}
struct Shared {
    mesh: Arc<Mesh>,
    tree: Bvh,
    edges: Vec<Edge>,
    incident: Vec<usize>,
    /// The mesh bounds a solid, its triangles facing out: every side is run as often one way as the
    /// other, and it holds a volume above 0. Whatever lies behind one of its triangles then lies
    /// behind one that faces the viewer, where the sight line last leaves the solid, so the ones
    /// that face away hide nothing more and are not tested.
    solid: bool,
}
impl Shared {
    /// The heap it holds: its mesh's buffers, its tree and its edges' triangles.
    fn heap_bytes(&self) -> usize {
        use std::mem::size_of;
        super::meshes::kept_buffer_bytes(&self.mesh)
            + self.tree.nodes.capacity() * size_of::<Node>()
            + self.tree.ids.capacity() * size_of::<usize>()
            + self.edges.capacity() * size_of::<Edge>()
            + self.incident.capacity() * size_of::<usize>()
    }

    fn new(mesh: &Arc<Mesh>, eps: f64, progress: &Stage) -> Result<Self, Refused> {
        let welded = weld(&mesh.positions, eps, progress)?;
        let mut boxes = Vec::with_capacity(mesh.triangles.len());
        let mut sides = Vec::new();
        let (mut origin, mut volume6) = (None, 0.);
        for (i, indices) in mesh.triangles.iter().enumerate() {
            if i.is_multiple_of(1024) {
                progress.check()?;
            }
            let points = mesh.tri(indices).ok_or("invalid export triangle")?;
            if points.iter().any(|p| !p.is_finite()) {
                return Err(Refused::Invalid("the model contains invalid coordinates"));
            }
            boxes.push(bounds(points));
            let [corner, ..] = points;
            volume6 += area_and_signed_volume6(points, *origin.get_or_insert(corner)).1;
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
                let forward = ka < kb;
                let (key, vertices) = if forward { ([ka, kb], [*ia, *ib]) } else { ([kb, ka], [*ib, *ia]) };
                sides.push(Side { key, vertices, triangle: i, forward });
            }
        }
        let tree = Bvh::new(&boxes, false);
        sides.sort_unstable_by(|a, b| a.key.cmp(&b.key).then_with(|| a.triangle.cmp(&b.triangle)));
        let mut edges: Vec<Edge> = Vec::new();
        let mut incident = Vec::with_capacity(sides.len());
        let mut previous = None;
        // How many more triangles run along the side one way than the other.
        let (mut closed, mut one_way) = (true, 0i64);
        for side in sides {
            if previous != Some(side.key) {
                closed &= one_way == 0;
                one_way = 0;
                edges.push(Edge { vertices: side.vertices, start: incident.len(), end: incident.len() });
                previous = Some(side.key);
            }
            one_way += if side.forward { 1 } else { -1 };
            incident.push(side.triangle);
            if let Some(e) = edges.last_mut() {
                e.end = incident.len();
            }
        }
        // An imported mesh can hold a shell turned inside out among good ones: all of it stays tested
        // (`meshes::tessellate` marks it).
        let solid = closed && one_way == 0 && volume6 > 0. && !mesh.display_only_edges;
        Ok(Self { mesh: mesh.clone(), tree, edges, incident, solid })
    }
}

/// Each position's weld key. Positions within `eps` of one another are one point: a position takes
/// the key of the first one near it, in its own rounding cell or a neighbouring one, so two copies
/// of a vertex either side of a cell boundary still meet.
fn weld(positions: &[Vec3], eps: f64, progress: &Stage) -> Result<Vec<[i64; 3]>, Refused> {
    let mut first: HashMap<[i64; 3], Vec3> = HashMap::with_capacity(positions.len());
    let mut keys = Vec::with_capacity(positions.len());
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
                first.get(&cell).is_some_and(|q| q.dist(*p) <= eps).then_some(cell)
            })
        };
        keys.push(near.unwrap_or_else(|| {
            first.insert(own, *p);
            own
        }));
    }
    Ok(keys)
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

/// A projected line segment, and what drew it when the scene keeps sources.
type Segment = (Vec3, Vec3, Option<Owner>);

struct Projected {
    /// Round the triangles that can hide a line ([`Self::hides`]).
    nodes: Vec<Aabb3>,
    segments: Vec<Segment>,
    facing: Vec<Facing>,
}
impl Projected {
    /// Whether triangle `id` can hide a line no other triangle of its mesh hides ([`Shared::solid`]).
    fn hides(&self, shared: &Shared, id: usize) -> bool {
        !shared.solid || self.facing.get(id) != Some(&Facing::Back)
    }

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
                    let faces = Facing::of(view, shared, placed, *id, p);
                    if !shared.solid || faces != Facing::Back {
                        b = b.union(&bounds(p));
                    }
                    if let Some(f) = facing.get_mut(*id) {
                        *f = faces;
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
                // Past the limit they are only counted, for the refusal ([`drawing_from`]).
                if segments.fetch_add(1, Ordering::Relaxed) >= MAX_SEGMENTS {
                    return Ok(());
                }
                result.push((a, b, index.map(|placement| Owner { placement, origin })));
            }
            Ok(())
        };
        for (i, edge) in shared.mesh.edges.iter().enumerate() {
            if !placed.visibility.get(i).copied().unwrap_or(false) {
                continue;
            }
            let origin = Origin::Edge(u32::try_from(i).map_err(|_| "a body has too many edges to draw")?);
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
            for id in shared.incident.get(edge.start..edge.end).ok_or("invalid export adjacency")? {
                if facing.get(*id).copied().ok_or("invalid export adjacency")? == Facing::Front {
                    front = true;
                    named = named.or(Some(*id));
                } else {
                    other = true;
                }
            }
            // The outline of the front-facing surface: where a front triangle meets a back or an
            // edge-on one. Edges inside a surface seen edge-on are not silhouettes; each one
            // projects onto the outline its boundary edges already draw (#16814). A side between two faces whose edges are all drawn lies on one of them: the line is that
            // edge's, drawn from its own curve.
            let face = |t: &usize| shared.mesh.tri_face.get(*t).copied();
            let on_drawn_edge = match shared.incident.get(edge.start..edge.end) {
                Some([s, t]) => face(s).zip(face(t)).is_some_and(|(f, g)| f != g && placed.joins.binary_search(&[f.min(g), f.max(g)]).is_ok()),
                _ => false,
            };
            if ((front && other) || edge.end - edge.start == 1) && !on_drawn_edge {
                let a = shared.mesh.positions.get(edge.vertices[0] as usize).ok_or("invalid silhouette")?;
                let b = shared.mesh.positions.get(edge.vertices[1] as usize).ok_or("invalid silhouette")?;
                let triangle = named.or_else(|| shared.incident.get(edge.start).copied());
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
        Ok(Self { nodes, segments: result, facing })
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
            return Err("one line is covered in too many places".into());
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
    /// What to say when `global` runs out.
    spent_out: Refused,
    local: usize,
    spent: usize,
}
impl<'a> Budget<'a> {
    fn new(global: &'a AtomicUsize, progress: &'a Stage, spent_out: Refused) -> Self {
        Self { global, progress, spent_out, local: 0, spent: 0 }
    }
    fn spend(&mut self) -> Result<(), Refused> {
        if self.local == 0 {
            self.progress.check()?;
            let mut old = self.global.load(Ordering::Relaxed);
            loop {
                let granted = old.min(4096);
                if granted == 0 {
                    return Err(self.spent_out);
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
    /// The scene's merge tolerance, in the view's right and up.
    eps: f64,
    a: Vec3,
    b: Vec3,
    bounds: Aabb3,
    /// This line is the model's, in a scene where reference parts don't cover it.
    sees_through_reference: bool,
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
                if self.sees_through_reference && self.scene.placements.get(*id).is_some_and(|p| p.reference) {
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
                if !projected.hides(shared, *id) {
                    continue;
                }
                self.budget.spend()?;
                let points = triangle(self.view, shared, placed, *id)?;
                // Nothing behind a solid's near side makes up for a line lost between two of its triangles.
                let beside = if shared.solid { self.eps } else { 0. };
                if let Some((lo, hi)) = occluded(self.a, self.b, points, self.depth_eps, beside) {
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
    let Mesh { positions: p0, normals: n0, triangles: t0, tri_face: f0, edges: e0, edge_faces: a0, display_only_edges: d0, .. } = a;
    let Mesh { positions: p1, normals: n1, triangles: t1, tri_face: f1, edges: e1, edge_faces: a1, display_only_edges: d1, .. } = b;
    d0 == d1 && p0.len() == p1.len() && t0.len() == t1.len() && t0 == t1 && p0 == p1 && n0 == n1 && f0 == f1 && e0 == e1 && a0 == a1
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
    let (mut drawing, _) = drawing_from(scene, &index, sketch, view, true, false, None)?;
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
    // Indexed input can have many triangles but very few positions. Bound adjacency/sort
    // scratch space as well as the retained mesh bytes before starting parallel builders.
    let unique_triangles = scene.meshes.iter().try_fold(0usize, |n, m| n.checked_add(m.triangle_count()));
    if unique_triangles.is_none_or(|n| n > MAX_SHARED_TRIANGLES) {
        return Err(Refused::MeshTriangles(MAX_SHARED_TRIANGLES));
    }
    let progress = Stage::new("dxf_index", scene.meshes.len());
    let found: &KeptIndex = kept;
    let shared = parallel(&scene.meshes, |m| {
        progress.check()?;
        let shared = match found.find(m, eps) {
            Some(shared) => shared,
            None => Arc::new(Shared::new(m, eps, &progress)?),
        };
        progress.advance(1)?;
        Ok(shared)
    })?;
    let count = scene.placements.iter().try_fold(0usize, |n, p| n.checked_add(shared.get(p.mesh)?.tree.nodes.len()));
    if count.is_none_or(|n| n > MAX_VIEW_NODES) {
        return Err(Refused::ViewNodes(VIEW_NODES_MIB));
    }
    let bytes = scene.meshes.iter().map(|m| super::meshes::kept_buffer_bytes(m)).fold(0usize, usize::saturating_add);
    kept.kept = if bytes <= KEPT_INDEX_BYTES { shared.iter().map(|s| (eps.to_bits(), s.clone())).collect() } else { Vec::new() };
    Ok(Index { eps, shared })
}

/// Which owners' lines a caller draws.
type Keep<'a> = dyn Fn(Owner) -> bool + 'a;

/// The segments whose visibility decides the lines of the owners `keep` takes: their own, and those
/// that may lie on one line of the view with one of them, where [`merge_lines`] gives a stretch to
/// one owner. A drawing view asks for the mesh's lines of the bodies it can't draw exactly, and the
/// rest of an assembly only hides them (#39491).
fn wanted<'a>(projected: &'a [Projected], keep: &Keep, eps: f64) -> Vec<&'a Segment> {
    const CELL: i64 = 4;
    let all = || projected.iter().flat_map(|p| &p.segments);
    let kept = |segment: &Segment| segment.2.is_none_or(keep);
    if all().all(kept) {
        return all().collect();
    }
    let line = |(a, b, _): &Segment| merge_key(xy(*a), xy(*b), eps);
    let lines: HashSet<[i64; 3]> = all().filter(|s| kept(s)).map(|s| line(s).map(|k| k.div_euclid(CELL))).collect();
    // A cut's rounding can move a stretch's key by one from its segment's, on either of two lines.
    let near = |segment: &Segment| {
        let [mut x, y, offset] = line(segment).map(|k| k.saturating_sub(2).div_euclid(CELL)..=k.saturating_add(2).div_euclid(CELL));
        x.any(|x| y.clone().any(|y| offset.clone().any(|offset| lines.contains(&[x, y, offset]))))
    };
    all().filter(|s| kept(s) || near(s)).collect()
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
        let lines = merge_lines(self.lines.iter().filter(|line| hidden || !line.hidden).cloned(), self.eps);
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

/// How many segments the `sketch` runs project in `view`.
fn sketch_pieces(sketch: &[Part], view: &View, eps: f64) -> Result<usize, Refused> {
    let mut pieces = 0;
    for part in sketch {
        let mut previous: Option<Vec3> = None;
        for p in &part.points {
            let b = view.project(*p)?;
            pieces += usize::from(previous.replace(b).is_some_and(|a| xy(a).dist(xy(b)) > eps));
        }
    }
    Ok(pieces)
}

/// [`drawing`] with the scene's `index`, made for it and the same `sketch` runs ([`index`]). Without
/// `hidden`, the scene's lines come without their hidden pieces: none is made, so none counts
/// against [`MAX_LINES`]. The visible ones are the same, as a visible stretch is drawn over a hidden
/// one. With `keep`, only the lines of the owners it takes are sure to come, as they come without it:
/// others that can't lie on one of them are never tested ([`wanted`]).
///
/// With `retain`, the stretches come too, for both modes ([`Intervals`]): only a successful projection
/// including hidden lines can supply them. A sheet can keep it when there is just the model, with no
/// sketch or separate reference merge, for a view that draws the same owners' lines.
pub(crate) fn drawing_from(
    scene: &Scene,
    index: &Index,
    sketch: &[Part],
    view: &View,
    hidden: bool,
    retain: bool,
    keep: Option<&Keep>,
) -> Result<(Drawing, Option<Intervals>), Refused> {
    let start = Instant::now();
    let (eps, shared) = (index.eps, index.shared.as_slice());
    let count = AtomicUsize::new(0);
    let progress = Stage::new("dxf_projection", scene.placements.len());
    let indexed: Vec<(usize, &Placement)> = scene.placements.iter().enumerate().collect();
    let projected = parallel(&indexed, |(i, p)| {
        progress.check()?;
        let index = if scene.sources { Some(u32::try_from(*i).map_err(|_| "the view has too many bodies to draw")?) } else { None };
        let projected = Projected::new(shared.get(p.mesh).ok_or("missing shared geometry")?, p, index, view, eps, &count, &progress)?;
        progress.advance(1)?;
        Ok(projected)
    })?;
    let segment_count = count.load(Ordering::Relaxed);
    if segment_count > MAX_SEGMENTS {
        return Err(Refused::Segments { pieces: segment_count, limit: MAX_SEGMENTS });
    }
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
    let projection_ms = start.elapsed().as_secs_f64() * 1000.;
    let start = Instant::now();
    let depth_eps = view.depth_eps(eps);
    let limit = WORK.max(segment_count.saturating_mul(WORK_PER_SEGMENT));
    let global = AtomicUsize::new(limit);
    let spent_out = Refused::Steps { pieces: segment_count, limit };
    let output = AtomicUsize::new(0);
    let hidden_pieces = AtomicUsize::new(0);
    let too_many = || Refused::Pieces { most: MAX_LINES, hidden: hidden_pieces.load(Ordering::Relaxed) };
    let segments = match keep {
        Some(keep) => wanted(&projected, keep, eps),
        None => projected.iter().flat_map(|p| &p.segments).collect(),
    };
    let chunks = segments.chunks(128).collect::<Vec<_>>();
    let progress = Stage::new("dxf_occlusion", segments.len());
    let results = parallel(&chunks, |chunk| {
        progress.check()?;
        let mut budget = Budget::new(&global, &progress, spent_out);
        let mut lines = Vec::new();
        for &&(a, b, owner) in *chunk {
            let is_reference = owner.is_some_and(|o| is_reference(scene, o));
            let mut query = Query {
                shared,
                scene,
                projected: &projected,
                instances: &instances,
                view,
                depth_eps,
                eps,
                a,
                b,
                bounds: bounds([a, b]),
                sees_through_reference: !scene.reference_hides_model && !is_reference,
                covered: Coverage::default(),
                budget: &mut budget,
            };
            query.instance_node(0)?;
            let mut cursor = 0.;
            let mut emit = |lo: f64, hi: f64, is_hidden: bool| -> Result<(), Refused> {
                let (p, q) = (xy(a + (b - a) * lo), xy(a + (b - a) * hi));
                if p.dist(q) > eps && (hidden || !is_hidden) {
                    if !claim(&output, 1, MAX_LINES) {
                        return Err(too_many());
                    }
                    if is_hidden {
                        hidden_pieces.fetch_add(1, Ordering::Relaxed);
                    }
                    let depth = a.z + (b.z - a.z) * (lo + hi) / 2.;
                    lines.push(Line { a: p, b: q, hidden: is_hidden, owner, covered: false, depth });
                }
                Ok(())
            };
            for (lo, hi) in query.covered.spans {
                emit(cursor, lo, false)?;
                emit(lo, hi, true)?;
                cursor = hi;
            }
            emit(cursor, 1., false)?;
        }
        progress.advance(chunk.len())?;
        Ok((lines, budget.spent))
    })?;
    let work = results.iter().map(|(_, n)| *n).sum();
    // Apart, so a reference line on one stretch with a model line never takes the model's place.
    let (reference, model): (Vec<Line>, Vec<Line>) =
        results.into_iter().flat_map(|(lines, _)| lines).partition(|line| line.owner.is_some_and(|o| is_reference(scene, o)));
    let (mut lines, intervals) = if retain && hidden && sketch.is_empty() && !scene.placements.iter().any(|p| p.reference) {
        let lines = merge_lines(model.iter().cloned(), eps);
        (lines, Some(Intervals { lines: model, segments: segment_count, eps }))
    } else {
        (merge_lines(model, eps), None)
    };
    lines.extend(merge_lines(reference, eps));
    progress.check()?;
    // Shown sketch curves: finished sketches are split where bodies cover them, like body
    // edges; the active sketch is drawn on top, as in the viewport. Each curve run stays one
    // path per visible or hidden stretch, so a circle remains one polyline.
    let progress = Stage::new("dxf_occlusion", sketch.len());
    let results = parallel(sketch, |part| {
        progress.check()?;
        let mut budget = Budget::new(&global, &progress, spent_out);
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
                return Err(Refused::Segments { pieces: segment_count.saturating_add(sketch_pieces(sketch, view, eps)?), limit: MAX_SEGMENTS });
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
                    eps,
                    a,
                    b,
                    bounds: bounds([a, b]),
                    // A sketch curve is the model's: a reference part hides it only as it hides the model.
                    sees_through_reference: !scene.reference_hides_model,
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

    #[test]
    fn occlusion_reservations_only_charge_work_actually_done() {
        let global = AtomicUsize::new(4099);
        let progress = Stage::new("dxf_occlusion", 2);
        let spent_out = Refused::Steps { pieces: 2, limit: 4099 };
        {
            let mut first = Budget::new(&global, &progress, spent_out);
            first.spend().unwrap();
            // A second worker can reserve just the last three tokens.
            {
                let mut second = Budget::new(&global, &progress, spent_out);
                second.spend().unwrap();
                second.spend().unwrap();
                assert_eq!(global.load(Ordering::Relaxed), 0);
            }
            assert_eq!(global.load(Ordering::Relaxed), 1);
        }
        assert_eq!(global.load(Ordering::Relaxed), 4096);

        // One short sketch per reservation used to exhaust the entire pool on the first run.
        for _ in 0..4096 {
            Budget::new(&global, &progress, spent_out).spend().unwrap();
        }
        assert_eq!(Budget::new(&global, &progress, spent_out).spend(), Err(spent_out));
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
        });
        let parts = [Part { points, closed: true, on_top: false }];
        let paths = drawing(&scene, &parts, &view).unwrap().sketch;
        assert!(paths.iter().any(|p| p.hidden));
        assert!(paths.iter().any(|p| !p.hidden));
        assert!(paths.iter().all(|p| !p.closed));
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
                let (visible, _) = drawing_from(&scene, &index, &[], &View::from_camera(&cam), false, false, None).unwrap();
                let mut expected = expected;
                assert!(expected.iter().any(|(.., hidden)| *hidden), "yaw={yaw}, pitch={pitch}, fov={fov}: the boxes hide each other");
                expected.retain(|(.., hidden)| !hidden);
                assert_eq!(canonical(visible.lines), expected, "yaw={yaw}, pitch={pitch}, fov={fov}");
            }
        }
    }

    /// Boxes of [`box_mesh`]'s kind, `mesh` stretched to each `(corner, size)`, all their edges drawn and
    /// each line naming its owner.
    fn boxes(mesh: &Mesh, placed: &[(Vec3, Vec3)]) -> Scene {
        let stretched = |(corner, size): &(Vec3, Vec3)| {
            let at = |p: &Vec3| Vec3::new(corner.x + size.x * p.x / 8., corner.y + size.y * p.y / 6., corner.z + size.z * p.z / 3.);
            let mut mesh = mesh.clone();
            mesh.positions = mesh.positions.iter().map(at).collect();
            mesh.edges = mesh.edges.iter().map(|edge| edge.iter().map(at).collect()).collect();
            Arc::new(mesh)
        };
        let placement = |mesh: usize| Placement {
            mesh,
            transform: solidcraft_doc::IDENTITY,
            edge_clips: Default::default(),
            silhouette_clips: Vec::new(),
            visibility: vec![true; 12],
            tangent: Vec::new(),
            joins: Vec::new(),
            reference: false,
        };
        Scene {
            meshes: placed.iter().map(stretched).collect(),
            placements: (0..placed.len()).map(placement).collect(),
            triangles: 12 * placed.len(),
            bytes: 0,
            sources: true,
            reference_hides_model: true,
        }
    }

    /// Twenty bars along X with twenty across them on top, 5 mm clear: each long edge crosses many bars.
    fn crossed_bars() -> Vec<(Vec3, Vec3)> {
        let (along, across) = (Vec3::new(2000., 20., 20.), Vec3::new(20., 2000., 20.));
        (0..20).flat_map(|i| [(Vec3::new(0., 100. * i as f64, 0.), along), (Vec3::new(100. * i as f64, 0., 25.), across)]).collect()
    }

    fn corner_view() -> View {
        View::from_camera(&Camera { target: Vec3::new(1000., 1000., 0.), yaw: 0.8, pitch: 0.6, fov: 0., distance: 9000., ..Default::default() })
    }

    /// The triangles of a solid that face away hide nothing the ones toward the viewer don't: bars drawn
    /// as solids come out as they do when every triangle is tested (as an imported mesh's are), for less
    /// than three quarters of the work (#39491). An open mesh, or one inside out, is no solid.
    #[test]
    fn a_solids_far_side_is_not_tested_and_its_lines_stay() {
        let solid = boxes(&box_mesh(), &crossed_bars());
        let every = boxes(&Mesh { display_only_edges: true, ..box_mesh() }, &crossed_bars());
        let (ours, all) = (drawing(&solid, &[], &corner_view()).unwrap(), drawing(&every, &[], &corner_view()).unwrap());
        assert!(all.lines.iter().any(|l| l.hidden) && all.lines.iter().any(|l| !l.hidden));
        assert_eq!(canonical(ours.lines), canonical(all.lines));
        assert!(4 * ours.work < 3 * all.work, "{} against {}", ours.work, all.work);

        let made = |mesh: Mesh| Shared::new(&Arc::new(mesh), 1e-7, &Stage::new("dxf_index", 1)).unwrap().solid;
        assert!(made(box_mesh()));
        let mut open = box_mesh();
        open.triangles.pop();
        assert!(!made(open));
        let mut inside_out = box_mesh();
        inside_out.triangles.iter_mut().for_each(|t| t.reverse());
        assert!(!made(inside_out));
    }

    /// Cubes in a row along the line of sight of an isometric view (#39491): the edges of the one behind
    /// run along the sides the front one's triangles share, and rounding puts such a line outside both.
    /// All of it stays hidden, though the front cube's far side, which used to cover it, is not tested.
    #[test]
    fn a_line_along_a_side_two_triangles_share_stays_hidden() {
        use std::f64::consts::FRAC_PI_4;
        for yaw in [FRAC_PI_4, -FRAC_PI_4, 3. * FRAC_PI_4, -3. * FRAC_PI_4] {
            let cam = Camera { target: Vec3::ZERO, yaw, pitch: 0.615_479_708_670_387_3, fov: 0., distance: 500., ..Default::default() };
            let toward = cam.basis().2;
            // Of a cube `side` across from `corner`: where its corner nearest the viewer lies.
            let nearest = |side: f64| Vec3::new(if toward.x > 0. { side } else { 0. }, if toward.y > 0. { side } else { 0. }, side);
            for step in 0..40 {
                let back = 30. + 1.7 * f64::from(step);
                let away = Vec3::new(back * toward.x.signum(), back * toward.y.signum(), back);
                let behind = nearest(20.) - away - nearest(4.);
                let placed = [(Vec3::ZERO, Vec3::new(20., 20., 20.)), (behind, Vec3::new(4., 4., 4.))];
                let lines = drawing(&boxes(&box_mesh(), &placed), &[], &View::from_camera(&cam)).unwrap().lines;
                let of_the_one_behind = |l: &&Line| l.owner.is_some_and(|o| o.placement == 1);
                assert!(lines.iter().any(|l| l.hidden), "yaw {yaw}, {back} behind");
                let shown = lines.iter().filter(of_the_one_behind).filter(|l| !l.hidden).collect::<Vec<_>>();
                assert!(shown.is_empty(), "yaw {yaw}, {back} behind: {shown:?}");
            }
        }
    }

    /// A caller that keeps one body's lines gets them as they come with every body's, the stretches it
    /// shares with another body too, and the lines of the bodies that only hide it take no work (#39491).
    #[test]
    fn a_kept_bodys_lines_are_the_same_without_the_others() {
        let mut placed = crossed_bars();
        // On the first bar's end face, so the edges of the two run on along one line.
        let kept = placed.len() as u32;
        placed.push((Vec3::new(2000., 0., 0.), Vec3::new(300., 20., 20.)));
        // And one that lies under the bars, crossed by them.
        placed.push((Vec3::new(500., 510., -30.), Vec3::new(600., 40., 20.)));
        let scene = boxes(&box_mesh(), &placed);
        let index = index(&scene, &[]).unwrap();
        let keep = |owner: Owner| owner.placement >= kept;
        let of = |drawing: &Drawing| {
            let own = drawing.lines.iter().filter(|l| l.owner.is_some_and(keep));
            own.map(|l| (l.owner, [l.a.x, l.a.y, l.b.x, l.b.y].map(f64::to_bits), l.hidden, l.covered)).collect::<Vec<_>>()
        };
        for hidden in [true, false] {
            let (all, _) = drawing_from(&scene, &index, &[], &corner_view(), hidden, false, None).unwrap();
            let (ours, _) = drawing_from(&scene, &index, &[], &corner_view(), hidden, false, Some(&keep)).unwrap();
            assert!(!of(&all).is_empty());
            assert_eq!(of(&ours), of(&all), "hidden {hidden}");
            assert!(4 * ours.work < all.work, "{} against {}", ours.work, all.work);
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
        let lines = |scene: &Scene, index: &Index| canonical(drawing_from(scene, index, &[], &view, true, false, None).unwrap().0.lines);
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

    /// A view of more line pieces than the limit says how many it has, not only that they are too many
    /// (#39491): 4,001 placements of one wire of 1,000 pieces.
    #[test]
    fn a_view_of_too_many_line_pieces_says_how_many_it_has() {
        let mut mesh = Mesh::default();
        mesh.positions = vec![Vec3::ZERO, Vec3::new(1000., 0., 0.), Vec3::new(0., 1000., 0.)];
        mesh.triangles = vec![[0, 1, 2]];
        mesh.edges = vec![(0..=1000).map(|x| Vec3::new(f64::from(x), 0., 0.)).collect()];
        let placement = |i: i32| Placement {
            mesh: 0,
            transform: solidcraft_doc::rigid(Vec3::new(0., 0., f64::from(i)), Vec3::ZERO, Vec3::Z, 0.),
            edge_clips: Default::default(),
            silhouette_clips: Vec::new(),
            visibility: vec![true],
            tangent: Vec::new(),
            joins: Vec::new(),
            reference: false,
        };
        let scene = Scene {
            meshes: vec![Arc::new(mesh)],
            placements: (0..4001).map(placement).collect(),
            triangles: 4001,
            bytes: 0,
            sources: false,
            reference_hides_model: true,
        };
        let refused = drawing(&scene, &[], &corner_view()).err();
        // The wire's 1,000 pieces and the triangle's three outlines, each time.
        assert_eq!(refused, Some(Refused::Segments { pieces: 4001 * 1003, limit: MAX_SEGMENTS }));
    }
}
