//! Cooperative certification of the exact f64 boundary consumed by CPU Path.
//! Coordinates are never tolerance-welded, snapped or repaired. Every shared edge must have
//! identical finite endpoints (ClosedMesh and sheets canonicalise signed zero; declared
//! boxes retain the legacy raw-bit edge policy). Sheets may have manifold boundary
//! edges, concavity and holes; geometric contact is
//! permitted only along the same body's actual shared topological simplex.

mod contact;
mod containment;
mod corners;
mod edges;
mod load;

use super::{Bounds, WorkBudget};
use crate::optical_boundary::key;
pub(super) use crate::optical_boundary::{forbidden_contact, origin_crossing};
use crate::{
    ProductScene,
    job::{self, CancelToken, DielectricBoundary, RaytraceOptions},
};
use cad_values::Vec3;
pub(super) use contact::{origin_on_plane, origin_segment_contact, same_plane};
use std::mem::size_of;

fn invalid(message: &str) -> job::JobError {
    job::JobError::new(job::ErrorCode::InvalidScene, message)
}
fn memory() -> job::JobError {
    job::JobError::new(job::ErrorCode::LimitExceeded, "CPU glass certification memory exceeds admission")
}
fn reserved<T>(n: usize) -> job::Result<Vec<T>> {
    let mut values = Vec::new();
    values.try_reserve_exact(n).map_err(|_| job::JobError::new(job::ErrorCode::AllocationFailed, "CPU glass certification allocation failed"))?;
    if values.capacity() != n {
        return Err(memory());
    }
    Ok(values)
}
fn target_key(p: Vec3, medium: usize, options: &RaytraceOptions) -> job::Result<[u64; 3]> {
    let input = options.dielectrics.get(medium).ok_or_else(|| invalid("CPU glass coordinate target"))?;
    Ok(if input.boundary == DielectricBoundary::ClosedBox { [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()] } else { key(p) })
}

#[derive(Clone, Copy)]
struct Face {
    p: [Vec3; 3],
    medium: usize,
}
#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Edge {
    medium: usize,
    a: [u64; 3],
    b: [u64; 3],
    face: usize,
    forward: bool,
}
#[derive(Clone, Copy)]
pub(super) struct Region {
    pub bounds: Bounds,
    pub parent: Option<usize>,
    begin: usize,
    end: usize,
    pub primitive_begin: usize,
    pub primitive_end: usize,
}
impl Default for Region {
    fn default() -> Self {
        Self { bounds: Bounds::empty(), parent: None, begin: 0, end: 0, primitive_begin: 0, primitive_end: 0 }
    }
}
#[derive(Clone, Copy)]
enum Stage {
    Index,
    Load,
    BoxAxes,
    Edges,
    Sort,
    Pairs,
    Connected,
    CornerInit,
    CornerEdges,
    CornerRecords,
    VertexLinks,
    ContactBuild,
    Contact,
    Sources,
    Volume,
    Parents,
    WindingA,
    WindingB,
    Done,
}
/// All vectors reserve their admitted exact capacity before preparation begins.
/// Sorting is an iterative merge: a continuation copies at most one edge.
pub(super) struct Task {
    faces: Vec<Face>,
    edges: Vec<Edge>,
    scratch: Vec<Edge>,
    parents: Vec<usize>,
    ranks: Vec<u8>,
    regions: Vec<Region>,
    count: usize,
    stage: Stage,
    vertex_sort: bool,
    medium: usize,
    triangle: usize,
    i: usize,
    width: usize,
    begin: usize,
    left: usize,
    right: usize,
    end: usize,
    out: usize,
    pair: (usize, usize),
    vertex: usize,
    outer: usize,
    inner: usize,
    volume: super::glass_volume::SignedVolume,
    contact_index: Option<crate::optical_boundary::ContactIndex>,
    contact_query: Option<crate::optical_boundary::ContactQuery>,
    winding: i32,
    inside_a: bool,
}
fn selected_count(scene: &ProductScene, options: &RaytraceOptions) -> job::Result<usize> {
    let mut count = 0_usize;
    for input in &options.dielectrics {
        let body = scene.meshes.get(input.body_index).filter(|b| b.name == input.body_name).ok_or_else(|| invalid("CPU glass target changed"))?;
        count = count.checked_add(body.mesh.triangles.len()).ok_or_else(memory)?;
    }
    if count as u64 > options.budget.limits().max_triangles {
        return Err(memory());
    }
    Ok(count)
}
impl Task {
    pub(super) fn required_bytes(scene: &ProductScene, options: &RaytraceOptions) -> job::Result<u64> {
        let n = selected_count(scene, options)?;
        n.checked_mul(size_of::<Face>() + 6 * size_of::<Edge>() + 3 * size_of::<usize>() + 3 * size_of::<u8>())
            .and_then(|n| n.checked_add(size_of::<Self>()))
            .and_then(|n| n.checked_add(options.dielectrics.len() * size_of::<Region>()))
            .and_then(|n| u64::try_from(n).ok())
            .ok_or_else(memory)?
            .checked_add(crate::optical_boundary::ContactIndex::required_bytes(n)?)
            .ok_or_else(memory)
    }
    pub(super) fn new(scene: &ProductScene, options: &RaytraceOptions) -> job::Result<Self> {
        options.validate()?;
        let n = selected_count(scene, options)?;
        let edges = n.checked_mul(3).ok_or_else(memory)?;
        Ok(Self {
            faces: reserved(n)?,
            edges: reserved(edges)?,
            scratch: reserved(edges)?,
            parents: reserved(edges)?,
            ranks: reserved(edges)?,
            regions: {
                let mut regions = reserved(options.dielectrics.len())?;
                regions.resize(options.dielectrics.len(), Region::default());
                regions
            },
            count: options.dielectrics.len(),
            stage: Stage::Index,
            vertex_sort: false,
            medium: 0,
            triangle: 0,
            i: 0,
            width: 1,
            begin: 0,
            left: 0,
            right: 0,
            end: 0,
            out: 0,
            pair: (0, 1),
            vertex: 0,
            outer: 0,
            inner: 0,
            volume: Default::default(),
            contact_index: None,
            contact_query: None,
            winding: 0,
            inside_a: false,
        })
    }
    pub(super) fn ready(&self) -> bool {
        matches!(self.stage, Stage::Done)
    }
    pub(super) fn region(&self, index: usize) -> job::Result<Region> {
        self.regions.get(index).copied().filter(|_| self.ready()).ok_or_else(|| invalid("CPU glass certificate missing"))
    }
    fn root(&self, mut n: usize) -> job::Result<usize> {
        // Union by rank bounds the tree by log2(number of corners). The explicit bound also protects
        // malformed private state; every parent chase is finite and cancellable
        // at the surrounding per-edge continuation.
        for _ in 0..64 {
            let p = *self.parents.get(n).ok_or_else(|| invalid("CPU glass component index"))?;
            if p == n {
                return Ok(n);
            }
            n = p;
        }
        Err(invalid("CPU glass component chain exceeds its bounded certificate"))
    }
    fn join(&mut self, ra: usize, rb: usize) -> job::Result<()> {
        if ra != rb {
            let ar = *self.ranks.get(ra).ok_or_else(|| invalid("CPU glass union rank"))?;
            let br = *self.ranks.get(rb).ok_or_else(|| invalid("CPU glass union rank"))?;
            let (keep, merge) = if ar < br { (rb, ra) } else { (ra, rb) };
            *self.parents.get_mut(merge).ok_or_else(|| invalid("CPU glass union index"))? = keep;
            if ar == br {
                let r = self.ranks.get_mut(keep).ok_or_else(|| invalid("CPU glass union rank"))?;
                *r = r.checked_add(1).ok_or_else(|| invalid("CPU glass union rank overflow"))?;
            }
        }
        Ok(())
    }

    pub(super) fn step(&mut self, scene: &ProductScene, options: &RaytraceOptions, work: &mut WorkBudget, cancel: &CancelToken) -> job::Result<()> {
        work.tick(cancel).map_err(super::image::error)?;
        match self.stage {
            Stage::Index => self.step_index(scene, options)?,
            Stage::Load => self.step_load(scene, options)?,
            Stage::BoxAxes => self.step_box_axes(options)?,
            Stage::Edges => self.step_edges(options)?,
            Stage::Sort => self.step_sort()?,
            Stage::Pairs => self.step_pairs(options)?,
            Stage::Connected => self.step_connected()?,
            Stage::CornerInit => self.step_corner_init()?,
            Stage::CornerEdges => self.step_corner_edges(options)?,
            Stage::CornerRecords => self.step_corner_records(options)?,
            Stage::VertexLinks => self.step_vertex_links()?,
            Stage::ContactBuild => self.step_contact_build(cancel)?,
            Stage::Contact => self.step_contact(options, cancel)?,
            Stage::Sources => self.step_sources(scene, options)?,
            Stage::Volume => self.step_volume(options)?,
            Stage::Parents => self.step_parents(options)?,
            Stage::WindingA => self.step_winding(false)?,
            Stage::WindingB => self.step_winding(true)?,
            Stage::Done => return Err(invalid("CPU glass certification already complete")),
        }
        Ok(())
    }
    fn finish(&mut self) {
        self.stage = Stage::Done;
        self.faces = Vec::new();
        self.edges = Vec::new();
        self.scratch = Vec::new();
        self.parents = Vec::new();
        self.ranks = Vec::new();
    }
}
