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
//! `ClosureTraversal` (WR-584). Its `std::unordered_map` side table becomes a vector indexed by face-use
//! arena slot (lookups only, as the fork; no iteration).

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::error::topology::TopologyFailure;
use crate::error::{Failure, Result, SolidError, SM_ERR_NULL_POINTER};
use crate::geom::context::{MarkLock, MarkType};
use crate::kernel::Kernel;
use crate::math::Vec3;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::query::edge::edge_faces;
use crate::surface::surface::p8::HeldSolveCache;
use crate::topology::edgeuse::p1 as eu;
use crate::topology::face::p2 as face;
use crate::topology::topology::Topology;
use crate::topology::{
    shell, vertex, vertexuse, Brep, EdgeId, EdgeuseId, FaceId, FaceuseId, ShellId, VertexId,
    VertexuseId,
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

/// Topology mark records for one B-rep; retain across calls using the same context.
///
/// One optional record per arena slot of each entity kind, as upstream keeps the
/// record in the object: lookups are indexed, not searched.
#[derive(Debug, Clone, Default)]
pub struct Marks([Vec<Option<Topology>>; 6]);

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
    fn record_mut(&mut self, entity: Entity) -> Option<&mut Topology> {
        let (kind, i) = Self::slot(entity);
        let table = self.0.get_mut(kind)?;
        if table.len() <= i {
            table.resize(i + 1, None);
        }
        Some(table.get_mut(i)?.get_or_insert_with(Topology::default))
    }

    /// Import the caller's persistent topology record before traversal.
    pub fn set_record(&mut self, entity: Entity, record: Topology) {
        if let Some(r) = self.record_mut(entity) {
            *r = record;
        }
    }

    /// The updated topology record, including marks written before an error.
    #[must_use]
    pub fn record(&self, entity: Entity) -> Option<&Topology> {
        let (kind, i) = Self::slot(entity);
        self.0.get(kind)?.get(i)?.as_ref()
    }

    /// Whether `entity` carries the kernel's current `mark` value.
    #[must_use]
    pub fn is_marked(&self, k: &Kernel, entity: Entity, mark: MarkType) -> bool {
        self.record(entity)
            .copied()
            .unwrap_or_default()
            .is_marked(&k.context, mark)
    }

    /// Set `entity` to the kernel's current `mark` value.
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
            for edgeuse in eu::loopuse_edgeuses(b, lu)? {
                let radial = link(eu::radial(b, edgeuse)?, NO_RADIAL)?;
                let neighbor = link(eu::faceuse(b, radial)?, NO_RADIAL_FACEUSE)?;
                if !marks.is_marked(k, Entity::Faceuse(neighbor), mark) {
                    stack.push(neighbor);
                }
            }
        }
    }
    Ok(closed)
}

/// `SmFace::HasLaminaEdge` (CO-PORTED from `topology.face_p3`): whether any edge of the
/// face is lamina.
///
/// # Errors
///
/// Those of [`face_edges`] and the lamina test.
pub fn has_lamina_edge(b: &Brep, f: FaceId) -> Result<bool> {
    for e in face_edges(b, f)? {
        if eu::edge_is_lamina(b, e)? {
            return Ok(true);
        }
    }
    Ok(false)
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
/// radials, one from `start` and one from its mate, expanding one face use of each in
/// turn. The searches meet (the mate is reachable: not closed) or one side runs out
/// first (closed). Visits at most twice the face uses on the smaller side; marks
/// nothing and claims no mark. A face with a lamina edge is not closed. Not the fork:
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

    // the side (0 = from the face use, 1 = from its mate) each visited face use was
    // reached from, by arena slot
    let mut side: Vec<Option<usize>> = Vec::new();
    let set_side = |side: &mut Vec<Option<usize>>, fu: FaceuseId, k: usize| {
        let i = fu.index() as usize;
        if side.len() <= i {
            side.resize(i + 1, None);
        }
        if let Some(slot) = side.get_mut(i) {
            *slot = Some(k);
        }
    };
    set_side(&mut side, start, 0);
    set_side(&mut side, mate, 1);

    // a breadth-first queue per side: the face uses still to expand are [head[k], len)
    let mut queue: [Vec<FaceuseId>; 2] = [vec![start], vec![mate]];
    let mut head = [0usize; 2];

    loop {
        for k in 0..2 {
            let (Some(q), Some(h)) = (queue.get(k), head.get_mut(k)) else {
                return Err(SolidError::invalid_input(OP, "closure search side"));
            };
            // this side has nothing left: its component does not hold the other start
            let Some(&fu) = q.get(*h) else {
                return Ok(true);
            };
            *h += 1;

            // for every faceuse->loopuse->edgeuse: the edgeuse's radial neighbour's faceuse
            let mut found = Vec::new();
            for &lu in &b.faceuse(fu)?.loopuses {
                for edgeuse in eu::loopuse_edgeuses(b, lu)? {
                    // a missing link fails, as in faceuse_traversal (the fork skips it)
                    let radial = link(eu::radial(b, edgeuse)?, NO_RADIAL)?;
                    let neighbor = link(eu::faceuse(b, radial)?, NO_RADIAL_FACEUSE)?;
                    match side.get(neighbor.index() as usize).copied().flatten() {
                        None => {
                            set_side(&mut side, neighbor, k);
                            found.push(neighbor);
                        }
                        // the two searches meet: the mate is reachable, the shell is open
                        Some(other) if other != k => return Ok(false),
                        Some(_) => {}
                    }
                }
            }
            if let Some(q) = queue.get_mut(k) {
                q.extend(found);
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
fn shell_connectivity(
    k: &Kernel,
    b: &Brep,
    marks: &mut (impl FaceTraversalMarks + ?Sized),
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
    while let Some(vu) = if breadth_first {
        stack.pop_front()
    } else {
        stack.pop_back()
    } {
        let mut propagate = Vec::new();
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
            for next in vertex::vertexuses(b, v)? {
                if !marks.is_marked(k, Entity::Vertexuse(next), mark)
                    && vertexuse::shell(b, next)? == Some(shell)
                {
                    marks.mark(k, Entity::Vertexuse(next), mark);
                    stack.push_back(next);
                }
            }
        }
        for fu in propagate {
            for &lu in &b.faceuse(fu)?.loopuses {
                for next in face::loopuse_vertexuses(b, lu)? {
                    let next = link(next, NO_LOOP_VERTEXUSE)?;
                    if !marks.is_marked(k, Entity::Vertexuse(next), mark)
                        && vertexuse::shell(b, next)? == Some(shell)
                    {
                        marks.mark(k, Entity::Vertexuse(next), mark);
                        stack.push_back(next);
                    }
                }
            }
        }
    }
    Ok(())
}

/// Outcome of bidirectional connectivity check between two vertices in a shell after
/// removing a wire edge between them (not upstream; indexed-mark deletion path only).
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
            for &lu in &b.faceuse(fu)?.loopuses {
                for next in face::loopuse_vertexuses(b, lu)? {
                    let next = link(next, NO_LOOP_VERTEXUSE)?;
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
    for vu in vertex::vertexuses(b, start)? {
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

/// Classify a closed shell by parity of forward and backward ray intersections.
/// Errors propagate from face sampling and the ray/face intersections (whose other
/// failures skip the face, as upstream).
/// An empty or inconclusive set returns the upstream `SM_ERR`.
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
/// The rays and face samples run on `b` itself, so the UV trim curves their face
/// classifications create stay on the B-rep, as upstream's `const` queries leave them.
/// The samples' dithers come from one generator the call makes from the kernel's seed
/// ([`Kernel::seeded_rng`]), drawn in the order of `faceuses`, so the answer is a function
/// of the B-rep, the face uses and the seed.
pub fn is_inner_shell(k: &mut Kernel, b: &mut Brep, faceuses: &[FaceuseId]) -> Result<bool> {
    if faceuses.is_empty() {
        return Err(SolidError::topology(OP, TopologyFailure::NoFaceUses));
    }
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
    for &source in faceuses {
        let source = b.faceuse(source)?;
        let (f, orientation) = (link(source.face, NO_FACE)?, source.orientation);
        let mut points = face::points_in_face_drawing(k, b, f, samples, &mut rng)?.pv;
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
            let mut count = ray_count(&ray_hits(k, b, &single, &mut caches, origin, direction)?);
            if count.decides().is_some() && !doubled.is_empty() {
                let twice = ray_hits(k, b, &doubled, &mut caches, origin, direction)?;
                if ray_count(&twice) == RayCount::Abandoned {
                    count = RayCount::Abandoned;
                }
            }
            if let Some(inner) = rays.ray(count) {
                return Ok(inner);
            }
        }
    }
    rays.after_samples()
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

/// Each face's tolerance and the hits on it of the line through `origin` along `direction`
/// ([`line_parameters`]); a face whose intersection fails is skipped, as upstream.
fn ray_hits(
    k: &Kernel,
    b: &mut Brep,
    targets: &[FaceId],
    caches: &mut BTreeMap<FaceId, HeldSolveCache<RaySurface>>,
    origin: Vec3,
    direction: Vec3,
) -> Result<Vec<FaceHits>> {
    let mut faces = Vec::new();
    for &f in targets {
        let tol = b.face(f)?.tolerance;
        let held = caches.entry(f).or_default();
        k.work_counters.add_inner_shell_ray_solve();
        match line_parameters(k, b, f, held, origin, direction) {
            Ok(parameters) => faces.push((tol, parameters)),
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => (),
        }
    }
    Ok(faces)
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
        b.loopuse_mut(lu_id).unwrap().start =
            crate::topology::LoopuseStart::Vertexuse(Some(vu_face));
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
}
