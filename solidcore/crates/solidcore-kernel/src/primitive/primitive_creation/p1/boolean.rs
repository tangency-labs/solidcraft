//! Planar boolean classification, copying and cleanup after intersection insertion.
//!
//! Upstream: `source/SMLib/src/SmPrimitiveCreation.cpp` (`Boolean2D`).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | `finish` (private) | `SmPrimitiveCreation::Boolean2D`, from `IntersectInsertRelate` on |
//!
//! Deviations: marks are caller-owned records, separately for each arena. Both
//! operands use the passed Kernel. On success the result owns the primary arena;
//! the two consumed input slots become empty arenas. The local `SmTopologyIntersector`
//! is merge p4's [`KernelManifoldIntersector`] over the two arenas, notifying under
//! the caller's `key_of` for the primary operand and for the other one too unless the
//! caller names it disjoint identities (the arena identities are unique only within
//! one B-rep), a split edge's new curve under its edge's identity with the curve's type
//! code. The closing `StitchFaces` runs on the caller's notification state, as
//! upstream's glues notify A's own objects. No recursion.

use super::primitives::{detailed_face_with_owners, Boolean2d};
use crate::boolean::merge::p4::{
    BooleanKernels, KernelManifoldIntersector, ManifoldIntersector, ManifoldKernelAdapter,
    ManifoldNotificationKeys,
};
use crate::error::primitive::PrimitiveFailure;
use crate::error::{EntityRef, Result, SolidError};
use crate::geom::attribute::AttributeStore;
use crate::geom::context::{Context, MarkLock, MetadataRelay};
use crate::geom::object::ObjectRef;
use crate::heal::stitch::p1::BorrowedStitchEdits;
use crate::kernel::Kernel;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::topology::brep::p4::stitch_faces_with_context;
use crate::topology::brep::p9::CurveIdentity;
use crate::topology::edge;
use crate::topology::edgeuse::p1 as eu;
use crate::topology::topology_traverser::{Entity, Marks};
use crate::topology::{Brep, EdgeId, FaceId};

fn remove_topology(
    k: &mut Kernel,
    a: &mut Brep,
    notifications: &mut edge::NotifyEnv<'_>,
) -> Result<()> {
    crate::topology::brep::p5::remove_topological_with_notifications(
        k,
        a,
        None,
        None,
        Some(notifications),
    )
}

/// Not upstream (#31849): deletes the faces [`remove_topology`] left without loops. A face
/// narrower than the tolerance between two of its edges has them glued into one by the
/// stitch, so its loop runs along each edge and back and is removed as bounding nothing,
/// or keeps no more than a vertex. Upstream keeps the face, and every later read of its loops
/// fails.
fn remove_faces_without_loops(
    k: &mut Kernel,
    a: &mut Brep,
    notifications: &mut edge::NotifyEnv<'_>,
) -> Result<()> {
    for face in crate::topology::brep::p1::faces(a, None)? {
        let without_edges = crate::topology::face::p2::loops(a, face, false, None)?.is_empty()
            || crate::query::api_queries::face_get_boundary_loops(a, face)
                .is_ok_and(|loops| loops.edge_counts.iter().all(|&n| n == 0));
        if without_edges {
            crate::topology::brep::p3::delete_face(
                k,
                a,
                notifications,
                &mut Marks::default(),
                face,
                crate::topology::brep::p3::DeleteFaceOptions::default(),
            )?;
        }
    }
    Ok(())
}

pub(super) fn finish(
    k: &mut Kernel,
    a: &mut Brep,
    b: &mut Brep,
    first: FaceId,
    operation: Boolean2d,
    result: &mut Option<Brep>,
    marks: (&mut Marks, &mut Marks),
    notifications: &mut edge::NotifyEnv<'_>,
    other_key_of: Option<&dyn Fn(EntityRef) -> ObjectRef>,
) -> Result<()> {
    // SmTopologyIntersector sTI(*pContext, pBrepA, pBrepB,
    // SM_ZONE_TO_APPROXTOL3D(dZoneTol3d), 20.0*SM_PI/180.0)
    let tolerance = crate::math::max2(a.tolerance(), b.tolerance());
    let key_of = notifications.key_of;
    let other_key_of = other_key_of.unwrap_or(key_of);
    let curve = |e: EdgeId, kind: i64| {
        Ok(ObjectRef {
            type_code: kind,
            ..key_of(EntityRef::Edge(e))
        })
    };
    let other_curve = |e: EdgeId, kind: i64| {
        Ok(ObjectRef {
            type_code: kind,
            ..other_key_of(EntityRef::Edge(e))
        })
    };
    let no_sources = |_| {
        Err(SolidError::invalid_input(
            OP,
            "Boolean2D propagates no region sources",
        ))
    };
    let keys = ManifoldNotificationKeys {
        primary: key_of,
        other: other_key_of,
        primary_curve: &curve,
        other_curve: &other_curve,
        source_lists: &no_sources,
        actual_curve_identities: false,
    };
    let attributes = &mut *notifications.attributes;
    let context = &mut notifications.context;
    KernelManifoldIntersector::with_notifications(keys, notifications.records, |ti| {
        ti.set_intersection_tolerances(tolerance / 2.0, 20.0 * crate::math::PI / 180.0);
        let session = Session {
            ti,
            attributes,
            context,
            key_of,
            other_key_of,
            alias_radius: tolerance / 2.0,
            curve: &curve,
        };
        finish_with(k, a, b, first, operation, result, marks, session)
    })
}

const OP: &str = "primitive::boolean_2d";
/// A coincident faceuse's face: a faceuse is made with its face, and the radial search
/// returns the faceuse of an edgeuse around the shared edge.
const FACEUSE_FACE: &str = "the radial search's coincident faceuse has no face, though a faceuse is made with its face and the search returns the faceuse of an edgeuse around the shared edge";
/// The covering face's surface: the covering face is the first face, whose surface
/// `boolean_2d` read before calling [`finish`], or the face this loop built on a surface.
const COVERING_SURFACE: &str = "the covering face has no surface, though it is the first face, whose surface boolean_2d read, or a face this loop built on a surface";

/// The local `SmTopologyIntersector` and the caller's notification state.
struct Session<'s, 'k, 'c> {
    ti: &'s mut ManifoldKernelAdapter<'k>,
    attributes: &'s mut AttributeStore,
    context: &'s mut Option<&'c mut Context>,
    key_of: &'s dyn Fn(EntityRef) -> ObjectRef,
    other_key_of: &'s dyn Fn(EntityRef) -> ObjectRef,
    /// The exact original intersection radius, before any IIR tolerance growth.
    alias_radius: f64,
    /// The primary operand's edge curve identities (for the stitch's split curves).
    curve: &'s dyn Fn(EdgeId, i64) -> Result<ObjectRef>,
}

impl Session<'_, '_, '_> {
    fn env(&mut self) -> edge::NotifyEnv<'_> {
        edge::NotifyEnv {
            records: &mut self.ti.records,
            attributes: &mut *self.attributes,
            context: self.context.as_deref_mut(),
            key_of: self.key_of,
        }
    }
}

/// A bounded witness for one already-selected pair, without geometry recovery.
fn proved_full_current_pair(
    k: &Kernel,
    a: &Brep,
    b: &Brep,
    pair: (EdgeId, EdgeId),
    session: &Session<'_, '_, '_>,
) -> Result<bool> {
    let Some(work) = session.context.as_deref().and_then(Context::proof_work) else {
        return Ok(false);
    };
    k.check_real_cancelled(OP)?;
    if !work.charge(Some(16)) {
        return Ok(false);
    }
    let proof = || -> Result<bool> {
        let (Some(ca), Some(cb)) = (edge::curve(a, pair.0)?, edge::curve(b, pair.1)?) else {
            return Ok(false);
        };
        ca.proved_together_with_work(
            k,
            &edge::interval(a, pair.0)?,
            (cb, &edge::interval(b, pair.1)?),
            session.alias_radius,
            &[],
            work,
        )
    };
    let result = proof();
    k.check_real_cancelled(OP)?;
    match result {
        Err(error) if error.is_cancelled() => Err(error),
        other => Ok(other.unwrap_or(false)),
    }
}

/// Optional proof of the already selected complete current pair, never a search.
fn proved_current_alias(
    k: &Kernel,
    a: &Brep,
    b: &Brep,
    pair: (EdgeId, EdgeId),
    session: &Session<'_, '_, '_>,
) -> Result<bool> {
    let Some(work) = session.context.as_deref().and_then(Context::proof_work) else {
        return Ok(false);
    };
    // Bound the two actual map lookups by the actual mate-map length.
    let cost = session
        .ti
        .merge
        .intersector
        .vertices
        .primary_to_other()
        .len()
        .checked_add(1)
        .and_then(|n| n.checked_mul(4))
        .and_then(|n| n.checked_add(24));
    k.check_real_cancelled(OP)?;
    if !work.charge(cost.and_then(|n| u64::try_from(n).ok())) {
        return Ok(false);
    }
    let proof = || -> Result<bool> {
        let (Some(a0), Some(a1)) = edge::start_end_vertices(a, pair.0)? else {
            return Ok(false);
        };
        let (Some(b0), Some(b1)) = edge::start_end_vertices(b, pair.1)? else {
            return Ok(false);
        };
        let mates = &session.ti.merge.intersector.vertices;
        let (Some(m0), Some(m1)) = (mates.other(a0), mates.other(a1)) else {
            return Ok(false);
        };
        if !((m0 == b0 && m1 == b1) || (m0 == b1 && m1 == b0)) {
            return Ok(false);
        }
        proved_full_current_pair(k, a, b, pair, session)
    };
    // Cancellation escapes; other query errors only decline this optional witness.
    // Original geometry and
    // both existing Copy status/error paths below remain unchanged.
    let result = proof();
    k.check_real_cancelled(OP)?;
    match result {
        Err(error) if error.is_cancelled() => Err(error),
        other => Ok(other.unwrap_or(false)),
    }
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn finish_with(
    k: &mut Kernel,
    a: &mut Brep,
    b: &mut Brep,
    first: FaceId,
    operation: Boolean2d,
    result: &mut Option<Brep>,
    marks: (&mut Marks, &mut Marks),
    mut session: Session<'_, '_, '_>,
) -> Result<()> {
    // fork c8f6a31 (WR-662): Boolean2D's Relate and DeleteFaces are SER.
    // intersect, merge, and relate the intersection geometry between the two topology graphs
    let relay = session
        .context
        .as_deref()
        .and_then(Context::proof_work)
        .cloned()
        .and_then(MetadataRelay::new);
    Context::with_metadata_relay(k, relay.clone(), |k| {
        session.ti.intersect_insert_relate(
            &mut BooleanKernels {
                primary: k,
                other: None,
            },
            a,
            b,
            session.attributes,
        )
    })?;
    if let (Some(relay), Some(context)) = (&relay, session.context.as_deref_mut()) {
        relay.drain_into(context);
    }
    let mut lock = MarkLock::new_pair(core::slice::from_mut(&mut k.context), 0, 0)?;
    let mark_a = lock.mark_type1();
    let mark_b = lock.mark_type2();
    let (marks_a, marks_b) = marks;
    let outcome = (|| {
        // get coincident edges, then coincident vertices
        let (edges, other_edges) = session.ti.common_edges(a, b)?;
        for (primary, other) in edges.iter().zip(&other_edges) {
            let alias = proved_current_alias(k, a, b, (*primary, *other), &session)?;
            let alias_pair = alias.then(|| {
                (
                    (session.key_of)(EntityRef::Edge(*primary)),
                    (session.other_key_of)(EntityRef::Edge(*other)),
                )
            });
            if let Some((alias_first, alias_second)) = alias_pair {
                crate::geom::object::report_boundary_edit(
                    session.context.as_deref_mut(),
                    crate::geom::object::BoundaryEdit::BeginAlias {
                        first: alias_first,
                        second: alias_second,
                    },
                );
            }
            let source_key = session.other_key_of;
            let target = (session.key_of)(EntityRef::Edge(*primary));
            let mut env = session.env();
            env.key_of = source_key;
            env.records.or_default(target.key);
            edge::notify(
                b,
                *other,
                &mut env,
                crate::geom::object::NotifyOperation::Copy,
                [Some(target), None, None],
            )?;
            let target_other = (session.other_key_of)(EntityRef::Edge(*other));
            let mut env = session.env();
            env.records.or_default(target_other.key);
            edge::notify(
                a,
                *primary,
                &mut env,
                crate::geom::object::NotifyOperation::Copy,
                [Some(target_other), None, None],
            )?;
            if let Some((alias_first, alias_second)) = alias_pair {
                crate::geom::object::report_boundary_edit(
                    session.context.as_deref_mut(),
                    crate::geom::object::BoundaryEdit::CommitAlias {
                        first: alias_first,
                        second: alias_second,
                    },
                );
            }
            marks_a.mark(k, Entity::Edge(*primary), mark_a);
            marks_b.mark(k, Entity::Edge(*other), mark_b);
        }
        let (vertices, other_vertices) = session.ti.common_vertices(a, b)?;
        for (primary, other) in vertices.iter().zip(&other_vertices) {
            marks_a.mark(k, Entity::Vertex(*primary), mark_a);
            marks_b.mark(k, Entity::Vertex(*other), mark_b);
        }
        // The primary side propagates a failed radial-sector status; the other
        // side skips it. Mark each face BEFORE the radial query, as upstream.
        for (&primary, &other) in edges.iter().zip(&other_edges) {
            for edgeuse in edge::edgeuses(a, primary, None, None)?
                .into_iter()
                .step_by(2)
            {
                let face = eu::face(a, edgeuse)?
                    .ok_or_else(|| SolidError::primitive(OP, PrimitiveFailure::EdgeWithoutFace))?;
                if marks_a.is_marked(k, Entity::Face(face), mark_a) {
                    continue;
                }
                marks_a.mark(k, Entity::Face(face), mark_a);
                let sector = edge::find_radial_sector_between(
                    k,
                    b,
                    other,
                    Some(a),
                    edgeuse,
                    None,
                    OrientType::Same,
                    None,
                )?;
                if let Some(faceuse) = sector.coincident_faceuse {
                    let mate = eu::faceuse_face(b, faceuse)?
                        .ok_or_else(|| SolidError::primitive_broken_link(OP, FACEUSE_FACE))?;
                    marks_b.mark(k, Entity::Face(mate), mark_b);
                    // sTI.Relate(pF,pOFace), its status unchecked
                    session.ti.relate_faces(a, face, b, mate)?;
                }
            }
            for edgeuse in edge::edgeuses(b, other, None, None)?.into_iter().step_by(2) {
                let face = eu::face(b, edgeuse)?
                    .ok_or_else(|| SolidError::primitive(OP, PrimitiveFailure::EdgeWithoutFace))?;
                if marks_b.is_marked(k, Entity::Face(face), mark_b) {
                    continue;
                }
                marks_b.mark(k, Entity::Face(face), mark_b);
                let sector = match edge::find_radial_sector_between(
                    k,
                    a,
                    primary,
                    Some(b),
                    edgeuse,
                    None,
                    OrientType::Same,
                    None,
                ) {
                    Ok(value) => value,
                    Err(e) if e.is_unported_or_cancelled() => return Err(e),
                    Err(_) => continue,
                };
                if let Some(faceuse) = sector.coincident_faceuse {
                    let mate = eu::faceuse_face(a, faceuse)?
                        .ok_or_else(|| SolidError::primitive_broken_link(OP, FACEUSE_FACE))?;
                    marks_a.mark(k, Entity::Face(mate), mark_a);
                    session.ti.relate_faces(a, mate, b, face)?;
                }
            }
        }
        let mut delete = Vec::new();
        for face in crate::topology::brep::p1::faces(a, None)? {
            // sTI.GetOtherMate(pF)
            let common = session.ti.face_mate(face).is_some();
            if matches!(operation, Boolean2d::ExclusiveOr | Boolean2d::Difference) && common
                || operation == Boolean2d::Intersection && !common
            {
                delete.push(face);
            }
        }
        // Keep the original A faces until every B classification/copy is done.
        let mut covering = first;
        for face in crate::topology::brep::p1::faces(b, None)? {
            // sTI.GetBrepMate(pOFace)
            let common = session.ti.merge.intersector.faces.primary(face).is_some();
            if matches!(
                operation,
                Boolean2d::ExclusiveOr | Boolean2d::Union | Boolean2d::Merge
            ) && !common
            {
                let boundary = crate::topology::face::p2::create_curves_from_face(
                    k,
                    b,
                    face,
                    OrientType::Same,
                    true,
                    false,
                )?;
                let original = a
                    .face(covering)?
                    .surface
                    .as_ref()
                    .ok_or_else(|| SolidError::primitive_broken_link(OP, COVERING_SURFACE))?;
                let surface = if original.owner().is_some() {
                    original.copy(k)?
                } else {
                    original.clone_for_evaluation()?
                };
                let domain = surface.natural_uv_domain_with_nurb(k)?;
                let source_edges = boundary.edges.clone();
                let mut owners = Vec::new();
                covering = detailed_face_with_owners(
                    k,
                    a,
                    a.infinite_region(),
                    boundary,
                    surface,
                    domain,
                    &mut session.env(),
                    &mut owners,
                )?;
                for (source, target) in source_edges
                    .into_iter()
                    .zip(owners)
                    .filter_map(|(source, target)| target.map(|target| (source, target)))
                {
                    // A newly owned slot is not by itself a whole-source
                    // certificate: copy/trim may have changed its native curve.
                    let copied = proved_full_current_pair(k, a, b, (target, source), &session)?;
                    let source_key = session.other_key_of;
                    let target = (session.key_of)(EntityRef::Edge(target));
                    let mut env = session.env();
                    env.key_of = source_key;
                    env.records.or_default(target.key);
                    edge::notify(
                        b,
                        source,
                        &mut env,
                        crate::geom::object::NotifyOperation::Copy,
                        [Some(target), None, None],
                    )?;
                    // Both the actual new owner and the bounded complete-current
                    // pair witness are required. Generic Copy remains unchanged.
                    if copied {
                        crate::geom::object::report_boundary_edit(
                            env.context.as_deref_mut(),
                            crate::geom::object::BoundaryEdit::Copied {
                                source: source_key(EntityRef::Edge(source)),
                                target,
                            },
                        );
                    }
                }
            }
        }
        // sTI.DeleteFaces(sDelFaces), its status unchecked
        Context::with_metadata_relay(k, relay.clone(), |k| {
            session.ti.delete_faces(
                &mut BooleanKernels {
                    primary: k,
                    other: None,
                },
                a,
                session.attributes,
                &delete,
                None,
            )
        })?;
        if let (Some(relay), Some(context)) = (&relay, session.context.as_deref_mut()) {
            relay.drain_into(context);
        }
        if operation != Boolean2d::Merge {
            // pBrepA->StitchFaces(pBrepA->GetTolerance()): its glues notify A's own
            // objects, so it runs on the caller's notification state
            let tolerance = a.tolerance();
            let curve = session.curve;
            let mut env = session.env();
            let mut edits = BorrowedStitchEdits {
                env: &mut env,
                curve_identity: CurveIdentity::Checked(curve),
            };
            stitch_faces_with_context(k, a, tolerance, None, false, None, Some(&mut edits))?;
            remove_topology(k, a, &mut session.env())?;
            remove_faces_without_loops(k, a, &mut session.env())?;
        }
        *result = Some(core::mem::take(a));
        *b = Brep::new();
        Ok(())
    })();
    lock.release(core::slice::from_mut(&mut k.context))?;
    outcome
}
