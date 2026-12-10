//! Deterministic incremental CAD render invalidation, independent of GPU APIs.
//! All keys/revisions come from the CAD adapter, never geometry heuristics.

use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct BodyId(pub u64);
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct FaceId(pub u64);
/// Immutable, instancable acceleration-geometry identity. Change revision for
/// different positions, triangle topology, attributes used by intersection,
/// tessellation/LOD, or triangle-to-face table. A renderer may scope the cache
/// further by device and acceleration build flags.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct MeshKey {
    pub asset: u64,
    pub revision: u64,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct MaterialKey(pub u64);
/// Scene-local material identity and immutable contents version. Bindings
/// are keyed by both; edits to a shared material must propagate its new
/// version to every body/face using it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MaterialVersion {
    pub key: MaterialKey,
    pub revision: u64,
}

/// Revisions must advance on relevant effective changes. Camera-dependent
/// tessellation must already have been evaluated by the snapshot producer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InstanceSnapshot {
    pub mesh: MeshKey,
    pub transform_revision: u64,
    pub default_material: MaterialVersion,
    /// Full face inventory, not merely overrides. None inherits the body default.
    pub faces: BTreeMap<FaceId, Option<MaterialVersion>>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SceneSnapshot {
    pub bodies: BTreeMap<BodyId, InstanceSnapshot>,
    pub camera_revision: u64,
    pub illumination_revision: u64,
    /// Integrator, sampling and other options that change accumulated results.
    pub transport_revision: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TlasAction {
    None,
    /// Same immutable geometry bindings, only existing instance transforms changed.
    Refit,
    /// Instance set or acceleration object binding changed.
    Rebuild,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct BodyChanges {
    pub added: bool,
    pub removed: bool,
    pub geometry: bool,
    pub transform: bool,
    pub material_bindings: bool,
    pub face_layout: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InvalidationPlan {
    pub bodies: BTreeMap<BodyId, BodyChanges>,
    /// Build once per newly referenced immutable mesh key.
    pub build_blas: BTreeSet<MeshKey>,
    /// Release only after old TLAS and in-flight work no longer refer to them.
    pub retire_blas: BTreeSet<MeshKey>,
    pub tlas: TlasAction,
    /// Also includes bodies whose binding slots need repacking after geometry changes.
    pub upload_material_bindings: BTreeSet<BodyId>,
    pub rebuild_face_lookup: BTreeSet<BodyId>,
    pub refresh_object_masks: bool,
    pub reset_accumulation: bool,
    pub reset_temporal_history: bool,
}

pub fn plan(old: &SceneSnapshot, new: &SceneSnapshot) -> InvalidationPlan {
    let old_meshes: BTreeSet<_> = old.bodies.values().map(|b| b.mesh).collect();
    let new_meshes: BTreeSet<_> = new.bodies.values().map(|b| b.mesh).collect();
    let ids: BTreeSet<_> = old
        .bodies
        .keys()
        .chain(new.bodies.keys())
        .copied()
        .collect();
    let mut result = InvalidationPlan {
        bodies: BTreeMap::new(),
        build_blas: new_meshes.difference(&old_meshes).copied().collect(),
        retire_blas: old_meshes.difference(&new_meshes).copied().collect(),
        tlas: TlasAction::None,
        upload_material_bindings: BTreeSet::new(),
        rebuild_face_lookup: BTreeSet::new(),
        refresh_object_masks: old.camera_revision != new.camera_revision
            || old.transport_revision != new.transport_revision,
        reset_accumulation: false,
        reset_temporal_history: false,
    };
    for id in ids {
        let changes = match (old.bodies.get(&id), new.bodies.get(&id)) {
            (None, Some(_)) => BodyChanges {
                added: true,
                ..Default::default()
            },
            (Some(_), None) => BodyChanges {
                removed: true,
                ..Default::default()
            },
            (Some(a), Some(b)) => {
                let face_layout = !a.faces.keys().eq(b.faces.keys());
                BodyChanges {
                    geometry: a.mesh != b.mesh,
                    transform: a.transform_revision != b.transform_revision,
                    material_bindings: a.default_material != b.default_material
                        || a.faces.iter().any(|(face, material)| {
                            b.faces.get(face).is_some_and(|new| new != material)
                        })
                        || face_layout,
                    face_layout,
                    ..Default::default()
                }
            }
            (None, None) => continue,
        };
        if changes == BodyChanges::default() {
            continue;
        }
        if changes.added || changes.removed || changes.geometry {
            result.tlas = TlasAction::Rebuild;
        } else if changes.transform && result.tlas == TlasAction::None {
            result.tlas = TlasAction::Refit;
        }
        if changes.added || changes.geometry || changes.face_layout || changes.material_bindings {
            result.upload_material_bindings.insert(id);
        }
        if changes.added || changes.geometry || changes.face_layout {
            result.rebuild_face_lookup.insert(id);
        }
        result.refresh_object_masks = true;
        result.bodies.insert(id, changes);
    }
    result.reset_accumulation = !result.bodies.is_empty()
        || old.camera_revision != new.camera_revision
        || old.illumination_revision != new.illumination_revision
        || old.transport_revision != new.transport_revision;
    result.reset_temporal_history = result.reset_accumulation;
    result
}

/// Candidate provenance from the CAD kernel or an explicit edit transaction,
/// scoped to one stable body and the old/new geometry revisions.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct FaceRemap<T> {
    pub retained: BTreeMap<FaceId, T>,
    pub unresolved_old_faces: BTreeSet<FaceId>,
}

/// Only transfer an override if both endpoints are unambiguous in the
/// complete candidate relation. Many-to-one and one-to-many mappings are
/// rejected, including a target claimed by a source with no override.
/// Numeric ID equality alone is not evidence after a topology edit.
/// For unchanged topology pass the kernel-confirmed identity edges.
pub fn transfer_face_overrides<T: Clone>(
    old_faces: &BTreeSet<FaceId>,
    new_faces: &BTreeSet<FaceId>,
    authored: &BTreeMap<FaceId, T>,
    candidates: impl IntoIterator<Item = (FaceId, FaceId)>,
) -> FaceRemap<T> {
    let mut forward: BTreeMap<_, BTreeSet<_>> = BTreeMap::new();
    let mut reverse: BTreeMap<_, BTreeSet<_>> = BTreeMap::new();
    for (from, to) in candidates {
        // Keep invalid relations in the sets, so malformed extra candidates
        // cannot disappear and accidentally turn an ambiguous map into a valid one.
        forward.entry(from).or_default().insert(to);
        reverse.entry(to).or_default().insert(from);
    }
    let mut retained = BTreeMap::new();
    let mut unresolved_old_faces = BTreeSet::new();
    for (&from, value) in authored {
        let unique_to = forward
            .get(&from)
            .filter(|to| to.len() == 1)
            .and_then(|to| to.iter().next())
            .filter(|to| old_faces.contains(&from) && new_faces.contains(to))
            .filter(|to| reverse.get(to).is_some_and(|from| from.len() == 1));
        if let Some(&to) = unique_to {
            retained.insert(to, value.clone());
        } else {
            unresolved_old_faces.insert(from);
        }
    }
    FaceRemap {
        retained,
        unresolved_old_faces,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn mat(key: u64, revision: u64) -> MaterialVersion {
        MaterialVersion {
            key: MaterialKey(key),
            revision,
        }
    }
    fn body(asset: u64, revision: u64) -> InstanceSnapshot {
        InstanceSnapshot {
            mesh: MeshKey { asset, revision },
            transform_revision: 0,
            default_material: mat(1, 0),
            faces: BTreeMap::from([(FaceId(1), None), (FaceId(2), Some(mat(2, 0)))]),
        }
    }
    fn pair() -> SceneSnapshot {
        SceneSnapshot {
            bodies: BTreeMap::from([(BodyId(1), body(7, 0)), (BodyId(2), body(7, 0))]),
            ..Default::default()
        }
    }
    #[test]
    fn unchanged_snapshot_has_no_work() {
        let s = pair();
        let p = plan(&s, &s);
        assert!(p.bodies.is_empty() && p.build_blas.is_empty() && p.retire_blas.is_empty());
        assert_eq!(p.tlas, TlasAction::None);
        assert!(!p.reset_accumulation && !p.reset_temporal_history && !p.refresh_object_masks);
    }
    #[test]
    fn first_scene_reuses_one_blas_for_two_instances() {
        let p = plan(&SceneSnapshot::default(), &pair());
        assert_eq!(
            p.build_blas,
            BTreeSet::from([MeshKey {
                asset: 7,
                revision: 0
            }])
        );
        assert_eq!(p.tlas, TlasAction::Rebuild);
        assert_eq!(
            p.upload_material_bindings,
            BTreeSet::from([BodyId(1), BodyId(2)])
        );
    }
    #[test]
    fn transforms_refit_without_repacking_materials_or_rebuilding_a_blas() {
        let a = pair();
        let mut b = a.clone();
        b.bodies.get_mut(&BodyId(1)).unwrap().transform_revision = 1;
        let p = plan(&a, &b);
        assert_eq!(p.tlas, TlasAction::Refit);
        assert!(p.build_blas.is_empty() && p.upload_material_bindings.is_empty());
        assert!(p.reset_accumulation && p.reset_temporal_history && p.refresh_object_masks);
    }
    #[test]
    fn editing_one_linked_instance_does_not_evict_the_geometry_used_by_the_other() {
        let a = pair();
        let mut b = a.clone();
        b.bodies.get_mut(&BodyId(1)).unwrap().mesh.revision = 1;
        let p = plan(&a, &b);
        assert_eq!(
            p.build_blas,
            BTreeSet::from([MeshKey {
                asset: 7,
                revision: 1
            }])
        );
        assert!(p.retire_blas.is_empty());
        assert_eq!(p.rebuild_face_lookup, BTreeSet::from([BodyId(1)]));
        assert_eq!(p.tlas, TlasAction::Rebuild);
    }
    #[test]
    fn last_reference_retires_blas_but_removing_one_instance_does_not() {
        let a = pair();
        let mut b = a.clone();
        b.bodies.remove(&BodyId(1));
        assert!(plan(&a, &b).retire_blas.is_empty());
        let p = plan(&b, &SceneSnapshot::default());
        assert_eq!(
            p.retire_blas,
            BTreeSet::from([MeshKey {
                asset: 7,
                revision: 0
            }])
        );
        assert_eq!(p.tlas, TlasAction::Rebuild);
        assert!(p.upload_material_bindings.is_empty());
    }
    #[test]
    fn material_updates_do_not_touch_acceleration_structures() {
        let a = pair();
        let mut b = a.clone();
        b.bodies
            .get_mut(&BodyId(2))
            .unwrap()
            .faces
            .insert(FaceId(2), Some(mat(2, 1)));
        let p = plan(&a, &b);
        assert_eq!(p.tlas, TlasAction::None);
        assert_eq!(p.upload_material_bindings, BTreeSet::from([BodyId(2)]));
        assert!(!p.bodies[&BodyId(2)].geometry);
    }
    #[test]
    fn rebind_to_an_already_resident_blas_does_not_rebuild_it() {
        let mut a = pair();
        a.bodies.get_mut(&BodyId(2)).unwrap().mesh = MeshKey {
            asset: 8,
            revision: 1,
        };
        let mut b = a.clone();
        b.bodies.get_mut(&BodyId(1)).unwrap().mesh = b.bodies[&BodyId(2)].mesh;
        let p = plan(&a, &b);
        assert!(p.build_blas.is_empty());
        assert_eq!(p.tlas, TlasAction::Rebuild);
        assert_eq!(
            p.retire_blas,
            BTreeSet::from([MeshKey {
                asset: 7,
                revision: 0
            }])
        );
    }
    #[test]
    fn camera_or_illumination_changes_reset_history_but_not_geometry() {
        let a = pair();
        for b in [
            SceneSnapshot {
                camera_revision: 1,
                ..a.clone()
            },
            SceneSnapshot {
                illumination_revision: 1,
                ..a.clone()
            },
            SceneSnapshot {
                transport_revision: 1,
                ..a.clone()
            },
        ] {
            let p = plan(&a, &b);
            assert!(p.bodies.is_empty() && p.build_blas.is_empty());
            assert!(p.reset_temporal_history && p.reset_accumulation);
            assert_eq!(p.tlas, TlasAction::None);
        }
    }
    #[test]
    fn large_assembly_builds_one_new_mesh_for_one_edited_occurrence() {
        let a = SceneSnapshot {
            bodies: (0..10_000).map(|id| (BodyId(id), body(7, 0))).collect(),
            ..Default::default()
        };
        let mut b = a.clone();
        b.bodies.get_mut(&BodyId(9_999)).unwrap().mesh.revision = 1;
        b.bodies.get_mut(&BodyId(1)).unwrap().transform_revision = 1;
        let p = plan(&a, &b);
        assert_eq!(p.bodies.len(), 2);
        assert_eq!(
            p.build_blas,
            BTreeSet::from([MeshKey {
                asset: 7,
                revision: 1
            }])
        );
        assert!(p.retire_blas.is_empty());
        assert_eq!(
            p.tlas,
            TlasAction::Rebuild,
            "geometry dominates transform refit"
        );
        assert_eq!(p.rebuild_face_lookup, BTreeSet::from([BodyId(9_999)]));
    }
    #[test]
    fn stable_mesh_with_renumbered_face_id_refreshes_the_sidecar_tables() {
        let a = pair();
        let mut b = a.clone();
        let body = b.bodies.get_mut(&BodyId(2)).unwrap();
        let binding = body.faces.remove(&FaceId(2)).unwrap();
        body.faces.insert(FaceId(42), binding);
        let p = plan(&a, &b);
        assert!(p.bodies[&BodyId(2)].face_layout);
        assert_eq!(p.tlas, TlasAction::None);
        assert_eq!(p.rebuild_face_lookup, BTreeSet::from([BodyId(2)]));
        assert_eq!(p.upload_material_bindings, BTreeSet::from([BodyId(2)]));
    }
    #[test]
    fn exact_face_provenance_preserves_an_override_but_equal_numeric_ids_do_not() {
        let old = BTreeSet::from([FaceId(1), FaceId(2)]);
        let new = BTreeSet::from([FaceId(1), FaceId(5)]);
        let authored = BTreeMap::from([(FaceId(1), 11), (FaceId(2), 22)]);
        let p = transfer_face_overrides(&old, &new, &authored, [(FaceId(2), FaceId(5))]);
        assert_eq!(p.retained, BTreeMap::from([(FaceId(5), 22)]));
        assert_eq!(p.unresolved_old_faces, BTreeSet::from([FaceId(1)]));
    }
    #[test]
    fn split_merge_and_invalid_claims_never_pick_a_face() {
        let old = BTreeSet::from([FaceId(1), FaceId(2), FaceId(3)]);
        let new = BTreeSet::from([FaceId(5), FaceId(6), FaceId(7)]);
        let authored = BTreeMap::from([(FaceId(1), 11), (FaceId(2), 22), (FaceId(3), 33)]);
        let pairs = [
            (FaceId(1), FaceId(5)),
            (FaceId(9), FaceId(5)), // invalid competing source
            (FaceId(2), FaceId(6)),
            (FaceId(2), FaceId(7)), // split
            (FaceId(3), FaceId(7)), // merge
        ];
        let p = transfer_face_overrides(&old, &new, &authored, pairs);
        assert!(p.retained.is_empty());
        assert_eq!(p.unresolved_old_faces, old);
    }
}
