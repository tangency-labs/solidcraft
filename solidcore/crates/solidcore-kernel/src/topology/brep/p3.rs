//! `SmBrep` construction and copying, face and edge removal, wire edges, the
//! orientation of trimmed surfaces and the NURBS conversion of plan unit
//! `topology.brep_p3`.
//!
//! Upstream: `source/SMLib/src/SmBrep.cpp`, `source/SMLib/inc/SmBrep.h`,
//! `source/SM_API/src/SmApiQueries.cpp`.
//!
//! | Rust                            | Upstream                                         |
//! |---------------------------------|--------------------------------------------------|
//! | [`new_brep`]                    | `SmBrep::SmBrep(double, double, SmContext*)`     |
//! | `new_brep_for_caller` (crate)   | the same constructor under a reserved caller identity |
//! | [`copy_brep`]                   | `SmBrep::SmBrep(const SmBrep&, SmCopyBrepMap*, SmCopyBrepMap*, SmBoolean, SmBoolean)` |
//! | [`api_brep_copy`]               | `SmApiBrepCopy`                                  |
//! | [`brep_copy`]                   | `SmApiBrepCopy` for a caller without notification state (the B-rep's own naming) |
//! | [`copy_vertices`], [`copy_vertices_with_context`], [`CopySource`] | `SmBrep::CopyVertices`                           |
//! | [`delete_face`], [`DeleteFaceOptions`] | `SmBrep::DeleteFace`                      |
//! | [`remove_slit_loops_where_solids_touch`] | not upstream: the fork's `SmBrep::RemoveSlitLoopsWhereSolidsTouch` (issue #746) |
//! | [`split_disconnected_shells`]  | not upstream: the fork's `SmBrep::SplitDisconnectedShells` (issue #746); its parts regrouped by nesting (below) |
//! | [`make_wire_edge`]              | `SmBrep::MakeWireEdge`                           |
//! | [`make_wire_edge_vertex`]       | `SmBrep::MakeWireEdgeVertex`                     |
//! | [`merge_brep`], [`merge_brep_with_context`] | `SmBrep::MergeBrep`                              |
//! | [`opening_region`]              | not upstream: the `outside` of a merge that closes an opening (WR-24294) |
//! | [`orient_trimmed_surfaces`]     | `SmBrep::OrientTrimmedSurfaces`                  |
//! | [`squeeze_edge`]                | `SmBrep::SqueezeEdge`                            |
//! | [`turn_to_nurbs`]               | `SmBrep::TurnToNURBS`                            |
//! | [`topology_ref`], [`topology_entity`], [`notify_serial`] | (an object's address in the notifications, for callers without identities of their own) |
//! | [`edge_curve_identity`]         | (the `m_pCurve` object's address in the notifications) |
//! | [`face_surface_identity`]       | (the `m_pSurface` object's address in the notifications) |
//! | [`with_kernel_callbacks`]       | (for callers without notification state: the B-rep context's callbacks) |
//! | [`edit_brep`], [`EditScope`]    | (not upstream: one scope for composing topology operations: editing flag, notifications, marks, cached topology) |
//! | `Brep::remove_from_*_list` (crate) | `SmOwningTopology::Remove` on the B-rep's list heads (and `~SmTopology`) |
//!
//! Deviations: out-params become return values; `rpNewEdge`/`rpNewVertex` are only
//! returned on success. The context of a stack-allocated B-rep
//! (`pOptContextForStack`) is the kernel. Notifications go to the caller's
//! [`NotifyEnv`] (the B-rep spatial cache is not kept: no `BrepCacheSlot`).
//!
//! - **Records.** Upstream `delete` of a topology object is the removal of its arena
//!   record, after the object left its owning list (`~SmTopology`): `DeleteFace` and
//!   `SqueezeEdge` remove every record they delete (the face, its face uses, loops,
//!   loop uses and vertex uses, the merged region; the squeezed edge, its edge uses and
//!   vertex uses and the deleted vertex), each after its last read (finding
//!   finding `topology.brep_p3--deleted-records-stay-in-arenas`). Arena ids
//!   are never reused, so the other records keep theirs. The copy constructors build a
//!   new [`Brep`] and return it;
//!   `MergeBrep` copies from another [`Brep`] (a self-merge, `MergeBrep(*this)`, cannot
//!   be expressed).
//! - **Merge region (WR-24294).** [`merge_brep_with_context`] takes the region the
//!   source's infinite region maps onto (`outside`); upstream maps it onto the
//!   destination's infinite region always, which stays the default.
//! - **Copy failures.** The copy constructor propagates every `MergeBrep` failure,
//!   rather than returning a partial body as upstream's ignored status (`SE`) can.
//!   `MergeBrep` ignores the list inserts' statuses (`SE(PostInsert(..))`) as upstream.
//! - **Sliced curve copy.** `MakeWireEdge`/`MakeWireEdgeVertex` copy a curve that
//!   already belongs to an edge with `new SmCurve(*pCurve)`, a base-class copy without
//!   geometry; the port clones the curve with its geometry (`Curve`'s `Clone`, the
//!   copy constructor of the curve kinds). Recorded as `WR-168`; unreached today (the wire fixtures pass curves no
//!   edge owns).
//! - **Offset surfaces.** `TurnToNURBS` approximates an `SmOffsetSurface` of a B-spline
//!   kind base and extends it; upstream hands `CreateExtendedSurface` a placeholder
//!   `new SmSurface` that the call overwrites (and leaks), so the port has no
//!   placeholder.
//! - **Edge use marks.** `SqueezeEdge` marks the squeezed edge uses (and their radial
//!   partners, which are squeezed too); upstream never reads those marks (the check is
//!   commented out) and deletes the edge uses, so the port does not record them.
//! - **Mark locks.** `SmNewMarkAndLock` is released by its destructor, which cannot
//!   fail; the port releases it explicitly and reports a release failure (a mark
//!   bookkeeping fault) as an error. An `OrientTrimmedSurfaces` that fails returns no
//!   `rbMaybeNotClosedSolid` (upstream may have set it before the failure).
//! - **Limit roots (not upstream).** A ray pair of `OrientTrimmedSurfaces` with a counted
//!   face hit that is a limit root (one of two crossings of a leaf whose certified pass
//!   stopped at its limit, the other perhaps unreported:
//!   [`crate::geom::solution_array::Solution::limit_root`]) gives no vote, and the next test
//!   point is tried, as `topology_traverser::is_inner_shell` abandons such a ray.
//! - **An open sheet can keep its first face's side (not upstream).** `OrientTrimmedSurfaces`
//!   with `bJustUnifyNormals` reverses the smaller part of a set of faces. [`unify_normals`]
//!   takes the side an open sheet is to face ([`SheetSide`]): as upstream, or the first face's.
//! - **Shell walk.** `DeleteFace` marks everything its shell joins to the first vertex
//!   of the deleted face, then reads the marks of that face's vertices. The port's walk
//!   ends when the last of those vertices is marked, with a table of marks
//!   ([`delete_face`]) and with the caller's records ([`delete_face_with_body_identity`])
//!   alike: the same answer, and the same marks as far as the walk goes. The marks are
//!   of the delete's own mark generation, which nothing reads after it (#6478).
//! - **Split shells' regions.** The fork's `SplitDisconnectedShells` gives each part a
//!   bounded region's split shell leaves a region of its own. The port regroups the parts
//!   by nesting: a void part lying directly inside an outer part stays in that part's
//!   region (a cavity that touched the body's outside along a slit), and only parts apart
//!   from each other bound solids of their own (solids touching along a curve).
//! - **Use notifications.** As elsewhere in the crate, the destructors and
//!   constructors of uses, loops, shells and regions do not notify
//!   (`SM_NO_DESTRUCTION` / `SM_NO_CONSTRUCTION` at `SmObject` level; `new_brep`'s own
//!   construction is reported); faces, edges and vertices do.
//! - **B-rep-owned attributes.** Upstream's attributes live on the objects; the port's
//!   live in each [`Brep`]'s own store ([`Brep::add_attribute`]). An edit under the
//!   kernel's identities (`kernel_named_edit`, [`with_kernel_callbacks`]) lends `b`'s
//!   store to the edit under those identities and gives back the lists of `b`'s live
//!   objects afterwards; [`api_brep_copy`] lends the source's to the copy and the copy
//!   keeps what the `SM_NO_COPY` notifications give it (a reference attribute becomes
//!   one per B-rep). [`merge_brep`] lends `other`'s store the same way and gives `b` the
//!   lists the merged-in objects end with, as upstream's `MergeBrep` carries the merged
//!   B-rep's attributes (`topology.brep_p3`'s `attributed_merge` cases); [`copy_brep`]
//!   uses only the caller's `env`.
//! - **Notification identities.** Upstream names every object in a notification by
//!   its address. Topology keeps the [`NotifyEnv`] contract: `b`'s objects are named
//!   by the caller's `env.key_of`, the objects of a B-rep an edit only reads
//!   (`MergeBrep`, `CopyVertices`, the copy constructors) by the caller's `source_key`
//!   (the two B-reps' ids overlap), and each B-rep by its [`Brep::key`]. Keeping these
//!   distinct per object is the caller's part, as an upstream caller's objects are its
//!   own; the records and attributes it keeps under them are used as they are (an
//!   object without a record gets the default one its constructor would make,
//!   `seed_records`). Only objects with no caller key get kernel-issued identities:
//!   a curve is `(domain, counter)`, issued once per context domain and kept on the
//!   [`Curve`] ([`Curve::notify_key`]); a caller without notification state of its own
//!   ([`with_kernel_callbacks`], the healer's tracked edits) names topology by
//!   `(B-rep serial, kind, arena index)` ([`topology_ref`]), the serial issued once per
//!   B-rep and domain and kept on the [`Brep`] ([`notify_serial`]). Both are issued by
//!   the one context the notifications go through (`env.context`, else `k.context`),
//!   have no public setter, and a clone (upstream's copy constructor: another object)
//!   starts without one. Kernel keys have the top bit set (topology `0b10`, geometry
//!   `0b11`); every edit refuses (`InvalidInput`) a caller key in that range before it
//!   changes anything (`check_keys`), unless it is the object's own kernel identity.
//!   The lending adapters are not nestable: one inside another (whose kernel context
//!   then holds no callbacks) is refused before anything changes
//!   (`Context::lend_notify`). Independent contexts can issue equal keys by default.
//!   A shared attribute store must supply disjoint topology keys and coordinate its
//!   geometry sequences. `SweepStore` does this with store-owned allocation state;
//!   the identity domains and callbacks stay distinct. A lease that is not returned
//!   leaves its context a new domain; an object re-entering a domain is renamed.
//! - **Copied shell lists.** `MergeBrep`'s second pass copies `pS->m_pList` through the
//!   copy map and `m_lListSize` verbatim; the arena's size is recomputed from the
//!   members ([`shell::shell_list_size`]), and a face-use list's other members are the
//!   mapped members in order (upstream links them through the copied `m_pNext` /
//!   `m_pLast`), so every member must be mapped (`NER` otherwise). Every face use of
//!   the source is copied, so both agree on every reachable path.
//! - **No recursion.** Every loop is bounded by its input lists; `DeleteFace`'s shell
//!   split loop removes at least one vertex per pass.

use std::borrow::Cow;

use crate::curve::curve::{Curve, CurveKind};
use crate::error::topology::TopologyFailure;
use crate::error::{ignore_status, EntityRef, Failure, Result, SolidError, SM_ERR_NULL_POINTER};
use crate::geom::attribute::{AttributeHandle, ObjectKey};
use crate::geom::context::{
    is_reserved_key, Context, IdentitySlot, MarkLock, MarkType, ALL_MARKS, MAX_BREP_SERIAL,
    TOPOLOGY_KEY_BASE,
};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent3d::Extent3d;
use crate::geom::object::{self, NotifyOperation, ObjectRef};
use crate::geom::tol;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::b_spline_surface_n_lib::p1::OffsetParamType;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::p1;
use crate::topology::brep::p2::{self, NotifyArg, OldSurface};
use crate::topology::brep_cache::{arena_identity, CacheObject};
use crate::topology::edge::{self, NotifyEnv, SetCurveOptions};
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::edgeuse::p3 as eu3;
use crate::topology::face::p1 as face1;
use crate::topology::face::p2 as face2;
use crate::topology::loopuse as lu1;
use crate::topology::proto_topology::p1::CopyBrepMap;
use crate::topology::shell::{self, ShellMembers, ShellType};
use crate::topology::topology as topo;
use crate::topology::topology_traverser::{self as tt, Entity, FaceTraversalMarks, Marks};
use crate::topology::trimming_tools;
use crate::topology::{
    vertex, vertexuse, Brep, EdgeId, EdgeuseId, EdgeuseOwner, FaceId, FaceuseId, LoopuseId,
    LoopuseStart, Region, RegionId, ShellId, VertexId, Vertexuse, VertexuseId, VertexuseOwner,
};

const OP: &str = "topology::brep::p3";

/// Upstream dereferences null here (no `NER`): the FFI guard rejects the input.
const fn null_deref(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

/// A defect of the B-rep's own links ([`TopologyFailure::Defect`]), with the status
/// `SM_ERR_NULL_POINTER` of the `NER` it replaces.
fn broken_link(why: &'static str) -> SolidError {
    Failure::new(OP, TopologyFailure::Defect { why })
        .with_status(SM_ERR_NULL_POINTER)
        .into_error()
}

/// A defect ([`TopologyFailure::Defect`]) with the status `SM_ERR` of the `SER` it
/// replaces.
fn defect(why: &'static str) -> SolidError {
    SolidError::topology(OP, TopologyFailure::Defect { why })
}

/// Why an edge use has no edge.
const EU_NO_EDGE: &str =
    "an edge use has no edge, though the kernel links every edge use to its edge";
/// Why an edge use has no mate.
const EU_NO_MATE: &str =
    "an edge use has no mate, though the kernel makes edge uses in mated pairs";
/// Why a vertex use has no vertex.
const VU_NO_VERTEX: &str =
    "a vertex use has no vertex, though the kernel links every vertex use to its vertex";
/// Why a face use has no shell.
const FU_NO_SHELL: &str =
    "a face use has no shell, though the kernel puts every face use into a shell";
/// Why a loop has no loop use.
const LOOP_NO_LU: &str =
    "a loop has no loop use, though the kernel makes every loop with its loop uses";
/// Why a face has no upward face use.
const FACE_NO_UP_FU: &str =
    "the face has no upward face use, though the kernel makes every face with its two face uses";
/// Why a vertex loop use has no vertex use.
const LU_NO_VU: &str = "a vertex loop use has no vertex use, though the kernel makes every \
                        vertex loop use with its vertex use";

/// A call whose status upstream does not check (no `SER`, or a `void` `Notify`): only
/// [`SolidError::Unported`], the [`SolidError::InvalidInput`] of a null pointer
/// upstream dereferences and the [`SolidError::NotFound`] of a dangling id (a freed
/// pointer upstream) propagate.
fn ignore_soft<T>(r: Result<T>) -> Result<()> {
    match r {
        Err(
            e @ (SolidError::Unported { .. }
            | SolidError::Cancelled { .. }
            | SolidError::OutOfFuel { .. }
            | SolidError::InvalidInput { .. }
            | SolidError::PortInvariant { .. }
            | SolidError::NotFound { .. }),
        ) => Err(e),
        Ok(_) | Err(_) => Ok(()),
    }
}

// ---- the B-rep's own lists (SmOwningTopology::Remove on its list heads) ------------------

impl Brep {
    /// Removes `f` from the face list (`m_pFaceListHead->Remove`, also what deleting
    /// the face does through `~SmTopology`).
    pub(crate) fn remove_from_face_list(&mut self, f: FaceId) {
        crate::topology::remove_listed(&mut self.face_list, f);
    }

    /// Removes `e` from the edge list (`~SmTopology` of a deleted edge).
    pub(crate) fn remove_from_edge_list(&mut self, e: EdgeId) {
        crate::topology::remove_listed(&mut self.edge_list, e);
    }

    /// Removes `v` from the vertex list (`~SmTopology` of a deleted vertex).
    pub(crate) fn remove_from_vertex_list(&mut self, v: VertexId) {
        crate::topology::remove_listed(&mut self.vertex_list, v);
    }

    /// `PreInsert(pRegion)` on the B-rep's region list: the region joins the list as
    /// its new head.
    pub(crate) fn pre_insert_region(&mut self, r: RegionId) -> Result<()> {
        self.fix_region_order();
        self.region_order.retain(|&x| x != r);
        self.region_order.insert(0, r);
        self.region_mut(r)?.in_brep = true;
        *self.region_list_head = Some(r);
        Ok(())
    }

    /// `PostInsert(pRegion)` on the B-rep's region list: the region joins the list at
    /// its end (it becomes the head of an empty list).
    pub(crate) fn post_insert_region(&mut self, r: RegionId) -> Result<()> {
        let empty = !self.regions.iter().any(|(_, x)| x.in_brep);
        self.fix_region_order();
        self.region_order.retain(|&x| x != r);
        self.region_order.push(r);
        self.region_mut(r)?.in_brep = true;
        if empty {
            *self.region_list_head = Some(r);
        }
        Ok(())
    }

    /// `Remove(pRegion)` on the B-rep's region list: the head moves to the next
    /// region when it is removed (none when the list empties).
    pub(crate) fn remove_region_from_list(&mut self, r: RegionId) -> Result<()> {
        let order = p1::regions(self, None)?;
        if *self.region_list_head == Some(r) {
            let pos = order.iter().position(|&x| x == r);
            let next = pos
                .and_then(|i| order.get(i + 1).or_else(|| order.first()))
                .copied()
                .filter(|&x| x != r);
            *self.region_list_head = next;
        }
        self.fix_region_order();
        self.region_order.retain(|&x| x != r);
        self.region_mut(r)?.in_brep = false;
        Ok(())
    }
}

// ---- unported callees -----------------------------------------------------------------------

// ---- shells and regions (topology.shell) ----------------------------------------------------

// `SmBoolean` `TRUE`.
use crate::error::SM_TRUE as TRUE;

/// `SmRegion::SetIsVoid`.
fn region_set_is_void(b: &mut Brep, r: RegionId, is_void: i32) -> Result<()> {
    b.region_mut(r)?.set_is_void(is_void);
    Ok(())
}

/// `SmRegion::IsVoid` as a condition (`TRUE` and `UNSURE` are both non-zero).
fn region_is_void(b: &Brep, r: RegionId) -> Result<bool> {
    Ok(b.region(r)?.is_void() != 0)
}

/// `pNewR->m_bIsVoidFlag = pR->m_bIsVoidFlag` (the `SmRegion` member).
fn copy_region_void_flag(dst: &mut Brep, r: RegionId, src: &Brep, from: RegionId) -> Result<()> {
    let flag = src.region(from)?.is_void();
    dst.region_mut(r)?.set_is_void(flag);
    Ok(())
}

/// `SmRegion::GetShells` (no attribute filter).
fn region_shells(b: &Brep, r: RegionId) -> Result<Vec<ShellId>> {
    b.region(r)?.get_shells(None, |_, _| Ok(true))
}

/// `pShell->m_pList = x; pShell->UpdateListSize()` (the size is recomputed from the
/// members, [`shell::shell_list_size`]).
fn set_shell_head(b: &mut Brep, s: ShellId, members: ShellMembers) -> Result<()> {
    b.shell_mut(s)?.members = members;
    Ok(())
}

/// `pShell->m_tShellType = ty`.
fn set_shell_type(b: &mut Brep, s: ShellId, ty: ShellType) -> Result<()> {
    b.shell_mut(s)?.set_shell_type(ty.code());
    Ok(())
}

/// Copies the list links of a face use (`m_pNext`, `m_pLast` through the copy map)
/// into `fu`; links derived from the shell's members (`None`) stay derived, from the
/// copied shell's mapped members.
fn copy_faceuse_links(
    dst: &mut Brep,
    fu: FaceuseId,
    src: &Brep,
    from: FaceuseId,
    map: &p1::ObjectMap,
) -> Result<()> {
    let link =
        |x: Option<FaceuseId>| x.and_then(|x| mapped(EntityRef::Faceuse(x), map, as_faceuse));
    let links = src
        .faceuse(from)?
        .sibling_links
        .map(|(next, last)| (link(next), link(last)));
    dst.faceuse_mut(fu)?.sibling_links = links;
    Ok(())
}

/// `SmFace::Notify(operation, data1, data2, data3)` of face `f`
/// ([`crate::topology::face::p3::notify`], with no trim cache: none is kept for `b`).
fn face_notify(
    b: &mut Brep,
    f: FaceId,
    env: &mut NotifyEnv<'_>,
    operation: NotifyOperation,
    data: [Option<NotifyArg>; 3],
) -> Result<()> {
    let data = data.map(|d| {
        d.map(|d| match d {
            NotifyArg::Entity(e) => (env.key_of)(e),
            NotifyArg::Object(r) => r,
        })
    });
    crate::topology::face::p3::notify(b, f, env, None, operation, data)
}

/// `SmFace::GetVertices` (unit `topology.face_p4`).
fn face_vertices(b: &Brep, f: FaceId) -> Result<Vec<VertexId>> {
    // Upstream defaults (SmFace.h:671): no attribute filter, all loops.
    crate::topology::face::p4::vertices(b, f, None, false, None)
}

/// `SmBrep::MakeShellVertex(pRegion, crPoint, rpNewShell, rpNewVertex)`
/// ([`super::p9::make_shell_vertex`]), notifying through `env`.
fn make_shell_vertex(
    b: &mut Brep,
    region: Option<RegionId>,
    point: Point3,
    env: &mut NotifyEnv<'_>,
) -> Result<(ShellId, VertexId)> {
    super::p9::make_shell_vertex(b, region, point, env)
}

/// `SmBrep::DeleteEdge(pEdge, pOptSurfaceToKeep)` (unit `topology.brep_p4`;
/// `surface_to_keep` is `NULL`, the default, at every call here).
fn delete_edge(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    e: EdgeId,
    surface_to_keep: Option<FaceId>,
) -> Result<()> {
    super::p4::delete_edge(
        k,
        b,
        &mut super::p4::DeleteEnv::from_notify(env),
        e,
        surface_to_keep,
    )
}

/// `SmBrep::DeleteVertex(pVertex)` (unit `topology.brep_p4`).
fn delete_vertex(k: &mut Kernel, b: &mut Brep, env: &mut NotifyEnv<'_>, v: VertexId) -> Result<()> {
    super::p4::delete_vertex(k, b, &mut super::p4::DeleteEnv::from_notify(env), v)
}

/// `SmBrep::CalculateBoundingBox(rBox, bApprox, bTight, bExpandByZoneTol3d)` (unit
/// `query.brep`).
fn brep_bounding_box(
    k: &Kernel,
    b: &Brep,
    approx: bool,
    tight: bool,
    expand_by_zone_tol_3d: bool,
) -> Result<Extent3d> {
    crate::query::brep::calculate_bounding_box(
        k,
        b,
        crate::query::brep::BoundingBoxOptions {
            approx,
            tight,
            expand_by_zone_tol_3d,
        },
    )
}

/// `SmEdgeuse::NormalizedEvaluate(t, bParameterSpaceEval, rPoint, &rFirstDeriv,
/// bOKToMakeUVTrimCurve)` (unit `topology.edgeuse_p3`): the point and first derivative
/// at normalized parameter `t`; a derivative the evaluation does not write keeps the
/// caller's default-constructed `SmVector3d` (`SM_UNDEF_DOUBLE`).
fn normalized_evaluate(
    k: &Kernel,
    b: &mut Brep,
    eu: EdgeuseId,
    t: f64,
    parameter_space: bool,
    ok_to_make_uv_trim_curve: bool,
) -> Result<(Point3, Vec3)> {
    let eval =
        eu3::normalized_evaluate(k, b, eu, t, parameter_space, true, ok_to_make_uv_trim_curve)?;
    Ok((eval.point, eval.first_deriv.unwrap_or(Vec3::UNDEF)))
}

/// The mark authority used by a deletion's shared traversal body.
pub(super) enum DeletionMarks<'a> {
    /// A table of marks: the deletion's working state, read for its own questions only.
    Indexed(&'a mut Marks),
    /// The caller's notification records, which keep every mark a walk makes after the call
    /// (upstream keeps them in the objects).
    Retained,
}

struct RecordMarks<'a> {
    records: &'a mut crate::topology::topology::NotifyRecords,
    key_of: &'a dyn Fn(EntityRef) -> ObjectRef,
}

impl RecordMarks<'_> {
    fn key(&self, entity: Entity) -> ObjectKey {
        let entity = match entity {
            Entity::Face(id) => EntityRef::Face(id),
            Entity::Edge(id) => EntityRef::Edge(id),
            Entity::Vertex(id) => EntityRef::Vertex(id),
            Entity::Faceuse(id) => EntityRef::Faceuse(id),
            Entity::Vertexuse(id) => EntityRef::Vertexuse(id),
            Entity::Shell(id) => EntityRef::Shell(id),
        };
        (self.key_of)(entity).key
    }
}
impl FaceTraversalMarks for RecordMarks<'_> {
    fn is_marked(&self, k: &Kernel, entity: Entity, mark: MarkType) -> bool {
        self.records
            .get(&self.key(entity))
            .is_some_and(|record| record.is_marked(&k.context, mark))
    }
    fn mark(&mut self, k: &Kernel, entity: Entity, mark: MarkType) {
        let key = self.key(entity);
        self.records.or_default(key).mark(Some(&k.context), mark);
    }
}
impl DeletionMarks<'_> {
    pub(super) fn with_marks<T>(
        &mut self,
        records: &mut crate::topology::topology::NotifyRecords,
        key_of: &dyn Fn(EntityRef) -> ObjectRef,
        body: impl FnOnce(&mut dyn FaceTraversalMarks) -> T,
    ) -> T {
        match self {
            Self::Indexed(marks) => body(*marks),
            Self::Retained => body(&mut RecordMarks { records, key_of }),
        }
    }
}

// ---- helpers --------------------------------------------------------------------------------

/// `pRegion` or, for `None`, `GetInfiniteRegion()`.
fn region_or_infinite(b: &Brep, region: Option<RegionId>) -> Option<RegionId> {
    region.or_else(|| b.infinite_region())
}

/// `SmBrep::Notify` of this B-rep without spatial cache.
fn brep_notify(
    b: &Brep,
    env: &mut NotifyEnv<'_>,
    operation: NotifyOperation,
    data: [Option<NotifyArg>; 3],
) -> Result<()> {
    brep_notify_with_identity(b, env, operation, data, None)
}

fn brep_notify_with_identity(
    b: &Brep,
    env: &mut NotifyEnv<'_>,
    operation: NotifyOperation,
    data: [Option<NotifyArg>; 3],
    body: Option<ObjectRef>,
) -> Result<()> {
    // an object made by the edit has its (default) SmTopology record from its
    // constructor upstream; the arena's live in the caller's map, so one is added the
    // first time the edit names the object (seed_records covers the rest)
    for d in data.into_iter().flatten() {
        if let NotifyArg::Entity(e) = d {
            let key = (env.key_of)(e).key;
            env.records.or_default(key);
        }
    }
    let identity = body.unwrap_or_else(|| p2::brep_ref(b));
    env.records.or_default(identity.key);
    match body {
        Some(body) => p2::notify_with_body_identity(b, env, None, operation, data, body),
        None => p2::notify(b, env, None, operation, data),
    }
}

/// The topology entity `e` as a notification argument.
#[allow(clippy::unnecessary_wraps)]
const fn arg(e: EntityRef) -> Option<NotifyArg> {
    Some(NotifyArg::Entity(e))
}

/// The B-rep as a notification argument.
#[allow(clippy::unnecessary_wraps)]
const fn brep_arg(b: &Brep) -> Option<NotifyArg> {
    Some(NotifyArg::Object(p2::brep_ref(b)))
}

/// The edge use's vertex (`pEU->GetVertexuse()->GetVertex()`), `NER` on each.
fn eu_vertex(b: &Brep, eu: EdgeuseId) -> Result<(VertexuseId, VertexId)> {
    let vu = eu1::vertexuse(b, eu)?.ok_or_else(|| {
        broken_link(
            "an edge use has no vertex use, though the kernel gives every edge use the \
             vertex use at its start",
        )
    })?;
    let v = vertexuse::vertex(b, vu)?.ok_or_else(|| broken_link(VU_NO_VERTEX))?;
    Ok((vu, v))
}

/// `pV->Remove(pVU)`: takes the vertex use off the vertex's list.
fn vertex_remove_vertexuse(b: &mut Brep, v: VertexId, vu: VertexuseId) -> Result<()> {
    b.vertex_mut(v)?.vertexuses.retain(|&x| x != vu);
    Ok(())
}

/// `pE->Remove(pEU)`: takes the edge use off the edge's radial list.
fn edge_remove_edgeuse(b: &mut Brep, e: EdgeId, eu: EdgeuseId) -> Result<()> {
    b.edge_mut(e)?.edgeuses.retain(|&x| x != eu);
    Ok(())
}

/// `pFU->Remove(pLU)`: takes the loop use off the face use's list.
fn faceuse_remove_loopuse(b: &mut Brep, fu: FaceuseId, lu: LoopuseId) -> Result<()> {
    b.faceuse_mut(fu)?.loopuses.retain(|&x| x != lu);
    Ok(())
}

/// `m_pFaceListHead->Remove(pFace); delete pFace`: takes the face off the B-rep's face
/// list, notifies its destruction (`~SmFace`: `SmFace::Notify`, unit
/// `topology.face_p3`), drops the surface it owns, removes it from every attribute
/// it uses (`~SmAObject`'s `ClearAttributes`) and removes its record.
fn destroy_face(b: &mut Brep, env: &mut NotifyEnv<'_>, f: FaceId) -> Result<()> {
    b.remove_from_face_list(f);
    destroy_face_unlisted(b, env, f)
}

/// Same as [`destroy_face`] without scanning `face_list`: callers compact `face_list`
/// once afterwards via [`Brep::retain_face_list`].
///
/// Even when the destruction notification or attribute cleanup fails (e.g. `Cancelled`),
/// the face record and its owned surface link are still removed so a face whose face uses
/// were already removed is never left resolvable in the B-rep.
fn destroy_face_unlisted(b: &mut Brep, env: &mut NotifyEnv<'_>, f: FaceId) -> Result<()> {
    let notify_res = ignore_soft(face_notify(
        b,
        f,
        env,
        NotifyOperation::Destruction,
        [arg(EntityRef::Face(f)), None, None],
    ));
    let fref = (env.key_of)(EntityRef::Face(f));
    let clear_res = if notify_res.is_ok() {
        env.attributes.clear_attributes(fref.key)
    } else {
        Ok(())
    };
    let expected = p1::default_face_owner(b, f);
    let face = b.face_mut(f)?;
    face.faceuse = None;
    let owned = face
        .surface
        .as_ref()
        .is_some_and(|s| s.owner().is_some_and(|o| o == expected || o == fref));
    if owned {
        face.surface = None;
        b.set_geometry_owner_key(EntityRef::Face(f), None);
    }
    // delete pFace
    b.remove_face_record_unlisted(f)?;
    notify_res?;
    clear_res?;
    Ok(())
}

// ---- construction -----------------------------------------------------------------------------

/// `SmBrep(dThisModelSizeEstimate, dThisLargeSmallSizeRatio, pOptContextForStack)`: a
/// new B-rep with the given size estimate and large/small ratio (upstream defaults
/// [`tol::USE_DEFAULT`], which leave it the kernel context's), the zone tolerance of
/// that estimate ([`tol::brep_size_zone_tol_3d`]), editing disabled, and an
/// infinite void region as its only region; the construction is reported to the
/// context's callbacks (`SmObject::Notify`) under the new B-rep's own kernel identity
/// (the caller holds no key for it yet: [`topology_ref`] with the serial the kernel
/// context issues it, [`notify_serial`], so two new B-reps never share it, and a later
/// [`with_kernel_callbacks`] edit names it the same). [`Brep::key`] stays the caller's.
///
/// # Errors
///
/// Those of the B-rep's region list (a corrupt list); `InvalidInput` while the kernel
/// context's callbacks are lent (a construction inside a lent edit) or for an
/// exhausted identity domain; the construction notification's status is not checked,
/// as upstream.
pub fn new_brep(
    k: &mut Kernel,
    model_size_estimate: f64,
    large_small_size_ratio: f64,
) -> Result<Brep> {
    new_brep_in(k, model_size_estimate, large_small_size_ratio, None)
}

/// Construct under an already reserved caller identity, including the first
/// Construction notification. The native constructor body is shared with `new_brep`.
pub(crate) fn new_brep_for_caller(
    k: &mut Kernel,
    model_size_estimate: f64,
    large_small_size_ratio: f64,
    key: ObjectKey,
) -> Result<Brep> {
    if is_reserved_key(key) {
        return Err(RESERVED_KEY);
    }
    new_brep_in(k, model_size_estimate, large_small_size_ratio, Some(key))
}

fn new_brep_in(
    k: &mut Kernel,
    model_size_estimate: f64,
    large_small_size_ratio: f64,
    caller_key: Option<ObjectKey>,
) -> Result<Brep> {
    let mut b = Brep::new();
    // (its Euler operators name geometry owners by their notification identities)
    b.set_naming(crate::topology::NamingScheme::Notify);

    // When asked (should be extremly rare) set SystemTolerance sizes
    // (on the new B-rep alone: the kernel context keeps what its caller configured,
    // and is the tolerance of a B-rep made with the default)
    b.set_this_model_size_estimate(model_size_estimate);
    b.set_this_large_small_size_ratio(large_small_size_ratio);
    *b.tolerance = tol::brep_size_zone_tol_3d(k, &b);

    // Create infinite region and put into brep's region list
    let r = b.add_region_record(Region::default())?;
    b.set_infinite_region(Some(r));
    region_set_is_void(&mut b, r, TRUE)?;
    b.pre_insert_region(r)?;

    // report construction at SmObject::Notify level - skip other levels
    let this = if let Some(key) = caller_key {
        b.set_key(key);
        p2::brep_ref(&b)
    } else {
        let serial = notify_serial(&mut k.context, &mut b)?;
        ObjectRef {
            key: topology_ref(serial, brep_entity()).key,
            ..p2::brep_ref(&b)
        }
    };
    object::notify(
        Some(&mut k.context),
        NotifyOperation::Construction,
        this,
        Some(this),
        None,
        None,
    );
    Ok(b)
}

/// The copy constructor `SmBrep(crBrepToCopy, pOptCopyBrepMap, pOptReverseMap,
/// bCopyAttributes, bAddAnalytics)`: a new B-rep with `src`'s editing and validation
/// flags, tolerance, size estimate and ratio, and a copy of its topology and geometry
/// ([`merge_brep`]; `add_analytics`, upstream default `TRUE`, recognises analytic
/// surfaces). `copy_map` gets copy to source, `reverse_map` source to copy.
/// `copy_attributes` (default `TRUE`) is unused upstream. `env` notifies the copy's
/// objects under `env.key_of`, the copy itself included: its [`Brep::key`] is
/// `env.key_of(EntityRef::Brep(_))`'s, set before anything is notified (the caller's
/// identity for the new object, as upstream's is its own address); `source_key` is
/// the identity of `src`'s objects (the two B-reps' ids overlap), and `src` keeps its
/// own [`Brep::key`].
///
/// # Errors
///
/// Those of [`merge_brep`], [`p2::set_tolerance`] and the notification;
/// `InvalidInput` for a caller key in the kernel's reserved range.
#[allow(clippy::too_many_arguments)]
pub fn copy_brep(
    k: &mut Kernel,
    env: &mut NotifyEnv<'_>,
    src: &Brep,
    source_key: &dyn Fn(EntityRef) -> ObjectRef,
    copy_map: Option<&mut CopyBrepMap<EntityRef>>,
    reverse_map: Option<&mut CopyBrepMap<EntityRef>>,
    copy_attributes: bool,
    add_analytics: bool,
) -> Result<Brep> {
    let _ = copy_attributes;
    copy_brep_listed(
        k,
        env,
        src,
        source_key,
        copy_map,
        reverse_map,
        add_analytics,
        false,
    )
}

/// [`copy_brep`]. Not upstream: with `listed_only`, only the objects of `src` that hold an
/// attribute list in `env` when their turn comes are notified of their copies, and `env` is
/// given no record of the others. The copy is the same: its geometry and topology read no
/// record, and a copy passes on only what a record or a list holds. For an `env` that is
/// dropped after the copy, whose records are all default ones and which has no context to
/// call back ([`brep_copy_into`]); its naming gives distinct objects distinct keys.
#[allow(clippy::too_many_arguments)]
fn copy_brep_listed(
    k: &mut Kernel,
    env: &mut NotifyEnv<'_>,
    src: &Brep,
    source_key: &dyn Fn(EntityRef) -> ObjectRef,
    copy_map: Option<&mut CopyBrepMap<EntityRef>>,
    reverse_map: Option<&mut CopyBrepMap<EntityRef>>,
    add_analytics: bool,
    listed_only: bool,
) -> Result<Brep> {
    // (not upstream) a source whose read raised tolerances to cover its kept trims passes
    // that record to the copy: the copy's entities come from the source-to-copy map, a
    // local one when the caller gives none
    let mut own_reverse = CopyBrepMap::new();
    let carry = !src.trim_cover_raises().is_empty();
    let mut reverse_map = match reverse_map {
        Some(m) => Some(m),
        None if carry => Some(&mut own_reverse),
        None => None,
    };
    let mut b = Brep::new();
    b.set_key((env.key_of)(brep_entity()).key);
    // (not upstream) the copy's geometry is owned by `env.key_of`'s identities
    // (`SetOwner(pNewE)` etc. in `MergeBrep`), recorded per entity
    b.set_naming(crate::topology::NamingScheme::Caller);
    b.set_editing_enabled(src.editing_enabled());
    b.set_validate_only(src.validate_only());

    // Create infinite region and put into brep's region list
    let r = b.add_region_record(Region::default())?;
    b.set_infinite_region(Some(r));
    b.pre_insert_region(r)?;

    // copy tolerances
    p2::set_tolerance(k, &mut b, src.tolerance(), true, true)?;
    *b.model_size_estimate = *src.model_size_estimate;
    *b.large_small_size_ratio = *src.large_small_size_ratio;
    *b.tolerance = *src.tolerance;

    let copy = |k: &mut Kernel, b: &mut Brep, env: &mut NotifyEnv<'_>| {
        // A failed merge has only part of the source's topology: never return it as a copy.
        merge_brep_in(
            k,
            env,
            b,
            src,
            CopySource {
                key_of: source_key,
                context: None,
            },
            copy_map,
            reverse_map.as_deref_mut(),
            add_analytics,
            None,
            listed_only,
        )?;

        // inform the public about the construction and the copy
        ignore_soft(brep_notify(
            b,
            env,
            NotifyOperation::Construction,
            [
                brep_arg(b),
                Some(NotifyArg::Object(p2::brep_ref(src))),
                None,
            ],
        ))
    };
    if listed_only {
        // (the copy's own tag is there from its first edit on, as `with_caller_identities` has it)
        b.progress_tag();
        for x in [&b, src] {
            env.records.or_default(p2::brep_ref(x).key);
        }
        copy(k, &mut b, env)?;
    } else {
        with_caller_identities(k, &mut b, env, Some((src, source_key)), copy)?;
    }
    if carry {
        if let Some(map) = reverse_map.as_deref() {
            copy_trim_cover_raises(src, &mut b, map)?;
        }
    }
    Ok(b)
}

/// (not upstream) The part of `src`'s kept-trim cover record ([`Brep::trim_cover_raises`])
/// that holds on the copy `b`: each raised edge or vertex whose copy (`reverse_map`,
/// source to copy) still holds the raised value, so the copy fits along it as the source
/// does (`topology::edgeuse::p3::fit_tolerance`).
///
/// # Errors
///
/// Those of [`CopyBrepMap::get_at`] and of reading the copy's entities.
fn copy_trim_cover_raises(
    src: &Brep,
    b: &mut Brep,
    reverse_map: &CopyBrepMap<EntityRef>,
) -> Result<()> {
    let mut record = crate::topology::TrimCoverRaises {
        end_checked: src.trim_cover_raises().end_checked,
        ..Default::default()
    };
    for (&e, &(before, after)) in &src.trim_cover_raises().edges {
        if let Some(EntityRef::Edge(c)) = reverse_map.get_at(Some(EntityRef::Edge(e)))? {
            if b.edge(c)?.tolerance.to_bits() == after.to_bits() {
                record.edges.insert(c, (before, after));
            }
        }
    }
    for (&v, &(before, after)) in &src.trim_cover_raises().vertices {
        if let Some(EntityRef::Vertex(c)) = reverse_map.get_at(Some(EntityRef::Vertex(v)))? {
            if b.vertex(c)?.tolerance.to_bits() == after.to_bits() {
                record.vertices.insert(c, (before, after));
            }
        }
    }
    b.set_trim_cover_raises(record);
    Ok(())
}

/// A default `SmTopology` record (flags, user value, marks) for every object of `b`
/// that has none yet, under `key_of`, and for the B-rep itself ([`p2::brep_ref`]).
/// Every C++ topology object carries these fields; the arena keeps them in the
/// caller's [`NotifyEnv::records`], which `SmTopology::Notify` reads for every object a
/// notification names (e.g. both vertices of `SqueezeEdge`'s `SM_NO_MERGE_IN_BREP`).
/// Every edit seeds them ([`with_caller_identities`]), as a B-rep built upstream
/// already has them; a record the caller keeps is left as it is.
pub fn seed_records(
    records: &mut crate::topology::topology::NotifyRecords,
    b: &Brep,
    key_of: &dyn Fn(EntityRef) -> ObjectRef,
) {
    // (the scan passes every slot, emptied ones too, and the B-rep's key)
    let visits = slot_counts(b).iter().sum::<usize>().saturating_add(1);
    if records.is_empty() {
        // Bulk build (sorted input is O(n)); the same map as entry-by-entry.
        let noted = records.take_visits();
        *records = entities(b)
            .map(|e| key_of(e).key)
            .chain([p2::brep_ref(b).key])
            .map(|k| (k, topo::Topology::default()))
            .collect();
        records.note_visits(usize::try_from(noted).unwrap_or(usize::MAX));
        records.note_visits(visits);
        return;
    }
    records.note_visits(visits);
    for e in entities(b) {
        records.or_default(key_of(e).key);
    }
    records.or_default(p2::brep_ref(b).key);
}

/// [`seed_records`] that visits only the objects `b` gained since this store last seeded
/// this B-rep value under this key scheme ([`seed_records_once`]), so seeding before each
/// of many small edits of a large B-rep walks each object once, not once per edit. The
/// store ends exactly as [`seed_records`] leaves it. The progress is shared with the
/// edits [`with_caller_identities`] runs on `b` under the same keys.
pub fn seed_records_since(
    records: &mut crate::topology::topology::NotifyRecords,
    b: &mut Brep,
    key_of: &dyn Fn(EntityRef) -> ObjectRef,
) {
    let id = progress_id(b, b.notify_serial(), key_of);
    let instance = b.progress_tag();
    if seed_records_once(records, (id, instance), b, key_of).is_err() {
        seed_records(records, b, key_of);
    }
}

/// How [`reseed_records`] names a B-rep's objects: `key_of` for the objects, `brep_key`
/// for the B-rep, `entity_of` for `key_of`'s inverse on keys, and `serial`, the B-rep's
/// serial as the edits that follow read it (for their seeding progress id).
pub(crate) struct KeyScheme<'a> {
    /// An object's key.
    pub(crate) key_of: &'a dyn Fn(EntityRef) -> ObjectRef,
    /// The object `key_of` gives a key, if any.
    pub(crate) entity_of: &'a dyn Fn(ObjectKey) -> Option<EntityRef>,
    /// The B-rep's own key.
    pub(crate) brep_key: ObjectKey,
    /// The B-rep's serial in the edits' context, if it has one.
    pub(crate) serial: Option<u64>,
}

/// Leaves `records` exactly as [`seed_records`] does on an empty map under `scheme` (a
/// default record for every object of `b`, and for the B-rep, and no other), whatever it
/// held before.
///
/// Not upstream: upstream's records live on the objects. When the store was last left
/// so for this very B-rep value under the same scheme, only what changed since is
/// visited: the records handed out since, the objects removed since (the value's
/// removal log) and the slots added since. Every other record is still the default
/// record of an object that is still live. Otherwise the whole key set is matched in
/// one walk. So the many edits of a stitch or a sweep each cost what they change, not
/// the size of the B-rep.
pub(crate) fn reseed_records(
    records: &mut topo::NotifyRecords,
    b: &mut Brep,
    scheme: &KeyScheme<'_>,
) {
    let id = progress_id(b, scheme.serial, scheme.key_of);
    let instance = b.progress_tag();
    let slots = slot_counts(b);
    let key_of = |e: EntityRef| (scheme.key_of)(e).key;
    let value = b.removal_tag();
    let b = &*b;
    let removals = b.removed_entities();
    let same = |mark: &topo::ReseedMark| {
        mark.scheme == id
            && std::sync::Arc::ptr_eq(&mark.value, &value)
            && mark.removed <= removals.len()
            && mark.slots.iter().zip(slots).all(|(&then, now)| then <= now)
    };
    if let Some((since, changed)) = records.changed_since(same) {
        let removed = removals.get(since.removed..).unwrap_or_default();
        records.note_visits(removed.len().saturating_add(changed.len()));
        for &e in removed {
            records.settle(key_of(e), false);
        }
        for (kind, (from, to)) in since.slots.into_iter().zip(slots).enumerate() {
            records.note_visits(to.saturating_sub(from));
            for index in (from..to).map_while(|i| u32::try_from(i).ok()) {
                if is_live(b, kind, index) {
                    records.settle(key_of(kind_entity(kind, index)), true);
                }
            }
        }
        for key in changed {
            let live = key == scheme.brep_key
                || (scheme.entity_of)(key).is_some_and(|e| b.is_live_entity(e) && key_of(e) == key);
            records.settle(key, live);
        }
    } else {
        // The B-rep first: kernel keys (kind 0) and `entities` (by kind, then slot)
        // come out ascending, so the sort is skipped, as it gives the same vector
        // either way.
        let mut keys: Vec<ObjectKey> = std::iter::once(scheme.brep_key)
            .chain(entities(b).map(key_of))
            .collect();
        // (the tally: every slot scanned for the keys and the B-rep's key, the pairs the
        // sortedness test and the removal of repeats each compare, a sort's comparisons.
        // The sortedness test is counted as its whole pass, which it is for keys that come
        // out in order, as the schemes in use give them; on other keys it stops early.)
        let pairs = keys.len().saturating_sub(1);
        let mut visits = slots
            .iter()
            .sum::<usize>()
            .saturating_add(1)
            .saturating_add(pairs)
            .saturating_add(pairs);
        if !keys.is_sorted() {
            keys.sort_unstable_by(|a, b| {
                visits = visits.saturating_add(1);
                a.cmp(b)
            });
        }
        keys.dedup();
        records.note_visits(visits);
        records.reset_to_keys(&keys);
    }
    let mark = topo::ReseedMark {
        scheme: id,
        value,
        slots,
        removed: removals.len(),
    };
    records.made_exact(mark, instance);
}

/// The kinds of topology keys with their class type codes (`GetType`), by kind number:
/// the B-rep, then region, shell, face use, face, loop use, loop, edge use, edge,
/// vertex use, vertex.
const TOPOLOGY_TYPE_CODES: [i64; 11] = [
    16011, 16012, 16013, 16022, 16002, 16004, 16003, 16005, 16016, 16006, 16021,
];

/// The B-rep itself as an entity of its topology keys (kind 0, index 0).
const fn brep_entity() -> EntityRef {
    EntityRef::Brep(crate::topology::BrepId::from_index(0))
}

/// The kernel-issued topology identity of `e` in the B-rep of serial `serial`
/// ([`notify_serial`]): its class type code and the key `TOPOLOGY_KEY_BASE | serial <<
/// 36 | kind << 32 | index` (kinds as [`topology_entity`] decodes them; the B-rep is
/// kind 0, index 0). Serials are at most `MAX_BREP_SERIAL` (higher bits are dropped).
#[must_use]
pub fn topology_ref(serial: u64, e: EntityRef) -> ObjectRef {
    let (kind, i): (usize, u32) = match e {
        EntityRef::Brep(_) => (0, 0),
        EntityRef::Region(x) => (1, x.index()),
        EntityRef::Shell(x) => (2, x.index()),
        EntityRef::Faceuse(x) => (3, x.index()),
        EntityRef::Face(x) => (4, x.index()),
        EntityRef::Loopuse(x) => (5, x.index()),
        EntityRef::Loop(x) => (6, x.index()),
        EntityRef::Edgeuse(x) => (7, x.index()),
        EntityRef::Edge(x) => (8, x.index()),
        EntityRef::Vertexuse(x) => (9, x.index()),
        EntityRef::Vertex(x) => (10, x.index()),
    };
    ObjectRef {
        type_code: TOPOLOGY_TYPE_CODES.get(kind).copied().unwrap_or(0),
        key: ObjectKey(
            TOPOLOGY_KEY_BASE
                | ((serial & MAX_BREP_SERIAL) << 36)
                | ((kind as u64) << 32)
                | u64::from(i),
        ),
    }
}

/// The entity of the B-rep of serial `serial` that [`topology_ref`] made `key` for;
/// `None` for any other key (another B-rep's, a geometry key, a caller's label).
#[must_use]
pub fn topology_entity(serial: u64, key: ObjectKey) -> Option<EntityRef> {
    use crate::topology::{BrepId, LoopId};
    if key.0 >> 62 != TOPOLOGY_KEY_BASE >> 62 || (key.0 >> 36) & MAX_BREP_SERIAL != serial {
        return None;
    }
    let i = u32::try_from(key.0 & 0xffff_ffff).ok()?;
    Some(match (key.0 >> 32) & 0xf {
        0 if i == 0 => EntityRef::Brep(BrepId::from_index(0)),
        1 => EntityRef::Region(RegionId::from_index(i)),
        2 => EntityRef::Shell(ShellId::from_index(i)),
        3 => EntityRef::Faceuse(FaceuseId::from_index(i)),
        4 => EntityRef::Face(FaceId::from_index(i)),
        5 => EntityRef::Loopuse(LoopuseId::from_index(i)),
        6 => EntityRef::Loop(LoopId::from_index(i)),
        7 => EntityRef::Edgeuse(EdgeuseId::from_index(i)),
        8 => EntityRef::Edge(EdgeId::from_index(i)),
        9 => EntityRef::Vertexuse(VertexuseId::from_index(i)),
        10 => EntityRef::Vertex(VertexId::from_index(i)),
        _ => return None,
    })
}

/// The serial `b`'s objects are notified under through `context` (their topology keys
/// hold it, [`topology_ref`]): the one `context`'s identity domain issued `b`, or a
/// fresh one, kept on `b`. The kernel issues it; a caller can only read it.
///
/// With a fresh serial, the geometry `b`'s own objects still own under an older one takes the
/// new names ([`rename_kernel_owners`]).
///
/// # Errors
///
/// `InvalidInput` once the domain has issued every serial (`MAX_BREP_SERIAL`).
pub fn notify_serial(context: &mut Context, b: &mut Brep) -> Result<u64> {
    let old = b.notify_identity().names_kept();
    let known = context.issued_brep_serial(b.notify_identity()).is_some();
    let serial = context.brep_serial(b.notify_identity_slot())?;
    if let Some(old) = old.filter(|&old| !known && old != serial) {
        rename_kernel_owners(b, old, serial)?;
    }
    Ok(serial)
}

/// Renames the geometry `b`'s edges, edge uses and faces own under `old`, the serial `b`'s
/// kernel names are of ([`IdentitySlot::names_kept`]), to the same objects' names under
/// `serial`, which it has just been issued (not upstream: upstream's owners are pointers). An
/// edit leaves its names on a B-rep that keeps its producer's
/// ([`crate::topology::NamingScheme::Caller`]: one mirrored in place), and every kernel counts
/// its serials from 1: left as they are, another kernel may give the old serial to another
/// B-rep of the same operation, and one name then means a face of each
/// (tangency-labs/solidcraft#41204). Geometry owned under any other name is untouched, another
/// B-rep's and another object's of `b` included. So is another B-rep's name that carries
/// `serial` already: nothing tells it from `b`'s own, and nothing is known to leave one.
///
/// [`IdentitySlot::names_kept`]: crate::geom::context::IdentitySlot::names_kept
fn rename_kernel_owners(b: &mut Brep, old: u64, serial: u64) -> Result<()> {
    let was = |e: EntityRef, owner: ObjectRef| owner == topology_ref(old, e);
    rebind_geometry_owners_among(b, None, was, |e| topology_ref(serial, e))?;
    // a name recorded for an object whose geometry no longer has it
    let recorded: Vec<EntityRef> = b
        .geometry_owner_keys()
        .iter()
        .filter(|&(&e, &owner)| was(e, owner))
        .map(|(&e, _)| e)
        .collect();
    for e in recorded {
        b.set_geometry_owner_key(e, Some(topology_ref(serial, e)));
    }
    Ok(())
}

/// The context an edit's geometry identities come from: the one its notifications go
/// through (`env.context`), else the kernel's (nothing is notified then).
fn issuer<'c>(kernel: &'c mut Context, env: Option<&'c mut Context>) -> &'c mut Context {
    match env {
        Some(c) => c,
        None => kernel,
    }
}

/// Every topology object of `b` (not the B-rep itself), without collecting them: the
/// edit entry points walk this per call.
fn entities(b: &Brep) -> impl Iterator<Item = EntityRef> + '_ {
    let regions = b.regions().iter().map(|(x, _)| EntityRef::Region(x));
    let shells = b.shells().iter().map(|(x, _)| EntityRef::Shell(x));
    let faceuses = b.faceuses().iter().map(|(x, _)| EntityRef::Faceuse(x));
    let faces = b.faces().iter().map(|(x, _)| EntityRef::Face(x));
    let loopuses = b.loopuses().iter().map(|(x, _)| EntityRef::Loopuse(x));
    let loops = b.loops().iter().map(|(x, _)| EntityRef::Loop(x));
    let edgeuses = b.edgeuses().iter().map(|(x, _)| EntityRef::Edgeuse(x));
    let edges = b.edges().iter().map(|(x, _)| EntityRef::Edge(x));
    let vertexuses = b.vertexuses().iter().map(|(x, _)| EntityRef::Vertexuse(x));
    let vertices = b.vertices().iter().map(|(x, _)| EntityRef::Vertex(x));
    regions
        .chain(shells)
        .chain(faceuses)
        .chain(faces)
        .chain(loopuses)
        .chain(loops)
        .chain(edgeuses)
        .chain(edges)
        .chain(vertexuses)
        .chain(vertices)
}

/// The number of objects [`entities`] yields.
fn entity_count(b: &Brep) -> usize {
    b.regions().len()
        + b.shells().len()
        + b.faceuses().len()
        + b.faces().len()
        + b.loopuses().len()
        + b.loops().len()
        + b.edgeuses().len()
        + b.edges().len()
        + b.vertexuses().len()
        + b.vertices().len()
}

/// The refusal of a caller key in the kernel's reserved key range.
const RESERVED_KEY: SolidError = SolidError::InvalidInput {
    operation: "topology::brep::p3",
    reason: "a topology key of the caller is in the kernel's reserved key range",
};

/// The objects of each kind an edit of `b` may still allocate: the next `window` ids
/// (arenas only append, so new objects take exactly these).
fn prospective_entities(b: &Brep, window: usize) -> impl Iterator<Item = EntityRef> {
    let next =
        move |len: usize| (len..len.saturating_add(window)).map_while(|i| u32::try_from(i).ok());
    let regions = next(b.regions().len()).map(|i| EntityRef::Region(RegionId::from_index(i)));
    let shells = next(b.shells().len()).map(|i| EntityRef::Shell(ShellId::from_index(i)));
    let faceuses = next(b.faceuses().len()).map(|i| EntityRef::Faceuse(FaceuseId::from_index(i)));
    let faces = next(b.faces().len()).map(|i| EntityRef::Face(FaceId::from_index(i)));
    let loopuses = next(b.loopuses().len()).map(|i| EntityRef::Loopuse(LoopuseId::from_index(i)));
    let loops =
        next(b.loops().len()).map(|i| EntityRef::Loop(crate::topology::LoopId::from_index(i)));
    let edgeuses = next(b.edgeuses().len()).map(|i| EntityRef::Edgeuse(EdgeuseId::from_index(i)));
    let edges = next(b.edges().len()).map(|i| EntityRef::Edge(EdgeId::from_index(i)));
    let vertexuses =
        next(b.vertexuses().len()).map(|i| EntityRef::Vertexuse(VertexuseId::from_index(i)));
    let vertices = next(b.vertices().len()).map(|i| EntityRef::Vertex(VertexId::from_index(i)));
    regions
        .chain(shells)
        .chain(faceuses)
        .chain(faces)
        .chain(loopuses)
        .chain(loops)
        .chain(edgeuses)
        .chain(edges)
        .chain(vertexuses)
        .chain(vertices)
}

/// The number of objects of one kind any edit here allocates at most: the B-rep's own
/// count (`DeleteFace` splits at most that many shells), one per object of a B-rep it
/// reads (copies and merges), three per entry of an input list (`CopyVertices` makes a
/// shell, vertex use and vertex for every entry, repeated ones included, as upstream)
/// and a few for the wire makers.
fn allocation_window(b: &Brep, source: Option<&Brep>, inputs: usize) -> usize {
    let n = entity_count(b);
    let m = source.map_or(0, entity_count);
    n.saturating_add(m)
        .saturating_add(inputs.saturating_mul(3))
        .saturating_add(16)
}

/// Every key `key_of` gives `b`'s objects, those an edit may allocate
/// ([`prospective_entities`], `window` of each kind) and the B-rep's own
/// ([`p2::brep_ref`]) is a caller key (below [`crate::geom::context::KERNEL_KEY_BASE`]) or
/// the object's own kernel identity in `context`'s domain ([`topology_ref`] with `b`'s
/// serial there, as [`with_kernel_callbacks`] names them). So no topology object, old or
/// new, shares a key with a curve, nor with another B-rep's kernel-named objects.
///
/// # Errors
///
/// `InvalidInput` for any other key in the reserved range.
fn check_keys(
    context: &Context,
    b: &Brep,
    key_of: &dyn Fn(EntityRef) -> ObjectRef,
    window: usize,
) -> Result<()> {
    let serial = context.issued_brep_serial(b.notify_identity());
    let own = |e: EntityRef, key: ObjectKey| {
        !is_reserved_key(key) || serial.is_some_and(|s| topology_entity(s, key) == Some(e))
    };
    let all_own = entities(b).into_iter().all(|e| own(e, key_of(e).key))
        && prospective_entities(b, window)
            .into_iter()
            .all(|e| own(e, key_of(e).key))
        && own(brep_entity(), p2::brep_ref(b).key);
    if all_own {
        Ok(())
    } else {
        Err(RESERVED_KEY)
    }
}

/// Runs the edit `edit` of `b` under the caller's identities: `env.key_of` for `b`'s
/// objects and `source` for those of a B-rep it reads (copies or merges from), the
/// B-reps by their [`Brep::key`]. Refuses a key in the kernel's reserved range first,
/// for the objects the edit may create too ([`check_keys`]), then gives every object of both a default `SmTopology` record
/// unless the caller keeps one ([`seed_records`]), as every upstream object carries
/// one; records the caller keeps are used as they are.
///
/// # Errors
///
/// `InvalidInput` for a reserved key; those of `edit`.
fn with_caller_identities<R>(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    source: Option<(&Brep, &dyn Fn(EntityRef) -> ObjectRef)>,
    edit: impl FnOnce(&mut Kernel, &mut Brep, &mut NotifyEnv<'_>) -> Result<R>,
) -> Result<R> {
    with_caller_identities_for(k, b, env, source, 0, edit)
}

/// [`with_caller_identities`] for an edit that allocates per entry of an input list of
/// `inputs` entries ([`allocation_window`]).
pub(crate) fn with_caller_identities_for<R>(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    source: Option<(&Brep, &dyn Fn(EntityRef) -> ObjectRef)>,
    inputs: usize,
    edit: impl FnOnce(&mut Kernel, &mut Brep, &mut NotifyEnv<'_>) -> Result<R>,
) -> Result<R> {
    let serial = {
        let context = env.context.as_deref().unwrap_or(&k.context);
        context.issued_brep_serial(b.notify_identity())
    };
    let id = progress_id(b, serial, env.key_of);
    let instance = b.progress_tag();
    {
        let window = allocation_window(b, source.map(|(src, _)| src), inputs);
        let progress = (id.clone(), std::sync::Arc::clone(&instance));
        check_keys_once(env.records, progress, serial, b, env.key_of, window)?;
        if let Some((src, key_of)) = source {
            // (a source is read, never added to)
            let context = env.context.as_deref().unwrap_or(&k.context);
            check_keys(context, src, key_of, 0)?;
            // (the tally: every slot of the source scanned, and the source itself; no
            // prospective object, the window being 0)
            env.records
                .note_visits(slot_counts(src).iter().sum::<usize>().saturating_add(1));
        }
    }
    seed_records_once(env.records, (id, instance), b, env.key_of)?;
    if let Some((src, key_of)) = source {
        seed_records(env.records, src, key_of);
    }
    edit(k, b, env)
}

/// The kinds of topology object, in [`entities`]' order.
const KINDS: usize = 10;

/// The object of kind `kind` (in [`entities`]' order) at arena index `index`.
fn kind_entity(kind: usize, index: u32) -> EntityRef {
    match kind {
        0 => EntityRef::Region(RegionId::from_index(index)),
        1 => EntityRef::Shell(ShellId::from_index(index)),
        2 => EntityRef::Faceuse(FaceuseId::from_index(index)),
        3 => EntityRef::Face(FaceId::from_index(index)),
        4 => EntityRef::Loopuse(LoopuseId::from_index(index)),
        5 => EntityRef::Loop(crate::topology::LoopId::from_index(index)),
        6 => EntityRef::Edgeuse(EdgeuseId::from_index(index)),
        7 => EntityRef::Edge(EdgeId::from_index(index)),
        8 => EntityRef::Vertexuse(VertexuseId::from_index(index)),
        _ => EntityRef::Vertex(VertexId::from_index(index)),
    }
}

/// Whether the object of kind `kind` (in [`entities`]' order) at arena index `index`
/// is live (not a removed slot).
fn is_live(b: &Brep, kind: usize, index: u32) -> bool {
    match kind {
        0 => b.regions().get(RegionId::from_index(index)).is_some(),
        1 => b.shells().get(ShellId::from_index(index)).is_some(),
        2 => b.faceuses().get(FaceuseId::from_index(index)).is_some(),
        3 => b.faces().get(FaceId::from_index(index)).is_some(),
        4 => b.loopuses().get(LoopuseId::from_index(index)).is_some(),
        5 => b
            .loops()
            .get(crate::topology::LoopId::from_index(index))
            .is_some(),
        6 => b.edgeuses().get(EdgeuseId::from_index(index)).is_some(),
        7 => b.edges().get(EdgeId::from_index(index)).is_some(),
        8 => b.vertexuses().get(VertexuseId::from_index(index)).is_some(),
        _ => b.vertices().get(VertexId::from_index(index)).is_some(),
    }
}

/// The slot count of each kind, removed slots included (the next index of each).
fn slot_counts(b: &Brep) -> [usize; KINDS] {
    [
        b.regions().slot_count(),
        b.shells().slot_count(),
        b.faceuses().slot_count(),
        b.faces().slot_count(),
        b.loopuses().slot_count(),
        b.loops().slot_count(),
        b.edgeuses().slot_count(),
        b.edges().slot_count(),
        b.vertexuses().slot_count(),
        b.vertices().slot_count(),
    ]
}

/// The live-object count of each kind (what [`prospective_entities`] counts from).
fn live_counts(b: &Brep) -> [usize; KINDS] {
    [
        b.regions().len(),
        b.shells().len(),
        b.faceuses().len(),
        b.faces().len(),
        b.loopuses().len(),
        b.loops().len(),
        b.edgeuses().len(),
        b.edges().len(),
        b.vertexuses().len(),
        b.vertices().len(),
    ]
}

/// What a [`topo::NotifyRecords`]' progress for `b` is valid under: the B-rep's key,
/// its serial in the edit's context, and the key `key_of` gives the first index of
/// every kind (a caller's identities are a fixed function of kind and index).
fn progress_id(b: &Brep, serial: Option<u64>, key_of: &dyn Fn(EntityRef) -> ObjectRef) -> Vec<u64> {
    let mut id = vec![p2::brep_ref(b).key.0, serial.unwrap_or(u64::MAX)];
    id.extend((0..KINDS).map(|kind| key_of(kind_entity(kind, 0)).key.0));
    id
}

/// One past the last arena index (ids are `u32`).
const INDEX_END: usize = (u32::MAX as usize).saturating_add(1);

/// [`check_keys`] of `b` (no source) for one edit, deciding each arena index once
/// per store and B-rep value (`progress`: the [`progress_id`] and
/// [`Brep::progress_tag`]): an index's key depends on the index alone (`key_of`,
/// under the same id), so the objects and prospective indices the check covers are
/// the same, and only those not yet passed are asked. Those are the indices from
/// [`topo::SeedProgress::checked_to`] on, and the emptied slots below it that this
/// edit's window reaches (an index below it that was live then has passed, and an
/// emptied slot stays empty), so an edit asks its new objects and the window's
/// growth, not the whole B-rep. A refusal marks nothing.
fn check_keys_once(
    records: &mut topo::NotifyRecords,
    progress: (Vec<u64>, std::sync::Arc<()>),
    serial: Option<u64>,
    b: &Brep,
    key_of: &dyn Fn(EntityRef) -> ObjectRef,
    window: usize,
) -> Result<()> {
    let own = |e: EntityRef, key: ObjectKey| {
        !is_reserved_key(key) || serial.is_some_and(|s| topology_entity(s, key) == Some(e))
    };
    let progress = records
        .progress_for(progress.0, progress.1)
        .ok_or(RESERVED_KEY)?;
    // (the progress only moves once every index this edit covers has passed)
    let mut checked_to = progress.checked_to;
    let mut passed: Vec<(usize, usize)> = Vec::new();
    let mut skipped: Vec<(usize, usize)> = Vec::new();
    let mut visits = 0_usize;
    let kinds = live_counts(b)
        .into_iter()
        .zip(slot_counts(b))
        .zip(checked_to.iter_mut())
        .enumerate();
    for (kind, ((count, slots), to)) in kinds {
        let end = count.saturating_add(window).min(INDEX_END);
        let ask = |i: usize| {
            u32::try_from(i).is_ok_and(|index| {
                let e = kind_entity(kind, index);
                own(e, key_of(e).key)
            })
        };
        if let Some(unchecked) = progress.unchecked.get(kind) {
            for &i in unchecked.range(count..end) {
                if !ask(i) {
                    return Err(RESERVED_KEY);
                }
                passed.push((kind, i));
            }
        }
        let from = *to;
        *to = from.max(slots).max(end);
        visits = visits.saturating_add(to.saturating_sub(from));
        for i in from..*to {
            let covered = (count..end).contains(&i)
                || u32::try_from(i).is_ok_and(|index| is_live(b, kind, index));
            if !covered {
                // (an emptied slot outside the window)
                skipped.push((kind, i));
            } else if !ask(i) {
                return Err(RESERVED_KEY);
            }
        }
    }
    if !own(brep_entity(), p2::brep_ref(b).key) {
        return Err(RESERVED_KEY);
    }
    progress.checked_to = checked_to;
    // (the tally: the indices passed, where they were asked and where they leave the
    // unchecked set; the indices skipped; the B-rep's key)
    visits = visits
        .saturating_add(passed.len())
        .saturating_add(passed.len())
        .saturating_add(skipped.len())
        .saturating_add(1);
    for (kind, i) in passed {
        if let Some(unchecked) = progress.unchecked.get_mut(kind) {
            unchecked.remove(&i);
        }
    }
    for (kind, i) in skipped {
        if let Some(unchecked) = progress.unchecked.get_mut(kind) {
            unchecked.insert(i);
        }
    }
    records.note_visits(visits);
    Ok(())
}

/// [`seed_records`] of `b` for one edit, giving each live object its record once per
/// store and B-rep value (`progress`, as [`check_keys_once`]): records are only
/// removed through [`topo::NotifyRecords`]' own methods, which forget the progress,
/// and a live object below [`topo::SeedProgress::seeded_to`] was live, so seeded,
/// when the mark was set (arenas only append and empty slots for good). So only the
/// slots added since are visited, and the store ends exactly as a full seeding leaves
/// it.
fn seed_records_once(
    records: &mut topo::NotifyRecords,
    progress: (Vec<u64>, std::sync::Arc<()>),
    b: &Brep,
    key_of: &dyn Fn(EntityRef) -> ObjectRef,
) -> Result<()> {
    let brep_key = p2::brep_ref(b).key;
    let slots = slot_counts(b);
    let progress = records
        .progress_for(progress.0, progress.1)
        .ok_or(RESERVED_KEY)?;
    let from = progress.seeded_to;
    for (seeded_to, slots) in progress.seeded_to.iter_mut().zip(slots) {
        *seeded_to = slots.max(*seeded_to);
    }
    // (through the store's own methods, so a reset sees what was added)
    for (kind, (from, to)) in from.into_iter().zip(slots).enumerate() {
        records.note_visits(to.saturating_sub(from));
        for index in (from..to).map_while(|i| u32::try_from(i).ok()) {
            if is_live(b, kind, index) {
                records.or_default(key_of(kind_entity(kind, index)).key);
            }
        }
    }
    records.or_default(brep_key);
    records.note_visits(1);
    Ok(())
}

/// Lends the kernel context's notify callbacks and identity domain to a stand-in
/// context for `run` (`Context::lend_notify`; upstream notifies through the B-rep's
/// context, which a `&mut Kernel` edit cannot also borrow) and gives them back
/// afterwards, whatever `run` returns.
///
/// # Errors
///
/// `InvalidInput`, before anything changes, when they are already lent: a lent edit
/// nested in another would notify nobody, in another domain.
pub fn with_lent_context<R>(
    k: &mut Kernel,
    run: impl FnOnce(&mut Kernel, &mut Context) -> R,
) -> Result<R> {
    Context::with_lent_notifications(k, Context::default(), run)
}

/// Runs `edit` of `b` for a caller without identities of its own, notified through
/// `context`: `b`'s objects are named by their kernel identities ([`topology_ref`]
/// with `b`'s serial in `context`'s domain, [`notify_serial`]) and the B-rep by its
/// kernel key for the edit (`Brep::key` is restored afterwards, whatever the result),
/// with a default `SmTopology` record for every existing object of `b` from the start
/// (as every upstream object has one, so a notification sent before any p3 edit runs,
/// e.g. part 5's edge merge, finds the records it reads) and `b`'s own attributes
/// ([`Brep::add_attribute`]) under those identities, so the edit's notifications
/// propagate them as upstream's live on the objects; afterwards `b` gets back the
/// attributes left on its live objects, whatever the result (flags are not kept
/// between edits).
///
/// # Errors
///
/// Those of `edit`; `InvalidInput` for an exhausted identity domain.
pub(crate) fn kernel_named_edit<R>(
    k: &mut Kernel,
    context: &mut Context,
    b: &mut Brep,
    edit: impl FnOnce(&mut Kernel, &mut Brep, &mut NotifyEnv<'_>) -> Result<R>,
) -> Result<R> {
    let serial = notify_serial(context, b)?;
    let key_of = move |e: EntityRef| topology_ref(serial, e);
    let label = b.key();
    b.set_key(topology_ref(serial, brep_entity()).key);
    let mut records = std::mem::take(&mut k.notify_records);
    let scheme = KeyScheme {
        key_of: &key_of,
        entity_of: &|key| topology_entity(serial, key),
        brep_key: p2::brep_ref(b).key,
        serial: Some(serial),
    };
    reseed_records(&mut records, b, &scheme);
    let mut attributes = crate::geom::attribute::AttributeStore::default();
    // (not upstream) the B-rep's own attributes, under the edit's identities
    let seeded = p2::seed_brep_attributes(&mut attributes, b.take_attributes(), &key_of);
    let r = seeded.and_then(|()| {
        let mut env = NotifyEnv {
            records: &mut records,
            attributes: &mut attributes,
            context: Some(context),
            key_of: &key_of,
        };
        edit(k, b, &mut env)
    });
    // (not upstream: upstream's owners are pointers) the geometry the edit bound under
    // its kernel identities is owned by the B-rep's own once it ends, whatever the
    // result, so a B-rep whose scheme names its entities (`Notify`, `Arena`) keeps its
    // owners where `Brep::owner_identity` and the B-rep check look
    // (tangency-labs/solidcore#2115). A `Caller` B-rep keeps the keys its producer
    // recorded, and an `Unknown` one leaves naming to its caller.
    let naming = b.naming();
    let rebound = if matches!(
        naming,
        crate::topology::NamingScheme::Notify | crate::topology::NamingScheme::Arena
    ) {
        // (not upstream, #13844) only what was written since this value's last rebind under
        // `serial` can own geometry under these keys: that rebind left none (a scheme's
        // identity is never a kernel key, `TOPOLOGY_KEY_BASE`). Without that log, all of `b`.
        let written = b.geometry_written(serial);
        rebind_geometry_owners_among(
            b,
            written.as_ref(),
            |e, owner| owner == key_of(e),
            |e| crate::topology::scheme_owner_identity(naming, e),
        )
        .map(|asked| {
            k.work_counters.add_geometry_owner_visits(asked);
            b.mark_geometry_writes(serial);
        })
    } else {
        Ok(())
    };
    b.set_key(label);
    k.notify_records = records;
    let restored =
        p2::restore_decoded_attributes(b, attributes, &|key| topology_entity(serial, key));
    let r = r?;
    restored?;
    rebound?;
    Ok(r)
}

/// Rebinds the geometry `b`'s edges (their curves), edge uses (their UV trim curves) and
/// faces (their surfaces) own under one identity of the same entity (`from`) to another
/// (`to`), recording the new key (not upstream: upstream's owners are pointers, so an
/// owner has one identity). Geometry owned under any other identity is untouched.
///
/// # Errors
///
/// None in practice: the ids walked are `b`'s own.
pub fn rebind_geometry_owners(
    b: &mut Brep,
    session: impl Fn(EntityRef) -> ObjectRef,
    to: impl Fn(EntityRef) -> ObjectRef,
) -> Result<()> {
    rebind_geometry_owners_among(b, None, |e, owner| owner == session(e), to).map(drop)
}

/// [`rebind_geometry_owners`] asking only the edges, edge uses and faces in `among` (all of
/// `b`'s for `None`), which hold every one whose geometry's owner is a name `session` takes: the same
/// candidates in the same order (ascending ids, as the arenas'), so the same writes. Returns
/// how many it asked, for `Kernel::work_counters`.
///
/// # Errors
///
/// None in practice: the ids written are those of `b`'s live entities.
fn rebind_geometry_owners_among(
    b: &mut Brep,
    among: Option<&crate::topology::GeometryWritten>,
    session: impl Fn(EntityRef, ObjectRef) -> bool,
    to: impl Fn(EntityRef) -> ObjectRef,
) -> Result<u64> {
    // (not upstream) the candidates are found by reading, and only they are written (and
    // asked again), so an edit that bound nothing writes nothing: every edit of a stitch
    // ends here
    let owned = |e: EntityRef, owner: Option<ObjectRef>| owner.is_some_and(|o| session(e, o));
    let mut asked = 0;
    let edges = owned_ids(
        b.edges(),
        among.map(|w| &w.edges[..]),
        &mut asked,
        |id, edge| {
            edge.curve
                .as_ref()
                .is_some_and(|curve| owned(EntityRef::Edge(id), curve.owner()))
        },
    );
    for edge in edges {
        let e = EntityRef::Edge(edge);
        let new_owner = to(e);
        let rebound = b.edge_mut(edge)?.curve.as_mut().is_some_and(|curve| {
            let matched = owned(e, curve.owner());
            if matched {
                curve.set_owner(Some(new_owner), None);
            }
            matched
        });
        if rebound {
            b.set_geometry_owner_key(e, Some(new_owner));
        }
    }
    let edgeuses = owned_ids(
        b.edgeuses(),
        among.map(|w| &w.edgeuses[..]),
        &mut asked,
        |id, eu| {
            eu.uv_trim_curve
                .as_ref()
                .is_some_and(|curve| owned(EntityRef::Edgeuse(id), curve.owner()))
        },
    );
    for eu in edgeuses {
        let e = EntityRef::Edgeuse(eu);
        let new_owner = to(e);
        let rebound = b
            .edgeuse_mut(eu)?
            .uv_trim_curve
            .as_mut()
            .is_some_and(|curve| {
                let matched = owned(e, curve.owner());
                if matched {
                    curve.set_owner(Some(new_owner), None);
                }
                matched
            });
        if rebound {
            b.set_geometry_owner_key(e, Some(new_owner));
        }
    }
    let faces = owned_ids(
        b.faces(),
        among.map(|w| &w.faces[..]),
        &mut asked,
        |id, face| {
            face.surface
                .as_ref()
                .is_some_and(|surface| owned(EntityRef::Face(id), surface.owner()))
        },
    );
    for face in faces {
        let e = EntityRef::Face(face);
        let new_owner = to(e);
        let rebound = b.face_mut(face)?.surface.as_mut().is_some_and(|surface| {
            let matched = owned(e, surface.owner());
            if matched {
                surface.set_owner(Some(new_owner));
            }
            matched
        });
        if rebound {
            b.set_geometry_owner_key(e, Some(new_owner));
            b.sync_face_surface_tolerance(face)?;
        }
    }
    Ok(asked)
}

/// The ids of `arena`'s items for which `owned` holds, ascending: among `among` alone
/// (ascending; ids of no item skipped) when given, else among all. `asked` counts the ids
/// asked.
fn owned_ids<I: crate::topology::ArenaId + Copy, T>(
    arena: &crate::topology::Arena<I, T>,
    among: Option<&[I]>,
    asked: &mut u64,
    owned: impl Fn(I, &T) -> bool,
) -> Vec<I> {
    let count = among.map_or(arena.len(), <[I]>::len);
    *asked = asked.saturating_add(u64::try_from(count).unwrap_or(u64::MAX));
    match among {
        Some(ids) => ids
            .iter()
            .filter(|&&id| arena.get(id).is_some_and(|item| owned(id, item)))
            .copied()
            .collect(),
        None => arena
            .iter()
            .filter(|&(id, item)| owned(id, item))
            .map(|(id, _)| id)
            .collect(),
    }
}

/// Runs `edit` for a caller that keeps no notification state of its own (upstream's
/// objects carry it): through the kernel context's notify callbacks and identity
/// domain, lent for the edit and given back (`with_lent_context`), under the
/// kernel's identities (`kernel_named_edit`).
///
/// Not nestable: inside `edit`, notify through the `env` it is given. A
/// `with_kernel_callbacks` (or the healer's tracked edit) inside `edit` is refused.
///
/// # Errors
///
/// Those of `edit`; `InvalidInput` for a nested call (before anything changes) and for
/// an exhausted identity domain.
pub fn with_kernel_callbacks<R>(
    k: &mut Kernel,
    b: &mut Brep,
    edit: impl FnOnce(&mut Kernel, &mut Brep, &mut NotifyEnv<'_>) -> Result<R>,
) -> Result<R> {
    with_lent_context(k, |k, ctx| kernel_named_edit(k, ctx, b, edit))?
}

/// Readies `env`, the environment [`with_kernel_callbacks`] lent for `b`, for another edit
/// of `b` in the same scope: its records are the default ones of `b`'s objects as they now
/// are, as a scope of its own would start with ([`reseed_records`], so only what changed is
/// visited). A run of small edits of a large B-rep takes one scope and calls this before
/// each: opening a scope renames every attribute of the B-rep, and so does closing it.
pub(crate) fn ready_for_next_edit(b: &mut Brep, env: &mut NotifyEnv<'_>) {
    let Some(serial) = b.notify_serial() else {
        return;
    };
    let scheme = KeyScheme {
        key_of: &move |e| topology_ref(serial, e),
        entity_of: &move |key| topology_entity(serial, key),
        brep_key: p2::brep_ref(b).key,
        serial: Some(serial),
    };
    reseed_records(&mut *env.records, b, &scheme);
}

/// What [`edit_brep`] lends its edit: the notification environment and the traversal
/// marks that the lower-level topology operations take (`delete_face`,
/// `make_edge_in_face`, `stitch_faces`, ...). One set of marks serves the whole edit,
/// as marks are kept across calls under one context.
pub struct EditScope<'s, 'e> {
    /// The notification environment ([`with_kernel_callbacks`]'): the kernel's
    /// identities for the B-rep's objects, its context's callbacks and the B-rep's own
    /// attributes, given back when the edit ends.
    pub env: &'s mut NotifyEnv<'e>,
    /// The traversal marks.
    pub marks: Marks,
}

/// Runs `edit`, a composition of lower-level topology operations on `b`, in one scope
/// (not upstream: upstream's objects carry what a Rust caller must otherwise set up and
/// restore by hand):
///
/// - B-rep editing is enabled ([`Brep::set_editing_enabled`]) for the edit, and the
///   previous flag is restored afterwards;
/// - the notifications run as [`with_kernel_callbacks`] runs them, with `b`'s own
///   attributes carried through the edit and given back;
/// - [`EditScope::marks`] are made once for the edit;
/// - the cached topology fields are refreshed ([`Brep::refresh_cached_topology`])
///   before it returns, so they are true for the caller, as after a public operation.
///
/// All of this also happens when `edit` returns an error. Not nestable, as
/// [`with_kernel_callbacks`]: inside `edit`, pass the scope's `env` and `marks` on.
///
/// # Errors
///
/// Those of `edit`; those of [`with_kernel_callbacks`] (a nested call is refused before
/// anything changes).
pub fn edit_brep<R>(
    k: &mut Kernel,
    b: &mut Brep,
    edit: impl FnOnce(&mut Kernel, &mut Brep, &mut EditScope<'_, '_>) -> Result<R>,
) -> Result<R> {
    let editing = b.editing_enabled();
    b.set_editing_enabled(true);
    let r = with_kernel_callbacks(k, b, |k, b, env| {
        let mut scope = EditScope {
            env,
            marks: Marks::default(),
        };
        edit(k, b, &mut scope)
    });
    b.set_editing_enabled(editing);
    b.refresh_cached_topology();
    r
}

/// `SmApiBrepCopy`: a copy of `brep` that preserves its surface types (the copy
/// constructor without maps, `bAddAnalytics = FALSE`). `source_key` is the
/// notification identity of `brep`'s objects (see [`copy_brep`]).
///
/// (not upstream: upstream's attributes live on the objects.) `brep`'s own attributes
/// ([`Brep::add_attribute`]) go to the copy as the copy's `SM_NO_COPY` notifications
/// carry them (SMLib's `Copy` handler: copy and reference attributes are passed on,
/// temporary ones are not); the copy owns the attributes its objects end with, also
/// those the caller seeded in `env`. `env.attributes` keeps the copy's lists, but not
/// `brep`'s, which are lent for the copy only (a standalone attribute of `brep`
/// stays there without users).
///
/// Each naming must give distinct objects distinct keys where they carry attributes
/// ([`crate::topology::loopuse::notify_ref`] does; [`Brep::owner_identity`] outside the
/// notification scheme does not: a face, an edge and a vertex of one index share a key).
/// (not upstream) The two namings may coincide (both `notify_ref`, the B-rep's own
/// naming): the source is then named in a private domain for the copy, so its lists
/// and records are not the copy's.
///
/// # Errors
///
/// `SM_ERR_INVALID_INPUT` for no B-rep; `InvalidInput` (before anything changes) when
/// `source_key` gives two objects of `brep` the key of one of its attribute lists, and
/// (after the copy) when `env.key_of` gives two of the copy's objects the key of one of
/// their lists; those of [`copy_brep`].
pub fn api_brep_copy(
    k: &mut Kernel,
    env: &mut NotifyEnv<'_>,
    brep: Option<&Brep>,
    source_key: &dyn Fn(EntityRef) -> ObjectRef,
) -> Result<Brep> {
    api_brep_copy_mapped(k, env, brep, source_key, None, None)
}

/// [`api_brep_copy`], with optional maps from copy to source and from source to copy.
fn api_brep_copy_mapped(
    k: &mut Kernel,
    env: &mut NotifyEnv<'_>,
    brep: Option<&Brep>,
    source_key: &dyn Fn(EntityRef) -> ObjectRef,
    copy_map: Option<&mut CopyBrepMap<EntityRef>>,
    reverse_map: Option<&mut CopyBrepMap<EntityRef>>,
) -> Result<Brep> {
    let Some(brep) = brep else {
        return Err(SolidError::topology(OP, TopologyFailure::NoBrepGiven));
    };
    // (not upstream: upstream names objects by their addresses) a source naming that
    // gives `brep`'s objects the keys `env.key_of` gives them names the copy's objects
    // too (the copy is built with `brep`'s arena ids), so source and copy would share
    // records and attribute lists. The copy then names the source in a private
    // domain, with the caller's records of the source copied there and dropped after.
    let live = p2::live_entities(brep);
    let shift = private_source_shift(&live, source_key, env.key_of)?;
    let shifted = |e: EntityRef| {
        let r = source_key(e);
        ObjectRef {
            type_code: r.type_code,
            key: ObjectKey(r.key.0 + shift.unwrap_or(0)),
        }
    };
    let source: &dyn Fn(EntityRef) -> ObjectRef = if shift.is_some() {
        &shifted
    } else {
        source_key
    };
    if shift.is_some() {
        for &e in &live {
            if let Some(&r) = env.records.get(&source_key(e).key) {
                env.records.insert(shifted(e).key, r);
            }
        }
    }
    // (not upstream) lend `brep`'s own attributes to the copy under `source`
    let lent_keys: std::collections::BTreeSet<ObjectKey> = brep
        .attribute_store()
        .attributed_objects()
        .into_iter()
        .filter_map(crate::topology::loopuse::entity_of_notify_key)
        .map(|e| source(e).key)
        .collect();
    // an object of `brep` sharing a lent list's key would pass that list to its copy
    p2::distinct_listed_keys(brep, source, &|key| lent_keys.contains(&key), OP)?;
    let before: Vec<(ObjectKey, usize)> = lent_keys
        .iter()
        .map(|&key| (key, env.attributes.attributes(key).len()))
        .collect();
    p2::seed_brep_attributes(env.attributes, brep.attribute_store().clone(), source)?;
    // the handles the lend added, taken back exactly after the copy
    let lent: Vec<(ObjectKey, Vec<AttributeHandle>)> = before
        .into_iter()
        .map(|(key, n)| {
            (
                key,
                env.attributes.attributes(key).into_iter().skip(n).collect(),
            )
        })
        .collect();
    let copy = copy_brep(k, env, brep, source, copy_map, reverse_map, true, false);
    for (key, handles) in lent {
        for h in handles {
            env.attributes.remove_attribute(key, h, false)?;
        }
    }
    if shift.is_some() {
        for &e in &live {
            env.records.remove(&shifted(e).key);
        }
    }
    let mut copy = copy?;
    p2::restore_keyed_attributes(&mut copy, env.attributes, env.key_of)?;
    // (not upstream: the port's cached topology fields, true for the caller)
    copy.refresh_cached_topology();
    Ok(copy)
}

/// `SmApiBrepCopy(pBrep, rpResult)` for a caller without notification state of its
/// own: a standalone copy of `brep` that owns its topology and geometry, as a body
/// built by [`new_brep`] and the primitives does, with `brep`'s surface types kept (the
/// copy constructor without maps, `bAddAnalytics = FALSE`). Mutating, transforming or
/// querying the copy never touches `brep`, and `brep` keeps its own attributes.
///
/// The copy's objects are named the B-rep's own way ([`NamingScheme::Notify`],
/// [`crate::topology::loopuse::notify_ref`]), as a freshly built body's are, so it
/// combines with other bodies (booleans, merges) exactly as two primitives do and
/// [`check_brep`](crate::topology::brep::validation::check_brep) checks its owners
/// under that naming. `brep`'s own attributes ([`Brep::add_attribute`]) go to the
/// copy as their [`Behavior`](crate::geom::attribute::Behavior) says (SMLib's `Copy`
/// handler: copy and reference attributes are passed on, temporary ones are not); the
/// copy owns them.
///
/// (not upstream) Upstream's copy is notified through the B-rep's context; this copy
/// keeps no records and notifies no callbacks (as the arena-only copies of the
/// boolean list operands, `boolean::merge::p3`), so it may run inside any edit. A
/// caller that needs the copy's notifications or names its bodies itself uses
/// [`api_brep_copy`] with its [`NotifyEnv`].
///
/// [`NamingScheme::Notify`]: crate::topology::NamingScheme::Notify
///
/// # Errors
///
/// Those of [`api_brep_copy`] (the two namings are the B-rep's own and never share an
/// attribute key).
pub fn brep_copy(k: &mut Kernel, brep: &Brep) -> Result<Brep> {
    brep_copy_into(k, brep, None, None)
}

/// [`brep_copy`] and the copy of each of `brep`'s entities: the copy's ids are its own
/// (numbered as it is built, not `brep`'s), so a caller holding `brep`'s ids maps them through
/// this, never by id or by place in a list.
///
/// # Errors
///
/// Those of [`brep_copy`].
pub fn brep_copy_mapped(k: &mut Kernel, brep: &Brep) -> Result<(Brep, CopyBrepMap<EntityRef>)> {
    let mut map = CopyBrepMap::default();
    let copy = brep_copy_into(k, brep, None, Some(&mut map))?;
    Ok((copy, map))
}

/// [`brep_copy`] and a map from each copied entity to its source entity.
///
/// # Errors
///
/// Those of [`brep_copy`].
pub fn brep_copy_with_source_map(
    k: &mut Kernel,
    brep: &Brep,
) -> Result<(Brep, CopyBrepMap<EntityRef>)> {
    let mut map = CopyBrepMap::new();
    let copy = brep_copy_into(k, brep, Some(&mut map), None)?;
    Ok((copy, map))
}

/// What [`brep_copy_into`] adds to a source object's key: past every key of
/// [`notify_ref`](crate::topology::loopuse::notify_ref) (kinds 0 to 10 above 32 bits of index),
/// below the kernel's reserved range, as [`private_source_shift`] picks it.
const PRIVATE_SOURCE: u64 = 1 << 44;

fn brep_copy_into(
    k: &mut Kernel,
    brep: &Brep,
    copy_map: Option<&mut CopyBrepMap<EntityRef>>,
    reverse_map: Option<&mut CopyBrepMap<EntityRef>>,
) -> Result<Brep> {
    use crate::topology::loopuse::{entity_of_notify_key, notify_ref};
    let mut state = p2::ArenaNotifyState::default();
    let mut env = state.env(None);
    // both B-reps under their own naming: the source is named in a private domain for the
    // copy, as `api_brep_copy_mapped` does, so its attribute lists stay its own
    let source = |e: EntityRef| {
        let r = notify_ref(e);
        ObjectRef {
            type_code: r.type_code,
            key: ObjectKey(r.key.0 + PRIVATE_SOURCE),
        }
    };
    p2::seed_brep_attributes(env.attributes, brep.attribute_store().clone(), &source)?;
    // the lists lent to the copy, taken back exactly after it
    let lent: Vec<(ObjectKey, Vec<AttributeHandle>)> = env
        .attributes
        .attributed_objects()
        .into_iter()
        .map(|key| (key, env.attributes.attributes(key)))
        .collect();
    let mut copy = copy_brep_listed(
        k,
        &mut env,
        brep,
        &source,
        copy_map,
        reverse_map,
        false,
        true,
    )?;
    for (key, handles) in lent {
        for h in handles {
            state.attributes.remove_attribute(key, h, false)?;
        }
    }
    // where no object of the copy has a list, the copy has no store: an attribute of `brep`
    // that no object lists stays `brep`'s
    if state.attributes.attributed_objects().is_empty() {
        state.attributes = crate::geom::attribute::AttributeStore::default();
    }
    // (a list of the B-rep itself is not carried: it is none of the live objects)
    p2::restore_decoded_attributes(&mut copy, state.attributes, &|key| {
        entity_of_notify_key(key).filter(|e| !matches!(e, EntityRef::Brep(_)))
    })?;
    copy.refresh_cached_topology();
    // (not upstream) `copy_brep` records every geometry owner under `env.key_of`,
    // which is the Notify scheme's own identity: the copy is named as a fresh body
    copy.set_naming(crate::topology::NamingScheme::Notify);
    Ok(copy)
}

/// The shift [`api_brep_copy`] moves `source_key`'s keys by when they meet the keys
/// `key_of` gives the same objects of the source (`live`), which the copy's objects
/// get: the first multiple of `1 << 44` that moves every source key off them and
/// stays below the kernel's reserved range; `None` when the namings are disjoint.
///
/// # Errors
///
/// `InvalidInput` when no such shift exists.
pub(crate) fn private_source_shift(
    live: &[EntityRef],
    source_key: &dyn Fn(EntityRef) -> ObjectRef,
    key_of: &dyn Fn(EntityRef) -> ObjectRef,
) -> Result<Option<u64>> {
    use std::collections::BTreeSet;
    let source: BTreeSet<u64> = live.iter().map(|&e| source_key(e).key.0).collect();
    let copy: BTreeSet<u64> = live.iter().map(|&e| key_of(e).key.0).collect();
    if source.is_disjoint(&copy) {
        return Ok(None);
    }
    for m in 1..64_u64 {
        let shift = m << 44;
        let clear = source.iter().all(|&key| {
            key.checked_add(shift)
                .is_some_and(|moved| !is_reserved_key(ObjectKey(moved)) && !copy.contains(&moved))
        });
        if clear {
            return Ok(Some(shift));
        }
    }
    Err(SolidError::invalid_input(
        OP,
        "no private domain for the source's names",
    ))
}

/// Identities and optional separate notification context of a copy's source.
/// `None` means the source shares the destination's notification context.
pub struct CopySource<'a> {
    /// Source topology identities; arena ids alone are not object identities.
    pub key_of: &'a dyn Fn(EntityRef) -> ObjectRef,
    /// Source callbacks when the bodies belong to distinct contexts.
    pub context: Option<&'a mut Context>,
}

/// `CopyVertices`: copies each vertex of `src` into `dest` as a shell vertex of its
/// infinite region at the same point, reporting each copy (`SM_NO_COPY`, which carries
/// the flags, user values and attributes to the copy). Returns the new vertices
/// (`pNewVertices`). `env` notifies `dest`'s objects under `env.key_of`; `source_key`
/// is the identity of `src`'s (the two B-reps' ids overlap).
///
/// # Errors
///
/// Those of `SmBrep::MakeShellVertex` ([`super::p9::make_shell_vertex`]);
/// [`SolidError::NotFound`] for a dangling id; `InvalidInput` for a caller key in the
/// kernel's reserved range.
pub fn copy_vertices(
    k: &mut Kernel,
    src: &Brep,
    vertices: &[VertexId],
    dest: &mut Brep,
    env: &mut NotifyEnv<'_>,
    source_key: &dyn Fn(EntityRef) -> ObjectRef,
) -> Result<Vec<VertexId>> {
    copy_vertices_with_context(
        k,
        src,
        vertices,
        dest,
        env,
        CopySource {
            key_of: source_key,
            context: None,
        },
    )
}

/// [`copy_vertices`] with the source's own callbacks when its context differs.
pub fn copy_vertices_with_context(
    k: &mut Kernel,
    src: &Brep,
    vertices: &[VertexId],
    dest: &mut Brep,
    env: &mut NotifyEnv<'_>,
    source: CopySource<'_>,
) -> Result<Vec<VertexId>> {
    let inputs = vertices.len();
    with_caller_identities_for(
        k,
        dest,
        env,
        Some((src, source.key_of)),
        inputs,
        |_, dest, env| copy_vertices_in(src, source, vertices, dest, env),
    )
}

/// [`copy_vertices`] once the identities are checked and seeded.
fn copy_vertices_in(
    src: &Brep,
    mut source: CopySource<'_>,
    vertices: &[VertexId],
    dest: &mut Brep,
    env: &mut NotifyEnv<'_>,
) -> Result<Vec<VertexId>> {
    let mut out = Vec::new();
    // for every vertex - copy as Shell vertex
    for &v in vertices {
        let coords = vertex::point(src, v)?;
        let inf = dest.infinite_region();

        // make new ShellVertex
        let (_, new_v) = make_shell_vertex(dest, inf, coords, env)?;

        // inform the public - propogate attributes and report copy
        let this = (source.key_of)(EntityRef::Vertex(v));
        let to = (env.key_of)(EntityRef::Vertex(new_v));
        notify_copy_with_context(
            env,
            source.context.as_deref_mut(),
            this,
            Some(to),
            Some(p2::brep_ref(dest)),
            Some(p2::brep_ref(src)),
        )?;
        out.push(new_v);
    }
    Ok(out)
}

// ---- MergeBrep ----------------------------------------------------------------------------------

/// `pFrom->Notify(SM_NO_COPY, pTo, data2, data3)`: every topology `Notify` override
/// (`SmFace::Notify` of `topology.face_p3` included) passes a copy straight to
/// `SmTopology::Notify`, which carries the flags and user values of `this` to `to`
/// (resetting its marks) and then the attributes and callbacks (`SmAObject`).
/// `Notify` is `void`: only the errors of [`ignore_soft`] propagate.
pub(crate) fn notify_copy_with_context(
    env: &mut NotifyEnv<'_>,
    source_context: Option<&mut Context>,
    this: ObjectRef,
    to: Option<ObjectRef>,
    data2: Option<ObjectRef>,
    data3: Option<ObjectRef>,
) -> Result<()> {
    // (a new object's SmTopology constructor makes its record; an object the caller
    // keeps no record for has the constructor's values)
    for key in core::iter::once(this.key).chain(to.map(|t| t.key)) {
        env.records.or_default(key);
    }
    ignore_soft(topo::notify(
        &mut *env.records,
        &mut *env.attributes,
        match source_context {
            Some(context) => Some(context),
            None => env.context.as_deref_mut(),
        },
        NotifyOperation::Copy,
        this,
        to,
        data2,
        data3,
    ))
}

/// The copy recorded for `from` cast to the expected kind.
fn mapped<T>(
    from: EntityRef,
    map: &p1::ObjectMap,
    cast: impl Fn(EntityRef) -> Option<T>,
) -> Option<T> {
    p1::get_object_map(from, map).and_then(cast)
}

const fn as_region(e: EntityRef) -> Option<RegionId> {
    match e {
        EntityRef::Region(r) => Some(r),
        _ => None,
    }
}

const fn as_shell(e: EntityRef) -> Option<ShellId> {
    match e {
        EntityRef::Shell(s) => Some(s),
        _ => None,
    }
}

const fn as_loopuse(e: EntityRef) -> Option<LoopuseId> {
    match e {
        EntityRef::Loopuse(x) => Some(x),
        _ => None,
    }
}

const fn as_edgeuse(e: EntityRef) -> Option<EdgeuseId> {
    match e {
        EntityRef::Edgeuse(x) => Some(x),
        _ => None,
    }
}

const fn as_vertexuse(e: EntityRef) -> Option<VertexuseId> {
    match e {
        EntityRef::Vertexuse(x) => Some(x),
        _ => None,
    }
}

const fn as_faceuse(e: EntityRef) -> Option<FaceuseId> {
    match e {
        EntityRef::Faceuse(x) => Some(x),
        _ => None,
    }
}

/// `MergeBrep`: adds a copy of `other`'s topology graph (regions except the infinite
/// one, which is mapped onto this B-rep's, shells, faces, loops, edges, vertices and
/// their uses, with copies of the surfaces, curves and UV trim curves) to `b`, without
/// intersection or coincidence checks. Surfaces are copied with
/// `CopyAndAddAnalytics` when `add_analytics` (upstream default `TRUE`), else with
/// `Copy`. Every new object is reported (`SM_NO_COPY`) once the graph is complete.
/// `copy_map` gets copy to source, `reverse_map` source to copy (`sm_SetObjectMap`).
/// `env` notifies `b`'s objects under `env.key_of`; `source_key` is the identity of
/// `other`'s (the two B-reps' ids overlap).
///
/// # Errors
///
/// [`SolidError::Unported`] from the geometry copies (`SmCone::IsNurbSurfaceCone`,
/// `surface.cone_p2`, when analytics are added) and those of the copies (`SER`);
/// `SM_ERR_NULL_POINTER` for a UV trim curve that is not a kind of `SmBSplineCurve`
/// (`NER` after `SM_CAST_PTR`); [`SolidError::NotFound`] / [`SolidError::InvalidInput`]
/// for a dangling id or a null pointer upstream dereferences, `InvalidInput` for a
/// caller key in the kernel's reserved range.
#[allow(clippy::too_many_arguments)]
pub fn merge_brep(
    k: &mut Kernel,
    env: &mut NotifyEnv<'_>,
    b: &mut Brep,
    other: &Brep,
    source_key: &dyn Fn(EntityRef) -> ObjectRef,
    copy_map: Option<&mut CopyBrepMap<EntityRef>>,
    reverse_map: Option<&mut CopyBrepMap<EntityRef>>,
    add_analytics: bool,
) -> Result<()> {
    merge_brep_with_context(
        k,
        env,
        b,
        other,
        CopySource {
            key_of: source_key,
            context: None,
        },
        copy_map,
        reverse_map,
        add_analytics,
        None,
    )
}

/// (not upstream, WR-24294) The region of `b` its opening lies in, for
/// [`merge_brep_with_context`]'s `outside`: the one that holds the open edges left where faces of
/// a closed shell were deleted. Deleting a face joins the regions on its two sides and keeps the
/// infinite or the void one ([`delete_face`]), so the faces round the opening have both sides in
/// one region: the infinite one where the shell was the body's outer one, a cavity's where it was
/// that cavity's. Faces that are to close the opening go into that region: put into the infinite
/// one, their vertices share no region with a cavity's opening, and the stitch cannot glue them
/// ([`TopologyFailure::VerticesShareNoRegion`]). `None` where no edge is open, or where the open
/// edges lie in more than one region: the merge then takes the infinite region, as upstream.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id.
pub fn opening_region(b: &Brep) -> Result<Option<RegionId>> {
    let mut region = None;
    for edge in p1::edges(b, None)? {
        if !eu1::edge_is_lamina(b, edge)? {
            continue;
        }
        let Some(edgeuse) = eu1::primary_edgeuse(b, edge)? else {
            continue;
        };
        let Some(shell) = eu1::shell(b, edgeuse)? else {
            continue;
        };
        let here = eu1::shell_region(b, shell)?;
        match region {
            None => region = Some(here),
            Some(seen) if seen != here => return Ok(None),
            Some(_) => {}
        }
    }
    Ok(region.flatten())
}

/// [`merge_brep`] with source callbacks resolved independently of the destination.
///
/// `outside` (not upstream) is the region of `b` that `other`'s infinite region is
/// mapped onto: the void the merged faces' outer sides face. `None` is `b`'s infinite
/// region, as upstream. Faces that close an opening in a cavity's shell go into the cavity's
/// region ([`opening_region`]): a fillet's on the edges of a cavity
/// (`blend::fillet_executive::session::original_merge`), and the faces rebuilt round the corners
/// of a hollow (`offset::offset_executive::tube_pinch::corners`).
#[allow(clippy::too_many_arguments)]
pub fn merge_brep_with_context(
    k: &mut Kernel,
    env: &mut NotifyEnv<'_>,
    b: &mut Brep,
    other: &Brep,
    source: CopySource<'_>,
    copy_map: Option<&mut CopyBrepMap<EntityRef>>,
    reverse_map: Option<&mut CopyBrepMap<EntityRef>>,
    add_analytics: bool,
    outside: Option<RegionId>,
) -> Result<()> {
    with_caller_identities(k, b, env, Some((other, source.key_of)), |k, b, env| {
        merge_brep_lending(
            k,
            env,
            b,
            other,
            source,
            copy_map,
            reverse_map,
            add_analytics,
            outside,
        )
    })
}

/// (not upstream: upstream's attributes live on the objects `MergeBrep` copies, so the
/// copies' `SM_NO_COPY` notifications carry them.) [`merge_brep_in`] with `other`'s own
/// attributes ([`Brep::add_attribute`]) lent to the merge under the source naming, as
/// [`api_brep_copy`] lends them (in a private domain when the source naming gives
/// `other`'s objects the keys `env.key_of` gives them), taken back after it; the lists
/// the notifications gave the merged-in objects then join `b`'s own store. `env` keeps
/// those lists too, and `b`'s objects from before the merge keep theirs as they were.
/// Nothing is lent when `other` has no own lists, or when `env` already holds lists
/// under the source naming of `other`'s listed objects (a caller that seeded them,
/// whose own give-back then names `b`'s lists).
#[allow(clippy::too_many_arguments)]
fn merge_brep_lending(
    k: &Kernel,
    env: &mut NotifyEnv<'_>,
    b: &mut Brep,
    other: &Brep,
    source: CopySource<'_>,
    copy_map: Option<&mut CopyBrepMap<EntityRef>>,
    reverse_map: Option<&mut CopyBrepMap<EntityRef>>,
    add_analytics: bool,
    outside: Option<RegionId>,
) -> Result<()> {
    let source_key = source.key_of;
    let live = p2::live_entities(other);
    let shift = private_source_shift(&live, source_key, env.key_of)?;
    let own_listed: Vec<EntityRef> = other
        .attribute_store()
        .attributed_objects()
        .into_iter()
        .filter_map(crate::topology::loopuse::entity_of_notify_key)
        .collect();
    // a caller that keeps `other`'s lists in `env` itself, under the source naming (the
    // primitive model, `boolean::merge`'s `combine_brep`), carries them already: nothing
    // is lent, and `b`'s own store is that caller's to give back
    let kept = shift.is_none()
        && own_listed
            .iter()
            .any(|&e| !env.attributes.attributes(source_key(e).key).is_empty());
    if own_listed.is_empty() || kept {
        return merge_brep_in(
            k,
            env,
            b,
            other,
            source,
            copy_map,
            reverse_map,
            add_analytics,
            outside,
            false,
        );
    }
    let shifted = |e: EntityRef| {
        let r = source_key(e);
        ObjectRef {
            type_code: r.type_code,
            key: ObjectKey(r.key.0 + shift.unwrap_or(0)),
        }
    };
    let named: &dyn Fn(EntityRef) -> ObjectRef = if shift.is_some() {
        &shifted
    } else {
        source_key
    };
    if shift.is_some() {
        for &e in &live {
            if let Some(&r) = env.records.get(&source_key(e).key) {
                env.records.insert(shifted(e).key, r);
            }
        }
    }
    let lent_keys: std::collections::BTreeSet<ObjectKey> =
        own_listed.iter().map(|&e| named(e).key).collect();
    // an object of `other` sharing a lent list's key would pass that list to its copy
    p2::distinct_listed_keys(other, named, &|key| lent_keys.contains(&key), OP)?;
    let before: Vec<(ObjectKey, usize)> = lent_keys
        .iter()
        .map(|&key| (key, env.attributes.attributes(key).len()))
        .collect();
    p2::seed_brep_attributes(env.attributes, other.attribute_store().clone(), named)?;
    // the handles the lend added, taken back exactly after the merge
    let lent: Vec<(ObjectKey, Vec<AttributeHandle>)> = before
        .into_iter()
        .map(|(key, n)| {
            (
                key,
                env.attributes.attributes(key).into_iter().skip(n).collect(),
            )
        })
        .collect();
    let existing: std::collections::BTreeSet<EntityRef> =
        p2::live_entities(b).into_iter().collect();
    let merged = merge_brep_in(
        k,
        env,
        b,
        other,
        CopySource {
            key_of: named,
            context: source.context,
        },
        copy_map,
        reverse_map,
        add_analytics,
        outside,
        false,
    );
    for (key, handles) in lent {
        for h in handles {
            env.attributes.remove_attribute(key, h, false)?;
        }
    }
    if shift.is_some() {
        for &e in &live {
            env.records.remove(&shifted(e).key);
        }
    }
    merged?;
    // the merged-in objects' lists, from the merge's store into `b`'s own
    let new: std::collections::BTreeMap<ObjectKey, EntityRef> = p2::live_entities(b)
        .into_iter()
        .filter(|e| !existing.contains(e))
        .map(|e| ((env.key_of)(e).key, e))
        .collect();
    if new.is_empty() || env.attributes.attributed_objects().is_empty() {
        return Ok(());
    }
    let mut store = env.attributes.clone();
    store.retain_rekeyed(&|key| {
        new.get(&key)
            .map(|&e| crate::topology::loopuse::notify_ref(e).key)
    })?;
    store.retain_listed();
    let mut own = b.take_attributes();
    let absorbed = own.absorb(store, &Ok::<ObjectKey, SolidError>);
    b.set_attributes(own);
    absorbed
}

/// [`merge_brep`] once the identities are checked and seeded.
#[allow(clippy::too_many_lines, clippy::too_many_arguments)]
fn merge_brep_in(
    k: &Kernel,
    env: &mut NotifyEnv<'_>,
    b: &mut Brep,
    other: &Brep,
    mut source: CopySource<'_>,
    mut copy_map: Option<&mut CopyBrepMap<EntityRef>>,
    mut reverse_map: Option<&mut CopyBrepMap<EntityRef>>,
    add_analytics: bool,
    outside: Option<RegionId>,
    listed_only: bool,
) -> Result<()> {
    let source_key = source.key_of;
    let mut map = p1::ObjectMap::new();
    let set = |orig: EntityRef,
               copy: EntityRef,
               map: &mut p1::ObjectMap,
               cm: &mut Option<&mut CopyBrepMap<EntityRef>>,
               rm: &mut Option<&mut CopyBrepMap<EntityRef>>| {
        p1::set_object_map(orig, Some(copy), map, cm.as_deref_mut(), rm.as_deref_mut());
    };

    // We need to copy everything except the infinite region.
    // (not upstream) `outside`, when given, takes the place of this B-rep's infinite
    // region: the void the merged faces face.
    let my_inf = match outside {
        Some(region) => {
            b.region(region)?;
            Some(region)
        }
        None => b.infinite_region(),
    };
    let other_inf = other.infinite_region();

    // process Regions and shells
    // Map the infintite regions of the Breps.
    if let Some(o) = other_inf {
        p1::set_object_map(
            EntityRef::Region(o),
            my_inf.map(EntityRef::Region),
            &mut map,
            copy_map.as_deref_mut(),
            reverse_map.as_deref_mut(),
        );
    }
    let regions = p1::regions(other, None)?;
    for &r in &regions {
        let new_r = if let Some(x) = mapped(EntityRef::Region(r), &map, as_region) {
            x
        } else {
            let x = b.add_region_record(Region::default())?;
            set(
                EntityRef::Region(r),
                EntityRef::Region(x),
                &mut map,
                &mut copy_map,
                &mut reverse_map,
            );
            b.post_insert_region(x)?;
            x
        };

        // copy IsVoid state from old to new region
        copy_region_void_flag(b, new_r, other, r)?;

        // for every ThisRegion->shell
        for s in region_shells(other, r)? {
            let new_s = b.add_shell_record(crate::topology::Shell {
                region: Some(new_r),
                ..crate::topology::Shell::default()
            })?;
            set(
                EntityRef::Shell(s),
                EntityRef::Shell(new_s),
                &mut map,
                &mut copy_map,
                &mut reverse_map,
            );
            // set up new Shell (SE upstream: PostInsert cannot fail there; here only on
            // a corrupt list)
            shell::region_post_insert_shell(b, new_r, new_s)?;
            let ty = other.shell(s)?.shell_type;
            set_shell_type(b, new_s, ty)?;
        }
    }

    // for faces and their loops
    let faces = p1::faces(other, None)?;
    // Faces whose surface kind changes under `add_analytics` may change UV
    // parameterisation, so their surface-dependent gap caches are left reset.
    let mut reparameterized_faces = std::collections::BTreeSet::new();
    for &f in &faces {
        let fu1 = other
            .face(f)?
            .faceuse
            .ok_or(null_deref("face without face use"))?;
        let fu2 = other
            .faceuse(fu1)?
            .mate
            .ok_or(null_deref("face use without mate"))?;

        // Allocate new face and faceuses
        let new_f = b.add_face_record(crate::topology::Face::new(ShellId::from_index(0)))?;
        let new_fu1 = b.add_faceuse_record(crate::topology::Faceuse::default())?;
        let new_fu2 = b.add_faceuse_record(crate::topology::Faceuse::default())?;
        // (add_face_record joined the face list; upstream's PostInsert below)
        b.remove_from_face_list(new_f);

        // Relate the Faces and Faceuses.
        set(
            EntityRef::Face(f),
            EntityRef::Face(new_f),
            &mut map,
            &mut copy_map,
            &mut reverse_map,
        );
        set(
            EntityRef::Faceuse(fu1),
            EntityRef::Faceuse(new_fu1),
            &mut map,
            &mut copy_map,
            &mut reverse_map,
        );
        set(
            EntityRef::Faceuse(fu2),
            EntityRef::Faceuse(new_fu2),
            &mut map,
            &mut copy_map,
            &mut reverse_map,
        );

        // Set Copy Face data
        let src_face = other.face(f)?;
        let face_surf = src_face
            .surface
            .as_ref()
            .ok_or(null_deref("face without surface"))?;
        let mut new_surface = if add_analytics {
            face_surf.copy_and_add_analytics(k)?
        } else {
            face_surf.copy(k)?
        };
        if add_analytics
            && core::mem::discriminant(face_surf.kind())
                != core::mem::discriminant(new_surface.kind())
        {
            reparameterized_faces.insert(f);
        }
        let owner = (env.key_of)(EntityRef::Face(new_f));
        *new_surface.owner_mut() = Some(owner);
        let (rect, dom, ftol) = (
            src_face.rectangular_trim,
            src_face.uv_domain,
            src_face.tolerance,
        );
        {
            let nf = b.face_mut(new_f)?;
            nf.rectangular_trim = rect;
            nf.surface = Some(new_surface);
            nf.uv_domain = dom;
            nf.tolerance = ftol;
        }

        b.set_geometry_owner_key(EntityRef::Face(new_f), Some(owner));
        b.sync_face_surface_tolerance(new_f)?;

        // add newFace to target Brep FaceList
        b.face_list.push(new_f);

        // Connect up face and faceuses and set FU fields
        let (o1, o2) = (
            other.faceuse(fu1)?.orientation,
            other.faceuse(fu2)?.orientation,
        );
        {
            let x = b.faceuse_mut(new_fu1)?;
            x.face = Some(new_f);
            x.mate = Some(new_fu2);
            x.orientation = o1;
        }
        {
            let x = b.faceuse_mut(new_fu2)?;
            x.face = Some(new_f);
            x.mate = Some(new_fu1);
            x.orientation = o2;
        }
        b.face_mut(new_f)?.faceuse = Some(if o1 == OrientType::Same {
            new_fu1 // FU1 is primary faceuse
        } else {
            new_fu2 // FU2 is primary faceuse
        });

        // for every face->loop
        for l in face2::loops(other, f, false, None)? {
            let lu1_ = other
                .loop_(l)?
                .loopuse
                .ok_or(null_deref("loop without loop use"))?;
            let lu2_ = other
                .loopuse(lu1_)?
                .mate
                .ok_or(null_deref("loop use without mate"))?;

            // Now allocate new loop and loopuses
            let new_l = b.add_loop_record(crate::topology::Loop {
                face: new_f,
                edges: Vec::new(),
                loopuse: None,
            })?;
            let new_lu1 = b.add_loopuse_record(crate::topology::Loopuse::default())?;
            let new_lu2 = b.add_loopuse_record(crate::topology::Loopuse::default())?;

            // Relate Loops and Loopuses.
            set(
                EntityRef::Loop(l),
                EntityRef::Loop(new_l),
                &mut map,
                &mut copy_map,
                &mut reverse_map,
            );
            set(
                EntityRef::Loopuse(lu1_),
                EntityRef::Loopuse(new_lu1),
                &mut map,
                &mut copy_map,
                &mut reverse_map,
            );
            set(
                EntityRef::Loopuse(lu2_),
                EntityRef::Loopuse(new_lu2),
                &mut map,
                &mut copy_map,
                &mut reverse_map,
            );

            // Connect up faceuses and loopuses and loops
            b.loop_mut(new_l)?.loopuse = Some(if o1 == OrientType::Same {
                new_lu1
            } else {
                new_lu2
            });
            b.face_mut(new_f)?.loops.push(new_l);
            let (s1, s2) = (other.loopuse(lu1_)?, other.loopuse(lu2_)?);
            let start_kind = |s: LoopuseStart| match s {
                LoopuseStart::Unknown => LoopuseStart::Unknown,
                LoopuseStart::Edgeuse(_) => LoopuseStart::Edgeuse(None),
                LoopuseStart::Vertexuse(_) => LoopuseStart::Vertexuse(None),
            };
            let (or1, st1, or2, st2) = (
                s1.orientation,
                start_kind(s1.start),
                s2.orientation,
                start_kind(s2.start),
            );
            {
                let x = b.loopuse_mut(new_lu1)?;
                x.loop_ = Some(new_l);
                x.mate = Some(new_lu2);
                x.faceuse = Some(new_fu1);
                x.orientation = or1;
                x.start = st1;
            }
            {
                let x = b.loopuse_mut(new_lu2)?;
                x.loop_ = Some(new_l);
                x.mate = Some(new_lu1);
                x.faceuse = Some(new_fu2);
                x.orientation = or2;
                x.start = st2;
            }
            b.faceuse_mut(new_fu1)?.loopuses.push(new_lu1);
            b.faceuse_mut(new_fu2)?.loopuses.push(new_lu2);
        }
    }

    // for edges and their edgeuses
    let edges = p1::edges(other, None)?;
    for &e in &edges {
        let src_e = other.edge(e)?;
        let curve = src_e
            .curve
            .as_ref()
            .ok_or(null_deref("edge without curve"))?;
        let mut new_c = curve.copy(k)?;
        let (ivl, etol) = (src_e.interval, src_e.tolerance);
        let new_e = b.add_edge_record(crate::topology::Edge {
            vertices: [VertexId::from_index(0); 2],
            edgeuses: Vec::new(),
            interval: ivl,
            tolerance: etol,
            curve: None,
        })?;
        let owner = (env.key_of)(EntityRef::Edge(new_e));
        let _ = new_c.set_owner(Some(owner), None);
        b.edge_mut(new_e)?.curve = Some(new_c);
        b.set_geometry_owner_key(EntityRef::Edge(new_e), Some(owner));

        // Relate the Edges.
        set(
            EntityRef::Edge(e),
            EntityRef::Edge(new_e),
            &mut map,
            &mut copy_map,
            &mut reverse_map,
        );

        // Now do edgeuses
        for eu in edge::edgeuses(other, e, None, None)? {
            let src_eu = other.edgeuse(eu)?;
            let owner = match src_eu.owner {
                EdgeuseOwner::Unknown => EdgeuseOwner::Unknown,
                EdgeuseOwner::Loopuse(x) => EdgeuseOwner::Loopuse(
                    x.and_then(|x| mapped(EntityRef::Loopuse(x), &map, as_loopuse)),
                ),
                EdgeuseOwner::Shell(x) => {
                    EdgeuseOwner::Shell(x.and_then(|x| mapped(EntityRef::Shell(x), &map, as_shell)))
                }
            };
            let uv = match &src_eu.uv_trim_curve {
                Some(c) => {
                    let new_curve = c.copy(k)?;
                    // m_pUVTrimCurve = SM_CAST_PTR(SmBSplineCurve, pNewCurve); NER(..)
                    if curve_bspline_base(&new_curve).is_none() {
                        return Err(SolidError::topology(
                            OP,
                            TopologyFailure::CurveNotBSpline {
                                entity: Some(EntityRef::Edgeuse(eu)),
                            },
                        ));
                    }
                    Some(new_curve)
                }
                None => None,
            };
            let orientation = src_eu.orientation;
            let new_eu = b.add_edgeuse_record(crate::topology::Edgeuse {
                edge: Some(new_e),
                owner,
                orientation,
                ..crate::topology::Edgeuse::default()
            })?;
            // pNewEU->m_pUVTrimCurve = pNewCurve; pNewCurve->SetOwner(pNewEU): the copy's
            // edge use is named by the caller's key, recorded so trims made later
            // (`SetUVTrimCurve`) are named alike
            let eu_owner = (env.key_of)(EntityRef::Edgeuse(new_eu));
            b.set_geometry_owner_key(EntityRef::Edgeuse(new_eu), Some(eu_owner));
            if let Some(mut c) = uv {
                let _ = c.set_owner(Some(eu_owner), None);
                b.edgeuse_mut(new_eu)?.uv_trim_curve = Some(c);
            }

            // add copied edgeuse to pNewE within the Brep
            b.edge_mut(new_e)?.edgeuses.push(new_eu);

            // Relate the Edgeuses.
            set(
                EntityRef::Edgeuse(eu),
                EntityRef::Edgeuse(new_eu),
                &mut map,
                &mut copy_map,
                &mut reverse_map,
            );
        }
    }

    // for vertices and their vertexuses
    let vertices = p1::vertices(other, None)?;
    for &v in &vertices {
        let src_v = other.vertex(v)?;
        let (point, vtol) = (src_v.point, src_v.tolerance);
        let new_v = b.add_vertex_record(crate::topology::Vertex::default())?;

        // set copy vertex values (SetPoint notifies a vertex without uses: nothing)
        b.vertex_mut(new_v)?.point = point;
        b.vertex_mut(new_v)?.tolerance = vtol;

        // Relate the Vertices.
        set(
            EntityRef::Vertex(v),
            EntityRef::Vertex(new_v),
            &mut map,
            &mut copy_map,
            &mut reverse_map,
        );

        // for every vertex->vertexuse
        for vu in vertex::vertexuses(other, v)? {
            let new_vu = b.add_vertexuse_record(Vertexuse {
                vertex: Some(new_v),
                ..Vertexuse::default()
            })?;
            b.vertex_mut(new_v)?.vertexuses.push(new_vu);

            // Relate the Vertexuses.
            set(
                EntityRef::Vertexuse(vu),
                EntityRef::Vertexuse(new_vu),
                &mut map,
                &mut copy_map,
                &mut reverse_map,
            );

            // set copied vertexuse values
            let owner = match other.vertexuse(vu)?.owner {
                VertexuseOwner::Unknown => VertexuseOwner::Unknown,
                VertexuseOwner::Edgeuse(x) => VertexuseOwner::Edgeuse(
                    x.and_then(|x| mapped(EntityRef::Edgeuse(x), &map, as_edgeuse)),
                ),
                VertexuseOwner::Loopuse(x) => VertexuseOwner::Loopuse(
                    x.and_then(|x| mapped(EntityRef::Loopuse(x), &map, as_loopuse)),
                ),
                VertexuseOwner::Shell(x) => VertexuseOwner::Shell(
                    x.and_then(|x| mapped(EntityRef::Shell(x), &map, as_shell)),
                ),
            };
            b.vertexuse_mut(new_vu)?.owner = owner;
        }
    }

    // Second pass of copying: the non-hierarchial relationships.
    for &r in &regions {
        for s in region_shells(other, r)? {
            let new_s = mapped(EntityRef::Shell(s), &map, as_shell);
            let Some(new_s) = new_s else { continue };
            // pNewS->m_pList = map(pS->m_pList), m_lListSize copied (an empty list is
            // skipped upstream; an unmapped head is NULL). A face-use list's other
            // members follow from the copied face-use links, so they are the mapped
            // members in the same order.
            let new_list = match &other.shell(s)?.members {
                ShellMembers::Empty => continue,
                ShellMembers::Edgeuse(x) => mapped(EntityRef::Edgeuse(*x), &map, as_edgeuse)
                    .map_or(ShellMembers::Empty, ShellMembers::Edgeuse),
                ShellMembers::Vertexuse(x) => mapped(EntityRef::Vertexuse(*x), &map, as_vertexuse)
                    .map_or(ShellMembers::Empty, ShellMembers::Vertexuse),
                ShellMembers::Faceuses(list) => {
                    let head = list.first().copied();
                    if head
                        .and_then(|x| mapped(EntityRef::Faceuse(x), &map, as_faceuse))
                        .is_none()
                    {
                        ShellMembers::Empty
                    } else {
                        let mut members = Vec::new();
                        for &x in list {
                            members.push(
                                mapped(EntityRef::Faceuse(x), &map, as_faceuse)
                                    .ok_or(null_deref("unmapped face use"))?,
                            );
                        }
                        ShellMembers::Faceuses(members)
                    }
                }
            };
            set_shell_head(b, new_s, new_list)?;
        }
    }

    // for faces and loops
    for &f in &faces {
        let fu1 = other
            .face(f)?
            .faceuse
            .ok_or(null_deref("face without face use"))?;
        let fu2 = other
            .faceuse(fu1)?
            .mate
            .ok_or(null_deref("face use without mate"))?;
        let new_face = mapped(EntityRef::Face(f), &map, |x| match x {
            EntityRef::Face(x) => Some(x),
            _ => None,
        })
        .ok_or(null_deref("unmapped face"))?;
        for (from, to) in [
            (fu1, mapped(EntityRef::Faceuse(fu1), &map, as_faceuse)),
            (fu2, mapped(EntityRef::Faceuse(fu2), &map, as_faceuse)),
        ] {
            let to = to.ok_or(null_deref("unmapped face use"))?;
            // set newFU ListOwner, Next, and Last Value
            let shell = other
                .faceuse(from)?
                .shell
                .and_then(|s| mapped(EntityRef::Shell(s), &map, as_shell));
            b.faceuse_mut(to)?.shell = shell;
            copy_faceuse_links(b, to, other, from, &map)?;
            // (the face record's shell: GetShell is the primary face use's list owner)
            if b.face(new_face)?.faceuse == Some(to) {
                if let Some(s) = shell {
                    b.face_mut(new_face)?.shell = s;
                }
            }
        }

        // for every loop
        for l in face2::loops(other, f, false, None)? {
            let lu1_ = other
                .loop_(l)?
                .loopuse
                .ok_or(null_deref("loop without loop use"))?;
            let lu2_ = other
                .loopuse(lu1_)?
                .mate
                .ok_or(null_deref("loop use without mate"))?;
            for from in [lu1_, lu2_] {
                let to = mapped(EntityRef::Loopuse(from), &map, as_loopuse)
                    .ok_or(null_deref("unmapped loop use"))?;
                let start = match other.loopuse(from)?.start {
                    LoopuseStart::Unknown => LoopuseStart::Unknown,
                    LoopuseStart::Edgeuse(x) => LoopuseStart::Edgeuse(
                        x.and_then(|x| mapped(EntityRef::Edgeuse(x), &map, as_edgeuse)),
                    ),
                    LoopuseStart::Vertexuse(x) => LoopuseStart::Vertexuse(
                        x.and_then(|x| mapped(EntityRef::Vertexuse(x), &map, as_vertexuse)),
                    ),
                };
                b.loopuse_mut(to)?.start = start;
            }
        }
    }

    // edges and edgeuse
    for &e in &edges {
        for eu in edge::edgeuses(other, e, None, None)? {
            let new_eu = mapped(EntityRef::Edgeuse(eu), &map, as_edgeuse)
                .ok_or(null_deref("unmapped edge use"))?;
            let src = other.edgeuse(eu)?;
            let (ccw, cw) = if src.ccw.is_some() {
                (
                    src.ccw
                        .and_then(|x| mapped(EntityRef::Edgeuse(x), &map, as_edgeuse)),
                    src.cw
                        .and_then(|x| mapped(EntityRef::Edgeuse(x), &map, as_edgeuse)),
                )
            } else {
                // Wire edge
                (None, None)
            };
            let vu = src
                .vertexuse
                .and_then(|x| mapped(EntityRef::Vertexuse(x), &map, as_vertexuse));
            // Preserve valid cached gaps across exact geometry copies (#21432),
            // remapping entity ids to the destination B-rep so callers (such as
            // `update_tolerances_after_boolean` after a copy) do not re-measure
            // untouched edges.
            let keep_face_cache = reparameterized_faces.is_empty()
                || eu1::face(other, eu)
                    .ok()
                    .flatten()
                    .is_none_or(|f| !reparameterized_faces.contains(&f));
            let max_edge_face_gap = if keep_face_cache {
                src.max_edge_face_gap
                    .edgeuse
                    .and_then(|u| mapped(EntityRef::Edgeuse(u), &map, as_edgeuse))
                    .map(|mapped_eu| {
                        let mut gap = src.max_edge_face_gap;
                        gap.edgeuse = Some(mapped_eu);
                        gap
                    })
            } else {
                None
            };
            let edge_ccw_edge_gap = if src.edge_ccw_edge_gap.is_init()
                && src.edge_ccw_edge_gap.edgeuse0 == Some(eu)
                && src.edge_ccw_edge_gap.edgeuse1 == src.ccw
            {
                match (
                    src.edge_ccw_edge_gap
                        .edgeuse0
                        .and_then(|u| mapped(EntityRef::Edgeuse(u), &map, as_edgeuse)),
                    src.edge_ccw_edge_gap
                        .edgeuse1
                        .and_then(|u| mapped(EntityRef::Edgeuse(u), &map, as_edgeuse)),
                ) {
                    (Some(e0), Some(e1)) => {
                        let mut gap = src.edge_ccw_edge_gap;
                        gap.edgeuse0 = Some(e0);
                        gap.edgeuse1 = Some(e1);
                        Some(gap)
                    }
                    _ => None,
                }
            } else {
                None
            };
            let x = b.edgeuse_mut(new_eu)?;
            x.ccw = ccw;
            x.cw = cw;
            x.vertexuse = vu;
            if let Some(gap) = max_edge_face_gap {
                x.max_edge_face_gap = gap;
            }
            if let Some(gap) = edge_ccw_edge_gap {
                x.edge_ccw_edge_gap = gap;
            }
        }
        // the edge record's vertex pair (`GetVertex` reads it through the edge uses)
        let new_e = mapped(EntityRef::Edge(e), &map, |x| match x {
            EntityRef::Edge(x) => Some(x),
            _ => None,
        })
        .ok_or(null_deref("unmapped edge"))?;
        // Upstream has no such pair: it copies the edge and vertex use links above and
        // reads the ends through them. Take the source's ends the same way (its cached
        // pair is not maintained by topology edits, so it can be stale on a Boolean's
        // result). An edge without edge uses, or whose uses do not name both ends, keeps
        // its cached pair, so the copy never fails where upstream's does not.
        let [cached_start, cached_end] = other.edge(e)?.vertices;
        let [a, c] = match edge::start_end_vertices(other, e) {
            Ok((start, end)) => [start.unwrap_or(cached_start), end.unwrap_or(cached_end)],
            Err(_) => [cached_start, cached_end],
        };
        let va = mapped(EntityRef::Vertex(a), &map, |x| match x {
            EntityRef::Vertex(x) => Some(x),
            _ => None,
        });
        let vc = mapped(EntityRef::Vertex(c), &map, |x| match x {
            EntityRef::Vertex(x) => Some(x),
            _ => None,
        });
        if let (Some(va), Some(vc)) = (va, vc) {
            b.edge_mut(new_e)?.vertices = [va, vc];
        }
    }

    // vertexuses: cached gaps and UV point (remapped now that every vertex use is in `map`)
    for &v in &vertices {
        for vu in vertex::vertexuses(other, v)? {
            let new_vu = mapped(EntityRef::Vertexuse(vu), &map, as_vertexuse)
                .ok_or_else(|| null_deref("unmapped vertex use"))?;
            let src = other.vertexuse(vu)?;
            let keep_face_cache = reparameterized_faces.is_empty()
                || vertexuse::faceuse(other, vu)
                    .ok()
                    .flatten()
                    .and_then(|fu| other.faceuse(fu).ok()?.face)
                    .is_none_or(|f| !reparameterized_faces.contains(&f));
            let vertex_edge_gap = src
                .vertex_edge_gap
                .vertexuse
                .and_then(|u| mapped(EntityRef::Vertexuse(u), &map, as_vertexuse))
                .map(|mapped_vu| {
                    let mut gap = src.vertex_edge_gap;
                    gap.vertexuse = Some(mapped_vu);
                    gap
                });
            let vertex_face_gap = if keep_face_cache {
                src.vertex_face_gap
                    .vertexuse
                    .and_then(|u| mapped(EntityRef::Vertexuse(u), &map, as_vertexuse))
                    .map(|mapped_vu| {
                        let mut gap = src.vertex_face_gap;
                        gap.vertexuse = Some(mapped_vu);
                        gap
                    })
            } else {
                None
            };
            let x = b.vertexuse_mut(new_vu)?;
            if let Some(gap) = vertex_edge_gap {
                x.vertex_edge_gap = gap;
            }
            if let Some(gap) = vertex_face_gap {
                x.vertex_face_gap = gap;
            }
            if keep_face_cache {
                x.uv_point = src.uv_point;
            }
        }
    }

    // Third pass of copying: Notify on all new topology.
    // (SM_NO_GET_BREP(..) is ((SmObject*)(0)) in the pinned SmTypes.h)
    let mut copy_notify = |env: &mut NotifyEnv<'_>, from: EntityRef, to: Option<EntityRef>| {
        // (not upstream) for a copy that keeps no records, only an attribute list is passed on
        // (asked now, not before the copy: an application attribute's `copy` may have given
        // `from` its first one)
        if listed_only && !env.attributes.is_attributed(source_key(from).key) {
            return Ok(());
        }
        let to = to.map(|t| (env.key_of)(t));
        notify_copy_with_context(
            env,
            source.context.as_deref_mut(),
            source_key(from),
            to,
            None,
            None,
        )
    };
    for &r in &regions {
        for s in region_shells(other, r)? {
            copy_notify(
                env,
                EntityRef::Shell(s),
                p1::get_object_map(EntityRef::Shell(s), &map),
            )?;
        }
        copy_notify(
            env,
            EntityRef::Region(r),
            p1::get_object_map(EntityRef::Region(r), &map),
        )?;
    }
    for &f in &faces {
        let fu1 = other
            .face(f)?
            .faceuse
            .ok_or(null_deref("face without face use"))?;
        let fu2 = other
            .faceuse(fu1)?
            .mate
            .ok_or(null_deref("face use without mate"))?;
        for l in face2::loops(other, f, false, None)? {
            let lu1_ = other
                .loop_(l)?
                .loopuse
                .ok_or(null_deref("loop without loop use"))?;
            let lu2_ = other
                .loopuse(lu1_)?
                .mate
                .ok_or(null_deref("loop use without mate"))?;
            for x in [
                EntityRef::Loop(l),
                EntityRef::Loopuse(lu1_),
                EntityRef::Loopuse(lu2_),
            ] {
                copy_notify(env, x, p1::get_object_map(x, &map))?;
            }
        }
        for x in [
            EntityRef::Face(f),
            EntityRef::Faceuse(fu1),
            EntityRef::Faceuse(fu2),
        ] {
            copy_notify(env, x, p1::get_object_map(x, &map))?;
        }
    }
    for &e in &edges {
        for eu in edge::edgeuses(other, e, None, None)? {
            let x = EntityRef::Edgeuse(eu);
            copy_notify(env, x, p1::get_object_map(x, &map))?;
        }
        let x = EntityRef::Edge(e);
        copy_notify(env, x, p1::get_object_map(x, &map))?;
    }
    for &v in &vertices {
        for vu in vertex::vertexuses(other, v)? {
            let x = EntityRef::Vertexuse(vu);
            copy_notify(env, x, p1::get_object_map(x, &map))?;
        }
        let x = EntityRef::Vertex(v);
        copy_notify(env, x, p1::get_object_map(x, &map))?;
    }
    Ok(())
}

// ---- DeleteFace ---------------------------------------------------------------------------------

/// The optional arguments of [`delete_face`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeleteFaceOptions {
    /// `bDeleteEdgesVertices` (default `FALSE`): also delete the edges and vertices
    /// left hanging (wire edges, shell vertices) once the face is gone.
    pub delete_edges_vertices: bool,
    /// `bDoRegionNesting` (default `TRUE`): combine regions and shells as needed.
    pub do_region_nesting: bool,
    /// `pOptRegionToKeep` (default `NULL`): the region kept when two merge.
    pub region_to_keep: Option<RegionId>,
}

impl Default for DeleteFaceOptions {
    fn default() -> Self {
        Self {
            delete_edges_vertices: false,
            do_region_nesting: true,
            region_to_keep: None,
        }
    }
}

/// `DeleteFace`: removes face `f` and its loops and uses from the B-rep. Its lamina
/// edges become wire edges, its other edges lose this face's edge uses; with region
/// nesting the regions on either side merge (keeping the region to keep, else the
/// infinite or void one) and the remaining topology of the shell is split into
/// connected shells. With `delete_edges_vertices` the edges that became wires and the
/// vertices that became shell vertices are deleted too; they are returned
/// (`pOptDeletedEdgesVertices`, stale upstream).
///
/// `marks` is the deletion's working table. The walk that asks whether `f`'s vertices are
/// still joined to the shell ends when the last of them is marked (not upstream, which
/// walks on over the shell), so afterwards the table holds the marks that question
/// needed, not a marking of the shell.
///
/// # Errors
///
/// `SM_ERR` when editing is disabled, the face is not in the B-rep, or the topology is
/// inconsistent; `SM_ERR_NULL_POINTER` for a missing face use, shell, edge use mate,
/// vertex use or vertex (`NER`); those of `SmFace::Notify`
/// ([`crate::topology::face::p3::notify`]); [`SolidError::Unported`] for every face in
/// the B-rep: `SmFace::GetVertices` (`topology.face_p4`), `DeleteEdge`/`DeleteVertex`
/// (`topology.brep_p4`);
/// `InvalidInput` for a caller key in the kernel's reserved range.
pub fn delete_face(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    marks: &mut Marks,
    f: FaceId,
    options: DeleteFaceOptions,
) -> Result<Vec<EntityRef>> {
    with_caller_identities(k, b, env, None, |k, b, env| {
        delete_face_in(
            k,
            b,
            env,
            &mut DeletionMarks::Indexed(marks),
            f,
            options,
            None,
        )
    })
}

/// Delete a face using the actual notification records for traversal marks and
/// an explicitly issued B-rep notification identity. The records keep the marks of the
/// walk, which ends at the deleted face's last vertex as with a table of marks (#6478).
///
/// # Errors
/// Those of [`delete_face`]. Earlier edits and retained marks remain on failure.
pub fn delete_face_with_body_identity(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    f: FaceId,
    options: DeleteFaceOptions,
    body: ObjectRef,
) -> Result<Vec<EntityRef>> {
    with_caller_identities(k, b, env, None, |k, b, env| {
        delete_face_in(
            k,
            b,
            env,
            &mut DeletionMarks::Retained,
            f,
            options,
            Some(body),
        )
    })
}

/// Deletes `f` without removing its edges/vertices or re-nesting regions while already inside an
/// edit (`with_caller_identities` already active).
pub(crate) fn delete_face_preserving_edges_in_edit(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    f: FaceId,
) -> Result<Vec<EntityRef>> {
    delete_face_in(
        k,
        b,
        env,
        &mut DeletionMarks::Retained,
        f,
        DeleteFaceOptions {
            delete_edges_vertices: false,
            do_region_nesting: false,
            region_to_keep: None,
        },
        None,
    )
}

/// [`delete_face`] once the identities are checked and seeded ([`with_caller_identities`]).
#[allow(clippy::too_many_lines)]
fn delete_face_in(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    marks: &mut DeletionMarks<'_>,
    f: FaceId,
    options: DeleteFaceOptions,
    body: Option<ObjectRef>,
) -> Result<Vec<EntityRef>> {
    let DeleteFaceOptions {
        delete_edges_vertices,
        do_region_nesting,
        region_to_keep,
    } = options;
    // init output
    let mut deleted = Vec::new();

    // check state - m_bEditingEnabled must be on
    if !b.editing_enabled() {
        return Err(SolidError::topology(OP, TopologyFailure::EditingDisabled));
    }

    // Check if face is in brep
    if !b.face_list().contains(&f) {
        return Err(SolidError::topology(OP, TopologyFailure::NotInBrep));
    }

    // tell Brep it's about to change
    ignore_soft(brep_notify_with_identity(
        b,
        env,
        NotifyOperation::PreEdit,
        [
            body.map(NotifyArg::Object).or_else(|| brep_arg(b)),
            None,
            None,
        ],
        body,
    ))?;
    ignore_soft(face_notify(
        b,
        f,
        env,
        NotifyOperation::PreEdit,
        [arg(EntityRef::Face(f)), None, None],
    ))?;
    ignore_soft(brep_notify_with_identity(
        b,
        env,
        NotifyOperation::RmFromBrep,
        [
            arg(EntityRef::Face(f)),
            body.map(NotifyArg::Object).or_else(|| brep_arg(b)),
            None,
        ],
        body,
    ))?;

    // Get all vertices for later new shell detection
    let mut verts: Vec<Option<VertexId>> = face_vertices(b, f)?.into_iter().map(Some).collect();
    let orig_vertices: Vec<VertexId> = verts.iter().flatten().copied().collect();

    let fu = face2::upward_faceuse(b, f)?.ok_or_else(|| broken_link(FACE_NO_UP_FU))?;
    let other_fu = eu1::faceuse_mate(b, fu)?.ok_or(null_deref("face use without mate"))?;

    let mut shell = eu1::faceuse_shell(b, fu)?.ok_or_else(|| broken_link(FU_NO_SHELL))?;
    let mut other_shell = eu1::faceuse_shell(b, other_fu)?;

    // Take care of the case where we have two Regions being combined as a result of
    // this operation.
    if do_region_nesting && Some(shell) != other_shell {
        let os = other_shell.ok_or(null_deref("face use without shell"))?;
        let other_region = eu1::shell_region(b, os)?;
        if let Some(keep) = region_to_keep {
            if Some(keep) == other_region {
                // Swap shells -- keep the specified Region (`os` is `other_fu`'s shell)
                (shell, other_shell) = (os, Some(shell));
            }
        } else {
            let other_r = other_region.ok_or(null_deref("shell without region"))?;
            if other_region == b.infinite_region()
                || (region_is_void(b, other_r)?
                    && eu1::shell_region(b, shell)? != b.infinite_region())
            {
                // Swap shells -- keep the infinite (or void) region.
                (shell, other_shell) = (os, Some(shell));
            }
        }
        let os = other_shell.ok_or(null_deref("face use without shell"))?;

        // Transfer all stuff from other shell to shell
        tt::remove_shell(k, b, os, shell)?;

        // Now pOtherShell should be empty - remove it from region and delete it.
        let surviving = eu1::shell_region(b, shell)?.ok_or(null_deref("shell without region"))?;
        let del_region = eu1::shell_region(b, os)?.ok_or(null_deref("shell without region"))?;
        if surviving == del_region {
            // Should not happen
            return Err(defect(
                "the face's two face uses lie in different shells of one region, though each \
                 side of a face faces the region its shell bounds",
            ));
        }
        shell::region_remove_shell(b, del_region, os)?;
        shell::destroy(k, b, os, env)?;
        other_shell = None;
        for s in region_shells(b, del_region)? {
            shell::region_remove_shell(b, del_region, s)?;
            shell::region_post_insert_shell(b, surviving, s)?;
        }
        if Some(del_region) == b.infinite_region() {
            b.set_infinite_region(Some(surviving));
            region_set_is_void(b, surviving, TRUE)?;
        }

        // allow attributes to propagate and inform the public of Region merges
        ignore_soft(brep_notify_with_identity(
            b,
            env,
            NotifyOperation::MergeInBrep,
            [
                arg(EntityRef::Region(surviving)),
                arg(EntityRef::Region(del_region)),
                body.map(NotifyArg::Object).or_else(|| brep_arg(b)),
            ],
            body,
        ))?;

        // Remove and Delete the DelRegion
        b.remove_region_from_list(del_region)?;
        b.remove_region_record(del_region)?;
    }

    let mut new_wire_edges: Vec<EdgeId> = Vec::new();
    let mut any_edgeuse: Option<EdgeuseId> = None;
    let mut new_shell_vertex_count = 0usize;

    // for every loop in FaceToBeDeleted - remove use connections to vertices and edges
    // then delete the loop and its loopuses
    for lu in eu1::faceuse_loopuses(b, fu, false, None)? {
        let other_lu = lu1::other_loopuse(b, lu)?.ok_or(null_deref("loop use without mate"))?;
        let l = lu1::loop_(b, lu)?;

        if lu1::is_vertex_loopuse(b, lu)? {
            // Single vertex loop - either remove vertexuses belonging to loops or change
            // them to shell vertexuses.
            let vu = lu1::vertexuse(b, lu)?.ok_or_else(|| broken_link(LU_NO_VU))?;
            let v = vertexuse::vertex(b, vu)?.ok_or_else(|| broken_link(VU_NO_VERTEX))?;
            let other_vu = lu1::vertexuse(b, other_lu)?.ok_or_else(|| broken_link(LU_NO_VU))?;
            let n_vus = vertex::vertexuses(b, v)?.len();
            // Remove vertexuses from the vertex.
            vertex_remove_vertexuse(b, v, other_vu)?;
            vertex_remove_vertexuse(b, v, vu)?;
            // delete pOtherVU
            b.remove_vertexuse_record(other_vu)?;
            if n_vus == 2 {
                // If there were only two VU - convert vertex to a shell vertex
                let new_s = b.add_shell_record(crate::topology::Shell::default())?;
                let r = eu1::shell_region(b, shell)?.ok_or(null_deref("shell without region"))?;
                b.shell_mut(new_s)?.region = Some(r);
                shell::region_post_insert_shell(b, r, new_s)?;
                b.vertex_mut(v)?.vertexuses.insert(0, vu);

                // Link up shell and vertexuse
                set_shell_type(b, new_s, ShellType::Vertex)?;
                set_shell_head(b, new_s, ShellMembers::Vertexuse(vu))?;
                b.vertexuse_mut(vu)?.owner = VertexuseOwner::Shell(Some(new_s));

                // count the number of shell vertics made
                new_shell_vertex_count += 1;
            } else {
                // vertex was attached to this face and through other vertexuses to
                // other wires or other faces - just delete VU and straighten out the
                // rest later.
                b.remove_vertexuse_record(vu)?;
            }
        } else {
            for eu in lu1::edgeuses(b, lu, None, None)? {
                if any_edgeuse.is_none() {
                    any_edgeuse = Some(eu);
                }
                let mate = eu1::mate(b, eu)?.ok_or_else(|| broken_link(EU_NO_MATE))?;
                let e = eu1::edge(b, eu)?.ok_or_else(|| broken_link(EU_NO_EDGE))?;
                if eu1::face(b, mate)? != eu1::face(b, eu)? {
                    return Err(defect(
                        "an edge use of the face and its mate lie on different faces, though \
                         an edge use's mate is its edge's use on the face's other side",
                    ));
                }

                if edge::is_lamina(b, e)? {
                    // Don't delete edgeuses convert them to wire edge edgeuses
                    for x in [eu, mate] {
                        let r = b.edgeuse_mut(x)?;
                        r.owner = EdgeuseOwner::Shell(Some(shell));
                        r.ccw = None;
                        r.cw = None;
                    }
                    // TRUE = delete existing UVTrimCurve
                    ignore_soft(eu1::set_uv_trim_curve(
                        b,
                        eu,
                        eu1::UvTrimCurveArg::Null,
                        0.0,
                        true,
                        None,
                    ))?;

                    // remember the chanded edges
                    new_wire_edges.push(e);
                } else {
                    // Easy just remove and delete edgeuses/vertexuses from the list
                    edge_remove_edgeuse(b, e, eu)?;
                    edge_remove_edgeuse(b, e, mate)?;
                    let (vu1, v1) = eu_vertex(b, eu)?;
                    vertex_remove_vertexuse(b, v1, vu1)?;
                    let (vu2, v2) = eu_vertex(b, mate)?;
                    vertex_remove_vertexuse(b, v2, vu2)?;
                    // delete pEU; delete pEUMate (the vertex uses' destructors notify
                    // nothing)
                    crate::topology::edgeuse::p2::destroy(k, b, eu, env)?;
                    crate::topology::edgeuse::p2::destroy(k, b, mate, env)?;
                    if any_edgeuse == Some(eu) {
                        any_edgeuse = None;
                    }
                    // delete pVU1; delete pVU2
                    b.remove_vertexuse_record(vu1)?;
                    b.remove_vertexuse_record(vu2)?;
                }
            }
        }

        // The target loop and its loopuses are no longer connected to any edges or
        // vertices: remove the loopuse connections from the faceuses.
        if let Some(l) = l {
            b.face_mut(f)?.loops.retain(|&x| x != l);
        }
        let lfu = lu1::faceuse(b, lu)?.ok_or(null_deref("loop use without face use"))?;
        faceuse_remove_loopuse(b, lfu, lu)?;
        let ofu = lu1::faceuse(b, other_lu)?.ok_or(null_deref("loop use without face use"))?;
        faceuse_remove_loopuse(b, ofu, other_lu)?;
        // delete pL; delete pLU; delete pOtherLU
        if let Some(l) = l {
            b.remove_loop_record(l)?;
        }
        b.remove_loopuse_record(lu)?;
        b.remove_loopuse_record(other_lu)?;
    }

    // Take care of face and faceuses - remove from lists
    shell::shell_remove_faceuse(b, shell, fu)?;
    if let Some(os) = other_shell {
        shell::shell_remove_faceuse(b, os, other_fu)?;
    }

    // Don't allow stale pointers to remain in the Faces.
    for x in [fu, other_fu] {
        if let Some(face) = eu1::faceuse_face(b, x)? {
            face2::set_faceuse(b, face, None)?;
        }
    }

    // delete pFU; delete pOtherFU
    delete_faceuses(b, [fu, other_fu])?;
    b.remove_faceuse_record(fu)?;
    b.remove_faceuse_record(other_fu)?;

    if do_region_nesting {
        // If there are no vertices and no edges then the entire shell goes away.
        let mut vertex_count = verts.len();
        let mut lock = MarkLock::new(core::slice::from_mut(&mut k.context), 0, ALL_MARKS)?;
        let res = delete_face_nesting(
            k,
            b,
            env,
            marks,
            &mut lock,
            shell,
            any_edgeuse,
            &mut verts,
            &mut vertex_count,
            new_shell_vertex_count,
        );
        lock.release(core::slice::from_mut(&mut k.context))?;
        res?;
    }

    // It's now OK to remove and delete the FaceToDelete
    destroy_face(b, env, f)?;

    if delete_edges_vertices {
        // delete every edge converted into a wire
        for e in new_wire_edges {
            deleted.push(EntityRef::Edge(e));
            match body {
                Some(body) => super::p4::delete_edge_with_body_identity(
                    k,
                    b,
                    &mut super::p4::DeleteEnv::from_notify(env),
                    e,
                    None,
                    body,
                ),
                None => delete_edge(k, b, env, e, None),
            }?;
        }

        // remove vertices that have become shell vertices
        for v in orig_vertices {
            if vertex::is_shell_vertex(b, v)? {
                deleted.push(EntityRef::Vertex(v));
                match body {
                    Some(body) => super::p4::delete_vertex_with_body_identity(
                        k,
                        b,
                        &mut super::p4::DeleteEnv::from_notify(env),
                        v,
                        body,
                    ),
                    None => delete_vertex(k, b, env, v),
                }?;
            }
        }
    }
    Ok(deleted)
}

/// Batch equivalent of `TopologyIntersector::DeleteFaces`: deletes `faces`, removes
/// resulting wire edges (except any in `keep_wires`) and resulting isolated shell
/// vertices, compacts B-rep and shell lists in linear passes, and reconciles shell
/// connectivity once at the end instead of per deleted face and wire edge.
///
/// Returns `(deleted_edges, deleted_vertices)` in first-seen order so callers can
/// prune mate tables without repeating entity walks.
pub(crate) fn delete_faces_batch(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    faces: &[FaceId],
    keep_wires: Option<&[EdgeId]>,
) -> Result<(Vec<EdgeId>, Vec<VertexId>)> {
    if faces.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    with_caller_identities(k, b, env, None, |k, b, env| {
        delete_faces_batch_in(k, b, env, faces, keep_wires)
    })
}

fn resolve_merged_shell(
    merged_into: &std::collections::BTreeMap<ShellId, ShellId>,
    mut s: ShellId,
) -> ShellId {
    let mut hops = 0usize;
    while let Some(&next) = merged_into.get(&s) {
        if next == s || hops > merged_into.len() {
            break;
        }
        s = next;
        hops += 1;
    }
    s
}

#[allow(clippy::too_many_lines)]
fn delete_faces_batch_in(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    faces: &[FaceId],
    keep_wires: Option<&[EdgeId]>,
) -> Result<(Vec<EdgeId>, Vec<VertexId>)> {
    use std::collections::{BTreeMap, BTreeSet};

    if !b.editing_enabled() {
        return Err(SolidError::topology(OP, TopologyFailure::EditingDisabled));
    }

    let mut in_brep: BTreeSet<FaceId> = p1::faces(b, None)?.into_iter().collect();
    // Validate membership and uniqueness for the entire batch before mutating anything.
    for &f in faces {
        if !in_brep.remove(&f) {
            return Err(SolidError::topology(OP, TopologyFailure::NotInBrep));
        }
    }

    // Pre-index existing wire edges by owning shell once so multi-region merges pass
    // explicit wire candidates to `transfer_children` instead of rescanning `edge_list`.
    let mut shell_wire_edges: BTreeMap<ShellId, Vec<EdgeId>> = BTreeMap::new();
    for e in p1::edges(b, None)? {
        if !edge::is_wire(b, e)? {
            continue;
        }
        if let Some(eu) = eu1::primary_edgeuse(b, e)? {
            if let EdgeuseOwner::Shell(Some(s)) = b.edgeuse(eu)?.owner {
                shell_wire_edges.entry(s).or_default().push(e);
            }
        }
    }

    let keep_wire_set: BTreeSet<EdgeId> = keep_wires
        .map(|ws| ws.iter().copied().collect())
        .unwrap_or_default();

    let mut candidate_edges: Vec<EdgeId> = Vec::new();
    let mut seen_edges: BTreeSet<EdgeId> = BTreeSet::new();
    let mut candidate_vertices: Vec<VertexId> = Vec::new();
    let mut seen_vertices: BTreeSet<VertexId> = BTreeSet::new();

    let mut deleted_faces: BTreeSet<FaceId> = BTreeSet::new();
    let mut removed_faceuses: BTreeSet<FaceuseId> = BTreeSet::new();
    let mut touched_shells: BTreeSet<ShellId> = BTreeSet::new();
    let mut merged_into: BTreeMap<ShellId, ShellId> = BTreeMap::new();

    // ---- Phase 1: unlink and destroy all faces ----
    let phase1_res: Result<()> = (|| {
        for &f in faces {
            for e in tt::face_edges(b, f)? {
                if seen_edges.insert(e) {
                    candidate_edges.push(e);
                }
            }
            for v in face_vertices(b, f)? {
                if seen_vertices.insert(v) {
                    candidate_vertices.push(v);
                }
            }

            ignore_soft(brep_notify(
                b,
                env,
                NotifyOperation::PreEdit,
                [brep_arg(b), None, None],
            ))?;
            ignore_soft(face_notify(
                b,
                f,
                env,
                NotifyOperation::PreEdit,
                [arg(EntityRef::Face(f)), None, None],
            ))?;
            ignore_soft(brep_notify(
                b,
                env,
                NotifyOperation::RmFromBrep,
                [arg(EntityRef::Face(f)), brep_arg(b), None],
            ))?;

            let fu = face2::upward_faceuse(b, f)?.ok_or_else(|| broken_link(FACE_NO_UP_FU))?;
            let other_fu = eu1::faceuse_mate(b, fu)?.ok_or(null_deref("face use without mate"))?;

            let mut shell = eu1::faceuse_shell(b, fu)?.ok_or_else(|| broken_link(FU_NO_SHELL))?;
            let mut other_shell = eu1::faceuse_shell(b, other_fu)?;

            // Region merge when the two sides of the face belong to different shells.
            if Some(shell) != other_shell {
                let os = other_shell.ok_or(null_deref("face use without shell"))?;
                let other_region = eu1::shell_region(b, os)?;
                let other_r = other_region.ok_or(null_deref("shell without region"))?;
                if other_region == b.infinite_region()
                    || (region_is_void(b, other_r)?
                        && eu1::shell_region(b, shell)? != b.infinite_region())
                {
                    (shell, other_shell) = (os, Some(shell));
                }
                let os = other_shell.ok_or(null_deref("face use without shell"))?;

                // Flush any deferred face-use removals from both shells before transferring
                // children so `transfer_children` only sees live face uses.
                if !removed_faceuses.is_empty() {
                    shell::shell_retain_faceuses(b, os, &removed_faceuses)?;
                    shell::shell_retain_faceuses(b, shell, &removed_faceuses)?;
                }

                let moved_wires = shell_wire_edges.remove(&os).unwrap_or_default();
                let wire_candidates: Vec<Option<EdgeId>> =
                    moved_wires.iter().copied().map(Some).collect();
                shell::transfer_children(k, b, os, shell, Some(&wire_candidates))?;
                if !moved_wires.is_empty() {
                    shell_wire_edges
                        .entry(shell)
                        .or_default()
                        .extend(moved_wires);
                }

                let surviving =
                    eu1::shell_region(b, shell)?.ok_or(null_deref("shell without region"))?;
                let del_region =
                    eu1::shell_region(b, os)?.ok_or(null_deref("shell without region"))?;
                if surviving == del_region {
                    return Err(defect(
                        "the face's two face uses lie in different shells of one region, though each \
                         side of a face faces the region its shell bounds",
                    ));
                }
                shell::region_remove_shell(b, del_region, os)?;
                shell::destroy(k, b, os, env)?;
                merged_into.insert(os, shell);
                touched_shells.remove(&os);

                for s in region_shells(b, del_region)? {
                    shell::region_remove_shell(b, del_region, s)?;
                    shell::region_post_insert_shell(b, surviving, s)?;
                }
                if Some(del_region) == b.infinite_region() {
                    b.set_infinite_region(Some(surviving));
                    region_set_is_void(b, surviving, TRUE)?;
                }

                ignore_soft(brep_notify(
                    b,
                    env,
                    NotifyOperation::MergeInBrep,
                    [
                        arg(EntityRef::Region(surviving)),
                        arg(EntityRef::Region(del_region)),
                        brep_arg(b),
                    ],
                ))?;

                b.remove_region_from_list(del_region)?;
                b.remove_region_record(del_region)?;
            }

            touched_shells.insert(shell);

            for lu in eu1::faceuse_loopuses(b, fu, false, None)? {
                let other_lu =
                    lu1::other_loopuse(b, lu)?.ok_or(null_deref("loop use without mate"))?;
                let l = lu1::loop_(b, lu)?;

                if lu1::is_vertex_loopuse(b, lu)? {
                    let vu = lu1::vertexuse(b, lu)?.ok_or_else(|| broken_link(LU_NO_VU))?;
                    let v = vertexuse::vertex(b, vu)?.ok_or_else(|| broken_link(VU_NO_VERTEX))?;
                    let other_vu =
                        lu1::vertexuse(b, other_lu)?.ok_or_else(|| broken_link(LU_NO_VU))?;
                    let n_vus = vertex::vertexuses(b, v)?.len();
                    vertex_remove_vertexuse(b, v, other_vu)?;
                    vertex_remove_vertexuse(b, v, vu)?;
                    b.remove_vertexuse_record(other_vu)?;
                    if n_vus == 2 {
                        // Defer vertex-shell creation to Phase 3/4: Phase 3 will delete this
                        // isolated shell vertex if it came from a deleted face.
                        b.vertex_mut(v)?.vertexuses.push(vu);
                        b.vertexuse_mut(vu)?.owner = VertexuseOwner::Shell(Some(shell));
                    } else {
                        b.remove_vertexuse_record(vu)?;
                    }
                } else {
                    for eu in lu1::edgeuses(b, lu, None, None)? {
                        let mate = eu1::mate(b, eu)?.ok_or_else(|| broken_link(EU_NO_MATE))?;
                        let e = eu1::edge(b, eu)?.ok_or_else(|| broken_link(EU_NO_EDGE))?;
                        if eu1::face(b, mate)? != eu1::face(b, eu)? {
                            return Err(defect(
                                "an edge use of the face and its mate lie on different faces, though \
                                 an edge use's mate is its edge's use on the face's other side",
                            ));
                        }
                        if edge::is_lamina(b, e)? {
                            for x in [eu, mate] {
                                let r = b.edgeuse_mut(x)?;
                                r.owner = EdgeuseOwner::Shell(Some(shell));
                                r.ccw = None;
                                r.cw = None;
                            }
                            ignore_soft(eu1::set_uv_trim_curve(
                                b,
                                eu,
                                eu1::UvTrimCurveArg::Null,
                                0.0,
                                true,
                                None,
                            ))?;
                            shell_wire_edges.entry(shell).or_default().push(e);
                        } else {
                            edge_remove_edgeuse(b, e, eu)?;
                            edge_remove_edgeuse(b, e, mate)?;
                            let (vu1, v1) = eu_vertex(b, eu)?;
                            vertex_remove_vertexuse(b, v1, vu1)?;
                            let (vu2, v2) = eu_vertex(b, mate)?;
                            vertex_remove_vertexuse(b, v2, vu2)?;
                            crate::topology::edgeuse::p2::destroy(k, b, eu, env)?;
                            crate::topology::edgeuse::p2::destroy(k, b, mate, env)?;
                            b.remove_vertexuse_record(vu1)?;
                            b.remove_vertexuse_record(vu2)?;
                        }
                    }
                }

                if let Some(l) = l {
                    b.face_mut(f)?.loops.retain(|&x| x != l);
                }
                let lfu = lu1::faceuse(b, lu)?.ok_or(null_deref("loop use without face use"))?;
                faceuse_remove_loopuse(b, lfu, lu)?;
                let ofu =
                    lu1::faceuse(b, other_lu)?.ok_or(null_deref("loop use without face use"))?;
                faceuse_remove_loopuse(b, ofu, other_lu)?;
                if let Some(l) = l {
                    b.remove_loop_record(l)?;
                }
                b.remove_loopuse_record(lu)?;
                b.remove_loopuse_record(other_lu)?;
            }

            for x in [fu, other_fu] {
                if let Some(face) = eu1::faceuse_face(b, x)? {
                    face2::set_faceuse(b, face, None)?;
                }
                removed_faceuses.insert(x);
            }
            b.remove_faceuse_record(fu)?;
            b.remove_faceuse_record(other_fu)?;

            let destroy_res = destroy_face_unlisted(b, env, f);
            if b.face(f).is_err() {
                deleted_faces.insert(f);
            }
            destroy_res?;
        }
        Ok(())
    })();

    b.retain_face_list(&deleted_faces);
    for &s in &touched_shells {
        if !merged_into.contains_key(&s) {
            let retain_res = shell::shell_retain_faceuses(b, s, &removed_faceuses);
            if phase1_res.is_ok() {
                retain_res?;
            }
        }
    }
    phase1_res?;

    // ---- Phase 2: delete resulting wire edges (excluding keep_wires) ----
    let mut deleted_edges: Vec<EdgeId> = Vec::new();
    let mut deleted_edge_set: BTreeSet<EdgeId> = BTreeSet::new();
    let mut deleted_wire_endpoints: BTreeMap<ShellId, Vec<(VertexId, VertexId)>> = BTreeMap::new();

    let phase2_res: Result<()> = (|| {
        for e in candidate_edges {
            if keep_wire_set.contains(&e) || !edge::is_wire(b, e)? {
                continue;
            }
            ignore_status(brep_notify(
                b,
                env,
                NotifyOperation::PreEdit,
                [brep_arg(b), None, None],
            ))?;
            {
                let this = (env.key_of)(EntityRef::Edge(e));
                let mut n = NotifyEnv {
                    records: env.records,
                    attributes: env.attributes,
                    context: Some(env.context.as_deref_mut().unwrap_or(&mut k.context)),
                    key_of: env.key_of,
                };
                ignore_status(edge::notify(
                    b,
                    e,
                    &mut n,
                    NotifyOperation::PreEdit,
                    [Some(this), None, None],
                ))?;
            }
            ignore_status(brep_notify(
                b,
                env,
                NotifyOperation::RmFromBrep,
                [arg(EntityRef::Edge(e)), brep_arg(b), None],
            ))?;

            let eu = eu1::primary_edgeuse(b, e)?.ok_or(null_deref("wire edge without edge use"))?;
            let eu_mate = eu1::mate(b, eu)?.ok_or_else(|| broken_link(EU_NO_MATE))?;
            let raw_shell = eu1::shell(b, eu)?.ok_or_else(|| broken_link(FU_NO_SHELL))?;
            let shell = resolve_merged_shell(&merged_into, raw_shell);
            touched_shells.insert(shell);

            edge_remove_edgeuse(b, e, eu)?;
            edge_remove_edgeuse(b, e, eu_mate)?;
            b.edgeuse_mut(eu)?.edge = None;
            b.edgeuse_mut(eu_mate)?.edge = None;

            let (vu1, v1) = eu_vertex(b, eu)?;
            vertex_remove_vertexuse(b, v1, vu1)?;
            let (vu2, v2) = eu_vertex(b, eu_mate)?;
            vertex_remove_vertexuse(b, v2, vu2)?;

            for (v, vu, use_eu) in [(v1, vu1, eu), (v2, vu2, eu_mate)] {
                b.edgeuse_mut(use_eu)?.vertexuse = None;
                if vertex::vertexuses(b, v)?.is_empty() {
                    b.vertex_mut(v)?.vertexuses.push(vu);
                    b.vertexuse_mut(vu)?.owner = VertexuseOwner::Shell(Some(shell));
                } else {
                    b.remove_vertexuse_record(vu)?;
                }
            }

            if b.shell(shell)?.members == ShellMembers::Edgeuse(eu)
                || b.shell(shell)?.members == ShellMembers::Edgeuse(eu_mate)
            {
                set_shell_head(b, shell, ShellMembers::Empty)?;
            }

            let destroy_res = edge::destroy_unlisted(k, b, e, env);
            if b.edge(e).is_err() {
                deleted_edge_set.insert(e);
            }
            destroy_res?;
            for use_eu in [eu, eu_mate] {
                let rec = b.edgeuse_mut(use_eu)?;
                rec.ccw = None;
                rec.cw = None;
            }
            crate::topology::edgeuse::p2::destroy(k, b, eu, env)?;
            crate::topology::edgeuse::p2::destroy(k, b, eu_mate, env)?;

            deleted_wire_endpoints
                .entry(shell)
                .or_default()
                .push((v1, v2));
            deleted_edges.push(e);
        }
        Ok(())
    })();
    b.retain_edge_list(&deleted_edge_set);
    phase2_res?;

    // ---- Phase 3: delete resulting isolated shell vertices ----
    let mut deleted_vertices: Vec<VertexId> = Vec::new();
    let mut deleted_vertex_set: BTreeSet<VertexId> = BTreeSet::new();

    let phase3_res: Result<()> = (|| {
        for v in candidate_vertices {
            if !vertex::is_shell_vertex(b, v)? {
                continue;
            }
            ignore_status(brep_notify(
                b,
                env,
                NotifyOperation::PreEdit,
                [brep_arg(b), None, None],
            ))?;
            {
                let this = (env.key_of)(EntityRef::Vertex(v));
                let key_of = env.key_of;
                ignore_status(vertex::notify(
                    b,
                    v,
                    env.records,
                    env.attributes,
                    Some(env.context.as_deref_mut().unwrap_or(&mut k.context)),
                    NotifyOperation::PreEdit,
                    this,
                    [Some(this), None, None],
                    &|vu| key_of(EntityRef::Vertexuse(vu)),
                ))?;
            }
            ignore_status(brep_notify(
                b,
                env,
                NotifyOperation::RmFromBrep,
                [arg(EntityRef::Vertex(v)), brep_arg(b), None],
            ))?;

            let vertexuses = vertex::vertexuses(b, v)?;
            let Some(&vu) = vertexuses.first() else {
                b.remove_vertex_record_unlisted(v)?;
                deleted_vertices.push(v);
                deleted_vertex_set.insert(v);
                continue;
            };
            let VertexuseOwner::Shell(shell_opt) = b.vertexuse(vu)?.owner else {
                return Err(null_deref("shell vertex use without a shell"));
            };
            let raw_shell = shell_opt.ok_or(null_deref("shell vertex use without a shell"))?;
            let shell = resolve_merged_shell(&merged_into, raw_shell);
            if !merged_into.contains_key(&shell) {
                touched_shells.insert(shell);
                if b.shell(shell)?.members == ShellMembers::Vertexuse(vu) {
                    set_shell_head(b, shell, ShellMembers::Empty)?;
                }
            }

            vertex_remove_vertexuse(b, v, vu)?;
            b.remove_vertex_record_unlisted(v)?;
            deleted_vertex_set.insert(v);
            b.remove_vertexuse_record(vu)?;

            deleted_vertices.push(v);
        }
        Ok(())
    })();
    b.retain_vertex_list(&deleted_vertex_set);
    phase3_res?;

    // ---- Phase 4: reconcile shell connectivity once per touched surviving shell ----
    reconcile_shells_after_batch(
        k,
        b,
        env,
        &touched_shells,
        &merged_into,
        &shell_wire_edges,
        &deleted_edge_set,
        &deleted_wire_endpoints,
    )?;

    Ok((deleted_edges, deleted_vertices))
}

/// All vertices on all loops of `fu`, used to build the post-deletion connectivity DSU.
fn faceuse_all_vertices(b: &Brep, fu: FaceuseId) -> Result<Vec<VertexId>> {
    let mut out = Vec::new();
    for lu in eu1::faceuse_loopuses(b, fu, false, None)? {
        if lu1::is_vertex_loopuse(b, lu)? {
            if let Some(vu) = lu1::vertexuse(b, lu)? {
                if let Some(v) = vertexuse::vertex(b, vu)? {
                    out.push(v);
                }
            }
        } else {
            for eu in lu1::edgeuses(b, lu, None, None)? {
                if let Some(vu) = eu1::vertexuse(b, eu)? {
                    if let Some(v) = vertexuse::vertex(b, vu)? {
                        out.push(v);
                    }
                }
            }
        }
    }
    Ok(out)
}

/// Map-backed disjoint-set union over vertices for offline reverse replay of deleted wire
/// edges (no slice indexing; `O(E log V)`).
#[derive(Default)]
struct VertexDsu {
    parent: std::collections::BTreeMap<VertexId, VertexId>,
    rank: std::collections::BTreeMap<VertexId, u8>,
    face_entry: std::collections::BTreeMap<VertexId, VertexId>,
    unseeded: std::collections::BTreeMap<VertexId, Vec<usize>>,
}

impl VertexDsu {
    fn find(&mut self, mut x: VertexId) -> VertexId {
        let mut root = x;
        while let Some(&p) = self.parent.get(&root) {
            if p == root {
                break;
            }
            root = p;
        }
        while let Some(&p) = self.parent.get(&x) {
            if p == root {
                break;
            }
            self.parent.insert(x, root);
            x = p;
        }
        root
    }

    fn union(&mut self, a: VertexId, b: VertexId) {
        let ra = self.find(a);
        let rb = self.find(b);
        if ra == rb {
            return;
        }
        let rank_a = self.rank.get(&ra).copied().unwrap_or(0);
        let rank_b = self.rank.get(&rb).copied().unwrap_or(0);
        let (keep, drop) = if rank_a < rank_b { (rb, ra) } else { (ra, rb) };
        self.parent.insert(drop, keep);
        if rank_a == rank_b {
            self.rank.insert(keep, rank_a.saturating_add(1));
        }
        if let Some(fv) = self.face_entry.remove(&drop) {
            self.face_entry.entry(keep).or_insert(fv);
        }
        if let Some(mut moved) = self.unseeded.remove(&drop) {
            let dst = self.unseeded.entry(keep).or_default();
            if dst.len() < moved.len() {
                moved.append(dst);
                *dst = moved;
            } else {
                dst.append(&mut moved);
            }
        }
    }
}

/// Replays `deleted_wires` in reverse against the surviving face/wire graph of `shell` to
/// find the last `wire_split_shell` seed vertex `v2` that moved each surviving face
/// component into a new shell in per-edge deletion order.
fn compute_wire_split_seeds(
    b: &Brep,
    all_fus: &[FaceuseId],
    wires: &[EdgeuseId],
    deleted_wires: &[(VertexId, VertexId)],
) -> Result<Vec<VertexId>> {
    use std::collections::{BTreeMap, BTreeSet};

    if all_fus.is_empty() || deleted_wires.is_empty() {
        return Ok(Vec::new());
    }

    let mut dsu = VertexDsu::default();
    let mut face_verts: BTreeSet<VertexId> = BTreeSet::new();
    let mut incident: BTreeSet<VertexId> = BTreeSet::new();

    for &fu in all_fus {
        let verts = faceuse_all_vertices(b, fu)?;
        let Some(&first) = verts.first() else {
            continue;
        };
        for &v in &verts {
            face_verts.insert(v);
            incident.insert(v);
            let r = dsu.find(v);
            dsu.face_entry.entry(r).or_insert(v);
        }
        for &v in verts.iter().skip(1) {
            dsu.union(first, v);
        }
    }
    for &eu in wires {
        let (_, v1) = eu_vertex(b, eu)?;
        incident.insert(v1);
        if let Some(mate) = eu1::mate(b, eu)? {
            let (_, v2) = eu_vertex(b, mate)?;
            incident.insert(v2);
            dsu.union(v1, v2);
        }
    }

    let live_in_shell = incident.clone();
    let mut seen_roots: BTreeSet<VertexId> = BTreeSet::new();
    let mut comp_seeds: Vec<Option<VertexId>> = Vec::new();
    for &v in &face_verts {
        let r = dsu.find(v);
        if seen_roots.insert(r) {
            let idx = comp_seeds.len();
            comp_seeds.push(None);
            dsu.unseeded.insert(r, vec![idx]);
        }
    }

    // Replay deleted wire edges backwards from the last deleted edge to the first.
    // The first split putting a component on the `v2` side is the last `wire_split_shell`
    // call that reordered that component in forward execution.
    let mut wire_adj: BTreeMap<VertexId, Vec<VertexId>> = BTreeMap::new();
    for &(v1, v2) in deleted_wires.iter().rev() {
        let v1_live = incident.contains(&v1) || b.vertex(v1).is_ok();
        let v2_live = incident.contains(&v2) || b.vertex(v2).is_ok();
        if v1 != v2 && v1_live && v2_live {
            let r1 = dsu.find(v1);
            let r2 = dsu.find(v2);
            if r1 != r2 {
                if let Some(comps) = dsu.unseeded.remove(&r2) {
                    let seed = if live_in_shell.contains(&v2) {
                        Some(v2)
                    } else {
                        // `v2` was a deleted wire vertex (or only survives on another
                        // shell): trace the still-present wire chain from `v2` to the
                        // first vertex on a surviving face/wire of this shell.
                        let mut stack = vec![v2];
                        let mut seen = BTreeSet::from([v2]);
                        let mut entry = None;
                        while let Some(u) = stack.pop() {
                            if live_in_shell.contains(&u) {
                                entry = Some(u);
                                break;
                            }
                            if let Some(nbrs) = wire_adj.get(&u) {
                                for &w in nbrs {
                                    if seen.insert(w) {
                                        stack.push(w);
                                    }
                                }
                            }
                        }
                        entry.or_else(|| dsu.face_entry.get(&r2).copied())
                    };
                    if let Some(seed) = seed {
                        for c in comps {
                            if let Some(slot) = comp_seeds.get_mut(c) {
                                *slot = Some(seed);
                            }
                        }
                    }
                }
            }
        }
        wire_adj.entry(v1).or_default().push(v2);
        wire_adj.entry(v2).or_default().push(v1);
        incident.insert(v1);
        incident.insert(v2);
        dsu.union(v1, v2);
    }

    Ok(comp_seeds.into_iter().flatten().collect())
}

/// First vertex on any loop of `fu`, used as a seed for shell traversal.
fn faceuse_seed_vertex(b: &Brep, fu: FaceuseId) -> Result<Option<VertexId>> {
    for lu in eu1::faceuse_loopuses(b, fu, false, None)? {
        if lu1::is_vertex_loopuse(b, lu)? {
            if let Some(vu) = lu1::vertexuse(b, lu)? {
                if let Some(v) = vertexuse::vertex(b, vu)? {
                    return Ok(Some(v));
                }
            }
        } else if let Some(EntityRef::Edgeuse(eu)) = lu1::eu_or_vu(b, lu)? {
            if let Some(vu) = eu1::vertexuse(b, eu)? {
                if let Some(v) = vertexuse::vertex(b, vu)? {
                    return Ok(Some(v));
                }
            }
        }
    }
    Ok(None)
}

/// Generation-stamped arena-index mask with overflow `BTreeSet` fallback for O(1) membership
/// and O(1) reset across shells without any out-of-bounds panic risk.
struct StampMask {
    stamps: Vec<u32>,
    gen: u32,
    overflow: std::collections::BTreeSet<u32>,
}

impl StampMask {
    fn new() -> Self {
        Self {
            stamps: Vec::new(),
            gen: 0,
            overflow: std::collections::BTreeSet::new(),
        }
    }

    fn clear_for_slots(&mut self, slots: usize) {
        self.overflow.clear();
        if self.stamps.len() < slots {
            self.stamps.resize(slots, 0);
        }
        if let Some(next) = self.gen.checked_add(1) {
            self.gen = next;
        } else {
            self.stamps.fill(0);
            self.gen = 1;
        }
    }

    #[inline]
    fn contains(&self, raw: u32) -> bool {
        let idx = raw as usize;
        match self.stamps.get(idx) {
            Some(&s) => s == self.gen,
            None => self.overflow.contains(&raw),
        }
    }

    #[inline]
    fn insert(&mut self, raw: u32) {
        let idx = raw as usize;
        if let Some(slot) = self.stamps.get_mut(idx) {
            *slot = self.gen;
        } else {
            self.overflow.insert(raw);
        }
    }
}

/// Reconciles every surviving touched shell after a batch deletion: destroys empty
/// shells, gives surviving isolated vertices their own vertex shells, and splits any
/// disconnected shell into one shell per connected component in a single pass.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn reconcile_shells_after_batch(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    touched_shells: &std::collections::BTreeSet<ShellId>,
    merged_into: &std::collections::BTreeMap<ShellId, ShellId>,
    shell_wire_edges: &std::collections::BTreeMap<ShellId, Vec<EdgeId>>,
    deleted_edges: &std::collections::BTreeSet<EdgeId>,
    deleted_wire_endpoints: &std::collections::BTreeMap<ShellId, Vec<(VertexId, VertexId)>>,
) -> Result<()> {
    use std::collections::{BTreeMap, BTreeSet};

    if touched_shells.is_empty() {
        return Ok(());
    }

    // Resolve surviving wire edgeuses from the pre-indexed wire map (avoids rescanning
    // `edge_list`).
    let mut shell_wires: BTreeMap<ShellId, Vec<EdgeuseId>> = BTreeMap::new();
    let mut seen_wires: BTreeSet<EdgeId> = BTreeSet::new();
    for wire_list in shell_wire_edges.values() {
        for &e in wire_list {
            if deleted_edges.contains(&e) || !seen_wires.insert(e) || !edge::is_wire(b, e)? {
                continue;
            }
            let Some(eu) = eu1::primary_edgeuse(b, e)? else {
                continue;
            };
            if let EdgeuseOwner::Shell(Some(raw_s)) = b.edgeuse(eu)?.owner {
                let s = resolve_merged_shell(merged_into, raw_s);
                if s != raw_s {
                    b.edgeuse_mut(eu)?.owner = EdgeuseOwner::Shell(Some(s));
                    if let Some(mate) = eu1::mate(b, eu)? {
                        b.edgeuse_mut(mate)?.owner = EdgeuseOwner::Shell(Some(s));
                    }
                }
                if touched_shells.contains(&s) {
                    shell_wires.entry(s).or_default().push(eu);
                }
            }
        }
    }

    let mut shell_iso_verts: BTreeMap<ShellId, Vec<VertexuseId>> = BTreeMap::new();
    let mut iso_candidates: Vec<(VertexuseId, ShellId)> = Vec::new();
    for &v in b.vertex_list() {
        let Some(&vu) = b.vertex(v)?.vertexuses.first() else {
            continue;
        };
        if let VertexuseOwner::Shell(Some(raw_s)) = b.vertexuse(vu)?.owner {
            iso_candidates.push((vu, raw_s));
        }
    }
    for (vu, raw_s) in iso_candidates {
        let s = resolve_merged_shell(merged_into, raw_s);
        if s != raw_s {
            b.vertexuse_mut(vu)?.owner = VertexuseOwner::Shell(Some(s));
        }
        if touched_shells.contains(&s) {
            shell_iso_verts.entry(s).or_default().push(vu);
        }
    }

    let mut visited_fus = StampMask::new();
    let mut visited_eus = StampMask::new();
    let mut comp_fu_mask = StampMask::new();

    for &shell in touched_shells {
        if merged_into.contains_key(&shell) {
            continue;
        }
        let all_fus = match &b.shell(shell)?.members {
            ShellMembers::Faceuses(list) => list.clone(),
            _ => Vec::new(),
        };
        let wires = shell_wires.remove(&shell).unwrap_or_default();
        let iso_verts = shell_iso_verts.remove(&shell).unwrap_or_default();

        if all_fus.is_empty() && wires.is_empty() && iso_verts.is_empty() {
            if let Some(r) = eu1::shell_region(b, shell)? {
                shell::region_remove_shell(b, r, shell)?;
            }
            shell::destroy(k, b, shell, env)?;
            continue;
        }

        let region = eu1::shell_region(b, shell)?.ok_or(null_deref("shell without region"))?;

        if all_fus.is_empty() && wires.is_empty() {
            // Only isolated vertices remain: keep the first in `shell`, spawn new vertex
            // shells for the rest.
            let mut iter = iso_verts.into_iter();
            if let Some(first_vu) = iter.next() {
                set_shell_type(b, shell, ShellType::Vertex)?;
                set_shell_head(b, shell, ShellMembers::Vertexuse(first_vu))?;
                b.vertexuse_mut(first_vu)?.owner = VertexuseOwner::Shell(Some(shell));
            }
            for vu in iter {
                let new_s = b.add_shell_record(crate::topology::Shell {
                    region: Some(region),
                    ..crate::topology::Shell::default()
                })?;
                shell::region_post_insert_shell(b, region, new_s)?;
                set_shell_type(b, new_s, ShellType::Vertex)?;
                set_shell_head(b, new_s, ShellMembers::Vertexuse(vu))?;
                b.vertexuse_mut(vu)?.owner = VertexuseOwner::Shell(Some(new_s));
            }
            continue;
        }

        // Any isolated vertices alongside faces/wires get their own vertex shells.
        for vu in iso_verts {
            let new_s = b.add_shell_record(crate::topology::Shell {
                region: Some(region),
                ..crate::topology::Shell::default()
            })?;
            shell::region_post_insert_shell(b, region, new_s)?;
            set_shell_type(b, new_s, ShellType::Vertex)?;
            set_shell_head(b, new_s, ShellMembers::Vertexuse(vu))?;
            b.vertexuse_mut(vu)?.owner = VertexuseOwner::Shell(Some(new_s));
        }

        let wire_split_seeds = deleted_wire_endpoints
            .get(&shell)
            .map(|dw| compute_wire_split_seeds(b, &all_fus, &wires, dw))
            .transpose()?
            .unwrap_or_default();

        // Partition `all_fus` and `wires` into connected components in one pass.
        // Track visited entities explicitly because `shell_traversal_with_marks` advances
        // `lock`'s mark generation on each call.
        let mut lock = MarkLock::new(core::slice::from_mut(&mut k.context), 0, ALL_MARKS)?;
        let mut marks = Marks::default();
        visited_fus.clear_for_slots(b.faceuses().slot_count());
        let track_eus = !wires.is_empty();
        if track_eus {
            visited_eus.clear_for_slots(b.edgeuses().slot_count());
        }
        let mut components: Vec<(Vec<FaceuseId>, Vec<EdgeuseId>, bool)> = Vec::new();

        let walk_res: Result<()> = (|| {
            for &seed_v in &wire_split_seeds {
                let mut comp_eus = Vec::new();
                let mut comp_fus = Vec::new();
                tt::shell_traversal_with_marks(
                    k,
                    b,
                    &mut marks,
                    seed_v,
                    shell,
                    Some(&mut comp_eus),
                    Some(&mut comp_fus),
                    &lock,
                )?;
                if comp_fus.iter().any(|fu| visited_fus.contains(fu.index())) {
                    continue;
                }
                for &fu in &comp_fus {
                    visited_fus.insert(fu.index());
                }
                if track_eus {
                    for &eu in &comp_eus {
                        visited_eus.insert(eu.index());
                    }
                }
                if !comp_fus.is_empty() || !comp_eus.is_empty() {
                    components.push((comp_fus, comp_eus, true));
                }
            }
            for &fu in &all_fus {
                if visited_fus.contains(fu.index()) {
                    continue;
                }
                let Some(seed_v) = faceuse_seed_vertex(b, fu)? else {
                    continue;
                };
                let mut comp_eus = Vec::new();
                let mut comp_fus = Vec::new();
                tt::shell_traversal_with_marks(
                    k,
                    b,
                    &mut marks,
                    seed_v,
                    shell,
                    Some(&mut comp_eus),
                    Some(&mut comp_fus),
                    &lock,
                )?;
                for &fu_id in &comp_fus {
                    visited_fus.insert(fu_id.index());
                }
                if track_eus {
                    for &eu_id in &comp_eus {
                        visited_eus.insert(eu_id.index());
                    }
                }
                if !comp_fus.is_empty() || !comp_eus.is_empty() {
                    components.push((comp_fus, comp_eus, false));
                }
            }
            for &eu in &wires {
                if visited_eus.contains(eu.index()) {
                    continue;
                }
                let (_, seed_v) = eu_vertex(b, eu)?;
                let mut comp_eus = Vec::new();
                let mut comp_fus = Vec::new();
                tt::shell_traversal_with_marks(
                    k,
                    b,
                    &mut marks,
                    seed_v,
                    shell,
                    Some(&mut comp_eus),
                    Some(&mut comp_fus),
                    &lock,
                )?;
                for &fu_id in &comp_fus {
                    visited_fus.insert(fu_id.index());
                }
                for &eu_id in &comp_eus {
                    visited_eus.insert(eu_id.index());
                }
                if !comp_fus.is_empty() || !comp_eus.is_empty() {
                    components.push((comp_fus, comp_eus, false));
                }
            }
            Ok(())
        })();
        lock.release(core::slice::from_mut(&mut k.context))?;
        walk_res?;

        if components.len() <= 1 {
            if all_fus.is_empty() {
                if let Some((_, comp0_eus, _)) = components.first() {
                    if let Some(&first_eu) = comp0_eus
                        .iter()
                        .find(|&&eu| eu1::is_shell_edgeuse(b, eu).unwrap_or(false))
                        .or_else(|| wires.first())
                    {
                        set_shell_type(b, shell, ShellType::Wire)?;
                        set_shell_head(b, shell, ShellMembers::Edgeuse(first_eu))?;
                    }
                }
            } else if let Some((mut comp0_fus, _, true)) = components.pop() {
                // Match `wire_split_shell`'s face-use order when a wire split moved this
                // component out of the wire-bearing shell.
                for &fu in &all_fus {
                    if !visited_fus.contains(fu.index()) {
                        comp0_fus.push(fu);
                    }
                }
                shell::shell_set_faceuses(b, shell, comp0_fus)?;
            }
            if let Some(faces) = crate::topology::integrity::derived_shell_faces(b, shell) {
                b.shell_mut(shell)?.faces = faces;
            }
            continue;
        }

        // Multiple disconnected components: matching `delete_face_nesting`, move each
        // earlier component into a new shell in `O(|shell|)` total time and keep the last
        // component in `shell`. Unseeded components preserve their original `all_fus` order.
        let Some((mut last_fus, last_eus, last_seeded)) = components.pop() else {
            continue;
        };
        if !last_seeded && !last_fus.is_empty() {
            comp_fu_mask.clear_for_slots(b.faceuses().slot_count());
            for &fu in &last_fus {
                comp_fu_mask.insert(fu.index());
            }
            last_fus = all_fus
                .iter()
                .copied()
                .filter(|fu| comp_fu_mask.contains(fu.index()))
                .collect();
        }
        for &fu in &all_fus {
            if !visited_fus.contains(fu.index()) {
                last_fus.push(fu);
            }
        }

        for (mut comp_fus, comp_eus, seeded) in components {
            if !seeded && !comp_fus.is_empty() {
                comp_fu_mask.clear_for_slots(b.faceuses().slot_count());
                for &fu in &comp_fus {
                    comp_fu_mask.insert(fu.index());
                }
                comp_fus = all_fus
                    .iter()
                    .copied()
                    .filter(|fu| comp_fu_mask.contains(fu.index()))
                    .collect();
            }
            let new_shell = b.add_shell_record(crate::topology::Shell {
                region: Some(region),
                ..crate::topology::Shell::default()
            })?;
            shell::region_post_insert_shell(b, region, new_shell)?;

            if comp_fus.is_empty() {
                let mut first_wire: Option<EdgeuseId> = None;
                for &eu in &comp_eus {
                    if eu1::is_shell_edgeuse(b, eu)? {
                        if first_wire.is_none() {
                            first_wire = Some(eu);
                        }
                        b.edgeuse_mut(eu)?.owner = EdgeuseOwner::Shell(Some(new_shell));
                    }
                }
                if let Some(first_wire) = first_wire {
                    set_shell_type(b, new_shell, ShellType::Wire)?;
                    set_shell_head(b, new_shell, ShellMembers::Edgeuse(first_wire))?;
                }
            } else {
                set_shell_type(b, new_shell, ShellType::Faceuse)?;
                shell::shell_set_faceuses(b, new_shell, comp_fus)?;
                for &eu in &comp_eus {
                    if eu1::is_shell_edgeuse(b, eu)? {
                        b.edgeuse_mut(eu)?.owner = EdgeuseOwner::Shell(Some(new_shell));
                    }
                }
                if let Some(faces) = crate::topology::integrity::derived_shell_faces(b, new_shell) {
                    b.shell_mut(new_shell)?.faces = faces;
                }
            }
        }

        if last_fus.is_empty() {
            if let Some(&first_eu) = last_eus
                .iter()
                .find(|&&eu| eu1::is_shell_edgeuse(b, eu).unwrap_or(false))
            {
                set_shell_type(b, shell, ShellType::Wire)?;
                set_shell_head(b, shell, ShellMembers::Edgeuse(first_eu))?;
            }
            b.shell_mut(shell)?.faces.clear();
        } else {
            set_shell_type(b, shell, ShellType::Faceuse)?;
            shell::shell_set_faceuses(b, shell, last_fus)?;
            if let Some(faces) = crate::topology::integrity::derived_shell_faces(b, shell) {
                b.shell_mut(shell)?.faces = faces;
            }
        }
    }

    Ok(())
}

/// The region nesting part of [`delete_face`] (under its mark lock): drops the shell
/// when nothing is left in it, else splits the topology left in it into connected
/// shells (the last new shell's children go back to the original shell).
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn delete_face_nesting(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    marks: &mut DeletionMarks<'_>,
    lock: &mut MarkLock,
    shell: ShellId,
    any_edgeuse: Option<EdgeuseId>,
    verts: &mut [Option<VertexId>],
    vertex_count: &mut usize,
    new_shell_vertex_count: usize,
) -> Result<()> {
    // (unsigned counts upstream)
    let remaining = |c: usize| c.wrapping_sub(new_shell_vertex_count);
    let mut vertices_needing_new_shell = 0usize;
    if any_edgeuse.is_none() && remaining(*vertex_count) == 0 {
        let r = eu1::shell_region(b, shell)?.ok_or(null_deref("shell without region"))?;
        shell::region_remove_shell(b, r, shell)?;
        // delete pShell
        shell::destroy(k, b, shell, env)?;
    } else {
        // Vertex-only loops supply no boundary edgeuse. An attached wire
        // can nevertheless survive after the shell loses its last faceuse.
        let mut any_edgeuse = any_edgeuse;
        if shell::shell_list_size(b, shell)? == 0 && any_edgeuse.is_none() {
            'vertices: for v in verts.iter().flatten().copied() {
                for vu in vertex::vertexuses(b, v)? {
                    if !vertexuse::is_edge_vertexuse(b, vu)? {
                        continue;
                    }
                    let eu = vertexuse::edgeuse(b, vu)?
                        .ok_or(null_deref("edge vertex use without edge use"))?;
                    if eu1::is_shell_edgeuse(b, eu)? && eu1::shell(b, eu)? == Some(shell) {
                        any_edgeuse = Some(eu);
                        break 'vertices;
                    }
                }
            }
        }

        // See if shell is now a wire shell - if it is point it to an edgeuse
        if shell::shell_list_size(b, shell)? == 0 {
            if let Some(eu) = any_edgeuse {
                set_shell_head(b, shell, ShellMembers::Edgeuse(eu))?;
                set_shell_type(b, shell, ShellType::Wire)?;
            }
        }
        // (an empty list is only an SE(SM_ERR) upstream)

        // single/multiple shell check
        let mut need_traversal = true;
        for v in verts.iter().flatten().copied() {
            // subtract shell vertices - they already have been given their new shells
            if vertex::is_shell_vertex(b, v)? {
                *vertex_count = vertex_count.wrapping_sub(1);
                continue;
            }
            if need_traversal {
                // The walk answers one question: which of the face's vertices the shell
                // still joins to `v`, so it ends at the last of them (not upstream), with a
                // table of marks and with the caller's records alike. Upstream's walk marked
                // everything joined to `v`; those marks belong to this delete's mark
                // generation, released at its end, and nothing reads them after it (#6478:
                // a blend's face deletes walked 548,247 faces on 408 chamfered rims, now
                // 1,594).
                // (a vertex whose test fails stays asked about, so the loop reports the
                // failure after the walk, as before)
                let mut asked = verts
                    .iter()
                    .flatten()
                    .copied()
                    .filter(|&x| !vertex::is_shell_vertex(b, x).unwrap_or(false))
                    .collect();
                marks.with_marks(env.records, env.key_of, |marks| {
                    tt::shell_traversal_to_vertices(k, b, marks, v, shell, &mut asked, lock)
                })?;
                need_traversal = false;
            }
            // subtract marked vertices - they have a home in the original Shell
            if marks.with_marks(env.records, env.key_of, |marks| {
                marks.is_marked(k, Entity::Vertex(v), lock.mark_type())
            }) {
                *vertex_count = vertex_count.wrapping_sub(1);
            }
        }

        // The shell vertices counted in new_shell_vertex_count are already subtracted
        // above.
        vertices_needing_new_shell = *vertex_count;
    }

    // if any vertices no longer connect to pShell - need 1 or more new shells
    if vertices_needing_new_shell == 0 {
        return Ok(());
    }
    lock.new_mark(core::slice::from_mut(&mut k.context))?;
    let mut last_new_shell: Option<ShellId> = None;
    let mut count = verts.len();
    while count > 0 {
        // Now remove all vertices which have been touched by previous traversal.
        for slot in verts.iter_mut() {
            let Some(v) = *slot else { continue };
            if marks.with_marks(env.records, env.key_of, |marks| {
                marks.is_marked(k, Entity::Vertex(v), lock.mark_type())
            }) || vertex::is_shell_vertex(b, v)?
            {
                *slot = None;
                count -= 1;
            }
        }
        if count == 0 {
            break;
        }

        // Now try to find a vertex to traverse again.
        let Some(v) = verts.iter().flatten().copied().next() else {
            break;
        };
        let r = eu1::shell_region(b, shell)?.ok_or(null_deref("shell without region"))?;
        let new_shell = b.add_shell_record(crate::topology::Shell {
            region: Some(r),
            ..crate::topology::Shell::default()
        })?;
        last_new_shell = Some(new_shell);
        shell::region_post_insert_shell(b, r, new_shell)?;
        let mut faceuses = Vec::new();
        let mut edgeuses = Vec::new();
        marks.with_marks(env.records, env.key_of, |marks| {
            tt::shell_traversal_with_marks(
                k,
                b,
                marks,
                v,
                shell,
                Some(&mut edgeuses),
                Some(&mut faceuses),
                lock,
            )
        })?;

        if let (true, Some(&eu)) = (faceuses.is_empty(), edgeuses.first()) {
            // Wire shell
            set_shell_head(b, new_shell, ShellMembers::Edgeuse(eu))?;
            set_shell_type(b, new_shell, ShellType::Wire)?;
        } else if faceuses.is_empty() && edgeuses.is_empty() {
            // Vertex shell
            set_shell_type(b, new_shell, ShellType::Vertex)?;
            let vu = vertex::primary_vertexuse(b, v)?.ok_or(null_deref("vertex without use"))?;
            set_shell_head(b, new_shell, ShellMembers::Vertexuse(vu))?;
            b.vertexuse_mut(vu)?.owner = VertexuseOwner::Shell(Some(new_shell));
        } else {
            // Faceuse shell
            set_shell_type(b, new_shell, ShellType::Faceuse)?;
        }

        // Link all wire edges back to new shell
        for &eu in &edgeuses {
            if eu1::is_shell_edgeuse(b, eu)? {
                b.edgeuse_mut(eu)?.owner = EdgeuseOwner::Shell(Some(new_shell));
                // remember to remove the wire from pShell when appropriate (not with
                // Remove: m_pList = NULL, m_lListSize = 0)
                if b.shell(shell)?.is_wire_shell()
                    && b.shell(shell)?.members == ShellMembers::Edgeuse(eu)
                {
                    set_shell_head(b, shell, ShellMembers::Empty)?;
                }
            }
        }

        // Transfer faceuses from the old shell to the new shell
        shell::shell_move_faceuses(b, shell, new_shell, &faceuses)?;
    }

    // If it's still a Faceuse Shell, pShell should be empty and pLastNewShell should
    // contain something.
    if b.shell(shell)?.is_faceuse_shell() {
        let ok = shell::shell_list_size(b, shell)? == 0
            && b.shell(shell)?.members == ShellMembers::Empty
            && match last_new_shell {
                Some(s) => b.shell(s)?.members != ShellMembers::Empty,
                None => false,
            };
        if !ok {
            return Err(defect(
                "the face use shell still holds members, or no new shell was made, after the \
                 split that moves every member of it into a new shell",
            ));
        }
    }

    // rather than delete pShell - move entities in pLastNewShell to pShell and delete
    // pLastNewShell
    let last = last_new_shell.ok_or(null_deref("no new shell"))?;
    let r = eu1::shell_region(b, shell)?.ok_or(null_deref("shell without region"))?;
    shell::transfer_children(k, b, last, shell, None)?;
    shell::region_remove_shell(b, r, last)?;
    shell::destroy(k, b, last, env)
}

/// The unlinking part of `delete pFU` for each face use (the caller then removes the
/// records): `SmTopology`'s destructor
/// removes a member still in its owner's list (`m_pListOwner->Remove(this)`, status
/// ignored). After region nesting merged the two shells, the mate face use is in the
/// surviving shell, which upstream's explicit `Remove`s no longer reach.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; the corrupt-list errors of
/// [`shell::shell_remove_faceuse`].
fn delete_faceuses(b: &mut Brep, faceuses: [FaceuseId; 2]) -> Result<()> {
    for x in faceuses {
        if let Some(owner) = eu1::faceuse_shell(b, x)? {
            ignore_soft(shell::shell_remove_faceuse(b, owner, x))?;
        }
    }
    Ok(())
}

// ---- slit loops where solids touch (not upstream; issue #746) --------------------------------

/// The bound on [`split_disconnected_shells`]' splits of one shell (the fork's 1024 passes).
const MAX_SHELL_SPLITS: usize = 1024;

/// Not upstream (tangency-labs/solidcore#746, the fork's
/// `SmBrep::RemoveSlitLoopsWhereSolidsTouch`): removes the inner loops of no area a
/// volumetric Boolean leaves where solids touch along a curve inside a face (a cylinder
/// resting on the top of a box, united), then splits the shells joined only through
/// them ([`split_disconnected_shells`]). An inner loop is removed only when each of its
/// edges is used exactly twice by the loop and also bounds another face, which keeps
/// it; its uses go as [`delete_face`] removes a face's (edge uses destroyed through
/// `env`, vertex uses taken off their vertices, the loop uses off their face uses).
/// `SmTrimmingTools::CheckFace` rejects such a loop (bad orientation, zero area), and it
/// bounds nothing: the regularized result is the solids touching there, each whole.
/// Returns whether a loop was removed.
///
/// # Errors
///
/// `SM_ERR_NULL_POINTER` for a loop without both loop uses, an edge use without mate,
/// edge or vertex use, a vertex use without vertex (`NER`); those of the edge use
/// destruction, the topology reads and the shell split.
pub fn remove_slit_loops_where_solids_touch(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
) -> Result<bool> {
    let mut removed = false;
    for f in p1::faces(b, None)? {
        // inner loops only
        let loops = face2::loops(b, f, false, None)?;
        for &l in loops.iter().skip(1) {
            let lu = b.loop_(l)?.loopuse.ok_or_else(|| broken_link(LOOP_NO_LU))?;
            let uses = lu1::edgeuses(b, lu, None, None)?;
            if uses.len() < 2 {
                continue;
            }
            // every edge used twice by the loop, and bounding another face too
            let mut slit = true;
            for &eu in &uses {
                let e = eu1::edge(b, eu)?.ok_or_else(|| broken_link(EU_NO_EDGE))?;
                let mut in_loop = 0usize;
                for &other in &uses {
                    if eu1::edge(b, other)? == Some(e) {
                        in_loop += 1;
                    }
                }
                let other_face = edge::faces(b, e, None)?.iter().any(|&g| g != f);
                slit = in_loop == 2 && other_face;
                if !slit {
                    break;
                }
            }
            if !slit {
                continue;
            }

            // take the loop off its face, then its edge uses and vertex uses off their
            // edges and vertices
            let other_lu = lu1::other_loopuse(b, lu)?.ok_or_else(|| {
                broken_link("a loop use has no mate, though the kernel makes loop uses in pairs")
            })?;
            b.face_mut(f)?.loops.retain(|&x| x != l);
            for x in [lu, other_lu] {
                let fu = lu1::faceuse(b, x)?.ok_or_else(|| {
                    broken_link(
                        "a loop use of a face's loop has no face use, though the kernel puts \
                         every such loop use into the face use it bounds",
                    )
                })?;
                faceuse_remove_loopuse(b, fu, x)?;
            }
            for eu in uses {
                let mate = eu1::mate(b, eu)?.ok_or_else(|| broken_link(EU_NO_MATE))?;
                let e = eu1::edge(b, eu)?.ok_or_else(|| broken_link(EU_NO_EDGE))?;
                edge_remove_edgeuse(b, e, eu)?;
                edge_remove_edgeuse(b, e, mate)?;
                let (vu1, v1) = eu_vertex(b, eu)?;
                vertex_remove_vertexuse(b, v1, vu1)?;
                let (vu2, v2) = eu_vertex(b, mate)?;
                vertex_remove_vertexuse(b, v2, vu2)?;
                crate::topology::edgeuse::p2::destroy(k, b, eu, env)?;
                crate::topology::edgeuse::p2::destroy(k, b, mate, env)?;
            }
            removed = true;
        }
    }
    if removed {
        split_disconnected_shells(k, b)?;
    }
    Ok(removed)
}

/// Not upstream (#16640): collapses the faces of no area whose loop is two edges between the
/// same two vertices, where two surfaces graze each other within tolerance (an arc that
/// crosses the plane of a coplanar face by a fraction of the tolerance). Such a face is the
/// sliver the classification kept between two edges that coincide to within their
/// tolerance, yet were never made one edge: each of the two edges bounds one other face.
/// The face goes (as [`delete_face`] removes it, without the region nesting a solid that
/// stays closed does not need), the first edge takes over the other edge's two uses, with
/// the larger of the two tolerances, and the other edge is destroyed, so the two faces
/// that met the sliver meet at one edge. A face whose edges do not have that shape, or
/// whose uses do not pair up as the radial list of a solid edge's does, is left as it is.
/// Returns whether a face was collapsed.
///
/// # Errors
///
/// `SM_ERR_NULL_POINTER` for a loop, edge use or edge the topology lacks (`NER`); those of
/// the face deletion, the topology reads and the edge destruction.
pub fn collapse_zero_area_two_edge_faces(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
) -> Result<bool> {
    let faces = p1::faces(b, None)?;
    collapse_zero_area_two_edge_faces_among(k, b, env, &faces)
}

/// [`collapse_zero_area_two_edge_faces`] over `faces` only (in their order): a caller that
/// has proved which faces are slivers (`crate::heal::tolerance_defects`) collapses those and
/// leaves every other face as it is. A face of `faces` already gone is skipped.
///
/// # Errors
///
/// As [`collapse_zero_area_two_edge_faces`].
pub fn collapse_zero_area_two_edge_faces_among(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    faces: &[FaceId],
) -> Result<bool> {
    collapse_two_edge_faces_among_inner(k, b, env, faces, true)
}

/// Like [`collapse_zero_area_two_edge_faces_among`], but allows collapsing faces whose
/// edges were already certified coincident in 3D even when small tolerances leave a
/// microscopic nonzero or inverted UV loop area (`require_zero_area == false`).
pub(crate) fn collapse_certified_two_edge_faces_among(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    faces: &[FaceId],
) -> Result<bool> {
    collapse_two_edge_faces_among_inner(k, b, env, faces, false)
}

/// Collapses any two-edge sliver face that fails `SmFace` test 33 ("Face has Coincident
/// Edges") and whose two edges share the same two distinct vertices and are certified
/// coincident within the sum of their tolerances, the bound test 33 judges them by
/// ([`tol::constructed_gap_bound`], [`Curve::proved_together`]). The
/// tighter-tolerance edge is kept so the more accurate boundary curve and its UV trim
/// curves stay undisturbed; the looser edge's face uses move onto it, receive fresh UV
/// trim curves on their surviving face, and let [`update_tolerances_after_boolean`] grow
/// the kept edge's tolerance only if that surviving face requires it, and only for a gap
/// within the sum the pair was proved within. Each collapse runs
/// inside a B-rep snapshot and is kept only if solid closure (`p2::is_manifold_solid`)
/// and full Level-2 validation (`check_brep`, including pointers) do not regress.
///
/// # Errors
///
/// Cancellation or unported dependencies, and those of the initial topology reads.
pub fn collapse_proved_coincident_two_edge_faces(k: &mut Kernel, b: &mut Brep) -> Result<bool> {
    let faces = p1::faces(b, None)?;
    let mut collapsed = false;
    for f in faces {
        k.check_cancelled(OP)?;
        if b.face(f).is_err() {
            continue;
        }
        let loops = face2::loops(b, f, false, None)?;
        let [l] = loops[..] else {
            continue;
        };
        let lu = b.loop_(l)?.loopuse.ok_or_else(|| broken_link(LOOP_NO_LU))?;
        let uses = lu1::edgeuses(b, lu, None, None)?;
        let [use1, use2] = uses[..] else {
            continue;
        };
        let (Some(e1), Some(e2)) = (eu1::edge(b, use1)?, eu1::edge(b, use2)?) else {
            continue;
        };
        if e1 == e2 {
            continue;
        }
        let ends1 = edge::start_end_vertices(b, e1)?;
        let ends2 = edge::start_end_vertices(b, e2)?;
        if ends1.0 == ends1.1 || ends1.0.is_none() || ends1.1.is_none() {
            continue;
        }
        let reversed = if ends1 == ends2 {
            false
        } else if ends1 == (ends2.1, ends2.0) {
            true
        } else {
            continue;
        };
        let (t1, t2) = (b.edge(e1)?.tolerance, b.edge(e2)?.tolerance);
        if !(t1.is_finite() && t2.is_finite()) {
            continue;
        }
        let (keep, gone) = if t1 <= t2 { (e1, e2) } else { (e2, e1) };
        // test 33 calls the pair coincident within the sum of their tolerances, so the
        // proof uses the same bound (validity §8)
        let bound = tol::constructed_gap_bound(k, t1, t2);
        if !(bound.is_finite() && bound > 0.0) {
            continue;
        }
        let (Some(rest_keep), Some(rest_gone)) = (
            other_face_edge_uses(b, keep, f)?,
            other_face_edge_uses(b, gone, f)?,
        ) else {
            continue;
        };
        let (Some(face_keep), Some(face_gone)) =
            (eu1::face(b, rest_keep[0])?, eu1::face(b, rest_gone[0])?)
        else {
            continue;
        };
        if face_keep == face_gone {
            continue;
        }
        // Only act on faces that actually fail SmFace test 33 (coincident edges).
        if crate::topology::face::assert_tests::assert_test_face33(k, b, f)? {
            continue;
        }
        let (Some(c_keep), Some(c_gone)) =
            (b.edge(keep)?.curve.as_ref(), b.edge(gone)?.curve.as_ref())
        else {
            continue;
        };
        let (i_keep, i_gone) = (b.edge(keep)?.interval, b.edge(gone)?.interval);
        let proved = match c_keep.proved_together(k, &i_keep, c_gone, &i_gone, bound, &[]) {
            Ok(v) => v,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => false,
        };
        if !proved {
            continue;
        }
        let was_closed = p2::is_manifold_solid(b)?;
        let before = sliver_check_state(k, b)?;
        let Ok(saved) = b.snapshot() else {
            continue;
        };
        let attempt = (|| -> Result<bool> {
            let edited = edit_brep(k, b, |k, b, scope| {
                if reversed {
                    edge::reverse_orientation(k, b, gone)?;
                }
                let Some(drop_pair) =
                    collapse_two_edge_face_edges(k, b, scope.env, f, keep, gone, false)?
                else {
                    return Ok(false);
                };
                for eu in drop_pair {
                    eu1::delete_uv_trim_curve(b, eu)?;
                }
                for eu in drop_pair {
                    if eu1::uv_trim_curve(b, eu)?.0.is_none() {
                        crate::topology::edgeuse::p3::get_or_create_uv_trim_curve(
                            k, b, eu, false, false, true,
                        )?
                        .status?;
                    }
                }
                Ok(true)
            })?;
            if !edited {
                return Ok(false);
            }
            if was_closed && !p2::is_manifold_solid(b)? {
                return Ok(false);
            }
            crate::topology::brep::validation::update_tolerances_after_boolean(k, b)?;
            // the kept edge stands for both, so the gap the update measured to the faces it
            // took over must lie within the bound proved; the update writes twice that gap
            if tol::gap_past_bound(b.edge(keep)?.tolerance / 2.0, bound) {
                return Ok(false);
            }
            if let Some((before_ptrs, ref before_counts)) = before {
                if let Some((after_ptrs, after_counts)) = sliver_check_state(k, b)? {
                    if (before_ptrs && !after_ptrs)
                        || after_counts
                            .iter()
                            .any(|(key, &n)| n > before_counts.get(key).copied().unwrap_or(0))
                    {
                        return Ok(false);
                    }
                }
            }
            Ok(true)
        })();
        match attempt {
            Ok(true) => collapsed = true,
            Err(e) if e.is_unported_or_cancelled() => {
                b.restore(saved);
                return Err(e);
            }
            Ok(false) | Err(_) => b.restore(saved),
        }
    }
    Ok(collapsed)
}

type SliverFailureCounts = std::collections::BTreeMap<(i64, u64, u64), usize>;

fn sliver_check_state(k: &mut Kernel, b: &mut Brep) -> Result<Option<(bool, SliverFailureCounts)>> {
    if b.naming() == crate::topology::NamingScheme::Unknown {
        return Ok(None);
    }
    let check = crate::topology::brep::validation::check_brep(
        k,
        b,
        crate::topology::brep::validation::CheckLevel::Level2,
    )?;
    let mut counts = std::collections::BTreeMap::new();
    for r in check.failures() {
        *counts
            .entry((r.reporting_type, r.list_index, r.test_index))
            .or_insert(0) += 1;
    }
    Ok(Some((check.pointers.is_passed(), counts)))
}

fn collapse_two_edge_faces_among_inner(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    faces: &[FaceId],
    require_zero_area: bool,
) -> Result<bool> {
    let mut collapsed = false;
    for &f in faces {
        if b.face(f).is_err() {
            continue;
        }
        let loops = face2::loops(b, f, false, None)?;
        let [l] = loops[..] else {
            continue;
        };
        let lu = b.loop_(l)?.loopuse.ok_or_else(|| broken_link(LOOP_NO_LU))?;
        let uses = lu1::edgeuses(b, lu, None, None)?;
        let [use1, use2] = uses[..] else {
            continue;
        };
        let (Some(keep), Some(gone)) = (eu1::edge(b, use1)?, eu1::edge(b, use2)?) else {
            continue;
        };
        if keep == gone {
            continue;
        }
        // the edges run between the same two vertices, the same way
        let ends = edge::start_end_vertices(b, keep)?;
        if ends != edge::start_end_vertices(b, gone)? || ends.0 == ends.1 || ends.0.is_none() {
            continue;
        }
        // the loop has no area; a test that could not answer reads as area, except that a
        // cancellation (or an unported status) stops the collapse, never swallowed (#21915)
        let area =
            match crate::topology::face::p3::compute_loop_orientation(k, b, f, l, None, false) {
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                area => area,
            };
        if require_zero_area && !matches!(area, Ok(OrientType::Unknown)) {
            continue;
        }
        if collapse_two_edge_face_edges(k, b, env, f, keep, gone, true)?.is_some() {
            collapsed = true;
        }
    }
    Ok(collapsed)
}

/// Deletes two-edge face `f`, moves the adjacent face's edge uses from `gone` onto `keep`,
/// and destroys `gone`. Returns the moved edge-use pair on success, or `None` when the
/// manifold/radial checks decline the collapse.
fn collapse_two_edge_face_edges(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    f: FaceId,
    keep: EdgeId,
    gone: EdgeId,
    grow_tolerance: bool,
) -> Result<Option<[EdgeuseId; 2]>> {
    // each edge is used by this face and by one other, as a solid edge is
    let (Some(rest_keep), Some(rest_drop)) = (
        other_face_edge_uses(b, keep, f)?,
        other_face_edge_uses(b, gone, f)?,
    ) else {
        return Ok(None);
    };
    // the uses of the other edge, in the order the list keeps its pairs: the use that
    // runs with the list's primary use first, on the opposite side of the face
    let primary = eu1::orientation(b, rest_keep[0])?;
    let drop_pair = if eu1::orientation(b, rest_drop[0])? == primary {
        rest_drop
    } else {
        [rest_drop[1], rest_drop[0]]
    };
    let (Some(r_keep), Some(r_drop)) =
        (eu1::radial(b, rest_keep[0])?, eu1::radial(b, drop_pair[0])?)
    else {
        return Ok(None);
    };
    if eu1::orientation(b, drop_pair[0])? != primary
        || eu1::orientation(b, rest_keep[1])? == primary
        || eu1::orientation(b, drop_pair[1])? == primary
        || eu1::face(b, r_keep)? != Some(f)
        || eu1::face(b, r_drop)? != Some(f)
        || eu1::faceuse(b, r_keep)? == eu1::faceuse(b, r_drop)?
    {
        return Ok(None);
    }
    let Some(other_face) = eu1::face(b, drop_pair[0])? else {
        return Ok(None);
    };

    delete_face_in(
        k,
        b,
        env,
        &mut DeletionMarks::Retained,
        f,
        DeleteFaceOptions {
            delete_edges_vertices: false,
            do_region_nesting: false,
            region_to_keep: None,
        },
        None,
    )?;

    // the other face's uses move to the edge that stays
    for eu in drop_pair {
        b.edgeuse_mut(eu)?.edge = Some(keep);
    }
    let tolerance = if grow_tolerance {
        b.edge(keep)?.tolerance.max(b.edge(gone)?.tolerance)
    } else {
        b.edge(keep)?.tolerance
    };
    {
        let kept = b.edge_mut(keep)?;
        kept.edgeuses = rest_keep.into_iter().chain(drop_pair).collect();
        kept.tolerance = tolerance;
    }
    b.edge_mut(gone)?.edgeuses.clear();
    for l in face2::loops(b, other_face, false, None)? {
        for used in &mut b.loop_mut(l)?.edges {
            if used.edge == gone {
                used.edge = keep;
            }
        }
    }
    edge::destroy(k, b, gone, env)?;
    Ok(Some(drop_pair))
}

/// The two uses of `e` that are not on face `f`, in the order of the edge's use list, when
/// the list is `f`'s pair and one other face's pair.
fn other_face_edge_uses(b: &Brep, e: EdgeId, f: FaceId) -> Result<Option<[EdgeuseId; 2]>> {
    let list = &b.edge(e)?.edgeuses;
    if list.len() != 4 {
        return Ok(None);
    }
    let mut rest = Vec::with_capacity(2);
    for &eu in list {
        if eu1::face(b, eu)? != Some(f) {
            rest.push(eu);
        }
    }
    let [first, second] = rest[..] else {
        return Ok(None);
    };
    let other = eu1::face(b, first)?;
    if other.is_none() || other != eu1::face(b, second)? {
        return Ok(None);
    }
    Ok(Some([first, second]))
}

/// Moves every vertex use of `del_vertex` onto `survivor`, updates edge vertex caches,
/// notifies `MergeInBrep` and vertex `Destruction`, and deletes `del_vertex`.
/// Requires `del_vertex != survivor` and no remaining edges referencing `del_vertex` without
/// moving their vertex uses (all vertex uses of `del_vertex` move to `survivor`).
pub(crate) fn merge_vertex_into(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    survivor: VertexId,
    del_vertex: VertexId,
) -> Result<()> {
    if survivor == del_vertex {
        return Ok(());
    }
    ignore_soft(brep_notify(
        b,
        env,
        NotifyOperation::MergeInBrep,
        [
            arg(EntityRef::Vertex(survivor)),
            arg(EntityRef::Vertex(del_vertex)),
            brep_arg(b),
        ],
    ))?;
    for vu in vertex::vertexuses(b, del_vertex)? {
        vertex_remove_vertexuse(b, del_vertex, vu)?;
        b.vertex_mut(survivor)?.vertexuses.push(vu);
        b.vertexuse_mut(vu)?.vertex = Some(survivor);
    }
    for e in vertex::edges(b, survivor, None)? {
        let verts = &mut b.edge_mut(e)?.vertices;
        for slot in verts.iter_mut() {
            if *slot == del_vertex {
                *slot = survivor;
            }
        }
    }
    let vref = (env.key_of)(EntityRef::Vertex(del_vertex));
    let key_of = env.key_of;
    ignore_soft(vertex::notify(
        b,
        del_vertex,
        &mut *env.records,
        &mut *env.attributes,
        env.context.as_deref_mut(),
        NotifyOperation::Destruction,
        vref,
        [Some(vref), None, None],
        &|vu| key_of(EntityRef::Vertexuse(vu)),
    ))?;
    b.remove_from_vertex_list(del_vertex);
    b.remove_vertex_record(del_vertex)?;
    let _ = k;
    Ok(())
}

/// Folds a consecutive coincident pair `(keep, gone)` out of `face`'s `loop_id`, stitching
/// `other_keep` and `other_gone` onto `keep` and destroying `gone`.
/// Both edges must share the same start/end vertices and each have four uses (two on `face`
/// among `unlink_eus`, two on a distinct adjacent face), with `loop_id` holding at least four
/// edgeuses before the fold. Returns `Ok(false)` cleanly if radial or orientation checks fail.
pub(crate) fn fold_two_edge_hairpin(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    face: FaceId,
    loop_id: crate::topology::LoopId,
    unlink_eus: [EdgeuseId; 4],
    keep: EdgeId,
    gone: EdgeId,
) -> Result<bool> {
    if keep == gone {
        return Ok(false);
    }
    let ends = edge::start_end_vertices(b, keep)?;
    if ends != edge::start_end_vertices(b, gone)? || ends.0 == ends.1 || ends.0.is_none() {
        return Ok(false);
    }
    let (Some(rest_keep), Some(rest_drop)) = (
        other_face_edge_uses(b, keep, face)?,
        other_face_edge_uses(b, gone, face)?,
    ) else {
        return Ok(false);
    };
    let primary = eu1::orientation(b, rest_keep[0])?;
    let drop_pair = if eu1::orientation(b, rest_drop[0])? == primary {
        rest_drop
    } else {
        [rest_drop[1], rest_drop[0]]
    };
    let (Some(r_keep), Some(r_drop)) =
        (eu1::radial(b, rest_keep[0])?, eu1::radial(b, drop_pair[0])?)
    else {
        return Ok(false);
    };
    if eu1::orientation(b, drop_pair[0])? != primary
        || eu1::orientation(b, rest_keep[1])? == primary
        || eu1::orientation(b, drop_pair[1])? == primary
        || eu1::face(b, r_keep)? != Some(face)
        || eu1::face(b, r_drop)? != Some(face)
        || eu1::faceuse(b, r_keep)? == eu1::faceuse(b, r_drop)?
    {
        return Ok(false);
    }
    let Some(other_face) = eu1::face(b, drop_pair[0])? else {
        return Ok(false);
    };
    if other_face == face || eu1::face(b, rest_keep[0])? == Some(other_face) {
        return Ok(false);
    }
    let (lu0, Some(lu1)) = lu1::loop_loopuses(b, loop_id)? else {
        return Ok(false);
    };
    let (mut c0, mut c1) = (0_usize, 0_usize);
    for &eu in &unlink_eus {
        if eu1::face(b, eu)? != Some(face) {
            return Ok(false);
        }
        let Some(e) = eu1::edge(b, eu)? else {
            return Ok(false);
        };
        if e != keep && e != gone {
            return Ok(false);
        }
        let lu = eu1::loopuse(b, eu)?;
        if lu == Some(lu0) {
            c0 += 1;
        } else if lu == Some(lu1) {
            c1 += 1;
        } else {
            return Ok(false);
        }
    }
    if c0 != 2
        || c1 != 2
        || lu1::edgeuses(b, lu0, None, None)?.len() < 4
        || lu1::edgeuses(b, lu1, None, None)?.len() < 4
    {
        return Ok(false);
    }

    ignore_soft(face_notify(
        b,
        face,
        env,
        NotifyOperation::PreEdit,
        [arg(EntityRef::Face(face)), brep_arg(b), None],
    ))?;

    for &eu in &unlink_eus {
        b.edgeuse_mut(eu)?.uv_trim_curve = None;
        let eu_cw = eu1::cw_edgeuse(b, eu)?.ok_or(null_deref("edge use without CW"))?;
        let eu_ccw = eu1::ccw_edgeuse(b, eu)?.ok_or(null_deref("edge use without CCW"))?;
        let lu = eu1::loopuse(b, eu)?.ok_or(null_deref("edge use without loop use"))?;
        if b.loopuse(lu)?.start == LoopuseStart::Edgeuse(Some(eu)) {
            b.loopuse_mut(lu)?.start = LoopuseStart::Edgeuse(Some(eu_cw));
        }
        b.edgeuse_mut(eu_cw)?.ccw = Some(eu_ccw);
        b.edgeuse_mut(eu_ccw)?.cw = Some(eu_cw);

        let vu = eu1::vertexuse(b, eu)?.ok_or(null_deref("edge use without vertex use"))?;
        let v = vertexuse::vertex(b, vu)?.ok_or(null_deref("vertex use without vertex"))?;
        let e = eu1::edge(b, eu)?.ok_or(null_deref("edge use without edge"))?;
        edge_remove_edgeuse(b, e, eu)?;
        vertex_remove_vertexuse(b, v, vu)?;
        {
            let rec = b.edgeuse_mut(eu)?;
            rec.ccw = None;
            rec.cw = None;
        }
        crate::topology::edgeuse::p2::destroy(k, b, eu, env)?;
        b.remove_vertexuse_record(vu)?;
    }

    let mut remaining_edges = Vec::new();
    for eu in lu1::edgeuses(b, lu0, None, None)? {
        let rec = b.edgeuse(eu)?;
        remaining_edges.push(crate::topology::LoopEdge {
            edge: rec.edge.ok_or(null_deref("loop edgeuse without edge"))?,
            forward: rec.orientation == OrientType::Same,
        });
    }
    b.loop_mut(loop_id)?.edges = remaining_edges;

    for eu in drop_pair {
        b.edgeuse_mut(eu)?.edge = Some(keep);
    }
    let tolerance = b.edge(keep)?.tolerance.max(b.edge(gone)?.tolerance);
    {
        let kept = b.edge_mut(keep)?;
        kept.edgeuses = rest_keep.into_iter().chain(drop_pair).collect();
        kept.tolerance = tolerance;
    }
    b.edge_mut(gone)?.edgeuses.clear();
    for l in face2::loops(b, other_face, false, None)? {
        for used in &mut b.loop_mut(l)?.edges {
            if used.edge == gone {
                used.edge = keep;
            }
        }
    }
    edge::destroy(k, b, gone, env)?;
    Ok(true)
}

/// Not upstream (tangency-labs/solidcore#746, the fork's
/// `SmBrep::SplitDisconnectedShells`): splits each shell into its connected parts, as
/// [`delete_face`] splits a shell a removed face leaves in pieces. The face uses
/// reached through the shell from the first face use's face's first vertex stay; the
/// rest move to a new face-use shell in the same region, which is split in its turn. At
/// most `MAX_SHELL_SPLITS` splits of each shell. A bounded region whose shells split is
/// then regrouped by nesting ([`regroup_split_region`]): the fork gives every part a
/// region of its own, which is right for solids touching along a curve but makes a
/// second solid of a cavity that touched the body's outside.
///
/// # Errors
///
/// Those of the shell traversal, the mark lock, the list edits and the regrouping.
pub fn split_disconnected_shells(k: &mut Kernel, b: &mut Brep) -> Result<()> {
    for r in p1::regions(b, None)? {
        let mut shells = region_shells(b, r)?;
        let mut split = false;
        let mut jj = 0;
        while let Some(&s) = shells.get(jj) {
            jj += 1;
            for _ in 0..MAX_SHELL_SPLITS {
                let all = match &b.shell(s)?.members {
                    ShellMembers::Faceuses(list) => list.clone(),
                    _ => Vec::new(),
                };
                let Some(&first) = all.first() else {
                    break;
                };
                if all.len() < 2 {
                    break;
                }
                let face = eu1::faceuse_face(b, first)?.ok_or_else(|| {
                    broken_link(
                        "a face use has no face, though the kernel makes every face use \
                             for its face",
                    )
                })?;
                let Some(&start) = face_vertices(b, face)?.first() else {
                    break;
                };
                let mut reached = Vec::new();
                let mut marks = Marks::default();
                let mut lock = MarkLock::new(core::slice::from_mut(&mut k.context), 0, ALL_MARKS)?;
                let traversed = tt::shell_traversal(
                    k,
                    b,
                    &mut marks,
                    start,
                    s,
                    None,
                    Some(&mut reached),
                    &lock,
                );
                lock.release(core::slice::from_mut(&mut k.context))?;
                traversed?;
                if reached.len() >= all.len() {
                    break;
                }

                // the face uses not reached go to a new shell in this region
                let new_s = b.add_shell_record(crate::topology::Shell::default())?;
                set_shell_type(b, new_s, ShellType::Faceuse)?;
                shell::region_post_insert_shell(b, r, new_s)?;
                split = true;
                let reached_set: std::collections::BTreeSet<FaceuseId> =
                    reached.into_iter().collect();
                let unreached: Vec<FaceuseId> = all
                    .into_iter()
                    .filter(|fu| !reached_set.contains(fu))
                    .collect();
                shell::shell_move_faceuses(b, s, new_s, &unreached)?;
                // the new shell may have parts of its own: it is split in its turn
                shells.push(new_s);
            }
        }
        if split && Some(r) != b.infinite_region() {
            regroup_split_region(k, b, r)?;
        }
    }
    Ok(())
}

/// Not upstream: the shells of bounded region `r` after [`split_disconnected_shells`] split
/// one of them, regrouped into regions as their nesting says. A region is bounded by one
/// outer shell and the voids that lie directly inside it. A void is a face-use shell the
/// region does not lie inside (closed, its face uses facing out of it, so
/// [`crate::topology::Shell::is_inner_shell`], which is true for the shell holding its
/// region, as [`shell::order_region_shells`] reads it, is false). A void lying directly
/// inside another of `r`'s shells that is not one ([`shell::is_inner_shell_of`]) bounds
/// that shell's region; every other shell is the outer shell of a solid of its own, as
/// solids touching along a curve are. The region of the group holding `r`'s first shell
/// stays `r`; each other group gets a new region with `r`'s void flag. Each group's outer
/// shell is listed first, its voids after it in `r`'s order.
///
/// # Errors
///
/// Those of the ray tests: [`crate::topology::Shell::is_inner_shell`]'s (its `SM_ERR` for
/// a shell its rays cannot classify, [`SolidError::Unported`], a cancelled call), and a
/// [`TopologyFailure::VoidOwnerUndecided`] for a void that no outer shell holds where a
/// nesting test was unsure (`SM_UNSURE`): which solid it bounds is not decided, so the
/// region is not regrouped on a guess. Those of the list edits and dangling ids.
fn regroup_split_region(k: &mut Kernel, b: &mut Brep, r: RegionId) -> Result<()> {
    let shells = region_shells(b, r)?;
    // a void of the region: a closed face-use shell the region does not lie inside (an
    // open shell encloses nothing, so it is no void)
    let mut void = Vec::new();
    for &s in &shells {
        let is_void = b.shell(s)?.is_faceuse_shell()
            && b.shell(s)?.is_closed(b, s)?
            && !crate::topology::Shell::is_inner_shell(k, b, s)?;
        void.push(is_void);
    }
    // each shell's outer shell: itself, or the outer shell a void lies directly inside
    let mut outer: Vec<usize> = (0..shells.len()).collect();
    for (i, &s) in shells.iter().enumerate() {
        if !void.get(i).copied().unwrap_or(false) {
            continue;
        }
        let mut held_by = None;
        let mut unsure = false;
        for (j, &t) in shells.iter().enumerate() {
            if i == j || void.get(j).copied().unwrap_or(true) {
                continue;
            }
            let nested = shell::is_inner_shell_of(k, b, s, Some(t))?;
            if nested == TRUE {
                held_by = Some(j);
                break;
            }
            unsure |= nested == crate::error::SM_UNSURE;
        }
        match held_by {
            Some(j) => {
                if let Some(slot) = outer.get_mut(i) {
                    *slot = j;
                }
            }
            None if unsure => {
                return Err(SolidError::topology(
                    OP,
                    TopologyFailure::VoidOwnerUndecided,
                ))
            }
            None => {}
        }
    }
    let keep = outer.first().copied().unwrap_or(0);
    for (o, &head) in shells.iter().enumerate() {
        if outer.get(o) != Some(&o) {
            continue;
        }
        let group: Vec<ShellId> = std::iter::once(head)
            .chain(
                shells
                    .iter()
                    .enumerate()
                    .filter(|&(i, _)| i != o && outer.get(i) == Some(&o))
                    .map(|(_, &s)| s),
            )
            .collect();
        let region = if o == keep {
            r
        } else {
            let new_r = b.add_region_record(Region::new())?;
            let is_void = b.region(r)?.is_void();
            region_set_is_void(b, new_r, is_void)?;
            b.post_insert_region(new_r)?;
            new_r
        };
        for &s in &group {
            shell::region_remove_shell(b, r, s)?;
        }
        for &s in &group {
            shell::region_post_insert_shell(b, region, s)?;
        }
    }
    Ok(())
}

// ---- wire edges -------------------------------------------------------------------------------

/// The curve the new wire edge gets: `curve` itself when no edge owns it, else a copy
/// (see the module Deviations: upstream's copy is a sliced `SmCurve`).
fn wire_curve(curve: &Curve) -> Curve {
    // (Curve's Clone resets the owner, as the copy constructor)
    curve.clone()
}

/// The identity `curve` is notified under through `context`: the curve object's own
/// kernel-issued key ([`Curve::notify_key`]) when `context`'s identity domain issued
/// it, else a fresh key of that domain, kept on the curve (see the module's
/// Deviations). Upstream passes the `SmCurve` object itself.
///
/// # Errors
///
/// `InvalidInput` once the domain has issued every geometry key.
fn curve_identity(context: &mut Context, curve: &mut Curve) -> Result<ObjectRef> {
    let slot: &mut IdentitySlot = curve.notify_identity_slot();
    let key = context.geometry_key(slot)?;
    Ok(ObjectRef {
        type_code: curve.type_code(),
        key,
    })
}

/// The identity edge `e`'s curve is notified under through `context`
/// ([`Curve::notify_key`]; issued by `context` when it has none of its domain), `None`
/// without a curve.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; `InvalidInput` for an exhausted identity
/// domain.
pub fn edge_curve_identity(
    context: &mut Context,
    b: &mut Brep,
    e: EdgeId,
) -> Result<Option<ObjectRef>> {
    b.edge_mut(e)?
        .curve
        .as_mut()
        .map(|c| curve_identity(context, c))
        .transpose()
}

/// The identity face `f`'s surface is notified under through `context`
/// ([`Surface::notify_key`]; issued by `context` when it has none of its domain),
/// `None` without a surface.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; `InvalidInput` for an exhausted identity
/// domain.
pub fn face_surface_identity(
    context: &mut Context,
    b: &mut Brep,
    f: FaceId,
) -> Result<Option<ObjectRef>> {
    b.face_mut(f)?
        .surface
        .as_mut()
        .map(|s| {
            let type_code = s.type_code();
            let key = context.geometry_key(s.notify_identity_slot())?;
            Ok(ObjectRef { type_code, key })
        })
        .transpose()
}

/// [`edge_curve_identity`] through the edit's issuing context ([`issuer`]).
fn edge_curve_ref(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    e: EdgeId,
) -> Result<Option<ObjectRef>> {
    edge_curve_identity(issuer(&mut k.context, env.context.as_deref_mut()), b, e)
}

/// Binds `curve` (owned by nobody, or copied) to the new edge `e` (`SetCurve(.., FALSE)`
/// then `SetOwner(edge)`).
fn bind_wire_curve(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    e: EdgeId,
    curve: Curve,
) -> Result<()> {
    let mut new_curve = if curve
        .owner()
        .is_some_and(|o| o.type_code == edge_type_code())
    {
        // (a copy: another object, of an identity of its own)
        wire_curve(&curve)
    } else {
        // upstream binds the caller's curve object itself: it is moved in, with its
        // identity, and no second binding can reuse it
        curve
    };
    let _ = new_curve.set_owner(None, None);
    let new_ref = curve_identity(
        issuer(&mut k.context, env.context.as_deref_mut()),
        &mut new_curve,
    )?;
    edge::set_curve(
        b,
        e,
        Some(new_curve),
        SetCurveOptions {
            delete_old_curve: false,
            ..SetCurveOptions::default()
        },
        env,
        [Some(new_ref), None],
    )?;
    // connect Curve to Edge
    let edge_ref = (env.key_of)(EntityRef::Edge(e));
    if let Some(c) = b.edge_mut(e)?.curve.as_mut() {
        let _ = c.set_owner(Some(edge_ref), None);
    }
    b.set_geometry_owner_key(EntityRef::Edge(e), Some(edge_ref));
    Ok(())
}

/// `SmEdge_TYPE`.
const fn edge_type_code() -> i64 {
    edge::TYPE
}

/// `MakeWireEdge`: a new wire edge in `region` (the infinite region for `None`) from
/// `start` to `end` along `curve` over `interval` (`OrientType::Same`: the curve runs
/// from `start` to `end`), with the B-rep tolerance; a vertex further than a quarter
/// of the tolerance from its curve end refreshes its tolerance. Reported as
/// `SM_NO_ADD_TO_BREP`.
///
/// # Errors
///
/// Those of [`p2::make_edge_topology`], of the curve evaluation and of the tolerance
/// refresh; `InvalidInput` for a caller key in the kernel's reserved range or an
/// exhausted identity domain.
#[allow(clippy::too_many_arguments)]
pub fn make_wire_edge(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    region: Option<RegionId>,
    start: VertexId,
    end: VertexId,
    curve: Curve,
    interval: &Extent1d,
    orientation: OrientType,
) -> Result<EdgeId> {
    with_caller_identities(k, b, env, None, |k, b, env| {
        make_wire_edge_in(k, b, env, region, start, end, curve, interval, orientation)
    })
}

/// [`make_wire_edge`] once the identities are checked and seeded ([`with_caller_identities`]).
#[allow(clippy::too_many_arguments)]
fn make_wire_edge_in(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    region: Option<RegionId>,
    start: VertexId,
    end: VertexId,
    curve: Curve,
    interval: &Extent1d,
    orientation: OrientType,
) -> Result<EdgeId> {
    // Check for region default.
    let region = region_or_infinite(b, region);

    // make new edge connected to vertices and region
    let e = p2::make_edge_topology(k, b, region, start, end, env)?;

    // Set edge parameters
    let t = b.tolerance();
    edge::set_tolerance(b, e, t, true, true)?;
    edge::set_interval(b, e, interval)?;
    edge::set_orientation(b, e, orientation)?;

    // bind the curve (or a copy of it) to the new edge
    bind_wire_curve(k, b, env, e, curve)?;

    // set vertex tolerances to include edge end points (pCurve: the bound curve, the
    // caller's object moved in, or its identical copy)
    let bound = b
        .edge(e)?
        .curve
        .as_ref()
        .ok_or(null_deref("wire edge without curve"))?;
    let (p_start, p_end) = (
        bound.evaluate_point(k, interval.min())?,
        bound.evaluate_point(k, interval.max())?,
    );
    let mut tol_sq = b.tolerance();
    tol_sq = (tol_sq / 4.0) * (tol_sq / 4.0);
    if p_start.distance_squared(vertex::point(b, start)?) > tol_sq {
        vertex::refresh_tolerance(b, start, false)?;
    }
    if p_end.distance_squared(vertex::point(b, end)?) > tol_sq {
        vertex::refresh_tolerance(b, end, false)?;
    }

    // Notify of construction of new edge
    ignore_soft(brep_notify(
        b,
        env,
        NotifyOperation::AddToBrep,
        [arg(EntityRef::Edge(e)), brep_arg(b), None],
    ))?;
    Ok(e)
}

/// `MakeWireEdgeVertex`: a new wire edge in `region` (the infinite region for `None`)
/// from `start` to a new vertex at `end_point` along `curve` over `interval`, both with
/// the B-rep tolerance; both vertices refresh their tolerances. Reported as
/// `SM_NO_ADD_TO_BREP` (vertex, then edge). Returns `(edge, vertex)`.
///
/// # Errors
///
/// Those of [`p2::make_edge_vertex_topology`] and of the tolerance refresh;
/// `InvalidInput` for a caller key in the kernel's reserved range or an exhausted
/// identity domain.
#[allow(clippy::too_many_arguments)]
pub fn make_wire_edge_vertex(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    region: Option<RegionId>,
    start: VertexId,
    curve: Curve,
    interval: &Extent1d,
    orientation: OrientType,
    end_point: Point3,
) -> Result<(EdgeId, VertexId)> {
    with_caller_identities(k, b, env, None, |k, b, env| {
        make_wire_edge_vertex_in(
            k,
            b,
            env,
            region,
            start,
            curve,
            interval,
            orientation,
            end_point,
        )
    })
}

/// [`make_wire_edge_vertex`] once the identities are checked and seeded ([`with_caller_identities`]).
#[allow(clippy::too_many_arguments)]
fn make_wire_edge_vertex_in(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    region: Option<RegionId>,
    start: VertexId,
    curve: Curve,
    interval: &Extent1d,
    orientation: OrientType,
    end_point: Point3,
) -> Result<(EdgeId, VertexId)> {
    // Check for region default.
    let region = region_or_infinite(b, region);

    let (e, v) = p2::make_edge_vertex_topology(b, region, start)?;
    let vref = (env.key_of)(EntityRef::Vertex(v));
    let uref = |vu: VertexuseId| (env.key_of)(EntityRef::Vertexuse(vu));
    vertex::set_point(
        b,
        v,
        end_point,
        &mut *env.records,
        &mut *env.attributes,
        env.context.as_deref_mut(),
        vref,
        &uref,
    )?;

    // Set edge and vertex tolerance vector
    let t = b.tolerance();
    edge::set_tolerance(b, e, t, true, true)?;
    vertex::set_tolerance(b, v, t, true, true)?;

    // Set up interval and orientation
    edge::set_interval(b, e, interval)?;
    edge::set_orientation(b, e, orientation)?;

    // bind the curve (or a copy of it) to the new edge
    bind_wire_curve(k, b, env, e, curve)?;

    vertex::refresh_tolerance(b, start, false)?;
    vertex::refresh_tolerance(b, v, false)?;

    // Notify of construction of new edge and vertex
    ignore_soft(brep_notify(
        b,
        env,
        NotifyOperation::AddToBrep,
        [arg(EntityRef::Vertex(v)), brep_arg(b), None],
    ))?;
    ignore_soft(brep_notify(
        b,
        env,
        NotifyOperation::AddToBrep,
        [arg(EntityRef::Edge(e)), brep_arg(b), None],
    ))?;
    Ok((e, v))
}

// ---- SqueezeEdge --------------------------------------------------------------------------------

/// `SqueezeEdge`: squeezes the [vertex-edge-vertex] of edge `e` into the vertex
/// `survivor`: the edge's uses and their vertex uses are removed (loops of just this
/// edge become vertex loops, neighbours skip it, its UV trim curves go), the other
/// vertex's uses move to `survivor`, and the edge and other vertex are deleted. The
/// edge must not be closed.
///
/// # Errors
///
/// `SM_ERR` when `survivor` is not a vertex of `e`, `e` is closed, or a wire edge's
/// other vertex has fewer than two edges (or that edge fewer than two uses);
/// those of `SmFace::Notify` ([`crate::topology::face::p3::notify`]) for an edge in a
/// face; `InvalidInput` for a corrupt shell list, a caller key in the kernel's reserved
/// range or an exhausted identity domain.
pub fn squeeze_edge(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    e: EdgeId,
    survivor: VertexId,
) -> Result<()> {
    with_caller_identities(k, b, env, None, |k, b, env| {
        squeeze_edge_in(k, b, env, e, survivor)
    })
}

/// [`squeeze_edge`] once the identities are checked and seeded ([`with_caller_identities`]).
#[allow(clippy::too_many_lines)]
fn squeeze_edge_in(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    e: EdgeId,
    survivor: VertexId,
) -> Result<()> {
    // get edge vertices
    let v1 = edge::vertex(b, e)?;
    let v2 = edge::other_vertex(b, e, v1)?;

    // check intput - pSurvivingVertex must be one of the edge's vertices
    if v1 != Some(survivor) && v2 != Some(survivor) {
        return Err(SolidError::topology(OP, TopologyFailure::VertexNotOnEdge));
    }

    // check input - edge cannot be a closed loop
    if v1 == v2 {
        return Err(SolidError::topology(OP, TopologyFailure::ClosedEdge));
    }

    // notify Brep and edge they are about to be modified
    ignore_soft(brep_notify(
        b,
        env,
        NotifyOperation::PreEdit,
        [brep_arg(b), None, None],
    ))?;
    let eref = (env.key_of)(EntityRef::Edge(e));
    let bref = p2::brep_ref(b);
    ignore_soft(edge::notify(
        b,
        e,
        env,
        NotifyOperation::PreEdit,
        [Some(eref), Some(bref), None],
    ))?;
    let cref = edge_curve_ref(k, b, env, e)?;
    ignore_soft(brep_notify(
        b,
        env,
        NotifyOperation::RmFromBrep,
        [
            arg(EntityRef::Edge(e)),
            brep_arg(b),
            cref.map(NotifyArg::Object),
        ],
    ))?;

    // locals - vertex to delete, edge->edgeuses
    let del_vertex =
        edge::other_vertex(b, e, Some(survivor))?.ok_or(null_deref("edge without other vertex"))?;
    let edgeuses = edge::edgeuses(b, e, None, None)?;

    // Special case if pEdgeToSqueeze is a wire.
    if vertexuse::edge_is_wire(b, e)? {
        for &eu in &edgeuses {
            let Some(shell) = eu1::shell(b, eu)? else {
                continue;
            };
            // SM_CAST_PTR(SmEdgeuse, pShell->GetList()) == pEU
            if b.shell(shell)?.members != ShellMembers::Edgeuse(eu) {
                continue;
            }
            // We have to change the Shell's pointer to an edge use on the edge on the
            // other side of the vertex that's being deleted.
            let edges = vertex::edges(b, del_vertex, None)?;
            let [e0, e1, ..] = edges[..] else {
                return Err(SolidError::topology(OP, TopologyFailure::WireEndSqueezed));
            };
            let surviving_edge = if e0 == e { e1 } else { e0 };
            let surviving_eus = edge::edgeuses(b, surviving_edge, None, None)?;
            let [s0, s1, ..] = surviving_eus[..] else {
                return Err(defect(
                    "an edge at the vertex has fewer than two edge uses, though the kernel \
                     makes every edge with its two mated edge uses",
                ));
            };
            let surviving_eu = if eu1::orientation(b, eu)? == eu1::orientation(b, s0)? {
                s0
            } else {
                s1
            };
            set_shell_head(b, shell, ShellMembers::Edgeuse(surviving_eu))?;
        }
    } else {
        // Not a wire edge: so it's in a Loop, on a Face.
        let mut lock = MarkLock::new(core::slice::from_mut(&mut k.context), 0, ALL_MARKS)?;
        let res = squeeze_loops(b, env, &edgeuses, e, survivor);
        lock.release(core::slice::from_mut(&mut k.context))?;
        res?;
    }

    // Remove and destroy all squeezeEdge->edgeuses and corresponding vertexuses.
    for &eu in &edgeuses {
        // (dereferenced unchecked upstream)
        let vu = eu1::vertexuse(b, eu)?.ok_or(null_deref("edge use without vertex use"))?;
        let v = vertexuse::vertex(b, vu)?.ok_or(null_deref("vertex use without vertex"))?;
        edge_remove_edgeuse(b, e, eu)?;
        vertex_remove_vertexuse(b, v, vu)?;
        // delete pEU; delete pVU
        b.remove_edgeuse_record(eu)?;
        b.remove_vertexuse_record(vu)?;
    }

    // inform public two vertices are being merged into one
    ignore_soft(brep_notify(
        b,
        env,
        NotifyOperation::MergeInBrep,
        [
            arg(EntityRef::Vertex(survivor)),
            arg(EntityRef::Vertex(del_vertex)),
            brep_arg(b),
        ],
    ))?;

    // Move all deleteVertex->vertexuses to survivingVertex.
    for vu in vertex::vertexuses(b, del_vertex)? {
        vertex_remove_vertexuse(b, del_vertex, vu)?;
        b.vertex_mut(survivor)?.vertexuses.push(vu);
        let v_rec = b.vertexuse_mut(vu)?;
        v_rec.vertex = Some(survivor);
        v_rec.vertex_face_gap.reset();
        v_rec.vertex_edge_gap.reset();
    }

    // Delete squeezeEdge and deleteVertex now that they are removed from the topology
    // graph.
    let vref = (env.key_of)(EntityRef::Vertex(del_vertex));
    let key_of = env.key_of;
    ignore_soft(vertex::notify(
        b,
        del_vertex,
        &mut *env.records,
        &mut *env.attributes,
        env.context.as_deref_mut(),
        NotifyOperation::Destruction,
        vref,
        [Some(vref), None, None],
        &|vu| key_of(EntityRef::Vertexuse(vu)),
    ))?;
    b.remove_from_vertex_list(del_vertex);
    ignore_soft(edge::notify(
        b,
        e,
        env,
        NotifyOperation::Destruction,
        [Some(eref), None, None],
    ))?;
    let expected = p1::default_edge_owner(b, e);
    let owned = b
        .edge(e)?
        .curve
        .as_ref()
        .is_some_and(|c| c.owner().is_some_and(|o| o == expected || o == eref));
    if owned {
        b.edge_mut(e)?.curve = None;
        b.set_geometry_owner_key(EntityRef::Edge(e), None);
    }
    // delete pDelVertex; delete pEdgeToSqueeze (the vertex's record goes last, after
    // the edge's destruction notification that still names it)
    b.remove_edge_record(e)?;
    b.remove_vertex_record(del_vertex)?;
    Ok(())
}

/// Not upstream (tangency-labs/solidcraft#37090): remove a degenerate closed pinch edge
/// `e` (`start == end`) whose edge uses all sit inside multi-edge loops (none is a
/// 1-edge loop or strut), unlinking each edge use from its loop without merging adjacent
/// faces or deleting its vertex.
///
/// # Errors
///
/// [`TopologyFailure::VertexNotOnEdge`] when `e` is not closed;
/// [`TopologyFailure::EdgeNotDeletable`] when `e` is a wire, has no edge uses, or any
/// edge use is adjacent to `e` itself in its loop; otherwise those of the topology edits.
pub fn collapse_closed_edge(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    e: EdgeId,
) -> Result<()> {
    with_caller_identities(k, b, env, None, |k, b, env| {
        collapse_closed_edge_in(k, b, env, e)
    })
}

fn collapse_closed_edge_in(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    e: EdgeId,
) -> Result<()> {
    let v1 = edge::vertex(b, e)?;
    let v2 = edge::other_vertex(b, e, v1)?;
    if v1.is_none() || v1 != v2 {
        return Err(SolidError::topology(OP, TopologyFailure::VertexNotOnEdge));
    }
    if vertexuse::edge_is_wire(b, e)? {
        return Err(SolidError::topology(OP, TopologyFailure::EdgeNotDeletable));
    }
    let edgeuses = edge::edgeuses(b, e, None, None)?;
    if edgeuses.is_empty() {
        return Err(SolidError::topology(OP, TopologyFailure::EdgeNotDeletable));
    }
    // Every edge use must sit between two OTHER edges in its loop so unlinking it leaves
    // every loop closed at `v1` without creating an empty loop or merging faces.
    for &eu in &edgeuses {
        let eu_cw = eu1::cw_edgeuse(b, eu)?.ok_or(null_deref("edge use without CW"))?;
        let eu_ccw = eu1::ccw_edgeuse(b, eu)?.ok_or(null_deref("edge use without CCW"))?;
        if eu1::edge(b, eu_cw)? == Some(e) || eu1::edge(b, eu_ccw)? == Some(e) {
            return Err(SolidError::topology(OP, TopologyFailure::EdgeNotDeletable));
        }
    }

    ignore_soft(brep_notify(
        b,
        env,
        NotifyOperation::PreEdit,
        [brep_arg(b), None, None],
    ))?;
    let eref = (env.key_of)(EntityRef::Edge(e));
    let bref = p2::brep_ref(b);
    ignore_soft(edge::notify(
        b,
        e,
        env,
        NotifyOperation::PreEdit,
        [Some(eref), Some(bref), None],
    ))?;
    let cref = edge_curve_ref(k, b, env, e)?;
    ignore_soft(brep_notify(
        b,
        env,
        NotifyOperation::RmFromBrep,
        [
            arg(EntityRef::Edge(e)),
            brep_arg(b),
            cref.map(NotifyArg::Object),
        ],
    ))?;

    for &eu in &edgeuses {
        if let Some(face) = eu1::face(b, eu)? {
            ignore_soft(face_notify(
                b,
                face,
                env,
                NotifyOperation::PreEdit,
                [arg(EntityRef::Face(face)), brep_arg(b), None],
            ))?;
        }
        b.edgeuse_mut(eu)?.uv_trim_curve = None;
        let eu_cw = eu1::cw_edgeuse(b, eu)?.ok_or(null_deref("edge use without CW"))?;
        let eu_ccw = eu1::ccw_edgeuse(b, eu)?.ok_or(null_deref("edge use without CCW"))?;
        let lu = eu1::loopuse(b, eu)?.ok_or(null_deref("edge use without loop use"))?;
        if b.loopuse(lu)?.start == LoopuseStart::Edgeuse(Some(eu)) {
            b.loopuse_mut(lu)?.start = LoopuseStart::Edgeuse(Some(eu_cw));
        }
        b.edgeuse_mut(eu_cw)?.ccw = Some(eu_ccw);
        b.edgeuse_mut(eu_ccw)?.cw = Some(eu_cw);
    }

    let mut destroy_err: Option<SolidError> = None;
    for &eu in &edgeuses {
        let vu = eu1::vertexuse(b, eu)?.ok_or(null_deref("edge use without vertex use"))?;
        let v = vertexuse::vertex(b, vu)?.ok_or(null_deref("vertex use without vertex"))?;
        edge_remove_edgeuse(b, e, eu)?;
        vertex_remove_vertexuse(b, v, vu)?;
        {
            let rec = b.edgeuse_mut(eu)?;
            rec.ccw = None;
            rec.cw = None;
        }
        if let Err(err) = crate::topology::edgeuse::p2::destroy(k, b, eu, env) {
            if b.edgeuse(eu).is_ok() {
                let _ = b.remove_edgeuse_record(eu);
            }
            let eu_key = (env.key_of)(EntityRef::Edgeuse(eu)).key;
            let _ = env.attributes.clear_attributes(eu_key);
            if destroy_err.is_none() {
                destroy_err = Some(err);
            }
        }
        b.remove_vertexuse_record(vu)?;
    }

    ignore_soft(edge::notify(
        b,
        e,
        env,
        NotifyOperation::Destruction,
        [Some(eref), None, None],
    ))?;
    let expected = p1::default_edge_owner(b, e);
    let owned = b
        .edge(e)?
        .curve
        .as_ref()
        .is_some_and(|c| c.owner().is_some_and(|o| o == expected || o == eref));
    if owned {
        b.edge_mut(e)?.curve = None;
        b.set_geometry_owner_key(EntityRef::Edge(e), None);
    }
    b.remove_edge_record(e)?;
    if let Some(err) = destroy_err {
        return Err(err);
    }
    Ok(())
}

/// The loop part of [`squeeze_edge`]: every edge use of the squeezed edge is taken out
/// of its loop (its UV trim curve deleted; a loop of only this edge becomes a vertex
/// loop at `survivor`).
fn squeeze_loops(
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    edgeuses: &[EdgeuseId],
    e: EdgeId,
    survivor: VertexId,
) -> Result<()> {
    for &eu in edgeuses {
        if let Some(face) = eu1::face(b, eu)? {
            ignore_soft(face_notify(
                b,
                face,
                env,
                NotifyOperation::PreEdit,
                [arg(EntityRef::Face(face)), brep_arg(b), None],
            ))?;
        }

        // remove UVTrimCurves
        b.edgeuse_mut(eu)?.uv_trim_curve = None;

        // See if squeeze edge is a strut edge in CW / CCW direction.
        let eu_cw = eu1::cw_edgeuse(b, eu)?.ok_or(null_deref("edge use without CW"))?;
        let strut_start = eu1::edge(b, eu_cw)? == Some(e);
        let eu_ccw = eu1::ccw_edgeuse(b, eu)?.ok_or(null_deref("edge use without CCW"))?;
        let strut_end = eu1::edge(b, eu_ccw)? == Some(e);

        // Make sure loop's primary edgeuse is not pEU.
        let lu = eu1::loopuse(b, eu)?.ok_or(null_deref("edge use without loop use"))?;
        if b.loopuse(lu)?.start == LoopuseStart::Edgeuse(Some(eu)) {
            b.loopuse_mut(lu)?.start = LoopuseStart::Edgeuse(Some(eu_cw));
        }

        // When edgeuse is a strut on both ends ... convert loop into a vertex loop.
        if strut_start && strut_end {
            let vu = b.add_vertexuse_record(Vertexuse {
                vertex: Some(survivor),
                owner: VertexuseOwner::Loopuse(Some(lu)),
                ..Vertexuse::default()
            })?;
            b.vertex_mut(survivor)?.vertexuses.insert(0, vu);
            b.loopuse_mut(lu)?.start = LoopuseStart::Vertexuse(Some(vu));
        }

        // Change neighbor edgeuse pointers to skip this squeeze edge.
        b.edgeuse_mut(eu_cw)?.ccw = Some(eu_ccw);
        b.edgeuse_mut(eu_ccw)?.cw = Some(eu_cw);
    }
    Ok(())
}

// ---- TurnToNURBS --------------------------------------------------------------------------------

/// Whether `s` is a kind of `SmBSplineSurface` (`SM_CAST_PTR(SmBSplineSurface, ..)`).
/// The B-spline part of a B-spline kind surface with its NURB
/// (`GetOrCreateGwNurbPointer`, which calls the kind's virtual `MakeNurb` when the
/// NURB is missing): borrowed when present; else a cone's, sphere's, torus's or surface
/// of revolution's is made and kept on the surface, as upstream keeps it, and an
/// extrusion's is made on a copy (nothing observable differs). A `MakeNurb` that fails leaves the
/// NULL NURB, as upstream's ignored status does; `None` for another kind.
///
/// # Errors
///
/// [`SolidError::Unported`] from a surface of revolution's `MakeNurb`.
pub fn with_nurb<'a>(k: &Kernel, s: &'a Surface) -> Result<Option<Cow<'a, BSplineSurface>>> {
    // a cone, sphere, torus or surface of revolution makes its NURB on the surface and
    // keeps it (`Surface::kind_with_nurb`, status ignored)
    if let Some(base) = s.revolution_base_with_nurb(k)? {
        return Ok(Some(Cow::Borrowed(base)));
    }
    Ok(match s.kind() {
        SurfaceKind::BSpline(x) => Some(Cow::Borrowed(x)),
        // (the fork's SmProceduralBlend: `new SmBSplineSurface(*pBSS)` slices it to its net)
        SurfaceKind::ProceduralBlend(x) => Some(Cow::Borrowed(x.net())),
        // (the fork's SmBallPatch is an SmBSplineSurface too: its net)
        SurfaceKind::BallPatch(x) => Some(Cow::Borrowed(x.net())),
        SurfaceKind::Plane(x) => Some(x.base_for_query()),
        SurfaceKind::SurfOfExtrusion(x) => {
            if x.base().gw_nurb().is_some() {
                Some(Cow::Borrowed(x.base()))
            } else {
                let mut tmp = x.as_ref().clone();
                match tmp.make_nurb(k) {
                    Err(e) if e.is_unported_or_cancelled() => return Err(e),
                    Ok(()) | Err(_) => {}
                }
                Some(Cow::Owned(tmp.base().clone()))
            }
        }
        _ => None,
    })
}

fn as_bspline_surface(s: &Surface) -> Option<&BSplineSurface> {
    match s.kind() {
        SurfaceKind::BSpline(x) => Some(x),
        SurfaceKind::Plane(x) => Some(x.base()),
        SurfaceKind::SurfOfRevolution(x) => Some(x.base()),
        SurfaceKind::SurfOfExtrusion(x) => Some(x.base()),
        SurfaceKind::Cone(x) => Some(x.rev().base()),
        SurfaceKind::Torus(x) => Some(x.base().base()),
        SurfaceKind::Sphere(x) => Some(x.base().base()),
        SurfaceKind::ProceduralBlend(x) => Some(x.net()),
        // (the fork's SmBallPatch is an SmBSplineSurface too: its net)
        SurfaceKind::BallPatch(x) => Some(x.net()),
        _ => None,
    }
}

/// `TurnToNURBS`: makes every face surface and edge curve of the B-rep a plain
/// B-spline: a B-spline kind (`SmPlane`, `SmSurfOfRevolution`, `SmSphere`, `SmCone`, `SmTorus`) gets its B-spline
/// copy (`ReplaceSurface`, which rebuilds the UV trim curves); an `SmOffsetSurface` of a
/// B-spline kind is approximated (`ApproximateOffsetSurface` at ten times the B-rep
/// tolerance, chord length; a failed approximation skips the face), extended by 2% of
/// its box diagonal (`CreateExtendedSurface`, G1) and replaces the face's surface; a
/// curve of another type is copied (B-spline kinds), lifted (`SmCrvOnSurf`) or
/// approximated. Surfaces of other kinds are kept.
///
/// # Errors
///
/// those of [`p2::replace_surface`] (its `SmFace::Notify` and `CreateUVTrimCurves`,
/// `topology::face::p3`) for any face with an analytic surface; those of the curve lift / approximation;
/// `SM_ERR_NULL_POINTER` when a curve could not be made a B-spline or an offset's base
/// is not a B-spline kind (`NER`); those of the offset's bounding box and extension;
/// `InvalidInput` for a caller key in the kernel's reserved range or an exhausted
/// identity domain.
pub fn turn_to_nurbs(k: &mut Kernel, b: &mut Brep, env: &mut NotifyEnv<'_>) -> Result<()> {
    with_caller_identities(k, b, env, None, |k, b, env| {
        turn_to_nurbs_in(
            k,
            b,
            env,
            &|f| arena_identity(CacheObject::Face(f)),
            &|e| arena_identity(CacheObject::Edge(e)),
            &|e| arena_identity(CacheObject::Edge(e)),
        )
    })
}

/// The same conversion with the actual geometry owners of a caller-key edit.
/// The arena entrypoint retains its legacy owner convention; native construction
/// and production stores supply the identities held by their geometry objects.
pub(crate) fn turn_to_nurbs_with_geometry_owners(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    geometry_owner: &dyn Fn(EntityRef) -> ObjectRef,
) -> Result<()> {
    let key_of = env.key_of;
    with_caller_identities(k, b, env, None, |k, b, env| {
        turn_to_nurbs_in(
            k,
            b,
            env,
            &|f| geometry_owner(EntityRef::Face(f)),
            &|e| geometry_owner(EntityRef::Edge(e)),
            &|e| key_of(EntityRef::Edge(e)),
        )
    })
}

/// [`turn_to_nurbs`] once the identities are checked and seeded ([`with_caller_identities`]).
fn turn_to_nurbs_in(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    face_owner: &dyn Fn(FaceId) -> ObjectRef,
    edge_owner: &dyn Fn(EdgeId) -> ObjectRef,
    new_edge_owner: &dyn Fn(EdgeId) -> ObjectRef,
) -> Result<()> {
    ignore_soft(brep_notify(
        b,
        env,
        NotifyOperation::PreEdit,
        [brep_arg(b), None, None],
    ))?;

    // for every Brep->Surface (GetSurfaces, then the surface's face)
    let faces = p1::surface_owners(b, None, face_owner)?;
    for f in faces {
        let surface = b
            .face(f)?
            .surface
            .as_ref()
            .ok_or(null_deref("face without surface"))?;
        let Some(_) = as_bspline_surface(surface) else {
            // (only an offset surface has the offset surface's type code)
            let SurfaceKind::OffsetSurface(offset) = surface.kind() else {
                continue;
            };

            // it is an offset surface (ApproximateOffsetSurface's
            // GetOrCreateGwNurbPointer makes a missing NURB; NER there without one)
            let base = with_nurb(k, offset.base_surface())?.ok_or_else(|| {
                SolidError::topology(
                    OP,
                    TopologyFailure::SurfaceWithoutNurbs {
                        entity: Some(EntityRef::Face(f)),
                    },
                )
            })?;

            // offset tolerance should be quite large compared to brep tol
            let approx_tol_3d = b.tolerance() * 10.0;

            // convert (approximate) offset surface to NURB (1 = chord length)
            let new_bss = match base.approximate_offset_surface(
                offset.offset_distance(),
                approx_tol_3d,
                OffsetParamType::ChordLength,
            ) {
                Ok(x) => x,
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                // SE(SM_ERR_INVALID_INPUT); continue
                Err(_) => continue,
            };

            // delete current UV trimming curves (status not checked upstream)
            ignore_soft(trimming_tools::clear_uv_trim_curves(b, f))?;

            // first extend the new surface in all directions by a small amount
            let new_surface = Surface::from(new_bss);
            let domain = new_surface.natural_uv_domain_with_nurb(k)?;
            // (status not checked upstream; fork 60a8a51 passes it on: `SER`)
            let srf_bbox = new_surface
                .calculate_bounding_box(k, &domain, [true, false, false], true)?
                .normal_box
                .unwrap_or_else(Extent3d::new);
            let mut size = srf_bbox.size().length();
            if size >= 1.0e15 || size <= 0.0 {
                size = 1.0;
            }
            let extend_distance = 0.02 * size;
            let ext = new_surface
                .extended_sides(
                    k,
                    &crate::surface::side::BoxSide::ALL,
                    crate::surface::extend::Continuity::Tangent,
                    extend_distance,
                )?
                .surface;
            let face_ref = (env.key_of)(EntityRef::Face(f));
            p2::replace_surface(k, b, env, f, ext, face_ref, OldSurface::Delete, true)?;
            continue;
        };
        if surface.type_code() == BSplineSurface::TYPE {
            continue;
        }
        // new SmBSplineSurface(*pBSS): the copy constructor's GetOrCreateGwNurbPointer
        // makes a missing NURB first
        let new_bss = Surface::from(
            with_nurb(k, surface)?
                .ok_or_else(|| {
                    broken_link(
                        "the surface gave no NURBS form, though `with_nurb` gives one for \
                         every kind `as_bspline_surface` found a B-spline in",
                    )
                })?
                .into_owned(),
        );
        let face_ref = (env.key_of)(EntityRef::Face(f));
        p2::replace_surface(k, b, env, f, new_bss, face_ref, OldSurface::Delete, true)?;
    }

    // for every Brep->Curve
    let edges = p1::curve_owners(b, None, edge_owner)?;
    for e in edges {
        let curve = b.edge(e)?.curve.as_ref().ok_or_else(|| {
            broken_link("the edge has no curve, though `curve_owners` listed it for its curve")
        })?;
        if curve.type_code() == BSplineCurve::TYPE {
            // SetCurve(pCurve, FALSE) with the edge's own curve: nothing happens
            continue;
        }
        let edge_tol = b.edge(e)?.tolerance;
        let approx_tol = 0.5 * edge_tol;
        let mut bsc: Option<Curve> = None;

        // Copy pCurve if it's a kind of SmBSplineCurve. The copy constructor's
        // GetOrCreateGwNurbPointer makes a missing NURB first: a line or conic whose
        // NURB was never built would otherwise give a B-spline without one, which the
        // scaling transform then refuses (status 1001).
        if let Some(base) = crate::curve::from_parameters::b_spline_part(k, curve)? {
            bsc = Some(Curve::from(base.into_owned()));
        }

        // LiftCurve is pCurve is an SmCrvOnSurf (status ignored)
        if let CurveKind::CrvOnSurf(cos) = curve.kind() {
            // (`*SM_CAST_PTR(SmBSplineCurve, GetUVCurve())`: dereferenced unchecked)
            if curve_bspline_base(cos.uv_curve()).is_none() {
                return Err(null_deref("curve on surface without a B-spline UV curve"));
            }
            // (`pCrvOnSurf->GetBaseSurface()`: the curve's own surface, not a copy)
            let base = cos.surface();
            let ivl = b.edge(e)?.interval;
            match base.lift_curve(
                k,
                &base.natural_uv_domain_with_nurb(k)?,
                cos.uv_curve(),
                &ivl,
                approx_tol,
                false,
            ) {
                Ok(l) => bsc = Some(l.curve),
                Err(err) if err.is_unported_or_cancelled() => return Err(err),
                Err(_) => {}
            }
        }

        // Approximate pCurve if we don't have a SmBSplineCurve yet; we must have one after
        let bsc = if let Some(bsc) = bsc {
            bsc
        } else {
            // (upstream ignores the knots' status; their failure is kept as the cause)
            let mut knots_failure = None;
            let (knots, _) = match curve.knots(k, None) {
                Ok(x) => x,
                Err(err) if err.is_unported_or_cancelled() => return Err(err),
                Err(err) => {
                    knots_failure = Some(err);
                    (Vec::new(), Vec::new())
                }
            };
            let opts = crate::curve::curve::p1::ApproximateCurveOptions::default();
            match curve.approximate_curve(k, &knots, approx_tol, &opts) {
                Ok(a) => a.curve,
                Err(err) if err.is_unported_or_cancelled() => return Err(err),
                Err(err) => {
                    return Err(Failure::new(OP, TopologyFailure::CurveNotApproximated)
                        .caused_by(knots_failure.unwrap_or(err))
                        .into_error())
                }
            }
        };

        // Update the edge: drop the old curve (TRUE = delete preExisting Curve)
        // (the new curve exists while the old one does: distinct identities)
        let old_ref = edge_curve_ref(k, b, env, e)?.ok_or_else(|| {
            broken_link(
                "the edge's curve has no identity, though the edge has a curve and every curve \
                 is given one",
            )
        })?;
        let mut bsc = bsc;
        let r = curve_identity(issuer(&mut k.context, env.context.as_deref_mut()), &mut bsc)?;
        edge::set_curve(
            b,
            e,
            None,
            SetCurveOptions {
                delete_old_curve: true,
                ..SetCurveOptions::default()
            },
            env,
            [None, Some(old_ref)],
        )?;
        let mut new_curve = bsc;
        let _ = new_curve.set_owner(None, None);
        edge::set_curve(
            b,
            e,
            Some(new_curve),
            SetCurveOptions::default(),
            env,
            [Some(r), None],
        )?;
        let edge_ref = new_edge_owner(e);
        if let Some(c) = b.edge_mut(e)?.curve.as_mut() {
            let _ = c.set_owner(Some(edge_ref), None);
        }
        b.set_geometry_owner_key(EntityRef::Edge(e), Some(edge_ref));
    }
    Ok(())
}

/// The `SmBSplineCurve` part of a curve that is a kind of it (`SmLine`, the conics).
fn curve_bspline_base(c: &Curve) -> Option<&BSplineCurve> {
    match c.kind() {
        CurveKind::BSpline(x) => Some(x),
        CurveKind::Line(x) => Some(x.base()),
        CurveKind::Ellipse(x) => Some(x.base()),
        CurveKind::Parabola(x) => Some(x.base()),
        CurveKind::Hyperbola(x) => Some(x.base()),
        _ => None,
    }
}

// ---- OrientTrimmedSurfaces ----------------------------------------------------------------------

/// What [`orient_trimmed_surfaces`] found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OrientResult {
    /// `rbMaybeNotClosedSolid`: inconsistent ray votes, the B-rep may not be a closed
    /// solid.
    pub maybe_not_closed_solid: bool,
}

/// `OrientTrimmedSurfaces`: orients the faces so that their normals point out of
/// (`normals_outward`) or into the solid. The faces are taken in list order
/// ([`p1::faces`]); each one not yet reached is a seed. A seed listed in `faces_to_swap_uv`
/// (`pOptFacesToSwapUV`) is swapped first; a listed face reached from a seed is not
/// swapped first, but counts reversed in the vote. Unless `just_unify_normals`, a seed that
/// is a boundary between two different regions is oriented by them, with no ray (its
/// upward face use is made to look into the infinite region or a void one), and is done.
/// Any other seed's orientation is voted by firing rays from points inside it, and it
/// collects a set, the faces reached from it across manifold edges (collected again within
/// an angle when the first collection reaches more faces than are left); the smaller of the
/// set's two differently oriented parts, the seed's vote counted with them, is reversed
/// (`SmFace::SwapUV`).
///
/// With `just_unify_normals` no ray votes and no region test: the faces of each set are
/// only made to agree across their shared edges, the smaller part reversed
/// ([`SheetSide::MostFaces`]; [`unify_normals`] takes the side).
///
/// # Errors
///
/// `SM_ERR` for a face without edges; `SM_ERR_ASSERT_FAILURE` for a non-orientable
/// B-rep; [`SolidError::Unported`]: the ray votes need the B-rep box (`query.brep`) and
/// edge use evaluation (`topology.edgeuse_p3`), the angle-limited collection
/// `SmEdgeuse::EvaluateBinormal` (`topology.edgeuse_p3`), `SmFace::SwapUV` its
/// `face_p3`/`face_p4` callees; `InvalidInput` for a caller key in the kernel's
/// reserved range.
pub fn orient_trimmed_surfaces(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    marks: &mut Marks,
    normals_outward: bool,
    just_unify_normals: bool,
    faces_to_swap_uv: Option<&[FaceId]>,
) -> Result<OrientResult> {
    with_caller_identities(k, b, env, None, |k, b, env| {
        orient_trimmed_surfaces_in(
            k,
            b,
            env,
            marks,
            normals_outward,
            just_unify_normals.then_some(SheetSide::MostFaces),
            faces_to_swap_uv,
        )
    })
}

/// Which way an open sheet faces once its faces are made to agree ([`unify_normals`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SheetSide {
    /// The way most of its faces face, its first face's where as many face each way (upstream's
    /// rule).
    MostFaces,
    /// The way its first face, in the B-rep's face order, faces, however many of the others face
    /// the other way.
    FirstFace,
}

/// [`orient_trimmed_surfaces`] told to only unify the normals: the faces of each set reached
/// across manifold edges are made to agree across their shared edges, with no ray. A set with a
/// lamina edge is an open sheet and faces as `side` says. A set without one (a closed shell) has
/// its smaller part reversed whatever `side` is, also beside an open sheet in the same B-rep.
///
/// # Errors
///
/// Those of [`orient_trimmed_surfaces`].
pub fn unify_normals(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    marks: &mut Marks,
    side: SheetSide,
) -> Result<OrientResult> {
    with_caller_identities(k, b, env, None, |k, b, env| {
        orient_trimmed_surfaces_in(k, b, env, marks, true, Some(side), None)
    })
}

/// [`orient_trimmed_surfaces`] or, with a side to `unify` open sheets to, [`unify_normals`], once
/// the identities are checked and seeded ([`with_caller_identities`]).
#[allow(clippy::too_many_lines)]
fn orient_trimmed_surfaces_in(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    marks: &mut Marks,
    normals_outward: bool,
    unify: Option<SheetSide>,
    faces_to_swap_uv: Option<&[FaceId]>,
) -> Result<OrientResult> {
    let mut lock = MarkLock::new(core::slice::from_mut(&mut k.context), 0, ALL_MARKS)?;
    let mark = lock.mark_type();
    let res = orient_body(
        k,
        b,
        env,
        marks,
        mark,
        normals_outward,
        unify,
        faces_to_swap_uv,
    );
    lock.release(core::slice::from_mut(&mut k.context))?;
    res
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn orient_body(
    k: &Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    marks: &mut Marks,
    mark: MarkType,
    normals_outward: bool,
    unify: Option<SheetSide>,
    faces_to_swap_uv: Option<&[FaceId]>,
) -> Result<OrientResult> {
    // init output
    let mut maybe_not_closed = false;

    let tolerance = b.tolerance();
    let faces = p1::faces(b, None)?;
    let mut faceuses_processed = 0usize;
    let mut swap_faces: Vec<FaceId> = Vec::new();
    let in_swap = |f: FaceId| faces_to_swap_uv.is_some_and(|l| l.contains(&f));
    // The B-rep's bounding sphere radius, taken at the first ray vote. The loop only swaps
    // faces' UVs, which moves no vertex or edge curve, so the box is the same for every
    // face: one box per pass, not one per face (that was faces x faces on a large part).
    let mut radius: Option<f64> = None;

    // Check orientation of each face
    for &face in &faces {
        // if we have processed a faceuse from each face, we're done
        if faceuses_processed >= faces.len() {
            break;
        }

        // skipped processed faces
        if marks.is_marked(k, Entity::Face(face), mark) {
            continue;
        }

        // processing this face uses a faceuse
        faceuses_processed += 1;

        // init voting for rayfire
        let mut same_faces: Vec<FaceId> = Vec::new();
        let mut reverse_faces: Vec<FaceId> = Vec::new();

        // shouldn't be necessary, but avoid ever touching this face again
        marks.mark(k, Entity::Face(face), mark);

        // If this face needs swapping, do it. Aids in bookkeeping later.
        if in_swap(face) {
            // (no SER upstream; fork 60a8a51 passes the status on)
            face1::swap_uv_with_notifications(k, b, face, env)?;
        }

        let (reverse_votes, same_votes) = if unify.is_some() {
            (0u32, 10u32)
        } else {
            match orient_ray_votes(
                k,
                b,
                env,
                marks,
                mark,
                face,
                normals_outward,
                tolerance,
                &mut radius,
            )? {
                RayVotes::Skip => continue,
                RayVotes::Votes {
                    reverse,
                    same,
                    maybe_not_closed: m,
                } => {
                    maybe_not_closed |= m;
                    (reverse, same)
                }
            }
        };

        if reverse_votes == same_votes {
            maybe_not_closed = true;
            continue;
        }

        // votes for deciding which set of faces to flip
        let mut n_reverse = 0u32;
        let mut n_same = 0u32;

        let mut faceuses = Vec::new();
        let up = face2::upward_faceuse(b, face)?.ok_or(null_deref("face without face use"))?;
        let start = if reverse_votes > same_votes {
            // collect all connected downward faceuses
            eu1::faceuse_mate(b, up)?.ok_or(null_deref("face use without mate"))?
        } else {
            // collect all connected upward faceuses
            up
        };
        eu1::faceuse_collect_adjacent(k, b, start, &mut faceuses, None)?;

        // if we get too many faceuses, use a geometric contraint to pick off fewer
        let remaining = faces.len().wrapping_sub(faceuses_processed);
        if faceuses.len() > remaining {
            let angle = crate::math::PI * (11.0 / 12.0);
            faceuses.clear();
            eu1::faceuse_collect_adjacent(k, b, start, &mut faceuses, Some(angle))?;
            if faceuses.len() > remaining {
                // upstream's assert "Nonorientable Brep, gathered faceuses from both sides
                // of some face."
                return Err(SolidError::topology(OP, TopologyFailure::GatheredBothSides));
            }
        }
        faceuses_processed += faceuses.len();

        if reverse_votes > same_votes {
            if same_votes > 0 {
                maybe_not_closed = true;
            }
            reverse_faces.push(face);
            n_reverse += 1;
        } else {
            if reverse_votes > 0 {
                maybe_not_closed = true;
            }
            same_faces.push(face);
            n_same += 1;
        }

        // Faceuses collected are on the positive side and should have same orientation.
        for &fu in &faceuses {
            let swapping = eu1::faceuse_face(b, fu)?.ok_or(null_deref("face use without face"))?;
            marks.mark(k, Entity::Face(swapping), mark);
            if eu1::faceuse_orientation(b, fu)? == OrientType::Opposite {
                if in_swap(swapping) {
                    n_same += 1;
                } else {
                    n_reverse += 1;
                }
                reverse_faces.push(swapping);
            } else {
                if in_swap(swapping) {
                    n_reverse += 1;
                } else {
                    n_same += 1;
                }
                same_faces.push(swapping);
            }
        }

        // If more sReverse votes than sSame votes, we flip the sSameFaces. Not upstream: with
        // [`SheetSide::FirstFace`] the seed of an open sheet keeps its side whatever the count.
        // The set is judged once it is collected, so a closed shell beside a sheet in the
        // same B-rep is still oriented by the count.
        let seed_keeps_side =
            unify == Some(SheetSide::FirstFace) && has_lamina_edge(b, up, &faceuses)?;
        if n_reverse > n_same && !seed_keeps_side {
            swap_faces.extend(same_faces);
        } else {
            swap_faces.extend(reverse_faces);
        }
    }

    // SwapUV on faces to be reversed
    ignore_soft(brep_notify(
        b,
        env,
        NotifyOperation::PreEdit,
        [brep_arg(b), None, None],
    ))?;
    for f in swap_faces {
        face1::swap_uv_with_notifications(k, b, f, env)?;
    }
    Ok(OrientResult {
        maybe_not_closed_solid: maybe_not_closed,
    })
}

/// Whether a set of faces [`orient_body`] collected is an open sheet: whether an
/// edge of its `seed` or of one of the `reached` face uses is a lamina edge.
fn has_lamina_edge(b: &Brep, seed: FaceuseId, reached: &[FaceuseId]) -> Result<bool> {
    for &fu in core::iter::once(&seed).chain(reached) {
        for eu in eu1::faceuse_edgeuses(b, fu, false, None)? {
            let e = eu1::edge(b, eu)?.ok_or(null_deref("edge use without edge"))?;
            if eu1::edge_is_lamina(b, e)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// The ray vote of one face in [`orient_trimmed_surfaces`].
enum RayVotes {
    /// The face separates two regions: it is done (swapped unless its upward face use
    /// faces the infinite region).
    Skip,
    /// The reverse / same votes and whether the rays were inconsistent.
    Votes {
        reverse: u32,
        same: u32,
        maybe_not_closed: bool,
    },
}

/// The ray firing of [`orient_trimmed_surfaces`] for `face`: up to two consistent
/// ray pairs from points inside the face (on trimmed iso curves through test points
/// of its edge uses), each voting whether the face normal points into the solid. (Not
/// upstream) A pair with a face hit off its start that is a limit root gives no vote and
/// counts as no ray, consistent or not: the next test point is tried.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn orient_ray_votes(
    k: &Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    marks: &mut Marks,
    mark: MarkType,
    face: FaceId,
    normals_outward: bool,
    tolerance: f64,
    radius: &mut Option<f64>,
) -> Result<RayVotes> {
    // five more or less random points
    let test_param = [0.234_567, 0.567_891, 0.789_123, 0.156_789, 0.856_789];

    // Random vector
    let ray_vec = Vec3::new(1.23456, 2.34567, 3.45678).unitize()?;

    // Brep BoundingBox and BoundingSphere (once per orient pass: `radius` keeps it)
    let radius = if let Some(r) = *radius {
        r
    } else {
        k.work_counters.add_orient_box();
        let r = brep_bounding_box(k, b, true, false, true)?
            .sphere_bound()
            .radius;
        *radius = Some(r);
        r
    };

    let fu = face2::upward_faceuse(b, face)?.ok_or(null_deref("face without face use"))?;
    let other_fu = eu1::faceuse_mate(b, fu)?.ok_or(null_deref("face use without mate"))?;

    // When Faceuse is a boundary between two different Regions
    let r1 = eu1::faceuse_region(b, fu)?;
    let r2 = eu1::faceuse_region(b, other_fu)?;
    if r1 != r2 {
        // when upwardFaceuse is connected to infiniteRegion: no work needs to be done
        if r1 == b.infinite_region() {
            return Ok(RayVotes::Skip);
        }
        // (not upstream, #29713) a face of a cavity looks into the cavity's own void
        // region, which is as right as looking into the infinite one
        if let Some(r) = r1 {
            if region_is_void(b, r)? {
                return Ok(RayVotes::Skip);
            }
        }
        // point into different Regions and the first is NOT a void one
        face1::swap_uv_with_notifications(k, b, face, env)?;
        marks.mark(k, Entity::Face(face), mark);
        return Ok(RayVotes::Skip);
    }

    // Get upward facuse and its edgeuses
    let fu = face2::upward_faceuse(b, face)?.ok_or(null_deref("face without face use"))?;
    let edgeuses = eu1::faceuse_edgeuses(b, fu, false, None)?;
    if edgeuses.is_empty() {
        return Err(SolidError::topology(OP, TopologyFailure::FaceWithoutEdges));
        // Face needs to have at least one edge
    }

    let mut reverse = 0u32;
    let mut same = 0u32;
    let mut bad_count = 0u32;
    let mut maybe_not_closed = false;
    let mut rays_fired = 0u32;
    'edgeuses: for &eu in &edgeuses {
        if rays_fired >= 2 {
            break;
        }
        for &t in &test_param {
            if rays_fired >= 2 {
                break;
            }
            // get edgeuse testPoint on the face.
            let (pnt, tan) = normalized_evaluate(k, b, eu, t, true, true)?;

            // build temporary isoParam Curve through the testPoint
            let surface = b
                .face(face)?
                .surface
                .as_ref()
                .ok_or(null_deref("face without surface"))?;
            let (dir, at) = if tan.x.abs() > tan.y.abs() {
                (crate::nurbs::b_spline_surface::SurfParamType::U, pnt.x)
            } else {
                (crate::nurbs::b_spline_surface::SurfParamType::V, pnt.y)
            };
            let iso = surface
                .create_iso_parametric_curve(k, dir, at, b.tolerance(), None, false)?
                .curve;

            // trim isoParamCurve to Face
            let trimmed = face2::create_curves_by_trimming(
                k,
                b,
                face,
                Some(tolerance),
                Some(&[Some(iso)]),
                None,
                true,
                false,
            )?;
            let trimmed = trimmed.curves_3d.unwrap_or_default();

            // skip isoParamCurves outside of the face
            let Some(curve) = trimmed.first() else {
                continue;
            };

            // get a point on the face far from its trim edges
            let ivl = curve.natural_interval();
            let point_in_face = curve.evaluate_point(k, ivl.evaluate(test_param[1]))?;

            // Get Surface Normal for this point.
            let dom = b.face(face)?.uv_domain;
            // the face's surface reaches its face's cache (smsurf_GetSurfaceCache),
            // made on the B-rep: an exact evaluation copy of the surface meanwhile (the
            // face's surface, read again after the trimming's in-place edits)
            let surface = b
                .face(face)?
                .surface
                .as_ref()
                .ok_or(null_deref("face without surface"))?
                .clone_for_evaluation()?;
            let tolerance_3d = b.tolerance();
            let mut sols = crate::geom::solution_array::SolutionArray::new();
            surface.global_point_solve_into_with_context::<CacheObject>(
                k,
                Some(CacheObject::Surface(face)),
                None,
                &mut crate::query::brep::BrepFaceServices::new(b),
                &dom,
                crate::geom::global_solver::SolverOperation::Minimize,
                point_in_face,
                tolerance_3d,
                None,
                crate::geom::global_solver::SolutionRequested::Single,
                &mut sols,
            )?;
            let sol = *sols
                .get(0)
                .ok_or_else(|| SolidError::topology(OP, TopologyFailure::NoFootOnSurface))?;
            let uv = crate::math::Point2::new(sol.start.param(0)?, sol.start.param(1)?);
            let normal = surface.evaluate_normal(
                k,
                uv,
                crate::nurbs::knots::Side::Left,
                crate::nurbs::knots::Side::Left,
            )?;

            // for two rays leaving the surface in either direction
            let mut inside = [false; 2];
            let mut undecided = false;
            for (ll, slot) in inside.iter_mut().enumerate() {
                let mut direction = if ll == 0 { 1.0 } else { -1.0 };
                let new_ray_vec = if normal.dot(ray_vec) < 0.0 {
                    direction = -direction;
                    (ray_vec - normal).unitize()?
                } else {
                    (ray_vec + normal).unitize()?
                };

                // build a ray line segment
                if !normals_outward {
                    direction = -direction;
                }
                let end = point_in_face + direction * radius * 3.0 * new_ray_vec;
                let line = Curve::from(BSplineCurve::create_line_segment(3, point_in_face, end)?);

                // get all ray/brep intersections (editing off while solving)
                let solutions = brep_curve_solve(k, b, &line, tolerance)?;

                // Count the solutions to determine if we are inside or outside: the
                // face/curve intersections
                let mut hits: Vec<(Point3, bool)> = Vec::new();
                for (num_variables, param, limit_root) in solutions {
                    if num_variables == 3 {
                        hits.push((line.evaluate_point(k, param)?, limit_root));
                    }
                }
                match ray_inside(&hits, point_in_face, tolerance) {
                    Some(is_inside) => *slot = is_inside,
                    None => undecided = true,
                }
            }
            // (not upstream) a pair with a limit root votes nothing, and is no bad ray:
            // both rays were still solved, as before
            if undecided {
                continue;
            }

            // Make sure rays are consistent
            if inside[0] == inside[1] {
                bad_count += 1;
                if bad_count == 5 {
                    break;
                }
                maybe_not_closed = true;
                continue;
            }

            // Now let's see if the normal is in the right direction
            if inside[0] {
                reverse += 1;
            } else {
                same += 1;
            }

            // increment the successfully cast ray count
            rays_fired += 1;
        }
        if bad_count > 5 {
            break 'edgeuses;
        }
    }
    Ok(RayVotes::Votes {
        reverse,
        same,
        maybe_not_closed,
    })
}

/// Whether one ray of [`orient_ray_votes`] leaving the face at `start` ends inside, from its
/// face hits (each a point and whether it is a limit root): the hits within `tolerance` of
/// one another are one, the one at the start is not counted (upstream counts the distinct
/// points less one, unsigned), and an odd count is inside. (Not upstream) `None` where a hit
/// farther than `tolerance` from the start is a limit root: the ray decides nothing.
fn ray_inside(hits: &[(Point3, bool)], start: Point3, tolerance: f64) -> Option<bool> {
    let mut points: Vec<Point3> = Vec::new();
    for &(p, limit_root) in hits {
        if limit_root && p.distance(start) >= tolerance {
            return None;
        }
        if !points.iter().any(|q| p.distance(*q) < tolerance) {
            points.push(p);
        }
    }
    let n = points.len().wrapping_sub(1);
    Some(n % 2 == 1)
}

/// `SmTopologySolver::BrepCurveSolve(this, line, its natural interval, SM_SO_INTERSECT,
/// SM_SR_ALL, tolerance, SM_BIG_DOUBLE, NULL)` with `m_bEditingEnabled` off during the
/// solve: the `(number of variables, curve parameter)` of every solution, with whether it is
/// a limit root (not upstream). The B-rep's spatial cache is built for the call (upstream's was dropped
/// by the pre-edit notification).
fn brep_curve_solve(
    k: &Kernel,
    b: &mut Brep,
    line: &Curve,
    tolerance: f64,
) -> Result<Vec<(usize, f64, bool)>> {
    use crate::intersect::topology_solver::p1::{CurveRef, TopologySolver};
    use crate::intersect::topology_solver::p2::TopologySolveOptions;
    let editing = b.editing_enabled();
    b.set_editing_enabled(false);
    let res = (|| -> Result<Vec<(usize, f64, bool)>> {
        let query = crate::query::brep::BrepQuery::of_brep(b);
        // (CacheMakeOrValidate: the cache with its vertex, curve and surface trees)
        let cache = query.cache(k, b)?;
        // the solve makes the face caches it reaches on the B-rep
        // (smsurf_GetSurfaceCache) and classifies on it
        let identity = query.effective_identity();
        let objects = crate::query::brep::LiveBrepObjects::new(b, &identity, Some(cache))?;
        let sols = TopologySolver::brep_curve_solve(
            k,
            &objects,
            Some(CacheObject::Brep),
            CurveRef {
                curve: line,
                handle: CacheObject::Other(ObjectRef {
                    type_code: BSplineCurve::TYPE,
                    key: ObjectKey(0),
                }),
            },
            &line.natural_interval(),
            TopologySolveOptions {
                operation: crate::geom::global_solver::SolverOperation::Intersect,
                requested: crate::geom::global_solver::SolutionRequested::All,
                tolerance_3d: tolerance,
                best_answer_so_far_sq: crate::math::BIG_DOUBLE,
                opt_vectors: &[],
            },
        )?;
        let mut out = Vec::new();
        for s in sols.as_slice() {
            out.push((s.num_variables, s.start.param(0)?, s.limit_root));
        }
        Ok(out)
    })();
    b.set_editing_enabled(editing);
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One ray of `orient_ray_votes`: its distinct face hits less the one at its start, odd
    /// inside, as upstream counts them; a limit root at the start does not stop it, a limit
    /// root off the start makes the ray decide nothing.
    #[test]
    fn a_limit_root_off_the_ray_start_votes_nothing() {
        let (limit, plain) = (true, false);
        let start = Point3::new(1.0, 2.0, 3.0);
        let at = |x: f64| Point3::new(1.0 + x, 2.0, 3.0);
        let tol = 1e-6;
        assert_eq!(
            ray_inside(&[(start, limit), (at(4.0), plain)], start, tol),
            Some(true)
        );
        assert_eq!(
            ray_inside(
                &[
                    (start, plain),
                    (at(4.0), plain),
                    (at(4.0 + 1e-7), plain),
                    (at(6.0), plain)
                ],
                start,
                tol
            ),
            Some(false)
        );
        assert_eq!(ray_inside(&[(at(4.0), plain)], start, tol), Some(false));
        assert_eq!(
            ray_inside(&[(start, plain), (at(4.0), limit)], start, tol),
            None
        );
        assert_eq!(
            ray_inside(&[(at(5e-7), limit), (at(2.0), plain)], start, tol),
            Some(true)
        );
    }

    /// `TurnToNURBS`' copy of a B-spline kind surface (`new SmBSplineSurface(*pBSS)`)
    /// and its offset arm's `ApproximateOffsetSurface` read the NURB through
    /// `GetOrCreateGwNurbPointer`: a bounded plane built without `MakeNurb` gets its
    /// NURB and domain, not the empty B-spline part.
    #[test]
    fn retained_face_deletion_uses_real_marks_body_callbacks_and_failure_prefix() {
        use crate::geom::attribute::{ids, Attribute, AttributeStore, Behavior};
        use crate::topology::edge::notification_test_support as callbacks;

        for fail_after_notifications in [false, true] {
            let mut k = Kernel::default();
            let mut b = crate::primitive::api_primitives::create_box(
                &mut k,
                Point3::ZERO,
                10.0,
                20.0,
                30.0,
            )
            .unwrap();
            b.set_editing_enabled(true);
            let legacy_key = b.key();
            let serial = b.notify_serial().unwrap();
            let key_of = |entity| topology_ref(serial, entity);
            let body = key_of(EntityRef::Brep(crate::topology::BrepId::from_index(0)));
            assert_ne!(legacy_key, body.key);
            let face = b.face_list()[0];
            let face_ref = key_of(EntityRef::Face(face));
            let face_vertices =
                crate::topology::face::p4::vertices(&b, face, None, false, None).unwrap();
            if fail_after_notifications {
                // Defined NER after the actual public-edit notification prefix.
                b.face_mut(face).unwrap().faceuse = None;
            }
            let mut records = crate::topology::topology::NotifyRecords::new();
            seed_records(&mut records, &b, &key_of);
            records.get_mut(&face_ref.key).unwrap().set_user_index1(73);
            let mut attributes = AttributeStore::default();
            let marker = attributes
                .insert(Attribute::long(ids::USER_1, 917, Behavior::Reference))
                .unwrap();
            attributes.add_attribute(body.key, marker).unwrap();
            let events = callbacks::install(&mut k.context);
            k.context.set_doing_boolean(true);
            let mut outer =
                MarkLock::new(core::slice::from_mut(&mut k.context), 0, ALL_MARKS).unwrap();
            let outer_type = outer.mark_type();
            let outer_value = k.context.current_mark(outer_type);
            let nested_before = k.context.current_mark(MarkType::Mark2);
            let result = Context::with_notification_context(&mut k, |k, context| {
                let mut env = NotifyEnv {
                    records: &mut records,
                    attributes: &mut attributes,
                    context: Some(context),
                    key_of: &key_of,
                };
                delete_face_with_body_identity(
                    k,
                    &mut b,
                    &mut env,
                    face,
                    DeleteFaceOptions::default(),
                    body,
                )
            })
            .unwrap();
            assert!(k.context.is_mark_locked(outer_type));
            assert_eq!(k.context.current_mark(outer_type), outer_value);
            assert!(!k.context.is_mark_locked(MarkType::Mark2));
            assert!(!k.context.is_mark_locked(MarkType::Mark3));
            if fail_after_notifications {
                let e = result.as_ref().unwrap_err();
                assert_eq!(e.upstream_status(), Some(SM_ERR_NULL_POINTER));
                assert!(
                    e.topology_failure() == Some(&TopologyFailure::Defect { why: FACE_NO_UP_FU }),
                    "{e:?}"
                );
                assert!(b.face(face).is_ok());
                assert_eq!(records[&face_ref.key].user_index1(), 73);
                assert_eq!(k.context.current_mark(MarkType::Mark2), nested_before);
            } else {
                result.unwrap();
                assert!(!b.face_list().contains(&face));
                assert!(k.context.current_mark(MarkType::Mark2) > nested_before);
                assert!(records
                    .values()
                    .any(|record| record.get_mark(MarkType::Mark2) > 0));
                // the records keep the walk's answer: the deleted face's vertices, all still
                // joined to the shell, are marked (#6478: the walk ends once they are, so it
                // need not mark every face left in the shell)
                assert_eq!(face_vertices.len(), 4);
                assert!(face_vertices.iter().all(|&v| {
                    records[&key_of(EntityRef::Vertex(v)).key]
                        .is_marked(&k.context, MarkType::Mark2)
                }));
            }
            outer
                .release(core::slice::from_mut(&mut k.context))
                .unwrap();
            assert_eq!(b.key(), legacy_key);
            assert_eq!(attributes.users(marker).unwrap(), &[body.key]);
            assert!(k.context.doing_boolean());
            callbacks::assert_installed(&k.context, &events);
            let events = events.lock().unwrap();
            assert!(events.len() >= 6);
            for pair in events.chunks_exact(2) {
                assert_eq!(pair[0].callback, "user");
                assert_eq!(pair[1].callback, "system");
                assert_eq!(pair[0].caller, pair[1].caller);
                assert_eq!(pair[0].operation, pair[1].operation);
                assert_eq!(pair[0].data, pair[1].data);
            }
            assert_eq!(events[0].caller, body);
            assert_eq!(events[0].operation, NotifyOperation::PreEdit);
            assert_eq!(events[0].data, [Some(body), None, None]);
            assert_eq!(events[2].caller, face_ref);
            assert_eq!(events[2].operation, NotifyOperation::PreEdit);
            assert_eq!(events[4].caller, body);
            assert_eq!(events[4].operation, NotifyOperation::RmFromBrep);
            assert_eq!(events[4].data, [Some(face_ref), Some(body), None]);
            for event in events
                .iter()
                .filter(|event| event.caller.type_code == body.type_code)
            {
                assert_eq!(event.caller, body);
                match event.operation {
                    NotifyOperation::PreEdit => assert_eq!(event.data[0], Some(body)),
                    NotifyOperation::RmFromBrep => assert_eq!(event.data[1], Some(body)),
                    NotifyOperation::MergeInBrep => assert_eq!(event.data[2], Some(body)),
                    _ => (),
                }
            }
            assert!(!events.iter().any(|event| event.caller.key == legacy_key));
        }
    }

    #[test]
    fn lazy_plane_gets_its_nurb_before_the_copy() {
        use crate::geom::extent2d::Extent2d;
        use crate::geom::vector2d::Vec2;
        use crate::surface::plane::Plane;
        let k = Kernel::default();
        let dom = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let plane = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Y, Vec2::new(1.0, 1.0), &dom);
        let s = Surface::from(plane);
        let SurfaceKind::Plane(p) = s.kind() else {
            panic!("not a plane")
        };
        assert!(p.base().gw_nurb().is_none());
        let with = with_nurb(&k, &s).unwrap().unwrap();
        assert!(with.gw_nurb().is_some());
        let d = with.natural_uv_domain();
        assert!(d.max().x > d.min().x && d.max().y > d.min().y);
        // another kind has no B-spline part
        assert!(with_nurb(&k, &Surface::from(BSplineSurface::new()))
            .unwrap()
            .is_some());
    }

    /// An object an edit makes has no record in the caller's map yet; the first
    /// notification that names it gives it its default `SmTopology` record (upstream's
    /// constructor makes one), so `SM_NO_MERGE_IN_BREP` of two such vertices works.
    #[test]
    fn new_objects_get_their_records_when_notified() {
        let mut b = Brep::new();
        let v0 = b.add_vertex(Vec3::ZERO).unwrap();
        let v1 = b.add_vertex(Vec3::X).unwrap();
        let r = with_env(|env| {
            assert!(env.records.is_empty());
            let r = brep_notify(
                &b,
                env,
                NotifyOperation::MergeInBrep,
                [
                    arg(EntityRef::Vertex(v0)),
                    arg(EntityRef::Vertex(v1)),
                    brep_arg(&b),
                ],
            );
            for v in [v0, v1] {
                assert!(env
                    .records
                    .contains_key(&(env.key_of)(EntityRef::Vertex(v)).key));
            }
            r
        });
        r.unwrap();
    }

    /// Every curve object gets an identity of its own from the issuing context: a curve
    /// keeps it; a copy (a new object, as a replacement curve) gets another; the keys
    /// are in the geometry range.
    #[test]
    fn curve_identities_are_distinct() {
        use crate::curve::line::Line;
        let mut ctx = Context::default();
        let mut c0 = Curve::from(Line::from_points(Vec3::ZERO, Vec3::X, 3));
        let mut c1 = Curve::from(Line::from_points(Vec3::ZERO, Vec3::Y, 3));
        let (r0, r1) = (
            curve_identity(&mut ctx, &mut c0).unwrap(),
            curve_identity(&mut ctx, &mut c1).unwrap(),
        );
        assert_ne!(r0.key, r1.key);
        assert_eq!(curve_identity(&mut ctx, &mut c0).unwrap(), r0);
        let mut copy = c0.clone();
        assert_eq!(copy.notify_key(), None);
        let rc = curve_identity(&mut ctx, &mut copy).unwrap();
        assert!(rc.key != r0.key && rc.key != r1.key);
        assert!(r0.key.0 >= crate::geom::context::GEOMETRY_KEY_BASE);
    }

    /// Binding moves the caller's unowned curve in with its identity (upstream binds
    /// that object), so a second wire edge needs a curve value of its own: a copy, a
    /// new object with a key of its own.
    #[test]
    fn bound_curves_never_share_a_key() {
        use crate::curve::line::Line;
        use crate::topology::Edge;
        let mut k = Kernel::default();
        let mut b = Brep::new();
        let edge = |b: &mut Brep| {
            b.add_edge_record(Edge {
                vertices: [VertexId::from_index(0); 2],
                edgeuses: Vec::new(),
                interval: Extent1d::from_min_max(0.0, 1.0),
                tolerance: 1e-6,
                curve: None,
            })
            .unwrap()
        };
        let (e1, e2) = (edge(&mut b), edge(&mut b));
        let mut c = Curve::from(Line::from_points(Vec3::ZERO, Vec3::X, 3));
        let original = curve_identity(&mut k.context, &mut c).unwrap();
        let second_use = c.clone();
        with_env(|env| bind_wire_curve(&mut k, &mut b, env, e1, c)).unwrap();
        with_env(|env| bind_wire_curve(&mut k, &mut b, env, e2, second_use)).unwrap();
        let key = |b: &Brep, e| {
            b.edge(e)
                .unwrap()
                .curve
                .as_ref()
                .and_then(Curve::notify_key)
        };
        assert_eq!(key(&b, e1), Some(original.key));
        assert!(key(&b, e2).is_some() && key(&b, e2) != key(&b, e1));
    }

    /// A key is only valid in the domain that issued it: a curve keyed by C1 that then
    /// meets C2 gets a key of C2's domain, so it never shares one with a curve C2 keyed
    /// itself, even though both domains count from the start.
    #[test]
    fn curve_keys_belong_to_their_context() {
        use crate::curve::line::Line;
        let (mut c1, mut c2) = (Context::default(), Context::default());
        let mut a = Curve::from(Line::from_points(Vec3::ZERO, Vec3::X, 3));
        let mut b = Curve::from(Line::from_points(Vec3::ZERO, Vec3::Y, 3));
        let a1 = curve_identity(&mut c1, &mut a).unwrap();
        let a2 = curve_identity(&mut c2, &mut a).unwrap();
        let b2 = curve_identity(&mut c2, &mut b).unwrap();
        assert_ne!(a2.key, b2.key);
        // (C2 gave A its own first key, which has C1's first number but C2's domain)
        assert_eq!(a1.key, a2.key);
        assert_eq!(curve_identity(&mut c2, &mut a).unwrap(), a2);
    }

    /// Every key a notify callback got, in order.
    type Seen = std::sync::Arc<std::sync::Mutex<Vec<ObjectRef>>>;

    #[derive(Debug)]
    struct Rec(Seen);

    impl crate::geom::context::NotifyCallback for Rec {
        fn execute(
            &mut self,
            _operation: NotifyOperation,
            caller: ObjectRef,
            data1: Option<ObjectRef>,
            data2: Option<ObjectRef>,
            data3: Option<ObjectRef>,
        ) -> Result<()> {
            let mut seen = self.0.lock().unwrap();
            seen.extend([Some(caller), data1, data2, data3].into_iter().flatten());
            Ok(())
        }
    }

    /// A context whose user callback records every key it is given.
    fn recording_context() -> (Context, Seen) {
        let seen = Seen::default();
        let mut ctx = Context::default();
        ctx.set_user_notify_callback(Some(Box::new(Rec(std::sync::Arc::clone(&seen)))));
        (ctx, seen)
    }

    /// A caller's identities: kind and index, `bit` set to tell a second B-rep apart
    /// (as a caller names its own objects; every key is below the kernel's range).
    fn caller_key(e: EntityRef, bit: u64) -> ObjectRef {
        let r = default_ref(e);
        ObjectRef {
            type_code: r.type_code,
            key: ObjectKey(r.key.0 | bit),
        }
    }

    /// Kind and index (`(kind << 32) | index`), with the class type code.
    fn default_ref(e: EntityRef) -> ObjectRef {
        let r = topology_ref(0, e);
        ObjectRef {
            type_code: r.type_code,
            key: ObjectKey(r.key.0 & !TOPOLOGY_KEY_BASE),
        }
    }

    fn dest_key(e: EntityRef) -> ObjectRef {
        caller_key(e, 0)
    }

    fn source_key(e: EntityRef) -> ObjectRef {
        caller_key(e, 1 << 40)
    }

    /// `SqueezeEdge` of the chain's first edge into its first vertex, notified through
    /// `ctx` (`env.context`) under the caller's identities; returns the keys `ctx`'s
    /// callback got.
    fn squeeze_through(k: &mut Kernel, ctx: &mut Context, seen: &Seen) -> Vec<ObjectKey> {
        let (mut b, [a, _, _], [e0, _]) = test_support::wire_chain(true);
        let first = seen.lock().unwrap().len();
        let mut records = crate::topology::topology::NotifyRecords::new();
        let mut attributes = crate::geom::attribute::AttributeStore::default();
        let mut env = NotifyEnv {
            records: &mut records,
            attributes: &mut attributes,
            context: Some(ctx),
            key_of: &dest_key,
        };
        squeeze_edge(k, &mut b, &mut env, e0, a).unwrap();
        let all = seen.lock().unwrap();
        all.get(first..).unwrap().iter().map(|r| r.key).collect()
    }

    fn geometry_keys(v: &[ObjectKey]) -> Vec<ObjectKey> {
        v.iter()
            .copied()
            .filter(|x| x.0 >= crate::geom::context::GEOMETRY_KEY_BASE)
            .collect()
    }

    /// R1: geometry identities come from the one context the notifications go through,
    /// not the kernel's: one callback, edits in two kernels (both counting from the
    /// start), and no curve key of the first edit comes back for the second's.
    #[test]
    fn one_context_issues_the_identities_of_edits_in_two_kernels() {
        let (mut ctx, seen) = recording_context();
        let (mut k1, mut k2) = (Kernel::default(), Kernel::default());
        let one = geometry_keys(&squeeze_through(&mut k1, &mut ctx, &seen));
        let two = geometry_keys(&squeeze_through(&mut k2, &mut ctx, &seen));
        assert!(!one.is_empty() && !two.is_empty(), "{one:?}");
        assert!(two.iter().all(|x| !one.contains(x)), "{one:?} {two:?}");
    }

    /// Setter: a caller key in the kernel's range is refused before anything changes,
    /// so `Brep::set_key` (the one setter) cannot take a kernel-named B-rep's identity;
    /// a clone (the only other way to duplicate an object) starts with no identity.
    #[test]
    fn caller_keys_cannot_take_a_kernel_identity() {
        let (mut ctx, _seen) = recording_context();
        let mut k = Kernel::default();
        let (mut b1, [a, _, _], [e0, _]) = test_support::wire_chain(true);
        let mut b2 = b1.clone_standing_for_self().unwrap();
        let serial = notify_serial(&mut ctx, &mut b1).unwrap();
        // b2 claims b1's kernel identities, for itself and for its objects
        b2.set_key(topology_ref(serial, brep_entity()).key);
        let forged = move |e: EntityRef| topology_ref(serial, e);
        let edges = b2.edges().len();
        let mut records = crate::topology::topology::NotifyRecords::new();
        let mut attributes = crate::geom::attribute::AttributeStore::default();
        for key_of in [&forged as &dyn Fn(EntityRef) -> ObjectRef, &dest_key] {
            let mut env = NotifyEnv {
                records: &mut records,
                attributes: &mut attributes,
                context: Some(&mut ctx),
                key_of,
            };
            let r = squeeze_edge(&mut k, &mut b2, &mut env, e0, a);
            assert_eq!(r, Err(RESERVED_KEY));
        }
        assert_eq!(b2.edges().len(), edges);
        assert!(records.is_empty());
        // a key in the geometry range is refused the same way
        b2.set_key(ObjectKey(0));
        let curve_key = |_: EntityRef| ObjectRef {
            type_code: 0,
            key: ObjectKey(crate::geom::context::GEOMETRY_KEY_BASE | 1),
        };
        let mut env = NotifyEnv {
            records: &mut records,
            attributes: &mut attributes,
            context: Some(&mut ctx),
            key_of: &curve_key,
        };
        assert_eq!(
            squeeze_edge(&mut k, &mut b2, &mut env, e0, a),
            Err(RESERVED_KEY)
        );
        // copies are other objects: no serial, no curve key
        assert_eq!(b1.clone_standing_for_self().unwrap().notify_serial(), None);
        let curve = b1.edge(e0).unwrap().curve.clone().unwrap();
        assert_eq!(curve.notify_key(), None);
    }

    /// #41204: a B-rep whose objects own geometry under the serial one kernel gave it is
    /// renamed when another kernel gives it a new one, so no name of it can be another
    /// B-rep's there. Another object's name, and a caller's own, stay.
    #[test]
    fn a_new_serial_renames_what_the_old_one_named() {
        use crate::topology::NamingScheme;
        let mut k = Kernel::default();
        // (the box is not the first this kernel numbers, as it is the next one's)
        for _ in 0..6 {
            notify_serial(&mut k.context, &mut Brep::new()).unwrap();
        }
        let origin = Point3::new(0.0, 0.0, 0.0);
        let mut b =
            crate::primitive::api_primitives::create_box(&mut k, origin, 1.0, 2.0, 3.0).unwrap();
        b.set_naming(NamingScheme::Caller);
        let old = notify_serial(&mut k.context, &mut b).unwrap();
        rebind_geometry_owners(&mut b, crate::topology::loopuse::notify_ref, |e| {
            topology_ref(old, e)
        })
        .unwrap();
        let faces: Vec<FaceId> = b.faces().iter().map(|(f, _)| f).collect();
        let owner = |b: &Brep, f: FaceId| b.face(f).unwrap().surface.as_ref().unwrap().owner();
        assert_eq!(
            owner(&b, faces[0]),
            Some(topology_ref(old, EntityRef::Face(faces[0])))
        );
        // three faces' surfaces owned by something else: another face, a caller's object, and
        // another B-rep's face of the same place
        let other = topology_ref(old, EntityRef::Face(faces[0]));
        let callers = crate::topology::loopuse::notify_ref(EntityRef::Face(faces[2]));
        let foreign = topology_ref(old + 40, EntityRef::Face(faces[3]));
        for (f, o) in [(faces[1], other), (faces[2], callers), (faces[3], foreign)] {
            let surface = b.face_mut(f).unwrap().surface.as_mut().unwrap();
            surface.set_owner(Some(o));
        }

        // a copy standing for it keeps its names, and a copy of that copy
        let copy = b.clone_standing_for_self().unwrap();
        let mut copy = copy.clone_standing_for_self().unwrap();
        assert_eq!(copy.notify_serial(), None);
        let first = EntityRef::Face(faces[0]);
        assert_eq!(owner(&copy, faces[0]), Some(topology_ref(old, first)));

        let mut k = Kernel::default();
        let new = notify_serial(&mut k.context, &mut b).unwrap();
        assert_ne!(new, old);
        let copied = notify_serial(&mut k.context, &mut copy).unwrap();
        assert_ne!(copied, new);
        assert_eq!(owner(&copy, faces[0]), Some(topology_ref(copied, first)));
        for &f in &faces {
            let named = topology_ref(new, EntityRef::Face(f));
            let want = match f {
                f if f == faces[1] => other,
                f if f == faces[2] => callers,
                f if f == faces[3] => foreign,
                _ => named,
            };
            assert_eq!(owner(&b, f), Some(want), "{f:?}");
            assert_eq!(b.geometry_owner_key(EntityRef::Face(f)), Some(named));
        }
        for (e, edge) in b.edges().iter() {
            let owner = edge.curve.as_ref().unwrap().owner();
            assert_eq!(owner, Some(topology_ref(new, EntityRef::Edge(e))));
        }
        // the same kernel again: the same serial, the same names
        assert_eq!(notify_serial(&mut k.context, &mut b).unwrap(), new);
        assert_eq!(
            owner(&b, faces[0]),
            Some(topology_ref(new, EntityRef::Face(faces[0])))
        );
    }

    /// C-M1 / C-M2: the records and attributes a caller keeps under its own keys are
    /// what a copy or a merge carries (`SM_NO_COPY`), every time: the source's
    /// identities are the caller's, not re-issued per call. The B-rep's attribute
    /// under its key reaches the copy (the construction's `SM_NO_COPY`).
    #[test]
    fn copies_and_merges_carry_the_callers_records_and_attributes() {
        use crate::geom::attribute::{Attribute, Behavior};
        let mut k = Kernel::default();
        let (mut src, _, [e0, _]) = test_support::wire_chain(true);
        src.set_key(ObjectKey(100));
        let mut records = crate::topology::topology::NotifyRecords::new();
        let mut attributes = crate::geom::attribute::AttributeStore::default();
        let edge = source_key(EntityRef::Edge(e0)).key;
        let mut t = topo::Topology::new();
        t.set_all_flags(256);
        t.set_user_index1(73);
        records.insert(edge, t);
        for (obj, id) in [(edge, 5), (src.key(), 6)] {
            let h = attributes
                .insert(Attribute::long(id, 1, Behavior::Copy))
                .unwrap();
            attributes.add_attribute(obj, h).unwrap();
        }
        let mut env = NotifyEnv {
            records: &mut records,
            attributes: &mut attributes,
            context: None,
            key_of: &dest_key,
        };
        let copy = copy_brep(&mut k, &mut env, &src, &source_key, None, None, true, false).unwrap();
        let mut dest = Brep::new();
        let inf = dest.add_region_record(Region::default()).unwrap();
        dest.set_infinite_region(Some(inf));
        dest.pre_insert_region(inf).unwrap();
        // (dest's objects are told apart from the copy's: another caller key space)
        let dest_key2 = |e: EntityRef| caller_key(e, 2 << 40);
        env.key_of = &dest_key2;
        for _ in 0..2 {
            merge_brep(
                &mut k,
                &mut env,
                &mut dest,
                &src,
                &source_key,
                None,
                None,
                false,
            )
            .unwrap();
        }
        let carried = |records: &crate::topology::topology::NotifyRecords,
                       b: &Brep,
                       key_of: &dyn Fn(EntityRef) -> ObjectRef| {
            b.edges()
                .ids()
                .filter(|&x| {
                    records
                        .get(&key_of(EntityRef::Edge(x)).key)
                        .is_some_and(|r| r.user_index1() == 73 && r.all_flags() == 256)
                })
                .count()
        };
        assert_eq!(carried(env.records, &copy, &dest_key), 1);
        assert_eq!(carried(env.records, &dest, &dest_key2), 2);
        let attributed = dest
            .edges()
            .ids()
            .filter(|&x| {
                env.attributes
                    .find_attribute(dest_key2(EntityRef::Edge(x)).key, 5)
                    .is_some()
            })
            .count();
        assert_eq!(attributed, 2);
        assert!(env.attributes.find_attribute(copy.key(), 6).is_some());
        // the source's own state is untouched
        assert_eq!(env.records[&edge].user_index1(), 73);
    }

    /// C-M3 / P4: a lent edit nested in another is refused before anything changes:
    /// the B-rep, its serial and the callbacks stay as they were, and the outer edit
    /// still notifies the kernel's callback.
    #[test]
    fn nested_lent_edits_are_refused() {
        let mut k = Kernel::default();
        let seen = Seen::default();
        k.context
            .set_user_notify_callback(Some(Box::new(Rec(std::sync::Arc::clone(&seen)))));
        let (mut b, [a, _, _], [e0, _]) = test_support::wire_chain(true);
        let r = with_kernel_callbacks(&mut k, &mut b, |k, b, env| {
            let serial = b.notify_serial();
            let key = b.key();
            let inner = with_kernel_callbacks(k, b, |k, b, env| squeeze_edge(k, b, env, e0, a));
            assert!(
                matches!(inner, Err(SolidError::InvalidInput { .. })),
                "{inner:?}"
            );
            // nor can the public lease calls swap the lent context's placeholder
            assert!(k.context.take_notify_lease().is_err());
            let mut other = Context::default();
            let lease = other.take_notify_lease().unwrap();
            assert!(k.context.restore_notify_lease(lease).is_err());
            // (the edge is still there: its uses are kept)
            assert!(!b.edge(e0).unwrap().edgeuses.is_empty());
            assert_eq!((b.notify_serial(), b.key()), (serial, key));
            squeeze_edge(k, b, env, e0, a)
        });
        r.unwrap();
        assert!(!seen.lock().unwrap().is_empty());
        assert!(k.context.user_notify_callback().is_some());
        // and the kernel context issues again once the lend is over
        let (mut b2, [a2, _, _], [e2, _]) = test_support::wire_chain(true);
        with_kernel_callbacks(&mut k, &mut b2, |k, b, env| squeeze_edge(k, b, env, e2, a2))
            .unwrap();
    }

    /// P2b: the documented boundary (stores belong to one identity domain). Two
    /// contexts, and one context across a lease that is not given back, are separate
    /// domains: each issues its first curve the same key, so a store shared across them
    /// would alias two curves.
    #[test]
    fn identities_are_unique_only_within_one_domain() {
        use crate::curve::line::Line;
        let line = || Curve::from(Line::from_points(Vec3::ZERO, Vec3::X, 3));
        let (mut a, mut b, mut c) = (line(), line(), line());
        let (mut c1, mut c2) = (Context::default(), Context::default());
        let ka = curve_identity(&mut c1, &mut a).unwrap();
        let kb = curve_identity(&mut c2, &mut b).unwrap();
        assert_eq!(ka.key, kb.key);
        // an unreturned lease leaves c1 a new domain
        drop(c1.take_notify_lease().unwrap());
        let kc = curve_identity(&mut c1, &mut c).unwrap();
        assert_eq!(kc.key, ka.key);
        // a returning object is renamed, never aliased: a now has a key c1's new
        // domain issued after c's
        let ka2 = curve_identity(&mut c1, &mut a).unwrap();
        assert_ne!(ka2.key, kc.key);
    }

    /// The kernel's callbacks are lent with their identity domain
    /// ([`with_kernel_callbacks`]): two lent edits see disjoint keys, as one context's
    /// callbacks would.
    #[test]
    fn kernel_callbacks_keep_their_identity_domain() {
        let mut k = Kernel::default();
        let seen = Seen::default();
        k.context
            .set_user_notify_callback(Some(Box::new(Rec(std::sync::Arc::clone(&seen)))));
        let edit = |k: &mut Kernel| {
            let (mut b, [a, _, _], [e0, _]) = test_support::wire_chain(true);
            let first = seen.lock().unwrap().len();
            with_kernel_callbacks(k, &mut b, |k, b, env| squeeze_edge(k, b, env, e0, a)).unwrap();
            let all = seen.lock().unwrap();
            all.get(first..)
                .unwrap()
                .iter()
                .map(|r| r.key)
                .collect::<Vec<_>>()
        };
        let one = edit(&mut k);
        let two = edit(&mut k);
        assert!(!one.is_empty());
        assert!(two.iter().all(|x| !one.contains(x)), "{one:?} {two:?}");
        assert!(k.context.user_notify_callback().is_some());
    }

    /// `DeleteFace` after region nesting merged the face's two shells: upstream's
    /// explicit `Remove` takes off only `pFU` (`pOtherShell` is gone), and `delete
    /// pOtherFU`'s destructor removes the mate from the surviving shell. A closed
    /// six-face block's two merged six-member lists keep 10 members, not 11.
    #[test]
    fn deleted_faceuses_leave_the_merged_shell() {
        use crate::topology::Faceuse;
        let mut b = Brep::new();
        let s = b
            .add_shell_record(crate::topology::Shell::default())
            .unwrap();
        let fus: Vec<FaceuseId> = (0..12)
            .map(|_| {
                b.add_faceuse_record(Faceuse {
                    shell: Some(s),
                    ..Faceuse::default()
                })
                .unwrap()
            })
            .collect();
        {
            let sh = b.shell_mut(s).unwrap();
            sh.shell_type = ShellType::Faceuse;
            sh.members = ShellMembers::Faceuses(fus.clone());
        }
        // the deleted face's use (from the first list) and its mate (from the second)
        let (fu, other_fu) = (fus[0], fus[6]);
        ignore_soft(shell::shell_remove_faceuse(&mut b, s, fu)).unwrap();
        assert_eq!(b.shell(s).unwrap().get_faceuses().unwrap().len(), 11);
        delete_faceuses(&mut b, [fu, other_fu]).unwrap();
        let left = b.shell(s).unwrap().get_faceuses().unwrap();
        assert_eq!(left.len(), 10);
        assert!(!left.contains(&fu) && !left.contains(&other_fu));
        assert_eq!(b.faceuse(other_fu).unwrap().shell, None);
        // nothing left to unlink: a second pass is a no-op
        delete_faceuses(&mut b, [fu, other_fu]).unwrap();
        assert_eq!(b.shell(s).unwrap().get_faceuses().unwrap().len(), 10);
    }

    fn with_env<R>(f: impl FnOnce(&mut NotifyEnv<'_>) -> R) -> R {
        let mut records = crate::topology::topology::NotifyRecords::new();
        let mut attributes = crate::geom::attribute::AttributeStore::default();
        let key_of = |e: EntityRef| {
            arena_identity(match e {
                EntityRef::Face(f) => CacheObject::Face(f),
                EntityRef::Edge(x) => CacheObject::Edge(x),
                EntityRef::Vertex(v) => CacheObject::Vertex(v),
                _ => CacheObject::Brep,
            })
        };
        let mut env = NotifyEnv {
            records: &mut records,
            attributes: &mut attributes,
            context: None,
            key_of: &key_of,
        };
        f(&mut env)
    }

    #[test]
    fn copy_notification_carries_flags_to_the_copy() {
        use crate::geom::attribute::ObjectKey;
        let from = ObjectRef {
            type_code: vertex::TYPE,
            key: ObjectKey(1),
        };
        let to = ObjectRef {
            type_code: vertex::TYPE,
            key: ObjectKey(2),
        };
        let mut records = crate::topology::topology::NotifyRecords::new();
        let mut src = topo::Topology::new();
        src.set_all_flags(5);
        records.insert(from.key, src);
        let mut attributes = crate::geom::attribute::AttributeStore::default();
        let key_of = |_: EntityRef| to;
        let mut env = NotifyEnv {
            records: &mut records,
            attributes: &mut attributes,
            context: None,
            key_of: &key_of,
        };
        notify_copy_with_context(&mut env, None, from, Some(to), None, None).unwrap();
        let copy = records[&to.key];
        assert_eq!(copy.all_flags(), 5);
    }

    /// A failed face copy must not return the faces copied before it as a successful
    /// body. The same error reaches every copy entry point, including the constructor
    /// that can add analytic surfaces, and the source keeps its topology and attributes.
    #[test]
    fn a_refused_surface_copy_never_returns_a_partial_body() {
        use crate::geom::attribute::{ids, Attribute, Behavior};
        use crate::surface::curve_bounded_surface::CurveBoundedSurface;

        for refused_face in [0, 2, 5] {
            for route in ["copy", "mapped", "api", "constructor", "analytics"] {
                let mut k = Kernel::default();
                let mut b = crate::primitive::api_primitives::create_box(
                    &mut k,
                    Point3::ZERO,
                    10.0,
                    20.0,
                    30.0,
                )
                .unwrap();
                let face = b.face_list()[refused_face];
                let basis = b.face_mut(face).unwrap().surface.take().unwrap();
                b.face_mut(face).unwrap().surface = Some(
                    CurveBoundedSurface::new(basis, Vec::new(), Vec::new(), true)
                        .unwrap()
                        .into(),
                );
                b.add_attribute(
                    EntityRef::Face(face),
                    Attribute::long(ids::USER_1, 917, Behavior::Copy),
                )
                .unwrap();
                let expected = b
                    .face(face)
                    .unwrap()
                    .surface
                    .as_ref()
                    .unwrap()
                    .copy(&k)
                    .unwrap_err();
                let before = format!("{b:?}");
                let mut records = crate::topology::topology::NotifyRecords::new();
                let mut attributes = crate::geom::attribute::AttributeStore::default();
                let mut env = NotifyEnv {
                    records: &mut records,
                    attributes: &mut attributes,
                    context: None,
                    key_of: &dest_key,
                };
                let result = match route {
                    "copy" => brep_copy(&mut k, &b),
                    "mapped" => brep_copy_mapped(&mut k, &b).map(|(copy, _)| copy),
                    "api" => api_brep_copy(&mut k, &mut env, Some(&b), &source_key),
                    _ => copy_brep(
                        &mut k,
                        &mut env,
                        &b,
                        &source_key,
                        None,
                        None,
                        true,
                        route == "analytics",
                    ),
                };
                let error = result.expect_err("a refused face must fail the whole body copy");
                assert_eq!(error, expected, "face {refused_face}, {route}");
                assert_eq!(format!("{b:?}"), before, "face {refused_face}, {route}");
                assert_eq!(
                    (
                        b.face_list().len(),
                        b.edge_list().len(),
                        b.vertex_list().len()
                    ),
                    (6, 12, 8)
                );
            }
        }
    }

    /// Marks, when its shell is copied, the region of the shell.
    #[derive(Debug, Clone, PartialEq)]
    struct MarksRegion {
        /// From the shell's key to its region's.
        region: u64,
    }

    impl crate::geom::attribute::AttributeHandlers for MarksRegion {
        fn copy(
            &self,
            _: &crate::geom::attribute::AttributeView<'_>,
            from: ObjectKey,
            _: ObjectKey,
        ) -> Result<Vec<crate::geom::attribute::Placement>> {
            use crate::geom::attribute::{ids, Attribute, Behavior, Placement};
            Ok(vec![Placement::Add {
                on: ObjectKey(from.0 - self.region),
                attribute: Attribute::long(ids::USER_2, 7, Behavior::Copy),
            }])
        }
    }

    /// A shell's own `copy` handler may give the shell's region its first attribute while the
    /// body is copied. The region is copied after its shells, so [`brep_copy`] passes that
    /// attribute on, as [`api_brep_copy`] does.
    #[test]
    fn an_attribute_added_while_copying_is_copied() {
        use crate::geom::attribute::{ids, Attribute, Behavior};
        use crate::primitive::api_primitives::create_box;
        use crate::topology::loopuse::notify_ref;

        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 4.0, 2.0, 5.0).unwrap();
        let shell = b
            .shells()
            .ids()
            .find(|&s| b.shell(s).unwrap().region != b.infinite_region())
            .unwrap();
        let region = b.shell(shell).unwrap().region.unwrap();
        let key = |e| notify_ref(e).key.0;
        let marks = MarksRegion {
            region: key(EntityRef::Shell(shell)) - key(EntityRef::Region(region)),
        };
        b.add_attribute(
            EntityRef::Shell(shell),
            Attribute::application(ids::USER_1, Behavior::Copy, marks),
        )
        .unwrap();
        let copy = brep_copy(&mut k, &b).unwrap();
        let marked = |b: &Brep| {
            let store = b.attribute_store();
            b.regions()
                .ids()
                .filter(|&r| {
                    let region = notify_ref(EntityRef::Region(r)).key;
                    store.find_attribute(region, ids::USER_2).is_some()
                })
                .count()
        };
        assert_eq!((marked(&b), marked(&copy)), (0, 1));
        let mut state = p2::ArenaNotifyState::default();
        let mut env = state.env(None);
        let recorded = api_brep_copy(&mut k, &mut env, Some(&b), &notify_ref).unwrap();
        assert_eq!(
            format!("{:?}", copy.attribute_store()),
            format!("{:?}", recorded.attribute_store())
        );
    }

    /// An attribute that outlived the face it was on is no attribute of a copy.
    #[test]
    fn an_attribute_on_no_object_is_not_copied() {
        use crate::geom::attribute::{ids, Attribute, AttributeStore, Behavior};
        use crate::primitive::api_primitives::create_box;

        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 4.0, 2.0, 5.0).unwrap();
        let mut store = AttributeStore::default();
        store
            .insert(Attribute::long(ids::USER_1, 1, Behavior::Copy))
            .unwrap();
        b.set_attributes(store);
        let copy = brep_copy(&mut k, &b).unwrap();
        assert_eq!(
            format!("{:?}", copy.attribute_store()),
            format!("{:?}", AttributeStore::default())
        );
    }

    /// [`brep_copy`] keeps no records of the objects it copies: the copy is the one
    /// [`api_brep_copy`] makes with every object's record, down to the last field, whether or
    /// not some of its objects hold attributes.
    #[test]
    fn a_copy_without_records_is_the_copy_made_with_them() {
        use crate::boolean::api_brep::boolean_difference;
        use crate::geom::attribute::{ids, Attribute, Behavior};
        use crate::primitive::api_primitives::{create_box, create_cylinder};
        use crate::topology::loopuse::notify_ref;

        /// The holed plate, with the attributes, and its copy, with every record or without.
        fn copied(attributed: bool, with_records: bool) -> (String, usize) {
            let mut k = Kernel::default();
            let plate = create_box(&mut k, Point3::ZERO, 40.0, 20.0, 5.0).unwrap();
            let pin = create_cylinder(&mut k, Point3::new(10.0, 10.0, -1.0), 3.0, 7.0).unwrap();
            let mut b = boolean_difference(&mut k, plate, pin).unwrap();
            if attributed {
                let objects = [
                    EntityRef::Face(b.face_list()[2]),
                    EntityRef::Edge(b.edge_list()[3]),
                    EntityRef::Vertex(b.vertex_list()[1]),
                    EntityRef::Loop(b.face(b.face_list()[0]).unwrap().loops[0]),
                ];
                for (i, e) in (0_i64..).zip(objects) {
                    for (id, behavior) in [
                        (ids::USER_1, Behavior::Copy),
                        (ids::USER_2, Behavior::Reference),
                        (ids::USER_3, Behavior::Temp),
                    ] {
                        b.add_attribute(e, Attribute::long(id, 10 + i, behavior))
                            .unwrap();
                    }
                }
            }
            let before = format!("{b:?}");
            let copy = if with_records {
                let mut state = p2::ArenaNotifyState::default();
                let mut env = state.env(None);
                let mut copy = api_brep_copy(&mut k, &mut env, Some(&b), &notify_ref).unwrap();
                copy.set_naming(crate::topology::NamingScheme::Notify);
                copy
            } else {
                brep_copy(&mut k, &b).unwrap()
            };
            assert_eq!(format!("{b:?}"), before, "the source changed");
            let lists = copy.attribute_store().attributed_objects().len();
            (format!("{copy:?}"), lists)
        }

        for (attributed, lists) in [(false, 0), (true, 4)] {
            let (with, listed) = copied(attributed, true);
            let (without, kept) = copied(attributed, false);
            assert_eq!((listed, kept), (lists, lists));
            assert!(
                with == without,
                "attributed {attributed}: the copies differ"
            );
        }
    }

    #[test]
    fn api_copy_of_null_is_invalid_input() {
        let mut k = Kernel::default();
        let r = with_env(|env| api_brep_copy(&mut k, env, None, &source_key));
        let e = r.expect_err("no B-rep");
        assert_eq!(
            e.upstream_status(),
            Some(crate::error::SM_ERR_INVALID_INPUT)
        );
        assert_eq!(e.topology_failure(), Some(&TopologyFailure::NoBrepGiven));
    }

    #[test]
    fn constructor_makes_a_void_infinite_region() {
        let mut k = Kernel::default();
        let b = new_brep(&mut k, tol::USE_DEFAULT, tol::USE_DEFAULT).unwrap();
        let r = b.infinite_region().unwrap();
        assert_eq!(b.region(r).unwrap().is_void(), TRUE);
        assert_eq!(p1::regions(&b, None).unwrap(), vec![r]);
        assert!(b.region(r).unwrap().shells.is_empty());
    }

    #[test]
    fn delete_face_needs_editing_and_a_face_of_the_brep() {
        let mut k = Kernel::default();
        let mut b = Brep::new();
        let s = b.add_shell().unwrap();
        let f = b.add_face(s).unwrap();
        let mut marks = Marks::default();
        let r = with_env(|env| {
            delete_face(
                &mut k,
                &mut b,
                env,
                &mut marks,
                f,
                DeleteFaceOptions::default(),
            )
        });
        let e = r.unwrap_err();
        assert_eq!(e.upstream_status(), Some(crate::error::SM_ERR));
        assert_eq!(
            e.topology_failure(),
            Some(&TopologyFailure::EditingDisabled)
        );
        b.set_editing_enabled(true);
        b.remove_from_face_list(f);
        let r = with_env(|env| {
            delete_face(
                &mut k,
                &mut b,
                env,
                &mut marks,
                f,
                DeleteFaceOptions::default(),
            )
        });
        let e = r.unwrap_err();
        assert_eq!(e.upstream_status(), Some(crate::error::SM_ERR));
        assert_eq!(e.topology_failure(), Some(&TopologyFailure::NotInBrep));
        assert!(DeleteFaceOptions::default().do_region_nesting);
    }

    /// solidcraft#33240: the region an opening lies in. A block of 20 with a cavity of 8 has three
    /// regions: the infinite one, the material and the cavity's void. No edge is open. With a wall
    /// of the cavity deleted the material has joined the void, and the opening lies in that one:
    /// two regions are left, and it is not the infinite one. With a face of the outside deleted
    /// instead it is the infinite one. With one opening in each of two blocks, one in a cavity and
    /// one outside, no single region holds them.
    #[test]
    fn an_opening_lies_in_the_region_of_the_shell_it_is_cut_in() {
        use crate::boolean::api_brep::{boolean_difference, boolean_union};
        use crate::primitive::api_primitives::create_box;

        // the block, and a block of 5 beside it where `two`
        let hollow_block = |k: &mut Kernel, two: bool| {
            let block = create_box(k, Point3::ZERO, 20.0, 20.0, 20.0).unwrap();
            let cavity = create_box(k, Point3::new(6.0, 6.0, 6.0), 8.0, 8.0, 8.0).unwrap();
            let hollow = boolean_difference(k, block, cavity).unwrap();
            if two {
                let beside = create_box(k, Point3::new(30.0, 0.0, 0.0), 5.0, 5.0, 5.0).unwrap();
                boolean_union(k, hollow, beside).unwrap()
            } else {
                hollow
            }
        };
        // deletes the face square to x at `x`
        let open_at = |k: &mut Kernel, b: &mut Brep, x: f64| {
            let found = p1::faces(b, None).unwrap().into_iter().find(|&f| {
                let bx = crate::query::api_queries::face_bounding_box(k, b, f, true).unwrap();
                (bx.min().x - x).abs() < 1e-6 && (bx.max().x - x).abs() < 1e-6
            });
            let f = found.unwrap();
            b.set_editing_enabled(true);
            with_kernel_callbacks(k, b, |k, b, env| {
                let mut marks = Marks::default();
                delete_face(k, b, env, &mut marks, f, DeleteFaceOptions::default())
            })
            .unwrap();
            b.set_editing_enabled(false);
            b.refresh_cached_topology();
        };

        let mut k = Kernel::default();
        let mut b = hollow_block(&mut k, false);
        assert_eq!(p1::regions(&b, None).unwrap().len(), 3);
        assert_eq!(opening_region(&b).unwrap(), None);
        open_at(&mut k, &mut b, 14.0);
        let opened = opening_region(&b).unwrap().unwrap();
        assert_ne!(Some(opened), b.infinite_region());
        assert_ne!(b.region(opened).unwrap().is_void(), 0);
        assert_eq!(p1::regions(&b, None).unwrap().len(), 2);

        let mut b = hollow_block(&mut k, false);
        open_at(&mut k, &mut b, 20.0);
        assert_eq!(opening_region(&b).unwrap(), b.infinite_region());

        let mut b = hollow_block(&mut k, true);
        open_at(&mut k, &mut b, 14.0);
        open_at(&mut k, &mut b, 35.0);
        assert_eq!(opening_region(&b).unwrap(), None);
    }

    #[test]
    fn turn_to_nurbs_of_an_empty_brep_is_a_no_op() {
        let mut k = Kernel::default();
        let mut b = Brep::new();
        with_env(|env| turn_to_nurbs(&mut k, &mut b, env)).unwrap();
        assert!(b.faces().is_empty());
    }

    #[test]
    fn region_list_head_moves_on_removal() {
        let mut b = Brep::new();
        let r0 = b.add_region_record(Region::default()).unwrap();
        let r1 = b.add_region_record(Region::default()).unwrap();
        b.post_insert_region(r0).unwrap();
        b.post_insert_region(r1).unwrap();
        assert_eq!(b.region_list_head(), Some(r0));
        b.remove_region_from_list(r0).unwrap();
        assert_eq!(b.region_list_head(), Some(r1));
        b.remove_region_from_list(r1).unwrap();
        assert_eq!(b.region_list_head(), None);
        assert!(p1::regions(&b, None).unwrap().is_empty());
    }

    /// `PostInsert` appends at the circular list's tail (before the head), also after
    /// the head moved to a later region; `PreInsert` makes the region the head.
    #[test]
    fn region_list_appends_before_a_moved_head() {
        let mut b = Brep::new();
        let r0 = b.add_region_record(Region::default()).unwrap();
        let r1 = b.add_region_record(Region::default()).unwrap();
        b.post_insert_region(r0).unwrap();
        b.post_insert_region(r1).unwrap();
        b.set_region_list_head(Some(r1));
        assert_eq!(p1::regions(&b, None).unwrap(), vec![r1, r0]);
        // a record created on the list is appended as PostInsert
        let r2 = b
            .add_region_record(Region {
                in_brep: true,
                ..Region::default()
            })
            .unwrap();
        let r3 = b.add_region_record(Region::default()).unwrap();
        b.post_insert_region(r3).unwrap();
        assert_eq!(p1::regions(&b, None).unwrap(), vec![r1, r0, r2, r3]);
        b.remove_region_from_list(r0).unwrap();
        b.post_insert_region(r0).unwrap();
        assert_eq!(p1::regions(&b, None).unwrap(), vec![r1, r2, r3, r0]);
        b.remove_region_from_list(r1).unwrap();
        assert_eq!(b.region_list_head(), Some(r2));
        b.pre_insert_region(r1).unwrap();
        assert_eq!(p1::regions(&b, None).unwrap(), vec![r1, r2, r3, r0]);
        b.remove_region_from_list(r3).unwrap();
        assert_eq!(p1::regions(&b, None).unwrap(), vec![r1, r2, r0]);
    }

    /// Review of 255d52b7, 1: an object an edit creates cannot take a reserved key
    /// either. The caller names every existing object ordinarily, but would give the new
    /// wire edge a curve's key: the edit is refused before anything changes.
    #[test]
    fn new_objects_cannot_take_a_reserved_key() {
        use crate::curve::line::Line;
        let (mut ctx, seen) = recording_context();
        let mut k = Kernel::default();
        let (mut b, [a, _, c], _) = test_support::wire_chain(true);
        b.set_editing_enabled(true);
        let next = EntityRef::Edge(EdgeId::from_index(u32::try_from(b.edges().len()).unwrap()));
        let key_of = move |e: EntityRef| {
            if e == next {
                ObjectRef {
                    type_code: edge::TYPE,
                    key: ObjectKey(crate::geom::context::GEOMETRY_KEY_BASE | 1),
                }
            } else {
                dest_key(e)
            }
        };
        let (pa, pc) = (b.vertex(a).unwrap().point, b.vertex(c).unwrap().point);
        let curve = Curve::from(Line::from_points(pa, pc, 3));
        let ivl = curve.natural_interval();
        let edges = b.edges().len();
        let mut records = crate::topology::topology::NotifyRecords::new();
        let mut attributes = crate::geom::attribute::AttributeStore::default();
        let mut env = NotifyEnv {
            records: &mut records,
            attributes: &mut attributes,
            context: Some(&mut ctx),
            key_of: &key_of,
        };
        let r = make_wire_edge(
            &mut k,
            &mut b,
            &mut env,
            None,
            a,
            c,
            curve,
            &ivl,
            OrientType::Same,
        );
        assert_eq!(r, Err(RESERVED_KEY));
        assert_eq!(b.edges().len(), edges);
        assert!(records.is_empty() && seen.lock().unwrap().is_empty());
    }

    /// Review of 255d52b7, 2: each copy is its own object, named by the caller's
    /// destination mapper (`env.key_of` of the B-rep itself) before anything is
    /// notified, so two live copies in one store keep their own attributes.
    #[test]
    fn copies_take_their_own_caller_identity() {
        use crate::geom::attribute::{Attribute, Behavior};
        let mut k = Kernel::default();
        let (mut src1, _, _) = test_support::wire_chain(true);
        let (mut src2, _, _) = test_support::wire_chain(true);
        src1.set_key(ObjectKey(100));
        src2.set_key(ObjectKey(200));
        let mut records = crate::topology::topology::NotifyRecords::new();
        let mut attributes = crate::geom::attribute::AttributeStore::default();
        for (key, value) in [(src1.key(), 73), (src2.key(), 91)] {
            let h = attributes
                .insert(Attribute::long(42, value, Behavior::Copy))
                .unwrap();
            attributes.add_attribute(key, h).unwrap();
        }
        let (dk1, dk2) = (
            |e: EntityRef| caller_key(e, 3 << 40),
            |e: EntityRef| caller_key(e, 4 << 40),
        );
        let (sk1, sk2) = (
            |e: EntityRef| caller_key(e, 5 << 40),
            |e: EntityRef| caller_key(e, 6 << 40),
        );
        let mut env = NotifyEnv {
            records: &mut records,
            attributes: &mut attributes,
            context: None,
            key_of: &dk1,
        };
        let copy1 = copy_brep(&mut k, &mut env, &src1, &sk1, None, None, true, false).unwrap();
        env.key_of = &dk2;
        let copy2 = copy_brep(&mut k, &mut env, &src2, &sk2, None, None, true, false).unwrap();
        assert_eq!(copy1.key(), dk1(brep_entity()).key);
        assert_eq!(copy2.key(), dk2(brep_entity()).key);
        let value = |key: ObjectKey| {
            let h = env.attributes.find_attribute(key, 42).unwrap();
            env.attributes.get(h).unwrap().long_value()
        };
        assert_eq!(
            (value(copy1.key()), value(copy2.key())),
            (Some(73), Some(91))
        );
        assert_eq!((src1.key(), src2.key()), (ObjectKey(100), ObjectKey(200)));
    }

    /// Review of 255d52b7, 2: two new B-reps report their construction under two
    /// identities (the caller holds no key for them yet), and a later kernel-named edit
    /// names the B-rep as its construction did.
    #[test]
    fn new_breps_construct_under_their_own_identities() {
        let mut k = Kernel::default();
        let seen = Seen::default();
        k.context
            .set_user_notify_callback(Some(Box::new(Rec(std::sync::Arc::clone(&seen)))));
        let mut b1 = new_brep(&mut k, tol::USE_DEFAULT, tol::USE_DEFAULT).unwrap();
        let b2 = new_brep(&mut k, tol::USE_DEFAULT, tol::USE_DEFAULT).unwrap();
        let keys: Vec<ObjectKey> = seen.lock().unwrap().iter().map(|r| r.key).collect();
        // (each construction names its B-rep as caller and as data1)
        assert_eq!(keys.len(), 4);
        assert_ne!(keys[0], keys[2]);
        assert_eq!((b1.key(), b2.key()), (ObjectKey(0), ObjectKey(0)));
        let named = with_kernel_callbacks(&mut k, &mut b1, |_, b, _| Ok(p2::brep_ref(b).key));
        assert_eq!(named.unwrap(), keys[0]);
    }

    /// Review of 255d52b7, 3: a plain `topology.brep_p5` edit runs under the kernel's
    /// identities, so the same edit of two live B-reps, through one callback, never
    /// names two objects with one key; and one nested in a lent edit is refused before
    /// anything changes.
    #[test]
    fn plain_p5_edits_of_two_breps_never_share_a_key() {
        use crate::topology::brep::p5;
        let mut k = Kernel::default();
        let seen = Seen::default();
        k.context
            .set_user_notify_callback(Some(Box::new(Rec(std::sync::Arc::clone(&seen)))));
        let mut keys = Vec::new();
        for label in [100, 200] {
            let (mut b, [_, v, _], [_, e1]) = test_support::wire_chain(true);
            b.set_key(ObjectKey(label));
            b.set_editing_enabled(true);
            let first = seen.lock().unwrap().len();
            p5::delete_topological_vertex(&mut k, &mut b, true, Some(v), Some(e1)).unwrap();
            let all = seen.lock().unwrap();
            let topology: Vec<ObjectKey> = all
                .get(first..)
                .unwrap()
                .iter()
                .map(|r| r.key)
                .filter(|x| x.0 < crate::geom::context::GEOMETRY_KEY_BASE)
                .collect();
            assert!(!topology.is_empty());
            keys.push(topology);
        }
        assert!(keys[1].iter().all(|x| !keys[0].contains(x)), "{keys:?}");
        // nested: refused, the B-rep unchanged
        let (mut b, _, _) = test_support::wire_chain(true);
        b.set_editing_enabled(true);
        let before: Vec<Point3> = b.vertices().iter().map(|(_, v)| v.point).collect();
        let r = with_kernel_callbacks(&mut k, &mut b, |k, b, _| {
            let placement = crate::geom::axis2_placement::Axis2Placement::default();
            p5::transform(k, b, &placement, Some(Vec3::new(2.0, 1.0, 1.0)), false)
        });
        assert!(matches!(r, Err(SolidError::InvalidInput { .. })), "{r:?}");
        let after: Vec<Point3> = b.vertices().iter().map(|(_, v)| v.point).collect();
        assert_eq!(before, after);
    }

    /// Codex re-check of 6b04141d, M1: `CopyVertices` allocates for every entry of its
    /// list, repeated entries included, so the keys checked before the copy cover the
    /// list's length, not the arenas' (Codex's repro: one shell vertex copied 30 times,
    /// the 30th new vertex keyed like a curve, is refused before anything changes).
    #[test]
    fn copy_vertices_checks_a_key_for_every_entry() {
        let mut k = Kernel::default();
        let mut src = Brep::new_with_infinite_region().unwrap();
        let mut records = crate::topology::topology::NotifyRecords::new();
        let mut attributes = crate::geom::attribute::AttributeStore::default();
        let inf = src.infinite_region();
        let (_, v) = {
            let mut env = NotifyEnv {
                records: &mut records,
                attributes: &mut attributes,
                context: None,
                key_of: &source_key,
            };
            super::super::p9::make_shell_vertex(&mut src, inf, Vec3::ZERO, &mut env).unwrap()
        };
        let mut dest = Brep::new_with_infinite_region().unwrap();
        let reserved = EntityRef::Vertex(VertexId::from_index(29));
        let key_of = move |e: EntityRef| {
            if e == reserved {
                ObjectRef {
                    type_code: vertex::TYPE,
                    key: ObjectKey(crate::geom::context::GEOMETRY_KEY_BASE | 1),
                }
            } else {
                dest_key(e)
            }
        };
        let (mut ctx, seen) = recording_context();
        let mut env = NotifyEnv {
            records: &mut records,
            attributes: &mut attributes,
            context: Some(&mut ctx),
            key_of: &key_of,
        };
        let r = copy_vertices(&mut k, &src, &[v; 30], &mut dest, &mut env, &source_key);
        assert_eq!(r, Err(RESERVED_KEY));
        assert!(dest.vertices().is_empty());
        assert!(seen.lock().unwrap().is_empty());
    }

    /// Codex re-check of 6b04141d, M3: a plain part-5 edit's environment has a record
    /// for every existing object from the start, so on the A--B--C wire
    /// `DeleteTopologicalVertex(B)` delivers its edge merge (`SM_NO_MERGE_IN_BREP` of the
    /// two edges, sent before any p3 edit runs) to the kernel's callback.
    #[test]
    fn plain_p5_edits_deliver_their_first_notifications() {
        use crate::topology::brep::p5;
        type Events = std::sync::Arc<std::sync::Mutex<Vec<(NotifyOperation, Option<ObjectRef>)>>>;
        #[derive(Debug)]
        struct Ops(Events);
        impl crate::geom::context::NotifyCallback for Ops {
            fn execute(
                &mut self,
                operation: NotifyOperation,
                _caller: ObjectRef,
                data1: Option<ObjectRef>,
                _data2: Option<ObjectRef>,
                _data3: Option<ObjectRef>,
            ) -> Result<()> {
                self.0.lock().unwrap().push((operation, data1));
                Ok(())
            }
        }
        let events = Events::default();
        let mut k = Kernel::default();
        k.context
            .set_user_notify_callback(Some(Box::new(Ops(std::sync::Arc::clone(&events)))));
        let (mut b, [_, v, _], [_, e1]) = test_support::wire_chain(true);
        b.set_editing_enabled(true);
        p5::delete_topological_vertex(&mut k, &mut b, true, Some(v), Some(e1)).unwrap();
        let edge_merges = events
            .lock()
            .unwrap()
            .iter()
            .filter(|(op, d1)| {
                *op == NotifyOperation::MergeInBrep && d1.is_some_and(|d| d.type_code == edge::TYPE)
            })
            .count();
        assert!(edge_merges >= 1);
    }

    /// One edit's [`check_keys_once`] and [`seed_records_once`] of `b` into `records`,
    /// asserting they decide and seed as the full walks ([`check_keys`],
    /// [`seed_records`] into `full`).
    fn edit_once(
        b: &mut Brep,
        key_of: &dyn Fn(EntityRef) -> ObjectRef,
        records: &mut topo::NotifyRecords,
        full: &mut topo::NotifyRecords,
    ) -> Result<()> {
        let window = allocation_window(b, None, 0);
        let expected = check_keys(&Context::default(), b, key_of, window);
        let id = progress_id(b, None, key_of);
        let instance = b.progress_tag();
        let progress = (id.clone(), std::sync::Arc::clone(&instance));
        let checked = check_keys_once(records, progress, None, b, key_of, window);
        assert_eq!(checked, expected);
        checked?;
        seed_records_once(records, (id, instance), b, key_of)?;
        seed_records(full, b, key_of);
        assert_eq!(*records, *full);
        Ok(())
    }

    /// The per-edit check and seeding only visit the slots added since the last edit
    /// of the same B-rep value (and the emptied slots a window reaches again), yet
    /// decide and seed exactly as the full walks: through removals and additions,
    /// after a record leaves the store, and on a clone (another value under the same
    /// identity, whose objects the first value's progress says nothing about).
    #[test]
    fn incremental_check_and_seeding_match_the_full_walks() {
        let mut b = Brep::default();
        let vs: Vec<VertexId> = (0..4)
            .map(|i| b.add_vertex(Point3::new(f64::from(i), 0.0, 0.0)).unwrap())
            .collect();
        // (vertex 0 takes a reserved key: refused while it is live or in a window)
        let reserved = EntityRef::Vertex(vs[0]);
        let key_of = move |e: EntityRef| ObjectRef {
            key: if e == reserved {
                ObjectKey(crate::geom::context::GEOMETRY_KEY_BASE | 1)
            } else {
                dest_key(e).key
            },
            ..dest_key(e)
        };
        let mut records = topo::NotifyRecords::new();
        let mut full = topo::NotifyRecords::new();
        let mut copy = b.clone_standing_for_self().unwrap();
        b.remove_vertex_record(vs[0]).unwrap();
        b.remove_vertex_record(vs[1]).unwrap();
        edit_once(&mut b, &key_of, &mut records, &mut full).unwrap();
        b.add_vertex(Point3::ZERO).unwrap();
        edit_once(&mut b, &key_of, &mut records, &mut full).unwrap();
        let key = dest_key(EntityRef::Vertex(vs[2])).key;
        records.remove(&key);
        full.remove(&key);
        edit_once(&mut b, &key_of, &mut records, &mut full).unwrap();
        // the clone still has vertex 0, and vertex 1, which `b` lost before its edits
        assert_eq!(
            edit_once(&mut copy, &key_of, &mut records, &mut full),
            Err(RESERVED_KEY)
        );
        copy.remove_vertex_record(vs[0]).unwrap();
        edit_once(&mut copy, &key_of, &mut records, &mut full).unwrap();
        assert!(records.contains_key(&dest_key(EntityRef::Vertex(vs[1])).key));
        // a window that reaches vertex 0's emptied slot again refuses it
        for v in b.vertices().ids().collect::<Vec<_>>() {
            b.remove_vertex_record(v).unwrap();
        }
        assert_eq!(
            edit_once(&mut b, &key_of, &mut records, &mut full),
            Err(RESERVED_KEY)
        );
    }

    /// WR-701 through a caller: `orient_trimmed_surfaces` asked to swap a cylinder face. With
    /// the face's net moved onto the axis the polar converter cannot be made on the
    /// transposed net: the run returns the same error the face's own swap returns (the
    /// status upstream drops is passed on), and the face keeps its surface, domain, face use
    /// and trims. The control: the unmoved face's own swap succeeds, and so does the run.
    #[test]
    fn orienting_with_a_face_whose_swap_is_refused_leaves_that_face_as_it_was() {
        use crate::nurbs::b_spline_surface::p1::CanonicalSurfaceData;
        use crate::primitive::api_primitives::create_cylinder;

        // the cylinder and its side face, the face's net moved onto the axis if `on_axis`
        let cylinder = |k: &mut Kernel, on_axis: bool| {
            let mut b = create_cylinder(k, Point3::ZERO, 1.0, 2.0).unwrap();
            let face = b
                .faces()
                .ids()
                .find(|&f| {
                    b.face(f)
                        .unwrap()
                        .surface
                        .as_ref()
                        .is_some_and(|s| matches!(s.kind(), SurfaceKind::Cone(_)))
                })
                .unwrap();
            if on_axis {
                let Some(SurfaceKind::Cone(cone)) = b
                    .face_mut(face)
                    .unwrap()
                    .surface
                    .as_mut()
                    .map(Surface::kind_mut)
                else {
                    panic!("a cylinder face");
                };
                let net = cone.base_mut();
                let c = net.canonical().unwrap();
                let points: Vec<Point3> = c
                    .control_points
                    .iter()
                    .map(|p| Point3::new(0.0, 0.0, p.z))
                    .collect();
                net.set_canonical(&CanonicalSurfaceData {
                    u_degree: c.u_degree,
                    v_degree: c.v_degree,
                    control_points: &points,
                    form: c.form,
                    u_multiplicities: &c.u_multiplicities,
                    v_multiplicities: &c.v_multiplicities,
                    u_knots: &c.u_knots,
                    v_knots: &c.v_knots,
                    knot_type: c.knot_type,
                    weights: Some(&c.weights),
                    uv_domain: None,
                })
                .unwrap();
            }
            (b, face)
        };
        // the face's domain, face use, surface and the trims of its own edge uses
        let state = |b: &Brep, face: FaceId| {
            let f = b.face(face).unwrap();
            let kind = f.surface.as_ref().map(|s| format!("{:?}", s.kind()));
            let trims: Vec<String> = b
                .edgeuses()
                .ids()
                .filter(|&eu| {
                    eu1::faceuse(b, eu)
                        .unwrap()
                        .and_then(|fu| eu1::faceuse_face(b, fu).unwrap())
                        == Some(face)
                })
                .map(|eu| format!("{:?}", eu1::uv_trim_curve(b, eu).unwrap().0))
                .collect();
            (format!("{:?}", f.uv_domain), f.faceuse, kind, trims)
        };

        for on_axis in [false, true] {
            let mut k = Kernel::default();
            // the face's own swap on a second, equal body: its error, if refused
            let (mut direct, f2) = cylinder(&mut k, on_axis);
            let swapped = face1::swap_uv(&k, &mut direct, f2);
            assert_eq!(swapped.is_err(), on_axis, "{swapped:?}");

            let (mut b, face) = cylinder(&mut k, on_axis);
            let before = state(&b, face);
            b.set_editing_enabled(true);
            let mut marks = Marks::default();
            let r = with_env(|env| {
                orient_trimmed_surfaces(&mut k, &mut b, env, &mut marks, true, true, Some(&[face]))
            });
            let what = format!("on_axis {on_axis}");
            if on_axis {
                match (&r, &swapped) {
                    (Err(e), Err(d)) => assert_eq!(e, d, "{what}"),
                    _ => panic!("{what}: {r:?}"),
                }
                assert_eq!(state(&b, face), before, "{what}: the refused face changed");
            } else {
                assert!(r.is_ok(), "{what}: {r:?}");
            }
        }
    }

    /// Orienting a solid's faces fires its ray votes face by face, and each vote took the box
    /// of the whole B-rep, so one pass on a large part cost faces x vertices. The faces only
    /// have their UVs swapped in the pass, which moves no vertex or edge, so the box is taken
    /// once per pass. A box's 6 faces each vote (each lies between the solid and the outside):
    /// one box, and the faces keep their orientation.
    #[test]
    fn orienting_a_solid_takes_its_box_once_per_pass() {
        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 2.0, 3.0)
                .unwrap();
        let faces = b.face_list().to_vec();
        let ups = |b: &Brep| {
            faces
                .iter()
                .map(|&f| face2::upward_faceuse(b, f).unwrap())
                .collect::<Vec<_>>()
        };
        let before = ups(&b);
        b.set_editing_enabled(true);
        let mut marks = Marks::default();
        k.work_counters.reset();
        let r = with_env(|env| {
            orient_trimmed_surfaces(&mut k, &mut b, env, &mut marks, true, false, None)
        });
        assert!(r.is_ok(), "{r:?}");
        assert_eq!(faces.len(), 6);
        assert_eq!(k.work_counters.orient_boxes(), 1);
        assert_eq!(ups(&b), before);
    }

    /// Unifying the normals of a box whose first 1, 2 or 3 faces were turned over (`SwapUV`),
    /// read off the upward face uses: through [`unify_normals`] with each side, and through
    /// [`orient_trimmed_surfaces`] told to only unify.
    ///
    /// - The closed box is oriented by the count whichever side is asked of an open sheet: it
    ///   faces out again with one or two faces turned. Three against three is a tie, which
    ///   keeps the first face's side.
    /// - With its last face deleted the box is an open sheet of five faces. With
    ///   [`SheetSide::FirstFace`] every face takes the first one's side, however few faces are
    ///   on it. Otherwise they go by the count: one or two turned faces are turned back, and
    ///   three of the five turn the other two.
    #[test]
    fn unifying_a_closed_box_goes_by_the_count_and_an_open_one_by_the_side_asked_for() {
        let sides = [None, Some(SheetSide::MostFaces), Some(SheetSide::FirstFace)];
        for (open, side) in [false, true]
            .into_iter()
            .flat_map(|open| sides.map(|side| (open, side)))
        {
            for turned in [1, 2, 3] {
                let what = format!("open {open}, {side:?}, {turned} faces turned");
                let mut k = Kernel::default();
                let mut b = crate::primitive::api_primitives::create_box(
                    &mut k,
                    Point3::ZERO,
                    1.0,
                    2.0,
                    3.0,
                )
                .unwrap();
                b.set_editing_enabled(true);
                if open {
                    let last = *b.face_list().last().unwrap();
                    with_env(|env| {
                        delete_face(
                            &mut k,
                            &mut b,
                            env,
                            &mut Marks::default(),
                            last,
                            DeleteFaceOptions::default(),
                        )
                    })
                    .unwrap();
                }
                let faces = b.face_list().to_vec();
                assert_eq!(faces.len(), if open { 5 } else { 6 }, "{what}");
                let ups = |b: &Brep| {
                    faces
                        .iter()
                        .map(|&f| face2::upward_faceuse(b, f).unwrap().unwrap())
                        .collect::<Vec<_>>()
                };
                let made = ups(&b);
                let turned_over: Vec<FaceuseId> = made
                    .iter()
                    .map(|&fu| eu1::faceuse_mate(&b, fu).unwrap().unwrap())
                    .collect();
                if !open {
                    for &fu in &made {
                        let region = eu1::faceuse_region(&b, fu).unwrap();
                        assert_eq!(region, b.infinite_region(), "{what}: made facing out");
                    }
                }
                for &f in faces.iter().take(turned) {
                    face1::swap_uv(&k, &mut b, f).unwrap();
                }
                let marks = &mut Marks::default();
                let r = with_env(|env| match side {
                    Some(side) => unify_normals(&mut k, &mut b, env, marks, side),
                    None => orient_trimmed_surfaces(&mut k, &mut b, env, marks, true, true, None),
                });
                assert!(r.is_ok(), "{what}: {r:?}");
                let first_side = turned == 3 || (open && side == Some(SheetSide::FirstFace));
                let want = if first_side { &turned_over } else { &made };
                assert_eq!(&ups(&b), want, "{what}");
            }
        }
    }

    /// `reseed_records` leaves the store exactly as a fresh seeding of the B-rep leaves an
    /// empty map, whatever happened since the last reset: records handed out and changed,
    /// a foreign key, objects removed (one whose record was changed, one added and removed
    /// in between) and added. After another edit of the same B-rep value under the same
    /// scheme it asks the key of only what changed (the scheme's progress id asks one
    /// per kind); a removed record, a copy put back and another scheme walk it all.
    /// Seeding before each small edit of a large part walked every object of the part each
    /// time, which made a fillet's merge cost edits x objects. `seed_records_since` visits
    /// only the objects added since, and leaves the store as a full seeding would.
    #[test]
    fn seed_records_since_visits_only_new_objects() {
        use crate::topology::topology::NotifyRecords;
        use std::cell::Cell;
        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 2.0, 3.0)
                .unwrap();
        let asked = Cell::new(0_usize);
        let key_of = |e: EntityRef| {
            asked.set(asked.get() + 1);
            topology_ref(7, e)
        };
        let full = |b: &Brep| {
            let mut fresh = NotifyRecords::new();
            seed_records(&mut fresh, b, &|e| topology_ref(7, e));
            fresh
        };
        let mut records = NotifyRecords::new();
        // (the progress id asks one key per kind)
        seed_records_since(&mut records, &mut b, &key_of);
        assert!(asked.get() > entity_count(&b));
        assert_eq!(records, full(&b));

        // nothing new: no object is visited
        asked.set(0);
        seed_records_since(&mut records, &mut b, &key_of);
        assert_eq!(asked.get(), KINDS);

        // a record the caller changed is kept, as `seed_records` keeps it
        let face = b.face_list()[0];
        records
            .get_mut(&topology_ref(7, EntityRef::Face(face)).key)
            .unwrap()
            .set_user_index1(5);

        // one object added: only it is visited
        let added = b.add_vertex(Point3::new(5.0, 5.0, 5.0)).unwrap();
        asked.set(0);
        seed_records_since(&mut records, &mut b, &key_of);
        assert_eq!(asked.get(), KINDS + 1);
        assert!(records.contains_key(&topology_ref(7, EntityRef::Vertex(added)).key));
        let mut want = full(&b);
        want.get_mut(&topology_ref(7, EntityRef::Face(face)).key)
            .unwrap()
            .set_user_index1(5);
        assert_eq!(records, want);

        // a removed record makes the next seeding visit everything again
        records.remove(&topology_ref(7, EntityRef::Vertex(added)).key);
        seed_records_since(&mut records, &mut b, &key_of);
        assert_eq!(records, want);
    }

    #[test]
    fn reseed_records_equals_a_fresh_seeding() {
        use crate::topology::topology::NotifyRecords;
        use std::cell::Cell;
        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 2.0, 3.0)
                .unwrap();
        let asked = Cell::new(0_usize);
        let reseed = |records: &mut NotifyRecords, b: &mut Brep, serial: u64| {
            let key_of = |e: EntityRef| {
                asked.set(asked.get() + 1);
                topology_ref(serial, e)
            };
            let scheme = KeyScheme {
                key_of: &key_of,
                entity_of: &|key| topology_entity(serial, key),
                brep_key: topology_ref(serial, brep_entity()).key,
                serial: Some(serial),
            };
            asked.set(0);
            reseed_records(records, b, &scheme);
            let fresh: NotifyRecords = entities(b)
                .chain([brep_entity()])
                .map(|e| (topology_ref(serial, e).key, topo::Topology::default()))
                .collect();
            assert_eq!(*records, fresh);
            asked.get()
        };
        let objects = entity_count(&b);
        let per_kind = KINDS;
        let mut records = NotifyRecords::new();
        assert!(reseed(&mut records, &mut b, 7) > objects);
        assert_eq!(reseed(&mut records, &mut b, 7), per_kind);

        // changed records and a foreign key
        let face = b.face_list()[0];
        let vertex = b.vertex_list()[0];
        let key = |e| topology_ref(7, e).key;
        records
            .get_mut(&key(EntityRef::Face(face)))
            .unwrap()
            .set_user_index1(5);
        records
            .or_default(key(EntityRef::Vertex(vertex)))
            .set_user_index1(6);
        records.insert(
            topology_ref(8, EntityRef::Face(face)).key,
            topo::Topology::default(),
        );
        assert!(reseed(&mut records, &mut b, 7) <= per_kind + 3);

        // removals (one with a changed record) and additions, one removed again
        records
            .get_mut(&key(EntityRef::Vertex(vertex)))
            .unwrap()
            .set_user_index1(9);
        b.remove_vertex_record(vertex).unwrap();
        b.remove_face_record(face).unwrap();
        let added = b.add_vertex(Point3::new(5.0, 5.0, 5.0)).unwrap();
        let gone = b.add_vertex(Point3::new(6.0, 6.0, 6.0)).unwrap();
        b.remove_vertex_record(gone).unwrap();
        let _ = added;
        assert!(reseed(&mut records, &mut b, 7) <= per_kind + 6);

        // a record removed by hand, a copy put back and another scheme start again
        records.remove(&key(EntityRef::Edge(b.edge_list()[0])));
        assert!(reseed(&mut records, &mut b, 7) > per_kind + 6);
        let refused: Result<()> =
            b.with_rollback(|b| b.add_vertex(Point3::ZERO).map(|_| ()), |_| false);
        refused.unwrap();
        assert!(reseed(&mut records, &mut b, 7) > per_kind + 6);
        assert_eq!(reseed(&mut records, &mut b, 7), per_kind);
        assert!(reseed(&mut records, &mut b, 8) > per_kind + 6);
    }

    /// #13844: an edit's rebind of the geometry it bound under its kernel identities asks
    /// only the edges, edge uses and faces written since the B-rep's last rebind, and
    /// rebinds exactly as the walk of the whole B-rep (`rebind_geometry_owners`) does.
    mod geometry_owner_rebind {
        use crate::curve::curve::Curve;
        use crate::error::EntityRef;
        use crate::geom::attribute::ObjectKey;
        use crate::geom::extent1d::Extent1d;
        use crate::geom::object::ObjectRef;
        use crate::geom::tol;
        use crate::kernel::Kernel;
        use crate::math::{det, Point3};
        use crate::primitive::api_curves::create_line_segment;
        use crate::primitive::api_primitives::create_box;
        use crate::primitive::primitive_creation::p1::PrimitiveCreation;
        use crate::topology::brep::p3::{new_brep, with_kernel_callbacks};
        use crate::topology::{edge, Brep, Edge, EdgeId, NamingScheme};
        use std::collections::BTreeMap;

        /// Every owner a rebind can change, and the face tolerances it syncs.
        fn owners(b: &Brep) -> String {
            let edges: Vec<_> = b
                .edges()
                .iter()
                .map(|(_, e)| e.curve.as_ref().map(Curve::owner))
                .collect();
            let uses: Vec<_> = b
                .edgeuses()
                .iter()
                .map(|(_, u)| u.uv_trim_curve.as_ref().map(Curve::owner))
                .collect();
            let faces: Vec<_> = b
                .faces()
                .iter()
                .map(|(_, f)| {
                    f.surface
                        .as_ref()
                        .map(|s| (s.owner(), s.owner_zone_tol_3d()))
                })
                .collect();
            format!("{edges:?} {uses:?} {faces:?} {:?}", b.geometry_owner_keys())
        }

        fn entities(b: &Brep) -> Vec<EntityRef> {
            let edges = b.edges().ids().map(EntityRef::Edge);
            let uses = b.edgeuses().ids().map(EntityRef::Edgeuse);
            edges
                .chain(uses)
                .chain(b.faces().ids().map(EntityRef::Face))
                .collect()
        }

        fn set_owner(b: &mut Brep, e: EntityRef, owner: ObjectRef) {
            match e {
                EntityRef::Edge(x) => {
                    if let Some(c) = b.edge_mut(x).ok().and_then(|r| r.curve.as_mut()) {
                        let _ = c.set_owner(Some(owner), None);
                    }
                }
                EntityRef::Edgeuse(x) => {
                    if let Some(c) = b.edgeuse_mut(x).ok().and_then(|r| r.uv_trim_curve.as_mut()) {
                        let _ = c.set_owner(Some(owner), None);
                    }
                }
                EntityRef::Face(x) => {
                    if let Some(s) = b.face_mut(x).ok().and_then(|r| r.surface.as_mut()) {
                        let _ = s.set_owner(Some(owner));
                    }
                }
                _ => {}
            }
        }

        /// A box named by the notify scheme whose edge uses all carry a trim (a copy of an
        /// edge's curve: only owners are read here).
        fn notify_box(k: &mut Kernel) -> Brep {
            let mut b = create_box(k, Point3::ZERO, 1.0, 2.0, 3.0).unwrap();
            b.set_naming(NamingScheme::Notify);
            let curve = b.edges().iter().find_map(|(_, e)| e.curve.clone()).unwrap();
            for eu in b.edgeuses().ids().collect::<Vec<_>>() {
                let trim = &mut b.edgeuse_mut(eu).unwrap().uv_trim_curve;
                if trim.is_none() {
                    *trim = Some(curve.clone());
                }
            }
            b
        }

        /// The step `r` draws: between edits (`None`), a bind under the key an earlier edit
        /// gave; else an edit that binds some geometry under its own keys and some under a key
        /// of no entity, and adds an edge whose curve it binds or removes one it added. `Some`
        /// of the entities the edit's rebind asked.
        fn step(
            k: &mut Kernel,
            b: &mut Brep,
            r: u64,
            keys: &mut BTreeMap<EntityRef, ObjectRef>,
            added: &mut Vec<EdgeId>,
        ) -> Option<u64> {
            let all = entities(b);
            let pick = |i: u64| all[(i % all.len() as u64) as usize];
            if r % 5 == 0 && !keys.is_empty() {
                let e = pick(r >> 8);
                if let Some(&key) = keys.get(&e) {
                    set_owner(b, e, key);
                }
                return None;
            }
            let before = k.work_counters.geometry_owner_visits();
            with_kernel_callbacks(k, b, |_, b, env| {
                keys.extend(all.iter().map(|&e| (e, (env.key_of)(e))));
                for j in 0..(r >> 3) % 4 {
                    let e = pick(r >> (8 + 8 * j));
                    set_owner(b, e, keys[&e]);
                }
                if r % 7 == 1 {
                    let foreign = ObjectRef {
                        type_code: edge::TYPE,
                        key: ObjectKey(12_345),
                    };
                    set_owner(b, pick(r >> 40), foreign);
                }
                if r % 3 == 0 {
                    let (vertices, curve) = b
                        .edges()
                        .iter()
                        .find_map(|(_, e)| Some((e.vertices, e.curve.clone()?)))
                        .unwrap();
                    let id = b.add_edge_record(Edge {
                        vertices,
                        edgeuses: Vec::new(),
                        interval: Extent1d::new(),
                        tolerance: 1e-6,
                        curve: Some(curve),
                    })?;
                    set_owner(b, EntityRef::Edge(id), (env.key_of)(EntityRef::Edge(id)));
                    added.push(id);
                } else if r % 3 == 1 {
                    if let Some(id) = added.pop() {
                        b.remove_edge_record(id)?;
                    }
                }
                Ok(())
            })
            .unwrap();
            Some(k.work_counters.geometry_owner_visits() - before)
        }

        /// Random steps on two equal boxes: one rebinds from its log, the other (the
        /// reference) has its log dropped before every edit, so it walks the whole B-rep as
        /// the code before #13844 did. Their owners agree after every edit; a write past the
        /// accessors (the arena's stamp moves, the log does not) makes the next rebind walk
        /// the whole B-rep; the logged rebinds ask a small part of what the walks ask.
        #[test]
        fn an_edit_rebinds_as_the_whole_walk_asking_only_what_was_written() {
            let (mut ka, mut kr) = (Kernel::default(), Kernel::default());
            let (mut a, mut r) = (notify_box(&mut ka), notify_box(&mut kr));
            let (mut keys_a, mut keys_r) = (BTreeMap::new(), BTreeMap::new());
            let (mut added_a, mut added_r) = (Vec::new(), Vec::new());
            let (mut asked_a, mut asked_r) = (0, 0);
            let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
            for i in 0..80 {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                if i == 40 {
                    for (b, keys) in [(&mut a, &keys_a), (&mut r, &keys_r)] {
                        let e = b.edges().ids().next().unwrap();
                        let curve = b.edges.get_mut(e, None).unwrap().curve.as_mut().unwrap();
                        let _ = curve.set_owner(Some(keys[&EntityRef::Edge(e)]), None);
                    }
                    let whole = entities(&a).len() as u64;
                    // (step 2: an edit that writes nothing)
                    let asked = step(&mut ka, &mut a, 2, &mut keys_a, &mut added_a);
                    r.geometry_writes.0 = None;
                    step(&mut kr, &mut r, 2, &mut keys_r, &mut added_r).unwrap();
                    assert_eq!(asked, Some(whole));
                    assert_eq!(owners(&a), owners(&r));
                }
                r.geometry_writes.0 = None;
                let asked = step(&mut ka, &mut a, seed, &mut keys_a, &mut added_a);
                let walked = step(&mut kr, &mut r, seed, &mut keys_r, &mut added_r);
                if let (Some(asked), Some(walked)) = (asked, walked) {
                    asked_a += asked;
                    asked_r += walked;
                    assert_eq!(owners(&a), owners(&r), "step {i}");
                }
            }
            eprintln!("geometry owners asked: {asked_a} from the logs, {asked_r} by the walks");
            assert!(asked_a * 4 < asked_r, "{asked_a} vs {asked_r}");
        }

        /// A capped prism on an `n`-gon, swept and stitched (the issue's case 1): what its
        /// edits' rebinds ask, and the size of the result.
        fn prism(n: u32) -> (u64, usize) {
            let mut k = Kernel::default();
            let corner = |i: u32| {
                let a = std::f64::consts::TAU * f64::from(i % n) / f64::from(n);
                Point3::new(30.0 * det::cos(a), 30.0 * det::sin(a), 0.0)
            };
            let curves = (0..n)
                .map(|i| Curve::from(create_line_segment(corner(i), corner(i + 1)).unwrap()))
                .collect();
            let mut b = new_brep(&mut k, tol::USE_DEFAULT, tol::USE_DEFAULT).unwrap();
            k.work_counters.reset();
            PrimitiveCreation::new(b.infinite_region(), 0, true)
                .create_linear_sweep(&mut k, &mut b, curves, Point3::Z, 10.0, true)
                .unwrap();
            let size = b.edges().len() + b.edgeuses().len() + b.faces().len();
            (k.work_counters.geometry_owner_visits(), size)
        }

        /// The stitch's glues each ask what they wrote: what all the rebinds ask grows as the
        /// body (twice the sides, about twice the asks), where a walk of the whole body at
        /// each glue grows as its square.
        #[test]
        fn a_stitch_asks_what_its_glues_wrote_not_the_whole_body() {
            let (small, small_size) = prism(24);
            let (large, large_size) = prism(48);
            eprintln!("24 sides: {small} asked, {small_size} entities");
            eprintln!("48 sides: {large} asked, {large_size} entities");
            assert!(large < 3 * small, "{small} -> {large}");
        }
    }
}

/// Test fixtures shared with the callers' tests.
#[cfg(test)]
pub(crate) mod test_support {
    use crate::curve::curve::Curve;
    use crate::curve::line::Line;
    use crate::geom::extent1d::Extent1d;
    use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
    use crate::topology::shell::{ShellMembers, ShellType};
    use crate::topology::{
        Brep, Edge, EdgeId, Edgeuse, EdgeuseId, EdgeuseOwner, Region, Shell, Vertex, VertexId,
        Vertexuse, VertexuseId, VertexuseOwner,
    };

    /// A wire chain A--B--C (edge uses `2i` / `2i+1` of edge `i` at `v_i` / `v_{i+1}`) in
    /// one wire shell of the infinite region, with line curves when `curves`.
    pub(crate) fn wire_chain(curves: bool) -> (Brep, [VertexId; 3], [EdgeId; 2]) {
        let mut b = Brep::new();
        let r = b
            .add_region_record(Region {
                in_brep: true,
                ..Region::default()
            })
            .unwrap();
        b.set_infinite_region_record(Some(r));
        let s = b
            .add_shell_record(Shell {
                region: Some(r),
                shell_type: ShellType::Wire,
                members: ShellMembers::Edgeuse(EdgeuseId::from_index(0)),
                ..Shell::default()
            })
            .unwrap();
        b.region_mut(r).unwrap().shells.push(s);
        let v: Vec<VertexId> = (0..3)
            .map(|i| {
                b.add_vertex_record(Vertex {
                    point: crate::math::Vec3::new(f64::from(i), 0.0, 0.0),
                    tolerance: 1e-6,
                    ..Vertex::default()
                })
                .unwrap()
            })
            .collect();
        let mut es = Vec::new();
        for i in 0..2u32 {
            let (p, q) = (v[i as usize], v[i as usize + 1]);
            let curve = curves.then(|| {
                let (pp, qq) = (b.vertex(p).unwrap().point, b.vertex(q).unwrap().point);
                Curve::from(Line::from_points(pp, qq, 3))
            });
            es.push(
                b.add_edge_record(Edge {
                    vertices: [p, q],
                    edgeuses: vec![
                        EdgeuseId::from_index(2 * i),
                        EdgeuseId::from_index(2 * i + 1),
                    ],
                    interval: Extent1d::from_min_max(0.0, 1.0),
                    tolerance: 1e-6,
                    curve,
                })
                .unwrap(),
            );
        }
        for i in 0..4u32 {
            b.add_edgeuse_record(Edgeuse {
                edge: Some(EdgeId::from_index(i / 2)),
                owner: EdgeuseOwner::Shell(Some(s)),
                vertexuse: Some(VertexuseId::from_index(i)),
                orientation: if i % 2 == 0 {
                    OrientType::Same
                } else {
                    OrientType::Opposite
                },
                ..Edgeuse::default()
            })
            .unwrap();
        }
        for (i, &vx) in [v[0], v[1], v[1], v[2]].iter().enumerate() {
            let vu = b
                .add_vertexuse_record(Vertexuse {
                    vertex: Some(vx),
                    owner: VertexuseOwner::Edgeuse(Some(EdgeuseId::from_index(i as u32))),
                    ..Vertexuse::default()
                })
                .unwrap();
            b.vertex_mut(vx).unwrap().vertexuses.push(vu);
        }
        (b, [v[0], v[1], v[2]], [es[0], es[1]])
    }

    #[test]
    fn delete_faces_batch_splits_shell_into_disconnected_components() {
        use super::{delete_faces_batch, p1, FaceId, Kernel, Point3};
        use crate::primitive::api_primitives::create_box;
        use crate::topology::brep::p2::ArenaNotifyState;
        use crate::topology::brep::validation::{check_brep, CheckLevel};

        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        b.set_editing_enabled(true);

        // Delete the four side faces of a box (those whose normal is not +/-Z), leaving
        // top and bottom faces disconnected from each other.
        let side_faces: Vec<FaceId> = p1::faces(&b, None)
            .unwrap()
            .into_iter()
            .filter(|&f| {
                let bb = crate::query::api_queries::face_bounding_box(&k, &b, f, true).unwrap();
                (bb.max.z - bb.min.z).abs() > 1.0
            })
            .collect();
        assert_eq!(side_faces.len(), 4);

        let (del_edges, del_verts) = {
            let mut state = ArenaNotifyState::new(&b);
            let mut env = state.env(None);
            delete_faces_batch(&mut k, &mut b, &mut env, &side_faces, None).unwrap()
        };
        assert_eq!(del_edges.len(), 4);
        assert!(del_verts.is_empty());
        assert_eq!(p1::faces(&b, None).unwrap().len(), 2);
        assert_eq!(p1::edges(&b, None).unwrap().len(), 8);
        assert_eq!(p1::vertices(&b, None).unwrap().len(), 8);
        assert_eq!(p1::regions(&b, None).unwrap().len(), 1);
        assert_eq!(p1::shells(&mut k, &b, None).unwrap().len(), 2);

        b.refresh_cached_topology();
        b.use_arena_naming().unwrap();
        let lines = check_brep(&mut k, &mut b, CheckLevel::Level2)
            .unwrap()
            .lines();
        assert!(lines.is_empty(), "{lines:?}");
    }

    #[test]
    fn delete_faces_batch_keep_wires_preserves_requested_wire_edge() {
        use super::{delete_faces_batch, edge, p1, FaceId, Kernel, Point3};
        use crate::primitive::api_primitives::create_box;
        use crate::topology::brep::p2::ArenaNotifyState;

        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        b.set_editing_enabled(true);

        let side_faces: Vec<FaceId> = p1::faces(&b, None)
            .unwrap()
            .into_iter()
            .filter(|&f| {
                let bb = crate::query::api_queries::face_bounding_box(&k, &b, f, true).unwrap();
                (bb.max.z - bb.min.z).abs() > 1.0
            })
            .collect();
        // Pick one vertical edge connecting the top and bottom faces to preserve as a wire.
        let vertical_edge = p1::edges(&b, None)
            .unwrap()
            .into_iter()
            .find(|&e| {
                let bb = crate::query::api_queries::edge_bounding_box(&k, &b, e, true).unwrap();
                (bb.max.z - bb.min.z).abs() > 1.0
            })
            .unwrap();

        let (del_edges, del_verts) = {
            let mut state = ArenaNotifyState::new(&b);
            let mut env = state.env(None);
            delete_faces_batch(
                &mut k,
                &mut b,
                &mut env,
                &side_faces,
                Some(&[vertical_edge]),
            )
            .unwrap()
        };
        assert_eq!(del_edges.len(), 3);
        assert!(del_verts.is_empty());
        assert!(edge::is_wire(&b, vertical_edge).unwrap());
        // The preserved wire joins top and bottom into a single connected shell.
        assert_eq!(p1::shells(&mut k, &b, None).unwrap().len(), 1);
    }

    #[test]
    fn delete_faces_batch_all_faces_destroys_empty_shell() {
        use super::{delete_faces_batch, p1, Kernel, Point3};
        use crate::primitive::api_primitives::create_box;
        use crate::topology::brep::p2::ArenaNotifyState;

        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        b.set_editing_enabled(true);

        let all_faces = p1::faces(&b, None).unwrap();
        let (del_edges, del_verts) = {
            let mut state = ArenaNotifyState::new(&b);
            let mut env = state.env(None);
            delete_faces_batch(&mut k, &mut b, &mut env, &all_faces, None).unwrap()
        };
        assert_eq!(del_edges.len(), 12);
        assert_eq!(del_verts.len(), 8);
        assert!(p1::faces(&b, None).unwrap().is_empty());
        assert!(p1::edges(&b, None).unwrap().is_empty());
        assert!(p1::vertices(&b, None).unwrap().is_empty());
        assert!(p1::shells(&mut k, &b, None).unwrap().is_empty());
        assert_eq!(p1::regions(&b, None).unwrap().len(), 1);
    }

    #[test]
    fn delete_faces_batch_merges_multiple_regions_in_one_batch() {
        use super::{delete_faces_batch, p1, Kernel, Point3};
        use crate::boolean::api_brep::boolean_difference;
        use crate::primitive::api_primitives::create_box;
        use crate::topology::brep::p2::ArenaNotifyState;
        use crate::topology::brep::validation::{check_brep, CheckLevel};

        let mut k = Kernel::default();
        let outer = create_box(&mut k, Point3::ZERO, 20.0, 20.0, 20.0).unwrap();
        let cavity = create_box(&mut k, Point3::new(5.0, 5.0, 5.0), 10.0, 10.0, 10.0).unwrap();
        let mut b = boolean_difference(&mut k, outer, cavity).unwrap();
        assert_eq!(p1::regions(&b, None).unwrap().len(), 3);
        b.set_editing_enabled(true);

        // Delete one outer face and one cavity face in the same batch: triggers two
        // region merges in one batch and leaves two disconnected open shells in the
        // single infinite region.
        let faces = p1::faces(&b, None).unwrap();
        let outer_face = *faces
            .iter()
            .find(|&&f| {
                let bb = crate::query::api_queries::face_bounding_box(&k, &b, f, true).unwrap();
                bb.max.x > 19.0 && bb.min.x > 19.0
            })
            .unwrap();
        let cavity_face = *faces
            .iter()
            .find(|&&f| {
                let bb = crate::query::api_queries::face_bounding_box(&k, &b, f, true).unwrap();
                (bb.max.x - 15.0).abs() < 1e-6 && (bb.min.x - 15.0).abs() < 1e-6
            })
            .unwrap();

        let (del_edges, del_verts) = {
            let mut state = ArenaNotifyState::new(&b);
            let mut env = state.env(None);
            delete_faces_batch(&mut k, &mut b, &mut env, &[outer_face, cavity_face], None).unwrap()
        };
        assert!(del_edges.is_empty());
        assert!(del_verts.is_empty());
        assert_eq!(p1::faces(&b, None).unwrap().len(), 10);
        assert_eq!(p1::regions(&b, None).unwrap().len(), 1);
        assert_eq!(p1::shells(&mut k, &b, None).unwrap().len(), 2);

        b.refresh_cached_topology();
        b.use_arena_naming().unwrap();
        let lines = check_brep(&mut k, &mut b, CheckLevel::Level2)
            .unwrap()
            .lines();
        assert!(lines.is_empty(), "{lines:?}");
    }

    #[test]
    fn delete_faces_batch_rejects_missing_or_duplicate_face_without_edits() {
        use super::{delete_faces_batch, p1, FaceId, Kernel, Point3, SolidError, TopologyFailure};
        use crate::primitive::api_primitives::create_box;
        use crate::topology::brep::p2::ArenaNotifyState;

        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        b.set_editing_enabled(true);
        let faces = p1::faces(&b, None).unwrap();
        let live = faces[0];
        let missing = FaceId::from_index(9999);

        for invalid_batch in [vec![live, missing], vec![live, live]] {
            let err = {
                let mut state = ArenaNotifyState::new(&b);
                let mut env = state.env(None);
                delete_faces_batch(&mut k, &mut b, &mut env, &invalid_batch, None)
            }
            .unwrap_err();
            assert_eq!(
                err,
                SolidError::topology(super::OP, TopologyFailure::NotInBrep),
                "unexpected error: {err:?}"
            );
            // Every face and its face uses must still be intact and resolvable.
            assert_eq!(p1::faces(&b, None).unwrap().len(), 6);
            assert!(b.face(live).is_ok());
            assert_eq!(p1::edges(&b, None).unwrap().len(), 12);
            assert_eq!(p1::vertices(&b, None).unwrap().len(), 8);
        }
    }

    #[test]
    fn delete_faces_batch_compacts_edge_list_when_wire_edgeuse_destroy_is_cancelled() {
        use super::{delete_faces_batch, p1, FaceId, Kernel, Point3, Result, SolidError};
        use crate::error::EntityRef;
        use crate::geom::attribute::{
            ids, Attribute, AttributeHandlers, AttributeView, Behavior, ObjectKey, Placement,
        };
        use crate::primitive::api_primitives::create_box;
        use crate::topology::brep::p2::ArenaNotifyState;
        use crate::topology::loopuse::notify_ref;
        use std::collections::BTreeSet;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;

        #[derive(Clone, Debug)]
        struct CancelWireEdgeuse {
            edge_keys: BTreeSet<ObjectKey>,
            saw_wire_edge: Arc<AtomicBool>,
        }
        impl PartialEq for CancelWireEdgeuse {
            fn eq(&self, other: &Self) -> bool {
                self.edge_keys == other.edge_keys
                    && Arc::ptr_eq(&self.saw_wire_edge, &other.saw_wire_edge)
            }
        }
        impl AttributeHandlers for CancelWireEdgeuse {
            fn destruction(
                &self,
                _view: &AttributeView<'_>,
                deleted: ObjectKey,
            ) -> Result<Vec<Placement>> {
                if self.edge_keys.contains(&deleted) {
                    self.saw_wire_edge.store(true, Ordering::SeqCst);
                } else if self.saw_wire_edge.load(Ordering::SeqCst) {
                    return Err(SolidError::cancelled("test::cancel_wire_edgeuse"));
                }
                Ok(Vec::new())
            }
        }

        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        b.set_editing_enabled(true);
        let side_faces: Vec<FaceId> = p1::faces(&b, None)
            .unwrap()
            .into_iter()
            .filter(|&f| {
                let bb = crate::query::api_queries::face_bounding_box(&k, &b, f, true).unwrap();
                (bb.max.z - bb.min.z).abs() > 1.0
            })
            .collect();
        assert_eq!(side_faces.len(), 4);

        let saw_wire_edge = Arc::new(AtomicBool::new(false));
        let mut state = ArenaNotifyState::new(&b);
        let edge_keys: BTreeSet<ObjectKey> = p1::edges(&b, None)
            .unwrap()
            .into_iter()
            .map(|e| notify_ref(EntityRef::Edge(e)).key)
            .collect();
        let attr_handle = state
            .attributes
            .insert(Attribute::application(
                ids::USER_1,
                Behavior::Reference,
                CancelWireEdgeuse {
                    edge_keys: edge_keys.clone(),
                    saw_wire_edge: Arc::clone(&saw_wire_edge),
                },
            ))
            .unwrap();
        for key in edge_keys {
            state.attributes.add_attribute(key, attr_handle).unwrap();
        }
        for (eu, _) in b.edgeuses().iter() {
            state
                .attributes
                .add_attribute(notify_ref(EntityRef::Edgeuse(eu)).key, attr_handle)
                .unwrap();
        }

        let err = {
            let mut env = state.env(None);
            delete_faces_batch(&mut k, &mut b, &mut env, &side_faces, None)
        }
        .unwrap_err();
        assert!(err.is_cancelled(), "expected Cancelled, got {err:?}");
        assert!(saw_wire_edge.load(Ordering::SeqCst));
        // Every edge still listed in `edge_list` must resolve in the arena (the deleted
        // wire edge was compacted out even on the error exit).
        for e in p1::edges(&b, None).unwrap() {
            assert!(b.edge(e).is_ok(), "dangling edge {e:?} left in edge_list");
        }
        assert_eq!(p1::edges(&b, None).unwrap().len(), 11);
        // No surviving edge use may still point to a deleted edge, vertex use, or mate.
        for (eu, rec) in b.edgeuses().iter() {
            if let Some(e) = rec.edge {
                assert!(
                    b.edge(e).is_ok(),
                    "surviving edgeuse {eu:?} points to deleted edge {e:?}"
                );
            }
            if let Some(vu) = rec.vertexuse {
                assert!(
                    b.vertexuse(vu).is_ok(),
                    "surviving edgeuse {eu:?} points to deleted vertexuse {vu:?}"
                );
            }
            for neighbor in [rec.ccw, rec.cw].into_iter().flatten() {
                assert!(
                    b.edgeuse(neighbor).is_ok(),
                    "surviving edgeuse {eu:?} points to deleted neighbor {neighbor:?}"
                );
            }
        }
    }

    #[test]
    fn delete_faces_batch_compacts_face_list_when_face_destroy_is_cancelled() {
        use super::{delete_faces_batch, p1, Kernel, Point3, Result, SolidError};
        use crate::error::EntityRef;
        use crate::geom::attribute::{
            ids, Attribute, AttributeHandlers, AttributeView, Behavior, ObjectKey, Placement,
        };
        use crate::primitive::api_primitives::create_box;
        use crate::topology::brep::p2::ArenaNotifyState;
        use crate::topology::loopuse::notify_ref;

        #[derive(Clone, Debug, PartialEq)]
        struct CancelFaceDestroy;
        impl AttributeHandlers for CancelFaceDestroy {
            fn destruction(
                &self,
                _view: &AttributeView<'_>,
                _deleted: ObjectKey,
            ) -> Result<Vec<Placement>> {
                Err(SolidError::cancelled("test::cancel_face_destroy"))
            }
        }

        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        b.set_editing_enabled(true);
        let faces = p1::faces(&b, None).unwrap();
        let target = faces[0];
        let next_face = faces[1];

        let mut state = ArenaNotifyState::new(&b);
        let h = state
            .attributes
            .insert(Attribute::application(
                ids::USER_1,
                Behavior::Reference,
                CancelFaceDestroy,
            ))
            .unwrap();
        state
            .attributes
            .add_attribute(notify_ref(EntityRef::Face(target)).key, h)
            .unwrap();

        let err = {
            let mut env = state.env(None);
            delete_faces_batch(&mut k, &mut b, &mut env, &[target, next_face], None)
        }
        .unwrap_err();
        assert!(err.is_cancelled(), "expected Cancelled, got {err:?}");
        // The cancelled face had its face uses removed, so its record and `face_list`
        // entry must both be gone; all remaining listed faces must resolve with live uses.
        assert!(b.face(target).is_err());
        let surviving = p1::faces(&b, None).unwrap();
        assert_eq!(surviving.len(), 5);
        assert!(!surviving.contains(&target));
        for f in surviving {
            let rec = b.face(f).unwrap();
            let fu = rec.faceuse.expect("surviving face must have a faceuse");
            assert!(b.faceuse(fu).is_ok());
        }
    }

    #[test]
    fn delete_faces_batch_matches_wire_split_shell_faceuse_order() {
        use super::{delete_face, delete_faces_batch, p1, DeleteFaceOptions, Kernel, Point3};
        use crate::primitive::api_primitives::create_box;
        use crate::topology::brep::p2::ArenaNotifyState;
        use crate::topology::brep::p4::{delete_edge, delete_vertex, DeleteEnv};
        use crate::topology::edge;
        use crate::topology::face::p4 as face4;
        use crate::topology::integrity::derived_shell_faces;
        use crate::topology::shell::ShellMembers;
        use crate::topology::topology_traverser::{face_edges, Marks};
        use crate::topology::vertex;

        // Build two identical boxes and delete three faces meeting at one corner so the
        // resulting dangling wire chain splits off the surviving solid shell during wire
        // deletion. Batch deletion must leave the same shell face-use order and cached
        // `Shell::faces` as the per-entity loop.
        let mut k_batch = Kernel::default();
        let mut b_batch = create_box(&mut k_batch, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        b_batch.set_editing_enabled(true);

        let mut k_loop = Kernel::default();
        let mut b_loop = create_box(&mut k_loop, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        b_loop.set_editing_enabled(true);

        let del_batch: Vec<_> = p1::faces(&b_batch, None)
            .unwrap()
            .into_iter()
            .take(3)
            .collect();
        let del_loop: Vec<_> = p1::faces(&b_loop, None)
            .unwrap()
            .into_iter()
            .take(3)
            .collect();

        {
            let mut state = ArenaNotifyState::new(&b_batch);
            let mut env = state.env(None);
            delete_faces_batch(&mut k_batch, &mut b_batch, &mut env, &del_batch, None).unwrap();
        }
        {
            let mut state = ArenaNotifyState::new(&b_loop);
            let mut env = state.env(None);
            let mut marks = Marks::default();
            let mut edges = Vec::new();
            let mut verts = Vec::new();
            for &f in &del_loop {
                for e in face_edges(&b_loop, f).unwrap() {
                    if !edges.contains(&e) {
                        edges.push(e);
                    }
                }
                for v in face4::vertices(&b_loop, f, None, false, None).unwrap() {
                    if !verts.contains(&v) {
                        verts.push(v);
                    }
                }
                delete_face(
                    &mut k_loop,
                    &mut b_loop,
                    &mut env,
                    &mut marks,
                    f,
                    DeleteFaceOptions::default(),
                )
                .unwrap();
            }
            for e in edges {
                if edge::is_wire(&b_loop, e).unwrap() {
                    let mut del = DeleteEnv::from_notify(&mut env);
                    delete_edge(&mut k_loop, &mut b_loop, &mut del, e, None).unwrap();
                }
            }
            for v in verts {
                if vertex::is_shell_vertex(&b_loop, v).unwrap() {
                    let mut del = DeleteEnv::from_notify(&mut env);
                    delete_vertex(&mut k_loop, &mut b_loop, &mut del, v).unwrap();
                }
            }
        }

        let batch_shells = p1::shells(&mut k_batch, &b_batch, None).unwrap();
        let loop_shells = p1::shells(&mut k_loop, &b_loop, None).unwrap();
        assert_eq!(batch_shells.len(), loop_shells.len());
        assert_eq!(batch_shells.len(), 1);

        let batch_fus = match &b_batch.shell(batch_shells[0]).unwrap().members {
            ShellMembers::Faceuses(list) => list.clone(),
            other => panic!("expected face-use shell, got {other:?}"),
        };
        let loop_fus = match &b_loop.shell(loop_shells[0]).unwrap().members {
            ShellMembers::Faceuses(list) => list.clone(),
            other => panic!("expected face-use shell, got {other:?}"),
        };
        assert_eq!(batch_fus, loop_fus);
        assert_eq!(
            b_batch.shell(batch_shells[0]).unwrap().faces,
            derived_shell_faces(&b_batch, batch_shells[0]).unwrap()
        );
    }

    #[test]
    fn collapse_closed_edge_rejects_open_edge() {
        use crate::error::topology::TopologyFailure;
        use crate::kernel::Kernel;
        use crate::math::Point3;
        use crate::primitive::api_primitives::create_box;
        use crate::topology::brep::p2::ArenaNotifyState;

        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        b.set_editing_enabled(true);
        let e = b.edge_list()[0];
        let mut state = ArenaNotifyState::new(&b);
        let mut env = state.env(None);
        let err = super::collapse_closed_edge(&mut k, &mut b, &mut env, e).unwrap_err();
        assert_eq!(
            err.topology_failure(),
            Some(&TopologyFailure::VertexNotOnEdge)
        );
    }

    /// Regression test for PR #39301 review: when an edge-use destruction observer returns
    /// `Cancelled`, `collapse_closed_edge` still removes the edge-use records and clears all of
    /// their attribute associations in `env.attributes`.
    #[test]
    fn collapse_closed_edge_clears_edgeuse_attributes_on_cancelled_destruction() {
        use crate::error::{EntityRef, Result as KernelResult, SolidError};
        use crate::geom::attribute::{
            ids, Attribute, AttributeHandlers, AttributeView, Behavior, ObjectKey, Placement,
        };
        use crate::kernel::Kernel;
        use crate::math::Point3;
        use crate::primitive::api_primitives::create_box;
        use crate::topology::brep::p2::ArenaNotifyState;
        use crate::topology::edge;
        use crate::topology::edgeuse::p1 as eu1;
        use crate::topology::loopuse::notify_ref;
        use crate::topology::vertexuse;

        #[derive(Debug, Clone, PartialEq)]
        struct CancelEdgeuseDestruction;
        impl AttributeHandlers for CancelEdgeuseDestruction {
            fn destruction(
                &self,
                _view: &AttributeView<'_>,
                _deleted: ObjectKey,
            ) -> KernelResult<Vec<Placement>> {
                Err(SolidError::cancelled("test::cancel_edgeuse_destruction"))
            }
        }

        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        b.set_editing_enabled(true);
        let e = b.edge_list()[0];
        let edgeuses = edge::edgeuses(&b, e, None, None).unwrap();
        assert!(!edgeuses.is_empty());
        let (v0, v1) = edge::start_end_vertices(&b, e).unwrap();
        let (v0, v1) = (v0.unwrap(), v1.unwrap());
        assert_ne!(v0, v1);
        // Retarget every vertex use of `e` that points to `v1` onto `v0` so `e` is a closed
        // pinch edge sitting between distinct neighbors in every face loop.
        for &eu in &edgeuses {
            let vu = eu1::vertexuse(&b, eu).unwrap().unwrap();
            if vertexuse::vertex(&b, vu).unwrap() == Some(v1) {
                b.vertex_mut(v1).unwrap().vertexuses.retain(|&u| u != vu);
                b.vertex_mut(v0).unwrap().vertexuses.push(vu);
                b.vertexuse_mut(vu).unwrap().vertex = Some(v0);
            }
        }

        let mut state = ArenaNotifyState::new(&b);
        let attr = state
            .attributes
            .insert(Attribute::application(
                ids::USER_1,
                Behavior::Reference,
                CancelEdgeuseDestruction,
            ))
            .unwrap();
        let eu_keys: Vec<ObjectKey> = edgeuses
            .iter()
            .map(|&eu| notify_ref(EntityRef::Edgeuse(eu)).key)
            .collect();
        for &key in &eu_keys {
            state.attributes.add_attribute(key, attr).unwrap();
        }

        let err = {
            let mut env = state.env(None);
            super::collapse_closed_edge(&mut k, &mut b, &mut env, e)
        }
        .unwrap_err();
        assert!(err.is_cancelled(), "expected Cancelled, got {err:?}");
        assert!(b.edge(e).is_err());
        for (&eu, &key) in edgeuses.iter().zip(&eu_keys) {
            assert!(b.edgeuse(eu).is_err());
            assert!(
                state.attributes.find_attribute(key, ids::USER_1).is_none(),
                "edgeuse {eu:?} attribute association must be cleared on cancelled destruction"
            );
        }
    }
}
