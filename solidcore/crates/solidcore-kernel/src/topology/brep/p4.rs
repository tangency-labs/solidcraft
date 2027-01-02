//! `SmBrep` part 4: deleting edges and vertices from a B-rep (the Euler-style
//! topology surgery behind face merging and wire removal), stitching faces,
//! shrinking geometry to the used domains, and the B-rep destructor.
//!
//! Upstream: `source/SMLib/src/SmBrep.cpp`, `source/SMLib/inc/SmBrep.h`.
//!
//! | Rust                       | Upstream                      |
//! |----------------------------|-------------------------------|
//! | [`delete_edge`]            | `SmBrep::DeleteEdge`          |
//! | [`delete_vertex`]          | `SmBrep::DeleteVertex`        |
//! | [`stitch_faces`]           | `SmBrep::StitchFaces`         |
//! | [`StitchOutcome`]          | its `rlStitchedEdges` .. `rdMaxEdgeFaceTrimCurveGap` outputs |
//! | [`shrink_geometry`]        | `SmBrep::ShrinkGeometry`      |
//! | [`shrink_folded_faces`]    | (not upstream)                |
//! | [`destroy`]                | `SmBrep::~SmBrep`             |
//! | [`DeleteEnv`]              | the objects' addresses and `SmTopology` members the notifications use |
//!
//! Deviations:
//! - **Deletion.** Upstream `delete`s topology objects; the port removes their
//!   records from the B-rep arenas ([`Brep::remove_edge_record`] and siblings), so the
//!   ids of the other records stay valid. `SmOwningTopology::Remove` / `PostInsert` on
//!   an owner's list are the list edits of the arena model: the id leaves / joins the
//!   owner's `Vec` (`PostInsert` appends) and the member's back link is cleared / set.
//!   A `Remove` whose member is not owned by the owner is `SM_ERR` with nothing
//!   changed, as upstream; `DeleteEdge` and `DeleteVertex` ignore that status, as upstream.
//!   `m_p*ListHead->Remove` and the following `delete` are one record removal, which
//!   also takes the id off the B-rep's face, edge or vertex list
//!   ([`Brep::face_list`] and siblings, unit `topology.brep_p1`).
//! - **Shell lists.** A shell's `m_pList` / `m_tShellType` are
//!   [`crate::topology::Shell::members`] / `shell_type` (unit `topology.shell`); the
//!   direct member writes of `DeleteEdge` (`m_pList = ..; UpdateListSize()`, the list
//!   size is not a record) set them as upstream. A face use's `Remove` / `PostInsert`
//!   on a shell edit the face-use list (and the shell's face list with it); face uses
//!   with literal sibling links are relinked to the list order.
//! - **Surface identity.** Upstream compares `SmSurface*` pointers. As in
//!   [`crate::topology::edge`], a surface is named by the face holding it: two faces
//!   have the same surface when they are the same face (both with a surface).
//!   `pOptSurfaceToKeep` is the face whose surface is to be kept.
//! - **Null pointers.** Where upstream dereferences a null pointer or casts a list
//!   owner to the wrong kind (undefined behaviour), the port returns
//!   [`SolidError::InvalidInput`]; `NER` checks of the B-rep's own links are
//!   [`TopologyFailure::Defect`]s with the `SM_ERR_NULL_POINTER` status, as upstream (a
//!   missing link is the kernel's fault, not the caller's, so it gets no status-less
//!   [`SolidError::InvalidInput`] either way: the split between the two follows upstream's
//!   `NER` and its unchecked dereferences).
//! - **Surface swap.** `DeleteEdge` swaps the two faces' surfaces through
//!   `SmFace::SetSurface` (ported in `topology.face_p1`, which moves an owned
//!   `Surface`): the swap takes the surface out of the deleted face and hands the
//!   replaced one back.
//! - **Same-face loop merge (WR-21218).** Upstream `SmBrep::DeleteEdge` assumes
//!   `pLU != pLURad` implies `pFace != pFaceRad`; deleting a second internal seam of a
//!   single-face doubly-periodic body (whose first seam split the loop into two loops of
//!   that same face) sets `pDelF = pSurvF` and destroys the surviving face (#21218). When
//!   `face == face_rad`, `delete_manifold_edge` merges the two loops on that face
//!   (promoting the surviving loop to `OrientType::Same` and moving it to the head of both
//!   face uses' loop lists if the removed loop was outer) without notifying a face merge,
//!   swapping surfaces, or destroying the face.
//! - **`SmLockBrepBox`** is RAII upstream; `StitchFaces` holds `topology.brep_p1`'s
//!   [`LockBrepBox`] guard (unlocked on drop, on every path). Its lock
//!   (`SmBrep::LockBoundingBox`, unit `query.brep`) is not ported yet.
//! - **Collections.** `GetFaces` / `GetEdges` / `GetVertices` / `GetRegions` /
//!   `GetSurfaces` / `GetCurves` are `topology.brep_p1`'s; a surface (curve) is named
//!   by the face (edge) holding it (identity of the returned reference).
//! - **Notifications** go to the ported handlers (`SmEdge::Notify`,
//!   `SmVertex::Notify`, `SmFace::Notify`, `SmBrep::Notify`) with the caller's
//!   [`DeleteEnv`] and the kernel's context, and with upstream's data arguments (the
//!   B-rep is named by [`Brep::key`]); `SmFace::Notify` and `SmBrep::Notify` run without
//!   a cache (the trimmed-surface and B-rep spatial caches are not part of the arena
//!   model). `~SmBrep` has no caller state and notifies through call-local records.
//!   Their statuses are ignored upstream; [`SolidError::Unported`] propagates.
//! - **Destructor notifications.** Upstream's `delete` of a face, edge, edge use or
//!   shell runs its destructor, which notifies `SM_NO_DESTRUCTION` (`~SmFace`,
//!   `SmFace.cpp:94`; `~SmEdge`, `SmEdge.cpp:85`, which also sets and restores the
//!   context's boolean flag around it; `~SmEdgeuse`, `SmEdgeuse.cpp:76`; `~SmShell`,
//!   `SmShell.cpp:55`). `DeleteEdge` and `DeleteVertex` delete their edges, edge uses,
//!   merged-away faces and vertex shells with [`crate::topology::edge::destroy`],
//!   [`crate::topology::edgeuse::p2::destroy`], [`crate::topology::face::p3::destroy`]
//!   and [`crate::topology::shell::destroy`] (the notification, `~SmEdge`'s flag
//!   toggle and `~SmAObject`'s attribute cleanup). Records without a notifying
//!   destructor (face uses, loops, loop uses, vertices, vertex uses, regions) are
//!   removed without `ClearAttributes` (not modelled), and [`destroy`]'s whole-B-rep
//!   teardown removes its records without them.
//! - **`TBB`.** `ShrinkGeometry`'s `CreateUVTrimCurvesParallel` (`SM_USE_TBB`,
//!   `SmBrep.cpp:32253`) is not compiled in the reference build and not ported.
//! - **Loops.** A loop made by splitting a loop gets the split face as
//!   [`crate::topology::Loop::face`]; `Loop::edges` stays empty (the loop uses carry
//!   the topology).
//! - **Destructor.** [`destroy`] runs the destructor's observable work (editing
//!   enabled, the context's boolean flag set for the duration and restored, the
//!   notifications) and empties the arenas, regions included (`delete pR`), and clears
//!   the region list head and the infinite region (`m_pInfiniteRegion = NULL`); Rust
//!   drops the records themselves. A loop without a loop use is skipped where upstream
//!   dereferences `pL->m_pLU` (undefined behaviour only).
//!   The flag is restored on every return, including [`SolidError::Unported`].
//! - **Stitching.** `StitchFaces` builds the `SmStitch` (`heal.stitch_p1`) with its
//!   options and runs `SmStitch::DoStitching` (`heal.stitch_p2`) without the min-gap
//!   outputs; its edge counts (`ULONG`) are `u32` in [`StitchOutcome`] (a count past
//!   `u32::MAX` is [`SolidError::InvalidInput`]).
//! - **Bounds.** No recursion; every loop is bounded by a record list. The edge-use
//!   walks are those of the ported `CollectEdgeuses` (bounded there).

use crate::error::topology::TopologyFailure;
use crate::error::{
    ignore_status, ignored, EntityRef, Failure, Result, SolidError, SM_ERR_NULL_POINTER,
};
use crate::geom::a_object::BREP_TYPE;
use crate::geom::attribute::AttributeStore;
use crate::geom::context::{Context, MarkLock, ALL_MARKS};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::object::{NotifyOperation, ObjectRef};
use crate::geom::tol::{xsect_tol_3d_from_zones, zone_tol_3d, SmallTopoType, ZONE_TOL_3D};
use crate::heal::stitch::p1::{DefaultStitchCallback, Stitch, StitchCallback};
use crate::heal::stitch::p2::{ClosedGap, MinGapRequest};
use crate::heal::stitch::parted::JoinFirst;
use crate::kernel::Kernel;
use crate::math::{Point2, Vec3, EFF_ZERO, EFF_ZERO_PARAM};
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface::p1::SurfParamType;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::knots::Side;
use crate::query::face::p2 as query_face2;
use crate::surface::cone::Cone;
use crate::surface::surface::assert_valid::{
    fails_internal_pole_test, fails_net_fold_test, opposite_boundaries_coincide, surface_approx_tol,
};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::p1::{self as brep1, LockBrepBox};
use crate::topology::brep::p2::{self as brep2, NotifyArg};
use crate::topology::edge::{self, NotifyEnv};
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::edgeuse::p2 as eu2;
use crate::topology::edgeuse::p3 as eu3;
use crate::topology::face::p1 as face1;
use crate::topology::face::p2 as face2;
use crate::topology::face::p3 as face3;
use crate::topology::shell::{self, ShellMembers, ShellType};
use crate::topology::topology_traverser::{self, Entity, Marks};
use crate::topology::{
    loopuse, vertex, vertexuse, Brep, EdgeId, EdgeuseId, EdgeuseOwner, FaceId, FaceuseId, Loop,
    LoopId, Loopuse, LoopuseId, LoopuseStart, RegionId, Shell, ShellId, VertexId, VertexuseId,
    VertexuseOwner,
};

const OP_DELETE_EDGE: &str = "topology::brep::p4::delete_edge";
const OP_DELETE_VERTEX: &str = "topology::brep::p4::delete_vertex";
const OP_SHRINK: &str = "topology::brep::p4::shrink_geometry";
const OP_STITCH: &str = "topology::brep::p4::stitch_faces";
const OP_DESTROY: &str = "topology::brep::p4::destroy";

/// The caller's state the notifications of [`delete_edge`] and [`delete_vertex`]
/// go through (as [`NotifyEnv`], with the kernel's context).
pub struct DeleteEnv<'a> {
    /// The topology records (`SmTopology` members) of the notified objects.
    pub records: &'a mut crate::topology::topology::NotifyRecords,
    /// The attribute store.
    pub attributes: &'a mut AttributeStore,
    /// The identity each topology entity is notified under.
    pub key_of: &'a dyn Fn(EntityRef) -> ObjectRef,
    /// The context the objects notify (`GetContext`); `None` for the kernel's.
    pub context: Option<&'a mut Context>,
}

impl<'a> DeleteEnv<'a> {
    /// The [`DeleteEnv`] over a [`NotifyEnv`]'s records, attributes and identities.
    pub fn from_notify(env: &'a mut NotifyEnv<'_>) -> Self {
        DeleteEnv {
            records: &mut *env.records,
            attributes: &mut *env.attributes,
            key_of: env.key_of,
            context: env.context.as_deref_mut(),
        }
    }
}

impl core::fmt::Debug for DeleteEnv<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("DeleteEnv")
            .field("records", &self.records.len())
            .finish_non_exhaustive()
    }
}

/// Runs `f` with a [`DeleteEnv`] on topology records and an attribute store local to
/// the call, and entities notified under their type code and arena index (as
/// [`loopuse::face_notify_edit`] does): the environment of a caller that holds no
/// notification state (the B-rep keeps no attributes for its records; upstream on
/// objects without attributes).
pub fn with_local_env<T>(f: impl FnOnce(&mut DeleteEnv<'_>) -> Result<T>) -> Result<T> {
    let mut records = crate::topology::topology::NotifyRecords::new();
    let mut attributes = AttributeStore::default();
    let mut env = DeleteEnv {
        records: &mut records,
        attributes: &mut attributes,
        key_of: &loopuse::notify_ref,
        context: None,
    };
    f(&mut env)
}

// ---- notifications and face queries ---------------------------------------------------------

/// The B-rep's own identity (`this`) as a notification argument ([`Brep::key`]).
fn brep_ref(b: &Brep) -> ObjectRef {
    ObjectRef {
        type_code: BREP_TYPE,
        key: b.key(),
    }
}

/// `SmBrep::Notify(op, data1, data2, data3)` (unit `topology.brep_p2`,
/// [`brep2::notify`]) with upstream's data arguments, the caller's records, attributes
/// and identities and the kernel's context. The B-rep's spatial cache is not part of
/// the arena model (`None`: the B-rep has none, as for [`loopuse`]'s notifications).
fn brep_notify(
    k: &mut Kernel,
    b: &Brep,
    env: &mut DeleteEnv<'_>,
    operation: NotifyOperation,
    data: [Option<NotifyArg>; 3],
) -> Result<()> {
    brep_notify_with_identity(k, b, env, operation, data, None)
}

fn brep_notify_with_identity(
    k: &mut Kernel,
    b: &Brep,
    env: &mut DeleteEnv<'_>,
    operation: NotifyOperation,
    data: [Option<NotifyArg>; 3],
    body: Option<ObjectRef>,
) -> Result<()> {
    let key_of = env.key_of;
    let mut n = NotifyEnv {
        records: env.records,
        attributes: env.attributes,
        context: Some(env.context.as_deref_mut().unwrap_or(&mut k.context)),
        key_of,
    };
    match body {
        Some(body) => brep2::notify_with_body_identity(b, &mut n, None, operation, data, body),
        None => brep2::notify(b, &mut n, None, operation, data),
    }
}

/// The B-rep as a notification argument (`this`).
fn brep_arg(b: &Brep) -> NotifyArg {
    NotifyArg::Object(brep_ref(b))
}

fn brep_arg_with_identity(b: &Brep, body: Option<ObjectRef>) -> NotifyArg {
    NotifyArg::Object(body.unwrap_or_else(|| brep_ref(b)))
}

/// `pFace->Notify(op, pFace, this, NULL)`: [`face3::notify`] with the caller's records,
/// attributes and identities and the kernel's context. The trimmed-surface cache is
/// not part of the arena model (`None`, as in [`crate::topology::loopuse`]).
fn face_notify(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut DeleteEnv<'_>,
    f: FaceId,
    operation: NotifyOperation,
    body: Option<ObjectRef>,
) -> Result<()> {
    let key_of = env.key_of;
    let data = [
        Some(key_of(EntityRef::Face(f))),
        Some(body.unwrap_or_else(|| brep_ref(b))),
        None,
    ];
    let mut n = NotifyEnv {
        records: env.records,
        attributes: env.attributes,
        context: Some(env.context.as_deref_mut().unwrap_or(&mut k.context)),
        key_of,
    };
    face3::notify(b, f, &mut n, None, operation, data)
}

fn remove_uv_trim_curves(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut DeleteEnv<'_>,
    face: FaceId,
    body: Option<ObjectRef>,
) -> Result<()> {
    if body.is_none() {
        return face1::remove_uv_trim_curves(b, face);
    }
    let mut notify = NotifyEnv {
        records: env.records,
        attributes: env.attributes,
        key_of: env.key_of,
        context: Some(env.context.as_deref_mut().unwrap_or(&mut k.context)),
    };
    face1::remove_uv_trim_curves_with_notifications(b, face, &mut notify)
}

/// `SmFace::ComputeLoopOrientation(pLoop, eOrient)` (default `pUVBounds = NULL`,
/// `bDo3dLoopComputation = FALSE`). A null loop is dereferenced upstream.
fn face_compute_loop_orientation(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    l: Option<LoopId>,
) -> Result<OrientType> {
    let l = deref(l, OP_DELETE_EDGE)?;
    face3::compute_loop_orientation(k, b, f, l, None, false)
}

/// `SmFace::GetVertices(vertices)` (default `bTgtLoopsOnly = FALSE`, no target loops).
fn face_vertices(b: &Brep, f: FaceId) -> Result<Vec<VertexId>> {
    query_face2::face_vertices(b, f, false, None)
}

/// `SmFace::GetEdges(edges)` (default arguments).
fn face_edges(b: &Brep, f: FaceId) -> Result<Vec<EdgeId>> {
    topology_traverser::face_edges(b, f)
}

// ---- shell and region lists (topology.shell) -----------------------------------------------

/// `SmShell::GetRegion`.
fn shell_region(b: &Brep, s: ShellId) -> Result<Option<RegionId>> {
    shell::shell_region(b, s)
}

/// `SmShell::IsWireShell`.
fn shell_is_wire_shell(b: &Brep, s: ShellId) -> Result<bool> {
    Ok(b.shell(s)?.is_wire_shell())
}

/// A shell's list head (`m_pList`): its first face use, its edge use or its vertex
/// use; `None` for a `NULL` head.
fn shell_head(b: &Brep, s: ShellId) -> Result<Option<EntityRef>> {
    Ok(match &b.shell(s)?.members {
        ShellMembers::Empty => None,
        ShellMembers::Faceuses(list) => list.first().copied().map(EntityRef::Faceuse),
        ShellMembers::Edgeuse(eu) => Some(EntityRef::Edgeuse(*eu)),
        ShellMembers::Vertexuse(vu) => Some(EntityRef::Vertexuse(*vu)),
    })
}

/// `pShell->m_pList = head; pShell->UpdateListSize()` (the list size is not a record
/// of the arena model), then `pShell->m_tShellType = ty` when given.
fn set_shell_head(
    b: &mut Brep,
    s: ShellId,
    head: ShellMembers,
    ty: Option<ShellType>,
) -> Result<()> {
    let shell = b.shell_mut(s)?;
    shell.members = head;
    if let Some(ty) = ty {
        shell.shell_type = ty;
    }
    Ok(())
}

/// A vertex-use list head (`NULL` for `None`).
fn vu_head(vu: Option<VertexuseId>) -> ShellMembers {
    vu.map_or(ShellMembers::Empty, ShellMembers::Vertexuse)
}

/// An edge-use list head (`NULL` for `None`).
fn eu_head(eu: Option<EdgeuseId>) -> ShellMembers {
    eu.map_or(ShellMembers::Empty, ShellMembers::Edgeuse)
}

/// `pRegion->PostInsert(pShell)` with `pRegion = pOldShell->GetRegion()` (dereferenced
/// unchecked upstream): the shell joins the end of the region's shell list.
fn region_post_insert(b: &mut Brep, r: Option<RegionId>, s: ShellId) -> Result<()> {
    let r = deref(r, OP_DELETE_EDGE)?;
    b.region_mut(r)?.shells.push(s);
    b.shell_mut(s)?.region = Some(r);
    Ok(())
}

/// `SmRegion::GetShells(shells)` (no filter).
fn region_shells(b: &Brep, r: RegionId) -> Result<Vec<ShellId>> {
    b.region(r)?.get_shells(None, |_, _| Ok(true))
}

/// Face uses with literal sibling links (`Faceuse::sibling_links`) keep them in step
/// with the shell's face-use list after a `Remove` / `PostInsert` (upstream relinks
/// the neighbours); lists whose members derive their links from the list are left so.
fn sync_faceuse_links(b: &mut Brep, s: ShellId) -> Result<()> {
    let sh = b.shell(s)?;
    if !sh.is_faceuse_shell() {
        return Ok(());
    }
    let literal = match &sh.members {
        ShellMembers::Empty => return Ok(()),
        ShellMembers::Faceuses(ids) => {
            let mut lit = false;
            for &fu in ids {
                lit |= b.faceuse(fu)?.sibling_links.is_some();
            }
            lit
        }
        _ => {
            let _ = sh.get_faceuses()?;
            return Ok(());
        }
    };
    if !literal {
        return Ok(());
    }
    let members = b.shell(s)?.get_faceuses()?;
    let mut previous = members.last().copied();
    for (&member, &next) in members.iter().zip(members.iter().cycle().skip(1)) {
        b.faceuse_mut(member)?.sibling_links = Some((Some(next), previous));
        previous = Some(member);
    }
    Ok(())
}

/// `SmOwningTopology::PostInsert` of a face use at the end of a shell's list (the
/// arena model's face list of the shell follows).
#[cfg(test)]
fn shell_post_insert_faceuse(b: &mut Brep, s: ShellId, fu: FaceuseId) -> Result<()> {
    let members = &mut b.shell_mut(s)?.members;
    match members {
        ShellMembers::Empty => *members = ShellMembers::Faceuses(vec![fu]),
        ShellMembers::Faceuses(list) => list.push(fu),
        // upstream would splice the face use into the edge-use / vertex-use ring
        _ => {
            return Err(SolidError::invalid_input(
                OP_DELETE_EDGE,
                "face use inserted into a wire or vertex shell list",
            ))
        }
    }
    let face = b.faceuse(fu)?.face;
    b.faceuse_mut(fu)?.shell = Some(s);
    if let Some(f) = face {
        b.shell_mut(s)?.faces.push(f);
    }
    sync_faceuse_links(b, s)
}

// ---- B-rep collections (topology.brep_p1) --------------------------------------------------

/// `SmBrep::GetSurfaces(surfaces)` (no filter): each surface named by the face holding
/// it (the faces whose surface is owned by the face, in face order).
fn brep_get_surfaces(b: &Brep) -> Result<Vec<FaceId>> {
    let surfaces = brep1::surfaces(b, None)?;
    let faces = brep1::faces(b, None)?;
    let mut out = Vec::new();
    for s in surfaces {
        for &f in &faces {
            if b.face(f)?
                .surface
                .as_ref()
                .is_some_and(|x| core::ptr::eq(x, s))
            {
                out.push(f);
                break;
            }
        }
    }
    Ok(out)
}

/// `SmBrep::GetCurves(curves)` (no filter): each curve named by the edge holding it
/// (the edges whose curve is owned by the edge, in edge order).
fn brep_get_curves(b: &Brep) -> Result<Vec<EdgeId>> {
    let curves = brep1::curves(b, None)?;
    let edges = brep1::edges(b, None)?;
    let mut out = Vec::new();
    for c in curves {
        for &e in &edges {
            if b.edge(e)?
                .curve
                .as_ref()
                .is_some_and(|x| core::ptr::eq(x, c))
            {
                out.push(e);
                break;
            }
        }
    }
    Ok(out)
}

/// `SmBrep::UnLockBoundingBox` (unit `query.brep`).
fn unlock_bounding_box(b: &mut Brep) {
    crate::query::brep::unlock_bounding_box(b);
}

// ---- helpers -------------------------------------------------------------------------------

/// `SmFace::CalculateUVDomainFromUVTrimCurves(domain)` with upstream's defaults
/// (`bLimitDomain = TRUE`, no loop gap outputs): the domain it returns.
fn face_calculate_uv_domain(k: &Kernel, b: &mut Brep, f: FaceId) -> Result<Extent2d> {
    face1::calculate_uv_domain_from_uv_trim_curves(k, b, f, true, false, false).map(|o| o.domain)
}

/// `SmFace::RemoveLoop(pLoop)`. Upstream notifies the face (`SmFace`'s own
/// `Notify(SM_NO_PRE_EDIT, this, SM_NO_GET_BREP(this), NULL)`, as in
/// [`face1::remove_loop`]) and then dereferences the loop, so a null loop is the
/// null-dereference error after the notification.
fn face_remove_loop(b: &mut Brep, f: FaceId, l: Option<LoopId>) -> Result<()> {
    if let Some(l) = l {
        return face1::remove_loop(b, f, l);
    }
    ignore_status(loopuse::face_notify_edit(b, f, NotifyOperation::PreEdit))?;
    Err(SolidError::invalid_input(
        OP_DELETE_EDGE,
        "null pointer dereference",
    ))
}

/// The surface swap of `DeleteEdge`:
/// `pSurvOwner = pSurvF->GetSurface()->GetFace(); ..; pSurfTmp = pSurvF->GetSurface();
/// pSurvF->SetSurface(pDelF->GetSurface()); pDelF->SetSurface(pSurfTmp);`.
///
/// Upstream dereferences both faces' surfaces (`SmBrep.cpp:6050-6051`) before either
/// `SetSurface`, so a survivor without a surface is the null-dereference error with
/// nothing changed. (The deleted face holds the surface to keep.) Surfaces are owned
/// values here, so the swap takes the surface out of `del_f`, gives it to `surv_f`
/// (`SetSurface` hands back the one it replaces, without deleting it) and gives that
/// one to `del_f`. `SetSurface` is `void` upstream; the only failure the port can
/// raise is [`SolidError::Unported`] from its notification.
fn swap_face_surfaces(
    k: &Kernel,
    b: &mut Brep,
    key_of: &dyn Fn(EntityRef) -> ObjectRef,
    surv_f: FaceId,
    del_f: FaceId,
) -> Result<()> {
    // pSurvF->GetSurface()->GetFace(), pDelF->GetSurface()->GetFace()
    deref(b.face(surv_f)?.surface.as_ref(), OP_DELETE_EDGE)?;
    let del_surface = deref(b.face_mut(del_f)?.surface.take(), OP_DELETE_EDGE)?;
    let surv_this = key_of(EntityRef::Face(surv_f));
    let surv_old = face1::set_surface(k, b, surv_f, surv_this, del_surface, false)?;
    // the survivor's surface was checked above
    let surv_old = deref(surv_old, OP_DELETE_EDGE)?;
    let del_this = key_of(EntityRef::Face(del_f));
    face1::set_surface(k, b, del_f, del_this, surv_old, false)?;
    Ok(())
}

/// A pointer upstream dereferences without a check.
fn deref<T>(o: Option<T>, op: &'static str) -> Result<T> {
    o.ok_or_else(|| SolidError::invalid_input(op, "null pointer dereference"))
}

/// `NER(p)` on a link of the B-rep's own: a defect ([`TopologyFailure::Defect`]), `why`
/// saying which link is missing, with the status `SM_ERR_NULL_POINTER` of the `NER` it
/// replaces.
#[track_caller]
fn broken_link<T>(o: Option<T>, op: &'static str, why: &'static str) -> Result<T> {
    match o {
        Some(v) => Ok(v),
        None => Err(Failure::new(op, TopologyFailure::Defect { why })
            .with_status(SM_ERR_NULL_POINTER)
            .into_error()),
    }
}

/// A defect ([`TopologyFailure::Defect`]) with the status `SM_ERR` of the `SER` it
/// replaces.
#[track_caller]
fn defect(op: &'static str, why: &'static str) -> SolidError {
    Failure::new(op, TopologyFailure::Defect { why }).into_error()
}

/// Why an edge use of a lamina or manifold edge has no loop use.
const EU_NO_LU: &str = "an edge use of a lamina or manifold edge has no loop use, though the \
                        kernel makes every such edge use in a loop use";
/// Why a loop use has no face use.
const LU_NO_FU: &str =
    "a loop use has no face use, though the kernel makes every loop use in a face use";
/// Why a face use has no face.
const FU_NO_FACE: &str =
    "a face use has no face, though the kernel makes every face use for its face";
/// Why an edge use has no vertex use.
const EU_NO_VU: &str = "an edge use has no vertex use, though the kernel makes every edge use \
                        with the vertex use at its start";
/// Why a vertex use has no vertex.
const VU_NO_V: &str =
    "a vertex use has no vertex, though the kernel makes every vertex use on its vertex";
/// Why an edge use [`eu1::face`] has just walked to its face has no loop use.
const EU_NO_LU_WALKED: &str = "an edge use has no loop use, though eu1::face has just walked \
                               from it to its face";
/// Why a loop use [`eu1::face`] has just walked through has no face use.
const LU_NO_FU_WALKED: &str = "a loop use has no face use, though eu1::face has just walked \
                               through it to its face";
/// Why a face use [`eu1::face`] has just walked to has no face.
const FU_NO_FACE_WALKED: &str =
    "a face use has no face, though eu1::face has just walked through it to its face";
/// Why a wire edge's edge use has no shell.
const EU_NO_SHELL: &str = "a wire edge's edge use has no shell, though the kernel makes every \
                           edge use of a wire edge in a shell";

/// The surface of face `f`, named by the face (see the module docs).
fn surface_of(b: &Brep, f: FaceId) -> Result<Option<FaceId>> {
    Ok(b.face(f)?.surface.is_some().then_some(f))
}

/// Bit-exact float equality (normalizing `-0.0` to `+0.0`, rejecting `NaN`).
fn f64_identical(a: f64, b: f64) -> bool {
    a.is_finite() && b.is_finite() && (a + 0.0).to_bits() == (b + 0.0).to_bits()
}

fn vec3_identical(a: Vec3, b: Vec3) -> bool {
    f64_identical(a.x, b.x) && f64_identical(a.y, b.y) && f64_identical(a.z, b.z)
}

fn vec2_identical(a: crate::math::Vec2, b: crate::math::Vec2) -> bool {
    f64_identical(a.x, b.x) && f64_identical(a.y, b.y)
}

fn extent2d_identical(a: &Extent2d, b: &Extent2d) -> bool {
    f64_identical(a.u_interval().min(), b.u_interval().min())
        && f64_identical(a.u_interval().max(), b.u_interval().max())
        && f64_identical(a.v_interval().min(), b.v_interval().min())
        && f64_identical(a.v_interval().max(), b.v_interval().max())
}

fn axis2_identical(
    a: &crate::geom::axis2_placement::Axis2Placement,
    b: &crate::geom::axis2_placement::Axis2Placement,
) -> bool {
    vec3_identical(a.origin(), b.origin())
        && vec3_identical(a.x_axis(), b.x_axis())
        && vec3_identical(a.y_axis(), b.y_axis())
        && vec3_identical(a.z_axis(), b.z_axis())
}

/// Bit-exact equality of two NURB surfaces (degrees, sizes, knot vectors, and every control point).
fn nurb_surfaces_identical(
    a: &crate::nurbs::srf_basic::Surface,
    b: &crate::nurbs::srf_basic::Surface,
) -> bool {
    if a.degrees() != b.degrees() || a.array_sizes() != b.array_sizes() {
        return false;
    }
    let (au, bu) = (a.u_knots(), b.u_knots());
    let (av, bv) = (a.v_knots(), b.v_knots());
    if au.len() != bu.len()
        || av.len() != bv.len()
        || !au.iter().zip(bu).all(|(&x, &y)| f64_identical(x, y))
        || !av.iter().zip(bv).all(|(&x, &y)| f64_identical(x, y))
    {
        return false;
    }
    for (ra, rb) in a.rows().zip(b.rows()) {
        if ra.len() != rb.len() {
            return false;
        }
        for (pa, pb) in ra.iter().zip(rb) {
            if !(f64_identical(pa.x, pb.x)
                && f64_identical(pa.y, pb.y)
                && f64_identical(pa.z, pb.z)
                && f64_identical(pa.w, pb.w))
            {
                return false;
            }
        }
    }
    true
}

fn bspline_surfaces_identical(
    a: &crate::nurbs::b_spline_surface::BSplineSurface,
    b: &crate::nurbs::b_spline_surface::BSplineSurface,
) -> bool {
    match (a.gw_nurb(), b.gw_nurb()) {
        (Some(na), Some(nb)) => nurb_surfaces_identical(na, nb),
        _ => false,
    }
}

fn optional_bspline_identical(
    a: &crate::nurbs::b_spline_surface::BSplineSurface,
    b: &crate::nurbs::b_spline_surface::BSplineSurface,
) -> bool {
    match (a.gw_nurb(), b.gw_nurb()) {
        (None, None) => true,
        (Some(na), Some(nb)) => nurb_surfaces_identical(na, nb),
        _ => false,
    }
}

/// Not upstream (tangency-labs/solidcraft#37090): whether two distinct faces hold the
/// exact same surface parameterisation (e.g. two pieces cloned from one split face, where
/// upstream's `pDelF->GetSurface() == pSurvF->GetSurface()` held by pointer identity).
/// Uses bit-exact defining-data comparison (zero tolerance, zero point sampling), plus equal
/// natural UV domains and containment of `del_dom` inside `surv_nat`.
fn faces_share_parameterization(
    k: &Kernel,
    b: &Brep,
    del_f: FaceId,
    surv_f: FaceId,
    del_dom: &Extent2d,
) -> Result<bool> {
    use crate::surface::surface::SurfaceKind;

    let (Some(del_s), Some(surv_s)) = (
        b.face(del_f)?.surface.as_ref(),
        b.face(surv_f)?.surface.as_ref(),
    ) else {
        return Ok(false);
    };
    if core::mem::discriminant(del_s.kind()) != core::mem::discriminant(surv_s.kind()) {
        return Ok(false);
    }
    let del_nat = del_s.natural_uv_domain_with_nurb(k)?;
    let surv_nat = surv_s.natural_uv_domain_with_nurb(k)?;
    if !extent2d_identical(&del_nat, &surv_nat) {
        return Ok(false);
    }
    let u = del_dom.u_interval();
    let v = del_dom.v_interval();
    if !(u.min().is_finite() && u.max().is_finite() && v.min().is_finite() && v.max().is_finite())
        || u.min() > u.max()
        || v.min() > v.max()
    {
        return Ok(false);
    }
    let nu = surv_nat.u_interval();
    let nv = surv_nat.v_interval();
    if u.min() < nu.min() - EFF_ZERO_PARAM
        || u.max() > nu.max() + EFF_ZERO_PARAM
        || v.min() < nv.min() - EFF_ZERO_PARAM
        || v.max() > nv.max() + EFF_ZERO_PARAM
    {
        return Ok(false);
    }
    match (del_s.kind(), surv_s.kind()) {
        (SurfaceKind::Plane(a), SurfaceKind::Plane(b)) => {
            Ok(axis2_identical(a.position(), b.position())
                && extent2d_identical(&a.step_uv_domain(), &b.step_uv_domain())
                && vec2_identical(a.uv_scale(), b.uv_scale())
                && bspline_surfaces_identical(&a.base_for_query(), &b.base_for_query()))
        }
        (SurfaceKind::Cone(a), SurfaceKind::Cone(b)) => Ok(a.type_code() == b.type_code()
            && f64_identical(a.base_radius, b.base_radius)
            && f64_identical(a.semi_angle_deg, b.semi_angle_deg)
            && a.inside_out == b.inside_out
            && axis2_identical(&a.rev().position, &b.rev().position)
            && extent2d_identical(&a.rev().anal_uv_domain, &b.rev().anal_uv_domain)
            && a.rev().swap_uv == b.rev().swap_uv
            && optional_bspline_identical(&a.rev().base, &b.rev().base)),
        (SurfaceKind::Sphere(a), SurfaceKind::Sphere(b)) => Ok(f64_identical(a.radius, b.radius)
            && a.inside_out == b.inside_out
            && axis2_identical(&a.base().position, &b.base().position)
            && extent2d_identical(&a.base().anal_uv_domain, &b.base().anal_uv_domain)
            && a.base().swap_uv == b.base().swap_uv
            && optional_bspline_identical(&a.base().base, &b.base().base)),
        (SurfaceKind::Torus(a), SurfaceKind::Torus(b)) => {
            Ok(f64_identical(a.major_radius, b.major_radius)
                && f64_identical(a.minor_radius, b.minor_radius)
                && a.inside_out == b.inside_out
                && axis2_identical(&a.base().position, &b.base().position)
                && extent2d_identical(&a.base().anal_uv_domain, &b.base().anal_uv_domain)
                && a.base().swap_uv == b.base().swap_uv
                && optional_bspline_identical(&a.base().base, &b.base().base))
        }
        (SurfaceKind::BSpline(a), SurfaceKind::BSpline(b)) => Ok(bspline_surfaces_identical(a, b)),
        (SurfaceKind::BallPatch(a), SurfaceKind::BallPatch(b)) => {
            Ok(bspline_surfaces_identical(a.net(), b.net())
                && vec3_identical(a.centre(), b.centre())
                && f64_identical(a.radius(), b.radius()))
        }
        // Other surface kinds (including ProceduralBlend, whose definition comparison uses
        // tolerance-based `approx_eq`) conservatively decline UV-domain union.
        _ => Ok(false),
    }
}

fn set_ccw(b: &mut Brep, eu: EdgeuseId, to: Option<EdgeuseId>) -> Result<()> {
    b.edgeuse_mut(eu)?.ccw = to;
    Ok(())
}

fn set_cw(b: &mut Brep, eu: EdgeuseId, to: Option<EdgeuseId>) -> Result<()> {
    b.edgeuse_mut(eu)?.cw = to;
    Ok(())
}

fn ccw(b: &Brep, eu: EdgeuseId) -> Result<Option<EdgeuseId>> {
    eu1::ccw_edgeuse(b, eu)
}

/// `x->m_pCCW = y; y->m_pCW = x` with `y` read now (`y` dereferenced).
fn link(b: &mut Brep, x: Option<EdgeuseId>, y: Option<EdgeuseId>, op: &'static str) -> Result<()> {
    let x = deref(x, op)?;
    set_ccw(b, x, y)?;
    let y = deref(y, op)?;
    set_cw(b, y, Some(x))
}

/// `SmOwningTopology::Remove` of an edge use from its edge's list.
fn edge_remove(b: &mut Brep, e: EdgeId, eu: EdgeuseId, op: &'static str) -> Result<()> {
    if b.edgeuse(eu)?.edge != Some(e) {
        return Err(defect(
            op,
            "the edge use to remove is not on the edge, though every caller (all in this file) \
             reached the edge use from that edge, directly or through its mate and radial links",
        ));
    }
    let list = &mut b.edge_mut(e)?.edgeuses;
    let Some(at) = list.iter().position(|&x| x == eu) else {
        return Err(defect(
            op,
            "the edge does not list an edge use linked to it, though the kernel lists every \
             edge use on the edge it links it to",
        ));
    };
    list.remove(at);
    b.edgeuse_mut(eu)?.edge = None;
    Ok(())
}

/// `SmOwningTopology::Remove` of a vertex use from its vertex's list.
fn vertex_remove(b: &mut Brep, v: VertexId, vu: VertexuseId, op: &'static str) -> Result<()> {
    if b.vertexuse(vu)?.vertex != Some(v) {
        return Err(defect(
            op,
            "the vertex use to remove is not on the vertex, though every caller (all in this \
             file) took it from that vertex's list or from an edge use whose links start it \
             there",
        ));
    }
    let list = &mut b.vertex_mut(v)?.vertexuses;
    let Some(at) = list.iter().position(|&x| x == vu) else {
        return Err(defect(
            op,
            "the vertex does not list a vertex use linked to it, though the kernel lists every \
             vertex use on the vertex it links it to",
        ));
    };
    list.remove(at);
    b.vertexuse_mut(vu)?.vertex = None;
    Ok(())
}

/// `SmOwningTopology::PostInsert` of a vertex use at the end of a vertex's list.
fn vertex_post_insert(b: &mut Brep, v: VertexId, vu: VertexuseId) -> Result<()> {
    b.vertex_mut(v)?.vertexuses.push(vu);
    b.vertexuse_mut(vu)?.vertex = Some(v);
    Ok(())
}

/// `SmOwningTopology::Remove` of a loop use from its face use's list.
fn faceuse_remove(b: &mut Brep, fu: FaceuseId, lu: LoopuseId, op: &'static str) -> Result<()> {
    if b.loopuse(lu)?.faceuse != Some(fu) {
        return Err(defect(
            op,
            "the loop use to remove is not on the face use, though every caller read the face \
             use off that loop use",
        ));
    }
    let list = &mut b.faceuse_mut(fu)?.loopuses;
    let Some(at) = list.iter().position(|&x| x == lu) else {
        return Err(defect(
            op,
            "the face use does not list a loop use linked to it, though the kernel lists every \
             loop use on the face use it links it to",
        ));
    };
    list.remove(at);
    b.loopuse_mut(lu)?.faceuse = None;
    Ok(())
}

/// `SmOwningTopology::PostInsert` of a loop use at the end of a face use's list.
fn faceuse_post_insert(b: &mut Brep, fu: FaceuseId, lu: LoopuseId) -> Result<()> {
    b.faceuse_mut(fu)?.loopuses.push(lu);
    b.loopuse_mut(lu)?.faceuse = Some(fu);
    Ok(())
}

/// Moves `lu` to index 0 of its face use's `loopuses` list so the promoted outer loop
/// stays head of the face's loop list (validity-and-tolerances.md: outer loop first).
fn move_loopuse_to_front(b: &mut Brep, lu: LoopuseId, op: &'static str) -> Result<()> {
    let fu = deref(loopuse::faceuse(b, lu)?, op)?;
    let list = &mut b.faceuse_mut(fu)?.loopuses;
    if !list.contains(&lu) {
        return Err(defect(
            op,
            "the loop use is not on its face use's list, though the kernel lists every loop use \
             on the face use it links it to",
        ));
    }
    let mut reordered = Vec::new();
    reordered.push(lu);
    reordered.extend(list.iter().copied().filter(|&x| x != lu));
    *list = reordered;
    Ok(())
}

/// `SmOwningTopology::Remove` of a face use from its shell's list (`m_pList`; the head
/// moves to the next member when it is removed, the list empties to `NULL`). The arena
/// model's face list of the shell follows. `SM_ERR` with nothing changed when the face
/// use is not on the shell's list, as upstream.
fn shell_remove_faceuse(b: &mut Brep, s: ShellId, fu: FaceuseId, op: &'static str) -> Result<()> {
    if b.faceuse(fu)?.shell != Some(s) {
        return Err(defect(
            op,
            "the face use to remove is not on the shell, though every caller read the shell off \
             the face use or found the face use walking that shell",
        ));
    }
    let members = &mut b.shell_mut(s)?.members;
    let ShellMembers::Faceuses(list) = members else {
        // no sibling links on a list of another kind (`m_pNext == NULL`)
        return Err(defect(
            op,
            "the face use's shell holds no face uses, though a shell a face use is put in is a \
             face-use shell",
        ));
    };
    let Some(at) = list.iter().position(|&x| x == fu) else {
        return Err(defect(
            op,
            "the shell does not list a face use linked to it, though the kernel lists every face \
             use on the shell it links it to",
        ));
    };
    list.remove(at);
    if list.is_empty() {
        *members = ShellMembers::Empty;
    }
    let face = b.faceuse(fu)?.face;
    {
        let r = b.faceuse_mut(fu)?;
        r.shell = None;
        r.sibling_links = None;
    }
    if let Some(f) = face {
        b.shell_mut(s)?.faces.retain(|&x| x != f);
    }
    sync_faceuse_links(b, s)
}

/// A vertex use becomes the vertex use of loop use `lu` (`m_tVertexuseType`,
/// `m_pSorLUorEU`) and `lu` a vertex loop use of it (`m_tLoopuseType`, `m_pEUorVU`).
fn make_vertex_loop(b: &mut Brep, vu: VertexuseId, lu: LoopuseId) -> Result<()> {
    b.vertexuse_mut(vu)?.owner = VertexuseOwner::Loopuse(Some(lu));
    b.loopuse_mut(lu)?.start = LoopuseStart::Vertexuse(Some(vu));
    Ok(())
}

/// `SmVertex::Notify(SM_NO_PRE_EDIT, vertex, NULL, NULL)`.
fn notify_vertex(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut DeleteEnv<'_>,
    v: VertexId,
    body: Option<ObjectRef>,
) -> Result<()> {
    let key_of = env.key_of;
    let this = key_of(EntityRef::Vertex(v));
    vertex::notify(
        b,
        v,
        env.records,
        env.attributes,
        Some(if body.is_some() {
            env.context.as_deref_mut().unwrap_or(&mut k.context)
        } else {
            &mut k.context
        }),
        NotifyOperation::PreEdit,
        this,
        [Some(this), None, None],
        &|vu| key_of(EntityRef::Vertexuse(vu)),
    )
}

/// `SmEdge::Notify(SM_NO_PRE_EDIT, edge, NULL, NULL)`.
fn notify_edge(k: &mut Kernel, b: &mut Brep, env: &mut DeleteEnv<'_>, e: EdgeId) -> Result<()> {
    let key_of = env.key_of;
    let this = key_of(EntityRef::Edge(e));
    let mut n = NotifyEnv {
        records: env.records,
        attributes: env.attributes,
        context: Some(env.context.as_deref_mut().unwrap_or(&mut k.context)),
        key_of,
    };
    edge::notify(
        b,
        e,
        &mut n,
        NotifyOperation::PreEdit,
        [Some(this), None, None],
    )
}

/// `delete pEdge` ([`edge::destroy`]) under the deletion's notification records,
/// attributes and identities.
fn destroy_edge(k: &mut Kernel, b: &mut Brep, env: &mut DeleteEnv<'_>, e: EdgeId) -> Result<()> {
    let mut n = NotifyEnv {
        records: &mut *env.records,
        attributes: &mut *env.attributes,
        context: env.context.as_deref_mut(),
        key_of: env.key_of,
    };
    edge::destroy(k, b, e, &mut n)
}

/// `delete pFace` ([`face3::destroy`]) under the deletion's notification records,
/// attributes and identities.
fn destroy_face(k: &mut Kernel, b: &mut Brep, env: &mut DeleteEnv<'_>, f: FaceId) -> Result<()> {
    let mut n = NotifyEnv {
        records: &mut *env.records,
        attributes: &mut *env.attributes,
        context: env.context.as_deref_mut(),
        key_of: env.key_of,
    };
    face3::destroy(k, b, f, &mut n)
}

/// `delete pShell` ([`shell::destroy`]) under the deletion's notification records,
/// attributes and identities.
fn destroy_shell(k: &mut Kernel, b: &mut Brep, env: &mut DeleteEnv<'_>, s: ShellId) -> Result<()> {
    let mut n = NotifyEnv {
        records: &mut *env.records,
        attributes: &mut *env.attributes,
        context: env.context.as_deref_mut(),
        key_of: env.key_of,
    };
    shell::destroy(k, b, s, &mut n)
}

/// `delete pEU` ([`eu2::destroy`]) under the deletion's notification records,
/// attributes and identities.
fn delete_edgeuse(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut DeleteEnv<'_>,
    eu: EdgeuseId,
) -> Result<()> {
    let mut n = NotifyEnv {
        records: &mut *env.records,
        attributes: &mut *env.attributes,
        context: env.context.as_deref_mut(),
        key_of: env.key_of,
    };
    eu2::destroy(k, b, eu, &mut n)
}

// ---- DeleteEdge ----------------------------------------------------------------------------

/// `SmBrep::DeleteEdge`: deletes a wire, lamina or manifold edge. Deleting a manifold
/// edge between two faces merges them (the face of the loop use chosen below
/// survives; `surface_to_keep`, the face holding the surface to keep, can force the
/// survivor's surface), between two sides of one loop splits the loop; deleting a
/// lamina edge shortens its loop; deleting a wire edge may split its shell.
///
/// # Errors
///
/// `SM_ERR` with [`TopologyFailure::EditingDisabled`] when editing is not enabled,
/// [`TopologyFailure::EdgeNotDeletable`] when the edge is not wire, lamina or manifold,
/// [`TopologyFailure::LaminaEdgeIsStrut`] when a lamina edge is a strut, and
/// [`TopologyFailure::InnerLoopsOnBothSides`] when two inner loops would be merged (found
/// after the edge is deleted, as upstream: the B-rep is left edited); a
/// [`TopologyFailure::Defect`] where a link of the B-rep's own is missing (the null-pointer
/// status of upstream's `NER`) or wrong (`SM_ERR`); the statuses of `CollectEdgeuses` and
/// the other checked calls;
/// [`SolidError::InvalidInput`] where upstream dereferences null;
/// [`SolidError::Unported`] from the callees not ported yet (see the module docs).
pub fn delete_edge(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut DeleteEnv<'_>,
    e: EdgeId,
    surface_to_keep: Option<FaceId>,
) -> Result<()> {
    delete_edge_in(k, b, env, e, surface_to_keep, None)
}

/// [`delete_edge`] with the caller's issued body identity and retained traversal records.
///
/// # Errors
/// Those of [`delete_edge`]; completed edits and marks remain on failure.
pub fn delete_edge_with_body_identity(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut DeleteEnv<'_>,
    e: EdgeId,
    surface_to_keep: Option<FaceId>,
    body: ObjectRef,
) -> Result<()> {
    delete_edge_in(k, b, env, e, surface_to_keep, Some(body))
}

fn delete_edge_in(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut DeleteEnv<'_>,
    e: EdgeId,
    surface_to_keep: Option<FaceId>,
    body: Option<ObjectRef>,
) -> Result<()> {
    const OP: &str = OP_DELETE_EDGE;
    // check state - m_bEditingEnabled must be on
    if !b.editing_enabled() {
        return Err(SolidError::topology(OP, TopologyFailure::EditingDisabled));
    }

    // Only delete wire, lamina, or manifold edges in this method
    let is_manifold = edge::is_manifold(b, e)?;
    if !(edge::is_wire(b, e)? || is_manifold || edge::is_lamina(b, e)?) {
        return Err(SolidError::topology(OP, TopologyFailure::EdgeNotDeletable));
    }

    // prepare the public - notify the Brep it's about to be edited
    let this = brep_arg_with_identity(b, body);
    let edge_arg = NotifyArg::Entity(EntityRef::Edge(e));
    ignore_status(brep_notify_with_identity(
        k,
        b,
        env,
        NotifyOperation::PreEdit,
        [Some(this), None, None],
        body,
    ))?;
    ignore_status(notify_edge(k, b, env, e))?;
    ignore_status(brep_notify_with_identity(
        k,
        b,
        env,
        NotifyOperation::RmFromBrep,
        [Some(edge_arg), Some(this), None],
        body,
    ))?;

    // get radial/mate list starters
    let eu = deref(eu1::primary_edgeuse(b, e)?, OP)?;
    let eu_mate = deref(eu1::mate(b, eu)?, OP)?;

    if is_manifold {
        delete_manifold_edge(k, b, env, e, eu, eu_mate, surface_to_keep, body)
    } else if edge::is_lamina(b, e)? {
        delete_lamina_edge(k, b, env, e, eu, eu_mate, body)
    } else {
        delete_wire_edge(k, b, env, e, eu, eu_mate, body)
    }
}

/// The manifold branch of [`delete_edge`].
fn delete_manifold_edge(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut DeleteEnv<'_>,
    e: EdgeId,
    eu: EdgeuseId,
    eu_mate: EdgeuseId,
    surface_to_keep: Option<FaceId>,
    body: Option<ObjectRef>,
) -> Result<()> {
    const OP: &str = OP_DELETE_EDGE;
    // get Radial/Mate neighbor Edgeuses
    let eu_rad = deref(eu1::radial(b, eu)?, OP)?;
    let eu_rad_mate = deref(eu1::mate(b, eu_rad)?, OP)?;

    let mut flip_face = false;

    // Don't do the face flip check if same surface on both sides.
    let srf_face = deref(eu1::face(b, eu)?, OP)?;
    let srf_rad_face = deref(eu1::face(b, eu_rad)?, OP)?;
    let srf = surface_of(b, srf_face)?;
    let srf_rad = surface_of(b, srf_rad_face)?;
    if srf != srf_rad {
        let mut uv3 = Vec3::UNDEF; // sUV3d
        let norm1 = edgeuse_normal(k, b, eu, srf, &mut uv3, OP)?;
        let norm2 = edgeuse_normal(k, b, eu_rad, srf_rad, &mut uv3, OP)?;
        let dot = norm1.dot(norm2);
        if dot < 0.0 {
            flip_face = true;
        }
    }

    // get Primary, Mate, Radial, and RadialMate Loopuses
    let mut lu = broken_link(eu1::loopuse(b, eu)?, OP, EU_NO_LU_WALKED)?;
    let lu_mate = broken_link(eu1::loopuse(b, eu_mate)?, OP, EU_NO_LU)?;
    let lu_rad = broken_link(eu1::loopuse(b, eu_rad)?, OP, EU_NO_LU_WALKED)?;
    let mut lu_rad_mate = broken_link(eu1::loopuse(b, eu_rad_mate)?, OP, EU_NO_LU)?;

    // get primary faceuse and face
    let faceuse = broken_link(loopuse::faceuse(b, lu)?, OP, LU_NO_FU_WALKED)?;
    let face = broken_link(eu1::faceuse_face(b, faceuse)?, OP, FU_NO_FACE_WALKED)?;

    // get Radial face
    let fu_rad = deref(loopuse::faceuse(b, lu_rad)?, OP)?;
    let face_rad = broken_link(eu1::faceuse_face(b, fu_rad)?, OP, FU_NO_FACE_WALKED)?;

    // mark which side of face primaryEdgeuse is on
    let eu_on_primary_side = face2::upward_faceuse(b, face)? == Some(faceuse);

    // note when removed edge splits a loop or joins two loops of one face
    let split_loop = lu == lu_rad;
    let same_face = face == face_rad;

    // mark when face and radial face have same orientation
    let mut same_orientation_faces =
        eu1::faceuse_orientation(b, faceuse)? == eu1::faceuse_orientation(b, fu_rad)?;

    // Determine if either end of edge is a strut end
    let v_is_strut = eu1::is_strut(b, eu)?;
    let v_rad_is_strut = eu1::is_strut(b, eu_rad)?;

    let both_inner = loopuse::orientation(b, lu)? == OrientType::Opposite
        && loopuse::orientation(b, lu_rad)? == OrientType::Opposite;

    // determine when two loops are merged (and two distinct faces when !same_face)
    let merge_loops = !split_loop && !v_is_strut && !v_rad_is_strut && !both_inner;
    let merge_face = merge_loops && !same_face;

    // get edges connected to pEdge through loops
    let mut eu_cw = eu1::cw_edgeuse(b, eu)?;
    let mut eu_rad_cw = eu1::cw_edgeuse(b, eu_rad)?;
    let mut eu_mate_cw = eu1::cw_edgeuse(b, eu_mate)?;
    let mut eu_rad_mate_cw = eu1::cw_edgeuse(b, eu_rad_mate)?;

    let eu_single = ccw(b, eu)? == Some(eu);
    let eu_rad_single = ccw(b, eu_rad)? == Some(eu_rad);
    let single_closed_loop = lu != lu_rad && (eu_single || eu_rad_single);
    let single_closed_loop_isolated = lu != lu_rad && eu_single && eu_rad_single;

    // When merging loops/faces - pick the surviving and delete loop/face.
    let mut surv_lu = None;
    let mut del_lu = None;
    let mut surv_f = None;
    let mut del_f = None;
    if merge_loops {
        let swap_del_face = if loopuse::orientation(b, lu)? != loopuse::orientation(b, lu_rad)? {
            // one outer, one inner: choose inner loop to survive
            loopuse::orientation(b, lu)? == OrientType::Same
        } else if !same_face {
            if let Some(keep) = surface_to_keep {
                surface_of(b, face)? != Some(keep)
            } else {
                // Not upstream (tangency-labs/solidcraft#37090): when deleting the sole
                // edge of a degenerate 1-edge face adjacent to a multi-edge face without
                // a caller-specified surface, keep the multi-edge face's surface instead
                // of transferring its loops onto the degenerate face's surface.
                eu_single && !eu_rad_single && face2::loops(b, face, false, None)?.len() == 1
            }
        } else {
            false
        };
        let (s, d) = if swap_del_face {
            (lu_rad, lu)
        } else {
            (lu, lu_rad)
        };
        surv_lu = Some(s);
        del_lu = Some(d);
        let s_fu = deref(loopuse::faceuse(b, s)?, OP)?;
        surv_f = Some(broken_link(
            eu1::faceuse_face(b, s_fu)?,
            OP,
            FU_NO_FACE_WALKED,
        )?);
        let d_fu = deref(loopuse::faceuse(b, d)?, OP)?;
        del_f = eu1::faceuse_face(b, d_fu)?;
    }

    // notify the face and the radial face of the upcoming edit
    ignore_status(face_notify(k, b, env, face, NotifyOperation::PreEdit, body))?;
    if !same_face {
        ignore_status(face_notify(
            k,
            b,
            env,
            face_rad,
            NotifyOperation::PreEdit,
            body,
        ))?;
    }

    if merge_face {
        // inform the public about this upcoming merge in Brep
        let data = [
            surv_f.map(|f| NotifyArg::Entity(EntityRef::Face(f))),
            del_f.map(|f| NotifyArg::Entity(EntityRef::Face(f))),
            Some(brep_arg_with_identity(b, body)),
        ];
        ignore_status(brep_notify_with_identity(
            k,
            b,
            env,
            NotifyOperation::MergeInBrep,
            data,
            body,
        ))?;
    }

    // Remove parameter space curves from both faces if they do not have the same
    // underlying surface
    if !split_loop && surface_of(b, face)? != surface_of(b, face_rad)? {
        remove_uv_trim_curves(k, b, env, face, body)?;
        remove_uv_trim_curves(k, b, env, face_rad, body)?;
    }

    // When merging two faces - see if Face Surfaces need to be swapped
    if !split_loop && !both_inner && !same_face {
        if let Some(keep) = surface_to_keep {
            // UB-210: upstream reads pSurvF->GetSurface() here although pSurvF is set
            // only when merging faces; unreachable on well-formed topology (a strut end
            // implies a split loop), kept as a defensive null-dereference error.
            let sf = deref(surv_f, OP)?;
            if Some(keep) != surface_of(b, sf)? {
                let df = deref(del_f, OP)?;
                // when DelF owns the surface to keep
                if surface_of(b, df)? == Some(keep) {
                    // swap the surfaces between the faces
                    swap_face_surfaces(k, b, env.key_of, sf, df)?;
                    if flip_face {
                        face1::flip_face_orientation(b, sf)?;
                        // The surviving face is turned over: the deleted face's loops, moved
                        // onto it below, go to the face use on their side of the new
                        // orientation (#17596, #16133).
                        same_orientation_faces = !same_orientation_faces;
                    }
                }
                // else: WARN (asked to keep a surface not used by the faces)
            }
        }
    }

    if eu_rad_cw == Some(eu_rad) {
        let c = ccw(b, eu)?;
        link(b, eu_cw, c, OP)?;
        let c = ccw(b, eu_mate)?;
        link(b, eu_mate_cw, c, OP)?;
    } else if eu_cw == Some(eu) {
        let c = ccw(b, eu_rad)?;
        link(b, eu_rad_cw, c, OP)?;
        let c = ccw(b, eu_rad_mate)?;
        link(b, eu_rad_mate_cw, c, OP)?;
    } else {
        let c = ccw(b, eu_rad)?;
        link(b, eu_cw, c, OP)?;
        let c = ccw(b, eu)?;
        link(b, eu_rad_cw, c, OP)?;
        let c = ccw(b, eu_rad_mate)?;
        link(b, eu_mate_cw, c, OP)?;
        let c = ccw(b, eu_mate)?;
        link(b, eu_rad_mate_cw, c, OP)?;
    }

    if split_loop && !single_closed_loop {
        let new_l = b.add_loop_record(Loop {
            face,
            edges: Vec::new(),
            loopuse: None,
        })?;
        lu = b.add_loopuse_record(Loopuse::default())?;
        lu_rad_mate = b.add_loopuse_record(Loopuse::default())?;
        {
            let r = b.loopuse_mut(lu)?;
            r.loop_ = Some(new_l);
            r.mate = Some(lu_rad_mate);
        }
        {
            let r = b.loopuse_mut(lu_rad_mate)?;
            r.loop_ = Some(new_l);
            r.mate = Some(lu);
        }
        let (fu, fu_mate) = face2::faceuses(b, face)?;
        let fu = deref(fu, OP)?;
        let fu_mate = deref(fu_mate, OP)?;
        if eu_on_primary_side {
            b.loop_mut(new_l)?.loopuse = Some(lu);
            faceuse_post_insert(b, fu, lu)?;
            faceuse_post_insert(b, fu_mate, lu_rad_mate)?;
        } else {
            b.loop_mut(new_l)?.loopuse = Some(lu_rad_mate);
            faceuse_post_insert(b, fu_mate, lu)?;
            faceuse_post_insert(b, fu, lu_rad_mate)?;
        }
        b.loopuse_mut(lu)?.orientation = OrientType::Opposite;
        b.loopuse_mut(lu_rad_mate)?.orientation = OrientType::Opposite;
    }

    if v_is_strut || single_closed_loop_isolated {
        let vu = broken_link(eu1::vertexuse(b, eu)?, OP, EU_NO_VU)?;
        if single_closed_loop_isolated && loopuse::orientation(b, lu)? == OrientType::Same {
            make_vertex_loop(b, vu, lu_rad)?;
        } else {
            make_vertex_loop(b, vu, lu)?;
        }
        let vu_rad_mate = broken_link(eu1::vertexuse(b, eu_rad_mate)?, OP, EU_NO_VU)?;
        if single_closed_loop_isolated && loopuse::orientation(b, lu_rad_mate)? == OrientType::Same
        {
            make_vertex_loop(b, vu_rad_mate, lu_mate)?;
        } else {
            make_vertex_loop(b, vu_rad_mate, lu_rad_mate)?;
        }
    } else {
        // Normal case: need to remove vertexuses.
        let vu = broken_link(eu1::vertexuse(b, eu)?, OP, EU_NO_VU)?;
        let v = broken_link(vertexuse::vertex(b, vu)?, OP, VU_NO_V)?;
        vertex_remove(b, v, vu, OP)?;
        b.remove_vertexuse_record(vu)?;
        let vu_rad_mate = broken_link(eu1::vertexuse(b, eu_rad_mate)?, OP, EU_NO_VU)?;
        vertex_remove(b, v, vu_rad_mate, OP)?;
        b.remove_vertexuse_record(vu_rad_mate)?;
    }

    if v_rad_is_strut && !single_closed_loop_isolated {
        let vu_mate = broken_link(eu1::vertexuse(b, eu_mate)?, OP, EU_NO_VU)?;
        if v_is_strut {
            // Both are strut edges
            make_vertex_loop(b, vu_mate, lu_mate)?;
            let vu_rad = broken_link(eu1::vertexuse(b, eu_rad)?, OP, EU_NO_VU)?;
            make_vertex_loop(b, vu_rad, lu_rad)?;
        } else {
            make_vertex_loop(b, vu_mate, lu_rad_mate)?;
            let vu_rad = broken_link(eu1::vertexuse(b, eu_rad)?, OP, EU_NO_VU)?;
            make_vertex_loop(b, vu_rad, lu)?;
        }
    } else {
        // remove pMate Vertex vertex uses
        let vu_mate = broken_link(eu1::vertexuse(b, eu_mate)?, OP, EU_NO_VU)?;
        let v_mate = broken_link(vertexuse::vertex(b, vu_mate)?, OP, VU_NO_V)?;
        vertex_remove(b, v_mate, vu_mate, OP)?;
        b.remove_vertexuse_record(vu_mate)?;
        let vu_rad = broken_link(eu1::vertexuse(b, eu_rad)?, OP, EU_NO_VU)?;
        vertex_remove(b, v_mate, vu_rad, OP)?;
        b.remove_vertexuse_record(vu_rad)?;
    }

    for x in [eu, eu_mate, eu_rad, eu_rad_mate] {
        edge_remove(b, e, x, OP)?;
    }

    for (l, x) in [
        (lu, eu),
        (lu_mate, eu_mate),
        (lu_rad, eu_rad),
        (lu_rad_mate, eu_rad_mate),
    ] {
        if loopuse::is_edge_loopuse(b, l)?
            && loopuse::eu_or_vu(b, l)? == Some(EntityRef::Edgeuse(x))
        {
            let c = ccw(b, x)?;
            loopuse::set_edgeuse(b, l, c)?;
        }
    }

    if eu_cw == Some(eu) {
        eu_cw = None;
    }
    if eu_mate_cw == Some(eu_mate) {
        eu_mate_cw = None;
    }
    if eu_rad_cw == Some(eu_rad) {
        eu_rad_cw = None;
    }
    if eu_rad_mate_cw == Some(eu_rad_mate) {
        eu_rad_mate_cw = None;
    }

    for x in [eu, eu_mate, eu_rad, eu_rad_mate] {
        delete_edgeuse(k, b, env, x)?;
    }
    destroy_edge(k, b, env, e)?;

    if v_is_strut || v_rad_is_strut {
        if !v_is_strut {
            loopuse::collect_edgeuses(b, lu_mate, eu_rad_mate_cw)?;
            loopuse::collect_edgeuses(b, lu_rad, eu_cw)?;
        }
        if !v_rad_is_strut {
            loopuse::collect_edgeuses(b, lu_mate, eu_mate_cw)?;
            loopuse::collect_edgeuses(b, lu_rad, eu_rad_cw)?;
        }
        return Ok(());
    }

    if split_loop {
        // split a loop branch - not merging two faces
        loopuse::collect_edgeuses(b, lu, eu_cw)?;
        loopuse::collect_edgeuses(b, lu_mate, eu_mate_cw)?;
        loopuse::collect_edgeuses(b, lu_rad, eu_rad_cw)?;
        loopuse::collect_edgeuses(b, lu_rad_mate, eu_rad_mate_cw)?;

        if loopuse::orientation(b, lu_mate)? == OrientType::Same {
            let l = loopuse::loop_(b, lu_mate)?;
            let loop_orient = face_compute_loop_orientation(k, b, face, l)?;
            if loop_orient != OrientType::Same {
                loopuse::collect_edgeuses(b, lu, eu_rad_cw)?;
                loopuse::collect_edgeuses(b, lu_mate, eu_rad_mate_cw)?;
                loopuse::collect_edgeuses(b, lu_rad, eu_cw)?;
                loopuse::collect_edgeuses(b, lu_rad_mate, eu_mate_cw)?;
            }
        }
        return Ok(());
    }

    // Different loops on the two sides (radially) - merging two faces
    if both_inner {
        return Err(SolidError::topology(
            OP,
            TopologyFailure::InnerLoopsOnBothSides,
        ));
    }
    let surv_lu = deref(surv_lu, OP)?;
    let del_lu = deref(del_lu, OP)?;
    let surv_f = deref(surv_f, OP)?;
    let del_f = deref(del_f, OP)?;

    if !single_closed_loop_isolated {
        if eu_cw.is_some() {
            loopuse::collect_edgeuses(b, surv_lu, eu_cw)?;
        } else if eu_rad_cw.is_some() {
            loopuse::collect_edgeuses(b, surv_lu, eu_rad_cw)?;
        }
        let surv_lu_other = deref(loopuse::other_loopuse(b, surv_lu)?, OP)?;
        if eu_mate_cw.is_some() {
            loopuse::collect_edgeuses(b, surv_lu_other, eu_mate_cw)?;
        } else if eu_rad_mate_cw.is_some() {
            loopuse::collect_edgeuses(b, surv_lu_other, eu_rad_mate_cw)?;
        }
    }

    let del_lu_was_outer = loopuse::orientation(b, del_lu)? == OrientType::Same;
    let del_loop = loopuse::loop_(b, del_lu)?;
    let del_lu_mate = loopuse::other_loopuse(b, del_lu)?;

    face_remove_loop(b, del_f, del_loop)?;

    if !same_face {
        let del_dom = face2::uv_domain(b, del_f)?;
        if surface_of(b, del_f)? == surface_of(b, surv_f)?
            || faces_share_parameterization(k, b, del_f, surv_f, &del_dom)?
        {
            let uv_union = del_dom.union(&face2::uv_domain(b, surv_f)?);
            face2::set_uv_domain(b, surv_f, &uv_union)?;
        }
    }

    if let Some(l) = del_loop {
        b.remove_loop_record(l)?;
    }
    if let Some(l) = del_lu_mate {
        b.remove_loopuse_record(l)?;
    }
    b.remove_loopuse_record(del_lu)?;

    if same_face {
        // Merging two loops of one face keeps that face alive; preserve the outer
        // orientation and head position when the removed loop carried it.
        if del_lu_was_outer {
            let surv_lu_other = deref(loopuse::other_loopuse(b, surv_lu)?, OP)?;
            b.loopuse_mut(surv_lu)?.orientation = OrientType::Same;
            b.loopuse_mut(surv_lu_other)?.orientation = OrientType::Same;
            move_loopuse_to_front(b, surv_lu, OP)?;
            move_loopuse_to_front(b, surv_lu_other, OP)?;
        }
        return Ok(());
    }

    // move the remaining loops of the deleted face to the surviving face
    for move_loop in face2::loops(b, del_f, false, None)? {
        face1::remove_loop(b, del_f, move_loop)?;
        if !same_orientation_faces {
            let l_lu = deref(b.loop_(move_loop)?.loopuse, OP)?;
            b.loop_mut(move_loop)?.loopuse = loopuse::other_loopuse(b, l_lu)?;
        }
        face1::insert_loop(b, surv_f, move_loop)?;
    }

    let (fu_del, fu_del_mate) = face2::faceuses(b, del_f)?;
    let fu_del = deref(fu_del, OP)?;
    let fu_del_mate = deref(fu_del_mate, OP)?;
    let s = deref(eu1::faceuse_shell(b, fu_del)?, OP)?;
    shell_remove_faceuse(b, s, fu_del, OP)?;
    let s = deref(eu1::faceuse_shell(b, fu_del_mate)?, OP)?;
    shell_remove_faceuse(b, s, fu_del_mate, OP)?;
    b.remove_faceuse_record(fu_del)?;
    b.remove_faceuse_record(fu_del_mate)?;
    destroy_face(k, b, env, del_f)?;
    Ok(())
}

/// The normal of surface `srf` (named by its face) at the UV point of edge use `eu`
/// at its middle (`NormalizedEvaluate(0.5, TRUE, sUV3d)` with the header defaults, then
/// `EvaluateNormal(uv, FALSE, FALSE, ..)`). Both statuses are ignored upstream (a
/// failed evaluation leaves `DeleteEdge`'s previous point, a failed normal is the
/// undefined vector); the fork passes them on (60a8a51: `SER`).
fn edgeuse_normal(
    k: &Kernel,
    b: &mut Brep,
    eu: EdgeuseId,
    srf: Option<FaceId>,
    uv3: &mut Vec3,
    op: &'static str,
) -> Result<Vec3> {
    *uv3 = eu3::normalized_evaluate(k, b, eu, 0.5, true, false, true)?.point;
    let uv = Point2::new(uv3.x, uv3.y);
    let f = deref(srf, op)?;
    let s = deref(b.face(f)?.surface.as_ref(), op)?;
    s.evaluate_normal(k, uv, Side::Right, Side::Right)
}

/// The lamina branch of [`delete_edge`].
fn delete_lamina_edge(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut DeleteEnv<'_>,
    e: EdgeId,
    eu: EdgeuseId,
    eu_mate: EdgeuseId,
    body: Option<ObjectRef>,
) -> Result<()> {
    const OP: &str = OP_DELETE_EDGE;
    let lu = broken_link(eu1::loopuse(b, eu)?, OP, EU_NO_LU)?;
    let lu_mate = broken_link(eu1::loopuse(b, eu_mate)?, OP, EU_NO_LU)?;
    let faceuse = broken_link(loopuse::faceuse(b, lu)?, OP, LU_NO_FU)?;
    let face = broken_link(eu1::faceuse_face(b, faceuse)?, OP, FU_NO_FACE)?;

    ignore_status(face_notify(k, b, env, face, NotifyOperation::PreEdit, body))?;

    let v_is_strut = eu1::is_strut(b, eu)?;
    let v_other_is_strut = eu1::is_strut(b, eu_mate)?;
    if v_is_strut || v_other_is_strut {
        // a nonmanifold edge is a strut edge
        return Err(SolidError::topology(OP, TopologyFailure::LaminaEdgeIsStrut));
    }

    let eu_cw = eu1::cw_edgeuse(b, eu)?;
    let eu_mate_cw = eu1::cw_edgeuse(b, eu_mate)?;

    let single_closed_loop_isolated = ccw(b, eu)? == Some(eu);

    let c = ccw(b, eu)?;
    link(b, eu_cw, c, OP)?;
    let c = ccw(b, eu_mate)?;
    link(b, eu_mate_cw, c, OP)?;

    if single_closed_loop_isolated {
        let vu = broken_link(eu1::vertexuse(b, eu)?, OP, EU_NO_VU)?;
        make_vertex_loop(b, vu, lu)?;
        let vu_mate = broken_link(eu1::vertexuse(b, eu_mate)?, OP, EU_NO_VU)?;
        make_vertex_loop(b, vu_mate, lu_mate)?;
    } else {
        // Normal case: need to remove two vertexuses.
        let vu = broken_link(eu1::vertexuse(b, eu)?, OP, EU_NO_VU)?;
        let v = broken_link(vertexuse::vertex(b, vu)?, OP, VU_NO_V)?;
        vertex_remove(b, v, vu, OP)?;
        b.remove_vertexuse_record(vu)?;
        let vu_mate = broken_link(eu1::vertexuse(b, eu_mate)?, OP, EU_NO_VU)?;
        let v_mate = broken_link(vertexuse::vertex(b, vu_mate)?, OP, VU_NO_V)?;
        vertex_remove(b, v_mate, vu_mate, OP)?;
        b.remove_vertexuse_record(vu_mate)?;
    }

    edge_remove(b, e, eu, OP)?;
    edge_remove(b, e, eu_mate, OP)?;

    if loopuse::eu_or_vu(b, lu)? == Some(EntityRef::Edgeuse(eu)) {
        let c = ccw(b, eu)?;
        loopuse::set_edgeuse(b, lu, c)?;
    }
    if loopuse::eu_or_vu(b, lu_mate)? == Some(EntityRef::Edgeuse(eu_mate)) {
        let c = ccw(b, eu_mate)?;
        loopuse::set_edgeuse(b, lu_mate, c)?;
    }

    delete_edgeuse(k, b, env, eu)?;
    delete_edgeuse(k, b, env, eu_mate)?;
    destroy_edge(k, b, env, e)?;
    Ok(())
}

/// A new vertex-use shell holding `vu` (`None`: upstream warns that the vertex use
/// has been deleted), posted at the end of the region of `shell`.
fn new_vertex_shell(b: &mut Brep, shell: ShellId, vu: Option<VertexuseId>) -> Result<()> {
    let s = b.add_shell_record(Shell::default())?;
    set_shell_head(b, s, vu_head(vu), None)?;
    if let Some(vu) = vu {
        b.vertexuse_mut(vu)?.owner = VertexuseOwner::Shell(Some(s));
    }
    // else WARN: the vertex use has been deleted
    b.shell_mut(s)?.shell_type = ShellType::Vertex;
    let region = shell_region(b, shell)?;
    region_post_insert(b, region, s)
}

/// Whether `shell` still holds face uses. A face deleted without region nesting splits the
/// shell on one of its sides only, so the other side's shell can be left in parts that no longer
/// touch. The part a deleted wire hangs on may then have no face although the shell has some,
/// and the shell must keep those.
fn shell_holds_faceuses(b: &Brep, shell: ShellId) -> Result<bool> {
    Ok(matches!(&b.shell(shell)?.members, ShellMembers::Faceuses(list) if !list.is_empty()))
}

/// The wire branch of [`delete_edge`].
fn delete_wire_edge(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut DeleteEnv<'_>,
    e: EdgeId,
    eu: EdgeuseId,
    eu_mate: EdgeuseId,
    body: Option<ObjectRef>,
) -> Result<()> {
    const OP: &str = OP_DELETE_EDGE;
    let shell = broken_link(eu1::shell(b, eu)?, OP, EU_NO_SHELL)?;

    edge_remove(b, e, eu, OP)?;
    edge_remove(b, e, eu_mate, OP)?;

    let vu1 = broken_link(eu1::vertexuse(b, eu)?, OP, EU_NO_VU)?;
    let v1 = broken_link(vertexuse::vertex(b, vu1)?, OP, VU_NO_V)?;
    vertex_remove(b, v1, vu1, OP)?;

    let vu2 = broken_link(eu1::vertexuse(b, eu_mate)?, OP, EU_NO_VU)?;
    let v2 = broken_link(vertexuse::vertex(b, vu2)?, OP, VU_NO_V)?;
    vertex_remove(b, v2, vu2, OP)?;

    let mut vu1 = Some(vu1);
    let mut vu2 = Some(vu2);
    for (v, slot) in [(v1, &mut vu1), (v2, &mut vu2)] {
        let Some(vu) = *slot else { continue };
        if vertex::vertexuses(b, v)?.is_empty() {
            vertex_post_insert(b, v, vu)?;
            b.vertexuse_mut(vu)?.owner = VertexuseOwner::Shell(Some(shell));
        } else {
            // the vertex is connected to some other edges: delete the vertex use
            b.remove_vertexuse_record(vu)?;
            *slot = None;
        }
    }

    destroy_edge(k, b, env, e)?;

    if v1 == v2 {
        if vertex::is_shell_vertex(b, v1)? {
            let head = vertex::primary_vertexuse(b, v1)?;
            if shell_holds_faceuses(b, shell)? {
                // the faces of another part of the shell keep it
                new_vertex_shell(b, shell, head)?;
            } else {
                // reset the shell parameters to be a vertexShell
                set_shell_head(b, shell, vu_head(head), Some(ShellType::Vertex))?;
            }
        } else if shell_is_wire_shell(b, shell)? {
            // give the shell a new primary Edgeuse
            let vu = deref(vertex::primary_vertexuse(b, v1)?, OP)?;
            let head = vertexuse::edgeuse(b, vu)?;
            set_shell_head(b, shell, eu_head(head), None)?;
        }
        delete_edgeuse(k, b, env, eu)?;
        delete_edgeuse(k, b, env, eu_mate)?;
        return Ok(());
    }

    let v1_shell = vertex::is_shell_vertex(b, v1)?;
    let v2_shell = vertex::is_shell_vertex(b, v2)?;
    if v1_shell && v2_shell {
        // give V1 to the existing shell and create a new shell for V2
        if shell_holds_faceuses(b, shell)? {
            // the faces of another part of the shell keep it
            new_vertex_shell(b, shell, vu1)?;
        } else {
            set_shell_head(b, shell, vu_head(vu1), Some(ShellType::Vertex))?;
        }
        new_vertex_shell(b, shell, vu2)?;
        delete_edgeuse(k, b, env, eu)?;
        delete_edgeuse(k, b, env, eu_mate)?;
        return Ok(());
    }
    if v1_shell != v2_shell {
        let (vu_new, v_other) = if v1_shell { (vu1, v2) } else { (vu2, v1) };
        new_vertex_shell(b, shell, vu_new)?;
        if shell_is_wire_shell(b, shell)? {
            let edges = vertex::edges(b, v_other, None)?;
            if let Some(&start_wire) = edges.first() {
                // the shell remains a wire shell and needs a new primary edge use
                let head = eu1::primary_edgeuse(b, start_wire)?;
                set_shell_head(b, shell, eu_head(head), None)?;
            } else {
                let head = vertex::primary_vertexuse(b, v_other)?;
                set_shell_head(b, shell, vu_head(head), Some(ShellType::Vertex))?;
            }
        }
        delete_edgeuse(k, b, env, eu)?;
        delete_edgeuse(k, b, env, eu_mate)?;
        return Ok(());
    }

    let mut lock = MarkLock::new(core::slice::from_mut(&mut k.context), 0, ALL_MARKS)?;
    let r = wire_split_shell(k, b, env, &lock, shell, v1, v2, eu, eu_mate, body);
    lock.release(core::slice::from_mut(&mut k.context))?;
    r
}

/// The shell traversals of the wire branch of [`delete_edge`], under `lock`.
/// Creates a new shell in `shell`'s region and transfers `v2`'s connected component of
/// `shell` (both wire edge uses and face uses) into it, rebuilding cached `Shell::faces`.
#[allow(clippy::too_many_arguments)]
fn transfer_wire_split_component(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut DeleteEnv<'_>,
    marks: &mut super::p3::DeletionMarks<'_>,
    lock: &MarkLock,
    shell: ShellId,
    v2: VertexId,
) -> Result<()> {
    let new_shell = b.add_shell_record(Shell::default())?;
    let region = shell_region(b, shell)?;
    region_post_insert(b, region, new_shell)?;
    let mut edgeuses2 = Vec::new();
    let mut faceuses2 = Vec::new();
    marks.with_marks(env.records, env.key_of, |marks| {
        topology_traverser::shell_traversal_with_marks(
            k,
            b,
            marks,
            v2,
            shell,
            Some(&mut edgeuses2),
            Some(&mut faceuses2),
            lock,
        )
    })?;
    if faceuses2.is_empty() {
        // NewShell is a wireShell - set first edge and ShellType (an empty
        // edge-use list keeps the NULL head; upstream only asserts)
        if let Some(&first) = edgeuses2.first() {
            set_shell_head(b, new_shell, ShellMembers::Edgeuse(first), None)?;
        }
        b.shell_mut(new_shell)?.shell_type = ShellType::Wire;
    } else {
        // the first face is set later by shell_move_faceuses
        b.shell_mut(new_shell)?.shell_type = ShellType::Faceuse;
    }
    for &x in &edgeuses2 {
        if eu1::is_shell_edgeuse(b, x)? {
            b.edgeuse_mut(x)?.owner = EdgeuseOwner::Shell(Some(new_shell));
        }
    }
    // transfer faceuses from the old shell to the new shell in one pass and rebuild
    // both cached `Shell::faces` lists from their authoritative face-use members
    shell::shell_move_faceuses(b, shell, new_shell, &faceuses2)?;
    for s in [shell, new_shell] {
        if let Some(faces) = crate::topology::integrity::derived_shell_faces(b, s) {
            b.shell_mut(s)?.faces = faces;
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn wire_split_shell(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut DeleteEnv<'_>,
    lock: &MarkLock,
    shell: ShellId,
    v1: VertexId,
    v2: VertexId,
    eu: EdgeuseId,
    eu_mate: EdgeuseId,
    body: Option<ObjectRef>,
) -> Result<()> {
    let head = shell_head(b, shell)?;
    let head_deleted =
        head == Some(EntityRef::Edgeuse(eu)) || head == Some(EntityRef::Edgeuse(eu_mate));

    // Fast path when the shell head is not the deleted edge: a bidirectional BFS between `v1`
    // and `v2` settles connectivity in O(local_hops) when they stay connected, or
    // O(min(|C(v1)|, |C(v2)|)) when split, instead of traversing the entire shell on every wire
    // deletion (a blend deletes each edge it replaces, so a plate's shell was walked once an
    // edge). It leaves no marks, in the caller's records either: this deletion took the mark
    // type for its own walk and frees it, and a later walk advances the mark before it reads one.
    if !head_deleted {
        match topology_traverser::shell_wire_split_check(k, b, v1, v2, shell, lock)? {
            topology_traverser::WireSplitCheck::Connected => {
                delete_edgeuse(k, b, env, eu)?;
                delete_edgeuse(k, b, env, eu_mate)?;
                return Ok(());
            }
            topology_traverser::WireSplitCheck::Split {
                v1_exhausted,
                v1_has_faceuse,
                v1_first_edgeuse,
            } => {
                let mut walked = Marks::default();
                let mut marks = super::p3::DeletionMarks::Indexed(&mut walked);
                transfer_wire_split_component(k, b, env, &mut marks, lock, shell, v2)?;
                let shell_keeps_faceuses = v1_has_faceuse || shell_holds_faceuses(b, shell)?;
                if shell_keeps_faceuses {
                    if v1_exhausted && !v1_has_faceuse {
                        // the faces are another part's: the wires at `v1` get their own shell too
                        transfer_wire_split_component(k, b, env, &mut marks, lock, shell, v1)?;
                    }
                } else {
                    let first = if v1_first_edgeuse.is_some() {
                        v1_first_edgeuse
                    } else {
                        let mut edgeuses1 = Vec::new();
                        marks.with_marks(env.records, env.key_of, |marks| {
                            topology_traverser::shell_traversal_with_marks(
                                k,
                                b,
                                marks,
                                v1,
                                shell,
                                Some(&mut edgeuses1),
                                None,
                                lock,
                            )
                        })?;
                        edgeuses1.first().copied()
                    };
                    if let Some(first) = first {
                        set_shell_head(b, shell, ShellMembers::Edgeuse(first), None)?;
                    }
                    b.shell_mut(shell)?.shell_type = ShellType::Wire;
                }
                delete_edgeuse(k, b, env, eu)?;
                delete_edgeuse(k, b, env, eu_mate)?;
                return Ok(());
            }
            topology_traverser::WireSplitCheck::Fallback => {}
        }
    }

    let mut indexed = body.is_none().then(Marks::default);
    let mut marks = match indexed.as_mut() {
        Some(marks) => super::p3::DeletionMarks::Indexed(marks),
        None => super::p3::DeletionMarks::Retained,
    };
    let mut edgeuses1 = Vec::new();
    let mut faceuses1 = Vec::new();
    marks.with_marks(env.records, env.key_of, |marks| {
        topology_traverser::shell_traversal_with_marks(
            k,
            b,
            marks,
            v1,
            shell,
            Some(&mut edgeuses1),
            Some(&mut faceuses1),
            lock,
        )
    })?;
    let split_shell = !marks.with_marks(env.records, env.key_of, |marks| {
        marks.is_marked(k, Entity::Vertex(v2), lock.mark_type())
    });
    if split_shell {
        transfer_wire_split_component(k, b, env, &mut marks, lock, shell, v2)?;
    }
    // when pShell points to a deleted edgeuse (wireshell case) or is a wireshell
    // after a shell split, ensure it has a valid first edge
    let head = shell_head(b, shell)?;
    if head == Some(EntityRef::Edgeuse(eu))
        || head == Some(EntityRef::Edgeuse(eu_mate))
        || (faceuses1.is_empty() && split_shell && !shell_holds_faceuses(b, shell)?)
    {
        if let Some(&first) = edgeuses1.first() {
            set_shell_head(b, shell, ShellMembers::Edgeuse(first), None)?;
        }
        b.shell_mut(shell)?.shell_type = ShellType::Wire;
    }
    delete_edgeuse(k, b, env, eu)?;
    delete_edgeuse(k, b, env, eu_mate)?;
    Ok(())
}

// ---- DeleteVertex --------------------------------------------------------------------------

/// `SmBrep::DeleteVertex`: deletes a vertex with no edges: a shell vertex (with its
/// shell when the vertex is the shell's) or the vertex of vertex loops (with the
/// loops and their loop uses).
///
/// # Errors
///
/// `SM_ERR` with [`TopologyFailure::EditingDisabled`] when editing is not enabled, and
/// [`TopologyFailure::VertexHasEdges`] when the vertex has edges; a
/// [`TopologyFailure::Defect`] where a link of the B-rep's own is missing (the null-pointer
/// status where upstream checks a face) or wrong (`SM_ERR`);
/// [`SolidError::InvalidInput`] where upstream dereferences null, casts a vertex use's
/// owner to a loop use it is not, or reads past its vertex use pairs;
/// [`SolidError::Unported`] from the callees not ported yet.
pub fn delete_vertex(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut DeleteEnv<'_>,
    v: VertexId,
) -> Result<()> {
    delete_vertex_in(k, b, env, v, None)
}

/// [`delete_vertex`] with the caller's issued body identity and retained traversal records.
///
/// # Errors
/// Those of [`delete_vertex`]; completed edits and marks remain on failure.
pub fn delete_vertex_with_body_identity(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut DeleteEnv<'_>,
    v: VertexId,
    body: ObjectRef,
) -> Result<()> {
    delete_vertex_in(k, b, env, v, Some(body))
}

fn delete_vertex_in(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut DeleteEnv<'_>,
    v: VertexId,
    body: Option<ObjectRef>,
) -> Result<()> {
    const OP: &str = OP_DELETE_VERTEX;
    // check state - m_bEditingEnabled must be on
    if !b.editing_enabled() {
        return Err(SolidError::topology(OP, TopologyFailure::EditingDisabled));
    }

    // inform the public of upcoming change
    let this = brep_arg_with_identity(b, body);
    let vertex_arg = NotifyArg::Entity(EntityRef::Vertex(v));
    ignore_status(brep_notify_with_identity(
        k,
        b,
        env,
        NotifyOperation::PreEdit,
        [Some(this), None, None],
        body,
    ))?;
    ignore_status(notify_vertex(k, b, env, v, body))?;
    ignore_status(brep_notify_with_identity(
        k,
        b,
        env,
        NotifyOperation::RmFromBrep,
        [Some(vertex_arg), Some(this), None],
        body,
    ))?;

    // vertices should be disconnected from edges prior to delete
    if !vertex::edges(b, v, None)?.is_empty() {
        return Err(SolidError::topology(OP, TopologyFailure::VertexHasEdges));
    }

    let vertexuses = vertex::vertexuses(b, v)?;
    if vertexuses.is_empty() {
        // WARN: deleting a vertex with no vertexuses
        b.remove_vertex_record(v)?;
        return Ok(());
    }

    if vertex::is_shell_vertex(b, v)? {
        let vu = deref(vertexuses.first().copied(), OP)?;
        let VertexuseOwner::Shell(shell) = b.vertexuse(vu)?.owner else {
            return Err(SolidError::invalid_input(
                OP,
                "shell vertex use without a shell",
            ));
        };
        let shell = deref(shell, OP)?;
        // The vertex to delete may not actually own a shell.
        if b.shell(shell)?.is_vertex_shell()
            && shell_head(b, shell)? == Some(EntityRef::Vertexuse(vu))
        {
            let region = deref(shell_region(b, shell)?, OP)?;
            shell::region_remove_shell(b, region, shell)?;
            destroy_shell(k, b, env, shell)?;
        }
        vertex_remove(b, v, vu, OP)?;
        b.remove_vertex_record(v)?;
        b.remove_vertexuse_record(vu)?;
        return Ok(());
    }

    // Must be loop vertex (can be connected to 1 or more faces)
    for pair in vertexuses.chunks(2) {
        let [vu1, vu2] = *pair else {
            return Err(SolidError::invalid_input(OP, "odd number of vertex uses"));
        };
        let lu_of = |b: &Brep, vu: VertexuseId| -> Result<LoopuseId> {
            match b.vertexuse(vu)?.owner {
                VertexuseOwner::Loopuse(lu) => deref(lu, OP),
                _ => Err(SolidError::invalid_input(
                    OP,
                    "vertex use owner is not a loop use",
                )),
            }
        };
        let lu1 = lu_of(b, vu1)?;
        let lu2 = lu_of(b, vu2)?;
        let fu1 = deref(loopuse::faceuse(b, lu1)?, OP)?;
        let f = broken_link(eu1::faceuse_face(b, fu1)?, OP, FU_NO_FACE)?;

        ignore_status(face_notify(k, b, env, f, NotifyOperation::PreEdit, body))?;

        // remove and delete vertex to loop connections
        faceuse_remove(b, fu1, lu1, OP)?;
        let fu2 = deref(loopuse::faceuse(b, lu2)?, OP)?;
        faceuse_remove(b, fu2, lu2, OP)?;
        if let Some(l) = loopuse::loop_(b, lu1)? {
            b.remove_loop_record(l)?;
        }
        loopuse::set_loop(b, lu1, None)?;
        b.remove_loopuse_record(lu1)?;
        b.remove_loopuse_record(lu2)?;
        vertex_remove(b, v, vu1, OP)?;
        vertex_remove(b, v, vu2, OP)?;
        b.remove_vertexuse_record(vu1)?;
        b.remove_vertexuse_record(vu2)?;
    }

    // delete unconnected vertex
    b.remove_vertex_record(v)?;
    Ok(())
}

/// Not upstream: deletes the vertex loops of `v` that lie on a face whose own edge loops
/// already run through `v`, with their loop uses and vertex uses; `v` and its edges stay.
/// Such a loop marks a point of the face's boundary, which it adds nothing to (a protrusion
/// cut off its support where its corner touched the support's edge leaves one there). The
/// number of loops deleted.
///
/// # Errors
///
/// `SM_ERR` with [`TopologyFailure::EditingDisabled`] when editing is not enabled; a
/// [`TopologyFailure::Defect`] where a link of the B-rep's own is missing;
/// [`SolidError::InvalidInput`] for a vertex loop use without its mate.
pub fn delete_redundant_vertex_loops(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut DeleteEnv<'_>,
    v: VertexId,
) -> Result<usize> {
    const OP: &str = OP_DELETE_VERTEX;
    if !b.editing_enabled() {
        return Err(SolidError::topology(OP, TopologyFailure::EditingDisabled));
    }
    // the faces whose edge loops run through `v`
    let mut edge_faces = Vec::new();
    for vu in vertex::vertexuses(b, v)? {
        if let VertexuseOwner::Edgeuse(Some(eu)) = b.vertexuse(vu)?.owner {
            if let Some(f) = eu1::face(b, eu)? {
                edge_faces.push(f);
            }
        }
    }
    let mut deleted = 0;
    // each vertex loop use found takes its mate with it: look again after each
    loop {
        let mut found = None;
        for vu in vertex::vertexuses(b, v)? {
            let VertexuseOwner::Loopuse(Some(lu)) = b.vertexuse(vu)?.owner else {
                continue;
            };
            let fu = deref(loopuse::faceuse(b, lu)?, OP)?;
            let f = broken_link(eu1::faceuse_face(b, fu)?, OP, FU_NO_FACE)?;
            if edge_faces.contains(&f) {
                found = Some((vu, lu, fu, f));
                break;
            }
        }
        let Some((vu1, lu1, fu1, f)) = found else {
            return Ok(deleted);
        };
        let lu2 = loopuse::other_loopuse(b, lu1)?
            .ok_or_else(|| SolidError::invalid_input(OP, "vertex loop use without its mate"))?;
        let vu2 = loopuse::vertexuse(b, lu2)?
            .ok_or_else(|| SolidError::invalid_input(OP, "vertex loop use without its vertex"))?;
        ignore_status(face_notify(k, b, env, f, NotifyOperation::PreEdit, None))?;
        faceuse_remove(b, fu1, lu1, OP)?;
        let fu2 = deref(loopuse::faceuse(b, lu2)?, OP)?;
        faceuse_remove(b, fu2, lu2, OP)?;
        if let Some(l) = loopuse::loop_(b, lu1)? {
            b.remove_loop_record(l)?;
        }
        loopuse::set_loop(b, lu1, None)?;
        b.remove_loopuse_record(lu1)?;
        b.remove_loopuse_record(lu2)?;
        vertex_remove(b, v, vu1, OP)?;
        vertex_remove(b, v, vu2, OP)?;
        b.remove_vertexuse_record(vu1)?;
        b.remove_vertexuse_record(vu2)?;
        ignore_status(face_notify(k, b, env, f, NotifyOperation::PostEdit, None))?;
        deleted = deleted.saturating_add(1);
    }
}

// ---- StitchFaces ---------------------------------------------------------------------------

/// The outputs of [`stitch_faces`].
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct StitchOutcome {
    /// `rlStitchedEdges`: the number of edges stitched.
    pub stitched_edges: u32,
    /// `rlLaminaEdges`: the number of lamina edges remaining.
    pub lamina_edges: u32,
    /// `rdMaxVertexEdgeGap`: the largest gap between coincident vertices considered.
    pub max_vertex_edge_gap: f64,
    /// `rdMaxEdgeFaceTrimCurveGap`: the largest gap between coincident edges considered.
    pub max_edge_face_trim_curve_gap: f64,
}

/// `sStitch.DoStitching(this, pVertices, pEdges, ..)`.
fn do_stitching(
    k: &mut Kernel,
    b: &mut Brep,
    stitch: &mut Stitch<'_>,
    vertices: Option<&[VertexId]>,
    edges: Option<&[EdgeId]>,
) -> Result<StitchOutcome> {
    // the min-gap outputs are not requested (NULL)
    let r = stitch.do_stitching(k, b, vertices, edges, MinGapRequest::default())?;
    let count = |n: u64| {
        u32::try_from(n).map_err(|_| SolidError::invalid_input(OP_STITCH, "edge count overflow"))
    };
    Ok(StitchOutcome {
        stitched_edges: count(r.stitched_edges)?,
        lamina_edges: count(r.lamina_edges)?,
        max_vertex_edge_gap: r.max_vertex_gap,
        max_edge_face_trim_curve_gap: r.max_edge_gap,
    })
}

/// `SmBrep::StitchFaces`: glues coincident vertex and edge pairs of the B-rep (of the
/// topology of `faces` when given; `None` entries are skipped) within
/// `xsect_tol_3d`, with spine edges allowed when `allow_spine_edges`.
///
/// Not upstream: when it ends, each edge the stitch joined is raised to the proved distance of
/// its UV trims, where that is enclosed, within the B-rep check's limit and its tube reaches
/// nothing the edge does not bound ([`eu3::cover_joined_trims`]; any other edge keeps its
/// tolerance, for the check to see). The stitch itself covers only the faces without a trim
/// ([`eu3::cover_joined_faces`]). A caller that orients the faces afterwards keeps the cover:
/// reversing a surface mirrors its trims, which moves no point of their images.
///
/// # Errors
///
/// Those of the face queries and the stitcher; [`SolidError::Unported`] while the
/// bounding-box lock (`SmBrep::LockBoundingBox`, unit `query.brep`) and the stitcher's
/// callees are not ported. The lock ([`LockBrepBox`]) is released when
/// it goes out of scope, on every path.
pub fn stitch_faces(
    k: &mut Kernel,
    b: &mut Brep,
    xsect_tol_3d: f64,
    faces: Option<&[Option<FaceId>]>,
    allow_spine_edges: bool,
) -> Result<StitchOutcome> {
    let raises = super::p5::StitchRaises::before(b);
    let outcome = stitch_faces_with_identity(k, b, xsect_tol_3d, faces, allow_spine_edges, None)?;
    eu3::cover_joined_trims(k, b, &raises.joined(b))?;
    Ok(outcome)
}

pub(crate) fn stitch_faces_with_identity(
    k: &mut Kernel,
    b: &mut Brep,
    xsect_tol_3d: f64,
    faces: Option<&[Option<FaceId>]>,
    allow_spine_edges: bool,
    identity: Option<crate::query::brep::BrepIdentity<'_>>,
) -> Result<StitchOutcome> {
    stitch_faces_with_context(k, b, xsect_tol_3d, faces, allow_spine_edges, identity, None)
}

/// Pass-1 stitch for sweeps whose walls and caps are built from identical profile curves:
/// matches vertices and edges strictly within `xsect_tol_3d` (no widening to `v1.tol + v2.tol`),
/// without squeezing small profile edges or removing narrow walls. When
/// `split_edges_with_vertices` is false, nearby vertices do not split edges either; set it to true
/// when joined multi-turn walls meet segmented cylinder pieces along shared helix curves. Keeps
/// valid edges and parallel-wall gaps in `(tol, 2 * tol]` intact.
pub(crate) fn stitch_faces_exact_sweep_with(
    k: &mut Kernel,
    b: &mut Brep,
    xsect_tol_3d: f64,
    identity: Option<crate::query::brep::BrepIdentity<'_>>,
    split_edges_with_vertices: bool,
    remove_laminar_slivers: bool,
) -> Result<StitchOutcome> {
    let mut lockit = LockBrepBox::new(k, b)?;
    let b = lockit.brep();
    let mut callback = DefaultStitchCallback::new();
    let mut stitch = Stitch::new(&mut callback, xsect_tol_3d, true, true);
    stitch.query_identity = identity;
    stitch.fast_edge_compare = true;
    stitch.ignore_problems = true;
    stitch.squeeze_small_edges = false;
    stitch.split_edges_with_vertices = split_edges_with_vertices;
    stitch.making_manifold_solid = true;
    stitch.remove_laminar_slivers = remove_laminar_slivers;
    stitch.strict_tolerance = true;
    do_stitching(k, b, &mut stitch, None, None)
}

/// Sew at an explicitly requested gap limit. Unlike construction stitching, entity
/// tolerances do not widen the distance at which vertices and edges can be paired. Each edge
/// it joined is raised to its UV trims as in [`stitch_faces`].
///
/// # Errors
/// Those of [`stitch_faces`].
pub fn stitch_faces_at_requested_tolerance(
    k: &mut Kernel,
    b: &mut Brep,
    tolerance: f64,
    allow_spine_edges: bool,
) -> Result<StitchOutcome> {
    let raises = super::p5::StitchRaises::before(b);
    let mut callback = DefaultStitchCallback::new();
    let outcome = stitch_faces_configured(
        k,
        b,
        tolerance,
        None,
        allow_spine_edges,
        None,
        None,
        &mut callback,
        None,
        false,
        true,
        &[],
        false,
    )?;
    eu3::cover_joined_trims(k, b, &raises.joined(b))?;
    Ok(outcome)
}

/// [`stitch_faces`], or [`stitch_faces_at_requested_tolerance`] with `strict_tolerance`, joining
/// the pairs `join_first` before any other at their seams ([`Stitch::join_first`]). Not upstream:
/// for a caller that sews its sheets again where the stored order joined others there
/// ([`crate::heal::stitch::parted`]). Each edge it joined is raised to its UV trims as in
/// [`stitch_faces`].
/// With `keep_two_sided`, a pair of edges that would close a ring of sheets that turns over stays
/// apart ([`Stitch::keep_two_sided`]).
///
/// # Errors
/// Those of [`stitch_faces`].
pub fn stitch_faces_joining_first(
    k: &mut Kernel,
    b: &mut Brep,
    tolerance: f64,
    strict_tolerance: bool,
    join_first: &[JoinFirst],
    keep_two_sided: bool,
) -> Result<StitchOutcome> {
    let raises = super::p5::StitchRaises::before(b);
    let mut callback = DefaultStitchCallback::new();
    let outcome = stitch_faces_configured(
        k,
        b,
        tolerance,
        None,
        false,
        None,
        None,
        &mut callback,
        None,
        false,
        strict_tolerance,
        join_first,
        keep_two_sided,
    )?;
    eu3::cover_joined_trims(k, b, &raises.joined(b))?;
    Ok(outcome)
}

/// [`stitch_faces_with_identity`] of every face of a B-rep that holds one solid's faces
/// and nothing else, of which `outside` is a face use on the solid's outside: the glue
/// that closes the shell fires no ray ([`crate::heal::stitch::p1::Stitch::outside`]).
pub(crate) fn stitch_one_solid_with_identity(
    k: &mut Kernel,
    b: &mut Brep,
    xsect_tol_3d: f64,
    allow_spine_edges: bool,
    identity: Option<crate::query::brep::BrepIdentity<'_>>,
    outside: FaceuseId,
) -> Result<StitchOutcome> {
    let mut callback = DefaultStitchCallback::new();
    stitch_faces_configured(
        k,
        b,
        xsect_tol_3d,
        None,
        allow_spine_edges,
        identity,
        None,
        &mut callback,
        Some(outside),
        false,
        false,
        &[],
        false,
    )
}

/// Stitch with the actual caller's notification state; no call-local edit stores.
pub fn stitch_faces_with_context<'a>(
    k: &mut Kernel,
    b: &mut Brep,
    xsect_tol_3d: f64,
    faces: Option<&[Option<FaceId>]>,
    allow_spine_edges: bool,
    identity: Option<crate::query::brep::BrepIdentity<'a>>,
    edits: Option<&'a mut dyn crate::heal::stitch::p1::StitchEditContext>,
) -> Result<StitchOutcome> {
    // StitchCallback has SelectTopologyToKeep(): pick KeepItem and DeleteItem
    let mut callback = DefaultStitchCallback::new();
    stitch_faces_with_callback(
        k,
        b,
        xsect_tol_3d,
        faces,
        allow_spine_edges,
        identity,
        edits,
        &mut callback,
    )
}

/// [`stitch_faces_with_context`] with per-entity candidate splitting enabled
/// (`Stitch::per_entity_candidate_split`): when `faces` restricts the stitch to newly
/// merged faces, T-junction vertices on either the target or the candidate faces still
/// split the mating lamina edges after earlier non-candidate entities are visited.
pub fn stitch_faces_splitting_candidates_with_context<'a>(
    k: &mut Kernel,
    b: &mut Brep,
    xsect_tol_3d: f64,
    faces: Option<&[Option<FaceId>]>,
    allow_spine_edges: bool,
    identity: Option<crate::query::brep::BrepIdentity<'a>>,
    edits: Option<&'a mut dyn crate::heal::stitch::p1::StitchEditContext>,
) -> Result<StitchOutcome> {
    let mut callback = DefaultStitchCallback::new();
    stitch_faces_configured(
        k,
        b,
        xsect_tol_3d,
        faces,
        allow_spine_edges,
        identity,
        edits,
        &mut callback,
        None,
        true,
        false,
        &[],
        false,
    )
}

/// [`stitch_faces_with_context`] with the caller's keep/delete choice for the glued
/// pairs: the fork's `pOptCallback` argument of `SmBrep::StitchFaces`
/// (tangency-labs/smlib@1072d1b), `SmStitchCallback`'s own choice when it is
/// [`DefaultStitchCallback`].
///
/// # Errors
///
/// Those of [`stitch_faces`] and of `callback`.
#[allow(clippy::too_many_arguments)]
pub fn stitch_faces_with_callback<'a, C: StitchCallback>(
    k: &mut Kernel,
    b: &mut Brep,
    xsect_tol_3d: f64,
    faces: Option<&[Option<FaceId>]>,
    allow_spine_edges: bool,
    identity: Option<crate::query::brep::BrepIdentity<'a>>,
    edits: Option<&'a mut dyn crate::heal::stitch::p1::StitchEditContext>,
    callback: &mut C,
) -> Result<StitchOutcome> {
    stitch_faces_configured(
        k,
        b,
        xsect_tol_3d,
        faces,
        allow_spine_edges,
        identity,
        edits,
        callback,
        None,
        false,
        false,
        &[],
        false,
    )
}

/// [`stitch_faces_with_callback`] with the stitch's word on its faces
/// ([`crate::heal::stitch::p1::Stitch::outside`]).
#[allow(clippy::too_many_arguments, clippy::fn_params_excessive_bools)]
fn stitch_faces_configured<'a, C: StitchCallback>(
    k: &mut Kernel,
    b: &mut Brep,
    xsect_tol_3d: f64,
    faces: Option<&[Option<FaceId>]>,
    allow_spine_edges: bool,
    identity: Option<crate::query::brep::BrepIdentity<'a>>,
    mut edits: Option<&'a mut dyn crate::heal::stitch::p1::StitchEditContext>,
    callback: &mut C,
    outside: Option<FaceuseId>,
    per_entity_candidate_split: bool,
    strict_tolerance: bool,
    join_first: &[JoinFirst],
    keep_two_sided: bool,
) -> Result<StitchOutcome> {
    // lock brep bounding box, until goes out of scope
    let mut lockit = LockBrepBox::new(k, b)?;
    let b = lockit.brep();

    // construct Stitch manager using the caller's keep/delete logic for glue pairs
    let mut stitch = Stitch::new(callback, xsect_tol_3d, true, true);
    stitch.outside = outside;
    stitch.query_identity = identity;
    stitch.edits = edits
        .as_mut()
        .map(|edits| &mut **edits as &mut dyn crate::heal::stitch::p1::StitchEditContext);
    stitch.fast_edge_compare = true;
    stitch.ignore_problems = true;
    stitch.squeeze_small_edges = true;
    stitch.making_manifold_solid = !allow_spine_edges;
    stitch.remove_laminar_slivers = true;
    stitch.per_entity_candidate_split = per_entity_candidate_split;
    stitch.strict_tolerance = strict_tolerance;
    // only the Sew at a requested gap limit is strict here
    stitch.state_squeezed_gaps = strict_tolerance;
    stitch.join_first = join_first.to_vec();
    stitch.keep_two_sided = keep_two_sided;

    let mut lists = None;
    if let Some(faces) = faces {
        let mut vertices = Vec::new();
        let mut edges = Vec::new();
        for f in faces.iter().flatten() {
            vertices.extend(face_vertices(b, *f)?);
            edges.extend(face_edges(b, *f)?);
        }
        lists = Some((vertices, edges));
    }
    // pass the stitch call along (SER: its status is returned as is)
    do_stitching(
        k,
        b,
        &mut stitch,
        lists.as_ref().map(|(v, _)| v.as_slice()),
        lists.as_ref().map(|(_, e)| e.as_slice()),
    )
}

/// [`stitch_faces_with_callback`] that additionally returns each gap the stitch
/// closed, with the tolerance growth its closure applied (not upstream,
/// solidcore#2975). The caller supplies the rollback boundary; certificate errors
/// propagate regardless of the legacy edit-status flags.
///
/// # Errors
///
/// Those of [`stitch_faces`] and geometry enclosure failures (unsupported curve
/// kinds, invalid data or non-finite bounds).
pub(crate) fn stitch_faces_with_gap_report(
    k: &mut Kernel,
    b: &mut Brep,
    xsect_tol_3d: f64,
    faces: Option<&[Option<FaceId>]>,
    allow_spine_edges: bool,
    identity: Option<crate::query::brep::BrepIdentity<'_>>,
) -> Result<(StitchOutcome, Vec<ClosedGap>)> {
    // lock brep bounding box, until goes out of scope
    let mut lockit = LockBrepBox::new(k, b)?;
    let b = lockit.brep();

    // construct Stitch manager with the default keep/delete logic for glue pairs,
    // recording each closure
    let mut callback = DefaultStitchCallback::new();
    let mut stitch = Stitch::new(&mut callback, xsect_tol_3d, true, true);
    stitch.query_identity = identity;
    stitch.fast_edge_compare = true;
    stitch.ignore_problems = true;
    stitch.squeeze_small_edges = true;
    stitch.making_manifold_solid = !allow_spine_edges;
    stitch.remove_laminar_slivers = true;
    stitch.report_gaps = Some(Vec::new());

    let mut lists = None;
    if let Some(faces) = faces {
        let mut vertices = Vec::new();
        let mut edges = Vec::new();
        for f in faces.iter().flatten() {
            vertices.extend(face_vertices(b, *f)?);
            edges.extend(face_edges(b, *f)?);
        }
        lists = Some((vertices, edges));
    }
    // pass the stitch call along (SER: its status is returned as is)
    let outcome = do_stitching(
        k,
        b,
        &mut stitch,
        lists.as_ref().map(|(v, _)| v.as_slice()),
        lists.as_ref().map(|(_, e)| e.as_slice()),
    )?;
    let gaps = stitch.take_gaps();
    Ok((outcome, gaps))
}

// ---- ShrinkGeometry ------------------------------------------------------------------------

/// `SmBrep::ShrinkGeometry`: shrinks each face's UV domain to its trim curves (snapped
/// to the surface domain within a thousandth of its size), trims each surface to its
/// face's domain and each edge curve to its edge's interval.
///
/// # Errors
///
/// Those of the curve trims; [`SolidError::Unported`] while the B-rep and face
/// queries it uses are not ported.
pub fn shrink_geometry(k: &Kernel, b: &mut Brep) -> Result<()> {
    for f in brep1::faces(b, None)? {
        let Some(face_domain) = ignored(face_calculate_uv_domain(k, b, f))? else {
            continue;
        };
        let surf_domain =
            deref(face2::surface(b, f)?, OP_SHRINK)?.natural_uv_domain_with_nurb(k)?;
        let tol = face_domain.size().length() / 1000.0;
        let mut min = face_domain.min();
        let mut max = face_domain.max();
        if min.x - surf_domain.min().x < tol {
            min.x = surf_domain.min().x;
        }
        if min.y - surf_domain.min().y < tol {
            min.y = surf_domain.min().y;
        }
        if surf_domain.max().x - max.x < tol {
            max.x = surf_domain.max().x;
        }
        if surf_domain.max().y - max.y < tol {
            max.y = surf_domain.max().y;
        }
        // (not upstream) a face domain ending just past an interior knot of its surface
        // (within the snapping tolerance), where the surface trimmed to it would have an
        // internal pole (`SmBSplineSurface` test #2: the span left past the knot so thin that
        // its control points coincide, as a tangent rail's trims straying by rounding past
        // the surface it was extended from leave it), runs on to the snapping tolerance past
        // the knot, and further where that still leaves the pole ([`run_on_past_a_pole`]).
        // Strays the trim's own knot snapping takes care of are left alone. The
        // face only gains surface; its trims stay as they are.
        let surface = deref(face2::surface(b, f)?, OP_SHRINK)?;
        // each bound within the snapping tolerance past an interior knot: (direction, low
        // end, knot)
        let mut near: Vec<(SurfParamType, bool, f64)> = Vec::new();
        for (param, lo, hi, s_lo, s_hi) in [
            (
                SurfParamType::U,
                min.x,
                max.x,
                surf_domain.min().x,
                surf_domain.max().x,
            ),
            (
                SurfParamType::V,
                min.y,
                max.y,
                surf_domain.min().y,
                surf_domain.max().y,
            ),
        ] {
            let Some((knots, _)) = ignored(surface.knots_with_nurb(k, param, None))? else {
                continue;
            };
            for &knot in knots.iter().filter(|&&t| t > s_lo && t < s_hi) {
                if lo < knot && knot - lo < tol {
                    near.push((param, true, knot));
                }
                if hi > knot && hi - knot < tol {
                    near.push((param, false, knot));
                }
            }
        }
        if !near.is_empty() {
            // An offset is asked itself: the NURBS it gives for the test below is a fit, whose
            // points do not tell a span that has all but closed (solidcraft#40953: a round of
            // 1.0075 inside a wall of 1). Only in a shell's further try ([`Kernel::with_closing_hairs`]).
            let hairs: Vec<(SurfParamType, f64)> = match surface.kind() {
                SurfaceKind::OffsetSurface(_) => {
                    near.iter().map(|&(param, _, knot)| (param, knot)).collect()
                }
                _ => Vec::new(),
            };
            // the surface trimmed as it would be, with one bound at the face's (the others
            // the surface's own) or with all of them, tested
            let poled = |domain: Extent2d| -> Result<bool> {
                for &(param, knot) in &hairs {
                    let v = param == SurfParamType::V;
                    let (lo, hi) = if v {
                        (domain.v_min(), domain.v_max())
                    } else {
                        (domain.u_min(), domain.u_max())
                    };
                    for end in [lo, hi] {
                        if (end - knot).abs() < tol
                            && offset_closes(k, surface, v, knot, end)?
                            && k.carries_closing_hair_on()
                        {
                            return Ok(true);
                        }
                    }
                }
                let mut domain = surf_domain.intersect(&domain)?;
                let mut trial = surface.copy(k)?;
                match ignored(trial.trim_with_domain(k, &mut domain))? {
                    Some(()) => fails_internal_pole_test(k, &trial),
                    None => Ok(false),
                }
            };
            if poled(Extent2d::from_points(min, max))? {
                for (param, low, knot) in near {
                    // the surface's own domain with this one bound at `end`
                    let with_end = |end: f64| {
                        let (mut a, mut z) = (surf_domain.min(), surf_domain.max());
                        *match (param, low) {
                            (SurfParamType::U, true) => &mut a.x,
                            (SurfParamType::U, false) => &mut z.x,
                            (_, true) => &mut a.y,
                            (_, false) => &mut z.y,
                        } = end;
                        Extent2d::from_points(a, z)
                    };
                    let (bound, limit) = match (param, low) {
                        (SurfParamType::U, true) => (&mut min.x, surf_domain.min().x),
                        (SurfParamType::U, false) => (&mut max.x, surf_domain.max().x),
                        (_, true) => (&mut min.y, surf_domain.min().y),
                        (_, false) => (&mut max.y, surf_domain.max().y),
                    };
                    if poled(with_end(*bound))? {
                        *bound =
                            run_on_past_a_pole(knot, tol, low, limit, |end| poled(with_end(end)))?;
                    }
                }
            }
        }
        if keep_shrink_bounds(k, surface, &surf_domain, &mut min, &mut max)? {
            // The domain now extends past the trims, even if the surface trim below
            // has nothing to do. Invalidate the cached rectangular-trim flag.
            loopuse::face_notify_edit(b, f, NotifyOperation::PreEdit)?;
        }
        let new_domain = Extent2d::from_points(min, max);
        face2::set_uv_domain(b, f, &new_domain)?;
    }

    for face in brep_get_surfaces(b)? {
        let mut face_domain = face2::uv_domain(b, face)?;
        let surf_domain =
            deref(face2::surface(b, face)?, OP_SHRINK)?.natural_uv_domain_with_nurb(k)?;
        // The status of `Intersect` is dropped upstream, but on disjoint domains it has
        // `Init()`ed the result (SmExtent2d.cpp:414-418), and that undefined extent is
        // the face domain from here on (`AreEqual`, `TrimWithDomain`, `SetUVDomain`).
        // (fork 60a8a51 passes this status on, and the trim's and removal's below: `SER`)
        face_domain = surf_domain.intersect(&face_domain)?;
        if !surf_domain.are_equal(&face_domain, EFF_ZERO) {
            // trim the surface: the domain is in/out (TrimWithDomain may snap it to
            // the trimmed surface's natural domain), and the snapped value is the one
            // `SetUVDomain` gets below
            if let Some(s) = b.face_mut(face)?.surface.as_mut() {
                s.trim_with_domain(k, &mut face_domain)?;
            }
            face1::remove_uv_trim_curves(b, face)?;
        }
        face2::set_uv_domain(b, face, &face_domain)?;
    }

    for e in brep_get_curves(b)? {
        let mut ivl: Extent1d = edge::interval(b, e)?;
        if let Some(c) = b.edge_mut(e)?.curve.as_mut() {
            // may snap ivl by tol to existing knots
            c.trim(k, &mut ivl, TrimMode::Notify)?;
        }
    }
    Ok(())
}

/// How many times as wide a strip is at another place than where it closes to a point
/// ([`offset_closes`]). The strip past the edge of a round's offset is as wide as the round inside the
/// wall is there, so it closes where that is a small part of what it is elsewhere: a radius of 1.0075
/// and one of 4.46 under a wall of 1 are 460 times apart, one of 3.102 and one of 3.119 under 0.729
/// hardly at all.
const CLOSES_AGAINST: f64 = 10.0;

/// (not upstream) Whether the strip of `surface`, an offset, between its iso line at `knot` and
/// the one at `end` (of v if `v`, else of u) closes to a point at one of the knots along it: is no
/// wider there than the tolerance of `SmBSplineSurface` test #2 ([`fails_internal_pole_test`]), and
/// more than [`CLOSES_AGAINST`] times as wide at another. A net of the offset has a row through each
/// of those points, so one point there is a pole of it. A strip as thin all along is none: the trim's
/// own knot snapping takes it off.
///
/// # Errors
///
/// A cancel. An offset that cannot be read or evaluated there does not close.
fn offset_closes(k: &Kernel, surface: &Surface, v: bool, knot: f64, end: f64) -> Result<bool> {
    if knot == end {
        return Ok(false);
    }
    let mut base = surface;
    while let SurfaceKind::OffsetSurface(o) = base.kind() {
        base = o.base_surface();
    }
    let along = if v {
        SurfParamType::U
    } else {
        SurfParamType::V
    };
    let Some((knots, _)) = ignored(base.knots_with_nurb(k, along, None))? else {
        return Ok(false);
    };
    let (mut thinnest, mut widest) = (f64::INFINITY, 0.0_f64);
    for t in knots {
        let at = |s: f64| {
            let uv = if v {
                Point2::new(t, s)
            } else {
                Point2::new(s, t)
            };
            ignored(surface.evaluate_point(k, uv))
        };
        if let (Some(p), Some(q)) = (at(knot)?, at(end)?) {
            let wide = p.distance(q);
            thinnest = thinnest.min(wide);
            widest = widest.max(wide);
        }
    }
    Ok(thinnest < ZONE_TOL_3D / 10.0 && widest > CLOSES_AGAINST * thinnest)
}

/// (not upstream) Where a surface trimmed a hair past its interior `knot` ends instead: `tol`
/// past the knot, or, while the surface ending there still has an internal pole, twice as far
/// each time, up to its own end `limit`. A span's length in space goes with the length of the
/// iso lines across it, so `tol` alone is too short on a small one: a torus whose tube all but
/// reaches its axis (the corner between three rounds of nearly one radius) ends in a circle of
/// some 1e-4, on which a thousandth of a turn is 1e-7. Where no end up to `limit` helps, the
/// surface ends `tol` past the knot. `low`: the bound is the domain's low end.
///
/// # Errors
///
/// Those of `poled`.
fn run_on_past_a_pole(
    knot: f64,
    tol: f64,
    low: bool,
    limit: f64,
    poled: impl Fn(f64) -> Result<bool>,
) -> Result<f64> {
    let at = |step: f64| {
        if low {
            (knot - step).max(limit)
        } else {
            (knot + step).min(limit)
        }
    };
    let mut step = tol;
    // ten doublings: a thousandth of the face's domain grown to all of it
    for _ in 0..=10 {
        let end = at(step);
        if !poled(end)? {
            return Ok(end);
        }
        if end == limit {
            break;
        }
        step *= 2.0;
    }
    Ok(at(tol))
}

/// Keep support bounds when trimming them to the face would invalidate the support.
/// Returns whether any bounds were kept, so the caller can invalidate rectangular trim.
///
/// # Errors
/// A cancellation while inspecting the proposed trim.
pub(crate) fn keep_shrink_bounds(
    k: &Kernel,
    surface: &Surface,
    surf_domain: &Extent2d,
    min: &mut Point2,
    max: &mut Point2,
) -> Result<bool> {
    let asked = (*min, *max);
    let result = match surface.kind() {
        SurfaceKind::Plane(_) => plane_strip_bounds_kept(k, surface, surf_domain, min, max),
        SurfaceKind::Cone(cone) => cone_strip_bounds_kept(k, cone, surf_domain, min, max),
        _ => return Ok(false),
    };
    if let Err(e) = result {
        if std::iter::successors(Some(&e), |e| e.cause()).any(SolidError::is_cancelled) {
            return Err(e);
        }
    }
    Ok((*min, *max) != asked)
}

/// (not upstream, solidcraft#32125) A plane that [`shrink_geometry`] would trim to a face
/// narrower than the intersection tolerance in one direction keeps its own bounds in that
/// direction. Trimmed to such a face, its opposite natural boundaries are two parallel
/// lines within the tolerance of each other, which `SmSurface` test #6 reads as a closure
/// without a seam and refuses ([`opposite_boundaries_coincide`]); the face itself, with its
/// edges a tolerance apart or more, passes its own tests. A closed shell's sealed cavity two
/// tolerances thick has four such side faces: whether the trimmed width came out just over
/// or just under the tolerance went by the rounding of the block's placement, so the same
/// cavity was kept at one corner and refused at another. The surface trimmed to `min`..`max`
/// is tested as the check tests it, when it is narrow enough to fail it
/// ([`is_narrow_plane_strip`]); a direction it fails in where the untrimmed plane passes is
/// given back the plane's bounds from `surf_domain`. The face only gains surface; its trims
/// stay as they are.
///
/// The B-rep's shrink and the single face's ([`face1::shrink_geometry`]) both ask it. The rule
/// only gives a plane more surface, so where it cannot decide (an error of the copy, the
/// trim or the test) the plane is trimmed as upstream trims it.
///
/// # Errors
///
/// Those of the surface's copy, the boundary test and the approximation tolerance.
fn plane_strip_bounds_kept(
    k: &Kernel,
    surface: &Surface,
    surf_domain: &Extent2d,
    min: &mut Point2,
    max: &mut Point2,
) -> Result<()> {
    // A direction given back lengthens the other direction's iso lines, which the test may
    // have passed only as too short to compare: after one, the other is tested again.
    let (mut kept_u, mut kept_v) = (false, false);
    for (pass, dir) in [SurfParamType::U, SurfParamType::V, SurfParamType::U]
        .into_iter()
        .enumerate()
    {
        let is_u = dir == SurfParamType::U;
        if (is_u && kept_u) || (!is_u && kept_v) || (pass == 2 && !kept_v) {
            continue;
        }
        // A face off its surface is left to the trim after this loop to report.
        let Ok(mut domain) = surf_domain.intersect(&Extent2d::from_points(*min, *max)) else {
            return Ok(());
        };
        if surf_domain.are_equal(&domain, EFF_ZERO) || !is_narrow_plane_strip(k, surface, &domain) {
            return Ok(());
        }
        let mut trimmed = surface.copy(k)?;
        if ignored(trimmed.trim_with_domain(k, &mut domain))?.is_none() {
            return Ok(());
        }
        let a_tol = surface_approx_tol(k, surface)?;
        if opposite_boundaries_coincide(k, &trimmed, dir, a_tol)? == Some(true)
            && opposite_boundaries_coincide(k, surface, dir, a_tol)? == Some(false)
        {
            if is_u {
                kept_u = true;
                (min.x, max.x) = (surf_domain.min().x, surf_domain.max().x);
            } else {
                kept_v = true;
                (min.y, max.y) = (surf_domain.min().y, surf_domain.max().y);
            }
        }
    }
    Ok(())
}

/// A cone's meridian is a line. Keep its original generator interval if the proposed
/// axial shrink would make that line fail the revolution check (test #15). The angular
/// trim can still shrink, and the face's rim curves still bound the same part of the cone.
fn cone_strip_bounds_kept(
    k: &Kernel,
    cone: &Cone,
    surf_domain: &Extent2d,
    min: &mut Point2,
    max: &mut Point2,
) -> Result<()> {
    let domain = surf_domain.intersect(&Extent2d::from_points(*min, *max))?;
    if surf_domain.is_contained_by(&domain, EFF_ZERO_PARAM) {
        return Ok(());
    }
    let (natural, axial) = if cone.rev().swap_uv() {
        (surf_domain.u_interval(), domain.u_interval())
    } else {
        (surf_domain.v_interval(), domain.v_interval())
    };
    if axial.are_equal(&natural, EFF_ZERO) {
        return Ok(());
    }

    let step = cone.step_height_interval(&axial)?;
    if cone
        .rev()
        .straight_generator_trim_degenerates(k, &step, &axial)?
    {
        if cone.rev().swap_uv() {
            (min.x, max.x) = (natural.min(), natural.max());
        } else {
            (min.y, max.y) = (natural.min(), natural.max());
        }
    }
    Ok(())
}

/// How many times test #6's tolerance for two iso lines a plane strip may be wide and still
/// be checked by [`plane_strip_bounds_kept`]; wider strips cannot fail the test.
const PLANE_STRIP_CHECK_FACTOR: f64 = 10.0;

/// Whether `plane` over `domain` has its opposite iso lines in either direction within
/// [`PLANE_STRIP_CHECK_FACTOR`] times test #6's tolerance (two zone tolerances), so that
/// only such strips get the full test. A plane's iso lines are straight and parallel: the
/// lines `u = min` and `u = max` run along the side from `(min, min)` to `(min, max)`, the
/// parallelogram's area over that side's length apart, and likewise in `v`. A point that
/// does not evaluate leaves the strip to the full test.
fn is_narrow_plane_strip(k: &Kernel, plane: &Surface, domain: &Extent2d) -> bool {
    let (lo, hi) = (domain.min(), domain.max());
    let (Ok(corner), Ok(end_u), Ok(end_v)) = (
        plane.evaluate_point(k, lo),
        plane.evaluate_point(k, Point2::new(hi.x, lo.y)),
        plane.evaluate_point(k, Point2::new(lo.x, hi.y)),
    ) else {
        return true;
    };
    let (along_u, along_v) = (Vec3::between(corner, end_u), Vec3::between(corner, end_v));
    let zone = zone_tol_3d(k, SmallTopoType::NormalSize);
    let width = PLANE_STRIP_CHECK_FACTOR * xsect_tol_3d_from_zones(k, zone, zone);
    along_u.cross(along_v).length() <= width * along_u.length().max(along_v.length())
}

/// (not upstream) The faces of `b` whose B-spline surface's control net doubles back on
/// itself (`SmBSplineSurface` test #5, [`fails_net_fold_test`]) each shrunk to the part of
/// the surface it uses ([`face1::shrink_geometry`]: the face's domain shrunk to its trim
/// curves, the surface trimmed to it by knot insertion, so its points on the face do not
/// move). A wall swept round a bend tighter than its profile folds through itself on the
/// side towards the bend; where a boolean keeps only the wall's other side (a cut whose fold
/// lies outside the body it cuts, inside a hole or in open space), the trimmed surface no
/// longer folds. A face whose
/// surface passes the test, and every other kind of surface, is left as it is, so a body the
/// check takes is unchanged; a surface that still folds over its face stays as it was for
/// the check to refuse. Returns how many faces were shrunk.
///
/// # Errors
///
/// Those of [`fails_net_fold_test`] and [`face1::shrink_geometry`].
pub fn shrink_folded_faces(k: &Kernel, b: &mut Brep) -> Result<usize> {
    let mut shrunk = 0;
    for f in brep1::faces(b, None)? {
        let folds = match face2::surface(b, f)? {
            Some(s) if matches!(s.kind(), SurfaceKind::BSpline(_)) => fails_net_fold_test(k, s)?,
            _ => false,
        };
        if folds {
            face1::shrink_geometry(k, b, f, &loopuse::notify_ref)?;
            shrunk += 1;
        }
    }
    Ok(shrunk)
}

// ---- ~SmBrep -------------------------------------------------------------------------------

/// `SmBrep::~SmBrep`: enables editing, sets the context's boolean flag for the
/// duration (restored after), notifies the destruction and deletes every face (with
/// its loops and uses), edge (with its edge uses), vertex (with its vertex uses) and
/// region (with its shells).
///
/// # Errors
///
/// [`SolidError::Unported`] from the callees not ported yet.
pub fn destroy(k: &mut Kernel, b: &mut Brep) -> Result<()> {
    // Do these before Notify (in case of user callback).
    b.set_editing_enabled(true);
    let prev_doing_boolean = k.context.doing_boolean();
    k.context.set_doing_boolean(true);
    let r = destroy_records(k, b);
    k.context.set_doing_boolean(prev_doing_boolean);
    r
}

fn destroy_records(k: &mut Kernel, b: &mut Brep) -> Result<()> {
    const OP: &str = OP_DESTROY;
    let this = brep_arg(b);
    // no caller state: the notification goes through call-local records
    with_local_env(|env| {
        ignore_status(brep_notify(
            k,
            b,
            env,
            NotifyOperation::Destruction,
            [Some(this), None, None],
        ))
    })?;

    // faces
    for f in brep1::faces(b, None)? {
        let fu1 = deref(b.face(f)?.faceuse, OP)?;
        let fu2 = b.faceuse(fu1)?.mate;
        for l in face2::loops(b, f, false, None)? {
            let lu1 = b.loop_(l)?.loopuse;
            if let Some(lu1) = lu1 {
                if let Some(lu2) = b.loopuse(lu1)?.mate {
                    b.remove_loopuse_record(lu2)?;
                }
                b.remove_loopuse_record(lu1)?;
            }
            b.remove_loop_record(l)?;
        }
        if let Some(fu2) = fu2 {
            b.remove_faceuse_record(fu2)?;
        }
        b.remove_faceuse_record(fu1)?;
        b.remove_face_record(f)?;
    }

    // edges
    for e in brep1::edges(b, None)? {
        for eu in b.edge(e)?.edgeuses.clone() {
            b.remove_edgeuse_record(eu)?;
        }
        b.remove_edge_record(e)?;
    }

    // vertices
    for v in brep1::vertices(b, None)? {
        for vu in b.vertex(v)?.vertexuses.clone() {
            b.remove_vertexuse_record(vu)?;
        }
        b.remove_vertex_record(v)?;
    }

    // regions
    for r in brep1::regions(b, None)? {
        for s in region_shells(b, r)? {
            b.remove_shell_record(s)?;
        }
        b.remove_region_record(r)?;
    }
    b.set_region_list_head(None);
    b.set_infinite_region_record(None);

    unlock_bounding_box(b);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (not upstream) A face whose domain ends a hair past an interior knot of its surface (a
    /// tangent rail's trims straying by rounding past the surface it was extended from) keeps
    /// the snapping tolerance's span past that knot when the surface is shrunk to it. The
    /// surface runs 0.1 a unit of v: trimmed at 5e-6 past the knot v = 1, beyond the trim's
    /// own knot snapping (1e-6 (1 + v), 2e-6 here), the last span's two control points along
    /// v would lie 5e-7 apart, within test #2's 1e-6: test #2 reads them at the interior knot
    /// u = 0.5 and finds an internal pole. A face ending 1e-4 past the knot leaves points 1e-5
    /// apart, no pole, and is trimmed where it ends, as before.
    #[test]
    fn shrinking_past_an_interior_knot_leaves_no_sliver_span() {
        use crate::geom::tol::USE_DEFAULT;
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::{CPoint, NOW};
        use crate::nurbs::srf_basic::Surface as NlSurface;
        use crate::surface::surface::Surface;
        use crate::topology::brep::p2::ArenaNotifyState;
        use crate::topology::brep::p3::new_brep;
        use crate::topology::brep::p8::{create_face_from_surface, FaceBuildEnv};
        use crate::topology::brep_cache::{arena_identity, CacheObject};
        use crate::topology::topology_traverser::Marks;

        for (hair, runs_on) in [(5e-6, true), (1e-4, false)] {
            // the 1 x 0.1 rectangle in z = 0 run on to v = 2 (y = 0.2), bilinear, with knots at
            // u = 0.5 and v = 1
            let net = (0..3)
                .map(|i| {
                    (0..3)
                        .map(|j| CPoint::new(0.5 * f64::from(i), 0.1 * f64::from(j), 0.0, NOW))
                        .collect()
                })
                .collect();
            let nurb = NlSurface::new(
                net,
                1,
                1,
                vec![0.0, 0.0, 0.5, 1.0, 1.0],
                vec![0.0, 0.0, 1.0, 2.0, 2.0],
            )
            .unwrap();
            let surface = Surface::from(BSplineSurface::from_nurb(nurb, false));
            let mut k = Kernel::default();
            let mut b = new_brep(&mut k, USE_DEFAULT, USE_DEFAULT).unwrap();
            let domain = Extent2d::from_points(Point2::new(0.0, 0.0), Point2::new(1.0, 1.0 + hair));
            let face = {
                let mut state = ArenaNotifyState::new(&b);
                let mut env = state.env(None);
                let mut marks = Marks::default();
                let keys = |f| arena_identity(CacheObject::Face(f));
                let mut fenv = FaceBuildEnv {
                    env: &mut env,
                    marks: &mut marks,
                    this_face: &keys,
                };
                create_face_from_surface(&mut k, &mut b, Some(surface), &domain, &mut fenv).unwrap()
            };
            shrink_geometry(&k, &mut b).unwrap();
            let shrunk = face2::surface(&b, face)
                .unwrap()
                .unwrap()
                .natural_uv_domain_with_nurb(&k)
                .unwrap();
            // the snapping tolerance: a thousandth of the face domain's diagonal
            let tol = (1.0 + (1.0 + hair) * (1.0 + hair)).sqrt() / 1000.0;
            let end = if runs_on { 1.0 + tol } else { 1.0 + hair };
            assert!((shrunk.max().y - end).abs() < 1e-12, "{hair}: {shrunk:?}");
            let kept = face2::surface(&b, face).unwrap().unwrap();
            assert!(!fails_internal_pole_test(&k, kept).unwrap(), "{hair}");
            assert_eq!(shrunk.min().y, 0.0);
        }
    }

    /// (not upstream, solidcraft#38397) A bound runs on past its knot until the pole is gone: with
    /// the pole up to 0.01 past the knot 1 and a snapping tolerance of 0.001, to 0.016 (four
    /// doublings), at a low end the same way down; never past the surface's own end; and where
    /// the pole stays all the way, or the first step already clears it, the tolerance past it.
    #[test]
    fn a_bound_runs_on_past_its_knot_until_the_pole_is_gone() {
        let short = |clear: f64| move |end: f64| Ok((end - 1.0).abs() < clear);
        for (low, limit, clear, want) in [
            (false, 2.0, 0.01, 1.016),
            (true, 0.0, 0.01, 0.984),
            (false, 1.012, 0.01, 1.012),
            (false, 1.005, 0.01, 1.001),
            (false, 2.0, 0.0005, 1.001),
        ] {
            let end = run_on_past_a_pole(1.0, 0.001, low, limit, short(clear)).unwrap();
            assert!((end - want).abs() < 1e-12, "{low} {limit} {clear}: {end}");
        }
    }

    /// (not upstream) A plane shrunk to a face narrower in v than test #6's tolerance for two
    /// iso lines (two zone tolerances, 2e-5) keeps its own v bounds and is still trimmed in u,
    /// so its opposite boundaries stay apart and test #6 passes; a face wide both ways is
    /// trimmed both ways, as before. The unit plane in z = 0 with a face 0.6 wide in u and
    /// 1.5e-5 in v, then 0.4 in v. A face 1.5e-5 by 5e-6 keeps both: its u iso lines, 5e-6
    /// long, are too short for the test to compare until its v bounds are given back. Each
    /// face is made rectangularly trimmed; after the shrink its rectangular-trim flag is reset,
    /// also where the face keeps the whole plane and the surface is not trimmed at all.
    #[test]
    fn a_plane_shrunk_to_a_strip_keeps_its_bounds_across_it() {
        use crate::geom::tol::USE_DEFAULT;
        use crate::math::{Point3, Vec2};
        use crate::surface::plane::Plane;
        use crate::topology::brep::p2::ArenaNotifyState;
        use crate::topology::brep::p3::new_brep;
        use crate::topology::brep::p8::{create_face_from_surface, FaceBuildEnv};
        use crate::topology::brep_cache::{arena_identity, CacheObject};
        use crate::topology::topology_traverser::Marks;

        let whole = (0.0, 1.0);
        for (face_u, face_v, kept_u, kept_v) in [
            ((0.2, 0.8), (0.5, 0.5 + 1.5e-5), (0.2, 0.8), whole),
            ((0.2, 0.8), (0.5, 0.7), (0.2, 0.8), (0.5, 0.7)),
            ((0.5, 0.5 + 1.5e-5), (0.5, 0.5 + 5e-6), whole, whole),
        ] {
            let case = format!("{face_u:?} x {face_v:?}");
            let plane = Plane::new(
                Point3::new(0.0, 0.0, 0.0),
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
                Vec2::new(1.0, 1.0),
                &Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0),
            );
            let mut k = Kernel::default();
            let mut b = new_brep(&mut k, USE_DEFAULT, USE_DEFAULT).unwrap();
            let domain = Extent2d::from_bounds(face_u.0, face_v.0, face_u.1, face_v.1);
            let face = {
                let mut state = ArenaNotifyState::new(&b);
                let mut env = state.env(None);
                let mut marks = Marks::default();
                let keys = |f| arena_identity(CacheObject::Face(f));
                let mut fenv = FaceBuildEnv {
                    env: &mut env,
                    marks: &mut marks,
                    this_face: &keys,
                };
                let surface = Some(Surface::from(plane));
                create_face_from_surface(&mut k, &mut b, surface, &domain, &mut fenv).unwrap()
            };
            // the face is made rectangularly trimmed; once its domain is no longer the
            // rectangle of its trims, the flag must not claim it is
            assert_eq!(b.face(face).unwrap().rectangular_trim, 1, "{case}");
            shrink_geometry(&k, &mut b).unwrap();
            let flag = b.face(face).unwrap().rectangular_trim;
            assert_eq!(flag, face2::UNSURE, "{case}");
            let kept = face2::surface(&b, face).unwrap().unwrap();
            let shrunk = kept.natural_uv_domain_with_nurb(&k).unwrap();
            let (lo, hi) = (shrunk.min(), shrunk.max());
            let got = [lo.x, hi.x, lo.y, hi.y];
            let want = [kept_u.0, kept_u.1, kept_v.0, kept_v.1];
            for (g, w) in got.into_iter().zip(want) {
                assert!((g - w).abs() < 1e-12, "{case}: {shrunk:?}");
            }
            let a_tol = surface_approx_tol(&k, kept).unwrap();
            for dir in [SurfParamType::U, SurfParamType::V] {
                let coincide = opposite_boundaries_coincide(&k, kept, dir, a_tol).unwrap();
                assert_eq!(coincide, Some(false), "{case} {dir:?}");
            }
        }
    }

    /// `delete pEU` / `delete pShell` / `delete pFace` (#556): each destructor notifies
    /// `SM_NO_DESTRUCTION` once per installed callback, the record leaves its arena and
    /// the object leaves its attributes while the other users stay.
    #[test]
    fn retained_edge_and_vertex_deletion_notify_the_actual_body() {
        use crate::geom::attribute::{ids, Attribute, Behavior};
        use crate::math::Point3;
        use crate::topology::edge::notification_test_support as callbacks;

        for delete_connected_vertex in [true, false] {
            let mut k = Kernel::default();
            let mut b = crate::primitive::api_primitives::create_box(
                &mut k,
                Point3::ZERO,
                10.0,
                20.0,
                30.0,
            )
            .unwrap();
            let serial = b.notify_serial().unwrap();
            b.set_editing_enabled(true);
            let legacy_key = b.key();
            let key_of = |entity| super::super::p3::topology_ref(serial, entity);
            let body = key_of(EntityRef::Brep(crate::topology::BrepId::from_index(0)));
            assert_ne!(legacy_key, body.key);
            let edge = b.edge_list()[0];
            let vertex = b.vertex_list()[0];
            let mut records = crate::topology::topology::NotifyRecords::new();
            super::super::p3::seed_records(&mut records, &b, &key_of);
            let mut attributes = AttributeStore::default();
            let marker = attributes
                .insert(Attribute::long(ids::USER_1, 917, Behavior::Reference))
                .unwrap();
            attributes.add_attribute(body.key, marker).unwrap();
            let events = callbacks::install(&mut k.context);
            k.context.set_doing_boolean(true);
            let result = Context::with_notification_context(&mut k, |k, context| {
                let mut env = DeleteEnv {
                    records: &mut records,
                    attributes: &mut attributes,
                    key_of: &key_of,
                    context: Some(context),
                };
                if delete_connected_vertex {
                    delete_vertex_with_body_identity(k, &mut b, &mut env, vertex, body)
                } else {
                    delete_edge_with_body_identity(k, &mut b, &mut env, edge, None, body)
                }
            })
            .unwrap();
            let entity = if delete_connected_vertex {
                EntityRef::Vertex(vertex)
            } else {
                EntityRef::Edge(edge)
            };
            if delete_connected_vertex {
                let e = result.unwrap_err();
                assert_eq!(e.upstream_status(), Some(crate::error::SM_ERR));
                assert_eq!(e.topology_failure(), Some(&TopologyFailure::VertexHasEdges));
                b.vertex(vertex).unwrap();
            } else {
                result.unwrap();
                assert!(!b.edge_list().contains(&edge));
            }
            assert_eq!(b.key(), legacy_key);
            assert!(k.context.doing_boolean());
            assert_eq!(attributes.users(marker).unwrap(), &[body.key]);
            callbacks::assert_installed(&k.context, &events);
            let events = events.lock().unwrap();
            assert_eq!(events[0].caller, body);
            assert_eq!(events[0].operation, NotifyOperation::PreEdit);
            assert_eq!(events[0].data, [Some(body), None, None]);
            assert!(events.iter().any(|event| event.caller == key_of(entity)
                && event.operation == NotifyOperation::PreEdit));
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
    fn edgeuse_shell_and_face_destructors_notify_and_clear_attributes() {
        use crate::curve::curve::Curve;
        use crate::geom::attribute::{Attribute, Behavior};
        use crate::topology::edge::notification_test_support as callbacks;
        use crate::topology::loopuse::notify_ref as key_of;

        let mut k = Kernel::default();
        let events = callbacks::install(&mut k.context);
        let mut b = Brep::new_with_infinite_region().unwrap();
        b.set_editing_enabled(true);
        let line = crate::curve::line::Line::from_points(Vec3::ZERO, Vec3::X, 3);
        let interval = line.natural_interval();
        let e = crate::topology::brep::p5::create_wire_edge_from_curve(
            &mut k,
            &mut b,
            Curve::from(line),
            interval,
        )
        .unwrap();
        let eu = b.edge(e).unwrap().edgeuses[0];
        let shell = eu1::shell(&b, eu).unwrap().unwrap();
        let domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let plane = crate::surface::plane::Plane::create_canonical(
            &crate::geom::axis2_placement::Axis2Placement::IDENTITY,
        )
        .unwrap();
        let mut records = crate::topology::topology::NotifyRecords::new();
        let mut attributes = AttributeStore::default();
        let face = {
            let mut marks = Marks::default();
            let this_face = |f: FaceId| key_of(EntityRef::Face(f));
            let mut env = NotifyEnv {
                records: &mut records,
                attributes: &mut attributes,
                context: None,
                key_of: &key_of,
            };
            let mut fenv = crate::topology::brep::p8::FaceBuildEnv {
                env: &mut env,
                marks: &mut marks,
                this_face: &this_face,
            };
            crate::topology::brep::p8::create_face_from_surface(
                &mut k,
                &mut b,
                Some(Surface::from(plane)),
                &domain,
                &mut fenv,
            )
            .unwrap()
        };
        let targets = [
            key_of(EntityRef::Edgeuse(eu)),
            key_of(EntityRef::Shell(shell)),
            key_of(EntityRef::Face(face)),
        ];
        let survivor = key_of(EntityRef::Edge(e));
        let shared = attributes
            .insert(Attribute::long(81, 912, Behavior::Reference))
            .unwrap();
        attributes.add_attribute(survivor.key, shared).unwrap();
        for t in targets {
            attributes.add_attribute(t.key, shared).unwrap();
        }
        events.lock().unwrap().clear();
        let mut env = NotifyEnv {
            records: &mut records,
            attributes: &mut attributes,
            context: None,
            key_of: &key_of,
        };
        eu2::destroy(&mut k, &mut b, eu, &mut env).unwrap();
        shell::destroy(&mut k, &mut b, shell, &mut env).unwrap();
        face3::destroy(&mut k, &mut b, face, &mut env).unwrap();
        assert!(b.edgeuse(eu).is_err() && b.shell(shell).is_err() && b.face(face).is_err());
        assert_eq!(attributes.users(shared).unwrap(), vec![survivor.key]);
        let destroyed: Vec<_> = events
            .lock()
            .unwrap()
            .iter()
            .filter(|ev| ev.operation == NotifyOperation::Destruction)
            .map(|ev| ev.caller)
            .collect();
        // (the user and the system callback, in that order, for each object)
        let expected: Vec<_> = targets.iter().flat_map(|&t| [t, t]).collect();
        assert_eq!(destroyed, expected);
        assert!(!k.context.doing_boolean());
    }

    /// The deletions refuse a B-rep not open for editing with `EditingDisabled`, keeping
    /// `SM_ERR`, and a missing link of the B-rep's own is a defect with the null-pointer
    /// status, built at its site.
    #[test]
    fn deletions_report_the_edit_lock_and_a_broken_link_by_cause() {
        use crate::math::Point3;
        let box_brep = |k: &mut Kernel| {
            crate::primitive::api_primitives::create_box(k, Point3::ZERO, 10.0, 20.0, 30.0).unwrap()
        };
        let mut k = Kernel::default();
        let mut b = box_brep(&mut k);
        b.set_editing_enabled(false);
        let (edge, vertex) = (b.edge_list()[0], b.vertex_list()[0]);
        let edge_err =
            with_local_env(|env| delete_edge(&mut k, &mut b, env, edge, None)).unwrap_err();
        let vertex_err =
            with_local_env(|env| delete_vertex(&mut k, &mut b, env, vertex)).unwrap_err();
        for (e, op) in [(edge_err, OP_DELETE_EDGE), (vertex_err, OP_DELETE_VERTEX)] {
            assert_eq!(
                e.topology_failure(),
                Some(&TopologyFailure::EditingDisabled)
            );
            assert_eq!(e.upstream_status(), Some(crate::error::SM_ERR));
            assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput);
            assert_eq!(e.operation(), op);
        }
        assert!(b.edge_list().contains(&edge) && b.vertex_list().contains(&vertex));

        // the mate side of a manifold edge loses its loop use
        let mut b = box_brep(&mut k);
        b.set_editing_enabled(true);
        let edge = b.edge_list()[0];
        assert!(edge::is_manifold(&b, edge).unwrap());
        let eu = eu1::primary_edgeuse(&b, edge).unwrap().unwrap();
        let mate = eu1::mate(&b, eu).unwrap().unwrap();
        b.edgeuse_mut(mate).unwrap().owner = EdgeuseOwner::Loopuse(None);
        let e = with_local_env(|env| delete_edge(&mut k, &mut b, env, edge, None)).unwrap_err();
        assert_eq!(
            e.topology_failure(),
            Some(&TopologyFailure::Defect { why: EU_NO_LU })
        );
        assert_eq!(e.upstream_status(), Some(SM_ERR_NULL_POINTER));
        assert!(e.is_defect(), "{e}");
        assert_eq!(e.operation(), OP_DELETE_EDGE);
        // built at its call site (`#[track_caller]`), not in the helper
        let origin = |e: &SolidError| match e {
            SolidError::Failed(f) => (f.origin().file(), f.origin().line()),
            _ => ("", 0),
        };
        let here = line!() + 1;
        let probe = broken_link::<()>(None, OP_DELETE_EDGE, EU_NO_LU).unwrap_err();
        assert_eq!(origin(&probe).1, here);
        let (file, line) = origin(&e);
        assert!(file.ends_with("p4.rs") && line != here, "{file}:{line}");
    }

    #[test]
    fn stitch_of_an_empty_brep_stitches_nothing() {
        let mut k = Kernel::default();
        let mut b = Brep::new();
        let r = stitch_faces(&mut k, &mut b, 1e-3, None, false).unwrap();
        assert_eq!(r.stitched_edges, 0);
        assert_eq!(r.lamina_edges, 0);
        assert_eq!(r.max_vertex_edge_gap, 0.0);
        assert_eq!(r.max_edge_face_trim_curve_gap, 0.0);
    }

    #[test]
    fn removing_a_faceuse_moves_the_shell_head_and_keeps_the_faces_in_step() {
        let mut b = Brep::new();
        let s = b.add_shell_record(Shell::default()).unwrap();
        let mut fus = Vec::new();
        for _ in 0..3 {
            let f = b.add_face_record(crate::topology::Face::new(s)).unwrap();
            let fu = b
                .add_faceuse_record(crate::topology::Faceuse::default())
                .unwrap();
            b.faceuse_mut(fu).unwrap().face = Some(f);
            b.shell_mut(s).unwrap().shell_type = ShellType::Faceuse;
            shell_post_insert_faceuse(&mut b, s, fu).unwrap();
            fus.push(fu);
        }
        assert_eq!(shell_head(&b, s).unwrap(), Some(EntityRef::Faceuse(fus[0])));
        shell_remove_faceuse(&mut b, s, fus[0], OP_DELETE_EDGE).unwrap();
        assert_eq!(shell_head(&b, s).unwrap(), Some(EntityRef::Faceuse(fus[1])));
        assert_eq!(b.shell(s).unwrap().faces.len(), 2);
        assert_eq!(b.faceuse(fus[0]).unwrap().shell, None);
        // not on the list any more: a defect with SM_ERR, nothing changed
        let e = shell_remove_faceuse(&mut b, s, fus[0], OP_DELETE_EDGE).unwrap_err();
        assert!(e.is_defect(), "{e}");
        assert_eq!(e.upstream_status(), Some(crate::error::SM_ERR));
        assert_eq!(
            b.shell(s).unwrap().get_faceuses().unwrap(),
            vec![fus[1], fus[2]]
        );
    }

    #[test]
    fn removed_faces_leave_the_brep_face_list() {
        let mut b = Brep::new();
        let s = b.add_shell_record(Shell::default()).unwrap();
        let f0 = b.add_face_record(crate::topology::Face::new(s)).unwrap();
        let f1 = b.add_face_record(crate::topology::Face::new(s)).unwrap();
        b.remove_face_record(f0).unwrap();
        assert_eq!(brep1::faces(&b, None).unwrap(), vec![f1]);
        b.set_face_list(vec![f1]).unwrap();
    }

    #[test]
    fn remove_loop_without_loop_notifies_first() {
        // the notification comes before the null dereference upstream: it resets the
        // face's rectangular-trim flag, then the null loop is the dereference error
        let mut b = Brep::new();
        let s = b.add_shell_record(Shell::default()).unwrap();
        let f = b.add_face_record(crate::topology::Face::new(s)).unwrap();
        b.face_mut(f).unwrap().rectangular_trim = face2::UNSURE + 1;
        let r = face_remove_loop(&mut b, f, None);
        assert!(matches!(r, Err(SolidError::InvalidInput { .. })));
        assert_eq!(b.face(f).unwrap().rectangular_trim, face2::UNSURE);
    }

    /// #21218: deleting the second internal seam of a single-face doubly-periodic body
    /// (whose radial edge uses sit on two different loops of that same face after the first
    /// seam split the loop) merges those two loops on the face instead of destroying the
    /// face as a self-merge.
    #[test]
    fn deleting_a_second_internal_seam_keeps_the_surviving_face() {
        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_torus(&mut k, crate::Point3::ZERO, 10.0, 3.0)
                .unwrap();
        let face = b.face_list()[0];
        let edges = b.edge_list().to_vec();
        assert_eq!(b.face_list().len(), 1);
        assert_eq!(edges.len(), 2);

        b.set_editing_enabled(true);
        with_local_env(|env| {
            delete_edge(&mut k, &mut b, env, edges[0], Some(face))?;
            delete_edge(&mut k, &mut b, env, edges[1], Some(face))
        })
        .unwrap();

        assert_eq!(b.face_list(), &[face]);
        assert!(b.face(face).is_ok());
        assert!(b.edge_list().is_empty());
        let loops = face2::loops(&b, face, false, None).unwrap();
        assert_eq!(loops.len(), 1);
        let lu = b.loop_(loops[0]).unwrap().loopuse.unwrap();
        assert_eq!(loopuse::orientation(&b, lu).unwrap(), OrientType::Same);
        assert!(loopuse::is_vertex_loopuse(&b, lu).unwrap());

        // When the face also carries an existing inner loop, promoting the split loop to
        // outer must place it back at index 0 of both face uses' loop lists (outer first).
        let mut b2 =
            crate::primitive::api_primitives::create_torus(&mut k, crate::Point3::ZERO, 10.0, 3.0)
                .unwrap();
        let face2_id = b2.face_list()[0];
        let edges2 = b2.edge_list().to_vec();
        let hole_l = b2
            .add_loop_record(Loop {
                face: face2_id,
                edges: Vec::new(),
                loopuse: None,
            })
            .unwrap();
        let hole_lu = b2.add_loopuse_record(Loopuse::default()).unwrap();
        let hole_lu_mate = b2.add_loopuse_record(Loopuse::default()).unwrap();
        b2.loopuse_mut(hole_lu).unwrap().loop_ = Some(hole_l);
        b2.loopuse_mut(hole_lu).unwrap().mate = Some(hole_lu_mate);
        b2.loopuse_mut(hole_lu).unwrap().orientation = OrientType::Opposite;
        b2.loopuse_mut(hole_lu_mate).unwrap().loop_ = Some(hole_l);
        b2.loopuse_mut(hole_lu_mate).unwrap().mate = Some(hole_lu);
        b2.loopuse_mut(hole_lu_mate).unwrap().orientation = OrientType::Opposite;
        b2.loop_mut(hole_l).unwrap().loopuse = Some(hole_lu);
        let (fu, fu_mate) = face2::faceuses(&b2, face2_id).unwrap();
        let (fu, fu_mate) = (fu.unwrap(), fu_mate.unwrap());
        faceuse_post_insert(&mut b2, fu, hole_lu).unwrap();
        faceuse_post_insert(&mut b2, fu_mate, hole_lu_mate).unwrap();

        b2.set_editing_enabled(true);
        with_local_env(|env| {
            delete_edge(&mut k, &mut b2, env, edges2[0], Some(face2_id))?;
            delete_edge(&mut k, &mut b2, env, edges2[1], Some(face2_id))
        })
        .unwrap();

        let loops2 = face2::loops(&b2, face2_id, false, None).unwrap();
        assert_eq!(loops2.len(), 2);
        assert_ne!(loops2[0], hole_l, "promoted outer loop must head the face");
        assert_eq!(loops2[1], hole_l);
        for f_use in [fu, fu_mate] {
            let head = b2.faceuse(f_use).unwrap().loopuses[0];
            assert_eq!(loopuse::orientation(&b2, head).unwrap(), OrientType::Same);
            assert_ne!(head, hole_lu);
            assert_ne!(head, hole_lu_mate);
        }
    }

    #[test]
    fn delete_bridge_wire_edge_rebuilds_shell_faces_caches() {
        use crate::primitive::api_primitives::create_box;
        use crate::topology::brep::p2::ArenaNotifyState;
        use crate::topology::brep::p3::delete_faces_batch;
        use crate::topology::integrity::derived_shell_faces;

        let mut k = Kernel::default();
        let mut b = create_box(&mut k, crate::math::Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        b.set_editing_enabled(true);

        let side_faces: Vec<FaceId> = brep1::faces(&b, None)
            .unwrap()
            .into_iter()
            .filter(|&f| {
                let bb = crate::query::api_queries::face_bounding_box(&k, &b, f, true).unwrap();
                (bb.max.z - bb.min.z).abs() > 1.0
            })
            .collect();
        let bridge_wire = brep1::edges(&b, None)
            .unwrap()
            .into_iter()
            .find(|&e| {
                let bb = crate::query::api_queries::edge_bounding_box(&k, &b, e, true).unwrap();
                (bb.max.z - bb.min.z).abs() > 1.0
            })
            .unwrap();

        {
            let mut state = ArenaNotifyState::new(&b);
            let mut env = state.env(None);
            delete_faces_batch(&mut k, &mut b, &mut env, &side_faces, Some(&[bridge_wire]))
                .unwrap();
        }
        assert_eq!(brep1::shells(&mut k, &b, None).unwrap().len(), 1);

        {
            let mut state = ArenaNotifyState::new(&b);
            let mut env = state.env(None);
            let mut del = DeleteEnv::from_notify(&mut env);
            delete_edge(&mut k, &mut b, &mut del, bridge_wire, None).unwrap();
        }

        let shells = brep1::shells(&mut k, &b, None).unwrap();
        assert_eq!(shells.len(), 2);
        for s in shells {
            let expected = derived_shell_faces(&b, s).unwrap();
            assert_eq!(expected.len(), 1);
            assert_eq!(b.shell(s).unwrap().faces, expected);
        }
    }

    #[test]
    fn delete_edge_between_split_same_surface_faces_unions_uv_domain() {
        use crate::curve::curve::Curve;
        use crate::curve::line::Line;
        use crate::math::Point3;
        use crate::primitive::api_primitives::create_box;
        use crate::topology::brep::p2::ArenaNotifyState;
        use crate::topology::brep::p9::{make_edge_in_face_with_vu, EdgeInFaceInput};

        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        b.set_editing_enabled(true);

        // Pick the z = 10 top face and split it diagonally into two faces sharing the same
        // plane parameterisation, then narrow each half's UV domain to a sub-box.
        let top = brep1::faces(&b, None)
            .unwrap()
            .into_iter()
            .find(|&f| {
                let bb = crate::query::api_queries::face_bounding_box(&k, &b, f, true).unwrap();
                bb.min.z > 9.9
            })
            .unwrap();
        let vus = crate::topology::face::p4::upward_edgeuses(&b, top, false, None)
            .unwrap()
            .into_iter()
            .map(|eu| eu1::vertexuse(&b, eu).unwrap().unwrap())
            .collect::<Vec<_>>();
        let vu0 = vus[0];
        let vu2 = vus[2];
        let p0 = b
            .vertex(vertexuse::vertex(&b, vu0).unwrap().unwrap())
            .unwrap()
            .point;
        let p2 = b
            .vertex(vertexuse::vertex(&b, vu2).unwrap().unwrap())
            .unwrap()
            .point;

        let split_edge = {
            let mut state = ArenaNotifyState::new(&b);
            let mut env = state.env(None);
            let curve_ref = |e: EdgeId, kind: i64| ObjectRef {
                type_code: kind,
                key: crate::geom::attribute::ObjectKey(10_000 + u64::from(e.index())),
            };
            make_edge_in_face_with_vu(
                &k,
                &mut b,
                EdgeInFaceInput {
                    face: Some(top),
                    vertices: [Some(vu0), Some(vu2)],
                    curve: Some(Curve::from(Line::from_points(p0, p2, 3))),
                    uv_trim: None,
                    drop_fail: None,
                    interval: Extent1d::from_min_max(0.0, 1.0),
                    orientation: OrientType::Same,
                    curve_zone_tol_3d: crate::geom::tol::zone_tol3d(&k, 1e-6),
                },
                &mut env,
                &curve_ref,
            )
            .unwrap()
            .edge
        };

        let faces = edge::faces(&b, split_edge, None).unwrap();
        assert_eq!(faces.len(), 2);
        let full = face2::uv_domain(&b, faces[0]).unwrap();
        let mid = full.mid();
        let d0 = Extent2d::from_bounds(
            full.u_interval().min(),
            full.v_interval().min(),
            mid.x,
            mid.y,
        );
        let d1 = Extent2d::from_bounds(
            mid.x,
            mid.y,
            full.u_interval().max(),
            full.v_interval().max(),
        );
        face2::set_uv_domain(&mut b, faces[0], &d0).unwrap();
        face2::set_uv_domain(&mut b, faces[1], &d1).unwrap();
        let expected_union = d0.union(&d1);

        {
            let mut state = ArenaNotifyState::new(&b);
            let mut env = state.env(None);
            let mut del = DeleteEnv::from_notify(&mut env);
            delete_edge(&mut k, &mut b, &mut del, split_edge, None).unwrap();
        }

        let survivor = if b.face(faces[0]).is_ok() {
            faces[0]
        } else {
            faces[1]
        };
        let got = face2::uv_domain(&b, survivor).unwrap();
        assert!(
            got.are_equal(&expected_union, 1e-9),
            "surviving face UV domain {got:?} must union both halves {expected_union:?}"
        );
    }

    /// Two distinct B-spline surfaces on `[0, 1]^2` that agree identically at the four
    /// corners and midpoint of `[0.5, 1] x [0, 1]` (`S0(u,v) = (u,v,0)` and
    /// `S1(u,v) = (u,v,(u - 0.5)(u - 1)(v - 0.5))`, differing by `0.015625` at `(0.75, 0.25)`)
    /// must be rejected by `faces_share_parameterization`.
    #[test]
    fn faces_share_parameterization_rejects_distinct_bsplines_matching_at_five_samples() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::{CPoint, NOW};
        use crate::primitive::api_primitives::create_box;
        use crate::surface::surface::Surface;

        let mut k = Kernel::default();
        let mut b = create_box(&mut k, crate::Point3::ZERO, 1.0, 1.0, 1.0).unwrap();
        let faces: Vec<FaceId> = b.faces().ids().collect();
        let (f0, f1) = (faces[0], faces[1]);

        let s0_pw = vec![
            vec![
                CPoint::new(0.0, 0.0, 0.0, NOW),
                CPoint::new(0.0, 1.0, 0.0, NOW),
            ],
            vec![
                CPoint::new(1.0, 0.0, 0.0, NOW),
                CPoint::new(1.0, 1.0, 0.0, NOW),
            ],
        ];
        let s0 = BSplineSurface::from_data(
            1,
            1,
            1,
            1,
            3,
            3,
            &s0_pw,
            &[0.0, 0.0, 1.0, 1.0],
            &[0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();

        // Exact Bezier net for S1(u, v) = (u, v, (u - 0.5)(u - 1)(v - 0.5)) on [0, 1]^2:
        // (u - 0.5)(u - 1) = 0.5*(1-u)^2 + (-0.25)*2u(1-u) + 0*u^2; (v - 0.5) = -0.5*(1-v) + 0.5*v.
        let s1_pw = vec![
            vec![
                CPoint::new(0.0, 0.0, -0.25, NOW),
                CPoint::new(0.0, 1.0, 0.25, NOW),
            ],
            vec![
                CPoint::new(0.5, 0.0, 0.125, NOW),
                CPoint::new(0.5, 1.0, -0.125, NOW),
            ],
            vec![
                CPoint::new(1.0, 0.0, 0.0, NOW),
                CPoint::new(1.0, 1.0, 0.0, NOW),
            ],
        ];
        let s1 = BSplineSurface::from_data(
            2,
            1,
            2,
            1,
            5,
            3,
            &s1_pw,
            &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            &[0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();

        let surf0 = Surface::from(s0);
        let surf1 = Surface::from(s1);
        // Confirm the two surfaces agree at the 5 sample points of [0.5, 1] x [0, 1]
        // while differing at (0.75, 0.25).
        for (u, v) in [(0.5, 0.0), (1.0, 0.0), (0.5, 1.0), (1.0, 1.0), (0.75, 0.5)] {
            let p0 = surf0.evaluate_point(&k, Point2::new(u, v)).unwrap();
            let p1 = surf1.evaluate_point(&k, Point2::new(u, v)).unwrap();
            assert!(p0.distance(p1) < 1e-12);
        }
        let d_off = surf0
            .evaluate_point(&k, Point2::new(0.75, 0.25))
            .unwrap()
            .distance(surf1.evaluate_point(&k, Point2::new(0.75, 0.25)).unwrap());
        assert!((d_off - 0.015_625).abs() < 1e-12);

        b.face_mut(f0).unwrap().surface = Some(surf0);
        b.face_mut(f1).unwrap().surface = Some(surf1);
        let del_dom = Extent2d::from_bounds(0.5, 0.0, 1.0, 1.0);
        assert!(!faces_share_parameterization(&k, &b, f0, f1, &del_dom).unwrap());

        // Near-but-distinct B-splines differing by 1e-13 on one control point (inside
        // `approx_eq`'s 1e-12 tolerance) must also be rejected, while an exact clone is accepted.
        let s_near_pw = vec![
            vec![
                CPoint::new(0.0, 0.0, 0.0, NOW),
                CPoint::new(0.0, 1.0, 0.0, NOW),
            ],
            vec![
                CPoint::new(1.0, 0.0, 0.0, NOW),
                CPoint::new(1.0, 1.0, 1e-13, NOW),
            ],
        ];
        let s_near = BSplineSurface::from_data(
            1,
            1,
            1,
            1,
            3,
            3,
            &s_near_pw,
            &[0.0, 0.0, 1.0, 1.0],
            &[0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        let s_exact = BSplineSurface::from_data(
            1,
            1,
            1,
            1,
            3,
            3,
            &s0_pw,
            &[0.0, 0.0, 1.0, 1.0],
            &[0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        assert!(s_exact.approx_eq(&s_near));
        b.face_mut(f1).unwrap().surface = Some(Surface::from(s_near));
        assert!(!faces_share_parameterization(&k, &b, f0, f1, &del_dom).unwrap());
        b.face_mut(f1).unwrap().surface = Some(Surface::from(s_exact));
        assert!(faces_share_parameterization(&k, &b, f0, f1, &del_dom).unwrap());
    }
}
