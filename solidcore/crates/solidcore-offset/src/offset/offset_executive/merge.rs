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
//! result identities, under which the callers go on (the temporary's are cleared). No
//! recursion.

use std::collections::{BTreeMap, BTreeSet};

use crate::boolean::merge::p4::KernelManifoldIntersector;
use crate::curve::curve::Curve;
use crate::error::{EntityRef, Result, SolidError};
use crate::geom::attribute::{AttributeStore, ObjectKey};
use crate::geom::certified::gamma;
use crate::geom::object::ObjectRef;
use crate::geom::tol::Relation;
use crate::kernel::Kernel;
use crate::math::PI;
use crate::sweep::topology_sweep::access::SweepAccess;
use crate::sweep::topology_sweep::store::{SweepIdentities, SweepStore};
use crate::topology::brep::p2 as bp2;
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
/// `offset` whose surfaces need no intersection. Returns the merged B-rep and hands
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
    mut offset: Brep,
    tolerance: f64,
    no_ssi: &Relation<FaceId, FaceId>,
    notifications: &mut OffsetNotifications<'_>,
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
        Ok(())
    })();
    if let Err(error) = related {
        return (Err(error), Some(offset));
    }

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
    if let Err(error) = unify_coincident_vertex_tolerances(kernel, &mut offset) {
        return (Err(error), Some(offset));
    }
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
    let result = (|| {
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
                s.piecewise_merge_skipping(id, Some(&skip), true, true)
            })?;
        Ok((result, store.take_brep(result)?))
    })();
    // m_pOffsetBrep still exists here; the caller cleans it up
    let offset = store.take_brep(offset_id).ok();
    drop(store);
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

/// Whether raising a vertex to `want` keeps its ball clear of a far vertex at `far_tol`
/// across an edge whose length lower bound is `apart` (NaN returns `false`).
fn stays_clear(want: f64, far_tol: f64, apart: f64) -> bool {
    want + far_tol < apart
}

/// (Not upstream, solidcraft#35124.) Before [`piecewise_merge_skipping`] merges the
/// unmerged faces of `offset` one at a time, faces meeting at the same offset corner
/// carry separate copies of that vertex, which can hold different tolerances (for
/// example when an extended wall face's edges took a wider drop tolerance while a
/// neighbouring planar floor kept the body's). Merging in arbitrary face order then
/// makes whether that corner absorbs a nearby tangent crossing depend on which face
/// is merged first. Raising each copy to the largest tolerance held at that corner
/// (without chaining across corners and only when clear of every far vertex of its
/// own edges at the grown tolerances) gives every face meeting the corner the same
/// tolerance before any merge runs.
fn unify_coincident_vertex_tolerances(kernel: &Kernel, offset: &mut Brep) -> Result<()> {
    let body_tol = offset.tolerance();
    if !(body_tol.is_finite() && body_tol > 0.0) {
        return Ok(());
    }
    let mut entries = Vec::new();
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
        entries.push((vid, v.point, v.tolerance, faces));
    }
    entries.sort_by(|a, b| a.1.x.total_cmp(&b.1.x));
    let mut target: BTreeMap<VertexId, f64> = BTreeMap::new();
    for (i, (vi, pi, ti, fi)) in entries.iter().enumerate() {
        kernel.check_cancelled(OP)?;
        for (vj, pj, tj, fj) in entries.iter().skip(i + 1) {
            if pj.x - pi.x > body_tol {
                break;
            }
            if !fi.is_disjoint(fj) {
                continue;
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
        }
    }
    if target.is_empty() {
        return Ok(());
    }
    let mut apply = Vec::new();
    for (&vid, &want) in &target {
        kernel.check_cancelled(OP)?;
        let v = offset.vertex(vid)?;
        if !(want > v.tolerance && want.is_finite()) {
            continue;
        }
        let mut clear = true;
        for e in vertex::edges(offset, vid, None)? {
            let start = edge::start_vertex(offset, e)?;
            let end = edge::end_vertex(offset, e)?;
            let far = if start == Some(vid) { end } else { start };
            let Some(far_id) = far.filter(|&f| f != vid) else {
                continue;
            };
            let far_v = offset.vertex(far_id)?;
            let apart = v.point.distance(far_v.point)
                - gamma(8) * (v.point.length() + far_v.point.length());
            let far_tol = target
                .get(&far_id)
                .copied()
                .map_or(far_v.tolerance, |t| t.max(far_v.tolerance));
            if !stays_clear(want, far_tol, apart) {
                clear = false;
                break;
            }
        }
        if clear {
            apply.push((vid, want));
        }
    }
    for (vid, want) in apply {
        vertex::set_tolerance(offset, vid, want, true, false)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::line::Line;
    use crate::math::Point3;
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
}
