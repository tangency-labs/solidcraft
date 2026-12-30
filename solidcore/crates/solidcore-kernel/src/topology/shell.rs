//! Shell and region topology, with typed arena links and native traversal order.
//!
//! Upstream: `source/SMLib/inc/SmShell.h`, `source/SMLib/src/SmShell.cpp`,
//! `source/SMLib/inc/SmRegion.h`, `source/SMLib/src/SmRegion.cpp`.
//! The `SmEdge`/`SmVertex` callees of wire-edge traversal are called through their
//! owners' ports (`topology::edge`, `topology::vertex`), not re-ported here;
//! `source/SMLib/inc/SmTopology.h` supplies literal sibling links and
//! `source/SMLib/inc/SmObject.h` defines the checked `SM_CAST_PTR` semantics.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`ShellType`], [`ShellMembers`] | `m_tShellType`, typed `m_pList` contents |
//! | [`Shell::new`], [`Region::new`], implicit `Drop` | constructors, destructors |
//! | [`Shell::type_string`], [`Shell::class_string`], [`Shell::is_kind_of`], [`Region::type_string`], [`Region::class_string`], [`Region::is_kind_of`] | `SM_COMMON` names and full base-class chain |
//! | [`Shell::get_faceuses`], [`Shell::first_faceuse`] | `GetFaceuses`, `GetFirstFaceuse` |
//! | [`Shell::wire_edge`], [`Shell::vertex`] | `GetWireEdge`, `GetVertex` |
//! | [`Shell::is_closed`], [`Shell::mated_shells`] | `IsClosed`, `GetMatedShells` |
//! | [`shell_region`], [`shell_brep`] | `GetRegion`, `GetBrep` |
//! | [`RegionLookup`], [`RegionRef`] | caller-supplied resolution of implicit native region pointers |
//! | [`wire_edges`] | `SmShell::GetWireEdges` |
//! | [`ray_fire`] | `SmShell::RayFire` (partial output state retained) |
//! | [`transfer_children`] | `SmShell::TransferChildrenTo` |
//! | [`move_faceuse`] | `SmOwningTopology::Remove` + `PostInsert` of a face use (typed list) |
//! | [`post_insert_faceuse`] | `SmOwningTopology::PostInsert` of a new face use (typed list) |
//! | [`shell_is_degenerate`], [`region_is_degenerate`] | `IsDegenerate` (native default tolerance) |
//! | `shell_bounds_for_degeneracy`, `region_bounds_for_degeneracy` | default-tight `CalculateBoundingBox` (`query::face::p1`), status kept beside the partial box |
//! | [`faceuse_sibling_links`] | typed `SmTopology::GetNext` / `GetLast` for face uses |
//! | `topology::edge::{vertices, edgeuses, is_wire}`, `topology::vertex::edges` | `SmEdge::GetVertices`, `GetEdgeuses`, `IsWire`, `SmVertex::GetEdges` (callees, no filters) |
//! | [`Region::get_shells`], [`Region::is_void`], [`Region::set_is_void`] | `GetShells`, `IsVoid`, `SetIsVoid` |
//! | [`Region::is_infinite_region`] | `IsInfiniteRegion` |
//! | [`Shell::is_inner_shell`], [`order_region_shells`] | `IsInnerShell`, `OrderShells` |
//! | [`region_remove_shell`] | `SmOwningTopology::Remove` of a shell from its region |
//! | [`region_post_insert_shell`] | `SmOwningTopology::PostInsert` of a shell into a region (CO-PORTED, `topology.brep_p3`) |
//! | [`shell_remove_faceuse`], [`shell_post_insert_faceuse`] | `SmOwningTopology::Remove` / `PostInsert` of one face use (CO-PORTED, `topology.brep_p3`) |
//! | [`shell_list_size`] | `SmShell::GetSize` (`m_lListSize`; CO-PORTED, `topology.brep_p3`) |
//! | [`is_inner_shell_of`], [`SM_TRUE`], [`SM_FALSE`], [`SM_UNSURE`] | `SmShell::IsInnerShellOf` (its `SmBoolean`) |
//!
//! Deviations: circular lists are typed vectors in head-first order, as in the
//! shared Brep arena model. [`Region::void_state`] and [`is_inner_shell_of_tri`]
//! expose the same three-valued predicates through [`crate::Tri`], rejecting
//! invalid raw integers without changing the original integer APIs. The
//! `GetWireEdges`, `GetMatedShells` and `RayFire` claim and
//! lock a context mark (`SmNewMarkAndLock`) and mark through
//! [`crate::topology::topology_traverser::Marks`] (per-call, as the mark values on the
//! objects are unique per claim), advancing the kernel context's mark counters as upstream. Incompatible array reinterpret casts return `InvalidInput`;
//! checked member casts retain native NULL. Native
//! notification/logging side effects are not represented by these arena records.
//! Face-use sibling links survive a cleared owner head, as in native self-transfer.
//! `SmOwningTopology::Remove` / `PostInsert` of a face use are CO-PORTED on the
//! typed face-use list (`move_faceuse`; unit `topology.proto_topology_p1` works on
//! object-key records). `SmBrep::GetEdges` (unit `topology.brep_p1`) is its owner's
//! port `topology::brep::p1::edges` (the `m_pEdgeListHead` list order), which replaced
//! the earlier co-port.
//! `TransferChildrenTo` ignores the status of `Remove`/`PostInsert` (`SE(...)`) and goes on;
//! here a face use whose owner is not the source (or a `Remove` that cannot find it)
//! returns `InvalidInput` instead. That state needs an inconsistent graph (a face use
//! listed in a shell that its back link does not name); native code would corrupt
//! the lists. Face-use sibling links, once `Some` (`Faceuse::sibling_links`), win
//! over `Shell::members`: code that edits `members` directly (e.g. a later unit that
//! rebuilds face-use lists) must keep them in step or reset them to `None`.
//! There is no recursion. Missing external callees return explicit `Unported` errors.
//! `RayFire` reaches the B-rep's geometry through a [`ShellRayWorld`] (upstream: the
//! faces' own pointers); the B-rep's is [`crate::query::brep::BrepQuery`]. Its view
//! borrows the B-rep for the shape solve only, since the sector step after it may add
//! UV trim curves.
//! The production B-rep world keeps one solve in flight, with immutable evaluation
//! geometry and live topology services for trims, caches and tolerance reads. A
//! read-only world's default adapter may instead request preparation and restart;
//! each edge-use or face request is attempted at most once.
//! The single-member `Remove` / `PostInsert` co-ports (`topology.brep_p3`, PR #204)
//! return upstream's `SM_ERR` of `Remove` (a member not in this list) as
//! [`SolidError::sm_err`], which callers that ignore it can tell apart. `PostInsert`
//! does no checks upstream; here it returns `InvalidInput` for a member that some list
//! still holds (upstream would splice it into a second list), or for a face use
//! going into a shell whose head is a wire or vertex use.
//! (Not upstream) `IsInnerShellOf` takes no answer from a ray with a crossing past its start
//! that is a limit root (`Solution::limit_root`), and tries the next sample.

use crate::error::topology::TopologyFailure;
use crate::error::{Failure, Result, SolidError, SM_ERR_NULL_POINTER};
use crate::geom::context::{with_mark_lock, ALL_MARKS};
use crate::geom::object::Shape;
use crate::kernel::Kernel;
use crate::query::brep::{self as qbrep, BoundingBoxOptions};
use crate::topology::proto_topology::p1::owning_topology;
use crate::topology::topology_traverser::{Entity, Marks};
use crate::topology::{
    Brep, EdgeId, EdgeuseId, FaceuseId, Region, RegionId, Shell, ShellId, VertexId, VertexuseId,
};

/// The native shell member class, independently stored from its list head.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ShellType {
    /// `SmUnknown_TYPE` (16999), the constructor value.
    #[default]
    Unknown,
    /// `SmVertexuse_TYPE` (16006).
    Vertex,
    /// `SmEdgeuse_TYPE` (16005).
    Wire,
    /// `SmFaceuse_TYPE` (16022).
    Faceuse,
    /// Other values preserved by `SetShellType` without reinterpretation.
    Other(i64),
}

impl ShellType {
    /// The exact native type code.
    #[must_use]
    pub const fn code(self) -> i64 {
        match self {
            Self::Unknown => 16999,
            Self::Vertex => 16006,
            Self::Wire => 16005,
            Self::Faceuse => 16022,
            Self::Other(code) => code,
        }
    }
    /// Retain an arbitrary native caller's shell type.
    #[must_use]
    pub const fn from_code(code: i64) -> Self {
        match code {
            16999 => Self::Unknown,
            16006 => Self::Vertex,
            16005 => Self::Wire,
            16022 => Self::Faceuse,
            other => Self::Other(other),
        }
    }
}

/// A checked representation of the shell's native list head and members.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ShellMembers {
    /// NULL list head.
    #[default]
    Empty,
    /// Face-use circular list, from its current head.
    Faceuses(Vec<FaceuseId>),
    /// First wire edge use (the edge owns its radial list).
    Edgeuse(EdgeuseId),
    /// Vertex use of a vertex shell.
    Vertexuse(VertexuseId),
}

const fn invalid_members() -> SolidError {
    SolidError::InvalidInput {
        operation: "topology::shell",
        reason: "shell type and native member class disagree",
    }
}

impl Shell {
    /// Empty, unknown shell (`SmShell()`).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
    /// Native class type (`SmShell_TYPE`).
    #[must_use]
    pub const fn type_code() -> i64 {
        16013
    }
    /// Native class name.
    #[must_use]
    pub const fn class_string() -> &'static str {
        "SmShell"
    }
    /// Native type name.
    #[must_use]
    pub const fn type_string() -> &'static str {
        "SmShell_TYPE"
    }
    /// Native type/base-class membership, using the shared owning-topology port.
    #[must_use]
    pub const fn is_kind_of(code: i64) -> bool {
        code == Self::type_code() || owning_topology::is_kind_of(code)
    }
    /// Whether this is a vertex-use shell.
    #[must_use]
    pub const fn is_vertex_shell(&self) -> bool {
        self.shell_type.code() == 16006
    }
    /// Whether this is a wire-edge shell.
    #[must_use]
    pub const fn is_wire_shell(&self) -> bool {
        self.shell_type.code() == 16005
    }
    /// Whether this contains face uses.
    #[must_use]
    pub const fn is_faceuse_shell(&self) -> bool {
        self.shell_type.code() == 16022
    }
    /// Whether its type is the native unknown value.
    #[must_use]
    pub const fn is_unknown_shell(&self) -> bool {
        self.shell_type.code() == 16999
    }
    /// Change only the native type field, retaining its existing list head.
    pub fn set_shell_type(&mut self, code: i64) {
        self.shell_type = ShellType::from_code(code);
    }
    /// Face uses in native list order; empty for every other shell type.
    ///
    /// # Errors
    /// A native list head of an incompatible class.
    pub fn get_faceuses(&self) -> Result<Vec<FaceuseId>> {
        if !self.is_faceuse_shell() {
            return Ok(Vec::new());
        }
        match &self.members {
            ShellMembers::Empty => Ok(Vec::new()),
            ShellMembers::Faceuses(ids) => Ok(ids.clone()),
            _ => Err(invalid_members()),
        }
    }
    /// First face use; native logging-only errors retain the NULL result.
    ///
    /// A head-class mismatch retains native NULL rather than becoming an error.
    ///
    /// # Errors
    /// This compatibility result succeeds; native logging-only errors yield `None`.
    pub fn first_faceuse(&self) -> Result<Option<FaceuseId>> {
        if !self.is_faceuse_shell() {
            return Ok(None);
        }
        // SM_CAST_PTR checks the actual head class and returns NULL on mismatch.
        // Unlike the reinterpret-cast GetFaceuses array, this is a defined path.
        Ok(match &self.members {
            ShellMembers::Faceuses(ids) => ids.first().copied(),
            _ => None,
        })
    }
    /// First wire edge, preserving NULL for empty or other-kind shells.
    ///
    /// # Errors
    /// Dangling arena references; a head-class mismatch retains native NULL.
    pub fn wire_edge(&self, brep: &Brep) -> Result<Option<EdgeId>> {
        if !self.is_wire_shell() {
            return Ok(None);
        }
        match self.members {
            ShellMembers::Edgeuse(id) => Ok(brep.edgeuse(id)?.edge),
            _ => Ok(None),
        }
    }
    /// Vertex of a vertex shell, preserving NULL for empty or other-kind shells.
    ///
    /// # Errors
    /// Dangling arena references; a head-class mismatch retains native NULL.
    pub fn vertex(&self, brep: &Brep) -> Result<Option<VertexId>> {
        if !self.is_vertex_shell() {
            return Ok(None);
        }
        match self.members {
            ShellMembers::Vertexuse(id) => Ok(brep.vertexuse(id)?.vertex),
            _ => Ok(None),
        }
    }
    /// Whether a face in this shell has a mate belonging to a different shell.
    ///
    /// # Errors
    /// Invalid list classes or dangling face-use/mate references.
    pub fn is_closed(&self, brep: &Brep, id: ShellId) -> Result<bool> {
        if !self.is_faceuse_shell() {
            return Ok(false);
        }
        for faceuse in self.get_faceuses()? {
            if let Some(mate) = brep.faceuse(faceuse)?.mate {
                if brep.faceuse(mate)?.shell != Some(id) {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }
    /// Distinct mate shells in first-seen face-use order. Like `SmShell::GetMatedShells`
    /// this claims and locks a context mark (`SmNewMarkAndLock`, all marks) for the
    /// duration of the call, so the context's mark counters advance.
    ///
    /// # Errors
    /// Missing native mates/owners or dangling arena references; every mark is still
    /// released.
    pub fn mated_shells(&self, kernel: &mut Kernel, brep: &Brep) -> Result<Vec<ShellId>> {
        let mut output = Vec::new();
        if !self.is_faceuse_shell() {
            return Ok(output);
        }
        with_mark_lock(kernel, ALL_MARKS, |kernel, mark| {
            let mut marks = Marks::default();
            for faceuse in self.get_faceuses()? {
                let mate = brep.faceuse(faceuse)?.mate.ok_or(invalid_members())?;
                let shell = brep.faceuse(mate)?.shell.ok_or(invalid_members())?;
                brep.shell(shell)?;
                if marks.is_marked(kernel, Entity::Shell(shell), mark) {
                    continue;
                }
                marks.mark(kernel, Entity::Shell(shell), mark);
                output.push(shell);
            }
            Ok(())
        })??;
        Ok(output)
    }
    /// Classify whether shell `id` of `brep` is an inner shell:
    /// `SmTopologyTraverser::IsInnerShell` on its face uses (`GetFaceuses`), on `brep`
    /// itself (the UV trim curves its face queries make stay, as upstream's).
    ///
    /// # Errors
    /// A dangling id, invalid member classes and the errors of
    /// [`crate::topology::topology_traverser::is_inner_shell`] (its `SM_ERR` for an
    /// empty or inconclusive set, `Unported` from its ray intersections).
    pub fn is_inner_shell(kernel: &mut Kernel, brep: &mut Brep, id: ShellId) -> Result<bool> {
        let faceuses = brep.shell(id)?.get_faceuses()?;
        crate::topology::topology_traverser::is_inner_shell(kernel, brep, &faceuses)
    }
}

/// Owning region (`SmShell::GetRegion`).
///
/// # Errors
/// Dangling shell id.
pub fn shell_region(brep: &Brep, id: ShellId) -> Result<Option<RegionId>> {
    Ok(brep.shell(id)?.region)
}

/// B-rep of a shell's owning region (`SmShell::GetBrep`).
///
/// # Errors
/// Dangling shell or region id.
pub fn shell_brep(brep: &Brep, id: ShellId) -> Result<Option<&Brep>> {
    match shell_region(brep, id)? {
        None => Ok(None),
        Some(region) => Ok(brep.region(region)?.in_brep.then_some(brep)),
    }
}

impl Region {
    /// Empty non-void region (`SmRegion()`).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
    /// Native region type.
    #[must_use]
    pub const fn type_code() -> i64 {
        16012
    }
    /// Native class name.
    #[must_use]
    pub const fn class_string() -> &'static str {
        "SmRegion"
    }
    /// Native type name.
    #[must_use]
    pub const fn type_string() -> &'static str {
        "SmRegion_TYPE"
    }
    /// Native type/base-class membership.
    #[must_use]
    pub const fn is_kind_of(code: i64) -> bool {
        code == Self::type_code() || owning_topology::is_kind_of(code)
    }
    /// Native void state, preserving `FALSE` (0), `TRUE` (1), and `UNSURE` (2).
    #[must_use]
    pub const fn is_void(&self) -> i32 {
        self.is_void
    }
    /// The void predicate as a three-valued boolean, preserving `UNSURE`.
    ///
    /// # Errors
    /// A raw flag other than `FALSE`, `TRUE` or `UNSURE`.
    pub fn void_state(&self) -> Result<crate::Tri> {
        crate::Tri::try_from(self.is_void())
    }
    /// Set the native void flag.
    pub fn set_is_void(&mut self, value: i32) {
        self.is_void = value;
    }
    /// Owning B-rep, or NULL when the region is detached (`GetBrep`).
    #[must_use]
    pub const fn get_brep<'a>(&self, brep: &'a Brep) -> Option<&'a Brep> {
        if self.in_brep {
            Some(brep)
        } else {
            None
        }
    }

    /// Whether this is the owning B-rep's designated infinite region.
    #[must_use]
    pub fn is_infinite_region(&self, brep: &Brep, id: RegionId) -> bool {
        self.in_brep && brep.infinite_region() == Some(id)
    }
    /// Region shell list, retaining optional attribute filtering via the caller's
    /// actual attribute lookup rather than dropping or defaulting that parameter.
    ///
    /// # Errors
    /// Those of the attribute lookup.
    pub fn get_shells<F>(
        &self,
        attribute_id: Option<u64>,
        mut has_attribute: F,
    ) -> Result<Vec<ShellId>>
    where
        F: FnMut(ShellId, u64) -> Result<bool>,
    {
        let mut output = Vec::new();
        for &shell in &self.shells {
            if let Some(attribute) = attribute_id {
                if !has_attribute(shell, attribute)? {
                    continue;
                }
            }
            output.push(shell);
        }
        Ok(output)
    }
}

/// Select the first shell according to `SmRegion::OrderShells`, rotating the
/// circular head while preserving every other link's native relative order.
///
/// # Errors
/// Invalid arena references or an unported inner-shell classification.
pub fn order_region_shells(kernel: &mut Kernel, brep: &mut Brep, id: RegionId) -> Result<()> {
    let shells = brep.region(id)?.shells.clone();
    if shells.len() < 2 {
        return Ok(());
    }
    let first = shells.first().copied().ok_or(invalid_members())?;
    if brep.shell(first)?.is_faceuse_shell() {
        return Ok(());
    }
    let mut faceuse_shells = Vec::new();
    for &shell in &shells {
        if brep.shell(shell)?.is_faceuse_shell() {
            faceuse_shells.push(shell);
        }
    }
    let mut chosen = faceuse_shells.first().copied();
    if faceuse_shells.len() > 1 {
        for &shell in &faceuse_shells {
            if brep.shell(shell)?.is_closed(brep, shell)? {
                match Shell::is_inner_shell(kernel, brep, shell) {
                    Ok(true) => {
                        chosen = Some(shell);
                        break;
                    }
                    Err(error) if error.is_unported_or_cancelled() => return Err(error),
                    Ok(false) | Err(_) => {}
                }
            }
        }
    }
    if let Some(chosen) = chosen {
        let position = shells
            .iter()
            .position(|&shell| shell == chosen)
            .ok_or(invalid_members())?;
        brep.region_mut(id)?.shells.rotate_left(position);
    }
    Ok(())
}

/// Wire edges of a shell, preserving native stack and first-seen order. A wire
/// shell claims and locks a context mark (`SmNewMarkAndLock`, all marks) for its
/// traversal, so the context's mark counters advance as upstream's do.
///
/// # Errors
/// Dangling topology links, native undefined pointer accesses, or the missing
/// vertex edge-list traversal; the mark is released on every path. There is no
/// recursion.
pub fn wire_edges(kernel: &mut Kernel, brep: &Brep, id: ShellId) -> Result<Vec<EdgeId>> {
    const WIRE_OP: &str = "topology::shell::wire_edges";
    let shell = brep.shell(id)?;
    let mut output = Vec::new();
    if shell.is_vertex_shell() {
        return Ok(output);
    }
    if shell.is_wire_shell() {
        with_mark_lock(kernel, ALL_MARKS, |kernel, mark| {
            let first = shell.wire_edge(brep)?.ok_or(invalid_members())?;
            let mut marks = Marks::default();
            let mut stack = vec![first];
            while let Some(edge) = stack.pop() {
                for vertex in crate::topology::edge::vertices(brep, edge, None)? {
                    // Upstream marks every listed vertex: a NULL start vertex is a
                    // NULL dereference.
                    let vertex = vertex.ok_or_else(|| {
                        Failure::new(
                            WIRE_OP,
                            TopologyFailure::Defect {
                                why: "an edge of the wire shell has no vertex at one of its ends; \
                                    the kernel makes every edge with a vertex use on a vertex at \
                                    each end",
                            },
                        )
                        .with_status(SM_ERR_NULL_POINTER)
                        .into_error()
                    })?;
                    if marks.is_marked(kernel, Entity::Vertex(vertex), mark) {
                        continue;
                    }
                    marks.mark(kernel, Entity::Vertex(vertex), mark);
                    for adjacent in crate::topology::vertex::edges(brep, vertex, None)? {
                        if marks.is_marked(kernel, Entity::Edge(adjacent), mark) {
                            continue;
                        }
                        marks.mark(kernel, Entity::Edge(adjacent), mark);
                        output.push(adjacent);
                        stack.push(adjacent);
                    }
                }
            }
            Ok(())
        })??;
        return Ok(output);
    }
    // GetBrep is required even when the edge list happens to be empty.
    let owner = shell_brep(brep, id)?.ok_or(invalid_members())?;
    // Iterate the B-rep's edge list directly without cloning all edge ids; an edge is a
    // wire edge of `id` iff its primary edge use is owned by `EdgeuseOwner::Shell(Some(id))`.
    for &edge in owner.edge_list() {
        let Some(&primary) = owner.edge(edge)?.edgeuses.first() else {
            continue;
        };
        if owner.edgeuse(primary)?.owner == crate::topology::EdgeuseOwner::Shell(Some(id)) {
            output.push(edge);
        }
    }
    Ok(output)
}

/// `delete pShell`: `~SmShell` notifies `SM_NO_DESTRUCTION` (`Notify(op, this, NULL,
/// NULL)`, which `SmShell` passes to `SmTopology::Notify`, through the shell's context,
/// `GetContext()`: the environment's, else `k`'s), whose status it ignores
/// ([`SolidError::Unported`] propagates); `~SmAObject` (`ClearAttributes`) removes it
/// from every attribute it uses.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; the notification's
/// [`SolidError::Unported`]; those of `ClearAttributes`.
pub fn destroy(
    k: &mut Kernel,
    brep: &mut Brep,
    id: ShellId,
    env: &mut crate::topology::edge::NotifyEnv<'_>,
) -> Result<()> {
    brep.shell(id)?;
    let this = (env.key_of)(crate::error::EntityRef::Shell(id));
    crate::topology::edge::with_object_context(k, env, |n| {
        crate::error::ignore_status(crate::topology::topology::notify(
            &mut *n.records,
            &mut *n.attributes,
            n.context.as_deref_mut(),
            crate::geom::object::NotifyOperation::Destruction,
            this,
            Some(this),
            None,
            None,
        ))
    })?;
    brep.remove_shell_record(id)?;
    env.attributes.clear_attributes(this.key)
}

/// `pRegion->Remove(pShell)` (`SmOwningTopology::Remove`, inline in
/// `SmOwningTopology.h`): takes the shell off the region's list and clears its
/// owner, leaving every other shell's relative order.
///
/// # Errors
/// Native `SM_ERR` (as `InvalidInput`) when the shell is not in this region's list,
/// and dangling ids.
pub fn region_remove_shell(brep: &mut Brep, region: RegionId, shell: ShellId) -> Result<()> {
    if brep.shell(shell)?.region != Some(region) {
        return Err(invalid_members());
    }
    let list = &mut brep.region_mut(region)?.shells;
    let index = list
        .iter()
        .position(|id| *id == shell)
        .ok_or(invalid_members())?;
    list.remove(index);
    brep.shell_mut(shell)?.region = None;
    Ok(())
}

/// `pRegion->PostInsert(pShell)` (`SmOwningTopology::PostInsert`): appends the shell
/// to the tail of the region's list and makes the region its owner.
///
/// # Errors
/// `InvalidInput` when a region's list still holds the shell (this one's, or that of
/// the region it names), and dangling ids.
pub fn region_post_insert_shell(brep: &mut Brep, region: RegionId, shell: ShellId) -> Result<()> {
    let owner = brep.shell(shell)?.region;
    if brep.region(region)?.shells.contains(&shell) {
        return Err(invalid_members());
    }
    if let Some(owner) = owner {
        if brep.region(owner)?.shells.contains(&shell) {
            return Err(invalid_members());
        }
    }
    brep.region_mut(region)?.shells.push(shell);
    brep.shell_mut(shell)?.region = Some(region);
    Ok(())
}

/// `pShell->Remove(pFU)` (`SmOwningTopology::Remove`): takes the face use off the
/// shell's face-use list, clears its owner and links, and closes the list over the
/// gap (the head moves to the next member when it was the head; a list left
/// without members gets a NULL head).
///
/// # Errors
/// [`SolidError::sm_err`] (upstream's `SM_ERR` return) when the face use's owner is
/// not this shell or it is missing from the list; `InvalidInput` for a shell whose
/// head is not a face use; dangling ids.
pub fn shell_remove_faceuse(brep: &mut Brep, shell: ShellId, faceuse: FaceuseId) -> Result<()> {
    const OP: &str = "topology::shell::shell_remove_faceuse";
    if brep.faceuse(faceuse)?.shell != Some(shell) {
        return Err(SolidError::topology(OP, TopologyFailure::FaceUseNotInShell));
    }
    let members = &mut brep.shell_mut(shell)?.members;
    match members {
        ShellMembers::Faceuses(list) => {
            let index = list.iter().position(|id| *id == faceuse).ok_or_else(|| {
                Failure::new(
                    OP,
                    TopologyFailure::Defect {
                        why: "the face use names this shell as its owner but is not in the \
                            shell's list of face uses; the kernel sets a face use's owner \
                            and its list entry together",
                    },
                )
                .into_error()
            })?;
            list.remove(index);
            if list.is_empty() {
                *members = ShellMembers::Empty;
            }
        }
        ShellMembers::Empty => {
            return Err(Failure::new(
                OP,
                TopologyFailure::Defect {
                    why: "the face use names this shell as its owner but the shell's \
                        member list is empty; the kernel sets a face use's owner and \
                        its list entry together",
                },
            )
            .into_error())
        }
        _ => return Err(invalid_members()),
    }
    let record = brep.faceuse_mut(faceuse)?;
    record.shell = None;
    record.sibling_links = None;
    refresh_faceuse_sibling_links(brep, shell)
}

/// `pShell->PostInsert(pFU)` (`SmOwningTopology::PostInsert`): appends the face use
/// to the tail of the shell's face-use list and makes the shell its owner. The
/// shell type is left as it is, as upstream.
///
/// # Errors
/// `InvalidInput` when a shell's face-use list still holds the face use, or when the
/// shell's head is a wire or vertex use; dangling ids.
pub fn shell_post_insert_faceuse(
    brep: &mut Brep,
    shell: ShellId,
    faceuse: FaceuseId,
) -> Result<()> {
    if let Some(owner) = brep.faceuse(faceuse)?.shell {
        if let ShellMembers::Faceuses(list) = &brep.shell(owner)?.members {
            if list.contains(&faceuse) {
                return Err(invalid_members());
            }
        }
    }
    let target = &mut brep.shell_mut(shell)?.members;
    match target {
        ShellMembers::Empty => *target = ShellMembers::Faceuses(vec![faceuse]),
        ShellMembers::Faceuses(list) => list.push(faceuse),
        _ => return Err(invalid_members()),
    }
    brep.faceuse_mut(faceuse)?.shell = Some(shell);
    refresh_faceuse_sibling_links(brep, shell)
}

/// Remove every face use in `removed` from `shell`'s face-use list in one linear pass and
/// refresh sibling links once. Face use records may already have been deleted from the arena.
pub(crate) fn shell_retain_faceuses(
    brep: &mut Brep,
    shell: ShellId,
    removed: &std::collections::BTreeSet<FaceuseId>,
) -> Result<()> {
    if removed.is_empty() {
        return Ok(());
    }
    let changed = {
        let members = &mut brep.shell_mut(shell)?.members;
        if let ShellMembers::Faceuses(list) = members {
            let before = list.len();
            list.retain(|fu| !removed.contains(fu));
            let shrunk = list.len() != before;
            if list.is_empty() {
                *members = ShellMembers::Empty;
            }
            shrunk
        } else {
            false
        }
    };
    if changed {
        refresh_faceuse_sibling_links(brep, shell)?;
    }
    Ok(())
}

/// Replace `shell`'s face-use list with `faceuses`, updating each face use's owner shell
/// and refreshing sibling links once in `O(faceuses.len())`.
pub(crate) fn shell_set_faceuses(
    brep: &mut Brep,
    shell: ShellId,
    faceuses: Vec<FaceuseId>,
) -> Result<()> {
    for &fu in &faceuses {
        brep.faceuse_mut(fu)?.shell = Some(shell);
    }
    brep.shell_mut(shell)?.members = if faceuses.is_empty() {
        ShellMembers::Empty
    } else {
        ShellMembers::Faceuses(faceuses)
    };
    refresh_faceuse_sibling_links(brep, shell)
}

/// Move `faceuses` from `source` to `recipient` in one linear pass, preserving the relative
/// order of remaining face uses in `source` and appending unique `faceuses` in order to
/// `recipient`.
pub(crate) fn shell_move_faceuses(
    brep: &mut Brep,
    source: ShellId,
    recipient: ShellId,
    faceuses: &[FaceuseId],
) -> Result<()> {
    if faceuses.is_empty() {
        return Ok(());
    }
    for &fu in faceuses {
        if brep.faceuse(fu)?.shell != Some(source) {
            return Err(SolidError::topology(
                "topology::shell::shell_move_faceuses",
                TopologyFailure::FaceUseNotInShell,
            ));
        }
    }
    if source == recipient {
        return Ok(());
    }
    move_faceuses_to_shell(brep, faceuses, recipient)
}

/// Move a shell's vertex, wire edges and face uses to another shell.
///
/// `wire_candidates` is the native optional list of B-rep wire edges. When it
/// is present, ownership filters it in caller order; otherwise `GetWireEdges`
/// gathers the source's wires. It is never replaced by an empty default list.
/// Nullable list entries are only rejected if the native branch reads them.
///
/// # Errors
/// Native `SM_ERR` for an illegal vertex-shell move, dangling graph links, or
/// incompatible native list classes. The caller must supply connected topology.
pub fn transfer_children(
    kernel: &mut Kernel,
    brep: &mut Brep,
    source: ShellId,
    recipient: ShellId,
    wire_candidates: Option<&[Option<EdgeId>]>,
) -> Result<()> {
    use crate::topology::edgeuse::p1;
    use crate::topology::{EdgeuseOwner, VertexuseOwner};
    const OP: &str = "topology::shell::transfer_children";
    brep.shell(source)?;
    if shell_list_size(brep, recipient)? == 0 {
        brep.shell_mut(recipient)?.shell_type = ShellType::Unknown;
        if brep.shell(source)?.is_vertex_shell() {
            let ShellMembers::Vertexuse(vertexuse) = brep.shell(source)?.members else {
                return Err(invalid_members());
            };
            brep.vertexuse(vertexuse)?;
            let target = brep.shell_mut(recipient)?;
            target.shell_type = ShellType::Vertex;
            target.members = ShellMembers::Vertexuse(vertexuse);
            brep.vertexuse_mut(vertexuse)?.owner = VertexuseOwner::Shell(Some(recipient));
            clear_shell_members(brep, source)?;
            return Ok(());
        }
    } else {
        if brep.shell(recipient)?.is_vertex_shell() {
            return if shell_list_size(brep, source)? == 0 {
                Ok(())
            } else {
                Err(SolidError::topology(
                    OP,
                    TopologyFailure::RecipientIsVertexShell,
                ))
            };
        }
        if brep.shell(source)?.is_vertex_shell() {
            return Err(SolidError::topology(
                OP,
                TopologyFailure::SourceIsVertexShell,
            ));
        }
    }

    let wires = if let Some(candidates) = wire_candidates {
        let mut wires = Vec::new();
        for &edge in candidates {
            let edge = edge.ok_or(invalid_members())?;
            let primary = p1::primary_edgeuse(brep, edge)?.ok_or(invalid_members())?;
            if brep.edgeuse(primary)?.owner == EdgeuseOwner::Shell(Some(source)) {
                wires.push(edge);
            }
        }
        wires
    } else {
        wire_edges(kernel, brep, source)?
    };
    if let Some(&first) = wires.first() {
        if brep.shell(recipient)?.is_unknown_shell() {
            let primary = p1::primary_edgeuse(brep, first)?.ok_or(invalid_members())?;
            let target = brep.shell_mut(recipient)?;
            target.members = ShellMembers::Edgeuse(primary);
            target.shell_type = ShellType::Wire;
            // UpdateListSize counts this edge's radial list; the shared arena
            // model retains that list on Edge::edgeuses rather than separately.
        }
        for edge in wires {
            // SmEdge::GetEdgeuses with neither optional filter: the native
            // circular radial list order.
            let edgeuses = crate::topology::edge::edgeuses(brep, edge, None, None)?;
            for edgeuse in edgeuses {
                brep.edgeuse_mut(edgeuse)?.owner = EdgeuseOwner::Shell(Some(recipient));
            }
        }
    }

    let faceuses = brep.shell(source)?.get_faceuses()?;
    if !faceuses.is_empty() {
        if !brep.shell(recipient)?.is_faceuse_shell() {
            let target = brep.shell_mut(recipient)?;
            target.shell_type = ShellType::Faceuse;
            target.members = ShellMembers::Empty;
        }
        for &faceuse in &faceuses {
            if brep.faceuse(faceuse)?.shell != Some(source) {
                return Err(invalid_members());
            }
        }
        if source != recipient {
            brep.shell_mut(source)?.members = ShellMembers::Empty;
            match &mut brep.shell_mut(recipient)?.members {
                ShellMembers::Empty => {
                    brep.shell_mut(recipient)?.members = ShellMembers::Faceuses(faceuses.clone());
                }
                ShellMembers::Faceuses(list) => list.extend_from_slice(&faceuses),
                _ => return Err(invalid_members()),
            }
            for &faceuse in &faceuses {
                let record = brep.faceuse_mut(faceuse)?;
                record.shell = Some(recipient);
                record.sibling_links = None;
            }
        }
        // Self-transfer clears the shell head but leaves this face-use cycle
        // connected. Preserve those native links independently of the head.
        refresh_faceuse_sibling_links(brep, recipient)?;
    }
    clear_shell_members(brep, source)
}

// `source->Remove(faceuse)` then `recipient->PostInsert(faceuse)`
// (`SmOwningTopology`, inline in `SmOwningTopology.h`): the member moves to the
// recipient's tail without changing either list's remaining relative order; a
// list left without members gets a NULL head. Sibling links are not refreshed.
fn remove_and_post_insert(
    brep: &mut Brep,
    faceuse: FaceuseId,
    source: ShellId,
    recipient: ShellId,
) -> Result<()> {
    let members = &mut brep.shell_mut(source)?.members;
    match members {
        ShellMembers::Faceuses(list) => {
            let index = list
                .iter()
                .position(|id| *id == faceuse)
                .ok_or(invalid_members())?;
            list.remove(index);
            if list.is_empty() {
                *members = ShellMembers::Empty;
            }
        }
        _ => return Err(invalid_members()),
    }
    let target = &mut brep.shell_mut(recipient)?.members;
    match target {
        ShellMembers::Empty => *target = ShellMembers::Faceuses(vec![faceuse]),
        ShellMembers::Faceuses(list) => list.push(faceuse),
        _ => return Err(invalid_members()),
    }
    brep.faceuse_mut(faceuse)?.shell = Some(recipient);
    Ok(())
}

/// Move one face use from its shell to the tail of `recipient`
/// (`pOldShell->Remove(pFU); pNewShell->PostInsert(pFU)` with
/// `pOldShell = pFU->GetShell()`, as `SmTopologyTraverser::FaceuseShellReplacement`
/// does). Both shells' face-use sibling links are refreshed. The caller skips a
/// face use already in `recipient`.
///
/// # Errors
/// A face use without a shell (a NULL dereference upstream), a face use missing
/// from its shell's face-use list, a recipient holding wire/vertex members, or
/// dangling ids.
pub fn move_faceuse(brep: &mut Brep, faceuse: FaceuseId, recipient: ShellId) -> Result<()> {
    // a face use taken out of its shell has none to move from: the caller's face use
    let source = brep.faceuse(faceuse)?.shell.ok_or_else(|| {
        SolidError::topology(
            "topology::shell::move_faceuse",
            TopologyFailure::FaceUseWithoutShell,
        )
    })?;
    brep.shell(recipient)?;
    remove_and_post_insert(brep, faceuse, source, recipient)?;
    refresh_faceuse_sibling_links(brep, source)?;
    refresh_faceuse_sibling_links(brep, recipient)
}

/// Move every face use in `faceuses` not already owned by `recipient` to the tail of
/// `recipient` in slice order, preserving remaining relative order in every source shell
/// and refreshing each affected shell's sibling links once.
pub(crate) fn move_faceuses_to_shell(
    brep: &mut Brep,
    faceuses: &[FaceuseId],
    recipient: ShellId,
) -> Result<()> {
    use std::collections::{BTreeMap, BTreeSet};

    if faceuses.is_empty() {
        return Ok(());
    }
    let mut by_source: BTreeMap<ShellId, BTreeSet<FaceuseId>> = BTreeMap::new();
    let mut ordered: Vec<FaceuseId> = Vec::new();
    let mut seen: BTreeSet<FaceuseId> = BTreeSet::new();
    for &fu in faceuses {
        if !seen.insert(fu) {
            continue;
        }
        let source = brep.faceuse(fu)?.shell.ok_or_else(|| {
            SolidError::topology(
                "topology::shell::move_faceuse",
                TopologyFailure::FaceUseWithoutShell,
            )
        })?;
        if source == recipient {
            continue;
        }
        by_source.entry(source).or_default().insert(fu);
        ordered.push(fu);
    }
    if ordered.is_empty() {
        return Ok(());
    }
    match &brep.shell(recipient)?.members {
        ShellMembers::Empty | ShellMembers::Faceuses(_) => {}
        _ => return Err(invalid_members()),
    }
    // Validate every source shell's member list before mutating any shell so a partial
    // mismatch (e.g. `[u, v]` claiming `source` when `source` lists only `u`) never
    // leaves `u` unlinked on error.
    for (&source, moving) in &by_source {
        match &brep.shell(source)?.members {
            ShellMembers::Faceuses(list) => {
                let mut remaining = moving.clone();
                for fu in list {
                    remaining.remove(fu);
                }
                if !remaining.is_empty() {
                    return Err(invalid_members());
                }
            }
            _ => return Err(invalid_members()),
        }
    }
    for (source, moving) in by_source {
        let members = &mut brep.shell_mut(source)?.members;
        if let ShellMembers::Faceuses(list) = members {
            list.retain(|fu| !moving.contains(fu));
            if list.is_empty() {
                *members = ShellMembers::Empty;
            }
        }
        refresh_faceuse_sibling_links(brep, source)?;
    }
    {
        let target = &mut brep.shell_mut(recipient)?.members;
        match target {
            ShellMembers::Empty => *target = ShellMembers::Faceuses(ordered.clone()),
            ShellMembers::Faceuses(list) => list.extend_from_slice(&ordered),
            _ => return Err(invalid_members()),
        }
    }
    for &fu in &ordered {
        brep.faceuse_mut(fu)?.shell = Some(recipient);
    }
    refresh_faceuse_sibling_links(brep, recipient)
}

/// `pShell->PostInsert(pFU)` (`SmOwningTopology::PostInsert`, inline in
/// `SmOwningTopology.h`) of a face use not on any list: it joins the tail of the
/// shell's face-use list (a NULL head makes it the head) and gets the shell as owner.
/// Literal sibling links of the members, when any are held, are refreshed.
///
/// # Errors
/// A shell holding wire/vertex members, or dangling ids.
pub fn post_insert_faceuse(brep: &mut Brep, shell: ShellId, faceuse: FaceuseId) -> Result<()> {
    brep.faceuse(faceuse)?;
    let members = &mut brep.shell_mut(shell)?.members;
    match members {
        ShellMembers::Empty => *members = ShellMembers::Faceuses(vec![faceuse]),
        ShellMembers::Faceuses(list) => list.push(faceuse),
        _ => return Err(invalid_members()),
    }
    brep.faceuse_mut(faceuse)?.shell = Some(shell);
    let mut linked = false;
    for member in brep.shell(shell)?.get_faceuses()? {
        linked |= member != faceuse && brep.faceuse(member)?.sibling_links.is_some();
    }
    if linked {
        refresh_faceuse_sibling_links(brep, shell)?;
    }
    Ok(())
}

fn clear_shell_members(brep: &mut Brep, id: ShellId) -> Result<()> {
    let shell = brep.shell_mut(id)?;
    shell.shell_type = ShellType::Unknown;
    shell.members = ShellMembers::Empty;
    Ok(())
}

/// `SmShell::GetSize`: the shell's `m_lListSize`, recomputed from its typed members
/// (`UpdateListSize`; a wire shell counts its head edge's radial edge uses).
///
/// # Errors
/// A wire head without an edge, and dangling ids.
pub fn shell_list_size(brep: &Brep, id: ShellId) -> Result<usize> {
    match &brep.shell(id)?.members {
        ShellMembers::Empty => Ok(0),
        ShellMembers::Faceuses(members) => Ok(members.len()),
        ShellMembers::Vertexuse(_) => Ok(1),
        ShellMembers::Edgeuse(id) => {
            let edge = brep.edgeuse(*id)?.edge.ok_or(invalid_members())?;
            Ok(brep.edge(edge)?.edgeuses.len())
        }
    }
}

/// Native next/previous face-use links, independently of a shell's list head.
pub type FaceuseSiblingLinks = (Option<FaceuseId>, Option<FaceuseId>);

/// Typed adapter for a face use's native `GetNext` and `GetLast` links.
///
/// # Errors
/// A dangling id or a constructed owner vector that does not contain its member.
pub fn faceuse_sibling_links(brep: &Brep, id: FaceuseId) -> Result<FaceuseSiblingLinks> {
    let faceuse = brep.faceuse(id)?;
    if let Some(links) = faceuse.sibling_links {
        return Ok(links);
    }
    let Some(owner) = faceuse.shell else {
        return Ok((None, None));
    };
    let ShellMembers::Faceuses(members) = &brep.shell(owner)?.members else {
        return Err(invalid_members());
    };
    let mut previous = members.last().copied();
    for (&member, &next) in members.iter().zip(members.iter().cycle().skip(1)) {
        if member == id {
            return Ok((Some(next), previous));
        }
        previous = Some(member);
    }
    Err(invalid_members())
}

fn refresh_faceuse_sibling_links(brep: &mut Brep, owner: ShellId) -> Result<()> {
    let members = brep.shell(owner)?.get_faceuses()?;
    let mut previous = members.last().copied();
    for (&member, &next) in members.iter().zip(members.iter().cycle().skip(1)) {
        // (a link that stays is not written, so an edit's undo log keeps no copy of its face
        // use: removing one face would else write every face use of the shell)
        let links = Some((Some(next), previous));
        if brep.faceuse(member)?.sibling_links != links {
            brep.faceuse_mut(member)?.sibling_links = links;
        }
        previous = Some(member);
    }
    Ok(())
}

/// Whether a shell fits within `tolerance` (`SmShell::IsDegenerate`).
/// `None` retains the native default `EFF_ZERO`, independently of zone tolerance.
///
/// # Errors
/// Invalid graph references, an undefined native pointer access, or an unported
/// bounding-box dependency. Ordinary native box errors retain the partial box.
pub fn shell_is_degenerate(
    kernel: &mut Kernel,
    brep: &Brep,
    id: ShellId,
    tolerance: Option<f64>,
) -> Result<bool> {
    if brep.shell(id)?.is_vertex_shell() {
        return Ok(true);
    }
    let bounds = shell_bounds_for_degeneracy(kernel, brep, id)?;
    // Native IsDegenerate deliberately ignores CalculateBoundingBox's status.
    Ok(bounds.is_point_sized(tolerance.unwrap_or(crate::math::EFF_ZERO)))
}

/// Whether a region fits within `tolerance` (`SmRegion::IsDegenerate`).
/// `None` retains the native default `EFF_ZERO`.
///
/// # Errors
/// Invalid graph references or an unported bounding-box dependency. Ordinary
/// native box errors are ignored while retaining the initialized/partial box.
pub fn region_is_degenerate(
    kernel: &mut Kernel,
    brep: &Brep,
    id: RegionId,
    tolerance: Option<f64>,
) -> Result<bool> {
    let bounds = region_bounds_for_degeneracy(kernel, brep, id)?;
    Ok(bounds.is_point_sized(tolerance.unwrap_or(crate::math::EFF_ZERO)))
}

// SmRegion/SmShell::CalculateBoundingBox (unit query.face_p1) with the default
// bTight = FALSE. The IsDegenerate callers ignore a native failure status and read
// the partial union of the children before the failing one; missing dependencies
// and unsafe native graph accesses still propagate.
fn region_bounds_for_degeneracy(
    kernel: &mut Kernel,
    brep: &Brep,
    id: RegionId,
) -> Result<crate::geom::extent3d::Extent3d> {
    let mut bounds = crate::geom::extent3d::Extent3d::new();
    let status = crate::query::face::p1::calculate_region_bounding_box_into(
        kernel,
        brep,
        id,
        false,
        &mut bounds,
    );
    native_bounds(bounds, status)
}

fn shell_bounds_for_degeneracy(
    kernel: &mut Kernel,
    brep: &Brep,
    id: ShellId,
) -> Result<crate::geom::extent3d::Extent3d> {
    let mut bounds = crate::geom::extent3d::Extent3d::new();
    let status = crate::query::face::p1::calculate_shell_bounding_box_into(
        kernel,
        brep,
        id,
        false,
        &mut bounds,
    );
    native_bounds(bounds, status)
}

fn native_bounds(
    bounds: crate::geom::extent3d::Extent3d,
    status: Result<()>,
) -> Result<crate::geom::extent3d::Extent3d> {
    match status {
        // Native SER returns the box unioned so far.
        Ok(()) => Ok(bounds),
        Err(e) if e.is_failed_routine() || e.is_nurbs_failure() => Ok(bounds),
        // Missing dependencies and safety errors must not become ordinary native
        // status results or disappear into an initialized extent.
        Err(error) => Err(error),
    }
}

/// Outputs of a shell ray query, including writes made before an error.
#[derive(Debug, Clone)]
pub struct ShellRayState<O> {
    /// Region containing the ray start, or no region after a missed shell.
    pub region: Option<RegionId>,
    /// Classification of the selected intersection.
    pub classification: crate::intersect::point_class::PointClassification<O>,
}

/// Caller parameters and initial output values for `SmShell::RayFire`.
pub struct ShellRayInput<O> {
    /// Ray start.
    pub start: crate::math::Point3,
    /// Caller direction, before native sizing and normalization.
    pub direction: crate::math::Vec3,
    /// Intersection search tolerance.
    pub zone_tolerance: f64,
    /// Optional radius, bypassing B-rep bounding-box construction.
    pub sphere_bound: Option<f64>,
    /// Initial output values, retained on paths that do not write them.
    pub state: ShellRayState<O>,
}

/// Status and observable output state of a ray query.
pub struct ShellRayAttempt<O> {
    /// Native operation status or an explicit missing dependency.
    pub status: Result<()>,
    /// Outputs after all writes preceding that status.
    pub state: ShellRayState<O>,
}

/// Borrowed inputs for the B-rep's local sector classification.
pub struct ShellRaySector<'a, O> {
    /// Actual owner arena key.
    pub brep: crate::topology::BrepId,
    /// Actual line segment from ray start to intersection.
    pub curve: &'a crate::nurbs::b_spline_curve::BSplineCurve,
    /// Natural interval of that curve.
    pub interval: crate::geom::extent1d::Extent1d,
    /// Native opposite orientation for the incoming segment.
    pub orientation: crate::nurbs::b_spline_surface_n_lib::p2::OrientType,
    /// Classification produced by the selected intersection.
    pub classification: &'a crate::intersect::point_class::PointClassification<O>,
}

/// Sector result retaining a possible region write even on error.
pub struct ShellRaySectorAttempt {
    /// Native sector status.
    pub status: Result<()>,
    /// `None` leaves the region unchanged; `Some(None)` writes NULL.
    pub region_update: Option<Option<RegionId>>,
}

/// Actual geometry and owner context needed by shell ray queries.
/// No global owner registry or duplicate geometry metadata is introduced.
/// The production world is [`crate::query::brep::BrepQuery`].
pub trait ShellRayWorld<O> {
    /// The topology solver's view of a B-rep's geometry.
    type Objects<'a>: crate::intersect::topology_solver::p1::TopologyObjects<O>
    where
        Self: 'a;

    /// The view of `brep` the ray's shape solve reads. It borrows the B-rep only
    /// for that solve: the sector step after it may edit the B-rep.
    ///
    /// # Errors
    /// A world that cannot view `brep`.
    fn objects<'a>(
        &'a self,
        brep: (crate::topology::BrepId, &'a Brep),
    ) -> Result<Self::Objects<'a>>;

    /// A read-only view that may request topology preparation from the mutable ray caller.
    fn objects_for_preparation<'a>(
        &'a self,
        brep: (crate::topology::BrepId, &'a Brep),
        _preparation: &'a crate::query::brep::RayPreparation,
    ) -> Result<Self::Objects<'a>> {
        self.objects(brep)
    }

    /// Solves the shell's ray. Mutable topology services may keep one solve in flight;
    /// the default releases a read-only view to service explicit preparation requests.
    fn solve_shape_ray(
        &self,
        k: &Kernel,
        brep: &mut Brep,
        brep_id: crate::topology::BrepId,
        shape: &Shape,
        point: crate::math::Point3,
        options: crate::intersect::topology_solver::p2::TopologySolveOptions<'_>,
    ) -> Result<crate::geom::solution_array::SolutionArray<O>>
    where
        O: crate::geom::solution_array::SolutionObject,
    {
        let mut preparation = crate::query::brep::RayPreparation::default();
        loop {
            let result = crate::intersect::topology_solver::p1::TopologySolver::shape_point_solve(
                k,
                &self.objects_for_preparation((brep_id, &*brep), &preparation)?,
                shape,
                point,
                options,
            );
            match (result, preparation.take_request()) {
                (Err(SolidError::PreparationRequired { .. }), Some(request)) => {
                    preparation.prepare(k, brep, request)?;
                }
                (result, _) => return result,
            }
        }
    }

    /// The shape of the shell's boundary faces (`SmShape(sBreps, sFaces, ...)`) of
    /// `brep`. Worlds that cannot build the real shape (a harness without the B-rep's
    /// cached geometry) defer here instead of failing later.
    fn shell_ray_shape(
        &self,
        kernel: &mut Kernel,
        brep: (crate::topology::BrepId, &Brep),
        faces: &[crate::geom::object::FaceKey],
    ) -> Result<Shape> {
        Shape::new(kernel, &brep, &[], faces, &[], &[])
    }

    /// The topology entity behind a handle the shape solve returned (a vertex, edge
    /// or face of the B-rep), as `LocalCurveSector` reads its classification.
    fn class_entity(&self, object: O) -> Option<crate::EntityRef>;

    /// Classify the incoming line segment at its known intersection
    /// (`pBrep->LocalCurveSector(curve, ivl, orientation, sPC, pRegion)`, unit
    /// `topology.brep_p2`): [`crate::topology::brep::p2::local_curve_sector`] on `brep`
    /// (the sectoring may add missing UV trim curves, as upstream's `const` method does),
    /// the classification's objects mapped by [`ShellRayWorld::class_entity`]. A failure
    /// leaves the region unchanged.
    fn shell_ray_sector(
        &self,
        kernel: &Kernel,
        brep: &mut Brep,
        request: ShellRaySector<'_, O>,
    ) -> ShellRaySectorAttempt
    where
        O: crate::intersect::point_class::ClassObject,
    {
        let sector = (|| {
            let hit = request.classification.map_objects(&mut |o| {
                self.class_entity(o).ok_or(SolidError::invalid_input(
                    "topology::shell::ShellRayWorld::shell_ray_sector",
                    "intersection without a topology entity",
                ))
            })?;
            let curve = crate::curve::curve::Curve::from(request.curve.clone());
            crate::topology::brep::p2::local_curve_sector(
                kernel,
                brep,
                &curve,
                &request.interval,
                request.orientation,
                &hit,
            )
        })();
        match sector {
            Ok(region) => ShellRaySectorAttempt {
                status: Ok(()),
                region_update: Some(region),
            },
            Err(e) => ShellRaySectorAttempt {
                status: Err(e),
                region_update: None,
            },
        }
    }
}

/// Prepared boundary faces, bounding box, and lazily built ray [`Shape`] of a single shell,
/// shared across repeated ray fires against that unchanged shell (e.g. `nest_shells` and
/// `nest_closed_shells_as_cavities`).
pub(crate) struct ShellRayTarget {
    brep_id: crate::topology::BrepId,
    shell_id: ShellId,
    faces: Vec<crate::geom::object::FaceKey>,
    bbox: Option<crate::geom::extent3d::Extent3d>,
    shape: Option<Shape>,
}

impl ShellRayTarget {
    /// Collect `shell_id`'s distinct boundary faces and their union bounding box once.
    /// The spatial [`Shape`] is deferred until the first ray that passes the box filter.
    pub(crate) fn new(
        kernel: &mut Kernel,
        brep: &mut Brep,
        brep_id: crate::topology::BrepId,
        shell_id: ShellId,
    ) -> Result<Self> {
        let faces = ray_faces(kernel, brep, brep_id, shell_id)?;
        let mut bbox = crate::geom::extent3d::Extent3d::new();
        let mut bbox_ok = true;
        for &(_, face) in &faces {
            let mut fb = match crate::query::face::p1::calculate_bounding_box(
                kernel, &mut *brep, face, false,
            ) {
                Ok(fb) if !fb.has_negative_volume() && fb.is_defined() && fb.is_bounded() => fb,
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Ok(_) | Err(_) => {
                    bbox_ok = false;
                    break;
                }
            };
            // A fitted procedural definition (`ProceduralSweep`, `ProceduralBlend`) stores a
            // B-spline net approximating the true surface within `def.bound()`, which
            // `calculate_bounding_box` does not include. Expand by that certified bound, or
            // fall back to uncullable (`bbox = None`) if the bound is unavailable or non-finite.
            if let Some(surface) = brep.face(face).ok().and_then(|f| f.surface.as_ref()) {
                if let Some(def) = surface.procedural_definition() {
                    let bound = def.bound();
                    if bound.is_finite() && bound >= 0.0 {
                        fb.expand_absolute(bound);
                    } else {
                        bbox_ok = false;
                        break;
                    }
                } else if surface.net_is_fitted() {
                    bbox_ok = false;
                    break;
                }
            } else {
                bbox_ok = false;
                break;
            }
            if fb.has_negative_volume() || !fb.is_defined() || !fb.is_bounded() {
                bbox_ok = false;
                break;
            }
            bbox = bbox.union(&fb);
        }
        Ok(Self {
            brep_id,
            shell_id,
            faces,
            bbox: bbox_ok.then_some(bbox),
            shape: None,
        })
    }

    /// Whether `point` lies within `tol` of this shell's boundary bounding box (or the box
    /// could not be bounded). Returns `false` when the shell has no boundary faces or `point`
    /// lies strictly outside the bounded box.
    #[must_use]
    pub(crate) fn may_contain(&self, point: crate::math::Point3, tol: f64) -> bool {
        if self.faces.is_empty() {
            return false;
        }
        match self.bbox {
            Some(b) => {
                !b.has_negative_volume()
                    && (!tol.is_finite() || tol < 0.0 || b.contains_point(point, tol))
            }
            None => true,
        }
    }

    /// Whether `point` lies on one of this shell's boundary faces within `tol` or the face's own
    /// tolerance: there no ray tells which side of the shell the point is on.
    ///
    /// # Errors
    ///
    /// Those of the faces' boxes and of the point's classification on a face.
    pub(crate) fn holds_on_boundary(
        &self,
        kernel: &Kernel,
        brep: &mut Brep,
        point: crate::math::Point3,
        tol: f64,
    ) -> Result<bool> {
        for &(_, face) in &self.faces {
            let near = tol.max(brep.face(face)?.tolerance);
            let bbox =
                crate::query::face::p1::calculate_bounding_box(kernel, &mut *brep, face, false)?;
            // (a fitted surface's box may miss a little of the face: such a face is asked)
            let boxed = brep
                .face(face)?
                .surface
                .as_ref()
                .is_some_and(|s| s.procedural_definition().is_none() && !s.net_is_fitted());
            if boxed && !bbox.contains_point(point, near) {
                continue;
            }
            if crate::query::face::p1::point_on_face(kernel, brep, face, point, near)?.is_some() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Fire a ray against this prepared shell, building its [`Shape`] at most once and reusing
    /// it across subsequent rays.
    pub(crate) fn ray_fire<O, W>(
        &mut self,
        kernel: &mut Kernel,
        brep: &mut Brep,
        world: &W,
        input: ShellRayInput<O>,
    ) -> ShellRayAttempt<O>
    where
        O: crate::geom::solution_array::SolutionObject + crate::intersect::point_class::ClassObject,
        W: ShellRayWorld<O>,
    {
        ray_fire_inner(
            kernel,
            brep,
            self.brep_id,
            self.shell_id,
            Some((&self.faces, &mut self.shape)),
            world,
            input,
        )
    }
}

/// Distinct boundary faces of `shell_id` (excluding faces whose mate also lies in `shell_id`).
fn ray_faces(
    kernel: &mut Kernel,
    brep: &Brep,
    brep_id: crate::topology::BrepId,
    shell_id: ShellId,
) -> Result<Vec<crate::geom::object::FaceKey>> {
    const OP: &str = "topology::shell::ray_fire";
    // `SmNewMarkAndLock` with the default (all marks) mask, released on every path.
    with_mark_lock(kernel, ALL_MARKS, |kernel, mark| {
        let mut marks = Marks::default();
        let mut faces = Vec::new();
        for id in brep.shell(shell_id)?.get_faceuses()? {
            let faceuse = brep.faceuse(id)?;
            let face = faceuse.face.ok_or_else(|| {
                Failure::new(
                    OP,
                    TopologyFailure::Defect {
                        why: "a face use of the shell names no face; the kernel makes a \
                            face's two face uses with the face and never unlinks one from \
                            it",
                    },
                )
                .with_status(SM_ERR_NULL_POINTER)
                .into_error()
            })?;
            if marks.is_marked(kernel, Entity::Face(face), mark) {
                continue;
            }
            marks.mark(kernel, Entity::Face(face), mark);
            let mate = brep.faceuse(faceuse.mate.ok_or_else(|| {
                Failure::new(
                    OP,
                    TopologyFailure::Defect {
                        why: "a face use of the shell has no mate; the kernel makes a face's \
                            two face uses as a mated pair",
                    },
                )
                .with_status(SM_ERR_NULL_POINTER)
                .into_error()
            })?)?;
            if mate.shell != Some(shell_id) {
                faces.push((brep_id, face));
            }
        }
        Ok::<_, SolidError>(faces)
    })?
}

/// Fire a sized ray at this shell's distinct boundary faces (`SmShell::RayFire`).
/// Native partial output writes survive an error in the returned attempt.
/// Missing geometry queries are explicit dependency errors.
pub fn ray_fire<O, W>(
    kernel: &mut Kernel,
    brep: &mut Brep,
    brep_id: crate::topology::BrepId,
    shell_id: ShellId,
    world: &W,
    input: ShellRayInput<O>,
) -> ShellRayAttempt<O>
where
    O: crate::geom::solution_array::SolutionObject + crate::intersect::point_class::ClassObject,
    W: ShellRayWorld<O>,
{
    ray_fire_inner(kernel, brep, brep_id, shell_id, None, world, input)
}

fn ray_fire_inner<O, W>(
    kernel: &mut Kernel,
    brep: &mut Brep,
    brep_id: crate::topology::BrepId,
    shell_id: ShellId,
    cached: Option<(&[crate::geom::object::FaceKey], &mut Option<Shape>)>,
    world: &W,
    input: ShellRayInput<O>,
) -> ShellRayAttempt<O>
where
    O: crate::geom::solution_array::SolutionObject + crate::intersect::point_class::ClassObject,
    W: ShellRayWorld<O>,
{
    use crate::geom::global_solver::{SolutionRequested, SolverOperation};
    use crate::intersect::point_class::PointClassType;
    use crate::intersect::topology_solver::p2::TopologySolveOptions;
    use crate::math::{BIG_DOUBLE, EFF_ZERO, EFF_ZERO_SQRT};
    use crate::nurbs::b_spline_curve::BSplineCurve;
    use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
    const OP: &str = "topology::shell::ray_fire";
    let mut state = input.state;
    let status = (|| {
        let radius = if let Some(radius) = input.sphere_bound {
            radius
        } else {
            shell_brep(brep, shell_id)?.ok_or_else(|| {
                Failure::new(
                    OP,
                    TopologyFailure::Defect {
                        why: "the shell the ray is fired at is in no region of the B-rep \
                            that stores it; the kernel makes a shell inside a region of \
                            its B-rep and deletes the shell when it leaves the region",
                    },
                )
                .with_status(SM_ERR_NULL_POINTER)
                .into_error()
            })?;
            // pBrep->CalculateBoundingBox(sBBox) (unit `query.brep`, default arguments)
            qbrep::calculate_bounding_box(kernel, &mut *brep, BoundingBoxOptions::default())?
                .sphere_bound()
                .radius
        };
        let end = input.start + input.direction * (3.01 * radius);
        let direction = (end - input.start)
            .unitize()
            // SmVector3d::Unitize returns SM_ERR_INVALID_INPUT.
            .map_err(|e| {
                Failure::new(OP, TopologyFailure::ZeroLengthVector)
                    .caused_by(e)
                    .into_error()
            })?;
        let owned_shape;
        let shape: &Shape = if let Some((faces, slot)) = cached {
            if slot.is_none() {
                *slot = Some(world.shell_ray_shape(kernel, (brep_id, &*brep), faces)?);
            }
            slot.as_ref()
                .ok_or_else(|| SolidError::invalid_input(OP, "missing prepared shell shape"))?
        } else {
            let faces = ray_faces(kernel, brep, brep_id, shell_id)?;
            owned_shape = world.shell_ray_shape(kernel, (brep_id, &*brep), &faces)?;
            &owned_shape
        };
        let vectors = [direction];
        let solutions = world.solve_shape_ray(
            &*kernel,
            brep,
            brep_id,
            shape,
            input.start,
            TopologySolveOptions {
                operation: SolverOperation::Rayfire,
                requested: SolutionRequested::All,
                tolerance_3d: input.zone_tolerance,
                best_answer_so_far_sq: BIG_DOUBLE,
                opt_vectors: &vectors,
            },
        )?;
        let mut iter = solutions.as_slice().iter();
        let Some(mut chosen) = iter.next() else {
            state.region = None;
            state
                .classification
                .set_class_object(PointClassType::Unknown, None);
            return Ok(());
        };
        let mut min_distance = chosen.start.solution_value;
        for candidate in iter {
            let distance = candidate.start.solution_value;
            if distance < min_distance - EFF_ZERO_SQRT {
                chosen = candidate;
                min_distance = distance;
            } else if distance - min_distance < EFF_ZERO_SQRT {
                if distance < min_distance {
                    min_distance = distance;
                }
                if candidate.num_variables < chosen.num_variables
                    || (candidate.num_variables == chosen.num_variables
                        && distance < chosen.start.solution_value)
                {
                    chosen = candidate;
                }
            }
        }
        let parameter = chosen.start.solution_value;
        if parameter < -EFF_ZERO {
            state.region = None;
            state
                .classification
                .set_class_object(PointClassType::Unknown, None);
        }
        let tolerance = EFF_ZERO * (1.0 + input.start.max_dimension());
        if parameter < tolerance {
            return Err(SolidError::topology(
                OP,
                TopologyFailure::HitAtRayStart {
                    distance: parameter,
                    tolerance,
                },
            ));
        }
        let object = chosen.objects.first().copied().flatten().ok_or_else(|| {
            Failure::new(
                OP,
                TopologyFailure::Defect {
                    why: "the nearest hit of the ray names no face; the ray solve is \
                        given the shell's faces as its objects and records the face of \
                        every hit it returns",
                },
            )
            .with_status(SM_ERR_NULL_POINTER)
            .into_error()
        })?;
        state.classification.load_from_intersection(
            input.zone_tolerance,
            object,
            &chosen.start,
            0,
            parameter,
        )?;
        let endpoint = input.start + direction * parameter;
        shell_brep(brep, shell_id)?.ok_or_else(|| {
            Failure::new(
                OP,
                TopologyFailure::Defect {
                    why: "the shell the ray hit is in no region of the B-rep that stores \
                        it; the kernel makes a shell inside a region of its B-rep and \
                        deletes the shell when it leaves the region",
                },
            )
            .with_status(SM_ERR_NULL_POINTER)
            .into_error()
        })?;
        let curve = BSplineCurve::create_line_segment(3, input.start, endpoint)?;
        let sector = world.shell_ray_sector(
            &*kernel,
            brep,
            ShellRaySector {
                brep: brep_id,
                curve: &curve,
                interval: curve.natural_interval(),
                orientation: OrientType::Opposite,
                classification: &state.classification,
            },
        );
        if let Some(region) = sector.region_update {
            state.region = region;
        }
        sector.status
    })();
    ShellRayAttempt { status, state }
}

/// A region resolved to its actual typed arena and B-rep identity.
/// The caller supplies the identity of that arena; detached regions retain no
/// owning B-rep even though their records still need storage.
#[derive(Clone, Copy, Debug)]
pub struct RegionRef<'a> {
    /// Arena containing the live region record.
    pub brep: &'a Brep,
    /// Identity of that B-rep in the caller's topology context.
    pub brep_id: crate::topology::BrepId,
    /// Actual region key in the arena.
    pub region_id: RegionId,
}

impl RegionRef<'_> {
    /// Resolve the native owner, including NULL for a detached region.
    ///
    /// # Errors
    /// A dangling region key.
    pub fn owning_brep(&self) -> Result<Option<crate::topology::BrepId>> {
        Ok(self
            .brep
            .region(self.region_id)?
            .get_brep(self.brep)
            .map(|_| self.brep_id))
    }

    /// The raw native void flag, including UNSURE (2).
    ///
    /// # Errors
    /// A dangling region key.
    pub fn void_state(&self) -> Result<i32> {
        Ok(self.brep.region(self.region_id)?.is_void())
    }

    /// Whether this is its owner's infinite region.
    ///
    /// # Errors
    /// A dangling region key.
    pub fn is_infinite(&self) -> Result<bool> {
        Ok(self
            .brep
            .region(self.region_id)?
            .is_infinite_region(self.brep, self.region_id))
    }
}

/// Borrowed resolution of opaque attribute object keys to live typed regions.
/// Implementations must preserve actual B-rep identity across arenas; this
/// interface stores no duplicate region flags and introduces no global registry.
pub trait RegionLookup {
    /// Resolve the actual region record for this object.
    ///
    /// # Errors
    /// An unknown object, wrong object class or dangling topology key.
    fn resolve_region(&self, object: crate::geom::attribute::ObjectKey) -> Result<RegionRef<'_>>;
}

// ---- SmShell::IsInnerShellOf ------------------------------------------------------------

/// `FALSE` of an `SmBoolean`.
pub use crate::error::SM_FALSE;
/// `TRUE` of an `SmBoolean`.
pub use crate::error::SM_TRUE;
/// `UNSURE` (`2`) of an `SmBoolean`.
pub use crate::error::SM_UNSURE;

/// The geometry behind the handles of [`is_inner_shell_of`]'s ray classification: the
/// ray line (`CacheObject::Other`) and the B-rep's edges, faces and vertices.
struct RayGeometry<'a> {
    b: &'a Brep,
    line: &'a crate::curve::curve::Curve,
    face_tol_caps: Vec<(crate::FaceId, f64)>,
}

impl crate::intersect::point_class::ClassGeometry<crate::topology::brep_cache::CacheObject>
    for RayGeometry<'_>
{
    fn curve(
        &self,
        o: crate::topology::brep_cache::CacheObject,
    ) -> Option<&crate::curve::curve::Curve> {
        use crate::topology::brep_cache::CacheObject;
        match o {
            CacheObject::Other(_) => Some(self.line),
            CacheObject::Edge(e) | CacheObject::Curve(e) => self.b.edge(e).ok()?.curve.as_ref(),
            _ => None,
        }
    }
    fn surface(
        &self,
        o: crate::topology::brep_cache::CacheObject,
    ) -> Option<&crate::surface::surface::Surface> {
        use crate::topology::brep_cache::CacheObject;
        match o {
            CacheObject::Face(f) | CacheObject::Surface(f) => self.b.face(f).ok()?.surface.as_ref(),
            _ => None,
        }
    }
    fn volume(
        &self,
        _o: crate::topology::brep_cache::CacheObject,
    ) -> Option<&crate::surface::volume::Volume> {
        None
    }
    fn point(&self, o: crate::topology::brep_cache::CacheObject) -> Option<crate::math::Point3> {
        match o {
            crate::topology::brep_cache::CacheObject::Vertex(v) => {
                Some(self.b.vertex(v).ok()?.point)
            }
            _ => None,
        }
    }
    fn classification_vertex_point(
        &self,
        vertex: crate::topology::brep_cache::CacheObject,
    ) -> Option<crate::math::Point3> {
        self.point(vertex)
    }
    fn topology_zone_tol_3d(
        &self,
        object: crate::topology::brep_cache::CacheObject,
    ) -> Option<f64> {
        use crate::topology::brep_cache::CacheObject;
        match object {
            CacheObject::Vertex(v) => Some(self.b.vertex(v).ok()?.tolerance),
            CacheObject::Edge(e) => Some(self.b.edge(e).ok()?.tolerance),
            CacheObject::Face(f) => {
                let t = self.b.face(f).ok()?.tolerance;
                Some(
                    self.face_tol_caps
                        .iter()
                        .find(|&&(id, _)| id == f)
                        .map_or(t, |&(_, cap)| t.min(cap)),
                )
            }
            _ => None,
        }
    }
    fn topology_entity(
        &self,
        object: crate::topology::brep_cache::CacheObject,
    ) -> Option<(&Brep, crate::error::EntityRef)> {
        use crate::error::EntityRef;
        use crate::topology::brep_cache::CacheObject;
        match object {
            CacheObject::Vertex(v) => Some((self.b, EntityRef::Vertex(v))),
            CacheObject::Edge(e) => Some((self.b, EntityRef::Edge(e))),
            CacheObject::Face(f) => Some((self.b, EntityRef::Face(f))),
            _ => None,
        }
    }
    fn topology_handle(
        &self,
        entity: crate::error::EntityRef,
    ) -> Option<crate::topology::brep_cache::CacheObject> {
        use crate::error::EntityRef;
        use crate::topology::brep_cache::CacheObject;
        match entity {
            EntityRef::Vertex(v) => Some(CacheObject::Vertex(v)),
            EntityRef::Edge(e) => Some(CacheObject::Edge(e)),
            EntityRef::Face(f) => Some(CacheObject::Face(f)),
            _ => None,
        }
    }
}

/// (Not upstream, #42971) What [`is_inner_shell_of`] works out of a whole B-rep, kept from one
/// question to the next: the search trees its rays walk, the length of a ray and whether the
/// outer shell asked last is closed. Upstream keeps the trees on the B-rep
/// (`SmSAGObject::CacheMakeOrValidate`). Good for one B-rep while its faces, edges and vertices
/// stay as they are; the order of a region's shells may change, and so may the UV trim curves,
/// which a solve makes where they are missing.
pub struct NestingRays {
    query: crate::query::brep::BrepQuery<'static>,
    size: Option<f64>,
    closed: Option<(ShellId, bool)>,
}

impl NestingRays {
    /// For the shells of `b`. The trees are built for the first ray.
    pub fn new(b: &Brep) -> Self {
        Self {
            query: crate::query::brep::BrepQuery::of_brep(b),
            size: None,
            closed: None,
        }
    }
}

/// `SmTopologySolver::BrepCurveSolve(pBrep, line, line.GetNaturalInterval(),
/// SM_SO_INTERSECT, SM_SR_ALL, tol, 0.0, NULL, solutions)` on the B-rep's own cache, which
/// `query` keeps.
fn ray_brep_solve(
    k: &Kernel,
    b: &mut Brep,
    query: &crate::query::brep::BrepQuery<'_>,
    line: &crate::curve::curve::Curve,
    tol: f64,
) -> Result<crate::geom::solution_array::SolutionArray<crate::topology::brep_cache::CacheObject>> {
    ray_brep_solve_counted(k, b, query, line, tol).map(|(solutions, _)| solutions)
}

/// The solutions of a ray and how many object pairs the solve's local solvers solved
/// (not upstream, #26758;
/// [`crate::intersect::topology_solver::p1::TopologySolver::brep_curve_solve_counted`]).
type RaySolve = (
    crate::geom::solution_array::SolutionArray<crate::topology::brep_cache::CacheObject>,
    u64,
);

/// [`ray_brep_solve`] with the solve's count of local solves (not upstream, #26758).
fn ray_brep_solve_counted(
    k: &Kernel,
    b: &mut Brep,
    query: &crate::query::brep::BrepQuery<'_>,
    line: &crate::curve::curve::Curve,
    tol: f64,
) -> Result<RaySolve> {
    use crate::geom::attribute::ObjectKey;
    use crate::geom::global_solver::{SolutionRequested, SolverOperation};
    use crate::geom::object::ObjectRef;
    use crate::intersect::topology_solver::p1::{CurveRef, TopologySolver};
    use crate::intersect::topology_solver::p2::TopologySolveOptions;
    use crate::topology::brep_cache::CacheObject;
    let cache = query.cache(k, b)?;
    let identity = query.effective_identity();
    let objects = crate::query::brep::LiveBrepObjects::new(b, &identity, Some(cache))?;
    TopologySolver::brep_curve_solve_counted(
        k,
        &objects,
        Some(CacheObject::Brep),
        CurveRef {
            curve: line,
            handle: CacheObject::Other(ObjectRef {
                type_code: crate::curve::line::Line::TYPE,
                key: ObjectKey(0),
            }),
        },
        &line.natural_interval(),
        TopologySolveOptions {
            operation: SolverOperation::Intersect,
            requested: SolutionRequested::All,
            tolerance_3d: tol,
            best_answer_so_far_sq: 0.0,
            opt_vectors: &[],
        },
    )
}

/// (Not upstream) Whether a ray of [`is_inner_shell_of`] has a crossing past its start that
/// is a limit root ([`crate::geom::solution_array::Solution::limit_root`]): one of two
/// crossings of a leaf whose certified pass stopped at its limit, the other perhaps
/// unreported, which would unbalance the ray's stack of shells. The start is the ray's
/// first solution, on the shell it leaves, where `start_kept` (a face use shell's face);
/// a wire or vertex shell's start (its wire edge or shell vertex) is removed before, and
/// every solution left is then a crossing.
fn limit_crossing<O>(
    solutions: &[crate::geom::solution_array::Solution<O>],
    start_kept: bool,
) -> bool {
    solutions
        .iter()
        .skip(usize::from(start_kept))
        .any(|s| s.limit_root)
}

/// Where a ray of [`is_inner_shell_of`] crosses a face between two shells.
struct RayFaceHit {
    t: f64,
    face: crate::FaceId,
    up_shell: Option<ShellId>,
    down_shell: Option<ShellId>,
    tolerance: f64,
}

impl RayFaceHit {
    /// Whether the two faces have no shell in common.
    fn disjoint(&self, other: &Self) -> bool {
        let shares = |x: Option<ShellId>, y: Option<ShellId>| x.is_some() && x == y;
        !(shares(self.up_shell, other.up_shell)
            || shares(self.up_shell, other.down_shell)
            || shares(self.down_shell, other.up_shell)
            || shares(self.down_shell, other.down_shell))
    }
}

/// (Not upstream, SolidCraft#39525) Whether `start`, a point of face `f`, stands on a sliver:
/// another face crosses the line through it along `direction` within
/// [`NEAR_START`](crate::topology::topology_traverser::NEAR_START) tolerances of `f`, on either
/// side. Two such faces may stand on the wrong side of each other, and a ray from between them
/// then counts one shell too many or too few. A line that cannot be solved is on none.
fn starts_on_sliver(
    k: &Kernel,
    b: &mut Brep,
    query: &crate::query::brep::BrepQuery<'_>,
    f: crate::FaceId,
    start: crate::math::Vec3,
    direction: crate::math::Vec3,
    tol: f64,
) -> Result<bool> {
    use crate::curve::curve::Curve;
    use crate::curve::line::{BoundedLineOptions, Line};
    use crate::topology::brep_cache::CacheObject;
    let reach = crate::topology::topology_traverser::NEAR_START * b.face(f)?.tolerance;
    let line = Curve::from(Line::bounded(
        start,
        direction,
        &crate::geom::extent1d::Extent1d::from_min_max(-reach, reach),
        &BoundedLineOptions {
            scale: 1.0,
            dim: 3,
            ..BoundedLineOptions::default()
        },
    ));
    let Checked::Value(crossings) = checked(ray_brep_solve(k, b, query, &line, tol))? else {
        return Ok(false);
    };
    Ok(crossings
        .as_slice()
        .iter()
        .filter_map(|s| s.objects.get(1).copied().flatten())
        .any(|o| matches!(o, CacheObject::Face(other) | CacheObject::Surface(other) if other != f)))
}

/// The faces among a ray's `solutions` that have another shell on each side.
fn ray_face_hits(
    b: &Brep,
    solutions: &[crate::geom::solution_array::Solution<crate::topology::brep_cache::CacheObject>],
) -> Result<Vec<RayFaceHit>> {
    use crate::topology::brep_cache::CacheObject;
    let mut hits: Vec<RayFaceHit> = Vec::new();
    for sol in solutions {
        let Some(CacheObject::Face(face) | CacheObject::Surface(face)) =
            sol.objects.get(1).copied().flatten()
        else {
            continue;
        };
        let face_rec = b.face(face)?;
        let Some(up) = face_rec.faceuse else {
            continue;
        };
        let up_rec = b.faceuse(up)?;
        let Some(down) = up_rec.mate else {
            continue;
        };
        let up_shell = up_rec.shell;
        let down_shell = b.faceuse(down)?.shell;
        if up_shell == down_shell {
            continue;
        }
        let t = sol.start.param(0)?;
        hits.push(RayFaceHit {
            t,
            face,
            up_shell,
            down_shell,
            tolerance: face_rec.tolerance,
        });
    }
    Ok(hits)
}

/// (Not upstream) The shells a ray leaves and enters, face by face, where it passes two walls
/// that lie on each other: solids that touch, as sewn from one file (#39035). The curve's
/// classification keeps one point for both walls, so one crossing would be lost and the solid
/// beyond would seem to hold the shell. `None` where the ray meets no such walls.
///
/// The order of two crossings at one place can't be read from their parameters, but a ray passes
/// from region to region: it starts in `region`, and each face it crosses next has that region on
/// its near side. Where not exactly one face does, the list is empty: the ray decides nothing.
/// A ray that starts on the face `own` may also start on a wall that lies on it. Of those, only
/// one with `region` on a side is ahead of the ray, as the wall of a cavity a solid stands
/// against; the others are behind it.
fn crossings_at_touching_walls(
    k: &Kernel,
    b: &Brep,
    hits: Vec<RayFaceHit>,
    own: Option<crate::FaceId>,
    region: Option<RegionId>,
    tol: f64,
) -> Result<Option<Vec<[Option<ShellId>; 2]>>> {
    let at_one_place = |x: &RayFaceHit, y: &RayFaceHit| {
        (y.t - x.t).abs() <= x.tolerance.max(y.tolerance).max(4.0 * tol)
    };
    let region_of = |s: Option<ShellId>| -> Result<Option<RegionId>> {
        s.map_or(Ok(None), |s| Ok(b.shell(s)?.region))
    };
    let mut starts_at_wall = false;
    let mut ahead = Vec::new();
    for hit in hits {
        if hit.t <= hit.tolerance.max(4.0 * tol) {
            let bounds =
                (region_of(hit.up_shell)? == region) != (region_of(hit.down_shell)? == region);
            if Some(hit.face) == own || !bounds {
                continue;
            }
            starts_at_wall = true;
        }
        ahead.push(hit);
    }
    let mut hits = ahead;
    hits.sort_by(|x, y| x.t.total_cmp(&y.t));
    let touch = starts_at_wall
        || hits.iter().enumerate().any(|(i, x)| {
            hits.iter()
                .skip(i + 1)
                .take_while(|y| at_one_place(x, y))
                .any(|y| x.face != y.face && x.disjoint(y))
        });
    if !touch {
        return Ok(None);
    }
    let mut now = region;
    let mut crossings = Vec::new();
    // Sorted along the ray, so the hits before `done` are all crossed, and only those at one place
    // with the first after it are looked at.
    let mut crossed = vec![false; hits.len()];
    let mut done = 0;
    while let Some(first) = hits.get(done) {
        if crossed.get(done).is_none_or(|&c| c) {
            done += 1;
            continue;
        }
        k.check_cancelled("is_inner_shell_of")?;
        let mut next = None;
        for (i, hit) in hits.iter().enumerate().skip(done) {
            if !at_one_place(first, hit) {
                break;
            }
            if crossed.get(i).is_none_or(|&c| c) {
                continue;
            }
            let (up, down) = (region_of(hit.up_shell)?, region_of(hit.down_shell)?);
            let (from, to, beyond) = if up == now {
                (hit.up_shell, hit.down_shell, down)
            } else {
                (hit.down_shell, hit.up_shell, up)
            };
            if (up == now) == (down == now) {
                continue; // not a wall of this region, or this region on both sides
            }
            if next.replace((i, [from, to], beyond)).is_some() {
                return Ok(Some(Vec::new()));
            }
        }
        let Some((i, crossing, beyond)) = next else {
            return Ok(Some(Vec::new()));
        };
        if let Some(c) = crossed.get_mut(i) {
            *c = true;
        }
        crossings.push(crossing);
        now = beyond;
    }
    Ok(Some(crossings))
}

/// Puts a crossing's shells on the stack of those not left again.
fn cross_shells(stack: &mut Vec<Option<ShellId>>, ordered: [Option<ShellId>; 2]) {
    for s in ordered {
        if stack.last().is_some_and(|last| *last == s) {
            // this is a balanced intersection - remove the last stack member
            stack.pop();
        } else {
            // this is an unbalanced intersection - add it to the stack
            stack.push(s);
        }
    }
}

/// The answer of [`is_inner_shell_of`] from the shells its ray crossed without coming back.
fn inner_by_stack(stack: &[Option<ShellId>], outer: Option<ShellId>) -> i32 {
    let inner = match (stack.first(), outer) {
        // an inner shell of the infinite region, which is what no outer shell asks for
        (None, outer) => outer.is_none(),
        (Some(_), None) => false,
        // the first shell left for good is the one round this one
        (Some(first), Some(outer)) => *first == Some(outer),
    };
    if inner {
        SM_TRUE
    } else {
        SM_FALSE
    }
}

/// When a ray crosses two faces of disjoint shells whose separation along the ray exceeds
/// both faces' individual tolerances (`gap > max(tol_a, tol_b)` and `> 4 * tol`, so neither
/// face's tolerance band reaches the other face) yet lies within the sum of their tolerances
/// (`gap <= (tol_a + tol_b) * (1 + 1e-6)`), returns per-face caps (`0.25 * gap`) for only
/// those qualifying faces so `CurveClassification` keeps both shell crossings distinct rather
/// than merging them into one and losing the outer crossing.
///
/// Gaps where either face's band reaches the other face (`<= max(tol_a, tol_b)`), same-shell
/// pairs, normal separations above the combined tolerances, and unrelated faces elsewhere on
/// the same ray keep their stored face tolerances unchanged.
fn thin_shell_face_tol_caps(
    b: &Brep,
    solutions: &[crate::geom::solution_array::Solution<crate::topology::brep_cache::CacheObject>],
    tol: f64,
) -> Result<Vec<(crate::FaceId, f64)>> {
    let hits = ray_face_hits(b, solutions)?;
    let min_resolved = 4.0 * tol;
    let mut caps: Vec<(crate::FaceId, f64)> = Vec::new();
    let mut record = |face: crate::FaceId, cap: f64| {
        if let Some((_, existing)) = caps.iter_mut().find(|&&mut (id, _)| id == face) {
            *existing = existing.min(cap);
        } else {
            caps.push((face, cap));
        }
    };
    for (i, a) in hits.iter().enumerate() {
        for b in hits.get(i + 1..).unwrap_or(&[]) {
            if a.face == b.face || !a.disjoint(b) {
                continue;
            }
            let gap = (b.t - a.t).abs();
            let lower = a.tolerance.max(b.tolerance).max(min_resolved);
            let upper = (a.tolerance + b.tolerance) * (1.0 + 1e-6);
            if gap > lower && gap <= upper {
                let cap = 0.25 * gap;
                record(a.face, cap);
                record(b.face, cap);
            }
        }
    }
    Ok(caps)
}

/// The outcome of a call whose status upstream ignores (see [`checked`]).
enum Checked<T> {
    /// It succeeded.
    Value(T),
    /// It failed, and that decides (fork 4038552, WR-497): upstream ignores the status.
    Decides,
}

/// The status-checked variant of an ignored upstream call: an `Err` decides, except
/// [`SolidError::Unported`] or a cancellation, which propagates.
fn checked<T>(r: Result<T>) -> Result<Checked<T>> {
    match r {
        Ok(v) => Ok(Checked::Value(v)),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(Checked::Decides),
    }
}

/// [`is_inner_shell_of`] with a typed three-valued result. `Unsure` is neither
/// true nor false; all query side effects, RNG use and errors are preserved.
///
/// # Errors
/// Those of [`is_inner_shell_of`].
pub fn is_inner_shell_of_tri(
    k: &mut Kernel,
    b: &mut Brep,
    id: ShellId,
    outer: Option<ShellId>,
) -> Result<crate::Tri> {
    crate::Tri::try_from(is_inner_shell_of(k, b, id, outer)?)
}

/// `SmShell::IsInnerShellOf(pOptOuterShell)`: whether shell `id` lies directly inside
/// `outer` (simple parent-child containment, not nested deeper), or with `outer`
/// `None` is an inner shell of the infinite region. `outer` must be a closed face-use
/// shell (`ClosureTraversal` of its first face use; else [`SM_FALSE`]). Rays are cast
/// from three sample points of each face use of the shell (along its normal), or from
/// a wire shell's first edge or a vertex shell's vertex in random directions
/// (ND-1), against the whole B-rep; the first ray whose crossings are
/// all simple face crossings decides, by the stack of shells it exits and enters. (Not
/// upstream) A ray with a crossing past its start that is a limit root decides nothing, and
/// the next sample is tried. (Not upstream, SolidCraft#39525) A face use's ray that starts close
/// to another face ([`starts_on_sliver`]) answers only where no other ray does, as in
/// [`crate::topology::topology_traverser::is_inner_shell`].
/// Returns [`SM_TRUE`], [`SM_FALSE`] or [`SM_UNSURE`] (no ray decided).
///
/// The random directions and the face samples' dithers come from one generator the call
/// makes from the kernel's seed ([`Kernel::seeded_rng`]); the face uses draw from it in
/// the shell's face-use order, each taking the next draws, so two face uses are not
/// sampled at the same relative places. So the rays, and with them the answer, are a
/// function of the B-rep, the two shells and the seed: the same call on the same body
/// gives the same answer whatever the kernel ran before.
///
/// Upstream ignores the statuses of the closure traversal, the bounding box, the
/// sample points, the ray solve, the classification insert and the crossing face's
/// evaluations. Here (fork 4038552, WR-497) it returns [`SM_UNSURE`] when the closure,
/// the box, the sample points or a crossing face's point or normal cannot be computed,
/// and goes on to the next ray when the ray cannot be solved or classified. A face
/// with no usable sampling iso line contributes no rays. The other faces may still decide.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; [`SolidError::InvalidInput`] where
/// upstream dereferences null (a wire shell without edge or edge curve, a vertex shell
/// without vertex, a crossing face without surface or face uses); the errors upstream
/// does not ignore; an [`SolidError::Unported`] or cancelled call propagates. None but a
/// cancelled call does once a ray that starts on a sliver has answered: that answer stands.
pub fn is_inner_shell_of(
    k: &mut Kernel,
    b: &mut Brep,
    id: ShellId,
    outer: Option<ShellId>,
) -> Result<i32> {
    let mut rays = NestingRays::new(b);
    is_inner_shell_of_kept(k, b, id, outer, &mut rays)
}

/// [`is_inner_shell_of`] for a caller that asks it of several shells of `b`: `rays` keeps what
/// it needs of the whole B-rep, so that is worked out once and not for every ray.
///
/// # Errors
///
/// Those of [`is_inner_shell_of`].
pub fn is_inner_shell_of_kept(
    k: &mut Kernel,
    b: &mut Brep,
    id: ShellId,
    outer: Option<ShellId>,
    rays: &mut NestingRays,
) -> Result<i32> {
    // the first answer of a ray that starts on a sliver
    let mut doubtful = None;
    let asked = is_inner_shell_of_holding(k, b, id, outer, rays, &mut doubtful);
    // a held answer stands where a later face's sample, ray or crossing fails: without the
    // sliver's rays put last it was the answer, and no later face was asked
    match (asked, doubtful) {
        (Ok(SM_UNSURE), Some(held)) => Ok(held),
        (Err(e), Some(held)) if !e.is_cancelled() => Ok(held),
        (asked, _) => asked,
    }
}

/// [`is_inner_shell_of`], with the answer of a ray that starts on a sliver left in `doubtful`.
#[allow(clippy::too_many_lines)] // one upstream routine
fn is_inner_shell_of_holding(
    k: &mut Kernel,
    b: &mut Brep,
    id: ShellId,
    outer: Option<ShellId>,
    rays: &mut NestingRays,
    doubtful: &mut Option<i32>,
) -> Result<i32> {
    use crate::curve::curve::Curve;
    use crate::curve::line::{BoundedLineOptions, Line};
    use crate::geom::extent1d::Extent1d;
    use crate::geom::solution_array::{ObjectKind, SolutionObject, SolutionType};
    use crate::intersect::curve_class::p1::CurveClassification;
    use crate::intersect::curve_class::p4::ClassificationInit;
    use crate::math::{Vec3, EFF_ZERO};
    use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
    use crate::nurbs::knots::Side;
    use crate::topology::brep_cache::CacheObject;
    const OP_ISO: &str = "topology::shell::is_inner_shell_of";
    let null = |reason: &'static str| SolidError::invalid_input(OP_ISO, reason);

    // check state - if given pOptOuterShell needs to be a Faceuse_TYPE shell that is
    // closed
    let kept = |outer| rays.closed.filter(|(shell, _)| *shell == outer);
    if let Some((_, is_closed)) = outer.and_then(kept) {
        if !is_closed {
            return Ok(SM_FALSE);
        }
    } else if let Some(outer) = outer {
        let mut is_closed = false;
        let outer_shell = b.shell(outer)?;
        if outer_shell.is_faceuse_shell() {
            let first = outer_shell.first_faceuse()?;
            // increment and lock any unlocked mark
            let lock = crate::geom::context::MarkLock::new(
                std::slice::from_mut(&mut k.context),
                0,
                ALL_MARKS,
            )?;
            let mut marks = Marks::default();
            let r = match first {
                Some(fu) => crate::topology::topology_traverser::closure_traversal(
                    k, b, &mut marks, fu, &lock, None,
                ),
                // a face-use shell that lists no face use: the caller's outer shell is empty
                None => Err(SolidError::topology(
                    OP_ISO,
                    TopologyFailure::ShellHasNoFaceUses,
                )),
            };
            let mut lock = lock;
            lock.release(std::slice::from_mut(&mut k.context))?;
            match checked(r)? {
                Checked::Value(c) => is_closed = c,
                Checked::Decides => return Ok(SM_UNSURE),
            }
        }
        rays.closed = Some((outer, is_closed));
        if !is_closed {
            return Ok(SM_FALSE);
        }
    }

    // get size based on Approx Brep bounding box
    let size = if let Some(size) = rays.size {
        size
    } else {
        let bbox = checked(qbrep::calculate_bounding_box(
            k,
            &mut *b,
            BoundingBoxOptions {
                approx: true,
                ..BoundingBoxOptions::default()
            },
        ))?;
        let mut bbox = match bbox {
            Checked::Value(x) => x,
            Checked::Decides => return Ok(SM_UNSURE),
        };
        bbox.expand_absolute(1.0);
        *rays.size.insert(2.0 * bbox.size().length())
    };
    let tol = EFF_ZERO * (1.0 + size);

    // search the faceuses of the shells for likely ray casts (those that hit only faces)
    let smp_cnt = 3u64;
    // this call's own draws, from the start of the seed's sequence: the face uses' sample
    // dithers in face-use order, or a wire or vertex shell's ray directions
    let mut rng = k.seeded_rng();
    let shell = b.shell(id)?.clone();
    let inner_vertex = shell.vertex(b)?;
    let inner_faceuses = shell.get_faceuses()?;
    let inner_wire_edges = wire_edges(k, b, id)?;
    let is_fu_shell = shell.is_faceuse_shell();
    let is_wire_shell = shell.is_wire_shell();
    let is_vertex_shell = shell.is_vertex_shell();

    let mut found_solution = false;
    let cnt = if is_fu_shell { inner_faceuses.len() } else { 1 };
    let mut smp_pv: Vec<Vec3> = Vec::new();
    let mut ii = 0;
    // (a held answer of a sliver's ray stops nothing: a later face's ray may decide)
    while ii < cnt && (!found_solution || doubtful.is_some()) {
        k.check_cancelled(OP_ISO)?;
        // sPV[0,2,4,...] = point to start ray for each SmpPoint,
        // sPV[1,3,5,...] = direction to run ray for each SmpPoint
        // the face the rays start on
        let mut source = None;
        if is_fu_shell {
            let fu = *inner_faceuses
                .get(ii)
                .ok_or_else(|| null("face use index"))?;
            let fu_rec = b.faceuse(fu)?;
            let (f, orientation) = (
                fu_rec.face.ok_or_else(|| null("face use without face"))?,
                fu_rec.orientation,
            );
            source = Some(f);
            // SmFaceuse::GetPointsInFace (which resets its outputs first; a failure
            // here leaves them empty)
            let r = crate::topology::face::p2::points_in_face_drawing(k, b, f, smp_cnt, &mut rng);
            if matches!(
                &r,
                Err(error) if error.failure().is_some_and(|failure| matches!(
                    failure.reason,
                    crate::error::Reason::Topology(TopologyFailure::NoIsoLineCrossesFace)
                ))
            ) {
                ii += 1;
                continue;
            }
            match checked(r)? {
                Checked::Value(points) => {
                    let mut pv = points.pv;
                    if orientation == OrientType::Opposite {
                        for n in pv.iter_mut().skip(1).step_by(2) {
                            *n = -*n;
                        }
                    }
                    smp_pv = pv;
                }
                Checked::Decides => return Ok(SM_UNSURE),
            }
        } else if is_wire_shell {
            let e = *inner_wire_edges
                .first()
                .ok_or_else(|| null("wire shell without edge"))?;
            let edge = b.edge(e)?;
            let ivl = edge.interval;
            let curve = edge
                .curve
                .clone()
                .ok_or_else(|| null("wire edge without curve"))?;
            for jj in 0..smp_cnt {
                // sample the curve and pick varying directions for the vector
                let point = match checked(
                    curve.evaluate_point(k, ivl.evaluate((jj + 1) as f64 / (smp_cnt + 1) as f64)),
                )? {
                    Checked::Value(p) => p,
                    Checked::Decides => return Ok(SM_UNSURE),
                };
                let mut dir = Vec3::new(
                    rng.next_signed_unit(),
                    rng.next_signed_unit(),
                    rng.next_signed_unit(),
                );
                dir = dir.unitize_or_z();
                smp_pv.push(point);
                smp_pv.push(dir);
            }
        } else if is_vertex_shell {
            let v = inner_vertex.ok_or_else(|| null("vertex shell without vertex"))?;
            let point = b.vertex(v)?.point;
            for _ in 0..smp_cnt {
                // pick varying directions for the vector
                let mut dir = Vec3::new(
                    rng.next_signed_unit(),
                    rng.next_signed_unit(),
                    rng.next_signed_unit(),
                );
                dir = dir.unitize_or_z();
                smp_pv.push(point);
                smp_pv.push(dir);
            }
        } else {
            break;
        }

        // for every sample point (a position and a direction vector)
        let mut jj = 0;
        while jj < smp_pv.len() {
            found_solution = true;
            let line_pnt = *smp_pv.get(jj).ok_or_else(|| null("sample point"))?;
            let line_vec = *smp_pv.get(jj + 1).ok_or_else(|| null("sample direction"))?;
            jj += 2;

            // build a ray line
            let line = Curve::from(Line::bounded(
                line_pnt,
                line_vec,
                &Extent1d::from_min_max(0.0, size),
                &BoundedLineOptions {
                    scale: 1.0,
                    dim: 3,
                    ..BoundedLineOptions::default()
                },
            ));

            // intersect line with Brep
            let mut solutions = match checked(ray_brep_solve(k, b, &rays.query, &line, tol))? {
                Checked::Value(s) => s,
                Checked::Decides => continue,
            };

            // keep things simple - only use classifications which have point
            // intersections with faces
            let mut kk = 0;
            // (not upstream) whether the ray's start, its first solution, is still the first
            let mut start_kept = true;
            while kk < solutions.len() {
                let sol = *solutions.get(kk).ok_or_else(|| null("solution index"))?;
                let object = sol.objects.get(1).copied().flatten();
                let is_kind = |kind: ObjectKind| object.is_some_and(|o| o.kind() == kind);

                // keep the first solution - but ignore (by removing from the solutions
                // array) any subseqent wireedge or vertexshell intersections
                let ignore = sol.solution_type == SolutionType::SingleValue
                    && match object {
                        Some(CacheObject::Edge(e)) => crate::topology::edge::is_wire(b, e)?,
                        Some(CacheObject::Vertex(v)) => {
                            crate::topology::vertex::is_shell_vertex(b, v)?
                                || crate::topology::vertex::is_wire_vertex(b, v)?
                        }
                        _ => false,
                    };
                if ignore {
                    start_kept &= kk != 0;
                    // remove this solution (upstream's `continue` then also steps past
                    // the solution that moves into its slot)
                    solutions.remove_at(kk, 1);
                    kk += 1;
                    continue;
                }

                // skip range solutions and intersections with anything but faces
                if sol.solution_type == SolutionType::RangeOfValues
                    || (kk == 0 && is_fu_shell && !is_kind(ObjectKind::Face))
                    || (kk == 0 && is_wire_shell && !is_kind(ObjectKind::Edge))
                    || (kk == 0 && is_vertex_shell && !is_kind(ObjectKind::Vertex))
                    || (kk > 0 && !is_kind(ObjectKind::Face))
                {
                    // skip this solution
                    found_solution = false;
                    break;
                }
                kk += 1;
            }

            // try again
            if !found_solution {
                continue;
            }
            // (not upstream) a limit root past the start: the ray decides nothing, and the
            // next sample is tried
            if limit_crossing(solutions.as_slice(), start_kept) {
                found_solution = false;
                continue;
            }

            // (not upstream) walls that lie on each other: the classification would keep one.
            // Such a ray answers also from a sliver: its crossings fit from region to region,
            // which they don't where one is missed or counted twice.
            let crossings = if k.caches.touching_as_upstream {
                None
            } else {
                let hits = ray_face_hits(b, solutions.as_slice())?;
                crossings_at_touching_walls(k, b, hits, source, b.shell(id)?.region, tol)?
            };
            if let Some(crossings) = crossings {
                if crossings.is_empty() {
                    found_solution = false;
                    continue;
                }
                let mut stack = Vec::new();
                for crossing in crossings {
                    cross_shells(&mut stack, crossing);
                }
                return Ok(inner_by_stack(&stack, outer));
            }

            // load solution into a CurveClassification
            let line_handle = CacheObject::Other(crate::geom::object::ObjectRef {
                type_code: Line::TYPE,
                key: crate::geom::attribute::ObjectKey(0),
            });
            let mut curve_class = CurveClassification::with_curve(
                k,
                &ClassificationInit {
                    curve: Some(line_handle),
                    interval: line.natural_interval(),
                    uv_curve: None,
                    src_zone_tol_3d: crate::geom::tol::zone_tol3d(k, tol),
                    opt_data_size: 0,
                    is_curve_owned: false,
                    is_curve_current: true,
                    surface1: None,
                    surface2: None,
                    uv_curve2: None,
                    ti: None,
                },
            )?;
            {
                let face_tol_caps = thin_shell_face_tol_caps(b, solutions.as_slice(), tol)?;
                let geometry = RayGeometry {
                    b,
                    line: &line,
                    face_tol_caps,
                };
                let r = curve_class.insert_topology_intersections(
                    k,
                    &geometry,
                    solutions.as_slice(),
                    0,
                );
                if matches!(checked(r)?, Checked::Decides) {
                    continue;
                }
            }

            // classify by the unbalanced ray/shell crossings: none when the CurveClassification
            // has only one interval, as the ray then moved into the infinite region and sailed
            // on out into space
            let mut shell_stack: Vec<Option<ShellId>> = Vec::new();

            // for every classification but the first - it starts on the current faceuse
            for i in 1..curve_class.size() {
                let interval = curve_class.at(i)?;

                // get the face intersection point
                let face = match interval.start.face_object() {
                    Some(CacheObject::Face(f) | CacheObject::Surface(f)) => Some(f),
                    _ => None,
                };
                let uv = interval.start.uv_param();
                let Some(face) = face else {
                    // pFace->GetUpwardFaceuse() on NULL
                    return Err(null("crossing without face"));
                };
                let up = b
                    .face(face)?
                    .faceuse
                    .ok_or_else(|| null("face without face use"))?;
                let down = b
                    .faceuse(up)?
                    .mate
                    .ok_or_else(|| null("face use without mate"))?;
                let up_shell = b.faceuse(up)?.shell;
                let down_shell = b.faceuse(down)?.shell;

                // skip faces which are interior to a single shell
                if up_shell == down_shell {
                    continue;
                }

                // Evaluate the pFace->Surface
                let surface = b
                    .face(face)?
                    .surface
                    .as_ref()
                    .ok_or_else(|| null("crossing face without surface"))?;
                let pv0 = checked(surface.evaluate_point(k, uv))?;
                if matches!(pv0, Checked::Decides) {
                    return Ok(SM_UNSURE);
                }
                let normal = match checked(surface.evaluate_normal(k, uv, Side::Left, Side::Left))?
                {
                    Checked::Value(n) => n,
                    Checked::Decides => return Ok(SM_UNSURE),
                };

                // figure out which shell is being exited and which shell is being
                // entered
                let ordered = if normal.dot(line_vec) < 0.0 {
                    [up_shell, down_shell]
                } else {
                    [down_shell, up_shell]
                };

                cross_shells(&mut shell_stack, ordered);
            }

            let answer = inner_by_stack(&shell_stack, outer);
            if let Some(f) = source {
                if starts_on_sliver(k, b, &rays.query, f, line_pnt, line_vec, tol)? {
                    *doubtful = doubtful.or(Some(answer));
                    found_solution = false;
                    continue;
                }
            }
            return Ok(answer);
        }
        ii += 1;
    }

    // arrive here when no candidate ray produced a simple set of intersections, but for those
    // that start on a sliver
    Ok(SM_UNSURE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::topology::Faceuse;

    /// The super module's `ray_brep_solve_counted` on a new cache of `b`.
    fn ray_brep_solve_counted(
        k: &Kernel,
        b: &mut Brep,
        line: &crate::curve::curve::Curve,
        tol: f64,
    ) -> Result<RaySolve> {
        let query = crate::query::brep::BrepQuery::of_brep(b);
        super::ray_brep_solve_counted(k, b, &query, line, tol)
    }

    /// The super module's `ray_brep_solve` on a new cache of `b`.
    fn ray_brep_solve(
        k: &Kernel,
        b: &mut Brep,
        line: &crate::curve::curve::Curve,
        tol: f64,
    ) -> Result<crate::geom::solution_array::SolutionArray<crate::topology::brep_cache::CacheObject>>
    {
        ray_brep_solve_counted(k, b, line, tol).map(|(solutions, _)| solutions)
    }

    /// #42971: a block with three hollows (a box, a ball and a box with a loose box in it),
    /// every pair of its shells asked both ways and against the infinite region. One
    /// `NestingRays` for all questions answers each as new ones for each question do, also after
    /// a region's shells are listed in another order, and the trees are those of the first ray.
    #[test]
    fn kept_nesting_rays_answer_as_new_ones() {
        use crate::boolean::api_brep::{boolean_difference, boolean_union};
        use crate::math::Point3;
        use crate::primitive::api_primitives::{create_box, create_sphere};
        for size in [30.0, 100.0, 400.0] {
            let mut k = Kernel::default();
            let at = |x: f64, y: f64, z: f64| Point3::new(x, y, z) * (size / 10.0);
            let cube = |k: &mut Kernel, p, d: f64| {
                let d = d * size / 10.0;
                create_box(k, p, d, d, d).unwrap()
            };
            let mut b = cube(&mut k, Point3::ZERO, 10.0);
            let hollow = cube(&mut k, at(1.0, 1.0, 1.0), 2.0);
            b = boolean_difference(&mut k, b, hollow).unwrap();
            let ball = create_sphere(&mut k, at(7.0, 7.0, 7.0), 0.15 * size).unwrap();
            b = boolean_difference(&mut k, b, ball).unwrap();
            let room = cube(&mut k, at(5.0, 1.0, 1.0), 3.0);
            b = boolean_difference(&mut k, b, room).unwrap();
            let loose = cube(&mut k, at(6.0, 2.0, 2.0), 1.0);
            b = boolean_union(&mut k, b, loose).unwrap();

            let shells = crate::topology::brep::p1::shells(&mut k, &b, None).unwrap();
            assert!(shells.len() >= 5, "{} shells", shells.len());
            let mut rays = NestingRays::new(&b);
            let (mut inside, mut trees) = (0, None);
            for round in 0..2 {
                for &s in &shells {
                    for outer in std::iter::once(None).chain(shells.iter().copied().map(Some)) {
                        if outer == Some(s) {
                            continue;
                        }
                        let new = is_inner_shell_of(&mut k, &mut b, s, outer).unwrap();
                        let kept =
                            is_inner_shell_of_kept(&mut k, &mut b, s, outer, &mut rays).unwrap();
                        assert_eq!(kept, new, "size {size}, shell {s:?} in {outer:?}");
                        inside += u32::from(outer.is_some() && new == SM_TRUE);
                    }
                }
                let now = std::ptr::from_ref(rays.query.cache(&k, &b).unwrap());
                assert_eq!(*trees.get_or_insert(now), now, "round {round}");
                for r in crate::topology::brep::p1::regions(&b, None).unwrap() {
                    b.region_mut(r).unwrap().shells.reverse();
                }
            }
            assert!(inside >= 8, "{inside} answers inside");
        }
    }

    /// A ray of `is_inner_shell_of` decides nothing when a crossing past its start is a
    /// limit root. Its start is the first solution where it is kept (a face use shell's
    /// face); where it was removed (a wire or vertex shell's wire edge or shell vertex), the
    /// first solution is already a crossing. A limit root at the start, or crossings that
    /// are no limit root (whatever their contact), leave the ray to decide as upstream does.
    #[test]
    fn a_limit_root_past_the_start_stops_the_ray() {
        use crate::geom::solution_array::{Contact, Solution};
        let sols =
            |roots: &[(bool, Contact)]| -> Vec<Solution<crate::topology::brep_cache::CacheObject>> {
                roots
                    .iter()
                    .map(|&(limit_root, contact)| Solution {
                        contact,
                        limit_root,
                        ..Solution::default()
                    })
                    .collect()
            };
        let (limit, plain) = (true, false);
        let kept = true;
        assert!(!limit_crossing(
            &sols(&[
                (limit, Contact::Undecided),
                (plain, Contact::Undecided),
                (plain, Contact::Crossing),
            ]),
            kept
        ));
        assert!(!limit_crossing(&sols(&[(limit, Contact::Undecided)]), kept));
        assert!(!limit_crossing(&sols(&[]), kept));
        assert!(!limit_crossing(&sols(&[]), !kept));
        assert!(limit_crossing(
            &sols(&[(plain, Contact::Crossing), (limit, Contact::Undecided)]),
            kept
        ));
        assert!(limit_crossing(
            &sols(&[(limit, Contact::Undecided), (limit, Contact::Undecided)]),
            kept
        ));
        // the start removed: the first solution is a crossing, and counts
        assert!(limit_crossing(&sols(&[(limit, Contact::Undecided)]), !kept));
        assert!(limit_crossing(
            &sols(&[(limit, Contact::Undecided), (plain, Contact::Crossing)]),
            !kept
        ));
        assert!(!limit_crossing(
            &sols(&[(plain, Contact::Crossing), (plain, Contact::Undecided)]),
            !kept
        ));
    }

    #[test]
    fn thin_shell_face_tol_cap_separates_disjoint_shells_only() {
        use crate::geom::solution_array::{Solution, SolutionEnd};
        use crate::intersect::point_class::ClassGeometry;
        use crate::topology::brep_cache::CacheObject;
        use crate::topology::Face;

        let mut brep = Brep::new();
        let make_shell = |b: &mut Brep| {
            b.add_shell_record(Shell {
                shell_type: ShellType::Faceuse,
                ..Shell::default()
            })
            .unwrap()
        };
        let (s_in, s_void, s_out, s_inf, s_far, s_far_mate) = (
            make_shell(&mut brep),
            make_shell(&mut brep),
            make_shell(&mut brep),
            make_shell(&mut brep),
            make_shell(&mut brep),
            make_shell(&mut brep),
        );
        let make_face = |b: &mut Brep, s1: ShellId, s2: ShellId, tolerance: f64| {
            let mut face_rec = Face::new(s1);
            face_rec.tolerance = tolerance;
            let f = b.add_face_record(face_rec).unwrap();
            let fu1 = b
                .add_faceuse_record(Faceuse {
                    face: Some(f),
                    shell: Some(s1),
                    ..Faceuse::default()
                })
                .unwrap();
            let fu2 = b
                .add_faceuse_record(Faceuse {
                    face: Some(f),
                    shell: Some(s2),
                    mate: Some(fu1),
                    ..Faceuse::default()
                })
                .unwrap();
            b.faceuse_mut(fu1).unwrap().mate = Some(fu2);
            b.face_mut(f).unwrap().faceuse = Some(fu1);
            f
        };
        let f_in = make_face(&mut brep, s_in, s_void, 1e-5);
        let f_in2 = make_face(&mut brep, s_in, s_void, 1e-5);
        let f_out = make_face(&mut brep, s_out, s_inf, 1e-5);
        let f_far = make_face(&mut brep, s_far, s_far_mate, 1e-3);
        let sol = |t: f64, f: crate::FaceId| {
            let mut s = Solution::<CacheObject>::default();
            s.objects[1] = Some(CacheObject::Face(f));
            let mut pt = SolutionEnd::default();
            pt.parameters[0] = t;
            s.start = pt;
            s
        };
        let cap_for = |caps: &[(crate::FaceId, f64)], f: crate::FaceId| {
            caps.iter().find(|&&(id, _)| id == f).map(|&(_, c)| c)
        };
        let ray_tol = 1.4e-7;
        // Distinct shells separated by 2e-5 (above max(tol_a, tol_b) = 1e-5 and at most
        // tol_a + tol_b = 2e-5): only the two qualifying faces are capped at 5e-6; an
        // unrelated tolerant face elsewhere on the same ray keeps its stored tolerance.
        let caps = thin_shell_face_tol_caps(
            &brep,
            &[sol(0.0, f_in), sol(2e-5, f_out), sol(10.0, f_far)],
            ray_tol,
        )
        .unwrap();
        assert_eq!(cap_for(&caps, f_in), Some(5e-6));
        assert_eq!(cap_for(&caps, f_out), Some(5e-6));
        assert_eq!(cap_for(&caps, f_far), None);
        let line = crate::curve::curve::Curve::from(crate::curve::line::Line::infinite(
            Point3::ZERO,
            Vec3::X,
            3,
            false,
        ));
        let geom = RayGeometry {
            b: &brep,
            line: &line,
            face_tol_caps: caps,
        };
        assert_eq!(
            geom.topology_zone_tol_3d(CacheObject::Face(f_in)),
            Some(5e-6)
        );
        assert_eq!(
            geom.topology_zone_tol_3d(CacheObject::Face(f_out)),
            Some(5e-6)
        );
        assert_eq!(
            geom.topology_zone_tol_3d(CacheObject::Face(f_far)),
            Some(1e-3)
        );
        // Gap below one face tolerance (5e-6 <= max(1e-5, 1e-5)): untouched.
        assert!(
            thin_shell_face_tol_caps(&brep, &[sol(0.0, f_in), sol(5e-6, f_out)], ray_tol)
                .unwrap()
                .is_empty()
        );
        // Gap equal to one face tolerance (1e-5 <= max(1e-5, 1e-5)): untouched.
        assert!(
            thin_shell_face_tol_caps(&brep, &[sol(0.0, f_in), sol(1e-5, f_out)], ray_tol)
                .unwrap()
                .is_empty()
        );
        // Same shell (two faces sharing s_in/s_void): untouched.
        assert!(
            thin_shell_face_tol_caps(&brep, &[sol(0.0, f_in), sol(2e-5, f_in2)], ray_tol)
                .unwrap()
                .is_empty()
        );
        // Coincident shells (<= 4 * ray_tol): untouched.
        assert!(
            thin_shell_face_tol_caps(&brep, &[sol(0.0, f_in), sol(2e-7, f_out)], ray_tol)
                .unwrap()
                .is_empty()
        );
        // Well-separated shells (> sum of face tolerances): untouched.
        assert!(
            thin_shell_face_tol_caps(&brep, &[sol(0.0, f_in), sol(1e-3, f_out)], ray_tol)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn region_order_rotates_the_circular_head_without_moving_other_links() {
        let mut brep = Brep::new();
        let ids = [
            ShellType::Wire,
            ShellType::Unknown,
            ShellType::Faceuse,
            ShellType::Vertex,
        ]
        .into_iter()
        .map(|shell_type| {
            brep.add_shell_record(Shell {
                shell_type,
                ..Shell::default()
            })
            .unwrap()
        })
        .collect::<Vec<_>>();
        let region = brep
            .add_region_record(Region {
                shells: ids.clone(),
                ..Region::default()
            })
            .unwrap();
        order_region_shells(&mut Kernel::default(), &mut brep, region).unwrap();
        assert_eq!(
            brep.region(region).unwrap().shells,
            vec![ids[2], ids[3], ids[0], ids[1]]
        );
    }

    #[test]
    fn mated_shells_keep_first_seen_order_when_a_shell_reappears() {
        let mut brep = Brep::new();
        let source = brep.add_shell_record(Shell::default()).unwrap();
        let a = brep.add_shell_record(Shell::default()).unwrap();
        let b = brep.add_shell_record(Shell::default()).unwrap();
        let mut sources = Vec::new();
        for target in [b, a, b] {
            let mate = brep
                .add_faceuse_record(Faceuse {
                    shell: Some(target),
                    ..Faceuse::default()
                })
                .unwrap();
            sources.push(
                brep.add_faceuse_record(Faceuse {
                    shell: Some(source),
                    mate: Some(mate),
                    ..Faceuse::default()
                })
                .unwrap(),
            );
        }
        let shell = brep.shell_mut(source).unwrap();
        shell.shell_type = ShellType::Faceuse;
        shell.members = ShellMembers::Faceuses(sources);
        assert_eq!(
            brep.shell(source)
                .unwrap()
                .mated_shells(&mut Kernel::default(), &brep)
                .unwrap(),
            vec![b, a]
        );
        assert!(brep
            .shell(source)
            .unwrap()
            .is_closed(&brep, source)
            .unwrap());
    }

    #[test]
    fn changing_shell_type_preserves_the_list_head_and_members() {
        let members = vec![FaceuseId::from_index(2), FaceuseId::from_index(0)];
        let mut shell = Shell {
            shell_type: ShellType::Faceuse,
            members: ShellMembers::Faceuses(members.clone()),
            ..Shell::default()
        };
        shell.set_shell_type(16999);
        assert!(shell.get_faceuses().unwrap().is_empty());
        shell.set_shell_type(16022);
        assert_eq!(shell.get_faceuses().unwrap(), members);
    }

    #[test]
    fn move_faceuse_removes_then_post_inserts_and_relinks_siblings() {
        let mut brep = Brep::new();
        let from = brep.add_shell_record(Shell::default()).unwrap();
        let to = brep.add_shell_record(Shell::default()).unwrap();
        let mut ids = Vec::new();
        for shell in [from, from, to] {
            ids.push(
                brep.add_faceuse_record(Faceuse {
                    shell: Some(shell),
                    ..Faceuse::default()
                })
                .unwrap(),
            );
        }
        let (a, b, c) = (ids[0], ids[1], ids[2]);
        for (shell, list) in [(from, vec![a, b]), (to, vec![c])] {
            let s = brep.shell_mut(shell).unwrap();
            s.shell_type = ShellType::Faceuse;
            s.members = ShellMembers::Faceuses(list);
        }
        // the head moves: the source list keeps its order, the recipient gains a tail
        move_faceuse(&mut brep, a, to).unwrap();
        assert_eq!(brep.shell(from).unwrap().get_faceuses().unwrap(), vec![b]);
        assert_eq!(brep.shell(to).unwrap().get_faceuses().unwrap(), vec![c, a]);
        assert_eq!(brep.faceuse(a).unwrap().shell, Some(to));
        assert_eq!(faceuse_sibling_links(&brep, a).unwrap(), (Some(c), Some(c)));
        assert_eq!(faceuse_sibling_links(&brep, b).unwrap(), (Some(b), Some(b)));
        // the last member leaves a NULL head
        move_faceuse(&mut brep, b, to).unwrap();
        assert_eq!(brep.shell(from).unwrap().members, ShellMembers::Empty);
        assert_eq!(
            brep.shell(to).unwrap().get_faceuses().unwrap(),
            vec![c, a, b]
        );
        // a face use missing from its shell's list is an inconsistent B-rep
        brep.faceuse_mut(c).unwrap().shell = Some(from);
        assert!(move_faceuse(&mut brep, c, to).is_err());
    }

    #[test]
    fn single_member_remove_and_post_insert() {
        let mut brep = Brep::new();
        let s = brep.add_shell_record(Shell::default()).unwrap();
        let t = brep.add_shell_record(Shell::default()).unwrap();
        let mut ids = Vec::new();
        for _ in 0..3 {
            ids.push(
                brep.add_faceuse_record(Faceuse {
                    shell: Some(s),
                    ..Faceuse::default()
                })
                .unwrap(),
            );
        }
        let (a, b, c) = (ids[0], ids[1], ids[2]);
        {
            let sh = brep.shell_mut(s).unwrap();
            sh.shell_type = ShellType::Faceuse;
            sh.members = ShellMembers::Faceuses(vec![a, b, c]);
        }
        assert_eq!(shell_list_size(&brep, s).unwrap(), 3);
        // removing the head moves it to the next member and closes the ring
        shell_remove_faceuse(&mut brep, s, a).unwrap();
        assert_eq!(brep.shell(s).unwrap().get_faceuses().unwrap(), vec![b, c]);
        assert_eq!(brep.faceuse(a).unwrap().shell, None);
        assert_eq!(faceuse_sibling_links(&brep, a).unwrap(), (None, None));
        assert_eq!(faceuse_sibling_links(&brep, b).unwrap(), (Some(c), Some(c)));
        // Remove of a member that is not in the list is upstream's SM_ERR status
        let e = shell_remove_faceuse(&mut brep, s, a).unwrap_err();
        assert!(e.upstream_status().is_some());
        // PostInsert into an empty shell makes its head; the type is not touched
        shell_post_insert_faceuse(&mut brep, t, a).unwrap();
        assert_eq!(
            brep.shell(t).unwrap().members,
            ShellMembers::Faceuses(vec![a])
        );
        assert_eq!(brep.shell(t).unwrap().shell_type, ShellType::Unknown);
        assert_eq!(brep.faceuse(a).unwrap().shell, Some(t));
        assert_eq!(faceuse_sibling_links(&brep, a).unwrap(), (Some(a), Some(a)));
        // a member still listed elsewhere is refused
        assert!(shell_post_insert_faceuse(&mut brep, t, b).is_err());
        // the last member leaves a NULL head
        shell_remove_faceuse(&mut brep, s, b).unwrap();
        shell_remove_faceuse(&mut brep, s, c).unwrap();
        assert_eq!(brep.shell(s).unwrap().members, ShellMembers::Empty);
        assert_eq!(shell_list_size(&brep, s).unwrap(), 0);
    }

    #[test]
    fn region_post_insert_appends_and_owns() {
        let mut brep = Brep::new();
        let r = brep.add_region_record(Region::default()).unwrap();
        let q = brep.add_region_record(Region::default()).unwrap();
        let s1 = brep.add_shell_record(Shell::default()).unwrap();
        let s2 = brep.add_shell_record(Shell::default()).unwrap();
        region_post_insert_shell(&mut brep, r, s1).unwrap();
        region_post_insert_shell(&mut brep, r, s2).unwrap();
        assert_eq!(brep.region(r).unwrap().shells, vec![s1, s2]);
        assert_eq!(brep.shell(s2).unwrap().region, Some(r));
        // listed twice, or still in another region's list: refused
        assert!(region_post_insert_shell(&mut brep, r, s1).is_err());
        assert!(region_post_insert_shell(&mut brep, q, s1).is_err());
        region_remove_shell(&mut brep, r, s1).unwrap();
        region_post_insert_shell(&mut brep, q, s1).unwrap();
        assert_eq!(brep.region(r).unwrap().shells, vec![s2]);
        assert_eq!(brep.region(q).unwrap().shells, vec![s1]);
    }

    /// `IsInnerShellOf`'s ray (`ray_brep_solve`) along a face of a hollow box: the
    /// overlap on the cavity's floor is classified on the live B-rep, where it was
    /// "unported: `SmFace::CurveOnClassify`" (tangency-labs/solidcraft#15895, STEP solids
    /// with voids).
    #[test]
    fn ray_along_a_cavity_floor_classifies_its_overlap() {
        use crate::boolean::api_brep::boolean_difference;
        use crate::curve::curve::Curve;
        use crate::curve::line::{BoundedLineOptions, Line};
        use crate::geom::attribute::{AttributeStore, ObjectKey};
        use crate::geom::extent1d::Extent1d;
        use crate::geom::solution_array::SolutionType;
        use crate::mass::integrator::properties::{brep_volume, PropertyAttributes};
        use crate::math::{Point3, Vec3};
        use crate::primitive::api_primitives::create_box;
        use crate::query::api_queries::{edge_bounding_box, face_bounding_box};
        use crate::topology::brep::p1;
        use crate::topology::brep_cache::CacheObject;

        let mut k = Kernel::default();
        let outer = create_box(&mut k, Point3::ZERO, 20.0, 20.0, 20.0).unwrap();
        let cavity = create_box(&mut k, Point3::new(5.0, 5.0, 5.0), 10.0, 10.0, 10.0).unwrap();
        let mut b = boolean_difference(&mut k, outer, cavity).unwrap();
        assert_eq!(p1::faces(&b, None).unwrap().len(), 12);
        assert_eq!(p1::edges(&b, None).unwrap().len(), 24);
        assert_eq!(p1::vertices(&b, None).unwrap().len(), 16);
        assert_eq!(p1::regions(&b, None).unwrap().len(), 3);
        assert_eq!(p1::shells(&mut k, &b, None).unwrap().len(), 4);
        let store = AttributeStore::default();
        let key_of = |_: crate::EntityRef| ObjectKey(0);
        let attributes = PropertyAttributes {
            store: &store,
            key_of: &key_of,
        };
        let volume = brep_volume(&k, &mut b, 1e-9, &attributes).unwrap();
        assert!((volume - 7000.0).abs() < 1e-6, "volume {volume}");

        // from x = -1 along +x in the floor's plane z = 5, through the cavity's middle
        let line = Curve::from(Line::bounded(
            Point3::new(-1.0, 10.0, 5.0),
            Vec3::new(1.0, 0.0, 0.0),
            &Extent1d::from_min_max(0.0, 22.0),
            &BoundedLineOptions {
                scale: 1.0,
                dim: 3,
                ..BoundedLineOptions::default()
            },
        ));
        let solutions = ray_brep_solve(&k, &mut b, &line, 1e-6).unwrap();
        let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
        let ranges: Vec<_> = solutions
            .as_slice()
            .iter()
            .filter(|s| s.solution_type == SolutionType::RangeOfValues)
            .collect();
        assert_eq!(ranges.len(), 1, "{solutions:?}");
        let range = ranges[0];
        // x from 5 to 15, on the cavity's floor
        assert!(near(range.start.param(0).unwrap(), 6.0), "{range:?}");
        assert!(near(range.end.param(0).unwrap(), 16.0), "{range:?}");
        let Some(CacheObject::Face(floor)) = range.objects[1] else {
            panic!("the range names no face: {range:?}");
        };
        let floor_box = face_bounding_box(&k, &b, floor, true).unwrap();
        assert!(near(floor_box.min.z, 5.0) && near(floor_box.max.z, 5.0));
        assert!(near(floor_box.min.x, 5.0) && near(floor_box.max.x, 15.0));
        // the single crossings: the outer box's walls x = 0 and x = 20 at t = 1 and 21,
        // and at t = 6 and 16 the cavity's walls x = 5 and x = 15 and their edges on
        // the floor, where the ray enters and leaves the floor
        assert_eq!(solutions.len(), 7, "{solutions:?}");
        let mut crossings: Vec<(f64, &str)> = Vec::new();
        for s in solutions.as_slice() {
            if s.solution_type == SolutionType::RangeOfValues {
                continue;
            }
            assert_eq!(s.solution_type, SolutionType::SingleValue, "{s:?}");
            let t = s.start.param(0).unwrap();
            let (kind, extent) = match s.objects[1] {
                Some(CacheObject::Face(f)) => ("face", face_bounding_box(&k, &b, f, true).unwrap()),
                Some(CacheObject::Edge(e)) => ("edge", edge_bounding_box(&k, &b, e, true).unwrap()),
                _ => panic!("a crossing names no face or edge: {s:?}"),
            };
            // each lies in the plane x = t - 1 the ray crosses there
            assert!(
                near(extent.min.x, t - 1.0) && near(extent.max.x, t - 1.0),
                "{s:?}"
            );
            if kind == "edge" {
                assert!(near(extent.min.z, 5.0) && near(extent.max.z, 5.0), "{s:?}");
            }
            crossings.push((t, kind));
        }
        crossings.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(b.1)));
        assert_eq!(
            crossings,
            [
                (1.0, "face"),
                (6.0, "edge"),
                (6.0, "face"),
                (16.0, "edge"),
                (16.0, "face"),
                (21.0, "face")
            ]
        );
    }

    #[test]
    fn shell_ray_at_start_reports_distance_and_tolerance() {
        use crate::intersect::point_class::PointClassification;
        use crate::math::{Point3, Vec3, EFF_ZERO};
        use crate::primitive::api_primitives::create_box;
        use crate::query::brep::BrepQuery;
        use crate::topology::brep_cache::CacheObject;
        use crate::topology::BrepId;

        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let region = b
            .regions
            .iter()
            .find(|&(id, r)| !r.is_infinite_region(&b, id))
            .map(|(id, _)| id)
            .unwrap();
        let shell = b.region(region).unwrap().shells[0];
        let query = BrepQuery::of_brep(&b);
        let tol = b.tolerance();
        // The x = 0 face is met at t = 0; the opposite face is at t = 10.
        // max_dimension((0, 5, 5)) = 5, hence the refusal tolerance is 6 * EFF_ZERO.
        let attempt = ray_fire(
            &mut k,
            &mut b,
            BrepId::from_index(0),
            shell,
            &query,
            ShellRayInput {
                start: Point3::new(0.0, 5.0, 5.0),
                direction: Vec3::new(1.0, 0.0, 0.0),
                zone_tolerance: tol,
                sphere_bound: Some(20.0),
                state: ShellRayState {
                    region: None,
                    classification: PointClassification::<CacheObject>::new(tol),
                },
            },
        );
        let error = attempt.status.unwrap_err();
        match error.topology_failure() {
            Some(TopologyFailure::HitAtRayStart {
                distance,
                tolerance,
            }) => {
                assert!(distance.abs() < EFF_ZERO, "{error}");
                assert_eq!(*tolerance, 6.0 * EFF_ZERO);
            }
            other => panic!("expected HitAtRayStart with its measurements, got {other:?}"),
        }
    }

    #[test]
    fn shell_ray_target_culls_outside_points_and_reuses_shape() {
        use crate::intersect::point_class::PointClassification;
        use crate::math::{Point3, Vec3};
        use crate::primitive::api_primitives::create_box;
        use crate::query::brep::BrepQuery;
        use crate::topology::brep_cache::CacheObject;
        use crate::topology::BrepId;

        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let solid_region = b
            .regions
            .iter()
            .find(|&(id, r)| !r.is_infinite_region(&b, id))
            .map(|(id, _)| id)
            .unwrap();
        let inner_shell = b.region(solid_region).unwrap().shells[0];
        let mut target =
            ShellRayTarget::new(&mut k, &mut b, BrepId::from_index(0), inner_shell).unwrap();

        // Point outside the [0, 10]^3 box is culled without building the Shape.
        assert!(!target.may_contain(Point3::new(25.0, 5.0, 5.0), 1e-4));
        assert!(target.shape.is_none());

        // Point inside passes the box check and lazily builds Shape once across repeated rays.
        let inside = Point3::new(5.0, 5.0, 5.0);
        assert!(target.may_contain(inside, 1e-4));
        let query = BrepQuery::of_brep(&b);
        let dir = Vec3::new(1.0, 1.0, 1.0).unitize().unwrap();
        let tol = b.tolerance();
        for p in [inside, Point3::new(2.0, 3.0, 4.0)] {
            let attempt = target.ray_fire(
                &mut k,
                &mut b,
                &query,
                ShellRayInput {
                    start: p,
                    direction: dir,
                    zone_tolerance: tol,
                    sphere_bound: Some(20.0),
                    state: ShellRayState {
                        region: None,
                        classification: PointClassification::<CacheObject>::new(tol),
                    },
                },
            );
            attempt.status.unwrap();
            assert_eq!(attempt.state.region, Some(solid_region));
            assert!(target.shape.is_some());
        }
    }

    #[test]
    fn shell_ray_target_expands_bbox_for_fitted_procedural_sweep_face() {
        use crate::math::{Point3, Vec3};
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::primitive::api_primitives::create_box;
        use crate::surface::procedural_sweep::{ProceduralSweep, ScrewMotion};
        use crate::surface::surface::Surface;
        use crate::topology::BrepId;

        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let solid_region = b
            .regions
            .iter()
            .find(|&(id, r)| !r.is_infinite_region(&b, id))
            .map(|(id, _)| id)
            .unwrap();
        let inner_shell = b.region(solid_region).unwrap().shells[0];

        // Attach a `ProceduralSweep` definition with a positive certified bound to a B-spline
        // face of the box so its net box alone would be narrower than the true swept wall.
        let face_id = b
            .shell(inner_shell)
            .unwrap()
            .get_faceuses()
            .unwrap()
            .into_iter()
            .find_map(|fu| b.faceuse(fu).ok().and_then(|u| u.face))
            .unwrap();
        let bare = Surface::from(
            BSplineSurface::create_bilinear_surface(
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(10.0, 0.0, 0.0),
                Vec3::new(0.0, 10.0, 0.0),
                Vec3::new(10.0, 10.0, 0.0),
            )
            .unwrap(),
        );
        let line = BSplineCurve::create_line_segment(
            3,
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(10.0, 0.0, 1.0),
        )
        .unwrap();
        let motion = ScrewMotion::new(Vec3::ZERO, Vec3::Z, 1.5, None).unwrap();
        let sweep =
            ProceduralSweep::create(&line, motion, &[0.0, 0.5, 1.0], &[0.25, 0.25]).unwrap();
        let bound = sweep.bound();
        assert!(
            bound > 1e-4,
            "expected non-trivial sweep bound, got {bound}"
        );
        let mut swept = bare;
        swept.set_sweep_definition(sweep);
        let eval_copy = swept.clone_for_evaluation().unwrap();
        b.face_mut(face_id).unwrap().surface = Some(swept);

        let target =
            ShellRayTarget::new(&mut k, &mut b, BrepId::from_index(0), inner_shell).unwrap();
        // A point outside `[0, 10]^3` but within `bound` must NOT be culled; a point well beyond
        // `bound` is still culled.
        assert!(target.may_contain(Point3::new(10.0 + 0.5 * bound, 5.0, 5.0), 1e-6));
        assert!(!target.may_contain(Point3::new(10.0 + bound + 5.0, 5.0, 5.0), 1e-6));

        // When the fitted surface drops its definition (evaluation copy), culling is disabled.
        b.face_mut(face_id).unwrap().surface = Some(eval_copy);
        let target_copy =
            ShellRayTarget::new(&mut k, &mut b, BrepId::from_index(0), inner_shell).unwrap();
        assert!(target_copy.bbox.is_none());
        assert!(target_copy.may_contain(Point3::new(1000.0, 5.0, 5.0), 1e-6));
    }

    #[test]
    fn move_faceuses_to_shell_validates_all_sources_before_editing() {
        use crate::topology::Faceuse;

        let mut b = Brep::new();
        let src = b.add_shell_record(Shell::default()).unwrap();
        let dst = b.add_shell_record(Shell::default()).unwrap();

        let fu_keep = b
            .add_faceuse_record(Faceuse {
                shell: Some(src),
                ..Faceuse::default()
            })
            .unwrap();
        let fu_u = b
            .add_faceuse_record(Faceuse {
                shell: Some(src),
                ..Faceuse::default()
            })
            .unwrap();
        let fu_v = b
            .add_faceuse_record(Faceuse {
                shell: Some(src),
                ..Faceuse::default()
            })
            .unwrap();
        // `src` lists `fu_keep` and `fu_u`, but NOT `fu_v` (even though `fu_v.shell == Some(src)`).
        b.shell_mut(src).unwrap().members = ShellMembers::Faceuses(vec![fu_keep, fu_u]);

        assert!(move_faceuses_to_shell(&mut b, &[fu_u, fu_v], dst).is_err());
        // `src` must still list both `fu_keep` and `fu_u`, and `dst` must still be empty.
        assert_eq!(
            b.shell(src).unwrap().members,
            ShellMembers::Faceuses(vec![fu_keep, fu_u])
        );
        assert_eq!(b.shell(dst).unwrap().members, ShellMembers::Empty);
        assert_eq!(b.faceuse(fu_u).unwrap().shell, Some(src));

        // Moving just `fu_u` while `src` also retains `fu_keep` succeeds.
        move_faceuses_to_shell(&mut b, &[fu_u], dst).unwrap();
        assert_eq!(
            b.shell(src).unwrap().members,
            ShellMembers::Faceuses(vec![fu_keep])
        );
        assert_eq!(
            b.shell(dst).unwrap().members,
            ShellMembers::Faceuses(vec![fu_u])
        );
        assert_eq!(b.faceuse(fu_u).unwrap().shell, Some(dst));
    }

    // ---- #26758: rays of the inner-shell test on a body with many cavities ---------------

    use crate::intersect::topology_solver::p2::tests::without_segment_cull;
    use crate::math::{Point3, Vec3};

    /// The side of the cube [`cavity_grid_body`] cuts.
    const GRID_SIDE: f64 = 30.0;

    /// The corners of the 2 mm cube cavities of [`cavity_grid_body`]: a 3 x 3 x 3 grid
    /// at 10 mm spacing, centred in the cells of the 30 mm cube.
    fn grid_cavities() -> Vec<Point3> {
        let at = |n: u8| 4.0 + 10.0 * f64::from(n);
        let mut corners = Vec::new();
        for i in 0..3_u8 {
            for j in 0..3_u8 {
                for l in 0..3_u8 {
                    corners.push(Point3::new(at(i), at(j), at(l)));
                }
            }
        }
        corners
    }

    /// A 30 mm cube with 27 sealed 2 mm cube cavities: the shape of #26758 (a solid with
    /// many closed cavities), 168 faces in 28 shells.
    fn cavity_grid_body(k: &mut Kernel) -> Brep {
        use crate::boolean::api_brep::boolean;
        use crate::geom::a_object::BooleanOperation;
        use crate::primitive::api_primitives::create_box;
        let mut body = create_box(k, Point3::ZERO, GRID_SIDE, GRID_SIDE, GRID_SIDE).unwrap();
        for corner in grid_cavities() {
            let cavity = create_box(k, corner, 2.0, 2.0, 2.0).unwrap();
            body = boolean(k, body, cavity, BooleanOperation::Difference)
                .unwrap()
                .result;
        }
        body
    }

    /// The parameters at which the segment from `start` along the unit `direction` for
    /// `length` crosses the faces of the cube at `corner` with side `side`, by clipping
    /// it against the cube's slabs. Each crossing is asserted to be at least `clear`
    /// from every edge of the cube, so it is one face's, not an edge's.
    fn cube_crossings(ray: (Point3, Vec3, f64), corner: Point3, side: f64, clear: f64) -> Vec<f64> {
        let (start, direction, length) = ray;
        let axes = [
            (start.x, direction.x, corner.x),
            (start.y, direction.y, corner.y),
            (start.z, direction.z, corner.z),
        ];
        let (mut enter, mut leave) = (f64::NEG_INFINITY, f64::INFINITY);
        for (s, d, c) in axes {
            let (a, b) = ((c - s) / d, (c + side - s) / d);
            enter = enter.max(a.min(b));
            leave = leave.min(a.max(b));
        }
        let mut crossings = Vec::new();
        if enter < leave {
            for t in [enter, leave] {
                if (0.0..=length).contains(&t) {
                    let p = start + t * direction;
                    let inside = [(p.x, corner.x), (p.y, corner.y), (p.z, corner.z)]
                        .iter()
                        .filter(|(v, c)| *v > c + clear && *v < c + side - clear)
                        .count();
                    assert_eq!(inside, 2, "the crossing at {t} is near an edge of the cube");
                    crossings.push(t);
                }
            }
        }
        crossings
    }

    /// A ray as [`is_inner_shell_of`] fires one: from the first cavity's centre, oblique
    /// to every axis, twice the body's diagonal long.
    fn oblique_ray() -> (Point3, Vec3, f64) {
        let direction = Vec3::new(1.0, 0.43, 0.71);
        (
            Point3::new(5.0, 5.0, 5.0),
            direction / direction.length(),
            2.0 * GRID_SIDE * 3.0_f64.sqrt(),
        )
    }

    fn ray_line((start, direction, length): (Point3, Vec3, f64)) -> crate::curve::curve::Curve {
        use crate::curve::line::{BoundedLineOptions, Line};
        use crate::geom::extent1d::Extent1d;
        crate::curve::curve::Curve::from(Line::bounded(
            start,
            direction,
            &Extent1d::from_min_max(0.0, length),
            &BoundedLineOptions {
                scale: 1.0,
                dim: 3,
                ..BoundedLineOptions::default()
            },
        ))
    }

    /// The ray's solutions and its count of local solves, on a new cache of `b`.
    fn solve_ray(k: &Kernel, b: &mut Brep, ray: (Point3, Vec3, f64)) -> RaySolve {
        ray_brep_solve_counted(k, b, &ray_line(ray), 1e-6).unwrap()
    }

    /// A review case on #26759: a face whose box is made from its edges but which leaves
    /// that box. The box's bottom face is given a spline linear in both directions with two
    /// spans each, its edges the box's at z = 0 and its inner corner pulled to (5, 5, -5): a
    /// pyramid under the face that no edge holds, so the face's box is flat at z = 0. Such a
    /// face is not one whose box holds it (`face_box_holds_surface`), so the B-rep cache's
    /// surface tree is built not exact, and the segment cull keeps every face of it; the
    /// planes of the box alone leave the tree exact.
    #[test]
    fn a_spline_face_off_its_edge_box_is_kept_by_the_segment_cull() {
        use crate::intersect::topology_solver::p2::face_box_holds_surface;
        use crate::nurbs::b_spline_curve::KnotType;
        use crate::nurbs::b_spline_surface::{
            BSplineSurface, BSplineSurfaceForm, CanonicalSurfaceData,
        };
        use crate::primitive::api_primitives::create_box;
        use crate::surface::surface::Surface;
        use crate::topology::brep_cache::{make_brep_cache, CacheObject, CacheSource};
        use crate::topology::loopuse::notify_ref;

        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let keys = |o: CacheObject| crate::topology::brep::p2::caller_cache_key(&notify_ref, o);
        let exact = |k: &Kernel, b: &Brep| {
            make_brep_cache(k, CacheSource::Brep(b), &keys)
                .unwrap()
                .surface_tree()
                .unwrap()
                .surface_boxes_exact()
        };
        let faces = crate::topology::brep::faces(&b, None).unwrap();
        for &f in &faces {
            let surface = b.face(f).unwrap().surface.as_ref().unwrap();
            assert!(face_box_holds_surface(surface), "a plane of the box");
        }
        assert!(exact(&k, &b), "a box of planes");

        let bottom = faces
            .into_iter()
            .find(|&f| {
                let fb =
                    crate::query::face::p1::calculate_bounding_box(&k, &mut b, f, false).unwrap();
                fb.max().z.abs() < 1e-3
            })
            .unwrap();
        let mut points = Vec::new();
        for i in 0..3u8 {
            for j in 0..3u8 {
                let z = if i == 1 && j == 1 { -5.0 } else { 0.0 };
                points.push(Point3::new(5.0 * f64::from(i), 5.0 * f64::from(j), z));
            }
        }
        let pyramid = Surface::from(
            BSplineSurface::create_canonical(&CanonicalSurfaceData {
                u_degree: 1,
                v_degree: 1,
                control_points: &points,
                form: BSplineSurfaceForm::Unspecified,
                u_multiplicities: &[2, 1, 2],
                v_multiplicities: &[2, 1, 2],
                u_knots: &[0.0, 5.0, 10.0],
                v_knots: &[0.0, 5.0, 10.0],
                knot_type: KnotType::Unspecified,
                weights: None,
                uv_domain: None,
            })
            .unwrap(),
        );
        assert!(!face_box_holds_surface(&pyramid), "a spline of two spans");
        b.face_mut(bottom).unwrap().surface = Some(pyramid);
        assert!(!exact(&k, &b), "a box with a spline face");
    }

    /// A review question on #26759: a face whose net is fitted to a procedural
    /// definition (a swept wall, `bound` above the cull's reach) has a cache box around
    /// its net, not around the definition. The local curve/face solve evaluates such a
    /// surface on its net too (`Surface::certified_net`; the certified line solve refuses
    /// a fitted net and keeps the guesses on it), so every answer lies on the net, inside
    /// the box: rays passing within `bound` of the net but beyond the reach, and rays
    /// crossing it, give the same solutions with the segment cull as without it.
    #[test]
    fn a_fitted_procedural_face_keeps_every_answer_of_the_box_cull() {
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::primitive::api_primitives::create_box;
        use crate::surface::procedural_sweep::{ProceduralSweep, ScrewMotion};
        use crate::surface::surface::Surface;

        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        // the bottom face, z = 0, given a bilinear net with a swept definition kept on it
        let bottom = crate::topology::brep::faces(&b, None)
            .unwrap()
            .into_iter()
            .find(|&f| {
                let fb =
                    crate::query::face::p1::calculate_bounding_box(&k, &mut b, f, false).unwrap();
                fb.max().z.abs() < 1e-3
            })
            .unwrap();
        let mut swept = Surface::from(
            BSplineSurface::create_bilinear_surface(
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(10.0, 0.0, 0.0),
                Vec3::new(0.0, 10.0, 0.0),
                Vec3::new(10.0, 10.0, 0.0),
            )
            .unwrap(),
        );
        let line = BSplineCurve::create_line_segment(
            3,
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(10.0, 0.0, 1.0),
        )
        .unwrap();
        let motion = ScrewMotion::new(Vec3::ZERO, Vec3::Z, 1.5, None).unwrap();
        let sweep =
            ProceduralSweep::create(&line, motion, &[0.0, 0.5, 1.0], &[0.25, 0.25]).unwrap();
        let bound = sweep.bound();
        assert!(bound > 1e-4, "{bound}");
        swept.set_sweep_definition(sweep);
        assert!(swept.net_is_fitted());
        b.face_mut(bottom).unwrap().surface = Some(swept);

        let unit = |v: Vec3| v / v.length();
        let rays = [
            // past the face's corner (10, 10, 0), half the bound out where it crosses z = 0:
            // its box holds the face's box, the segment stays beyond the cull's reach
            (
                Point3::new(4.0, 16.0 + bound, -1.0),
                unit(Vec3::new(12.0 + bound, -12.0 - bound, 2.0)),
                2.0 * (12.0 + bound) * 1.5,
            ),
            // the same past the corner (0, 0, 0), under the face
            (
                Point3::new(-6.0 - bound, 6.0, -1.0),
                unit(Vec3::new(12.0 + bound, -12.0 - bound, 2.0)),
                2.0 * (12.0 + bound) * 1.5,
            ),
            // through the face, oblique
            (
                Point3::new(3.0, 4.0, -5.0),
                unit(Vec3::new(0.2, 0.1, 1.0)),
                30.0,
            ),
            // through the face, straight up
            (Point3::new(5.0, 5.0, -5.0), Vec3::new(0.0, 0.0, 1.0), 30.0),
        ];
        let mut counts = Vec::new();
        for ray in rays {
            let (solutions, culled) = solve_ray(&k, &mut b, ray);
            let (before, boxes_only) = without_segment_cull(|| solve_ray(&k, &mut b, ray));
            assert_eq!(solutions.as_slice(), before.as_slice(), "{ray:?}");
            counts.push((culled, boxes_only));
        }
        // the rays past the corners reach the cull: the box cull solves the 10 faces, edges
        // and vertices round each corner; the segment cull skips the edges and vertices but
        // keeps the 3 faces, as this B-rep holds a fitted face, whose solve may leave the box
        // of its net. The rays through the face solve it either way.
        assert_eq!(counts, [(3, 10), (3, 10), (1, 1), (1, 1)]);
    }

    /// A review case on #26759, through the solver: lines through a corner of a box from
    /// far away (base points 1e9 to 1e13 mm out), each over a short stretch round the
    /// corner. Their computed ends round by up to about 1e-3 mm, more than the cull's
    /// reach, so without the ends' rounding enclosure in the slack the segment between the
    /// rounded ends can pass the corner beyond the reach and the cull drops what the box
    /// cull finds: 20 of these 160 lines lost an answer that way (for example the line
    /// along (7, 3, 8) from 1e11 mm out, over 1 ± 2^-26, found nothing). With the
    /// enclosure, every line gives the box cull's solutions.
    #[test]
    fn far_lines_through_a_corner_keep_every_answer_of_the_box_cull() {
        use crate::curve::line::{BoundedLineOptions, Line};
        use crate::geom::extent1d::Extent1d;
        use crate::primitive::api_primitives::create_box;
        let mut k = Kernel::default();
        // the box x 0..10, y -10..0, z -10..0: a line through (0, 0, 0) along a direction
        // with every component positive meets it at that corner alone
        let mut b = create_box(&mut k, Point3::new(0.0, -10.0, -10.0), 10.0, 10.0, 10.0).unwrap();
        // `point + s * scale * unit(vector)`, the scale `|vector|`: the parameter of
        // `Line::infinite(point, vector)`, which is the corner at s = 1
        let line = |vector: Vec3, h: f64| {
            crate::curve::curve::Curve::from(Line::bounded(
                Point3::new(-vector.x, -vector.y, -vector.z),
                vector,
                &Extent1d::from_min_max(1.0 - h, 1.0 + h),
                &BoundedLineOptions {
                    scale: vector.length(),
                    dim: 3,
                    ..BoundedLineOptions::default()
                },
            ))
        };
        let directions = [
            (6.0, 8.0, 5.0),
            (3.0, 7.0, 2.0),
            (9.0, 1.0, 4.0),
            (5.0, 5.0, 3.0),
            (7.0, 3.0, 8.0),
            (1.0, 9.0, 6.0),
            (2.0, 3.0, 9.0),
            (8.0, 6.0, 1.0),
        ];
        let mut found = 0;
        for (x, y, z) in directions {
            for far in [1e9, 1e10, 1e11, 1e12, 1e13] {
                for n in [20u64, 24, 26, 30] {
                    let h = f64::from_bits((1023 - n) << 52); // 2^-n
                    let line = line(Vec3::new(x * far, y * far, z * far), h);
                    let (solutions, _) = ray_brep_solve_counted(&k, &mut b, &line, 1e-6).unwrap();
                    let (before, _) = without_segment_cull(|| {
                        ray_brep_solve_counted(&k, &mut b, &line, 1e-6).unwrap()
                    });
                    assert_eq!(
                        solutions.as_slice(),
                        before.as_slice(),
                        "{x} {y} {z} {far} {h}"
                    );
                    found += solutions.as_slice().len();
                }
            }
        }
        assert!(found > 0, "no line found the corner");
        // the example above: found by the box cull, and kept
        let example = line(
            Vec3::new(7e11, 3e11, 8e11),
            f64::from_bits((1023 - 26) << 52),
        );
        let (solutions, _) = ray_brep_solve_counted(&k, &mut b, &example, 1e-6).unwrap();
        assert_eq!(solutions.as_slice().len(), 1);
    }

    /// The root cause of #26758, counted. An oblique ray's one box spans nearly the
    /// whole body, so the box cull alone keeps nearly every vertex, edge and face for an
    /// exact solve; the segment cull keeps only those near the ray. The solutions are
    /// the same either way and are the crossings the cubes' slabs give.
    #[test]
    fn an_oblique_ray_solves_only_the_objects_near_it() {
        let mut k = Kernel::default();
        let mut b = cavity_grid_body(&mut k);
        assert_eq!(crate::topology::brep::faces(&b, None).unwrap().len(), 168);
        let ray = oblique_ray();
        let (solutions, culled) = solve_ray(&k, &mut b, ray);
        let (before, boxes_only) = without_segment_cull(|| solve_ray(&k, &mut b, ray));
        assert_eq!(solutions.as_slice(), before.as_slice());

        let mut expected = cube_crossings(ray, Point3::ZERO, GRID_SIDE, 0.1);
        for corner in grid_cavities() {
            expected.extend(cube_crossings(ray, corner, 2.0, 0.1));
        }
        expected.sort_by(f64::total_cmp);
        let mut found: Vec<f64> = solutions
            .as_slice()
            .iter()
            .map(|s| s.start.parameters[0])
            .collect();
        found.sort_by(f64::total_cmp);
        assert_eq!(found.len(), expected.len(), "{found:?} vs {expected:?}");
        for (f, e) in found.iter().zip(&expected) {
            assert!((f - e).abs() < 1e-6, "{found:?} vs {expected:?}");
        }
        // the box cull alone solves 492 of the body's 560 vertices, edges and faces for
        // this ray; the segment cull, the two faces it crosses
        assert!(
            boxes_only > 400,
            "{boxes_only} local solves with the box cull alone"
        );
        assert!(
            culled <= 10,
            "{culled} local solves for {} crossings",
            expected.len()
        );
    }

    /// The cull's own cost, counted: a B-rep cache's tree holds each vertex, edge curve
    /// and face surface grown by its own tolerance, so the cull reads no object
    /// tolerance there. Before this, it looked up the tolerance of every object the box
    /// cull kept (an owner search each), and on a 27-cavity mesh sphere that cost as
    /// much as the solves it saved. The cull must still keep only the objects near the
    /// ray, and give the box cull's solutions.
    #[test]
    fn a_ray_against_a_brep_cache_looks_up_no_object_tolerance() {
        use crate::intersect::topology_solver::p2::tests::TOLERANCE_LOOKUPS;
        let mut k = Kernel::default();
        let mut b = cavity_grid_body(&mut k);
        let ray = oblique_ray();
        TOLERANCE_LOOKUPS.with(|c| c.set(0));
        let (solutions, culled) = solve_ray(&k, &mut b, ray);
        let lookups = TOLERANCE_LOOKUPS.with(std::cell::Cell::get);
        let (before, _) = without_segment_cull(|| solve_ray(&k, &mut b, ray));
        assert_eq!(solutions.as_slice(), before.as_slice());
        assert!(culled <= 10, "{culled} local solves");
        assert_eq!(lookups, 0, "{lookups} object tolerances looked up");
    }

    /// The cull keeps every answer at the boundaries where one could be lost: rays
    /// through a corner and an edge of the cube and of a cavity, along an edge, lying in
    /// a face, ending on a face or just short of it, and oblique rays from every cavity.
    /// Each gives exactly the solutions of the box cull alone, which solves every object
    /// whose box meets the ray's.
    #[test]
    fn the_segment_cull_keeps_every_answer_of_the_box_cull() {
        let mut k = Kernel::default();
        let mut b = cavity_grid_body(&mut k);
        let unit = |v: Vec3| v / v.length();
        let diagonal = unit(Vec3::new(1.0, 1.0, 1.0));
        let mut rays = vec![
            // through the cube's corners and a cavity's corners (the main diagonal)
            (Point3::new(-5.0, -5.0, -5.0), diagonal, 60.0),
            // through a cavity's edge, oblique in the plane z = 5
            (
                Point3::new(-1.0, -1.0, 5.0),
                unit(Vec3::new(1.0, 1.0, 0.0)),
                50.0,
            ),
            // along an edge of the cube
            (Point3::new(-5.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), 40.0),
            // lying in a cavity's face, along it
            (Point3::new(-5.0, 4.0, 5.0), Vec3::new(1.0, 0.0, 0.0), 40.0),
            // lying in the cube's top face, oblique
            (
                Point3::new(-2.0, 3.0, 30.0),
                unit(Vec3::new(1.0, 0.7, 0.0)),
                40.0,
            ),
            // ending on a cavity's face, and 1e-7 short of it
            (Point3::new(0.0, 5.0, 5.0), Vec3::new(1.0, 0.0, 0.0), 4.0),
            (
                Point3::new(0.0, 5.0, 5.0),
                Vec3::new(1.0, 0.0, 0.0),
                4.0 - 1e-7,
            ),
            // starting outside the cube, oblique, missing it
            (
                Point3::new(-10.0, 40.0, 0.0),
                unit(Vec3::new(1.0, 0.2, 0.9)),
                50.0,
            ),
        ];
        // as the inner-shell test fires them: from each cavity, oblique
        for (i, corner) in grid_cavities().into_iter().enumerate() {
            let f = f64::from(u8::try_from(i).unwrap());
            let direction = unit(Vec3::new(1.0, 0.31 + 0.02 * f, -0.67 + 0.05 * f));
            rays.push((
                corner + Vec3::new(1.0, 1.0, 1.0),
                direction,
                2.0 * GRID_SIDE * 3.0_f64.sqrt(),
            ));
        }
        let (mut culled, mut boxes_only) = (0, 0);
        for ray in rays {
            let (with_cull, n) = solve_ray(&k, &mut b, ray);
            let (before, m) = without_segment_cull(|| solve_ray(&k, &mut b, ray));
            assert_eq!(with_cull.as_slice(), before.as_slice(), "ray {ray:?}");
            assert!(n <= m, "ray {ray:?}: {n} local solves, {m} before");
            culled += n;
            boxes_only += m;
        }
        // 164 local solves for the 35 rays, 3707 with the box cull alone
        assert!(
            culled * 10 < boxes_only,
            "{culled} local solves, {boxes_only} before"
        );
    }
}
