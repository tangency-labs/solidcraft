//! Export-only mesh instances. Keep one geometry buffer per unambiguous definition, while
//! retaining the current placed body's edge choices (tangent classification can vary after
//! placement). Never modify the document, fuse parts, or share across separate exports.
use solidcraft_geom::prelude::*;
use std::collections::BTreeMap;
use std::mem::size_of;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use cad_values::Vec3;
use solidcraft_doc::{IDENTITY, Mat, ModelBody, ModelState, apply_point, mat_inverse, mat_mul};
use solidcraft_geom::{Aabb3, Mesh};
use solidcraft_kernel::hlr::SilhouetteClip;
use solidcraft_kernel::{KernelError, map_with_local_pools};

use super::Refused;
use super::progress::Stage;
use crate::params::bad;
use crate::{Result, Session};

#[cfg(not(target_arch = "wasm32"))]
pub(crate) const WORKERS: usize = 8;
#[cfg(target_arch = "wasm32")]
pub(crate) const WORKERS: usize = 1;
/// The most threads [`every_core`] gives.
const MOST_CORES: usize = 64;

/// The threads work that holds nothing past its own item runs on: every core the process may use,
/// at least 1 and at most 64. Meshing a view's bodies and projecting them keep each item's result
/// (the meshes stay within their byte budget whatever the count), so like hidden lines they need no
/// cap of [`WORKERS`]: the result is the same on any number of threads. The browser build keeps
/// [`WORKERS`].
pub(crate) fn every_core() -> usize {
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::thread::available_parallelism().map_or(1, usize::from).clamp(1, MOST_CORES)
    }
    #[cfg(target_arch = "wasm32")]
    {
        WORKERS
    }
}

/// The positions of `weights`, the heaviest first (ties in order): the order workers take jobs
/// in, so the longest start at once and none is left to run alone at the end.
pub(crate) fn heaviest_first(weights: impl Iterator<Item = usize>) -> Vec<usize> {
    let weights: Vec<usize> = weights.collect();
    let mut order: Vec<usize> = (0..weights.len()).collect();
    order.sort_by_key(|&k| std::cmp::Reverse(weights.get(k).copied().unwrap_or(0)));
    order
}
const MESH_MIB: usize = 512;
const MESH_BYTES: usize = MESH_MIB * 1024 * 1024;

/// The mesh buffers a scene may hold: half the memory this computer has free now, and never less
/// than [`MESH_BYTES`] (all of it where the free memory can't be read). A large model's view takes
/// what the computer can give it, not a fixed amount (#33179).
pub(crate) fn mesh_budget() -> usize {
    let free = solidcraft_kernel::available_memory_bytes().map_or(0, |bytes| usize::try_from(bytes / 2).unwrap_or(usize::MAX));
    free.max(MESH_BYTES)
}
const MAX_BODIES: usize = 100_000;

/// An edge's drawable heights along a jog, measured along `axis` from `origin`.
#[derive(Clone)]
pub(crate) struct EdgeClip {
    pub origin: Vec3,
    pub axis: Vec3,
    pub kept: Vec<[f64; 2]>,
    pub line_heights: Option<[f64; 2]>,
}

impl EdgeClip {
    /// The intervals of a straight edge, as fractions from its start to its end.
    pub fn line_ranges(&self) -> Option<Vec<[f64; 2]>> {
        let [start, end] = self.line_heights?;
        let fraction = |height: f64| ((height - start) / (end - start)).clamp(0.0, 1.0);
        Some(if start < end {
            self.kept.iter().map(|&[lo, hi]| [fraction(lo), fraction(hi)]).collect()
        } else {
            self.kept.iter().rev().map(|&[lo, hi]| [fraction(hi), fraction(lo)]).collect()
        })
    }
}

#[derive(Clone)]
pub(crate) struct Placement {
    pub mesh: usize,
    pub transform: Mat,
    /// Per edge: whether it is drawn.
    pub visibility: Vec<bool>,
    /// Edges clipped before their lines take part in visibility and coincidence.
    pub edge_clips: BTreeMap<usize, EdgeClip>,
    /// Coplanar jog spans clipped from apparent contours before occlusion.
    pub silhouette_clips: Vec<SilhouetteClip>,
    /// Per edge, when sources are asked for: whether it is a tangent edge.
    pub tangent: Vec<bool>,
    /// The pairs of faces every edge between which is drawn, sorted.
    pub joins: Vec<[u32; 2]>,
    /// A reference part: its lines merge apart from the model's, as both are drawn.
    pub reference: bool,
    /// Its own lines are left out: it hides what is behind it, and a line under one of its own is
    /// drawn in that one's place.
    pub edgeless: bool,
}
#[derive(Clone)]
pub(crate) struct Scene {
    pub meshes: Vec<Arc<Mesh>>,
    pub placements: Vec<Placement>,
    pub triangles: usize,
    pub bytes: usize,
    /// Whether each line keeps its source ([`Ask::sources`]).
    pub sources: bool,
    /// Whether reference parts cover the model's lines, as every part does unless told otherwise.
    /// Their own lines are always tested against everything.
    pub reference_hides_model: bool,
}

/// What a caller asks of the meshes besides the chord. The view DXF asks at most for
/// `tangent_joins`, which leaves those edges out.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Ask {
    /// Draw the edges where faces meet smoothly too.
    pub tangent_edges: bool,
    /// Each line keeps its placement and its edge or silhouette face.
    pub sources: bool,
    /// A join whose faces only share a tangent plane (a fillet's boundary, a plane tangent to a
    /// cylinder) is a tangent edge too, as a drawing view counts them (#24560); otherwise only the
    /// smooth joins the shaded view leaves out are.
    pub tangent_joins: bool,
}

impl Scene {
    /// How many triangles the drawing's meshes hold, for the export's reply.
    pub(crate) fn triangle_count(&self) -> usize {
        self.triangles
    }
}

struct Group {
    first: usize,
    inverse: Mat,
}

/// A shown body as a view places it ([`placed`]).
pub(crate) struct Placed<'a> {
    pub body: &'a ModelBody,
    /// The placements that share one copy of the geometry: their group's first body's, at identity.
    pub group: usize,
    /// It is its group's first body, whose geometry the group shares.
    pub first: bool,
    /// Where it is from its group's first body: identity for the first, a rigid motion for the rest.
    pub transform: Mat,
}

/// The meshes bodies were meshed to lately, kept for the next scene that meshes one of them again,
/// unchanged and at the same tolerance: after a design change, a drawing's views mesh only the
/// bodies it changed. An entry holds a copy of its body (its records are shared, not copied) and is
/// found only for the very same body ([`solidcraft_kernel::Body::same`]: the same record, split lines
/// and mesh) showing the same placement of a shared display, so the mesh it gives is the one
/// meshing would make. Looked up by the body's display cell first, which a body the design holds
/// unchanged keeps. At most [`KEPT_MESH_BYTES`], the oldest going first.
#[derive(Default)]
pub(crate) struct KeptMeshes {
    kept: Vec<KeptMesh>,
    bytes: usize,
    /// What finds the lines of the last scene's meshes, kept for the next scene that holds them.
    pub index: super::scene::KeptIndex,
}

struct KeptMesh {
    cell: usize,
    body: solidcraft_kernel::Body,
    /// Where a placed copy shows its original's display ([`solidcraft_kernel::Body::display_share`]).
    shown_at: Option<[[f64; 4]; 4]>,
    tolerance: solidcraft_kernel::MeshTolerance,
    mesh: Arc<Mesh>,
    bytes: usize,
}

/// The heap the meshes [`KeptMeshes`] keeps may hold at most.
const KEPT_MESH_BYTES: usize = 256 << 20;

/// Where `body` shows a display it shares, when it is a placed copy.
fn shown_at(body: &ModelBody) -> Option<[[f64; 4]; 4]> {
    body.body.display_share().map(|(_, at)| at)
}

impl KeptMesh {
    /// Whether this is the mesh of `body` at `tolerance`, `body`'s display cell at `cell`.
    fn of(&self, cell: usize, body: &solidcraft_kernel::Body, shown: Option<[[f64; 4]; 4]>, tolerance: &solidcraft_kernel::MeshTolerance) -> bool {
        self.cell == cell && self.tolerance == *tolerance && self.shown_at == shown && self.body.same(body)
    }
}

/// The address of `body`'s display cell, which the design keeps for it while it stays as it is.
fn cell_of(body: &ModelBody) -> usize {
    Arc::as_ptr(&body.display_identity()) as *const () as usize
}

/// A short-lived index for one batch. The display cell narrows the search; the full
/// check still distinguishes bodies, placements and tolerances that share an address.
/// Keep the meshes themselves in arrival order for eviction.
struct MeshesByCell<'a>(Vec<(usize, &'a KeptMesh)>);

impl<'a> MeshesByCell<'a> {
    fn new(meshes: &'a [KeptMesh]) -> Self {
        let mut entries: Vec<_> = meshes.iter().enumerate().collect();
        entries.sort_unstable_by_key(|(index, mesh)| (mesh.cell, *index));
        Self(entries)
    }

    fn at(&self, cell: usize) -> impl DoubleEndedIterator<Item = (usize, &'a KeptMesh)> + '_ {
        let first = self.0.partition_point(|(_, mesh)| mesh.cell < cell);
        let end = self.0.partition_point(|(_, mesh)| mesh.cell <= cell);
        self.0.iter().take(end).skip(first).copied()
    }

    /// A later matching mesh wins, including within a single batch.
    fn replaces(&self, old: &KeptMesh, from: usize) -> bool {
        self.at(old.cell).rev().take_while(|(i, _)| *i >= from).any(|(_, new)| old.of(new.cell, &new.body, new.shown_at, &new.tolerance))
    }
}

impl KeptMeshes {
    /// For a small view a few direct searches cost less than sorting a whole assembly.
    fn lookup(&self, requests: usize) -> impl Fn(&ModelBody, &solidcraft_kernel::MeshTolerance) -> Option<Arc<Mesh>> + '_ {
        let sorted = (requests > 32).then(|| MeshesByCell::new(&self.kept));
        move |body, tolerance| {
            let (cell, shown) = (cell_of(body), shown_at(body));
            let matches = |k: &&KeptMesh| k.of(cell, &body.body, shown, tolerance);
            let kept = match &sorted {
                Some(index) => index.at(cell).map(|(_, mesh)| mesh).find(matches),
                None => self.kept.iter().find(matches),
            };
            kept.map(|k| k.mesh.clone())
        }
    }

    /// Keeps `made`, each in place of what was kept for the same body and tolerance, within
    /// [`KEPT_MESH_BYTES`]: the oldest go first, and a mesh larger than that is not kept.
    fn keep(&mut self, mut made: Vec<KeptMesh>) {
        made.retain(|mesh| mesh.bytes <= KEPT_MESH_BYTES);
        if made.is_empty() {
            return;
        }
        let incoming = MeshesByCell::new(&made);
        self.kept.retain(|old| !incoming.replaces(old, 0));
        let keep: Vec<_> = made.iter().enumerate().map(|(i, mesh)| !incoming.replaces(mesh, i + 1)).collect();
        self.kept.extend(made.into_iter().zip(keep).filter_map(|(mesh, keep)| keep.then_some(mesh)));
        self.bytes = self.kept.iter().map(|k| k.bytes).fold(0, usize::saturating_add);
        let mut first = 0;
        while self.bytes > KEPT_MESH_BYTES
            && let Some(old) = self.kept.get(first)
        {
            self.bytes -= old.bytes;
            first += 1;
        }
        self.kept.drain(..first);
    }

    /// The heap the kept meshes hold, as [`buffer_bytes`] counts it.
    pub(crate) fn bytes(&self) -> usize {
        self.bytes
    }

    /// Lets go of the oldest meshes until those kept hold at most `most` bytes.
    pub(crate) fn trim(&mut self, most: usize) {
        let mut first = 0;
        while self.bytes > most
            && let Some(old) = self.kept.get(first)
        {
            self.bytes -= old.bytes;
            first += 1;
        }
        self.kept.drain(..first);
    }

    /// Lets go of the meshes of bodies `state` no longer holds as they were.
    pub(crate) fn only_of(&mut self, state: &ModelState) {
        let cells: std::collections::BTreeSet<usize> = state.bodies.iter().map(cell_of).collect();
        self.kept.retain(|k| cells.contains(&k.cell));
        self.bytes = self.kept.iter().map(|k| k.bytes).fold(0, usize::saturating_add);
    }

    /// How many meshes are kept.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.kept.len()
    }
}

struct Prepared {
    visibility: Vec<bool>,
    tangent: Vec<bool>,
    joins: Vec<[u32; 2]>,
    triangle_count: usize,
}

pub(super) fn claim(counter: &AtomicUsize, amount: usize, limit: usize) -> bool {
    let mut old = counter.load(Ordering::Relaxed);
    loop {
        let Some(next) = old.checked_add(amount).filter(|n| *n <= limit) else { return false };
        match counter.compare_exchange_weak(old, next, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return true,
            Err(current) => old = current,
        }
    }
}

// Charge the projection for the same geometry whether the mesh came from
// the cache or was just made. The cache accounts for any flags it retains.
fn buffer_bytes(m: &Mesh) -> usize {
    m.positions.capacity() * size_of::<Vec3>()
        + m.normals.capacity() * size_of::<Vec3>()
        + m.triangles.capacity() * size_of::<[u32; 3]>()
        + m.tri_face.capacity() * size_of::<u32>()
        + polyline_bytes(&m.edges)
}

pub(super) fn kept_buffer_bytes(m: &Mesh) -> usize {
    m.heap_bytes()
}

fn polyline_bytes(edges: &Vec<Vec<Vec3>>) -> usize {
    edges.capacity() * size_of::<Vec<Vec3>>() + edges.iter().map(|line| line.capacity() * size_of::<Vec3>()).sum::<usize>()
}

fn adjacency_bytes(adjacency: &Vec<Vec<u32>>) -> usize {
    adjacency.capacity() * size_of::<Vec<u32>>() + adjacency.iter().map(|faces| faces.capacity() * size_of::<u32>()).sum::<usize>()
}

struct SharedEdges {
    // A cached mesh already owns its adjacency. A one-use mesh lends it here.
    adjacency: Option<Vec<Vec<u32>>>,
    workspace: usize,
}

// The mesh buffers required by projection take precedence over optional edge reuse.
struct MeshBudget {
    limit: usize,
    geometry: usize,
    adjacency: usize,
    shared: BTreeMap<usize, SharedEdges>,
}

impl MeshBudget {
    fn new(limit: usize) -> Self {
        Self { limit, geometry: 0, adjacency: 0, shared: BTreeMap::new() }
    }

    fn retain(&mut self, bytes: usize, group: usize, shared: Option<(usize, SharedEdges)>) -> bool {
        let Some(geometry) = self.geometry.checked_add(bytes).filter(|&n| n <= self.limit) else { return false };
        self.geometry = geometry;
        if self.adjacency > self.limit - geometry {
            self.shared.clear();
            self.adjacency = 0;
        }
        if let Some((bytes, edges)) = shared
            && bytes <= self.remaining()
        {
            self.shared.insert(group, edges);
            self.adjacency += bytes;
        }
        true
    }

    fn remaining(&self) -> usize {
        self.limit - self.geometry - self.adjacency
    }
}

fn trim_mesh(mesh: &mut Arc<Mesh>, share: bool) -> Option<(usize, SharedEdges)> {
    // A unique mesh can shed all display metadata. Never clone a shared one to trim it.
    let adjacency = Arc::get_mut(mesh).map(|m| {
        m.seams = Vec::new();
        m.smooth_edges = Vec::new();
        m.tangent_edges = Vec::new();
        m.sharp_edges = Vec::new();
        std::mem::take(&mut m.edge_faces)
    });
    let faces = adjacency.as_ref().unwrap_or(&mesh.edge_faces);
    if !share || faces.len() != mesh.edges.len() {
        return None;
    }
    // Charge the adjacency even if the original cache already holds it.
    let bytes = adjacency_bytes(faces);
    let workspace = polyline_bytes(&mesh.edges) + bytes + 4 * mesh.edges.len();
    Some((bytes, SharedEdges { adjacency, workspace }))
}

fn rigid(m: &Mat) -> bool {
    if m.iter().flatten().any(|v| !v.is_finite()) || m.iter().zip([0., 0., 0., 1.]).any(|(c, w)| (c[3] - w).abs() > 1e-10) {
        return false;
    }
    let axes = [Vec3::new(m[0][0], m[0][1], m[0][2]), Vec3::new(m[1][0], m[1][1], m[1][2]), Vec3::new(m[2][0], m[2][1], m[2][2])];
    let [x, y, z] = axes;
    (x.len2() - 1.).abs() < 1e-9
        && (y.len2() - 1.).abs() < 1e-9
        && (z.len2() - 1.).abs() < 1e-9
        && x.dot(y).abs() < 1e-9
        && x.dot(z).abs() < 1e-9
        && y.dot(z).abs() < 1e-9
        && (x.cross(y).dot(z) - 1.).abs() < 1e-9
}

/// The export meshes of the bodies of `world` that `shown` keeps, at the chord `tolerance`, with
/// what `ask` asks for. Errors name the command `cmd`; a refusal says what `says` makes of it, and
/// a body the kernel can't mesh comes back as the kernel's error.
pub(crate) fn prepare(
    s: &Session,
    world: &ModelState,
    cmd: &str,
    tolerance: f64,
    ask: Ask,
    shown: impl Fn(&ModelBody) -> bool,
    says: fn(Refused) -> String,
) -> Result<Scene> {
    let items = placed(s, world, shown, cmd)?;
    prepare_placed(&items, cmd, tolerance, ask, says)
}

/// The export meshes of already placed bodies, including a drawing view's cut geometry.
pub(crate) fn prepare_placed(items: &[Placed<'_>], cmd: &str, tolerance: f64, ask: Ask, says: fn(Refused) -> String) -> Result<Scene> {
    prepare_limited(items, cmd, tolerance, ask, says, mesh_budget(), None, tessellate)
}

/// [`prepare_placed`], meshing only the bodies `kept` holds no mesh of, and keeping what it meshes there.
pub(crate) fn prepare_placed_kept(
    items: &[Placed<'_>],
    cmd: &str,
    tolerance: f64,
    ask: Ask,
    says: fn(Refused) -> String,
    kept: &mut KeptMeshes,
) -> Result<Scene> {
    prepare_limited(items, cmd, tolerance, ask, says, mesh_budget(), Some(kept), tessellate)
}

fn prepare_limited(
    items: &[Placed<'_>],
    cmd: &str,
    tolerance: f64,
    ask: Ask,
    says: fn(Refused) -> String,
    limit: usize,
    kept: Option<&mut KeptMeshes>,
    make: impl Fn(&Placed<'_>, &solidcraft_kernel::MeshTolerance) -> solidcraft_kernel::Result<Mesh> + Sync,
) -> Result<Scene> {
    let progress = Stage::new("dxf_meshes", items.len());
    // Share the actual buffers with the drawing cache. Do not stage a whole second
    // assembly before enforcing the cache budget. One-shot exports stage nothing.
    let made = Mutex::new(Vec::new());
    let staged = AtomicUsize::new(0);
    let found = kept.as_deref().map(|cache| cache.lookup(items.len()));
    let mesh_body = |item: &Placed<'_>, tolerance: &solidcraft_kernel::MeshTolerance| -> solidcraft_kernel::Result<Arc<Mesh>> {
        if let Some(mesh) = found.as_ref().and_then(|lookup| lookup(item.body, tolerance)) {
            return Ok(mesh);
        }
        let mesh = Arc::new(make(item, tolerance)?);
        if found.is_some() {
            let bytes = kept_buffer_bytes(&mesh);
            if claim(&staged, bytes, KEPT_MESH_BYTES)
                && let Ok(mut made) = made.lock()
            {
                made.push(KeptMesh {
                    cell: cell_of(item.body),
                    body: item.body.body.clone(),
                    shown_at: shown_at(item.body),
                    tolerance: *tolerance,
                    bytes,
                    mesh: mesh.clone(),
                });
            }
        }
        Ok(mesh)
    };
    let mut firsts = Vec::new();
    let mut followers = Vec::new();
    let mut mesh_jobs = Vec::new();
    let mut keeps_adjacency = vec![false; items.len()];
    for (index, item) in items.iter().enumerate() {
        if item.first {
            firsts.push(index);
        } else if let Some(&first) = firsts.get(item.group)
            && let Some(source) = items.get(first)
            && shares_edge_order(source.body, item.body)
        {
            keeps_adjacency[first] = true;
            followers.push(index);
            continue;
        }
        mesh_jobs.push(index);
    }

    let bytes = AtomicUsize::new(0);
    // Scenes with no eligible copies only need the atomic geometry reservation.
    let budget = (!followers.is_empty()).then(|| Mutex::new(MeshBudget::new(limit)));
    let tolerance = solidcraft_kernel::MeshTolerance { chord: tolerance, angle: Some(solidcraft_kernel::DISPLAY_ANGLE) };
    let mut prepared: Vec<Option<Prepared>> = (0..items.len()).map(|_| None).collect();
    let mut meshes: Vec<Option<Arc<Mesh>>> = (0..firsts.len()).map(|_| None).collect();
    // The bodies with the most faces start first: one large body meshed last would keep the scene
    // waiting on it alone while the other workers have finished.
    let order = heaviest_first(mesh_jobs.iter().map(|&index| items.get(index).map_or(0, |item| item.body.body.face_count())));
    let mesh_jobs: Vec<usize> = order.into_iter().filter_map(|k| mesh_jobs.get(k).copied()).collect();
    let job = |&index: &usize| -> solidcraft_kernel::Result<std::result::Result<(Prepared, Option<Arc<Mesh>>), Refused>> {
        if let Err(refused) = progress.check() {
            return Ok(Err(refused));
        }
        let Some(item) = items.get(index) else { return Ok(Err(Refused::Invalid("missing export body"))) };
        let mut mesh = mesh_body(item, &tolerance)?;
        let edges = prepared_edges(&item.body.body, &mesh, mesh.triangle_count(), ask);
        let geometry = if item.first {
            let shared = trim_mesh(&mut mesh, keeps_adjacency.get(index) == Some(&true));
            let geometry = buffer_bytes(&mesh);
            let retained = if let Some(budget) = &budget {
                let Ok(mut budget) = budget.lock() else { return Ok(Err(Refused::Invalid("mesh budget unavailable"))) };
                budget.retain(geometry, item.group, shared)
            } else {
                claim(&bytes, geometry, limit)
            };
            if !retained {
                return Ok(Err(Refused::MeshBuffers(limit >> 20)));
            }
            Some(mesh)
        } else {
            None
        };
        if let Err(refused) = progress.advance(1) {
            return Ok(Err(refused));
        }
        Ok(Ok((edges, geometry)))
    };
    let mut results: Vec<_> = mesh_jobs.iter().copied().zip(map_with_local_pools(&mesh_jobs, every_core(), job)).collect();
    // Read in the bodies' order, so a failure is named as it was whichever body started first.
    results.sort_by_key(|(index, _)| *index);
    for (index, result) in results {
        let (edges, geometry) = result?.map_err(|e| bad(cmd, says(e)))?;
        if let Some(mesh) = geometry
            && let Some(item) = items.get(index)
            && let Some(slot) = meshes.get_mut(item.group)
        {
            *slot = Some(mesh);
        }
        if let Some(slot) = prepared.get_mut(index) {
            *slot = Some(edges);
        }
    }
    let budget = budget.map(Mutex::into_inner).transpose().map_err(|_| bad(cmd, "mesh budget unavailable"))?;
    let workers = WORKERS.min(followers.len()).max(1);
    let workspace_per_worker = budget.as_ref().map_or(0, |b| b.remaining() / workers);
    for (index, result) in followers.iter().copied().zip(map_with_local_pools(&followers, workers, |&index| {
        if let Err(refused) = progress.check() {
            return Ok(Err(refused));
        }
        let Some(item) = items.get(index) else { return Ok(Err(Refused::Invalid("missing export body"))) };
        let Some(source) = meshes.get(item.group).and_then(Option::as_ref) else {
            return Ok(Err(Refused::Invalid("missing export geometry")));
        };
        let reuse = budget.as_ref().and_then(|b| b.shared.get(&item.group)).filter(|edges| edges.workspace <= workspace_per_worker);
        let edges = if let Some(reuse) = reuse {
            // The group's triangles already represent this placement in the projection.
            // Reclassify only its edges: seams and authored splits are evaluated in place.
            let mut mesh = Mesh {
                edges: source.edges.iter().map(|line| line.iter().map(|point| apply_point(&item.transform, *point)).collect()).collect(),
                edge_faces: reuse.adjacency.as_ref().unwrap_or(&source.edge_faces).clone(),
                ..Mesh::default()
            };
            item.body.body.flag_mesh_edges(&mut mesh);
            prepared_edges(&item.body.body, &mesh, source.triangle_count(), ask)
        } else {
            let mesh = mesh_body(item, &tolerance)?;
            prepared_edges(&item.body.body, &mesh, mesh.triangle_count(), ask)
        };
        if let Err(refused) = progress.advance(1) {
            return Ok(Err(refused));
        }
        Ok(Ok(edges))
    })) {
        let edges = result?.map_err(|e| bad(cmd, says(e)))?;
        if let Some(slot) = prepared.get_mut(index) {
            *slot = Some(edges);
        }
    }
    let meshes = meshes.into_iter().map(|m| m.ok_or_else(|| bad(cmd, "missing export geometry"))).collect::<Result<Vec<_>>>()?;
    let mut placements = Vec::with_capacity(items.len());
    let mut triangles = 0usize;
    for (item, p) in items.iter().zip(prepared) {
        let p = p.ok_or_else(|| bad(cmd, "missing export edge flags"))?;
        if meshes.get(item.group).is_none_or(|m| m.edges.len() != p.visibility.len()) {
            return Err(bad(cmd, "placed edge identity changed"));
        }
        triangles = triangles.saturating_add(p.triangle_count);
        placements.push(Placement {
            mesh: item.group,
            transform: item.transform,
            visibility: p.visibility,
            edge_clips: BTreeMap::new(),
            silhouette_clips: Vec::new(),
            tangent: p.tangent,
            joins: p.joins,
            reference: false,
            edgeless: false,
        });
    }
    let bytes = budget.map_or_else(|| bytes.load(Ordering::Relaxed), |b| b.geometry);
    drop(found);
    if let Some(kept) = kept {
        kept.keep(made.into_inner().unwrap_or_default());
    }
    Ok(Scene { meshes, placements, triangles, bytes, sources: ask.sources, reference_hides_model: true })
}

fn tessellate(item: &Placed<'_>, tolerance: &solidcraft_kernel::MeshTolerance) -> solidcraft_kernel::Result<Mesh> {
    let mesh = item.body.body.mesh(tolerance)?;
    if mesh.triangle_count() == 0 {
        return Err(KernelError::Invalid(format!("{} has no surface to mesh", item.body.name)));
    }
    Ok(mesh)
}

/// An occurrence's display cells are its definition's. Do not infer edge order from
/// matching names or equal-looking solids; the two bodies must share that definition.
fn shares_edge_order(source: &ModelBody, follower: &ModelBody) -> bool {
    let definition = |body: &ModelBody| body.placed_definition().unwrap_or_else(|| Arc::as_ptr(&body.display_identity()) as *const () as usize);
    source.source_key() != 0
        && source.source_key() == follower.source_key()
        && definition(source) == definition(follower)
        && !source.body.is_mesh()
        && !follower.body.is_mesh()
        && source.body.display_share().is_none()
        && follower.body.display_share().is_none()
}

fn prepared_edges(body: &solidcraft_kernel::Body, mesh: &Mesh, triangle_count: usize, ask: Ask) -> Prepared {
    let (visibility, tangent) = drawn_edges(body, mesh, ask);
    let joins = drawn_joins(mesh, &visibility);
    Prepared { visibility, tangent, joins, triangle_count }
}

/// The bodies of `world` that `shown` keeps, in its order, each placed in a group that shares one
/// copy of its geometry. A definition the model state holds once shares its first placement's
/// geometry with its later ones whose motion from it is rigid; any other placement (a mirror, a
/// scale, a definition held twice, a body with no geometry key such as a section view's cut) is a
/// group of its own, at identity. Errors name `cmd`.
pub(crate) fn placed<'a>(s: &Session, world: &'a ModelState, shown: impl Fn(&ModelBody) -> bool, cmd: &str) -> Result<Vec<Placed<'a>>> {
    let state = s.model.state();
    let mut definitions = BTreeMap::new();
    for body in &state.bodies {
        *definitions.entry((body.component, body.definition_name(), body.feature)).or_insert(0usize) += 1;
    }
    let mut by_definition = BTreeMap::new();
    let mut groups: Vec<Group> = Vec::new();
    let mut items = Vec::new();
    for (index, body) in world.bodies.iter().enumerate().filter(|(_, b)| shown(b)) {
        if items.len() >= MAX_BODIES {
            return Err(bad(cmd, "too many placed bodies"));
        }
        let key = (body.component, body.definition_name(), body.feature);
        // A body with no geometry key may not be its definition's geometry: a section's cut isn't.
        let unambiguous = definitions.get(&key) == Some(&1) && body.geometry_key().is_some();
        let reused = unambiguous
            .then(|| by_definition.get(&key).copied())
            .flatten()
            .and_then(|g: usize| groups.get(g).map(|group| (g, mat_mul(&body.source_transform, &group.inverse))))
            .filter(|(_, m)| rigid(m));
        let (group, transform) = if let Some(reused) = reused {
            reused
        } else {
            let g = groups.len();
            groups.push(Group { first: index, inverse: mat_inverse(&body.source_transform).unwrap_or(IDENTITY) });
            if unambiguous && mat_inverse(&body.source_transform).is_some() {
                by_definition.entry(key).or_insert(g);
            }
            (g, IDENTITY)
        };
        let first = groups.get(group).is_some_and(|g| g.first == index);
        items.push(Placed { body, group, first, transform });
    }
    Ok(items)
}

/// Which of `mesh`'s edges (`body`'s) a view draws, by index, and with `ask.sources` which of them
/// are tangent edges (else none). A tangent edge is a smooth join the shaded view leaves out, and
/// with `ask.tangent_joins` also one whose faces only share a tangent plane, as a fillet's boundary
/// ([`solidcraft_kernel::Body::tangent_joins`]); an authored split never is. Every edge a pick can
/// name is drawn when `ask.tangent_edges` asks for them; otherwise those the shaded view draws
/// that are not tangent edges.
pub(crate) fn drawn_edges(body: &solidcraft_kernel::Body, mesh: &Mesh, ask: Ask) -> (Vec<bool>, Vec<bool>) {
    let joins = if ask.tangent_joins && (ask.sources || !ask.tangent_edges) { body.tangent_joins(mesh) } else { Vec::new() };
    let joined = |i: usize| joins.get(i) == Some(&true);
    let drawn = |i: usize| if ask.tangent_edges { mesh.edge_pickable(i) } else { mesh.shaded_edge_visible(i) && !joined(i) };
    let visibility = (0..mesh.edges.len()).map(drawn).collect();
    let tangent = if ask.sources {
        (0..mesh.edges.len()).map(|i| mesh.edge_pickable(i) && (!mesh.shaded_edge_visible(i) || joined(i))).collect()
    } else {
        Vec::new()
    };
    (visibility, tangent)
}

/// The pairs of faces (smaller first, sorted) every edge between which is drawn: a mesh side
/// between two of them lies on one of those edges.
fn drawn_joins(mesh: &Mesh, visibility: &[bool]) -> Vec<[u32; 2]> {
    let mut all_drawn: BTreeMap<[u32; 2], bool> = BTreeMap::new();
    for (faces, drawn) in mesh.edge_faces.iter().zip(visibility) {
        if let [a, b] = faces.as_slice()
            && a != b
        {
            *all_drawn.entry([*a.min(b), *a.max(b)]).or_insert(true) &= *drawn;
        }
    }
    all_drawn.into_iter().filter_map(|(pair, all)| all.then_some(pair)).collect()
}

pub(super) fn transformed_bounds(mesh: &Mesh, m: &Mat) -> Aabb3 {
    let b = mesh.bounds();
    let mut out = Aabb3::EMPTY;
    for x in [b.min.x, b.max.x] {
        for y in [b.min.y, b.max.y] {
            for z in [b.min.z, b.max.z] {
                out.add(solidcraft_doc::apply_point(m, Vec3::new(x, y, z)));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heaviest_first_keeps_ties_in_order() {
        assert_eq!(heaviest_first([3, 9, 3, 0, 9].into_iter()), vec![1, 4, 0, 2, 3]);
        assert!(heaviest_first(std::iter::empty()).is_empty());
    }
    #[test]
    fn only_proper_rigid_placements_share_geometry() {
        assert!(rigid(&solidcraft_doc::rigid(Vec3::new(1., 2., 3.), Vec3::ZERO, Vec3::Z, 0.7)));
        let mut m = IDENTITY;
        m[0][0] = -1.;
        assert!(!rigid(&m));
        m[0][0] = 2.;
        assert!(!rigid(&m));
        m[0][0] = f64::NAN;
        assert!(!rigid(&m));
    }

    #[test]
    fn optional_adjacency_yields_to_required_mesh_buffers() {
        let first = Mesh { edges: vec![vec![Vec3::ZERO, Vec3::X]], edge_faces: vec![vec![0, 1]], ..Mesh::default() };
        let extra = Mesh { positions: vec![Vec3::ZERO; 4], ..Mesh::default() };
        let mut first = Arc::new(first);
        let shared = trim_mesh(&mut first, true);
        let geometry = kept_buffer_bytes(&first) + kept_buffer_bytes(&extra);
        let mut budget = MeshBudget::new(geometry);
        assert!(budget.retain(kept_buffer_bytes(&first), 0, shared));
        assert!(!budget.shared.is_empty());
        assert!(budget.retain(kept_buffer_bytes(&extra), 1, None));
        assert!(budget.shared.is_empty());
        assert_eq!(budget.geometry, geometry);
        assert_eq!(budget.remaining(), 0);
    }

    #[test]
    fn sharing_and_budget_fallback_produce_the_same_placed_edges() {
        let mut s = Session::default();
        let run = |s: &mut Session, id: &str, p: serde_json::Value| s.execute(id, &p).unwrap();
        let first = run(&mut s, "component.create", serde_json::json!({"name": "Part"}))["occurrence"].as_u64().unwrap();
        run(&mut s, "solid.box", serde_json::json!({"length": 10, "width": 8, "height": 5, "operation": "new"}));
        run(&mut s, "occurrence.copy", serde_json::json!({"occurrence": first, "translate": [30, 0, 0]}));
        run(&mut s, "component.activate", serde_json::json!({"component": 0}));
        let world = s.world_state().unwrap();
        let items = placed(&s, &world, |_| true, "test").unwrap();
        let ask = Ask { tangent_edges: true, sources: true, tangent_joins: true };
        let calls = AtomicUsize::new(0);
        let counted = |item: &Placed<'_>, tolerance: &solidcraft_kernel::MeshTolerance| {
            calls.fetch_add(1, Ordering::Relaxed);
            tessellate(item, tolerance)
        };
        let run_at_limit = |items: &[Placed<'_>], limit| {
            prepare_limited(items, "test", 0.02, ask, |why| why.to_string(), limit, Some(&mut KeptMeshes::default()), counted)
        };
        let reuse = run_at_limit(&items, MESH_BYTES).unwrap();
        assert_eq!(calls.swap(0, Ordering::Relaxed), 1);
        assert_eq!(reuse.placements.len(), 2);
        assert_eq!(reuse.meshes.len(), 1);

        let first = tessellate(&items[0], &solidcraft_kernel::MeshTolerance { chord: 0.02, angle: Some(solidcraft_kernel::DISPLAY_ANGLE) }).unwrap();
        let with_cache = reuse.bytes + adjacency_bytes(&first.edge_faces);
        for limit in [reuse.bytes, with_cache] {
            // The first limit excludes even the adjacency. The second leaves zero worker space.
            let fallback = run_at_limit(&items, limit).unwrap();
            assert_eq!(calls.swap(0, Ordering::Relaxed), 2);
            assert_eq!(fallback.bytes, reuse.bytes);
            assert_eq!(fallback.triangles, reuse.triangles);
            assert_eq!(fallback.meshes.len(), 1);
            assert_eq!(fallback.placements.len(), 2);
            for (a, b) in fallback.placements.iter().zip(&reuse.placements) {
                assert_eq!(a.mesh, b.mesh);
                assert_eq!(a.transform, b.transform);
                assert_eq!(a.visibility, b.visibility);
                assert_eq!(a.tangent, b.tangent);
                assert_eq!(a.joins, b.joins);
            }
        }
        // Both the atomic reservation and the shared budget report the geometry limit.
        for placements in [&items[..1], items.as_slice()] {
            let Err(error) = run_at_limit(placements, reuse.bytes - 1) else { panic!("expected the mesh to exceed its buffer budget") };
            // The refusal names the limit in force, here the test's own, in whole MiB.
            let most = format!("the mesh buffers exceed the {} MiB limit", (reuse.bytes - 1) >> 20);
            assert!(error.to_string().ends_with(&most), "{error}");
        }
    }

    /// A scene's mesh buffers may take half the memory the computer has free, never less than
    /// 512 MiB, and 512 MiB where the free memory can't be read (#33179).
    #[cfg(feature = "solidcore")]
    #[test]
    fn the_mesh_budget_follows_the_free_memory() {
        let budget = |free: Option<u64>| solidcraft_kernel::with_available_memory_for_test(free, mesh_budget);
        assert_eq!(budget(Some(16 << 30)), 8 << 30);
        assert_eq!(budget(Some(100 << 20)), 512 << 20);
        assert_eq!(budget(None), 512 << 20);
    }

    /// Two placements of one part share its first placement's geometry, the second at the move
    /// from it; a body and its mirror image are two groups, each its own first, at identity; a
    /// body left out isn't placed.
    #[test]
    fn placements_share_geometry_and_a_mirror_image_has_its_own() {
        let mut s = Session::default();
        let run = |s: &mut Session, id: &str, p: serde_json::Value| s.execute(id, &p).unwrap();
        let first = run(&mut s, "component.create", serde_json::json!({"name": "Part"}))["occurrence"].as_u64().unwrap();
        run(&mut s, "solid.box", serde_json::json!({"length": 10, "width": 10, "height": 5, "body_name": "Plate", "operation": "new"}));
        run(&mut s, "occurrence.copy", serde_json::json!({"occurrence": first, "translate": [30, 0, 0]}));
        run(&mut s, "component.activate", serde_json::json!({"component": 0}));
        run(
            &mut s,
            "solid.box",
            serde_json::json!({"length": 4, "width": 4, "height": 4, "corner": [0, 30, 0], "body_name": "Block", "operation": "new"}),
        );
        run(&mut s, "solid.mirror", serde_json::json!({"bodies": ["Block"], "plane": "XZ"}));
        let world = s.world_state().unwrap();
        let all = placed(&s, &world, |_| true, "test").unwrap();
        let by_group =
            |name: &str| all.iter().filter(|p| p.body.definition_name() == name).map(|p| (p.group, p.first, p.transform)).collect::<Vec<_>>();
        let plates = by_group("Plate");
        let [(g0, true, t0), (g1, false, t1)] = plates.as_slice() else { panic!("{plates:?}") };
        assert_eq!((g0, *t0), (g1, IDENTITY));
        assert_eq!([t1[3][0], t1[3][1], t1[3][2]], [30., 0., 0.]);
        assert!(rigid(t1));
        let others: Vec<_> = all.iter().filter(|p| p.body.definition_name() != "Plate").map(|p| (p.group, p.first, p.transform)).collect();
        let [(a, true, ta), (b, true, tb)] = others.as_slice() else { panic!("{others:?}") };
        assert!(a != b && a != g0 && b != g0 && *ta == IDENTITY && *tb == IDENTITY, "{others:?}");
        assert_eq!(placed(&s, &world, |b| b.definition_name() != "Plate", "test").unwrap().len(), 2);
    }

    #[test]
    fn a_drawing_shares_mesh_buffers_but_classifies_each_view_separately() {
        let mut s = Session::default();
        let part = s.execute("component.create", &serde_json::json!({"name":"Part"})).unwrap()["occurrence"].as_u64().unwrap();
        s.execute("solid.box", &serde_json::json!({"length":10, "width":8, "height":5, "operation":"new"})).unwrap();
        s.execute("occurrence.copy", &serde_json::json!({"occurrence":part, "translate":[30,0,0]})).unwrap();
        s.execute("component.activate", &serde_json::json!({"component":0})).unwrap();
        let world = s.world_state().unwrap();
        let items = placed(&s, &world, |_| true, "test").unwrap();
        let mut kept = KeptMeshes::default();
        let mut previous = None;
        for tangent_edges in [false, true, false] {
            let ask = Ask { tangent_edges, sources: true, tangent_joins: true };
            let scene = prepare_placed_kept(&items, "test", 0.02, ask, |r| r.to_string(), &mut kept).unwrap();
            let fresh = prepare_placed(&items, "test", 0.02, ask, |r| r.to_string()).unwrap();
            assert_eq!(scene.meshes.len(), 1);
            assert_eq!(scene.placements.len(), 2);
            assert_eq!(scene.bytes, fresh.bytes);
            assert_eq!(scene.triangles, fresh.triangles);
            let mesh = &scene.meshes[0];
            assert!(Arc::ptr_eq(mesh, &kept.kept[0].mesh));
            assert_eq!(kept.bytes(), kept_buffer_bytes(mesh));
            if let Some(prev) = previous.replace(mesh.clone()) {
                assert!(Arc::ptr_eq(&prev, mesh));
            }
            for (a, b) in scene.placements.iter().zip(&fresh.placements) {
                assert_eq!((&a.visibility, &a.tangent, &a.joins), (&b.visibility, &b.tangent, &b.joins));
            }
        }
        kept.trim(0);
        assert_eq!(kept.bytes(), 0);
        assert!(!previous.unwrap().triangles.is_empty());
    }

    /// The meshes made for one scene serve the next: a body the design holds unchanged is not
    /// meshed again, at the same chord, and gives the same scene as meshing it would; a body a
    /// change made anew is meshed, and so is every body at another chord.
    #[test]
    fn a_body_kept_unchanged_is_not_meshed_again() {
        let mut s = Session::default();
        let run = |s: &mut Session, id: &str, p: serde_json::Value| s.execute(id, &p).unwrap();
        run(&mut s, "parameters.change", serde_json::json!({"name": "w", "expression": "4 mm"}));
        run(&mut s, "solid.box", serde_json::json!({"length": 10, "width": 8, "height": 5, "body_name": "Fixed", "operation": "new"}));
        run(
            &mut s,
            "solid.box",
            serde_json::json!({"length": "w", "width": 4, "height": 4, "corner": [0, 30, 0], "body_name": "Sized", "operation": "new"}),
        );
        let ask = Ask { tangent_edges: true, sources: true, tangent_joins: true };
        let calls = AtomicUsize::new(0);
        let counted = |item: &Placed<'_>, tolerance: &solidcraft_kernel::MeshTolerance| {
            calls.fetch_add(1, Ordering::Relaxed);
            tessellate(item, tolerance)
        };
        let mut kept = KeptMeshes::default();
        let scene = |s: &Session, chord: f64, kept: &mut KeptMeshes| {
            let world = s.world_state().unwrap();
            kept.only_of(&world);
            let items = placed(s, &world, |_| true, "test").unwrap();
            let scene = prepare_limited(&items, "test", chord, ask, |why| why.to_string(), MESH_BYTES, Some(kept), counted).unwrap();
            let fresh = prepare_placed(&items, "test", chord, ask, |why| why.to_string()).unwrap();
            for (a, b) in scene.meshes.iter().zip(&fresh.meshes) {
                assert_eq!((&a.positions, &a.triangles, &a.edges), (&b.positions, &b.triangles, &b.edges));
            }
            for (a, b) in scene.placements.iter().zip(&fresh.placements) {
                assert_eq!((&a.visibility, &a.tangent, &a.joins), (&b.visibility, &b.tangent, &b.joins));
            }
            (calls.swap(0, Ordering::Relaxed), scene.triangles == fresh.triangles)
        };
        assert_eq!(scene(&s, 0.02, &mut kept), (2, true));
        assert_eq!(kept.len(), 2);
        assert_eq!(scene(&s, 0.02, &mut kept), (0, true));
        run(&mut s, "parameters.change", serde_json::json!({"name": "w", "expression": "6 mm"}));
        assert_eq!(scene(&s, 0.02, &mut kept), (1, true), "only the box the change made anew");
        assert_eq!(kept.len(), 2, "the old box's mesh went with it");
        assert_eq!(scene(&s, 0.05, &mut kept), (2, true));
    }

    /// A display address alone is not an identity. Exercise both kinds of replacement
    /// (old cache and current batch) before evicting in arrival order.
    #[test]
    fn kept_meshes_replace_only_matching_entries_in_arrival_order() {
        let make = |name: &str| ModelBody::new(name.to_owned(), solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(2., 3., 4.)).unwrap(), 1);
        let a = make("a");
        let b = make("b");
        let fine = solidcraft_kernel::MeshTolerance { chord: 0.01, angle: None };
        let coarse = solidcraft_kernel::MeshTolerance { chord: 0.1, angle: None };
        let entry = |body: &ModelBody, tolerance, bytes| KeptMesh {
            cell: cell_of(body),
            body: body.body.clone(),
            shown_at: shown_at(body),
            tolerance,
            mesh: Arc::new(Mesh::default()),
            bytes,
        };
        let mut kept = KeptMeshes::default();
        let mut collision = entry(&b, fine, 1);
        collision.cell = cell_of(&a);
        let mut placed = entry(&a, fine, 2);
        placed.shown_at = Some(IDENTITY);
        let old = entry(&a, coarse, 3);
        let coarse_mesh = old.mesh.clone();
        kept.keep(vec![collision, placed, old, entry(&a, fine, 4)]);
        let last = entry(&a, fine, 6);
        let winner = last.mesh.clone();
        kept.keep(vec![entry(&a, fine, 5), entry(&b, fine, 7), last, entry(&a, fine, KEPT_MESH_BYTES + 1)]);
        assert_eq!(kept.kept.iter().map(|k| k.bytes).collect::<Vec<_>>(), [1, 2, 3, 7, 6]);
        assert_eq!(kept.bytes(), 19);
        for requests in [1, 128] {
            let find = kept.lookup(requests);
            assert!(Arc::ptr_eq(&find(&a, &fine).unwrap(), &winner));
            assert!(Arc::ptr_eq(&find(&a, &coarse).unwrap(), &coarse_mesh));
            assert!(find(&b, &coarse).is_none());
        }
        kept.trim(13);
        assert_eq!(kept.bytes(), 13);
        assert_eq!(kept.len(), 2);
        kept.keep(vec![entry(&b, coarse, KEPT_MESH_BYTES - 6)]);
        assert_eq!(kept.bytes(), KEPT_MESH_BYTES);
        assert!(Arc::ptr_eq(&kept.kept[0].mesh, &winner));
        let mut state = ModelState::default();
        state.bodies.push(a);
        kept.only_of(&state);
        assert_eq!((kept.len(), kept.bytes()), (1, 6));
    }
}
