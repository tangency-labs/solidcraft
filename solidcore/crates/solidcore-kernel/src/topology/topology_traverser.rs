//! Connected face, wire, face-use and shell traversals with caller-owned marks.
//!
//! Upstream: `source/SMLib/inc/SmTopologyTraverser.h`,
//! `source/SMLib/src/SmTopologyTraverser.cpp`.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`collect_faces`] | `SmTopologyTraverser::CollectFaces`, `sm_CollectFaces` |
//! | [`collect_wire_edges`] | `SmTopologyTraverser::CollectWireEdges`, `sm_CollectWires` |
//! | [`closure_traversal`], [`faceuse_traversal`] | `ClosureTraversal`, `FaceuseTraversal` |
//! | [`closure_traversal_from_both_sides`] | `ClosureTraversalFromBothSides` (fork tangency-labs/smlib@69c5198, WR-584) |
//! | [`remove_shell`], [`faceuse_shell_replacement`] | `RemoveShell`, `FaceuseShellReplacement` |
//! | [`shell_traversal`], `shell_connectivity` (private) | `ShellTraversal`, `sm_ShellConnectivity` |
//! | `whole_shell_from` (crate) | not upstream: `FaceuseTraversal` ended when it has found all a shell holds |
//! | `shell_traversal_to_vertices` (crate) | not upstream: `ShellTraversal` ended when the vertices it is asked about are marked |
//! | [`is_inner_shell`] | `IsInnerShell`, `IsOdd` |
//! | [`has_lamina_edge`] | `SmFace::HasLaminaEdge` (CO-PORTED, `topology.face_p3`; re-exported there) |
//! | [`face_edges`] | `SmFace::GetEdges` (CO-PORTED, `topology.face_p4`, default arguments) |
//!
//! Deviations: stateless constructor/destructor become free functions. Marks are
//! [`Marks`] records alongside one B-rep, one slot per arena index of each kind
//! (upstream keeps the record in the object itself), using the kernel context's counters;
//! pointers become typed ids. Null dereferences and `NoMark` on cyclic traversals
//! return errors. Wire recursion becomes explicit continuation frames, in exactly
//! the upstream order (no input-dependent call-stack growth). Outputs remain mutable
//! arrays where early returns preserve optional arrays upstream. Shell ownership
//! moves through `topology::shell` (`transfer_children`, `move_faceuse`: the
//! `Remove` / `PostInsert` statuses that `FaceuseShellReplacement` ignores cannot
//! fail on a consistent B-rep, so an inconsistent one is an error). `IsInnerShell`'s
//! face samples and ray/face intersections (`SmFace::GetPointsInFace`,
//! `SmFace::GlobalLineIntersect`) run on the caller's B-rep, which keeps the UV trim
//! curves they make, as upstream's `const` queries leave them. `IsInnerShell` keeps each target face surface's solve cache for the whole call
//! (upstream's surface keeps its cache across the rays); the port otherwise builds one
//! per intersection, and a failed build is kept too instead of being retried on every
//! ray (the build is deterministic, so a retry fails the same way). (Not upstream)
//! `IsInnerShell` abandons a ray with a counted hit that is a limit root (one crossing of a
//! leaf whose certified pass stopped at its limit, `Solution::limit_root`) and goes to the
//! next sample (its counts reach no check).
//! Existing co-ported accessors are reused.
//! `ClosureTraversalFromBothSides` is not in the pinned upstream: it is the fork's
//! (tangency-labs/smlib@69c5198), used by `SmBrep::TestClosureSplitRegion` in place of
//! `ClosureTraversal` (WR-584). Its `std::unordered_map` side table becomes an ordered map of the face
//! uses reached (lookups only, as the fork; no iteration).

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

use cad_geom::interval::Ivl;

use crate::curve::curve::CurveKind;
use crate::error::topology::TopologyFailure;
use crate::error::{Failure, Result, SolidError, SM_ERR_NULL_POINTER};
use crate::geom::axis2_placement::axes_are_orthonormal;
use crate::geom::context::{MarkLock, MarkType};
use crate::kernel::Kernel;
use crate::math::{Vec3, EFF_ZERO};
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::crv_deviation::norm_up;
use crate::nurbs::math::{NOW, NOZ};
use crate::query::edge::edge_faces;
use crate::surface::surface::p8::HeldSolveCache;
use crate::surface::surface::SurfaceKind;
use crate::topology::edgeuse::p1 as eu;
use crate::topology::face::p2 as face;
use crate::topology::topology::Topology;
use crate::topology::{
    shell, vertex, vertexuse, Brep, EdgeId, EdgeuseId, EdgeuseOwner, FaceId, FaceuseId, LoopuseId,
    LoopuseStart, ShellId, VertexId, VertexuseId, VertexuseOwner,
};

const OP: &str = "topology::topology_traverser";

/// A topology object carrying a traversal mark, scoped to one B-rep.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Entity {
    /// A face.
    Face(FaceId),
    /// An edge.
    Edge(EdgeId),
    /// A vertex.
    Vertex(VertexId),
    /// A face use.
    Faceuse(FaceuseId),
    /// A vertex use.
    Vertexuse(VertexuseId),
    /// A shell (`SmShell::Mark`, as `SmShell::GetMatedShells` uses it).
    Shell(ShellId),
}

/// Maximum entries kept in compact sparse storage per entity kind inside [`Marks`] before
/// promoting to arena-indexed dense storage.
const MARKS_SPARSE_LIMIT: usize = 32;

/// Per-kind mark storage inside [`Marks`]: small walks stay compact in a structure-of-arrays
/// sparse table (avoiding ~128-byte-per-slot dense resizes up to the arena high-water mark),
/// while larger walks promote once to arena-indexed dense storage for O(1) lookups.
#[derive(Debug, Clone)]
enum MarkTable {
    Sparse {
        keys: Vec<usize>,
        records: Vec<Topology>,
    },
    Dense(Vec<Option<Topology>>),
}

impl Default for MarkTable {
    fn default() -> Self {
        Self::Sparse {
            keys: Vec::new(),
            records: Vec::new(),
        }
    }
}

impl MarkTable {
    #[inline]
    fn get(&self, i: usize) -> Option<&Topology> {
        match self {
            Self::Dense(table) => table.get(i)?.as_ref(),
            Self::Sparse { keys, records } => {
                let pos = keys.iter().position(|&k| k == i)?;
                records.get(pos)
            }
        }
    }

    #[inline]
    fn get_or_insert_mut(&mut self, i: usize) -> Option<&mut Topology> {
        let sparse_pos = match self {
            Self::Dense(table) => {
                if table.len() <= i {
                    let min_len = i.checked_add(1)?;
                    let new_len = min_len.max(table.len().saturating_mul(2));
                    table.resize(new_len, None);
                }
                return Some(table.get_mut(i)?.get_or_insert_with(Topology::default));
            }
            Self::Sparse { keys, .. } => {
                let pos = keys.iter().position(|&k| k == i);
                if pos.is_none() && keys.len() >= MARKS_SPARSE_LIMIT {
                    None
                } else {
                    Some(pos)
                }
            }
        };
        match sparse_pos {
            Some(Some(pos)) => {
                if let Self::Sparse { records, .. } = self {
                    records.get_mut(pos)
                } else {
                    None
                }
            }
            Some(None) => {
                if let Self::Sparse { keys, records } = self {
                    keys.push(i);
                    records.push(Topology::default());
                    records.last_mut()
                } else {
                    None
                }
            }
            None => {
                let mut dense = Vec::new();
                if let Self::Sparse { keys, records } = self {
                    let max_idx = keys.iter().copied().fold(i, usize::max);
                    dense.resize(max_idx.checked_add(1)?, None);
                    for (idx, rec) in std::mem::take(keys)
                        .into_iter()
                        .zip(std::mem::take(records))
                    {
                        if let Some(slot) = dense.get_mut(idx) {
                            *slot = Some(rec);
                        }
                    }
                }
                *self = Self::Dense(dense);
                if let Self::Dense(table) = self {
                    Some(table.get_mut(i)?.get_or_insert_with(Topology::default))
                } else {
                    None
                }
            }
        }
    }
}

/// Topology mark records for one B-rep; retain across calls using the same context.
///
/// Small walks stay compact in a sparse table per entity kind, promoting once to an
/// arena-indexed dense vector when a walk touches more than [`MARKS_SPARSE_LIMIT`] slots.
#[derive(Debug, Clone, Default)]
pub struct Marks([MarkTable; 6]);

/// Mark access shared by face traversal and a production topology record store.
/// Implementations must retain marks across calls under the same kernel context.
pub trait FaceTraversalMarks {
    /// Query the current context's mark on an entity.
    fn is_marked(&self, k: &Kernel, entity: Entity, mark: MarkType) -> bool;
    /// Set the current context's mark on an entity.
    fn mark(&mut self, k: &Kernel, entity: Entity, mark: MarkType);
}

impl FaceTraversalMarks for Marks {
    fn is_marked(&self, k: &Kernel, entity: Entity, mark: MarkType) -> bool {
        Self::is_marked(self, k, entity, mark)
    }
    fn mark(&mut self, k: &Kernel, entity: Entity, mark: MarkType) {
        Self::mark(self, k, entity, mark);
    }
}

impl Marks {
    /// The kind table and arena index of `entity`.
    #[inline]
    fn slot(entity: Entity) -> (usize, usize) {
        match entity {
            Entity::Face(x) => (0, x.index() as usize),
            Entity::Edge(x) => (1, x.index() as usize),
            Entity::Vertex(x) => (2, x.index() as usize),
            Entity::Faceuse(x) => (3, x.index() as usize),
            Entity::Vertexuse(x) => (4, x.index() as usize),
            Entity::Shell(x) => (5, x.index() as usize),
        }
    }

    /// The record of `entity`, made default first if it has none.
    #[inline]
    fn record_mut(&mut self, entity: Entity) -> Option<&mut Topology> {
        let (kind, i) = Self::slot(entity);
        self.0.get_mut(kind)?.get_or_insert_mut(i)
    }

    /// Import the caller's persistent topology record before traversal.
    pub fn set_record(&mut self, entity: Entity, record: Topology) {
        if let Some(r) = self.record_mut(entity) {
            *r = record;
        }
    }

    /// The updated topology record, including marks written before an error.
    #[inline]
    #[must_use]
    pub fn record(&self, entity: Entity) -> Option<&Topology> {
        let (kind, i) = Self::slot(entity);
        self.0.get(kind)?.get(i)
    }

    /// Whether `entity` carries the kernel's current `mark` value.
    #[inline]
    #[must_use]
    pub fn is_marked(&self, k: &Kernel, entity: Entity, mark: MarkType) -> bool {
        match self.record(entity) {
            Some(r) => r.is_marked(&k.context, mark),
            None => k.context.current_mark(mark) == 0,
        }
    }

    /// Set `entity` to the kernel's current `mark` value.
    #[inline]
    pub fn mark(&mut self, k: &Kernel, entity: Entity, mark: MarkType) {
        if let Some(r) = self.record_mut(entity) {
            r.mark(Some(&k.context), mark);
        }
    }
}

// Why each link the traversals follow is the kernel's to keep: a missing one is a defect of
// the B-rep's own bookkeeping, not a fact of the geometry.
const NO_PRIMARY: &str = "the edge has no primary edge use; the kernel gives an edge its edge \
    uses when it makes the edge and keeps one of them as the primary while any remain";
const NO_START: &str = "the edge use has no vertex use; the kernel makes every edge use with the \
    vertex use at its start";
const NO_EDGEUSE_MATE: &str =
    "the edge use has no mate; the kernel makes edge uses in mated pairs and deletes them in pairs";
const NO_VERTEX: &str = "the vertex use names no vertex; the kernel makes a vertex use on its \
    vertex and deletes it when it leaves the vertex";
const NO_RADIAL: &str = "an edge use of a face's loop has no radial neighbour; the kernel links \
    the edge uses round an edge into a closed radial ring";
const NO_RADIAL_FACEUSE: &str = "the radial neighbour of an edge use in a face's loop lies on no \
    face use; the radial ring the kernel builds round an edge of faces holds only edge uses of \
    faces' loops";
const NO_FACE: &str = "the face use names no face; the kernel makes a face's two face uses with \
    the face and never unlinks one from it";
const NO_FACEUSE_MATE: &str =
    "the face use has no mate; the kernel makes a face's two face uses as a mated pair";
const NO_EDGEUSE: &str = "the vertex use is of the edge kind but names no edge use; the kernel \
    sets the kind and the edge use together when it puts a vertex use at an edge use's start";
const NO_LOOP_VERTEXUSE: &str = "a loop use of the face lists a missing vertex use; the kernel \
    makes every edge use of a loop with the vertex use at its start, and a vertex loop with its \
    one vertex use";

/// The link `value` that the traversal follows, or the reviewed defect `why` (one of the
/// reasons above) with upstream's `SM_ERR_NULL_POINTER` (`NER`) when the B-rep lacks it.
#[track_caller]
fn link<T>(value: Option<T>, why: &'static str) -> Result<T> {
    match value {
        Some(value) => Ok(value),
        None => Err(Failure::new(OP, TopologyFailure::Defect { why })
            .with_status(SM_ERR_NULL_POINTER)
            .into_error()),
    }
}

fn check_mark(mark: MarkType) -> Result<()> {
    if mark == MarkType::NoMark {
        return Err(SolidError::invalid_input(
            OP,
            "traversal requires a real mark",
        ));
    }
    Ok(())
}

/// `SmFace::GetEdges(defaults)`: append each loop's unique edges, including repeats
/// between loops ([`crate::topology::face::p4::edges`]).
///
/// # Errors
///
/// Those of [`crate::topology::face::p4::edges`].
pub fn face_edges(b: &Brep, f: FaceId) -> Result<Vec<EdgeId>> {
    crate::topology::face::p4::edges(b, f, None, false, None)
}

fn edge_vertices(b: &Brep, e: EdgeId) -> Result<(VertexId, VertexId)> {
    let primary = link(eu::primary_edgeuse(b, e)?, NO_PRIMARY)?;
    let first = link(b.edgeuse(primary)?.vertexuse, NO_START)?;
    let mate = link(eu::mate(b, primary)?, NO_EDGEUSE_MATE)?;
    let second = link(b.edgeuse(mate)?.vertexuse, NO_START)?;
    Ok((
        link(b.vertexuse(first)?.vertex, NO_VERTEX)?,
        link(b.vertexuse(second)?.vertex, NO_VERTEX)?,
    ))
}

/// Collect unmarked faces across unmarked edges, marking their edges and vertices.
/// A null or marked seed clears only `faces`; otherwise all requested outputs reset.
/// Returns errors for dangling ids, missing links, or a non-progressing `NoMark`.
pub fn collect_faces(
    k: &Kernel,
    b: &Brep,
    marks: &mut impl FaceTraversalMarks,
    start: Option<FaceId>,
    mark: MarkType,
    faces: &mut Vec<FaceId>,
    mut edges: Option<&mut Vec<EdgeId>>,
    mut vertices: Option<&mut Vec<VertexId>>,
) -> Result<()> {
    faces.clear();
    let Some(start) = start else {
        return Ok(());
    };
    b.face(start)?;
    if marks.is_marked(k, Entity::Face(start), mark) {
        return Ok(());
    }
    check_mark(mark)?;
    if let Some(out) = &mut edges {
        out.clear();
    }
    if let Some(out) = &mut vertices {
        out.clear();
    }
    let mut stack = vec![start];
    while let Some(f) = stack.pop() {
        if marks.is_marked(k, Entity::Face(f), mark) {
            continue;
        }
        faces.push(f);
        marks.mark(k, Entity::Face(f), mark);
        for e in face_edges(b, f)? {
            if marks.is_marked(k, Entity::Edge(e), mark) {
                continue;
            }
            if let Some(out) = &mut edges {
                out.push(e);
            }
            marks.mark(k, Entity::Edge(e), mark);
            let (v1, v2) = edge_vertices(b, e)?;
            for v in [v1, v2] {
                if !marks.is_marked(k, Entity::Vertex(v), mark) {
                    if let Some(out) = &mut vertices {
                        out.push(v);
                    }
                }
                marks.mark(k, Entity::Vertex(v), mark);
            }
            for neighbor in edge_faces(b, e)? {
                if !marks.is_marked(k, Entity::Face(neighbor), mark) && !stack.contains(&neighbor) {
                    stack.push(neighbor);
                }
            }
        }
    }
    Ok(())
}

/// Collect connected wire edges in upstream depth-first order. Clears `edges`;
/// appends to optional `vertices` (including when the seed is null).
/// Returns errors for dangling ids, missing links, or `NoMark`.
pub fn collect_wire_edges(
    k: &Kernel,
    b: &Brep,
    marks: &mut Marks,
    start: Option<EdgeId>,
    mark: MarkType,
    edges: &mut Vec<EdgeId>,
    mut vertices: Option<&mut Vec<VertexId>>,
) -> Result<()> {
    enum Work {
        Edge(EdgeId),
        Vertex(VertexId, EdgeId),
    }
    edges.clear();
    let Some(start) = start else {
        return Ok(());
    };
    check_mark(mark)?;
    let mut stack = vec![Work::Edge(start)];
    while let Some(work) = stack.pop() {
        match work {
            Work::Edge(e) => {
                if marks.is_marked(k, Entity::Edge(e), mark) || !vertexuse::edge_is_wire(b, e)? {
                    continue;
                }
                edges.push(e);
                marks.mark(k, Entity::Edge(e), mark);
                let (v1, v2) = edge_vertices(b, e)?;
                stack.push(Work::Vertex(v2, e));
                stack.push(Work::Vertex(v1, e));
            }
            Work::Vertex(v, e) => {
                if marks.is_marked(k, Entity::Vertex(v), mark) || !vertex::is_wire_vertex(b, v)? {
                    continue;
                }
                if let Some(out) = &mut vertices {
                    out.push(v);
                }
                marks.mark(k, Entity::Vertex(v), mark);
                for neighbor in vertex::edges(b, v, None)?.into_iter().rev() {
                    if neighbor != e {
                        stack.push(Work::Edge(neighbor));
                    }
                }
            }
        }
    }
    Ok(())
}

/// Walks the edge uses of `lu` in CCW order without allocating, stopping early when
/// `visit` returns `Ok(false)`. Mirrors `loopuse::ccw_walk`'s cycle guard and errors.
fn for_each_loopuse_edgeuse(
    b: &Brep,
    lu: LoopuseId,
    mut visit: impl FnMut(EdgeuseId) -> Result<bool>,
) -> Result<()> {
    let start = match b.loopuse(lu)?.start {
        LoopuseStart::Edgeuse(Some(eu)) => eu,
        LoopuseStart::Edgeuse(None) | LoopuseStart::Vertexuse(_) | LoopuseStart::Unknown => {
            return Ok(());
        }
    };
    let limit = b.edgeuses().len();
    let mut visited = 0usize;
    let mut eu = Some(start);
    while let Some(cur) = eu {
        if visited > limit {
            return Err(SolidError::invalid_input(
                "topology::loopuse",
                "loop use CCW chain does not close",
            ));
        }
        visited += 1;
        if !visit(cur)? {
            return Ok(());
        }
        eu = b.edgeuse(cur)?.ccw;
        if eu == Some(start) {
            break;
        }
    }
    Ok(())
}

/// Walks the vertex uses of `lu` without allocating, stopping early when `visit` returns
/// `Ok(false)`. Mirrors `loopuse::vertexuses(b, lu, None)`.
fn for_each_loopuse_vertexuse(
    b: &Brep,
    lu: LoopuseId,
    mut visit: impl FnMut(Option<VertexuseId>) -> Result<bool>,
) -> Result<()> {
    match b.loopuse(lu)?.start {
        LoopuseStart::Vertexuse(vu) => {
            let _ = visit(vu)?;
            Ok(())
        }
        LoopuseStart::Edgeuse(Some(_)) => {
            for_each_loopuse_edgeuse(b, lu, |cur| visit(b.edgeuse(cur)?.vertexuse))
        }
        LoopuseStart::Edgeuse(None) | LoopuseStart::Unknown => Ok(()),
    }
}

/// Traverse radial face-use connections. The mark is not incremented.
/// Without `faceuses`, stop before marking the first mate of the seed.
/// Returns whether the shell is closed, or a missing-link/id/`NoMark` error.
pub fn faceuse_traversal(
    k: &Kernel,
    b: &Brep,
    marks: &mut Marks,
    start: FaceuseId,
    mark: MarkType,
    mut faceuses: Option<&mut Vec<FaceuseId>>,
) -> Result<bool> {
    check_mark(mark)?;
    if let Some(out) = &mut faceuses {
        out.clear();
    }
    let mut closed = true;
    let mut stack = vec![start];
    while let Some(fu) = stack.pop() {
        if marks.is_marked(k, Entity::Faceuse(fu), mark) {
            continue;
        }
        if b.faceuse(fu)?.mate == Some(start) {
            closed = false;
            if faceuses.is_none() {
                return Ok(false);
            }
        }
        if let Some(out) = &mut faceuses {
            out.push(fu);
        }
        marks.mark(k, Entity::Faceuse(fu), mark);
        for &lu in &b.faceuse(fu)?.loopuses {
            for_each_loopuse_edgeuse(b, lu, |edgeuse| {
                let radial = link(eu::radial(b, edgeuse)?, NO_RADIAL)?;
                let neighbor = link(eu::faceuse(b, radial)?, NO_RADIAL_FACEUSE)?;
                if !marks.is_marked(k, Entity::Faceuse(neighbor), mark) {
                    stack.push(neighbor);
                }
                Ok(true)
            })?;
        }
    }
    Ok(closed)
}

/// `SmFace::HasLaminaEdge` (CO-PORTED from `topology.face_p3`): whether any edge of the
/// face is lamina.
///
/// Streams loop uses without allocating an intermediate edge vector and alternates from the
/// back and front of the face use's loop list so sequential gluing in either direction finds
/// an unglued lamina loop in O(1).
///
/// # Errors
///
/// Those of [`face_edges`] and the lamina test.
pub fn has_lamina_edge(b: &Brep, f: FaceId) -> Result<bool> {
    let Some(fu) = b.face(f)?.faceuse else {
        return Ok(false);
    };
    let loopuses = &b.faceuse(fu)?.loopuses;
    let mut lo = 0usize;
    let mut hi = loopuses.len();
    let mut from_back = true;
    let mut found = false;
    while lo < hi {
        let lu = if from_back {
            hi -= 1;
            loopuses.get(hi).copied()
        } else {
            let item = loopuses.get(lo).copied();
            lo += 1;
            item
        };
        from_back = !from_back;
        let Some(lu) = lu else {
            continue;
        };
        for_each_loopuse_edgeuse(b, lu, |edgeuse| {
            let e = b.edgeuse(edgeuse)?.edge.ok_or_else(|| {
                SolidError::invalid_input("topology::face::p4", "GetEdges: edge use without edge")
            })?;
            if !found && eu::edge_is_lamina(b, e)? {
                found = true;
            }
            Ok(true)
        })?;
    }
    Ok(found)
}

/// Check lamina edges before advancing the mark and traversing the face uses.
/// Returns false immediately for a lamina edge, without advancing the mark.
/// Errors propagate from topology access and the mark lock.
pub fn closure_traversal(
    k: &mut Kernel,
    b: &Brep,
    marks: &mut Marks,
    start: FaceuseId,
    lock: &MarkLock,
    mut faceuses: Option<&mut Vec<FaceuseId>>,
) -> Result<bool> {
    if let Some(out) = &mut faceuses {
        out.clear();
    }
    let f = link(b.faceuse(start)?.face, NO_FACE)?;
    if has_lamina_edge(b, f)? {
        return Ok(false);
    }
    lock.new_mark(std::slice::from_mut(&mut k.context))?;
    faceuse_traversal(k, b, marks, start, lock.mark_type(), faceuses)
}

/// `ClosureTraversalFromBothSides` (fork tangency-labs/smlib@69c5198, WR-584):
/// [`closure_traversal`]'s answer, found by two breadth-first searches through edge-use
/// radials, one from `start` and one from its mate, taking one edge use of each in turn.
/// The searches meet (the mate is reachable: not closed) or one side runs out first
/// (closed). Neither side takes more than one edge use beyond those of the smaller side;
/// marks nothing and claims no mark. A face with a lamina edge is not closed. Not the fork:
/// it takes a whole face use in turn, which reads the rims of every hole in a plate each
/// time a cut closes one more (solidcraft#35333). Not the fork either:
/// a missing radial or radial face use on an edge use the search expands fails, as in
/// [`closure_traversal`]'s walk, where the fork skips it and could report a broken
/// shell closed. In `TestClosureSplitRegion` the search runs before anything is added.
///
/// # Errors
///
/// A missing face or mate (`NER` upstream), a missing radial or radial face use on an
/// expanded edge use, dangling ids, or those of the lamina test.
pub fn closure_traversal_from_both_sides(b: &Brep, start: FaceuseId) -> Result<bool> {
    // A face with any lamina edges is not closed (as ClosureTraversal).
    let f = link(b.faceuse(start)?.face, NO_FACE)?;
    if has_lamina_edge(b, f)? {
        return Ok(false);
    }
    let mate = link(b.faceuse(start)?.mate, NO_FACEUSE_MATE)?;

    let mut sides = [SideWalk::new(start), SideWalk::new(mate)];
    // the side (0 = from the face use, 1 = from its mate) each face use was reached from
    let mut reached = BTreeMap::from([(start, 0_usize), (mate, 1)]);
    loop {
        for (k, side) in sides.iter_mut().enumerate() {
            // a side with nothing left: its component does not hold the other start
            let Some(edgeuse) = side.next_edgeuse(b)? else {
                return Ok(true);
            };
            // a missing link fails, as in faceuse_traversal (the fork skips it)
            let radial = link(eu::radial(b, edgeuse)?, NO_RADIAL)?;
            let neighbor = link(eu::faceuse(b, radial)?, NO_RADIAL_FACEUSE)?;
            match reached.entry(neighbor) {
                Entry::Vacant(slot) => {
                    slot.insert(k);
                    side.queue.push_back(neighbor);
                }
                // the two searches meet: the mate is reachable, the shell is open
                Entry::Occupied(slot) if *slot.get() != k => return Ok(false),
                Entry::Occupied(_) => {}
            }
        }
    }
}

/// Not upstream: the face uses [`faceuse_traversal`] reaches from `start`, in the order it
/// reaches them, marking nothing.
///
/// # Errors
/// Those of [`faceuse_traversal`]'s links.
pub(crate) fn edge_joined_faceuses(b: &Brep, start: FaceuseId) -> Result<Vec<FaceuseId>> {
    let mut seen = vec![false; b.faceuses().slot_count()];
    let mut found = Vec::new();
    let mut stack = vec![start];
    while let Some(fu) = stack.pop() {
        match seen.get_mut(fu.index() as usize) {
            Some(slot) if !*slot => *slot = true,
            _ => continue,
        }
        found.push(fu);
        for &lu in &b.faceuse(fu)?.loopuses {
            for_each_loopuse_edgeuse(b, lu, |edgeuse| {
                let radial = link(eu::radial(b, edgeuse)?, NO_RADIAL)?;
                let neighbor = link(eu::faceuse(b, radial)?, NO_RADIAL_FACEUSE)?;
                if seen.get(neighbor.index() as usize) == Some(&false) {
                    stack.push(neighbor);
                }
                Ok(true)
            })?;
        }
    }
    Ok(found)
}

/// Not upstream (solidcraft#35333): the face uses [`faceuse_traversal`] reaches from `start`,
/// where they are `count` face uses of `shell` and those are all it holds; `None` where the
/// search ends short of them or meets a face use of another shell, and only the full walk can
/// tell. It ends as soon as it has found them all, where the walk goes on to read every loop
/// of each: in a plate with many holes one large face leads to every wall. In the order found,
/// marking nothing; a missing link on an edge use it does not get to is not reported.
///
/// # Errors
/// Those of [`faceuse_traversal`]'s links.
pub(crate) fn whole_shell_from(
    b: &Brep,
    start: FaceuseId,
    shell: ShellId,
    count: usize,
) -> Result<Option<Vec<FaceuseId>>> {
    if b.faceuse(start)?.shell != Some(shell) {
        return Ok(None);
    }
    let mut seen = vec![false; b.faceuses().slot_count()];
    if let Some(slot) = seen.get_mut(start.index() as usize) {
        *slot = true;
    }
    let mut found = vec![start];
    let mut next = 0;
    let mut foreign = false;
    while found.len() < count && !foreign {
        let Some(&fu) = found.get(next) else {
            return Ok(None);
        };
        next += 1;
        for &lu in &b.faceuse(fu)?.loopuses {
            for_each_loopuse_edgeuse(b, lu, |edgeuse| {
                let radial = link(eu::radial(b, edgeuse)?, NO_RADIAL)?;
                let neighbor = link(eu::faceuse(b, radial)?, NO_RADIAL_FACEUSE)?;
                if let Some(slot) = seen.get_mut(neighbor.index() as usize) {
                    if !std::mem::replace(slot, true) {
                        foreign |= b.faceuse(neighbor)?.shell != Some(shell);
                        found.push(neighbor);
                    }
                }
                Ok(found.len() < count && !foreign)
            })?;
            if found.len() >= count || foreign {
                break;
            }
        }
    }
    Ok((!foreign && found.len() == count).then_some(found))
}

/// One side of [`closure_traversal_from_both_sides`]: the face uses it reached and has still
/// to take, and where it stands in the first of them.
struct SideWalk {
    queue: VecDeque<FaceuseId>,
    /// The next loop use of the first face use.
    next_loop: usize,
    /// The loop being walked: its first edge use, the next one and how many were taken.
    in_loop: Option<(EdgeuseId, EdgeuseId, usize)>,
}

impl SideWalk {
    fn new(start: FaceuseId) -> Self {
        Self {
            queue: VecDeque::from([start]),
            next_loop: 0,
            in_loop: None,
        }
    }

    /// The next edge use, in the order of the face uses reached, their loop uses and each
    /// loop's CCW order ([`for_each_loopuse_edgeuse`]); `None` when nothing is left.
    fn next_edgeuse(&mut self, b: &Brep) -> Result<Option<EdgeuseId>> {
        loop {
            if let Some((first, at, taken)) = self.in_loop.take() {
                if taken > b.edgeuses().len() {
                    return Err(SolidError::invalid_input(
                        "topology::loopuse",
                        "loop use CCW chain does not close",
                    ));
                }
                if let Some(next) = b.edgeuse(at)?.ccw.filter(|&next| next != first) {
                    self.in_loop = Some((first, next, taken + 1));
                }
                return Ok(Some(at));
            }
            let Some(&fu) = self.queue.front() else {
                return Ok(None);
            };
            let Some(&lu) = b.faceuse(fu)?.loopuses.get(self.next_loop) else {
                self.queue.pop_front();
                self.next_loop = 0;
                continue;
            };
            self.next_loop += 1;
            if let LoopuseStart::Edgeuse(Some(first)) = b.loopuse(lu)?.start {
                self.in_loop = Some((first, first, 0));
            }
        }
    }
}

/// Transfer a shell's children to its replacement (`RemoveShell`: `SER` on
/// `SmShell::TransferChildrenTo` with no wire-edge list).
///
/// # Errors
/// Those of [`shell::transfer_children`].
pub fn remove_shell(k: &mut Kernel, b: &mut Brep, remove: ShellId, replace: ShellId) -> Result<()> {
    shell::transfer_children(k, b, remove, replace, None)
}

/// Traverse connected face uses, then move each to `new_shell` in visit order
/// (`Remove` / `PostInsert`, statuses ignored upstream; [`shell::move_faceuse`]).
pub fn faceuse_shell_replacement(
    k: &mut Kernel,
    b: &mut Brep,
    marks: &mut Marks,
    start: FaceuseId,
    new_shell: ShellId,
    replaced: &mut Vec<FaceuseId>,
    lock: &MarkLock,
) -> Result<()> {
    lock.new_mark(std::slice::from_mut(&mut k.context))?;
    faceuse_traversal(k, b, marks, start, lock.mark_type(), Some(replaced))?;
    shell::move_faceuses_to_shell(b, replaced, new_shell)?;
    Ok(())
}

/// Not upstream (#6478): which of `asked` the shell joins to the vertex use `start`, taken out
/// of `asked` and marked (with the vertex uses, vertices and faces joined to `start` that the
/// walk reached). The walk grows from `start` and from each asked vertex at once, a step of
/// each in turn, along the links [`shell_connectivity`] follows, and joins two walks
/// (union-find) where one reaches what the other holds. It ends when every asked vertex is in
/// `start`'s walk, or when `start`'s walk has nothing left to reach: the vertices left asked
/// are then the ones the shell no longer joins to `start`, as a walk from `start` alone finds.
///
/// A walk from `start` alone reaches a vertex across the shell only after everything nearer:
/// after a blend deletes a face beside a hole of a plate, the hole's wall is joined to the
/// plate's top only through its far side, so each face delete walked the plate's other holes
/// first, and a blend around many holes was quadratic in them. Growing from both sides, the
/// walks meet near the deleted face. A face's loop uses are taken one at a time, the next
/// when its walk has nothing else, so a face with many loops is crossed only as far as
/// needed.
///
/// It answers only when it can read every link it meets. At the first it cannot, it returns
/// false before it marks anything or takes anything out of `asked`, and the caller walks from
/// `start` alone, as before: that walk reports the broken link, or answers without reaching
/// it. A walk from an asked vertex stopped there would still hold what it had reached, and
/// `start`'s walk, meeting that, would only join it and not walk past it, so an asked vertex
/// joined to `start` only that way would be left out and the face delete would split the
/// shell where the walk from `start` reports the broken link. Pinned by
/// `a_broken_link_beside_an_asked_vertex_leaves_the_answer_to_the_walk_from_the_start`.
///
/// An asked vertex the body does not hold gets no walk: no link leads to it, so it stays
/// asked, as the walk from `start` leaves it.
fn shell_meeting_walk(
    k: &Kernel,
    b: &Brep,
    marks: &mut (impl FaceTraversalMarks + ?Sized),
    start: VertexuseId,
    shell: ShellId,
    mark: MarkType,
    asked: &mut BTreeSet<VertexId>,
) -> bool {
    let mut meet = Meeting::default();
    meet.add_walk();
    meet.reach_vertexuse(0, start);
    // the start's own use first, so a start asked about is answered by its first face
    if meet.step(k, b, shell, 0).is_err() {
        return false;
    }
    for &v in asked.iter() {
        if meet.vertices.contains_key(&v) || b.vertex(v).is_err() {
            continue;
        }
        let w = meet.add_walk();
        if meet.reach_vertex(b, shell, w, v).is_err() {
            return false;
        }
    }
    meet.count_asked(asked);
    k.work_counters.add_meeting_target_reads(asked.len());
    let mut turns: VecDeque<usize> = (0..meet.walks.len()).collect();
    while !meet.all_joined(asked.len()) {
        let Some(w) = turns.pop_front() else { break };
        if meet.step(k, b, shell, w).is_err() {
            return false;
        }
        if meet.walks.get(w).is_some_and(|x| !x.done()) {
            turns.push_back(w);
        } else if !turns.iter().any(|&t| meet.root(t) == meet.root(0)) {
            // `start`'s walk has reached everything joined to it
            break;
        }
    }
    let joined = meet.root(0);
    for (&vu, &w) in &meet.vertexuses {
        if meet.root(w) == joined {
            marks.mark(k, Entity::Vertexuse(vu), mark);
        }
    }
    for (&v, &w) in &meet.vertices {
        if meet.root(w) == joined {
            marks.mark(k, Entity::Vertex(v), mark);
            asked.remove(&v);
        }
    }
    for (&f, &w) in &meet.faces {
        if meet.root(w) == joined {
            marks.mark(k, Entity::Face(f), mark);
        }
    }
    true
}

/// One walk of [`shell_meeting_walk`]: the vertex uses it has to take, then the loop uses
/// still to take of the faces it reached (a face use and the index of its next loop use).
#[derive(Default)]
struct Walk {
    vertexuses: VecDeque<VertexuseId>,
    loops: VecDeque<(FaceuseId, usize)>,
}

impl Walk {
    fn done(&self) -> bool {
        self.vertexuses.is_empty() && self.loops.is_empty()
    }
}

/// The walks of [`shell_meeting_walk`], which walk holds each vertex use, vertex and face it
/// reached, and the union-find of the walks that met.
#[derive(Default)]
struct Meeting {
    walks: Vec<Walk>,
    parent: Vec<usize>,
    /// For each walk that roots its set, the asked vertices held by the walks of that set
    /// (`count_asked`, then moved to the root by each `join`): whether all are joined to
    /// `start` is one read, not a scan of them on every turn.
    asked_in: Vec<usize>,
    vertexuses: BTreeMap<VertexuseId, usize>,
    vertices: BTreeMap<VertexId, usize>,
    faces: BTreeMap<FaceId, usize>,
}

impl Meeting {
    fn add_walk(&mut self) -> usize {
        let w = self.walks.len();
        self.walks.push(Walk::default());
        self.parent.push(w);
        self.asked_in.push(0);
        w
    }

    fn root(&self, mut w: usize) -> usize {
        while let Some(&p) = self.parent.get(w) {
            if p == w {
                break;
            }
            w = p;
        }
        w
    }

    fn join(&mut self, a: usize, b: usize) {
        let (ra, rb) = (self.root(a), self.root(b));
        // the lower walk stays the root, so `start`'s walk (0) roots every walk it met
        let (keep, moved) = if ra <= rb { (ra, rb) } else { (rb, ra) };
        if ra == rb {
            return;
        }
        if let Some(p) = self.parent.get_mut(moved) {
            *p = keep;
        }
        let moved_asked = self.asked_in.get_mut(moved).map_or(0, std::mem::take);
        if let Some(n) = self.asked_in.get_mut(keep) {
            *n += moved_asked;
        }
    }

    /// Counts each asked vertex against the root of the walk that holds it (each is held by
    /// one walk once the walks from them are made, and stays with it).
    fn count_asked(&mut self, asked: &BTreeSet<VertexId>) {
        for v in asked {
            if let Some(&w) = self.vertices.get(v) {
                let root = self.root(w);
                if let Some(n) = self.asked_in.get_mut(root) {
                    *n += 1;
                }
            }
        }
    }

    /// Whether the `asked` vertices counted by `count_asked` are all in `start`'s set.
    fn all_joined(&self, asked: usize) -> bool {
        self.asked_in.get(self.root(0)).is_some_and(|&n| n == asked)
    }

    fn reach_vertexuse(&mut self, w: usize, vu: VertexuseId) {
        if let Some(&held) = self.vertexuses.get(&vu) {
            self.join(held, w);
            return;
        }
        self.vertexuses.insert(vu, w);
        if let Some(walk) = self.walks.get_mut(w) {
            walk.vertexuses.push_back(vu);
        }
    }

    fn reach_vertex(&mut self, b: &Brep, shell: ShellId, w: usize, v: VertexId) -> Result<()> {
        if let Some(&held) = self.vertices.get(&v) {
            self.join(held, w);
            return Ok(());
        }
        self.vertices.insert(v, w);
        for next in vertex::vertexuses(b, v)? {
            if vertexuse::shell(b, next)? == Some(shell) {
                self.reach_vertexuse(w, next);
            }
        }
        Ok(())
    }

    fn reach_face(&mut self, k: &Kernel, w: usize, f: FaceId, fu: FaceuseId) {
        if let Some(&held) = self.faces.get(&f) {
            self.join(held, w);
            return;
        }
        self.faces.insert(f, w);
        k.work_counters.add_shell_traversal_face();
        if let Some(walk) = self.walks.get_mut(w) {
            walk.loops.push_back((fu, 0));
        }
    }

    /// One step of walk `w`: its next vertex use (its mate across its edge, its face, its
    /// vertex's other uses), or else the next loop use of a face it reached.
    fn step(&mut self, k: &Kernel, b: &Brep, shell: ShellId, w: usize) -> Result<()> {
        let Some(walk) = self.walks.get_mut(w) else {
            return Ok(());
        };
        let Some(vu) = walk.vertexuses.pop_front() else {
            let Some((fu, i)) = walk.loops.pop_front() else {
                return Ok(());
            };
            let loops = &b.faceuse(fu)?.loopuses;
            let Some(&lu) = loops.get(i) else {
                return Ok(());
            };
            if i + 1 < loops.len() {
                walk.loops.push_front((fu, i + 1));
            }
            for next in face::loopuse_vertexuses(b, lu)? {
                let next = link(next, NO_LOOP_VERTEXUSE)?;
                if vertexuse::shell(b, next)? == Some(shell) {
                    self.reach_vertexuse(w, next);
                }
            }
            return Ok(());
        };
        let fu = if vertexuse::is_edge_vertexuse(b, vu)? {
            let e = link(vertexuse::edgeuse(b, vu)?, NO_EDGEUSE)?;
            let mate = link(eu::mate(b, e)?, NO_EDGEUSE_MATE)?;
            if eu::shell(b, mate)? == Some(shell) {
                let mate_vu = link(b.edgeuse(mate)?.vertexuse, NO_START)?;
                self.reach_vertexuse(w, mate_vu);
            }
            if eu::is_loop_edgeuse(b, e)? {
                vertexuse::faceuse(b, vu)?
            } else {
                None
            }
        } else if vertexuse::is_loop_vertexuse(b, vu)? {
            vertexuse::faceuse(b, vu)?
        } else {
            None
        };
        if let Some(fu) = fu {
            let f = link(b.faceuse(fu)?.face, NO_FACE)?;
            self.reach_face(k, w, f, fu);
        }
        let v = link(b.vertexuse(vu)?.vertex, NO_VERTEX)?;
        self.reach_vertex(b, shell, w, v)
    }
}

/// `sm_ShellConnectivity`: marks, depth first, every vertex use, vertex, face use and
/// face that `shell` joins to `start`. Not upstream: each vertex of `asked` is taken
/// out as it is marked, and the walk ends when that takes out the last of them. With
/// none asked it covers everything joined to `start`.
///
/// Not upstream: with vertices asked, the walk goes breadth first, so the vertices near
/// `start` are marked before the far side of the shell. Which of `asked` the walk
/// reaches does not depend on the order, and nothing else is read from such a walk, but
/// depth first it often crossed most of a large shell to reach a vertex one face away:
/// deleting the faces inside a union of a body of 10,000 faces walked it again for each
/// face. With none asked the order is upstream's, which the lists of edge and face
/// uses it fills keep.
fn shell_connectivity<M: FaceTraversalMarks + ?Sized>(
    k: &Kernel,
    b: &Brep,
    marks: &mut M,
    start: VertexuseId,
    shell: ShellId,
    mark: MarkType,
    edgeuses: &mut Option<&mut Vec<EdgeuseId>>,
    faceuses: &mut Option<&mut Vec<FaceuseId>>,
    asked: &mut BTreeSet<VertexId>,
) -> Result<()> {
    marks.mark(k, Entity::Vertexuse(start), mark);
    let breadth_first = !asked.is_empty();
    let mut stack = VecDeque::from([start]);
    // For early-exit vertex-reachability walks (`breadth_first`), expand the current
    // vertex use's own loop immediately and defer a multi-loop face's other loops until
    // the immediate edge/vertex/own-loop frontier drains. This avoids scanning hundreds of
    // unrelated inner hole loops on a perforated face when all `asked` vertices sit on
    // the same local loop, while preserving exact reachability over the full shell.
    let mut deferred_faces: VecDeque<FaceuseId> = VecDeque::new();
    let mut expanded_loops: BTreeSet<LoopuseId> = BTreeSet::new();
    let push_loop_vertexuses =
        |lu: LoopuseId, marks: &mut M, stack: &mut VecDeque<VertexuseId>| -> Result<()> {
            for_each_loopuse_vertexuse(b, lu, |next| {
                let next = link(next, NO_LOOP_VERTEXUSE)?;
                if !marks.is_marked(k, Entity::Vertexuse(next), mark)
                    && vertexuse::shell(b, next)? == Some(shell)
                {
                    marks.mark(k, Entity::Vertexuse(next), mark);
                    stack.push_back(next);
                }
                Ok(true)
            })
        };
    loop {
        let Some(vu) = (if breadth_first {
            stack.pop_front()
        } else {
            stack.pop_back()
        }) else {
            if let Some(fu) = deferred_faces.pop_front() {
                for &lu in &b.faceuse(fu)?.loopuses {
                    if expanded_loops.insert(lu) {
                        push_loop_vertexuses(lu, marks, &mut stack)?;
                    }
                }
                continue;
            }
            break;
        };
        let mut propagate = Vec::new();
        let mut own_lu: Option<LoopuseId> = None;
        let fu = if vertexuse::is_edge_vertexuse(b, vu)? {
            let e = link(vertexuse::edgeuse(b, vu)?, NO_EDGEUSE)?;
            if let Some(out) = edgeuses {
                out.push(e);
            }
            let mate = link(eu::mate(b, e)?, NO_EDGEUSE_MATE)?;
            if eu::shell(b, mate)? == Some(shell) {
                let mate_vu = link(b.edgeuse(mate)?.vertexuse, NO_START)?;
                if !marks.is_marked(k, Entity::Vertexuse(mate_vu), mark) {
                    marks.mark(k, Entity::Vertexuse(mate_vu), mark);
                    stack.push_back(mate_vu);
                }
            }
            if let EdgeuseOwner::Loopuse(lu) = b.edgeuse(e)?.owner {
                own_lu = lu;
                vertexuse::faceuse(b, vu)?
            } else {
                None
            }
        } else if let VertexuseOwner::Loopuse(lu) = b.vertexuse(vu)?.owner {
            own_lu = lu;
            vertexuse::faceuse(b, vu)?
        } else {
            None
        };
        if let Some(fu) = fu {
            if !marks.is_marked(k, Entity::Faceuse(fu), mark) {
                marks.mark(k, Entity::Faceuse(fu), mark);
                if let Some(out) = faceuses {
                    out.push(fu);
                }
            }
            let f = link(b.faceuse(fu)?.face, NO_FACE)?;
            if !marks.is_marked(k, Entity::Face(f), mark) {
                marks.mark(k, Entity::Face(f), mark);
                k.work_counters.add_shell_traversal_face();
                propagate.push(fu);
            }
        }
        let v = link(b.vertexuse(vu)?.vertex, NO_VERTEX)?;
        if !marks.is_marked(k, Entity::Vertex(v), mark) {
            marks.mark(k, Entity::Vertex(v), mark);
            if asked.remove(&v) && asked.is_empty() {
                return Ok(());
            }
            for &next in &b.vertex(v)?.vertexuses {
                if !marks.is_marked(k, Entity::Vertexuse(next), mark)
                    && vertexuse::shell(b, next)? == Some(shell)
                {
                    marks.mark(k, Entity::Vertexuse(next), mark);
                    stack.push_back(next);
                }
            }
        }
        if breadth_first {
            if let Some(lu) = own_lu {
                if expanded_loops.insert(lu) {
                    push_loop_vertexuses(lu, marks, &mut stack)?;
                }
            }
            for fu in propagate {
                let loopuses = &b.faceuse(fu)?.loopuses;
                if loopuses.len() == 1 {
                    if let Some(&lu) = loopuses.first() {
                        if expanded_loops.insert(lu) {
                            push_loop_vertexuses(lu, marks, &mut stack)?;
                        }
                    }
                } else if !loopuses.is_empty() {
                    deferred_faces.push_back(fu);
                }
            }
        } else {
            for fu in propagate {
                for &lu in &b.faceuse(fu)?.loopuses {
                    push_loop_vertexuses(lu, marks, &mut stack)?;
                }
            }
        }
    }
    Ok(())
}

/// Outcome of bidirectional connectivity check between two vertices in a shell after
/// removing a wire edge between them (not upstream).
pub(crate) enum WireSplitCheck {
    /// `v1` and `v2` remain connected in `shell`.
    Connected,
    /// `v1` and `v2` are disconnected in `shell`.
    Split {
        /// Whether `v1`'s component was completely traversed (as opposed to `v2`'s finishing first).
        v1_exhausted: bool,
        /// Whether `v1`'s explored portion visited any face use.
        v1_has_faceuse: bool,
        /// First edge use encountered on `v1`'s side, if any.
        v1_first_edgeuse: Option<EdgeuseId>,
    },
    /// Either `v1` or `v2` has no vertex use in `shell`; caller runs the standard walk.
    Fallback,
}

/// Bidirectional BFS connectivity test for [`crate::topology::brep::p4::delete_edge`]'s
/// wire branch (not upstream). Alternates steps from `v1` and `v2` inside `shell`, stopping
/// immediately when the two frontiers meet (`Connected`) or when either side exhausts its
/// connected component (`Split`), avoiding whole-shell traversals on large shells.
///
/// # Errors
/// Those of [`shell_traversal`].
pub(crate) fn shell_wire_split_check(
    k: &mut Kernel,
    b: &Brep,
    v1: VertexId,
    v2: VertexId,
    shell: ShellId,
    lock: &MarkLock,
) -> Result<WireSplitCheck> {
    lock.new_mark(std::slice::from_mut(&mut k.context))?;
    check_mark(lock.mark_type())?;

    let mut start1 = None;
    for &vu in &b.vertex(v1)?.vertexuses {
        if vertexuse::shell(b, vu)? == Some(shell) {
            start1 = Some(vu);
            break;
        }
    }
    let mut start2 = None;
    for &vu in &b.vertex(v2)?.vertexuses {
        if vertexuse::shell(b, vu)? == Some(shell) {
            start2 = Some(vu);
            break;
        }
    }
    let (Some(start1), Some(start2)) = (start1, start2) else {
        return Ok(WireSplitCheck::Fallback);
    };
    if start1 == start2 {
        return Ok(WireSplitCheck::Connected);
    }

    let mut queues = [VecDeque::from([start1]), VecDeque::from([start2])];
    let mut seen_vu = [BTreeSet::from([start1]), BTreeSet::from([start2])];
    let mut seen_v: [BTreeSet<VertexId>; 2] = [BTreeSet::new(), BTreeSet::new()];
    let mut seen_f: [BTreeSet<FaceId>; 2] = [BTreeSet::new(), BTreeSet::new()];
    let mut v1_has_faceuse = false;
    let mut v1_first_edgeuse: Option<EdgeuseId> = None;

    let mut side = 0usize;
    loop {
        let Some(vu) = queues.get_mut(side).and_then(VecDeque::pop_front) else {
            return Ok(WireSplitCheck::Split {
                v1_exhausted: side == 0,
                v1_has_faceuse,
                v1_first_edgeuse,
            });
        };
        let other = 1 - side;
        let mut propagate = Vec::new();
        let fu = if vertexuse::is_edge_vertexuse(b, vu)? {
            let e = link(vertexuse::edgeuse(b, vu)?, NO_EDGEUSE)?;
            if side == 0 && v1_first_edgeuse.is_none() {
                v1_first_edgeuse = Some(e);
            }
            let mate = link(eu::mate(b, e)?, NO_EDGEUSE_MATE)?;
            if eu::shell(b, mate)? == Some(shell) {
                let mate_vu = link(b.edgeuse(mate)?.vertexuse, NO_START)?;
                if seen_vu.get(other).is_some_and(|s| s.contains(&mate_vu)) {
                    return Ok(WireSplitCheck::Connected);
                }
                if seen_vu.get_mut(side).is_some_and(|s| s.insert(mate_vu)) {
                    if let Some(q) = queues.get_mut(side) {
                        q.push_back(mate_vu);
                    }
                }
            }
            if eu::is_loop_edgeuse(b, e)? {
                vertexuse::faceuse(b, vu)?
            } else {
                None
            }
        } else if vertexuse::is_loop_vertexuse(b, vu)? {
            vertexuse::faceuse(b, vu)?
        } else {
            None
        };
        if let Some(fu) = fu {
            if side == 0 {
                v1_has_faceuse = true;
            }
            let f = link(b.faceuse(fu)?.face, NO_FACE)?;
            if seen_f.get_mut(side).is_some_and(|s| s.insert(f)) {
                k.work_counters.add_shell_traversal_face();
                propagate.push(fu);
            }
        }
        let v = link(b.vertexuse(vu)?.vertex, NO_VERTEX)?;
        if seen_v.get(other).is_some_and(|s| s.contains(&v)) {
            return Ok(WireSplitCheck::Connected);
        }
        if seen_v.get_mut(side).is_some_and(|s| s.insert(v)) {
            for &next in &b.vertex(v)?.vertexuses {
                if seen_vu.get(other).is_some_and(|s| s.contains(&next)) {
                    return Ok(WireSplitCheck::Connected);
                }
                if !seen_vu.get(side).is_some_and(|s| s.contains(&next))
                    && vertexuse::shell(b, next)? == Some(shell)
                {
                    if let Some(s) = seen_vu.get_mut(side) {
                        s.insert(next);
                    }
                    if let Some(q) = queues.get_mut(side) {
                        q.push_back(next);
                    }
                }
            }
        }
        for fu in propagate {
            let mut connected = false;
            for &lu in &b.faceuse(fu)?.loopuses {
                for_each_loopuse_vertexuse(b, lu, |next| {
                    let next = link(next, NO_LOOP_VERTEXUSE)?;
                    if seen_vu.get(other).is_some_and(|s| s.contains(&next)) {
                        connected = true;
                        return Ok(false);
                    }
                    if !seen_vu.get(side).is_some_and(|s| s.contains(&next))
                        && vertexuse::shell(b, next)? == Some(shell)
                    {
                        if let Some(s) = seen_vu.get_mut(side) {
                            s.insert(next);
                        }
                        if let Some(q) = queues.get_mut(side) {
                            q.push_back(next);
                        }
                    }
                    Ok(true)
                })?;
                if connected {
                    return Ok(WireSplitCheck::Connected);
                }
            }
        }
        side = other;
    }
}

/// Advance the mark and traverse shell connectivity through the first vertex use
/// attached to `shell`. Clears optional outputs even when no seed use matches.
/// Errors propagate from topology access or the mark lock.
pub fn shell_traversal(
    k: &mut Kernel,
    b: &Brep,
    marks: &mut Marks,
    start: VertexId,
    shell: ShellId,
    edgeuses: Option<&mut Vec<EdgeuseId>>,
    faceuses: Option<&mut Vec<FaceuseId>>,
    lock: &MarkLock,
) -> Result<()> {
    shell_traversal_with_marks(k, b, marks, start, shell, edgeuses, faceuses, lock)
}

/// Traverse shell connectivity through borrowed retained topology marks.
///
/// # Errors
/// Those of [`shell_traversal`]; successful mark writes remain on failure.
#[allow(clippy::too_many_arguments)]
pub fn shell_traversal_with_marks(
    k: &mut Kernel,
    b: &Brep,
    marks: &mut (impl FaceTraversalMarks + ?Sized),
    start: VertexId,
    shell: ShellId,
    edgeuses: Option<&mut Vec<EdgeuseId>>,
    faceuses: Option<&mut Vec<FaceuseId>>,
    lock: &MarkLock,
) -> Result<()> {
    let mut all = BTreeSet::new();
    shell_walk(
        k, b, marks, start, shell, edgeuses, faceuses, lock, &mut all,
    )
}

/// [`shell_traversal_with_marks`] for a caller that asks only which of the vertices
/// `asked` the shell still joins to `start` (not upstream). The mark advances once and
/// the walk marks in the same order, but it ends as it marks the last vertex of `asked`.
/// Each of them is taken out of `asked` as it is marked: those left were not reached,
/// and the walk then covered everything joined to `start`, as it does with none asked.
/// The marks of a walk cut short answer for `asked` and nothing else.
///
/// # Errors
/// Those of [`shell_traversal`], as far as the walk goes.
pub(crate) fn shell_traversal_to_vertices(
    k: &mut Kernel,
    b: &Brep,
    marks: &mut (impl FaceTraversalMarks + ?Sized),
    start: VertexId,
    shell: ShellId,
    asked: &mut BTreeSet<VertexId>,
    lock: &MarkLock,
) -> Result<()> {
    shell_walk(k, b, marks, start, shell, None, None, lock, asked)
}

/// `ShellTraversal`, ending early for `asked` as [`shell_connectivity`] does.
fn shell_walk(
    k: &mut Kernel,
    b: &Brep,
    marks: &mut (impl FaceTraversalMarks + ?Sized),
    start: VertexId,
    shell: ShellId,
    mut edgeuses: Option<&mut Vec<EdgeuseId>>,
    mut faceuses: Option<&mut Vec<FaceuseId>>,
    lock: &MarkLock,
    asked: &mut BTreeSet<VertexId>,
) -> Result<()> {
    if let Some(out) = &mut edgeuses {
        out.clear();
    }
    if let Some(out) = &mut faceuses {
        out.clear();
    }
    lock.new_mark(std::slice::from_mut(&mut k.context))?;
    check_mark(lock.mark_type())?;
    for &vu in &b.vertex(start)?.vertexuses {
        if vertexuse::shell(b, vu)? == Some(shell) {
            // the meeting walk when it can read every link it meets; else, and with nothing
            // asked, the walk from `start` alone, as before
            if asked.is_empty()
                || !shell_meeting_walk(k, b, marks, vu, shell, lock.mark_type(), asked)
            {
                shell_connectivity(
                    k,
                    b,
                    marks,
                    vu,
                    shell,
                    lock.mark_type(),
                    &mut edgeuses,
                    &mut faceuses,
                    asked,
                )?;
            }
            break;
        }
    }
    Ok(())
}

/// The surface of a ray's target face as the solutions' object (upstream's surface
/// pointer), answering its natural domain.
#[derive(Debug, Clone, Copy, PartialEq)]
struct RaySurface(crate::geom::extent2d::Extent2d);

impl crate::geom::solution_array::SolutionObject for RaySurface {
    fn kind(&self) -> crate::geom::solution_array::ObjectKind {
        crate::geom::solution_array::ObjectKind::Surface
    }
    fn natural_uv_domain(&self) -> Option<crate::geom::extent2d::Extent2d> {
        Some(self.0)
    }
}

/// `pTargetFace->GlobalLineIntersect(GetUVDomain(), origin, direction, NULL, FALSE,
/// GetTolerance(), sols)`: the line parameter of each solution, with whether it is a limit
/// root (not upstream: [`crate::geom::solution_array::Solution::limit_root`]).
/// `held` is the face surface's cache, kept across the rays as upstream keeps it on the
/// surface.
fn line_parameters(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    held: &mut HeldSolveCache<RaySurface>,
    origin: Vec3,
    direction: Vec3,
) -> Result<Vec<(f64, bool)>> {
    let face = b.face(f)?;
    let (uv_domain, tol) = (face.uv_domain, face.tolerance);
    let surface = RaySurface(
        face.surface
            .as_ref()
            .ok_or_else(|| SolidError::invalid_input(OP, "ray target face without surface"))?
            .natural_uv_domain_with_nurb(k)?,
    );
    let solutions = crate::topology::face::p4::global_line_intersect_held(
        k, b, f, surface, held, &uv_domain, origin, direction, None, false, tol,
    )?;
    Ok(solutions
        .as_slice()
        .iter()
        .map(|s| (s.start.parameters[0], s.limit_root))
        .collect())
}

/// Edge-pairing state inside [`certified_planar_is_inner_shell`].
enum PlanarEdgePairing {
    One {
        fu_idx: usize,
        start: VertexId,
        end: VertexId,
        orient: OrientType,
    },
    Two,
}

#[inline]
fn ivl_vec_exact(v: Vec3) -> [Ivl; 3] {
    [Ivl::from(v.x), Ivl::from(v.y), Ivl::from(v.z)]
}

#[inline]
fn ivl_vec_sub(a: [Ivl; 3], b: [Ivl; 3]) -> [Ivl; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

#[inline]
fn ivl_vec_widen(v: [Ivl; 3], radius: f64) -> [Ivl; 3] {
    let band = Ivl::new(-radius, radius);
    [v[0] + band, v[1] + band, v[2] + band]
}

#[inline]
fn ivl_vec_dot(a: [Ivl; 3], b: [Ivl; 3]) -> Ivl {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[inline]
fn ivl_vec_cross(a: [Ivl; 3], b: [Ivl; 3]) -> [Ivl; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

#[inline]
fn vec3_finite(v: Vec3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

fn dsu_find(parent: &mut [usize], mut x: usize) -> Option<usize> {
    let mut root = x;
    for _ in 0..parent.len() {
        let p = *parent.get(root)?;
        if p == root {
            break;
        }
        root = p;
    }
    for _ in 0..parent.len() {
        let slot = parent.get_mut(x)?;
        if *slot == root {
            break;
        }
        let next = *slot;
        *slot = root;
        x = next;
    }
    Some(root)
}

/// Certified polyhedral signed-volume shortcut for [`is_inner_shell`].
///
/// Admits only a single connected, closed 2-manifold shell of distinct planar faces bounded
/// solely by straight-line or clamped non-rational degree-1 B-spline edges whose vertices and
/// control points lie within `face.tol + edge.tol + vertex.tol` of each face plane and whose
/// oriented loops enclose strictly positive area about each face-use normal.
///
/// Computes `6 * V_outward = sum_f ((v0_f - c) . n_f) * (2 * Area_f)` in outward-rounded
/// interval arithmetic ([`Ivl`]), widening vertex coordinates and plane offsets by
/// `face.tol + edge.tol + vertex.tol`. Returns `Some(true)` (inward normals) when `vol.hi < 0`,
/// `Some(false)` (outward normals) when `vol.lo > 0`, and `None` otherwise so [`is_inner_shell`]
/// falls back to ray casting.
#[allow(clippy::too_many_lines)]
fn certified_planar_is_inner_shell(
    k: &Kernel,
    b: &Brep,
    faceuses: &[FaceuseId],
) -> Result<Option<bool>> {
    let n_fus = faceuses.len();
    if n_fus < 4 {
        return Ok(None);
    }

    let mut seen_fus: HashSet<FaceuseId> = HashSet::new();
    let mut seen_faces: HashSet<FaceId> = HashSet::new();
    let mut edge_uses: HashMap<EdgeId, PlanarEdgePairing> = HashMap::new();
    let mut parent: Vec<usize> = (0..n_fus).collect();
    let mut merges: usize = 0;

    let max_eu_steps = b.edgeuses().len();
    let mut shift_origin: Option<Vec3> = None;
    let mut vol_6x = Ivl::from(0.0);

    for (fu_idx, &fu_id) in faceuses.iter().enumerate() {
        k.check_cancelled(OP)?;
        if !seen_fus.insert(fu_id) {
            return Ok(None);
        }
        let Ok(fu) = b.faceuse(fu_id) else {
            return Ok(None);
        };
        let fu_sign = match fu.orientation {
            OrientType::Same => 1.0,
            OrientType::Opposite => -1.0,
            OrientType::Unknown => return Ok(None),
        };
        let Some(face_id) = fu.face else {
            return Ok(None);
        };
        if !seen_faces.insert(face_id) {
            return Ok(None);
        }
        let Ok(face) = b.face(face_id) else {
            return Ok(None);
        };
        let face_tol = face.tolerance;
        if !face_tol.is_finite() || face_tol < 0.0 {
            return Ok(None);
        }
        let u_len = face.uv_domain.u_interval().length();
        let v_len = face.uv_domain.v_interval().length();
        if !(u_len.is_finite() && v_len.is_finite() && u_len > EFF_ZERO && v_len > EFF_ZERO) {
            return Ok(None);
        }
        let Some(surf) = face.surface.as_ref() else {
            return Ok(None);
        };
        if surf.owner().is_none() {
            return Ok(None);
        }
        let SurfaceKind::Plane(plane) = surf.kind() else {
            return Ok(None);
        };
        let scale = plane.uv_scale();
        if !(scale.x.is_finite()
            && scale.y.is_finite()
            && scale.x.abs() > EFF_ZERO
            && scale.y.abs() > EFF_ZERO)
        {
            return Ok(None);
        }
        let pos = plane.position();
        let plane_origin = pos.origin();
        let x_axis = pos.x_axis();
        let y_axis = pos.y_axis();
        if !vec3_finite(plane_origin) || !axes_are_orthonormal(x_axis, y_axis) {
            return Ok(None);
        }
        let z_raw = ivl_vec_cross(ivl_vec_exact(x_axis), ivl_vec_exact(y_axis));
        let z_len = ivl_vec_dot(z_raw, z_raw).sqrt();
        if !z_len.is_finite() || z_len.lo <= 0.5 {
            return Ok(None);
        }
        let n_ivl = [
            (z_raw[0] / z_len).mul_f64(fu_sign),
            (z_raw[1] / z_len).mul_f64(fu_sign),
            (z_raw[2] / z_len).mul_f64(fu_sign),
        ];
        if !(n_ivl[0].is_finite() && n_ivl[1].is_finite() && n_ivl[2].is_finite()) {
            return Ok(None);
        }
        let plane_origin_ivl = ivl_vec_exact(plane_origin);

        if fu.loopuses.is_empty() {
            return Ok(None);
        }

        let mut face_origin: Option<Vec3> = None;
        let mut face_origin_dev = Ivl::from(0.0);
        let mut max_face_tol = face_tol;
        let mut area_2x = Ivl::from(0.0);

        for &lu_id in &fu.loopuses {
            let Ok(lu) = b.loopuse(lu_id) else {
                return Ok(None);
            };
            let LoopuseStart::Edgeuse(Some(start_eu)) = lu.start else {
                return Ok(None);
            };
            let mut cur_eu = start_eu;
            let mut steps = 0usize;
            loop {
                k.check_cancelled(OP)?;
                steps += 1;
                if steps > max_eu_steps {
                    return Ok(None);
                }
                let Ok(eu_rec) = b.edgeuse(cur_eu) else {
                    return Ok(None);
                };
                let Some(next_eu) = eu_rec.ccw else {
                    return Ok(None);
                };
                let Some(edge_id) = eu_rec.edge else {
                    return Ok(None);
                };
                let eu_orient = eu_rec.orientation;
                if eu_orient == OrientType::Unknown {
                    return Ok(None);
                }
                let Some(start_vu) = eu_rec.vertexuse else {
                    return Ok(None);
                };
                let Some(start_v_id) = b.vertexuse(start_vu).ok().and_then(|r| r.vertex) else {
                    return Ok(None);
                };
                let Some(end_vu) = b.edgeuse(next_eu).ok().and_then(|r| r.vertexuse) else {
                    return Ok(None);
                };
                let Some(end_v_id) = b.vertexuse(end_vu).ok().and_then(|r| r.vertex) else {
                    return Ok(None);
                };

                let (Ok(v_start), Ok(v_end)) = (b.vertex(start_v_id), b.vertex(end_v_id)) else {
                    return Ok(None);
                };
                let (p_start, t_start) = (v_start.point, v_start.tolerance);
                let (p_end, t_end) = (v_end.point, v_end.tolerance);
                if !vec3_finite(p_start)
                    || !vec3_finite(p_end)
                    || !t_start.is_finite()
                    || t_start < 0.0
                    || !t_end.is_finite()
                    || t_end < 0.0
                {
                    return Ok(None);
                }

                let Ok(edge_rec) = b.edge(edge_id) else {
                    return Ok(None);
                };
                let edge_tol = edge_rec.tolerance;
                if !edge_tol.is_finite() || edge_tol < 0.0 {
                    return Ok(None);
                }
                let ivl_min = edge_rec.interval.min();
                let ivl_max = edge_rec.interval.max();
                if !ivl_min.is_finite() || !ivl_max.is_finite() || ivl_min > ivl_max {
                    return Ok(None);
                }

                let r_start = face_tol + edge_tol + t_start;
                let r_end = face_tol + edge_tol + t_end;
                let r_edge = face_tol + edge_tol;
                if !r_start.is_finite() || !r_end.is_finite() {
                    return Ok(None);
                }
                max_face_tol = max_face_tol.max(r_start).max(r_end);

                // Verify both endpoints lie within `face.tol + edge.tol + vertex.tol` of the plane.
                let dev_start =
                    ivl_vec_dot(ivl_vec_sub(ivl_vec_exact(p_start), plane_origin_ivl), n_ivl);
                let dev_end =
                    ivl_vec_dot(ivl_vec_sub(ivl_vec_exact(p_end), plane_origin_ivl), n_ivl);
                if !dev_start.is_finite()
                    || !dev_end.is_finite()
                    || dev_start.mag() > r_start
                    || dev_end.mag() > r_end
                {
                    return Ok(None);
                }

                if shift_origin.is_none() {
                    shift_origin = Some(p_start);
                }
                let v0 = if let Some(v0) = face_origin {
                    v0
                } else {
                    face_origin = Some(p_start);
                    face_origin_dev = dev_start;
                    p_start
                };
                let v0_ivl = ivl_vec_exact(v0);

                // Record 2-manifold edge pairing and face-use connectivity.
                match edge_uses.get_mut(&edge_id) {
                    None => {
                        edge_uses.insert(
                            edge_id,
                            PlanarEdgePairing::One {
                                fu_idx,
                                start: start_v_id,
                                end: end_v_id,
                                orient: eu_orient,
                            },
                        );
                    }
                    Some(slot) => {
                        let PlanarEdgePairing::One {
                            fu_idx: prev_fu,
                            start: prev_start,
                            end: prev_end,
                            orient: prev_orient,
                        } = *slot
                        else {
                            return Ok(None);
                        };
                        if prev_fu == fu_idx
                            || prev_start != end_v_id
                            || prev_end != start_v_id
                            || prev_orient == eu_orient
                        {
                            return Ok(None);
                        }
                        *slot = PlanarEdgePairing::Two;
                        let Some(ra) = dsu_find(&mut parent, prev_fu) else {
                            return Ok(None);
                        };
                        let Some(rb) = dsu_find(&mut parent, fu_idx) else {
                            return Ok(None);
                        };
                        if ra != rb {
                            let Some(slot_rb) = parent.get_mut(rb) else {
                                return Ok(None);
                            };
                            *slot_rb = ra;
                            merges += 1;
                        }
                    }
                }

                // Helper closure for one straight segment `a -> b` widened by `(r_a, r_b)`.
                let mut add_segment = |a: Vec3, r_a: f64, b_pt: Vec3, r_b: f64| -> Option<()> {
                    let da = ivl_vec_widen(ivl_vec_sub(ivl_vec_exact(a), v0_ivl), r_a);
                    let db = ivl_vec_widen(ivl_vec_sub(ivl_vec_exact(b_pt), v0_ivl), r_b);
                    let contrib = ivl_vec_dot(ivl_vec_cross(da, db), n_ivl);
                    if !contrib.is_finite() {
                        return None;
                    }
                    area_2x = area_2x + contrib;
                    Some(())
                };

                let Some(curve) = edge_rec.curve.as_ref() else {
                    return Ok(None);
                };
                match curve.kind() {
                    CurveKind::Line(line) => {
                        let p_min = line.evaluate_point(ivl_min);
                        let p_max = line.evaluate_point(ivl_max);
                        if !vec3_finite(p_min) || !vec3_finite(p_max) {
                            return Ok(None);
                        }
                        let (c_start, c_end) = match eu_orient {
                            OrientType::Same => (p_min, p_max),
                            OrientType::Opposite => (p_max, p_min),
                            OrientType::Unknown => return Ok(None),
                        };
                        let (Some(ds), Some(de)) = (
                            norm_up(
                                c_start.x - p_start.x,
                                c_start.y - p_start.y,
                                c_start.z - p_start.z,
                            ),
                            norm_up(c_end.x - p_end.x, c_end.y - p_end.y, c_end.z - p_end.z),
                        ) else {
                            return Ok(None);
                        };
                        if ds > t_start + edge_tol || de > t_end + edge_tol {
                            return Ok(None);
                        }
                        if add_segment(p_start, r_start, p_end, r_end).is_none() {
                            return Ok(None);
                        }
                    }
                    CurveKind::BSpline(bs) => {
                        let Some(nurb) = bs.gw_nurb() else {
                            return Ok(None);
                        };
                        if nurb.degree() != 1
                            || bs.dim() != 3
                            || bs.is_rational().ok() != Some(false)
                        {
                            return Ok(None);
                        }
                        let cpts = nurb.cpts();
                        let knots = nurb.knots();
                        if cpts.len() < 2 || knots.len() != cpts.len() + 2 {
                            return Ok(None);
                        }
                        let (u0, um) = nurb.param_bounds();
                        if !u0.is_finite()
                            || !um.is_finite()
                            || knots.first() != knots.get(1)
                            || knots.last() != knots.get(knots.len() - 2)
                            || !knots.iter().all(|k| k.is_finite())
                            || !knots.windows(2).all(|w| w.first() <= w.get(1))
                        {
                            return Ok(None);
                        }
                        if cpts.len() == 2 {
                            if ivl_min < u0 || ivl_max > um {
                                return Ok(None);
                            }
                            let (Ok(p_min), Ok(p_max)) =
                                (bs.evaluate_point(ivl_min), bs.evaluate_point(ivl_max))
                            else {
                                return Ok(None);
                            };
                            if !vec3_finite(p_min) || !vec3_finite(p_max) {
                                return Ok(None);
                            }
                            let (c_start, c_end) = match eu_orient {
                                OrientType::Same => (p_min, p_max),
                                OrientType::Opposite => (p_max, p_min),
                                OrientType::Unknown => return Ok(None),
                            };
                            let (Some(ds), Some(de)) = (
                                norm_up(
                                    c_start.x - p_start.x,
                                    c_start.y - p_start.y,
                                    c_start.z - p_start.z,
                                ),
                                norm_up(c_end.x - p_end.x, c_end.y - p_end.y, c_end.z - p_end.z),
                            ) else {
                                return Ok(None);
                            };
                            if ds > t_start + edge_tol || de > t_end + edge_tol {
                                return Ok(None);
                            }
                            if add_segment(p_start, r_start, p_end, r_end).is_none() {
                                return Ok(None);
                            }
                        } else {
                            // Multi-segment degree-1 polyline: require full unclamped span and
                            // sum every control-polygon segment (never collapse to endpoints).
                            if ivl_min != u0 || ivl_max != um {
                                return Ok(None);
                            }
                            let cp_pt = |idx: usize| -> Option<Vec3> {
                                let cp = cpts.get(idx)?;
                                if (cp.w != NOW && cp.w != 1.0) || cp.z == NOZ {
                                    return None;
                                }
                                let p = Vec3::new(cp.x, cp.y, cp.z);
                                vec3_finite(p).then_some(p)
                            };
                            let n_cpts = cpts.len();
                            let idx_at = |step: usize| -> usize {
                                if eu_orient == OrientType::Same {
                                    step
                                } else {
                                    n_cpts - 1 - step
                                }
                            };
                            let (Some(first_cp), Some(last_cp)) =
                                (cp_pt(idx_at(0)), cp_pt(idx_at(n_cpts - 1)))
                            else {
                                return Ok(None);
                            };
                            let (Some(ds), Some(de)) = (
                                norm_up(
                                    first_cp.x - p_start.x,
                                    first_cp.y - p_start.y,
                                    first_cp.z - p_start.z,
                                ),
                                norm_up(
                                    last_cp.x - p_end.x,
                                    last_cp.y - p_end.y,
                                    last_cp.z - p_end.z,
                                ),
                            ) else {
                                return Ok(None);
                            };
                            if ds > t_start + edge_tol || de > t_end + edge_tol {
                                return Ok(None);
                            }
                            let mut prev_pt = p_start;
                            let mut prev_r = r_start;
                            for step in 1..n_cpts {
                                let (next_pt, next_r) = if step + 1 == n_cpts {
                                    (p_end, r_end)
                                } else {
                                    let Some(p) = cp_pt(idx_at(step)) else {
                                        return Ok(None);
                                    };
                                    let dev = ivl_vec_dot(
                                        ivl_vec_sub(ivl_vec_exact(p), plane_origin_ivl),
                                        n_ivl,
                                    );
                                    if !dev.is_finite() || dev.mag() > r_edge {
                                        return Ok(None);
                                    }
                                    (p, r_edge)
                                };
                                if add_segment(prev_pt, prev_r, next_pt, next_r).is_none() {
                                    return Ok(None);
                                }
                                prev_pt = next_pt;
                                prev_r = next_r;
                            }
                        }
                    }
                    _ => return Ok(None),
                }

                if next_eu == start_eu {
                    break;
                }
                cur_eu = next_eu;
            }
        }

        // Every planar face use in a properly oriented shell must enclose strictly positive area
        // about its face-use normal; an inverted or degenerate loop falls back to ray casting.
        if !area_2x.is_finite() || area_2x.lo <= 0.0 {
            return Ok(None);
        }
        let (Some(v0), Some(c)) = (face_origin, shift_origin) else {
            return Ok(None);
        };
        let h_raw =
            ivl_vec_dot(ivl_vec_sub(ivl_vec_exact(v0), ivl_vec_exact(c)), n_ivl) - face_origin_dev;
        let h_ivl = h_raw + Ivl::new(-max_face_tol, max_face_tol);
        if !h_ivl.is_finite() {
            return Ok(None);
        }
        vol_6x = vol_6x + h_ivl * area_2x;
        if !vol_6x.is_finite() {
            return Ok(None);
        }
    }

    // Require every edge to be shared by exactly two face uses with opposite directions and
    // require all face uses to form one single connected component.
    if edge_uses.is_empty()
        || !edge_uses
            .values()
            .all(|pairing| matches!(pairing, PlanarEdgePairing::Two))
        || merges + 1 != n_fus
    {
        return Ok(None);
    }

    if vol_6x.hi < 0.0 {
        Ok(Some(true))
    } else if vol_6x.lo > 0.0 {
        Ok(Some(false))
    } else {
        Ok(None)
    }
}

/// Classify a closed shell by parity of forward and backward ray intersections.
/// Errors propagate from face sampling and the ray/face intersections (whose other
/// failures skip the face, as upstream).
/// An empty or inconclusive set returns the upstream `SM_ERR`.
///
/// (Not upstream) For a single connected, closed 2-manifold shell of planar faces with straight
/// (or degree-1 B-spline) edges, the signed volume is certified first via Gauss's divergence
/// theorem in outward-rounded interval arithmetic ([`certified_planar_is_inner_shell`]); any
/// curved, open, non-manifold, disconnected or near-zero-volume shell falls back to ray casting.
///
/// (Not upstream) A ray with a counted hit that is a limit root
/// ([`crate::geom::solution_array::Solution::limit_root`]: a crossing of a leaf whose
/// certified pass stopped at its limit, whose partner may be unreported, which would turn
/// the ray's parity) is abandoned: its counts decide nothing, and the next sample's ray is
/// fired. The abandoned ray's hits are still solved, so the B-rep's trims are made as
/// before. Every other hit is counted as before, whatever its contact.
///
/// (Not upstream, SolidCraft#36481) A face with both sides in `faceuses` (one that lies inside
/// the shell) adds two for each hit, so it never changes a count's parity, which is all that
/// decides a ray. Each ray is fired at the other faces first, and at the doubled ones only
/// where those counts decide it: there a limit root of a doubled face still abandons it. The
/// answer is the one of firing at them all, but for the counts an undecided shell's error
/// names, which leave the doubled faces out. A shell a Boolean's merge had closed wrongly, 220
/// of its 224 faces with both sides in it, took a minute to come out undecided.
///
/// (Not upstream, SolidCraft#39525) A ray that starts close to another face ([`NEAR_START`]), or
/// that misses the face it starts on, answers only where no other ray does. It starts on a
/// sliver: two faces a few hundredths of a micron apart, which may even stand on the wrong side
/// of each other, so that the ray leaves the shell where it should enter it. From any other
/// face of a closed shell the answer is the same, so the order of asking changes nothing there.
/// A hollow whose last face was such a sliver came out inside out, and a shell added the hollow
/// to the part's volume.
///
/// The rays and face samples run on `b` itself, so the UV trim curves their face
/// classifications create stay on the B-rep, as upstream's `const` queries leave them.
/// The samples' dithers come from one generator the call makes from the kernel's seed
/// ([`Kernel::seeded_rng`]), drawn in the order of `faceuses`, so the answer is a function
/// of the B-rep, the face uses and the seed.
pub fn is_inner_shell(k: &mut Kernel, b: &mut Brep, faceuses: &[FaceuseId]) -> Result<bool> {
    if faceuses.is_empty() {
        return Err(SolidError::topology(OP, TopologyFailure::NoFaceUses));
    }
    if let Some(inner) = certified_planar_is_inner_shell(k, b, faceuses)? {
        return Ok(inner);
    }
    is_inner_shell_rays(k, b, faceuses)
}

fn is_inner_shell_rays(k: &mut Kernel, b: &mut Brep, faceuses: &[FaceuseId]) -> Result<bool> {
    let mut samples = 3;
    if faceuses.len() < 6 {
        samples *= 2;
    }
    if faceuses.len() < 3 {
        samples *= 2;
    }
    let mut rays = ShellRays::default();
    // each target face surface's cache, built on its first ray (upstream's
    // smsurf_GetSurfaceCache keeps one per surface; the rays do not change surfaces)
    let mut caches: BTreeMap<FaceId, HeldSolveCache<RaySurface>> = BTreeMap::new();
    // this call's own draws, from the start of the seed's sequence: each face use's sample
    // dithers take the next draws, in the order of `faceuses`
    let mut rng = k.seeded_rng();
    let (single, doubled) = ray_targets(b, faceuses)?;
    // the first answer of a ray that starts on a sliver
    let mut doubtful = None;
    for &source in faceuses {
        let source = b.faceuse(source)?;
        let (f, orientation) = (link(source.face, NO_FACE)?, source.orientation);
        let drawn = face::points_in_face_drawing(k, b, f, samples, &mut rng);
        let Some(drawn) = or_held(drawn, doubtful)? else {
            continue;
        };
        let mut points = drawn.pv;
        if orientation == OrientType::Opposite {
            for pair in points.chunks_exact_mut(2) {
                if let Some(normal) = pair.get_mut(1) {
                    *normal *= -1.0;
                }
            }
        }
        for pair in points.chunks_exact(2) {
            let (Some(&origin), Some(&direction)) = (pair.first(), pair.get(1)) else {
                continue;
            };
            let hits = ray_hits(k, b, &single, f, &mut caches, origin, direction);
            let Some((hits, on_sliver)) = or_held(hits, doubtful)? else {
                continue;
            };
            let mut count = ray_count(&hits);
            if count.decides().is_some() && !doubled.is_empty() {
                let twice = ray_hits(k, b, &doubled, f, &mut caches, origin, direction);
                let Some((twice, _)) = or_held(twice, doubtful)? else {
                    continue;
                };
                if ray_count(&twice) == RayCount::Abandoned {
                    count = RayCount::Abandoned;
                }
            }
            if let Some(inner) = rays.ray(count) {
                if !on_sliver {
                    return Ok(inner);
                }
                doubtful = doubtful.or(Some(inner));
            }
        }
    }
    doubtful.map_or_else(|| rays.after_samples(), Ok)
}

/// `asked`, or `None` where it failed (not for a cancel) with an answer of a sliver's ray `held`:
/// that answer stands, as it did when the ray that gave it was the last one asked.
fn or_held<T>(asked: Result<T>, held: Option<bool>) -> Result<Option<T>> {
    match asked {
        Ok(got) => Ok(Some(got)),
        Err(e) if held.is_some() && !e.is_cancelled() => Ok(None),
        Err(e) => Err(e),
    }
}

/// A target face's tolerance and the hits on it of a ray of [`is_inner_shell`]: each its line
/// parameter and whether it is a limit root.
type FaceHits = (f64, Vec<(f64, bool)>);

/// The faces of `faceuses` a ray of [`is_inner_shell`] is fired at, in the order of their first
/// use: those listed an odd number of times, and the others, whose hits count an even number of
/// times.
fn ray_targets(b: &Brep, faceuses: &[FaceuseId]) -> Result<(Vec<FaceId>, Vec<FaceId>)> {
    let mut odd: BTreeMap<FaceId, bool> = BTreeMap::new();
    let mut order = Vec::new();
    for &faceuse in faceuses {
        let f = link(b.faceuse(faceuse)?.face, NO_FACE)?;
        if let Some(odd) = odd.get_mut(&f) {
            *odd = !*odd;
        } else {
            odd.insert(f, true);
            order.push(f);
        }
    }
    Ok(order
        .into_iter()
        .partition(|f| odd.get(f).copied().unwrap_or(false)))
}

/// How close to a ray's start, in tolerances of the face hit, another face makes the start one
/// on a sliver ([`is_inner_shell`]). Wide on purpose: such a ray is only asked last.
pub(crate) const NEAR_START: f64 = 100.0;

/// Each face's tolerance and the hits on it of the line through `origin` along `direction`
/// ([`line_parameters`]); a face whose intersection fails is skipped, as upstream. Also whether
/// `origin`, a point of `source`, stands on a sliver: another face is hit within [`NEAR_START`]
/// of its tolerances, on either side, or `source` itself is not hit there.
fn ray_hits(
    k: &Kernel,
    b: &mut Brep,
    targets: &[FaceId],
    source: FaceId,
    caches: &mut BTreeMap<FaceId, HeldSolveCache<RaySurface>>,
    origin: Vec3,
    direction: Vec3,
) -> Result<(Vec<FaceHits>, bool)> {
    let mut faces = Vec::new();
    let (mut on_source, mut near_another) = (!targets.contains(&source), false);
    for &f in targets {
        let tol = b.face(f)?.tolerance;
        let held = caches.entry(f).or_default();
        k.work_counters.add_inner_shell_ray_solve();
        match line_parameters(k, b, f, held, origin, direction) {
            Ok(parameters) => {
                let near = parameters.iter().any(|&(t, _)| t.abs() <= NEAR_START * tol);
                if f == source {
                    on_source |= near;
                } else {
                    near_another |= near;
                }
                faces.push((tol, parameters));
            }
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => (),
        }
    }
    Ok((faces, near_another || !on_source))
}

/// What one ray of [`is_inner_shell`] counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RayCount {
    /// The hits beyond each face's tolerance ahead of the ray's start and behind it.
    Counts { forward: u64, backward: u64 },
    /// (Not upstream) A counted hit is a limit root: the ray decides nothing.
    Abandoned,
}

impl RayCount {
    /// Whether the shell is inner, when this ray decides it: an odd count on one side and an
    /// even one on the other.
    const fn decides(self) -> Option<bool> {
        match self {
            Self::Counts { forward, backward } => match (forward % 2, backward % 2) {
                (1, 0) => Some(true),
                (0, 1) => Some(false),
                _ => None,
            },
            Self::Abandoned => None,
        }
    }
}

/// The count of one ray of [`is_inner_shell`] from each target face's `(tolerance, hits)`
/// (each hit its line parameter and whether it is a limit root): a hit within its face's
/// tolerance of the start is not counted, and a counted limit root abandons the ray.
fn ray_count(faces: &[FaceHits]) -> RayCount {
    let (mut forward, mut backward) = (0_u64, 0_u64);
    let mut limit = false;
    for (tol, hits) in faces {
        for &(t, limit_root) in hits {
            if t < -tol {
                backward += 1;
            } else if t > *tol {
                forward += 1;
            } else {
                continue;
            }
            limit |= limit_root;
        }
    }
    if limit {
        RayCount::Abandoned
    } else {
        RayCount::Counts { forward, backward }
    }
}

/// The rays of [`is_inner_shell`] in the order fired: the counts of the last one.
#[derive(Debug, Default)]
struct ShellRays {
    forward: u64,
    backward: u64,
}

impl ShellRays {
    /// Takes the next ray: whether the shell is inner when the ray decides it. An
    /// abandoned ray leaves no counts (no partial count reaches [`Self::after_samples`]).
    fn ray(&mut self, count: RayCount) -> Option<bool> {
        let (forward, backward) = match count {
            RayCount::Counts { forward, backward } => (forward, backward),
            RayCount::Abandoned => (0, 0),
        };
        self.forward = forward;
        self.backward = backward;
        count.decides()
    }

    /// The answer when no ray decided, from the last ray's counts (upstream's checks after
    /// the samples); the error when they do not decide either.
    fn after_samples(&self) -> Result<bool> {
        let (forward, backward) = (self.forward, self.backward);
        if forward > backward && backward == 0 && forward % 2 != 0 {
            return Ok(true);
        }
        if backward > forward && forward == 0 && backward % 2 != 0 {
            return Ok(false);
        }
        Err(SolidError::topology(
            OP,
            TopologyFailure::ShellSideUndecided { forward, backward },
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One ray of `is_inner_shell`: hits within a face's tolerance of the start are not
    /// counted, limit root or not; every other hit that is no limit root is counted as
    /// upstream counts it (whatever its contact); a counted limit root abandons the ray.
    #[test]
    fn a_counted_limit_root_abandons_the_ray_and_a_start_hit_does_not() {
        let (limit, plain) = (true, false);
        let counts = |forward, backward| RayCount::Counts { forward, backward };
        assert_eq!(
            ray_count(&[
                (1e-3, vec![(5.0, plain), (-2.0, plain)]),
                (1e-2, vec![(7.0, plain)])
            ]),
            counts(2, 1)
        );
        assert_eq!(
            ray_count(&[(1e-3, vec![(5e-4, limit), (3.0, plain)])]),
            counts(1, 0)
        );
        assert_eq!(ray_count(&[(1e-3, vec![(-5e-4, limit)])]), counts(0, 0));
        assert_eq!(
            ray_count(&[(1e-3, vec![(3.0, plain)]), (1e-3, vec![(4.0, limit)])]),
            RayCount::Abandoned
        );
        assert_eq!(
            ray_count(&[(1e-3, vec![(-4.0, limit)])]),
            RayCount::Abandoned
        );
    }

    /// The rays of `is_inner_shell` in order: a ray with an odd count ahead and an even one
    /// behind (or one hit) decides; an abandoned ray decides nothing and leaves no counts, so
    /// samples that are all abandoned end in the shell's undecided side with no counts (the
    /// error `is_inner_shell` returns), and an abandoned last ray hides the counts of the ray
    /// before it from the checks after the samples, which read the last ray's.
    #[test]
    fn abandoned_rays_decide_nothing_and_reach_no_check() {
        let undecided = |r: Result<bool>| match r {
            Err(e) => format!("{e:?}"),
            Ok(v) => panic!("decided {v}"),
        };
        let mut rays = ShellRays::default();
        assert_eq!(rays.ray(RayCount::Abandoned), None);
        assert_eq!(rays.ray(RayCount::Abandoned), None);
        let none = undecided(rays.after_samples());
        assert!(none.contains("forward: 0, backward: 0"), "{none}");
        let mut rays = ShellRays::default();
        assert_eq!(
            rays.ray(RayCount::Counts {
                forward: 2,
                backward: 2
            }),
            None
        );
        assert_eq!(rays.ray(RayCount::Abandoned), None);
        let none = undecided(rays.after_samples());
        assert!(none.contains("forward: 0, backward: 0"), "{none}");
        let mut rays = ShellRays::default();
        assert_eq!(rays.ray(RayCount::Abandoned), None);
        assert_eq!(
            rays.ray(RayCount::Counts {
                forward: 3,
                backward: 0
            }),
            Some(true)
        );
        assert_eq!(
            rays.ray(RayCount::Counts {
                forward: 0,
                backward: 1
            }),
            Some(false)
        );
        assert_eq!(
            rays.ray(RayCount::Counts {
                forward: 1,
                backward: 1
            }),
            None
        );
    }
    /// On two boxes joined at a corner (12 faces), from each side of each face, the short search
    /// finds the 12 face uses the full walk marks; told of a 13th, or with one of them in
    /// another shell, it leaves the answer to the walk.
    #[test]
    fn the_short_search_finds_the_shell_the_full_walk_finds() {
        use crate::boolean::api_brep::boolean;
        use crate::geom::a_object::BooleanOperation;
        use crate::geom::context::ALL_MARKS;
        use crate::primitive::api_primitives::create_box;
        let mut k = Kernel::default();
        let one = create_box(&mut k, Vec3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let two = create_box(&mut k, Vec3::new(5.0, 5.0, 5.0), 10.0, 10.0, 10.0).unwrap();
        let mut b = boolean(&mut k, one, two, BooleanOperation::Union)
            .unwrap()
            .result;
        let starts: Vec<FaceuseId> = b.faceuses().iter().map(|(id, _)| id).collect();
        assert_eq!(starts.len(), 24);
        // the join removed face uses, so the ids left run past their number
        assert!(b.faceuses().slot_count() > starts.len());
        for &start in &starts {
            let shell = b.faceuse(start).unwrap().shell.unwrap();
            let mut walked = Vec::new();
            let mut lock =
                MarkLock::new(std::slice::from_mut(&mut k.context), 0, ALL_MARKS).unwrap();
            lock.new_mark(std::slice::from_mut(&mut k.context)).unwrap();
            let (mark, mut marks) = (lock.mark_type(), Marks::default());
            faceuse_traversal(&k, &b, &mut marks, start, mark, Some(&mut walked)).unwrap();
            lock.release(std::slice::from_mut(&mut k.context)).unwrap();
            let mut found = whole_shell_from(&b, start, shell, 12).unwrap().unwrap();
            assert_eq!(found.first(), Some(&start));
            walked.sort_unstable();
            found.sort_unstable();
            assert_eq!(found, walked);
            assert_eq!(whole_shell_from(&b, start, shell, 13).unwrap(), None);
        }
        let start = starts[0];
        let shell = b.faceuse(start).unwrap().shell.unwrap();
        let next = whole_shell_from(&b, start, shell, 12).unwrap().unwrap()[1];
        let mate = b.faceuse(start).unwrap().mate.unwrap();
        let other = b.faceuse(mate).unwrap().shell;
        b.faceuse_mut(next).unwrap().shell = other;
        assert_eq!(whole_shell_from(&b, start, shell, 11).unwrap(), None);
    }

    use crate::geom::context::MarkType;
    use crate::topology::{Edgeuse, EdgeuseOwner, Vertexuse, VertexuseOwner};

    #[test]
    fn face_edges_deduplicates_within_each_loop_but_retains_cross_loop_repeats() {
        use crate::topology::{Faceuse, Loopuse, LoopuseStart};
        let mut b = Brep::new();
        let shell = b.add_shell().unwrap();
        let face = b.add_face(shell).unwrap();
        let fu = b
            .add_faceuse_record(Faceuse {
                face: Some(face),
                ..Faceuse::default()
            })
            .unwrap();
        b.face_mut(face).unwrap().faceuse = Some(fu);
        let v = b.add_vertex(Vec3::ZERO).unwrap();
        let edge = b.add_edge(v, v).unwrap();
        for _ in 0..2 {
            let lu = b
                .add_loopuse_record(Loopuse {
                    faceuse: Some(fu),
                    ..Loopuse::default()
                })
                .unwrap();
            let a = b
                .add_edgeuse_record(Edgeuse {
                    edge: Some(edge),
                    owner: EdgeuseOwner::Loopuse(Some(lu)),
                    ..Edgeuse::default()
                })
                .unwrap();
            let z = b
                .add_edgeuse_record(Edgeuse {
                    edge: Some(edge),
                    owner: EdgeuseOwner::Loopuse(Some(lu)),
                    ccw: Some(a),
                    cw: Some(a),
                    ..Edgeuse::default()
                })
                .unwrap();
            b.edgeuse_mut(a).unwrap().ccw = Some(z);
            b.edgeuse_mut(a).unwrap().cw = Some(z);
            b.loopuse_mut(lu).unwrap().start = LoopuseStart::Edgeuse(Some(a));
            b.faceuse_mut(fu).unwrap().loopuses.push(lu);
        }
        assert_eq!(face_edges(&b, face).unwrap(), [edge, edge]);
    }

    #[test]
    fn long_wire_chain_uses_no_recursion_and_keeps_depth_first_order() {
        let mut b = Brep::new();
        let shell = b.add_shell().unwrap();
        let mut previous = b.add_vertex(Vec3::new(0.0, 0.0, 0.0)).unwrap();
        let n = 6000;
        for i in 0..n {
            let next = b.add_vertex(Vec3::new(f64::from(i + 1), 0.0, 0.0)).unwrap();
            let e = b.add_edge(previous, next).unwrap();
            for (v, orientation) in [(previous, OrientType::Same), (next, OrientType::Opposite)] {
                let eu = b
                    .add_edgeuse_record(Edgeuse {
                        edge: Some(e),
                        owner: EdgeuseOwner::Shell(Some(shell)),
                        orientation,
                        ..Edgeuse::default()
                    })
                    .unwrap();
                let vu = b
                    .add_vertexuse_record(Vertexuse {
                        vertex: Some(v),
                        owner: VertexuseOwner::Edgeuse(Some(eu)),
                        ..Vertexuse::default()
                    })
                    .unwrap();
                b.edgeuse_mut(eu).unwrap().vertexuse = Some(vu);
                b.vertex_mut(v).unwrap().vertexuses.push(vu);
                b.edge_mut(e).unwrap().edgeuses.push(eu);
            }
            previous = next;
        }
        let mut k = Kernel::default();
        let lock = MarkLock::new(
            std::slice::from_mut(&mut k.context),
            0,
            MarkType::Mark2.code(),
        )
        .unwrap();
        let mut marks = Marks::default();
        let mut edges = Vec::new();
        let mut vertices = Vec::new();
        collect_wire_edges(
            &k,
            &b,
            &mut marks,
            Some(EdgeId::from_index(0)),
            lock.mark_type(),
            &mut edges,
            Some(&mut vertices),
        )
        .unwrap();
        assert_eq!(edges.len(), n as usize);
        assert_eq!(vertices.len(), n as usize + 1);
        assert!(edges
            .iter()
            .enumerate()
            .all(|(i, e)| e.index() as usize == i));
        assert!(vertices
            .iter()
            .enumerate()
            .all(|(i, v)| v.index() as usize == i));
    }

    #[test]
    fn a_shell_walk_asked_about_vertices_ends_at_the_last_of_them() {
        let mut k = Kernel::default();
        let b = crate::primitive::api_primitives::create_box(&mut k, Vec3::ZERO, 10.0, 20.0, 30.0)
            .unwrap();
        let vertices = b.vertex_list().to_vec();
        assert_eq!(vertices.len(), 8);
        let start = vertices[0];
        let shell = vertexuse::shell(&b, vertex::vertexuses(&b, start).unwrap()[0])
            .unwrap()
            .unwrap();
        let lock = MarkLock::new(
            std::slice::from_mut(&mut k.context),
            0,
            crate::geom::context::ALL_MARKS,
        )
        .unwrap();
        // the faces a walk asked about `asked` marks, the vertices it marks, those it leaves
        let mut walk = |asked: &[VertexId]| {
            let mut marks = Marks::default();
            let mut left: BTreeSet<VertexId> = asked.iter().copied().collect();
            let before = k.work_counters.shell_traversal_faces();
            shell_traversal_to_vertices(&mut k, &b, &mut marks, start, shell, &mut left, &lock)
                .unwrap();
            let faces = k.work_counters.shell_traversal_faces() - before;
            let marked = vertices
                .iter()
                .filter(|&&v| marks.is_marked(&k, Entity::Vertex(v), lock.mark_type()))
                .count();
            (faces, marked, left)
        };
        // nothing asked: everything the shell joins to the start, as `shell_traversal`
        assert_eq!(walk(&[]), (6, 8, BTreeSet::new()));
        // the start alone: the face of its first use, and no further
        assert_eq!(walk(&[start]), (1, 1, BTreeSet::new()));
        // every vertex: each one marked, as the whole walk marks them
        let (_, marked, left) = walk(&vertices);
        assert_eq!((marked, left), (8, BTreeSet::new()));
        // a vertex the shell does not join is left, after the whole walk
        let stray = VertexId::from_index(u32::MAX);
        assert_eq!(walk(&[start, stray]), (6, 8, BTreeSet::from([stray])));
    }

    /// A wire chain `v0 - v1 - ...` in one shell, each edge with an edge use at each end; the
    /// use at `unlinked`'s end of its edge to the next vertex is left off that edge's list, so
    /// it has no mate: a link a walk cannot read.
    fn chain_with_an_unlinked_use(len: u32, unlinked: usize) -> (Brep, ShellId, Vec<VertexId>) {
        let mut b = Brep::new_with_infinite_region().unwrap();
        let region = b.infinite_region();
        let shell = b.add_shell().unwrap();
        if let Some(r) = region {
            b.shell_mut(shell).unwrap().region = Some(r);
            b.region_mut(r).unwrap().shells.push(shell);
        }
        let v: Vec<VertexId> = (0..len)
            .map(|i| b.add_vertex(Vec3::new(f64::from(i), 0.0, 0.0)).unwrap())
            .collect();
        for (i, pair) in v.windows(2).enumerate() {
            let e = b.add_edge(pair[0], pair[1]).unwrap();
            for (end, orientation) in [(pair[0], OrientType::Same), (pair[1], OrientType::Opposite)]
            {
                let eu = b
                    .add_edgeuse_record(Edgeuse {
                        edge: Some(e),
                        owner: EdgeuseOwner::Shell(Some(shell)),
                        orientation,
                        ..Edgeuse::default()
                    })
                    .unwrap();
                let vu = b
                    .add_vertexuse_record(Vertexuse {
                        vertex: Some(end),
                        owner: VertexuseOwner::Edgeuse(Some(eu)),
                        ..Vertexuse::default()
                    })
                    .unwrap();
                b.edgeuse_mut(eu).unwrap().vertexuse = Some(vu);
                b.vertex_mut(end).unwrap().vertexuses.push(vu);
                if !(i == unlinked && end == pair[0]) {
                    b.edge_mut(e).unwrap().edgeuses.push(eu);
                }
            }
        }
        (b, shell, v)
    }

    /// What a face delete reads from a shell walk: the asked vertices it marked and those it
    /// left, or its error.
    type WalkAnswer = std::result::Result<(Vec<VertexId>, BTreeSet<VertexId>), String>;

    /// The answer of the walk a face delete runs (`shell_traversal_to_vertices`), then that of
    /// the breadth-first walk from `start` alone (`shell_connectivity` with `asked`).
    fn both_walk_answers(
        k: &mut Kernel,
        b: &Brep,
        shell: ShellId,
        start: VertexId,
        asked: &[VertexId],
        lock: &MarkLock,
    ) -> [WalkAnswer; 2] {
        let answer = |k: &Kernel, marks: &Marks, r: Result<()>, left| -> WalkAnswer {
            r.map(|()| {
                let marked = asked
                    .iter()
                    .copied()
                    .filter(|&v| marks.is_marked(k, Entity::Vertex(v), lock.mark_type()))
                    .collect();
                (marked, left)
            })
            .map_err(|e| format!("{e:?}"))
        };
        let mut marks = Marks::default();
        let mut left: BTreeSet<VertexId> = asked.iter().copied().collect();
        let r = shell_traversal_to_vertices(k, b, &mut marks, start, shell, &mut left, lock);
        let walk = answer(k, &marks, r, left);
        let mut marks = Marks::default();
        let mut left: BTreeSet<VertexId> = asked.iter().copied().collect();
        lock.new_mark(std::slice::from_mut(&mut k.context)).unwrap();
        let first_use = vertex::vertexuses(b, start).unwrap()[0];
        let r = shell_connectivity(
            k,
            b,
            &mut marks,
            first_use,
            shell,
            lock.mark_type(),
            &mut None,
            &mut None,
            &mut left,
        );
        [walk, answer(k, &marks, r, left)]
    }

    /// A walk from an asked vertex that meets a link it cannot read hands the question back to
    /// the walk from the start (bherbruck on #32446). Stopped there, it would still hold what
    /// it had reached; the start's walk would only join that and not walk past it, so an asked
    /// vertex beyond it was left out, and a face delete split the shell where the walk from the
    /// start reports the broken link. Asserts the answer (the asked vertices marked, those
    /// left, or the error) equals the breadth-first walk's from the start: its error when it
    /// reads the broken link, its answer when it ends before reaching it.
    #[test]
    fn a_broken_link_beside_an_asked_vertex_leaves_the_answer_to_the_walk_from_the_start() {
        let mut k = Kernel::default();
        let lock = MarkLock::new(
            std::slice::from_mut(&mut k.context),
            0,
            crate::geom::context::ALL_MARKS,
        )
        .unwrap();
        // v1 is joined to the start by its first edge, its use on the edge to v2 has no mate,
        // and v5 lies past it
        let (b, shell, v) = chain_with_an_unlinked_use(6, 1);
        let [walk, from_start] = both_walk_answers(&mut k, &b, shell, v[0], &[v[1], v[5]], &lock);
        assert!(from_start.is_err(), "{from_start:?}");
        assert_eq!(walk, from_start);
        // the use without a mate past both asked vertices, beside v5: the walk from the start
        // marks both before it would read it
        let (b, shell, v) = chain_with_an_unlinked_use(7, 5);
        let [walk, from_start] = both_walk_answers(&mut k, &b, shell, v[0], &[v[1], v[5]], &lock);
        assert_eq!(from_start, Ok((vec![v[1], v[5]], BTreeSet::new())));
        assert_eq!(walk, from_start);
    }

    /// (#32446 review) Which broken links a walk reports depends on the order it visits: the walk
    /// from the start ends at the last asked vertex, as on `main`, and the meeting walk visits in
    /// another order. On a chain of 4 vertices whose use at v2 on the edge to v3 has no mate,
    /// asked from v2 about v0 and v2, the walk from the start reads that use first and reports
    /// it; the meeting walk joins v0 to v2 through v1 before it would, and answers that both are
    /// joined, which they are. What it keeps is what bherbruck's case broke: every vertex it
    /// marks is joined by links it read, and it leaves a vertex unjoined only after reading every
    /// link on the start's side.
    #[test]
    fn a_broken_link_off_the_joining_path_is_reported_only_by_a_walk_that_reads_it() {
        let mut k = Kernel::default();
        let lock = MarkLock::new(
            std::slice::from_mut(&mut k.context),
            0,
            crate::geom::context::ALL_MARKS,
        )
        .unwrap();
        let (b, shell, v) = chain_with_an_unlinked_use(4, 2);
        let [walk, from_start] = both_walk_answers(&mut k, &b, shell, v[2], &[v[0], v[2]], &lock);
        assert!(from_start.is_err(), "{from_start:?}");
        assert_eq!(walk, Ok((vec![v[0], v[2]], BTreeSet::new())));
    }

    #[test]
    fn wire_split_check_detects_connected_and_split_wire_components() {
        let mut k = Kernel::default();
        let mut b = Brep::new_with_infinite_region().unwrap();
        let region = b.infinite_region();
        // Build two disconnected 2-edge wire chains in the same shell (simulating the state
        // right after removing a bridging wire edge between two vertices of a shell).
        let shell = b.add_shell().unwrap();
        if let Some(r) = region {
            b.shell_mut(shell).unwrap().region = Some(r);
            b.region_mut(r).unwrap().shells.push(shell);
        }
        let add_wire = |b: &mut Brep, v1: VertexId, v2: VertexId| -> EdgeId {
            let e = b.add_edge(v1, v2).unwrap();
            for (v, orientation) in [(v1, OrientType::Same), (v2, OrientType::Opposite)] {
                let eu = b
                    .add_edgeuse_record(Edgeuse {
                        edge: Some(e),
                        owner: EdgeuseOwner::Shell(Some(shell)),
                        orientation,
                        ..Edgeuse::default()
                    })
                    .unwrap();
                let vu = b
                    .add_vertexuse_record(Vertexuse {
                        vertex: Some(v),
                        owner: VertexuseOwner::Edgeuse(Some(eu)),
                        ..Vertexuse::default()
                    })
                    .unwrap();
                b.edgeuse_mut(eu).unwrap().vertexuse = Some(vu);
                b.vertex_mut(v).unwrap().vertexuses.push(vu);
                b.edge_mut(e).unwrap().edgeuses.push(eu);
            }
            e
        };
        let v0 = b.add_vertex(Vec3::new(0.0, 0.0, 0.0)).unwrap();
        let v1 = b.add_vertex(Vec3::new(1.0, 0.0, 0.0)).unwrap();
        let v2 = b.add_vertex(Vec3::new(2.0, 0.0, 0.0)).unwrap();
        let v3 = b.add_vertex(Vec3::new(10.0, 0.0, 0.0)).unwrap();
        let v4 = b.add_vertex(Vec3::new(11.0, 0.0, 0.0)).unwrap();
        let _ = add_wire(&mut b, v0, v1);
        let _ = add_wire(&mut b, v1, v2);
        let _ = add_wire(&mut b, v3, v4);

        let mut lock = MarkLock::new(
            std::slice::from_mut(&mut k.context),
            0,
            crate::geom::context::ALL_MARKS,
        )
        .unwrap();
        // v0 and v2 are connected through v1.
        assert!(matches!(
            shell_wire_split_check(&mut k, &b, v0, v2, shell, &lock).unwrap(),
            WireSplitCheck::Connected
        ));
        // v0 and v3 are in separate components of the same shell.
        assert!(matches!(
            shell_wire_split_check(&mut k, &b, v0, v3, shell, &lock).unwrap(),
            WireSplitCheck::Split {
                v1_has_faceuse: false,
                v1_first_edgeuse: Some(_),
                ..
            }
        ));
        // Add a longer chain on v0's side ending in a face use so v2's tiny wire component
        // (v3-v4) exhausts before v1's search reaches the face (`v1_exhausted == false`,
        // `v1_has_faceuse == false`).
        let v5 = b.add_vertex(Vec3::new(3.0, 0.0, 0.0)).unwrap();
        let v6 = b.add_vertex(Vec3::new(4.0, 0.0, 0.0)).unwrap();
        let _ = add_wire(&mut b, v2, v5);
        let _ = add_wire(&mut b, v5, v6);
        let f_id = b
            .add_face_record(crate::topology::Face::new(shell))
            .unwrap();
        let fu_id = b
            .add_faceuse_record(crate::topology::Faceuse {
                face: Some(f_id),
                shell: Some(shell),
                ..crate::topology::Faceuse::default()
            })
            .unwrap();
        let lu_id = b
            .add_loopuse_record(crate::topology::Loopuse {
                faceuse: Some(fu_id),
                ..crate::topology::Loopuse::default()
            })
            .unwrap();
        let vu_face = b
            .add_vertexuse_record(Vertexuse {
                vertex: Some(v6),
                owner: VertexuseOwner::Loopuse(Some(lu_id)),
                ..Vertexuse::default()
            })
            .unwrap();
        b.vertex_mut(v6).unwrap().vertexuses.push(vu_face);
        b.loopuse_mut(lu_id).unwrap().start = LoopuseStart::Vertexuse(Some(vu_face));
        b.faceuse_mut(fu_id).unwrap().loopuses.push(lu_id);
        assert!(matches!(
            shell_wire_split_check(&mut k, &b, v0, v3, shell, &lock).unwrap(),
            WireSplitCheck::Split {
                v1_exhausted: false,
                v1_has_faceuse: false,
                v1_first_edgeuse: Some(_),
            }
        ));
        lock.release(std::slice::from_mut(&mut k.context)).unwrap();
    }

    #[test]
    fn no_mark_is_rejected_and_dangling_ids_do_not_panic() {
        let k = Kernel::default();
        let b = Brep::new();
        let mut marks = Marks::default();
        assert!(collect_wire_edges(
            &k,
            &b,
            &mut marks,
            Some(EdgeId::from_index(u32::MAX)),
            MarkType::NoMark,
            &mut Vec::new(),
            None
        )
        .is_err());
        assert!(collect_faces(
            &k,
            &b,
            &mut marks,
            Some(FaceId::from_index(u32::MAX)),
            MarkType::Mark2,
            &mut Vec::new(),
            None,
            None
        )
        .is_err());
    }

    #[test]
    fn has_lamina_edge_matches_face_edges_scan() {
        use crate::curve::curve::Curve;
        use crate::math::Point3;
        use crate::primitive::api_curves::create_line_segment;
        use crate::primitive::api_primitives::create_box;
        use crate::primitive::api_trim_ops::create_planar_faces;

        let mut k = Kernel::default();
        // Closed manifold box: no face has a lamina edge.
        let closed = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        for &f in closed.face_list() {
            assert!(!has_lamina_edge(&closed, f).unwrap());
        }

        // Open planar plate with multiple holes: all edges are lamina.
        let rect = |x0: f64, y0: f64, x1: f64, y1: f64| -> Vec<Curve> {
            let pts = [
                Point3::new(x0, y0, 0.0),
                Point3::new(x1, y0, 0.0),
                Point3::new(x1, y1, 0.0),
                Point3::new(x0, y1, 0.0),
                Point3::new(x0, y0, 0.0),
            ];
            pts.windows(2)
                .map(|w| Curve::from(create_line_segment(w[0], w[1]).unwrap()))
                .collect()
        };
        let mut curves = rect(0.0, 0.0, 30.0, 30.0);
        curves.extend(rect(2.0, 2.0, 6.0, 6.0));
        curves.extend(rect(10.0, 2.0, 14.0, 6.0));
        curves.extend(rect(20.0, 2.0, 24.0, 6.0));
        let open = create_planar_faces(&mut k, &curves).unwrap();
        let f = open.face_list()[0];
        assert!(has_lamina_edge(&open, f).unwrap());

        // Dangling face id returns NotFound, matching face_edges.
        assert!(has_lamina_edge(&open, FaceId::from_index(u32::MAX)).is_err());
    }

    #[test]
    fn marks_sparse_to_dense_promotion_preserves_records_and_high_indices() {
        let mut k = Kernel::default();
        let lock = MarkLock::new(
            std::slice::from_mut(&mut k.context),
            0,
            crate::geom::context::ALL_MARKS,
        )
        .unwrap();
        lock.new_mark(std::slice::from_mut(&mut k.context)).unwrap();
        let mark = lock.mark_type();

        let mut marks = Marks::default();
        // Sparse path with high arena index stays in Sparse storage without allocating a dense table.
        let high = Entity::Vertexuse(VertexuseId::from_index(50_000));
        marks.mark(&k, high, mark);
        assert!(matches!(marks.0[4], MarkTable::Sparse { .. }));
        assert!(marks.is_marked(&k, high, mark));
        assert!(!marks.is_marked(&k, Entity::Vertexuse(VertexuseId::from_index(49_999)), mark));

        // Insert a custom record and more than MARKS_SPARSE_LIMIT entries to trigger Dense promotion.
        let mut custom = Topology::default();
        custom.set_user_index1(42);
        marks.set_record(Entity::Vertex(VertexId::from_index(7)), custom);
        for i in 0..=(MARKS_SPARSE_LIMIT as u32 + 10) {
            marks.mark(&k, Entity::Vertex(VertexId::from_index(i)), mark);
        }
        assert!(matches!(marks.0[2], MarkTable::Dense(_)));
        assert_eq!(
            marks
                .record(Entity::Vertex(VertexId::from_index(7)))
                .map(Topology::user_index1),
            Some(42)
        );
        for i in 0..=(MARKS_SPARSE_LIMIT as u32 + 10) {
            assert!(marks.is_marked(&k, Entity::Vertex(VertexId::from_index(i)), mark));
        }
        assert!(!marks.is_marked(
            &k,
            Entity::Vertex(VertexId::from_index(MARKS_SPARSE_LIMIT as u32 + 99)),
            mark
        ));
    }

    #[test]
    fn shell_traversal_to_vertices_defers_unrelated_loops_and_falls_back_across_face() {
        use crate::curve::curve::Curve;
        use crate::math::Point3;
        use crate::primitive::api_curves::create_line_segment;
        use crate::primitive::api_trim_ops::create_planar_faces;

        let mut k = Kernel::default();
        let rect = |x0: f64, y0: f64, x1: f64, y1: f64| -> Vec<Curve> {
            let pts = [
                Point3::new(x0, y0, 0.0),
                Point3::new(x1, y0, 0.0),
                Point3::new(x1, y1, 0.0),
                Point3::new(x0, y1, 0.0),
                Point3::new(x0, y0, 0.0),
            ];
            pts.windows(2)
                .map(|w| Curve::from(create_line_segment(w[0], w[1]).unwrap()))
                .collect()
        };
        let mut curves = rect(0.0, 0.0, 100.0, 100.0);
        for i in 0..12 {
            let x0 = 2.0 + f64::from(i) * 7.0;
            curves.extend(rect(x0, 10.0, x0 + 4.0, 14.0));
        }
        let b = create_planar_faces(&mut k, &curves).unwrap();
        let f = b.face_list()[0];
        let fu = b.face(f).unwrap().faceuse.unwrap();
        let shell = b.faceuse(fu).unwrap().shell.unwrap();
        let loopuses = b.faceuse(fu).unwrap().loopuses.clone();
        assert_eq!(loopuses.len(), 13);

        let loop_verts = |lu: LoopuseId| -> Vec<VertexId> {
            face::loopuse_vertexuses(&b, lu)
                .unwrap()
                .into_iter()
                .map(|vu| b.vertexuse(vu.unwrap()).unwrap().vertex.unwrap())
                .collect()
        };
        let hole0_verts = loop_verts(loopuses[1]);
        let hole5_verts = loop_verts(loopuses[6]);
        let start = hole0_verts[0];

        let lock = MarkLock::new(
            std::slice::from_mut(&mut k.context),
            0,
            crate::geom::context::ALL_MARKS,
        )
        .unwrap();

        // Case 1: asked vertices all live on hole0 -> exits without expanding unrelated loops,
        // so Marks::Vertexuse stays in compact Sparse storage (<< 52 total face vertexuses).
        let mut marks = Marks::default();
        let mut asked: BTreeSet<VertexId> = hole0_verts.iter().copied().collect();
        shell_traversal_to_vertices(&mut k, &b, &mut marks, start, shell, &mut asked, &lock)
            .unwrap();
        assert!(asked.is_empty());
        for &v in &hole0_verts {
            assert!(marks.is_marked(&k, Entity::Vertex(v), lock.mark_type()));
        }
        assert!(
            matches!(marks.0[4], MarkTable::Sparse { .. }),
            "local loop walk must stay sparse and avoid scanning unrelated hole loops"
        );
        assert!(
            !marks.is_marked(&k, Entity::Vertex(hole5_verts[0]), lock.mark_type()),
            "unrelated hole loop should not be visited when local loop satisfies asked"
        );

        // Case 2: asked includes a vertex on a different loop of the same face -> deferred_faces
        // expands the remaining loops and reaches it.
        let mut marks2 = Marks::default();
        let mut asked2: BTreeSet<VertexId> = BTreeSet::from([start, hole5_verts[0]]);
        shell_traversal_to_vertices(&mut k, &b, &mut marks2, start, shell, &mut asked2, &lock)
            .unwrap();
        assert!(asked2.is_empty());
        assert!(marks2.is_marked(&k, Entity::Vertex(hole5_verts[0]), lock.mark_type()));

        // Case 3: unreachable stray vertex exhausts the full shell and leaves only stray.
        let mut marks3 = Marks::default();
        let stray = VertexId::from_index(u32::MAX);
        let mut asked3: BTreeSet<VertexId> = BTreeSet::from([start, stray]);
        shell_traversal_to_vertices(&mut k, &b, &mut marks3, start, shell, &mut asked3, &lock)
            .unwrap();
        assert_eq!(asked3, BTreeSet::from([stray]));
        for &v in &hole5_verts {
            assert!(marks3.is_marked(&k, Entity::Vertex(v), lock.mark_type()));
        }
    }

    #[test]
    fn certified_planar_is_inner_shell_matches_rays_on_box_holed_box_and_far_origin() {
        use crate::boolean::api_brep::boolean_difference;
        use crate::primitive::api_primitives::create_box;

        let mut k = Kernel::default();
        // 1. Standard box: outer (infinite region) shell -> false, solid shell -> true.
        let mut box_b = create_box(&mut k, Vec3::ZERO, 10.0, 20.0, 30.0).unwrap();
        let shells = crate::topology::brep::p1::shells(&mut k, &box_b, None).unwrap();
        assert_eq!(shells.len(), 2);
        let mut results = Vec::new();
        for s in shells {
            let fus = box_b.shell(s).unwrap().get_faceuses().unwrap();
            let fast = certified_planar_is_inner_shell(&k, &box_b, &fus).unwrap();
            let rays = is_inner_shell_rays(&mut k, &mut box_b, &fus).unwrap();
            assert_eq!(fast, Some(rays));
            results.push(rays);
        }
        results.sort_unstable();
        assert_eq!(results, vec![false, true]);

        // 2. Box with through-hole (multi-loop planar top/bottom faces): both shells certified.
        let outer = create_box(&mut k, Vec3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let cutter = create_box(&mut k, Vec3::new(3.0, 3.0, -2.0), 4.0, 4.0, 14.0).unwrap();
        let mut holed = boolean_difference(&mut k, outer, cutter).unwrap();
        let holed_shells = crate::topology::brep::p1::shells(&mut k, &holed, None).unwrap();
        assert_eq!(holed_shells.len(), 2);
        let mut holed_res = Vec::new();
        for s in holed_shells {
            let fus = holed.shell(s).unwrap().get_faceuses().unwrap();
            let fast = certified_planar_is_inner_shell(&k, &holed, &fus).unwrap();
            let rays = is_inner_shell_rays(&mut k, &mut holed, &fus).unwrap();
            assert_eq!(fast, Some(rays));
            holed_res.push(rays);
        }
        holed_res.sort_unstable();
        assert_eq!(holed_res, vec![false, true]);

        // 3. Hollow box with interior void cavity (4 shells: 2 outer, 2 inner cavity).
        let outer2 = create_box(&mut k, Vec3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let cavity = create_box(&mut k, Vec3::new(2.0, 2.0, 2.0), 6.0, 6.0, 6.0).unwrap();
        let mut hollow = boolean_difference(&mut k, outer2, cavity).unwrap();
        let hollow_shells = crate::topology::brep::p1::shells(&mut k, &hollow, None).unwrap();
        assert_eq!(hollow_shells.len(), 4);
        let mut hollow_res = Vec::new();
        for s in hollow_shells {
            let fus = hollow.shell(s).unwrap().get_faceuses().unwrap();
            let fast = certified_planar_is_inner_shell(&k, &hollow, &fus).unwrap();
            let rays = is_inner_shell_rays(&mut k, &mut hollow, &fus).unwrap();
            assert_eq!(fast, Some(rays));
            hollow_res.push(rays);
        }
        hollow_res.sort_unstable();
        assert_eq!(hollow_res, vec![false, false, true, true]);

        // 4. Box shifted far from the origin: still cleanly certified without cancellation.
        let mut far = create_box(&mut k, Vec3::new(1.0e8, -2.0e8, 3.0e8), 2.0, 3.0, 4.0).unwrap();
        for s in crate::topology::brep::p1::shells(&mut k, &far, None).unwrap() {
            let fus = far.shell(s).unwrap().get_faceuses().unwrap();
            let fast = certified_planar_is_inner_shell(&k, &far, &fus).unwrap();
            let rays = is_inner_shell_rays(&mut k, &mut far, &fus).unwrap();
            assert_eq!(fast, Some(rays));
        }

        // 5. Cancellation is propagated from the planar-shell certificate.
        let cancel = crate::kernel::CancelToken::new();
        cancel.cancel();
        k.set_cancel_token(cancel);
        let fus0 = far
            .shell(crate::topology::brep::p1::shells(&mut k, &far, None).unwrap()[0])
            .unwrap()
            .get_faceuses()
            .unwrap();
        assert!(matches!(
            is_inner_shell(&mut k, &mut far, &fus0),
            Err(SolidError::Cancelled { .. })
        ));
    }

    #[test]
    fn certified_planar_is_inner_shell_falls_back_on_non_planar_open_thin_and_disconnected() {
        use crate::curve::curve::Curve;
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::crv_basic::Curve as NlCurve;
        use crate::nurbs::math::CPoint;
        use crate::primitive::api_curves::create_line_segment;
        use crate::primitive::api_primitives::{create_box, create_cylinder};
        use crate::primitive::api_trim_ops::create_planar_faces;

        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Vec3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let shells = crate::topology::brep::p1::shells(&mut k, &b, None).unwrap();
        let s0_fus = b.shell(shells[0]).unwrap().get_faceuses().unwrap();
        let s1_fus = b.shell(shells[1]).unwrap().get_faceuses().unwrap();

        // Open shell (missing one faceuse) must fall back.
        assert_eq!(
            certified_planar_is_inner_shell(&k, &b, &s0_fus[..5]).unwrap(),
            None
        );

        // Duplicate faceuse must fall back.
        let mut dup = s0_fus.clone();
        dup.push(s0_fus[0]);
        assert_eq!(certified_planar_is_inner_shell(&k, &b, &dup).unwrap(), None);

        // Disconnected two-shell union (outward + inward) must fall back so volumes can't cancel.
        let mut both = s0_fus.clone();
        both.extend_from_slice(&s1_fus);
        assert_eq!(
            certified_planar_is_inner_shell(&k, &b, &both).unwrap(),
            None
        );

        // Curved shell (cylinder) must fall back.
        let cyl = create_cylinder(&mut k, Vec3::ZERO, 5.0, 10.0).unwrap();
        for s in crate::topology::brep::p1::shells(&mut k, &cyl, None).unwrap() {
            let fus = cyl.shell(s).unwrap().get_faceuses().unwrap();
            assert_eq!(
                certified_planar_is_inner_shell(&k, &cyl, &fus).unwrap(),
                None
            );
        }

        // Paper-thin box smaller than vertex/face/edge tolerances must fall back.
        let thin = create_box(&mut k, Vec3::ZERO, 10.0, 10.0, 1.0e-7).unwrap();
        for s in crate::topology::brep::p1::shells(&mut k, &thin, None).unwrap() {
            let fus = thin.shell(s).unwrap().get_faceuses().unwrap();
            assert_eq!(
                certified_planar_is_inner_shell(&k, &thin, &fus).unwrap(),
                None
            );
        }

        // Inverted faceuse orientation (negative 2D loop area) must fall back.
        let orig_orient = b.faceuse(s0_fus[0]).unwrap().orientation;
        b.faceuse_mut(s0_fus[0]).unwrap().orientation = match orig_orient {
            OrientType::Same => OrientType::Opposite,
            _ => OrientType::Same,
        };
        assert_eq!(
            certified_planar_is_inner_shell(&k, &b, &s0_fus).unwrap(),
            None
        );
        b.faceuse_mut(s0_fus[0]).unwrap().orientation = orig_orient;

        // Multi-segment degree-1 non-rational B-spline edge: off-plane bend must fall back,
        // while a collinear/in-plane multi-segment polyline is summed segment-by-segment.
        let e0 = b.edge_list()[0];
        let v_a = b.edge(e0).unwrap().vertices[0];
        let v_b = b.edge(e0).unwrap().vertices[1];
        let pa = b.vertex(v_a).unwrap().point;
        let pb = b.vertex(v_b).unwrap().point;
        let mid = (pa + pb) * 0.5;
        let off_plane = mid + Vec3::new(0.5, 0.5, 0.5);
        let mk_poly = |m: Vec3| {
            let cpts = vec![
                CPoint::new(pa.x, pa.y, pa.z, NOW),
                CPoint::new(m.x, m.y, m.z, NOW),
                CPoint::new(pb.x, pb.y, pb.z, NOW),
            ];
            let nl = NlCurve::new(cpts, 1, vec![0.0, 0.0, 0.5, 1.0, 1.0]).unwrap();
            Curve::from(BSplineCurve::from_nurb(nl, 3, false))
        };
        b.edge_mut(e0).unwrap().curve = Some(mk_poly(off_plane));
        b.edge_mut(e0).unwrap().interval = crate::geom::extent1d::Extent1d::from_min_max(0.0, 1.0);
        assert_eq!(
            certified_planar_is_inner_shell(&k, &b, &s0_fus).unwrap(),
            None
        );

        b.edge_mut(e0).unwrap().curve = Some(mk_poly(mid));
        assert!(certified_planar_is_inner_shell(&k, &b, &s0_fus)
            .unwrap()
            .is_some());

        // has_lamina_edge must still report a missing edge link on loop 0 even when the last
        // loop has a lamina edge.
        let mut sheet_curves = Vec::new();
        for pts in [
            [
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(20.0, 0.0, 0.0),
                Vec3::new(20.0, 20.0, 0.0),
                Vec3::new(0.0, 20.0, 0.0),
                Vec3::new(0.0, 0.0, 0.0),
            ],
            [
                Vec3::new(5.0, 5.0, 0.0),
                Vec3::new(10.0, 5.0, 0.0),
                Vec3::new(10.0, 10.0, 0.0),
                Vec3::new(5.0, 10.0, 0.0),
                Vec3::new(5.0, 5.0, 0.0),
            ],
        ] {
            for w in pts.windows(2) {
                sheet_curves.push(Curve::from(create_line_segment(w[0], w[1]).unwrap()));
            }
        }
        let mut sheet = create_planar_faces(&mut k, &sheet_curves).unwrap();
        let sheet_f = sheet.face_list()[0];
        assert!(has_lamina_edge(&sheet, sheet_f).unwrap());
        let up_fu = sheet.face(sheet_f).unwrap().faceuse.unwrap();
        let lu0 = sheet.faceuse(up_fu).unwrap().loopuses[0];
        let LoopuseStart::Edgeuse(Some(eu0)) = sheet.loopuse(lu0).unwrap().start else {
            panic!("expected edge loop");
        };
        sheet.edgeuse_mut(eu0).unwrap().edge = None;
        assert!(has_lamina_edge(&sheet, sheet_f).is_err());
    }

    #[test]
    fn mark_table_sparse_to_dense_promotion_preserves_marks() {
        let mut k = Kernel::default();
        let lock = MarkLock::new(
            std::slice::from_mut(&mut k.context),
            0,
            MarkType::Mark.code(),
        )
        .unwrap();
        let mt = lock.mark_type();
        let mut marks = Marks::default();
        let ids: Vec<FaceId> = (0..(MARKS_SPARSE_LIMIT + 25) as u32)
            .map(|i| FaceId::from_index(i * 3))
            .collect();

        // Populate up to sparse limit (including duplicate re-marks) without promoting.
        for &f in &ids[..MARKS_SPARSE_LIMIT] {
            assert!(!marks.is_marked(&k, Entity::Face(f), mt));
            marks.mark(&k, Entity::Face(f), mt);
            marks.mark(&k, Entity::Face(f), mt);
            assert!(marks.is_marked(&k, Entity::Face(f), mt));
        }
        assert!(matches!(marks.0[0], MarkTable::Sparse { .. }));

        // Next distinct insert triggers promotion to Dense and preserves all earlier marks.
        for &f in &ids[MARKS_SPARSE_LIMIT..] {
            assert!(!marks.is_marked(&k, Entity::Face(f), mt));
            marks.mark(&k, Entity::Face(f), mt);
            assert!(marks.is_marked(&k, Entity::Face(f), mt));
        }
        assert!(matches!(marks.0[0], MarkTable::Dense(_)));
        for &f in &ids {
            assert!(marks.is_marked(&k, Entity::Face(f), mt));
        }
        assert!(!marks.is_marked(&k, Entity::Face(FaceId::from_index(1)), mt));
    }
}
