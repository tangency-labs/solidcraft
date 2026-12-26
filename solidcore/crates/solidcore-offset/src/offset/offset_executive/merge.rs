//! The merge path of `SmOffsetExecutive::PiecewiseMerge`: the merge B-rep and its
//! `SmMerge::PiecewiseMerge` over the offset temporary.
//!
//! Upstream: `source/SMLib/src/SmOffsetExecutive.cpp` (2429–2474).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | `merge_offset` (crate) | `new SmBrep()`, `SetTolerance`, `SmMerge sMerge(..)`, `sMerge.PiecewiseMerge(&sNoSSI, TRUE, TRUE, pResult)` |
//! | `OffsetMergeIdentities` (private) | the addresses of the offset temporary, the merge B-rep and the merge's stand-alone face B-reps |
//!
//! Deviations: the merge runs in a [`SweepStore`] over the caller's records and
//! attributes, which owns the merge session (`SmMerge`'s engine and its stand-alone
//! face B-reps). The offset temporary keeps the caller's result identities (its
//! B-rep key, topology, curve and source-list keys); the merge B-rep and the face
//! B-reps take the caller's [`SweepIdentities`] for the store handles they receive
//! (the temporary is handle 0). The no-SSI relation names surfaces by the merge's
//! surface identity ([`KernelManifoldIntersector::surface_identity`]) instead of
//! surface pointers. The temporary returns to the executive on every exit, as
//! `m_pOffsetBrep` stays alive upstream. The merged B-rep's attribute lists move to the
//! result identities, under which the callers go on (the temporary's are cleared). Far from
//! the origin the temporary moves near it once for the whole merge, and it and the merged B-rep
//! move back, where each of the merge's booleans moved both of its operands there and back
//! (`offset_frame`). No recursion.

use std::collections::{BTreeMap, BTreeSet};

use crate::boolean::merge::p1::temporary_shift_of_box;
use crate::boolean::merge::p4::{untransform_self_intersection_point, KernelManifoldIntersector};
use crate::curve::curve::Curve;
use crate::error::{EntityRef, Result, SolidError};
use crate::geom::attribute::{AttributeStore, ObjectKey};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::certified::gamma;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent3d::Extent3d;
use crate::geom::object::ObjectRef;
use crate::geom::tol::Relation;
use crate::geom::vector3d::Vec3;
use crate::kernel::Kernel;
use crate::math::{Point3, PI};
use crate::query::brep::{calculate_bounding_box, BoundingBoxOptions};
use crate::query::edge::closest_point;
use crate::sweep::topology_sweep::access::SweepAccess;
use crate::sweep::topology_sweep::store::{SweepIdentities, SweepStore};
use crate::topology::brep::p1 as bp1;
use crate::topology::brep::p2 as bp2;
use crate::topology::brep::p3 as bp3;
use crate::topology::brep::p5 as bp5;
use crate::topology::edgeuse::p3::TemporaryMove;
use crate::topology::{edge, vertex, Brep, BrepId, EdgeId, FaceId, RegionId, VertexId};

use super::p2::OffsetNotifications;

const OP: &str = "offset::offset_executive::merge";

/// The store handle of the offset temporary (the first body the store receives).
const OFFSET: BrepId = BrepId::from_index(0);

/// Identities of the merge's bodies: the offset temporary's are the caller's result
/// identities, every later body's those of the caller's merge resolver.
struct OffsetMergeIdentities<'a> {
    result_brep: ObjectRef,
    result_key_of: &'a dyn Fn(EntityRef) -> ObjectRef,
    result_curve_ref: &'a dyn Fn(EdgeId, i64) -> ObjectRef,
    boolean_source_lists: &'a dyn Fn(bool, RegionId) -> [ObjectRef; 2],
    bodies: &'a dyn SweepIdentities,
}

impl SweepIdentities for OffsetMergeIdentities<'_> {
    fn topology(&self, brep: BrepId, entity: EntityRef) -> ObjectRef {
        if brep != OFFSET {
            return self.bodies.topology(brep, entity);
        }
        match entity {
            EntityRef::Brep(_) => self.result_brep,
            _ => (self.result_key_of)(entity),
        }
    }
    fn owned_auxiliary_objects(&self, brep: BrepId, model: &Brep) -> Vec<ObjectKey> {
        if brep == OFFSET {
            // the caller's registry keeps the temporary's objects
            Vec::new()
        } else {
            self.bodies.owned_auxiliary_objects(brep, model)
        }
    }
    fn curve(&self, brep: BrepId, edge: EdgeId, curve: &Curve) -> ObjectRef {
        if brep == OFFSET {
            (self.result_curve_ref)(edge, curve.type_code())
        } else {
            self.bodies.curve(brep, edge, curve)
        }
    }
    fn new_curve(&self, brep: BrepId, edge: EdgeId, type_code: i64) -> Result<ObjectRef> {
        if brep == OFFSET {
            Ok((self.result_curve_ref)(edge, type_code))
        } else {
            self.bodies.new_curve(brep, edge, type_code)
        }
    }
    fn source_lists(&self, brep: BrepId, region: RegionId) -> Result<[ObjectRef; 2]> {
        if brep == OFFSET {
            Ok((self.boolean_source_lists)(true, region))
        } else {
            self.bodies.source_lists(brep, region)
        }
    }
}

/// The merge path's tail (cpp:2453–2474): a new merge B-rep with `tolerance` (the
/// original's) and editing enabled, then `SmMerge(ctx, merge, offset, tolerance,
/// 20°)` and `PiecewiseMerge(&no_ssi, TRUE, TRUE)`. `no_ssi` relates faces of
/// `offset` whose surfaces need no intersection, and the faces `first` merge before the others.
/// Returns the merged B-rep and hands
/// `offset` back (upstream keeps `m_pOffsetBrep` for its caller to delete), also
/// when the merge fails.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] without the caller's merge identities
/// ([`OffsetNotifications::merge_identities`]); those of the store and of
/// [`crate::boolean::merge::p3::piecewise_merge`].
pub(crate) fn merge_offset(
    kernel: &mut Kernel,
    offset: Brep,
    tolerance: f64,
    no_ssi: &Relation<FaceId, FaceId>,
    first: &[FaceId],
    notifications: &mut OffsetNotifications<'_>,
) -> (Result<Brep>, Option<Brep>) {
    merge_offset_after(
        kernel,
        offset,
        tolerance,
        no_ssi,
        first,
        notifications,
        unify_coincident_vertex_tolerances,
    )
}

/// [`merge_offset`] with `unify` as the step that evens out the corner tolerances before the
/// faces merge.
fn merge_offset_after(
    kernel: &mut Kernel,
    mut offset: Brep,
    tolerance: f64,
    no_ssi: &Relation<FaceId, FaceId>,
    first: &[FaceId],
    notifications: &mut OffsetNotifications<'_>,
    unify: impl FnOnce(&Kernel, &mut Brep) -> Result<()>,
) -> (Result<Brep>, Option<Brep>) {
    let Some(bodies) = notifications.merge_identities else {
        return (
            Err(SolidError::invalid_input(
                OP,
                "a merging PiecewiseMerge needs the caller's merge identities",
            )),
            Some(offset),
        );
    };
    // sNoSSI over the merge's surface identities, in the relation's own order
    let mut skip: Relation<ObjectRef, ObjectRef> = Relation::default();
    let related = (|| {
        for a in no_ssi.all_firsts() {
            let sa = KernelManifoldIntersector::surface_identity(&offset, a)?;
            for b in no_ssi.seconds(a) {
                let sb = KernelManifoldIntersector::surface_identity(&offset, b)?;
                skip.relate_pair(sa, sb)?;
            }
        }
        first
            .iter()
            .map(|&face| KernelManifoldIntersector::surface_identity(&offset, face))
            .collect::<Result<Vec<ObjectRef>>>()
    })();
    let first = match related {
        Ok(first) => first,
        Err(error) => return (Err(error), Some(offset)),
    };

    let identities = OffsetMergeIdentities {
        result_brep: notifications.result_brep,
        result_key_of: notifications.result_key_of,
        result_curve_ref: notifications.result_curve_ref,
        boolean_source_lists: notifications.boolean_source_lists,
        bodies,
    };
    // the temporary carries the reserved result key (allocate_offset_brep); check it
    // before the store takes the body
    if offset.key() != notifications.result_brep.key {
        return (
            Err(SolidError::invalid_input(
                OP,
                "the offset temporary does not carry the reserved result key",
            )),
            Some(offset),
        );
    }
    // the step only prepares the merge: where it cannot answer, the faces merge with the
    // tolerances they came with; a stop the caller asked for still stops the offset
    match unify(kernel, &mut offset) {
        Err(error) if error.is_cancelled() => return (Err(error), Some(offset)),
        Ok(()) | Err(_) => {}
    }
    let frame = match offset_frame(kernel, &offset) {
        Ok(frame) => frame,
        Err(error) => return (Err(error), Some(offset)),
    };
    let scale = frame.map_or(0.0, Vec3::max_dimension);
    let (result, offset) = kernel.with_origin_shift(scale, |kernel| {
        let mut next_handle = 0;
        let mut store = SweepStore::new(
            &identities,
            &mut *notifications.records,
            &mut *notifications.attributes,
            &mut next_handle,
        );
        let context = match store.register_kernel(kernel) {
            Ok(context) => context,
            Err(error) => return (Err(error), Some(offset)),
        };
        let offset_id = match store.adopt_brep(context, offset) {
            Ok(id) => id,
            // only exhausted store handles remain here (the key was checked above); the
            // refused body is dropped with the store
            Err(error) => return (Err(error), None),
        };
        let mut offset_move = TemporaryMove::default();
        let away = match frame {
            Some(shift) => translate_body(&mut store, offset_id, shift, Some(&mut offset_move)),
            None => Ok(()),
        };
        // (a move away that failed is not undone, as the boolean's own)
        let back = frame.filter(|_| away.is_ok()).map(|shift| -shift);
        let result = away.and_then(|()| {
            // SmBrep *pMergedOffset = new SmBrep(); SetTolerance(original tolerance);
            // m_bEditingEnabled = TRUE
            let merged = store.create_brep(context)?;
            store.with_brep_mut(merged, |k, b, _, _| {
                bp2::set_tolerance(k, b, tolerance, true, true)?;
                b.set_editing_enabled(true);
                Ok(())
            })?;
            let merge_tol = store.brep(merged)?.tolerance();
            let angle_tol = 20.0 * PI / 180.0;
            let result =
                store.with_merge(merged, merged, offset_id, merge_tol, angle_tol, |s, id| {
                    s.piecewise_merge_skipping(id, Some(&skip), &first, true, true)
                })?;
            if let Some(shift) = back {
                translate_body(&mut store, result, shift, None)?;
            }
            Ok((result, store.take_brep(result)?))
        });
        // whatever came of the merge, the temporary goes back to where its caller had it
        let returned = match back {
            Some(shift) => translate_body(&mut store, offset_id, shift, Some(&mut offset_move)),
            None => Ok(()),
        };
        // m_pOffsetBrep still exists here; the caller cleans it up
        let offset = store.take_brep(offset_id).ok();
        drop(store);
        (returned.and(result), offset)
    });
    let result = result.map_err(|error| {
        let back = frame.map(|shift| translation(-shift));
        untransform_self_intersection_point(error, back.as_ref())
    });
    let result = result.and_then(|(id, merged)| {
        rename_merged_attributes(
            notifications.attributes,
            &merged,
            &|e| identities.topology(id, e),
            offset.as_ref(),
            notifications.result_key_of,
        )?;
        Ok(merged)
    });
    (result, offset)
}

/// (Not upstream, solidcraft#38874.) The translation the whole merge of `offset` runs under: the
/// one the boolean's temporary shift ([`temporary_shift_of_box`]) picks for its box, or `None`
/// near the origin.
///
/// The merge runs two booleans for each face, one against the whole of `offset` and one into
/// the body merged so far. Far from the origin each of them moved both operands to the origin
/// and back, so the vertices moved grew with the square of the number of faces. Every operand
/// lies inside `offset`'s box (within the tolerances), so once `offset` has moved, the center of
/// a boolean's operands is at most about half the box's diagonal from the origin, and no
/// boolean of an offset well under twice the threshold across moves anything
/// (`construction::arrangement::arrangement_frame` is the same rule for the arrangement).
///
/// # Errors
///
/// Those of the box query.
fn offset_frame(kernel: &Kernel, offset: &Brep) -> Result<Option<Vec3>> {
    let bbox = calculate_bounding_box(kernel, offset, BoundingBoxOptions::default())?;
    Ok(temporary_shift_of_box(&bbox))
}

/// The placement that translates by `shift`.
fn translation(shift: Vec3) -> Axis2Placement {
    let mut placement = Axis2Placement::IDENTITY;
    placement.translate(shift);
    placement
}

/// Translates `body` of `store` by `shift`, notified under the store's identities, as the
/// boolean's temporary shift moves an operand: every object has its record, and tolerances stay.
/// With `kept`, one of the two moves of a temporary move ([`bp5::transform_temporarily`]), which
/// brings back what nothing changed in between bit for bit.
///
/// # Errors
///
/// Those of the transform.
fn translate_body(
    store: &mut SweepStore<'_>,
    body: BrepId,
    shift: Vec3,
    kept: Option<&mut TemporaryMove>,
) -> Result<()> {
    let placement = translation(shift);
    store.with_brep_mut(body, |k, b, _, env| {
        bp3::seed_records(env.records, b, env.key_of);
        match kept {
            Some(kept) => bp5::transform_temporarily(k, b, &placement, None, true, Some(env), kept),
            None => bp5::transform_with_notifications(k, b, &placement, None, true, Some(env)),
        }
    })
}

/// (not upstream, solidcraft#32440) Whether the merge left two edges of `result` in one place:
/// both run between the same two points, and the middle of one lies on the other, all within
/// `tol`. The faces on the two edges are then not joined to each other there, so a region they
/// should bound together is open.
///
/// # Errors
///
/// Those of the topology queries, the evaluations and the point solves, and the cancel token.
pub(super) fn leaves_doubled_edge(kernel: &Kernel, result: &Brep, tol: f64) -> Result<bool> {
    let mut seen: Vec<(EdgeId, [Point3; 2])> = Vec::new();
    for e in bp1::edges(result, None)? {
        kernel.check_cancelled(OP)?;
        let record = result.edge(e)?;
        let Some(curve) = record.curve.as_ref() else {
            continue;
        };
        let span = record.interval;
        let start = curve.evaluate_point(kernel, span.min())?;
        let end = curve.evaluate_point(kernel, span.max())?;
        let middle = curve.evaluate_point(kernel, span.evaluate(0.5))?;
        for &(other, [a, b]) in &seen {
            let same_ends = (start.distance(a) <= tol && end.distance(b) <= tol)
                || (start.distance(b) <= tol && end.distance(a) <= tol);
            if same_ends
                && closest_point(kernel, result, other, middle)?.is_some_and(|p| p.distance <= tol)
            {
                return Ok(true);
            }
        }
        seen.push((e, [start, end]));
    }
    Ok(false)
}

/// (not upstream: upstream's attributes stay on the objects.) The merged B-rep takes
/// the offset temporary's place as the offset's result, which its callers notify under
/// the result identities: the attribute lists of its objects (under the merge's
/// `merged_key_of`) move to `result_key_of`'s names of them, and those of the
/// temporary's objects (the same names) are cleared first, as when upstream's
/// executive deletes `m_pOffsetBrep` (dependent attributes die with their last user).
fn rename_merged_attributes(
    attributes: &mut AttributeStore,
    merged: &Brep,
    merged_key_of: &dyn Fn(EntityRef) -> ObjectRef,
    offset: Option<&Brep>,
    result_key_of: &dyn Fn(EntityRef) -> ObjectRef,
) -> Result<()> {
    let renamed: BTreeMap<ObjectKey, ObjectKey> = super::attributes::live_entities(merged)
        .into_iter()
        .map(|e| (merged_key_of(e).key, result_key_of(e).key))
        .collect();
    let gone: BTreeSet<ObjectKey> = offset
        .map(super::attributes::live_entities)
        .unwrap_or_default()
        .into_iter()
        .map(|e| result_key_of(e).key)
        .collect();
    attributes.retain_rekeyed(&|key| match renamed.get(&key) {
        Some(&new) => Some(new),
        None if gone.contains(&key) => None,
        None => Some(key),
    })
}

/// Whether raising a vertex to `want` keeps its ball clear of a far entity at `other_tol`
/// across a distance lower bound `apart` (NaN returns `false`).
fn stays_clear(want: f64, other_tol: f64, apart: f64) -> bool {
    want + other_tol < apart
}

/// Grid cell index for coordinate `coord` at cell width `cell`, or `None` if `coord / cell`
/// is not finite or lies outside a safe integer range for neighbour offsets.
fn cell_coord(coord: f64, cell: f64) -> Option<i64> {
    // Guard against i64 overflow (including +/-1 neighbour steps); 2^52 stays exact in f64.
    const LIMIT: f64 = 4_503_599_627_370_496.0;
    let q = (coord / cell).floor();
    if q.is_finite() && (-LIMIT..=LIMIT).contains(&q) {
        Some(q as i64)
    } else {
        None
    }
}

/// Certified lower bound on the distance from `p` to the axis-aligned box `bx`.
fn point_to_box_lower_bound(p: Point3, bx: &Extent3d) -> f64 {
    let mn = bx.min;
    let mx = bx.max;
    let clamped = Point3::new(
        p.x.max(mn.x).min(mx.x),
        p.y.max(mn.y).min(mx.y),
        p.z.max(mn.z).min(mx.z),
    );
    p.distance(clamped) - gamma(8) * (p.length() + clamped.length())
}

/// Proves by box subdivision over `interval` that every point of `curve` lies strictly farther
/// than `reach` from `p`. Returns `false` if any piece cannot be proved clear within the box
/// budget.
fn point_clears_curve(
    kernel: &Kernel,
    p: Point3,
    curve: &Curve,
    interval: Extent1d,
    reach: f64,
) -> Result<bool> {
    const MAX_BOXES: usize = 64;
    let mut stack = vec![interval];
    let mut boxes = 0usize;
    while let Some(ivl) = stack.pop() {
        kernel.check_cancelled(OP)?;
        let Some(bx) = curve.certified_bounding_box(kernel, &ivl)? else {
            return Ok(false);
        };
        if !bx.is_defined() {
            return Ok(false);
        }
        if point_to_box_lower_bound(p, &bx) > reach {
            continue;
        }
        boxes += 1;
        let mid = 0.5 * (ivl.min() + ivl.max());
        if boxes >= MAX_BOXES || !(mid > ivl.min() && mid < ivl.max()) {
            return Ok(false);
        }
        stack.push(Extent1d::from_min_max(ivl.min(), mid));
        stack.push(Extent1d::from_min_max(mid, ivl.max()));
    }
    Ok(true)
}

/// Checks that raising `vid` to `want` keeps its ball clear of every other vertex and every
/// non-incident edge on each face `vid` bounds, using `applied` tolerances for vertices already
/// accepted and stored tolerances for the rest.
fn vertex_raise_stays_clear(
    kernel: &Kernel,
    offset: &Brep,
    vid: VertexId,
    want: f64,
    faces: &BTreeSet<FaceId>,
    applied: &BTreeMap<VertexId, f64>,
) -> Result<bool> {
    let v = offset.vertex(vid)?;
    let mut checked_verts = BTreeSet::new();
    let mut checked_edges = BTreeSet::new();
    for &fid in faces {
        kernel.check_cancelled(OP)?;
        let face = offset.face(fid)?;
        for &lid in &face.loops {
            let lp = offset.loop_(lid)?;
            for &eu in &lp.edges {
                let eid = eu.edge;
                if !checked_edges.insert(eid) {
                    continue;
                }
                let start = edge::start_vertex(offset, eid)?;
                let end = edge::end_vertex(offset, eid)?;
                let incident = start == Some(vid) || end == Some(vid);
                for other_id in [start, end].into_iter().flatten() {
                    if other_id == vid || !checked_verts.insert(other_id) {
                        continue;
                    }
                    let other_v = offset.vertex(other_id)?;
                    let apart = v.point.distance(other_v.point)
                        - gamma(8) * (v.point.length() + other_v.point.length());
                    let other_tol = applied.get(&other_id).copied().unwrap_or(other_v.tolerance);
                    if !stays_clear(want, other_tol, apart) {
                        return Ok(false);
                    }
                }
                if !incident {
                    let ed = offset.edge(eid)?;
                    let Some(curve) = ed.curve.as_ref() else {
                        return Ok(false);
                    };
                    if !point_clears_curve(
                        kernel,
                        v.point,
                        curve,
                        ed.interval,
                        want + ed.tolerance,
                    )? {
                        return Ok(false);
                    }
                }
            }
        }
    }
    Ok(true)
}

/// (Not upstream, solidcraft#35124.) Before [`piecewise_merge_skipping`] merges the
/// unmerged faces of `offset` one at a time, faces meeting at the same offset corner
/// carry separate copies of that vertex, which can hold different tolerances (for
/// example when an extended wall face's edges took a wider drop tolerance while a
/// neighbouring planar floor kept the body's). Merging in arbitrary face order then
/// makes whether that corner absorbs a nearby tangent crossing depend on which face
/// is merged first. Raising each copy to the largest tolerance held at that corner
/// (without chaining across corners and only when clear of every other vertex and
/// non-incident edge on its own faces at the applied tolerances) gives every face
/// meeting the corner the same tolerance before any merge runs.
fn unify_coincident_vertex_tolerances(kernel: &Kernel, offset: &mut Brep) -> Result<()> {
    let body_tol = offset.tolerance();
    if !(body_tol.is_finite() && body_tol > 0.0) {
        return Ok(());
    }
    let mut entries = Vec::new();
    let mut min_tol = f64::INFINITY;
    let mut max_tol = 0.0_f64;
    for &vid in offset.vertex_list() {
        kernel.check_cancelled(OP)?;
        let Ok(v) = offset.vertex(vid) else {
            continue;
        };
        if !(v.point.x.is_finite()
            && v.point.y.is_finite()
            && v.point.z.is_finite()
            && v.tolerance.is_finite()
            && v.tolerance > 0.0)
        {
            continue;
        }
        let faces: BTreeSet<FaceId> = vertex::faces(offset, vid)?.into_iter().collect();
        if faces.is_empty() {
            continue;
        }
        min_tol = min_tol.min(v.tolerance);
        max_tol = max_tol.max(v.tolerance);
        entries.push((vid, v.point, v.tolerance, faces));
    }
    // Equal tolerances everywhere: no vertex can take a larger tolerance from a neighbour.
    if entries.len() < 2 || max_tol <= min_tol {
        return Ok(());
    }

    let mut grid: BTreeMap<(i64, i64, i64), Vec<usize>> = BTreeMap::new();
    let mut ungridded = Vec::new();
    for (idx, (_, p, _, _)) in entries.iter().enumerate() {
        kernel.check_cancelled(OP)?;
        if let (Some(cx), Some(cy), Some(cz)) = (
            cell_coord(p.x, body_tol),
            cell_coord(p.y, body_tol),
            cell_coord(p.z, body_tol),
        ) {
            grid.entry((cx, cy, cz)).or_default().push(idx);
        } else {
            ungridded.push(idx);
        }
    }

    let mut target: BTreeMap<VertexId, f64> = BTreeMap::new();
    let mut record_pair = |i: usize, j: usize| {
        let (Some((vi, pi, ti, fi)), Some((vj, pj, tj, fj))) = (entries.get(i), entries.get(j))
        else {
            return;
        };
        if !fi.is_disjoint(fj) {
            return;
        }
        if pi.distance(*pj) <= body_tol {
            if *tj > *ti {
                let entry = target.entry(*vi).or_insert(*ti);
                *entry = entry.max(*tj);
            }
            if *ti > *tj {
                let entry = target.entry(*vj).or_insert(*tj);
                *entry = entry.max(*ti);
            }
        }
    };

    for (&(cx, cy, cz), bucket) in &grid {
        kernel.check_cancelled(OP)?;
        for &i in bucket {
            for dx in -1..=1 {
                for dy in -1..=1 {
                    for dz in -1..=1 {
                        let Some(neighbours) = grid.get(&(cx + dx, cy + dy, cz + dz)) else {
                            continue;
                        };
                        for &j in neighbours {
                            kernel.check_cancelled(OP)?;
                            if j > i {
                                record_pair(i, j);
                            }
                        }
                    }
                }
            }
        }
    }
    for &i in &ungridded {
        kernel.check_cancelled(OP)?;
        for j in 0..entries.len() {
            kernel.check_cancelled(OP)?;
            if j != i && (j > i || !ungridded.contains(&j)) {
                record_pair(i, j);
            }
        }
    }
    if target.is_empty() {
        return Ok(());
    }

    let face_map: BTreeMap<VertexId, BTreeSet<FaceId>> = entries
        .into_iter()
        .map(|(vid, _, _, faces)| (vid, faces))
        .collect();
    // Accept raises in deterministic VertexId order against already-accepted tolerances so every
    // accepted vertex stays clear of every other vertex and non-incident edge at the tolerances
    // that are actually applied, without a rejected vertex blocking a valid neighbour raise.
    let mut applied: BTreeMap<VertexId, f64> = BTreeMap::new();
    for (vid, want) in target {
        kernel.check_cancelled(OP)?;
        let v = offset.vertex(vid)?;
        if !(want > v.tolerance && want.is_finite()) {
            continue;
        }
        let Some(faces) = face_map.get(&vid) else {
            continue;
        };
        if vertex_raise_stays_clear(kernel, offset, vid, want, faces, &applied)? {
            applied.insert(vid, want);
        }
    }
    for (vid, want) in applied {
        vertex::set_tolerance(offset, vid, want, true, false)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::line::Line;
    use crate::topology::brep::p2::ArenaNotifyState;
    use crate::topology::brep::p3::new_brep;
    use crate::topology::brep::p8::{create_planar_face_with_3d_curves, FaceBuildEnv};
    use crate::topology::loopuse::notify_ref;
    use crate::topology::topology_traverser::Marks;

    fn add_quad(k: &mut Kernel, b: &mut Brep, pts: [Point3; 4]) -> FaceId {
        let mut state = ArenaNotifyState::default();
        let mut marks = Marks::default();
        let curves: Vec<Curve> = (0..4)
            .map(|i| Curve::from(Line::from_points(pts[i], pts[(i + 1) % 4], 3)))
            .collect();
        let tol = b.tolerance();
        let mut env = state.env(None);
        let this_face = |f: FaceId| notify_ref(EntityRef::Face(f));
        let mut fenv = FaceBuildEnv {
            env: &mut env,
            marks: &mut marks,
            this_face: &this_face,
        };
        let made = create_planar_face_with_3d_curves(k, b, None, &curves, tol, &mut fenv).unwrap();
        b.refresh_cached_topology();
        made.unwrap()
    }

    fn vertex_at(b: &Brep, face: FaceId, p: Point3) -> VertexId {
        let mut found = None;
        for &v in b.vertex_list() {
            let faces = vertex::faces(b, v).unwrap();
            if faces.contains(&face) && b.vertex(v).unwrap().point.distance(p) < 1e-9 {
                found = Some(v);
                break;
            }
        }
        found.unwrap()
    }

    /// The six loose faces of a unit cube merged by [`merge_offset_after`] with `unify`.
    fn merge_loose_cube(unify: impl FnOnce(&Kernel, &mut Brep) -> Result<()>) -> Result<Brep> {
        use super::super::attributes;
        use crate::geom::attribute::AttributeStore;
        use crate::topology::brep::p3::rebind_geometry_owners;
        use crate::topology::{BrepId, NamingScheme};

        let mut k = Kernel::default();
        let mut b = new_brep(&mut k, 10.0, 1e-5).unwrap();
        bp2::set_tolerance(&k, &mut b, 1e-5, false, true).unwrap();
        b.set_editing_enabled(true);
        let p = |x: f64, y: f64, z: f64| Point3::new(x, y, z);
        for quad in [
            [p(0., 0., 0.), p(0., 1., 0.), p(1., 1., 0.), p(1., 0., 0.)],
            [p(0., 0., 1.), p(1., 0., 1.), p(1., 1., 1.), p(0., 1., 1.)],
            [p(0., 0., 0.), p(1., 0., 0.), p(1., 0., 1.), p(0., 0., 1.)],
            [p(0., 1., 0.), p(0., 1., 1.), p(1., 1., 1.), p(1., 1., 0.)],
            [p(0., 0., 0.), p(0., 0., 1.), p(0., 1., 1.), p(0., 1., 0.)],
            [p(1., 0., 0.), p(1., 1., 0.), p(1., 1., 1.), p(1., 0., 1.)],
        ] {
            add_quad(&mut k, &mut b, quad);
        }
        // the faces and their geometry named by the result identities, as the offset names its own
        rebind_geometry_owners(&mut b, notify_ref, attributes::result_key).unwrap();
        b.set_naming(NamingScheme::Caller);
        let result_brep = attributes::result_key(EntityRef::Brep(BrepId::from_index(0)));
        b.set_key(result_brep.key);
        let mut records = attributes::simple_records(&b);
        let mut store = AttributeStore::default();
        let mut notifications = OffsetNotifications {
            records: &mut records,
            attributes: &mut store,
            original_key_of: &attributes::original_key,
            result_key_of: &attributes::result_key,
            original_curve_ref: &attributes::original_curve,
            result_curve_ref: &attributes::result_curve,
            boolean_source_lists: &attributes::source_lists,
            result_brep,
            merge_identities: Some(&attributes::SimpleIdentities),
        };
        let none = Relation::default();
        merge_offset_after(&mut k, b, 1e-5, &none, &[], &mut notifications, unify).0
    }

    #[test]
    fn a_failed_tolerance_step_leaves_the_merge_as_it_was_and_a_cancel_stops_it() {
        let counts = |b: &Brep| {
            (
                b.face_list().len(),
                b.edge_list().len(),
                b.vertex_list().len(),
            )
        };
        // without the step: the cube's own 6 faces, 12 edges and 8 corners
        let without = merge_loose_cube(|_, _| Ok(())).unwrap();
        assert_eq!(counts(&without), (6, 12, 8));
        let failed =
            merge_loose_cube(|_, _| Err(SolidError::invalid_input("test", "no answer"))).unwrap();
        assert_eq!(counts(&failed), counts(&without));
        let tolerances = |b: &Brep| {
            b.vertex_list()
                .iter()
                .map(|&v| b.vertex(v).unwrap().tolerance.to_bits())
                .collect::<Vec<_>>()
        };
        assert_eq!(tolerances(&failed), tolerances(&without));

        let stopped = merge_loose_cube(|_, _| Err(SolidError::cancelled("test")));
        assert!(stopped.is_err_and(|e| e.is_cancelled()));
    }

    #[test]
    fn unify_coincident_vertex_tolerances_shares_across_faces_and_respects_clearance() {
        let mut k = Kernel::default();
        let mut b = new_brep(&mut k, 10.0, 1e-5).unwrap();
        bp2::set_tolerance(&k, &mut b, 1e-5, false, true).unwrap();
        b.set_editing_enabled(true);

        // Two unmerged faces sharing a corner at (0, 0, 0): wall holds 2e-5 there, floor holds 1e-5.
        let wall = add_quad(
            &mut k,
            &mut b,
            [
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(0.0, 1.0, 0.0),
                Point3::new(0.0, 1.0, 1.0),
                Point3::new(0.0, 0.0, 1.0),
            ],
        );
        let floor = add_quad(
            &mut k,
            &mut b,
            [
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(1.0, 1.0, 0.0),
                Point3::new(0.0, 1.0, 0.0),
            ],
        );
        // A third face whose corner at (0, 0, 0) has a 2.5e-5 short edge: raising it to 2e-5
        // would reach the far 1e-5 vertex (2e-5 + 1e-5 >= 2.5e-5) and must be skipped.
        let sliver = add_quad(
            &mut k,
            &mut b,
            [
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(-2.5e-5, 0.0, 0.0),
                Point3::new(-2.5e-5, 0.0, 1.0),
                Point3::new(0.0, 0.0, 1.0),
            ],
        );
        // A fourth face shifted 2e-5 (> body_tol 1e-5) from the origin must not be raised.
        let apart = add_quad(
            &mut k,
            &mut b,
            [
                Point3::new(0.0, -2.0e-5, 0.0),
                Point3::new(1.0, -2.0e-5, 0.0),
                Point3::new(1.0, -1.0, 0.0),
                Point3::new(0.0, -1.0, 0.0),
            ],
        );

        let v_wall = vertex_at(&b, wall, Point3::new(0.0, 0.0, 0.0));
        let v_floor = vertex_at(&b, floor, Point3::new(0.0, 0.0, 0.0));
        let v_floor_other = vertex_at(&b, floor, Point3::new(1.0, 0.0, 0.0));
        let v_sliver = vertex_at(&b, sliver, Point3::new(0.0, 0.0, 0.0));
        let v_apart = vertex_at(&b, apart, Point3::new(0.0, -2.0e-5, 0.0));

        vertex::set_tolerance(&mut b, v_wall, 2.0e-5, true, false).unwrap();
        unify_coincident_vertex_tolerances(&k, &mut b).unwrap();

        assert_eq!(b.vertex(v_wall).unwrap().tolerance, 2.0e-5);
        assert_eq!(b.vertex(v_floor).unwrap().tolerance, 2.0e-5);
        assert_eq!(b.vertex(v_floor_other).unwrap().tolerance, 1.0e-5);
        assert_eq!(b.vertex(v_sliver).unwrap().tolerance, 1.0e-5);
        assert_eq!(b.vertex(v_apart).unwrap().tolerance, 1.0e-5);
    }

    #[test]
    fn unify_coincident_vertex_tolerances_guards_nonincident_face_corners_and_uses_applied_tols() {
        let mut k = Kernel::default();
        let mut b = new_brep(&mut k, 10.0, 1e-5).unwrap();
        bp2::set_tolerance(&k, &mut b, 1e-5, false, true).unwrap();
        b.set_editing_enabled(true);

        // Concave dart quad: corner (0, 0) has incident edges of length 1, but its nonadjacent
        // corner (3e-5, 3e-5) is only ~4.24e-5 away, so a 5e-5 raise must be refused.
        let dart = add_quad(
            &mut k,
            &mut b,
            [
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(3.0e-5, 3.0e-5, 0.0),
                Point3::new(0.0, 1.0, 0.0),
            ],
        );
        let dart_wall = add_quad(
            &mut k,
            &mut b,
            [
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(0.0, -1.0, 0.0),
                Point3::new(0.0, -1.0, 1.0),
                Point3::new(0.0, 0.0, 1.0),
            ],
        );
        // Strip whose two front corners at y = 5 are 3.5e-5 apart: both nominate 2e-5 (2e-5 + 2e-5
        // = 4e-5 >= 3.5e-5, so both cannot grow together, while one growing to 2e-5 beside the
        // other's stored 1e-5 fits since 2e-5 + 1e-5 = 3e-5 < 3.5e-5).
        let strip = add_quad(
            &mut k,
            &mut b,
            [
                Point3::new(0.0, 5.0, 0.0),
                Point3::new(3.5e-5, 5.0, 0.0),
                Point3::new(3.5e-5, 6.0, 0.0),
                Point3::new(0.0, 6.0, 0.0),
            ],
        );
        let wall_a = add_quad(
            &mut k,
            &mut b,
            [
                Point3::new(0.0, 5.0, 0.0),
                Point3::new(0.0, 5.0, 1.0),
                Point3::new(-1.0, 5.0, 1.0),
                Point3::new(-1.0, 5.0, 0.0),
            ],
        );
        let wall_b = add_quad(
            &mut k,
            &mut b,
            [
                Point3::new(3.5e-5, 5.0, 0.0),
                Point3::new(1.0, 5.0, 0.0),
                Point3::new(1.0, 5.0, 1.0),
                Point3::new(3.5e-5, 5.0, 1.0),
            ],
        );

        let v_dart = vertex_at(&b, dart, Point3::new(0.0, 0.0, 0.0));
        let v_dart_wall = vertex_at(&b, dart_wall, Point3::new(0.0, 0.0, 0.0));
        let v_strip_a = vertex_at(&b, strip, Point3::new(0.0, 5.0, 0.0));
        let v_strip_b = vertex_at(&b, strip, Point3::new(3.5e-5, 5.0, 0.0));
        let v_wall_a = vertex_at(&b, wall_a, Point3::new(0.0, 5.0, 0.0));
        let v_wall_b = vertex_at(&b, wall_b, Point3::new(3.5e-5, 5.0, 0.0));

        vertex::set_tolerance(&mut b, v_dart_wall, 5.0e-5, true, false).unwrap();
        vertex::set_tolerance(&mut b, v_wall_a, 2.0e-5, true, false).unwrap();
        vertex::set_tolerance(&mut b, v_wall_b, 2.0e-5, true, false).unwrap();

        unify_coincident_vertex_tolerances(&k, &mut b).unwrap();

        // Dart corner stays 1e-5 because 5e-5 would reach the nonadjacent corner (3e-5, 3e-5).
        assert_eq!(b.vertex(v_dart).unwrap().tolerance, 1.0e-5);
        // On the 3.5e-5 strip edge, exactly one corner grows to 2e-5 and the other stays 1e-5.
        let t_a = b.vertex(v_strip_a).unwrap().tolerance;
        let t_b = b.vertex(v_strip_b).unwrap().tolerance;
        assert!(t_a + t_b < 3.5e-5, "t_a={t_a} t_b={t_b}");
        assert!((t_a == 2.0e-5 && t_b == 1.0e-5) || (t_a == 1.0e-5 && t_b == 2.0e-5));
    }
}
