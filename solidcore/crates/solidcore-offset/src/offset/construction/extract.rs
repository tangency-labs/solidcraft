//! Stage S5 of the unified shell, offset, and thicken construction (`tangency-labs/solidcraft#13827`,
//! §1.4 & §6 step 5): extracting the manifold boundary `∂M` of retained material cells from the
//! labelled arrangement, removing openings and internal baffles via `make_manifold`, assigning
//! alternating void flags for sealed cavities, canonicalizing planar faces onto planes, merging
//! redundant arrangement splits, and restoring exact analytic intersection curves on edges.
//!
//! Upstream: none (solidcore-native combinatorial extraction on [`Arrangement`] + [`LabelledArrangement`]).
//!
//! | Rust                     | Upstream |
//! |--------------------------|----------|
//! | [`ExtractOptions`]       | none (post-extraction canonicalization, split merging, exact analytic edges) |
//! | [`ConstructionOptions`]  | none (unified options across S1-S5) |
//! | [`extract_solid`]        | none (replaces `ManifoldBoolean` difference + `MergeBrep`/`StitchFaces` escalation) |
//! | [`construct_offset_solid`] | none (runs S1 -> S2 -> S3 -> S4 -> S5 end-to-end as pure functions) |
//!
//! Deviations: not upstream. Zero executive or global state; deterministic arena/id orderings;
//! cancellation polled across face canonicalization loops.

use std::collections::BTreeSet;

use solidcore_kernel::boolean::merge::p3::copy_brep;
use solidcore_kernel::error::offset::OffsetFailure;
use solidcore_kernel::error::{
    EntityRef, Failure, Result, SolidError, SM_ERR, SM_ERR_INVALID_INPUT,
};
use solidcore_kernel::geom::attribute::AttributeStore;
use solidcore_kernel::geom::extent2d::Extent2d;
use solidcore_kernel::geom::vector2d::Vec2;
use solidcore_kernel::geom::vector3d::Vec3;
use solidcore_kernel::kernel::Kernel;
use solidcore_kernel::math::{BIG_DOUBLE, EFF_ZERO};
use solidcore_kernel::nurbs::knots::Side;
use solidcore_kernel::query::api_queries::brep_is_manifold_solid;
use solidcore_kernel::query::face::p1 as qf1;
use solidcore_kernel::surface::plane::p1::Plane;
use solidcore_kernel::surface::surface::p2::{Surface, SurfaceKind};
use solidcore_kernel::topology::brep::p1 as bp1;
use solidcore_kernel::topology::brep::p2 as bp2;
use solidcore_kernel::topology::brep::p4 as bp4;
use solidcore_kernel::topology::brep::p5 as bp5;
use solidcore_kernel::topology::edge::{self, NotificationStores, NotifyState};
use solidcore_kernel::topology::face::p4 as face4;
use solidcore_kernel::topology::proto_topology::p1::CopyBrepMap;
use solidcore_kernel::topology::{Brep, BrepId, EdgeId, FaceId, RegionId};

use crate::heal::stitch::p2 as stitch;
use crate::offset::offset_executive::attributes;
use crate::offset::offset_geometry_creation::make_edges_on_analytics_exact;

use super::arrangement::{build_arrangement, Arrangement, ArrangementOptions};
use super::labels::{label_arrangement, CellLabel, LabelledArrangement};
use super::mitres::{build_raw_offset_surface, MitreOptions, OffsetSpec};

const OP: &str = "offset::construction::extract";

fn failed(reason: OffsetFailure) -> SolidError {
    Failure::new(OP, reason).with_status(SM_ERR).into_error()
}

fn failed_status(reason: OffsetFailure, status: i32) -> SolidError {
    Failure::new(OP, reason).with_status(status).into_error()
}

/// Pure options controlling Stage S5 boundary extraction and post-extraction cleanup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExtractOptions {
    /// Replace non-`Plane` planar faces (such as planar B-splines or planar step walls) with
    /// exact [`Plane`] surfaces and remove obsolete seam edges.
    pub canonicalize_planes: bool,
    /// Remove redundant topological edges and vertices left behind after deleting internal
    /// arrangement faces (`remove_topological_edges_and_vertices`).
    pub merge_redundant_splits: bool,
    /// Re-intersect adjacent analytic faces so boundary edges keep exact analytic curves
    /// (`make_edges_on_analytics_exact`).
    pub make_analytic_edges_exact: bool,
}

impl Default for ExtractOptions {
    fn default() -> Self {
        Self {
            canonicalize_planes: true,
            merge_redundant_splits: true,
            make_analytic_edges_exact: true,
        }
    }
}

/// Combined options across Stages S1-S5 of [`construct_offset_solid`].
#[derive(Debug, Clone, Copy, Default)]
pub struct ConstructionOptions {
    /// Options for Stage S1/S2 sheet preparation and closed mitre surface construction.
    pub mitre: MitreOptions,
    /// Options for Stage S3 cell-complex arrangement and coincidence classification.
    pub arrangement: ArrangementOptions,
    /// Options for Stage S5 solid boundary extraction and cleanup.
    pub extract: ExtractOptions,
}

/// Runs `fn` inside a `NotificationStores` scope that preserves and updates `brep`'s own
/// internal attributes under [`attributes::result_key`].
pub(crate) fn with_simple_notification_stores<R>(
    brep: &mut Brep,
    f: impl FnOnce(&mut Brep, &mut NotificationStores<'_>) -> Result<R>,
) -> Result<R> {
    let saved_key = brep.key();
    brep.set_key(attributes::result_key(EntityRef::Brep(BrepId::from_index(0))).key);
    let mut records = attributes::simple_records(brep);
    let mut store = AttributeStore::default();
    attributes::seed_attributes(brep, &attributes::result_key, &mut store)?;
    let result = {
        let mut stores = NotificationStores {
            records: &mut records,
            attributes: &mut store,
            key_of: &attributes::result_key,
        };
        f(brep, &mut stores)
    };
    if result.is_ok() {
        attributes::write_back_attributes(brep, &attributes::result_key, &store)?;
        attributes::record_result_owners(brep, &attributes::result_key)?;
        brep.refresh_cached_topology();
    }
    brep.set_key(saved_key);
    result
}

/// Canonicalizes a planar non-`Plane` face `f` onto a single exact [`Plane`] (removing any old
/// surface seam edges), matching `put_planar_face_on_its_plane`.
fn canonicalize_planar_face(
    k: &mut Kernel,
    brep: &mut Brep,
    face_id: FaceId,
    stores: &mut NotificationStores<'_>,
) -> Result<()> {
    let surface = brep
        .face(face_id)?
        .surface
        .clone()
        .ok_or_else(|| failed(OffsetFailure::FaceHasNoSurface { face: face_id }))?;
    if matches!(surface.kind(), SurfaceKind::Plane(_)) {
        return Ok(());
    }
    let planar = surface.is_planar(k, EFF_ZERO)?;
    if !planar.is_planar {
        return Ok(());
    }

    let origin = planar.point;
    let mut normal = planar.normal;
    let mid = brep.face(face_id)?.uv_domain.mid();
    let surface_normal = surface.evaluate_normal(k, mid, Side::Right, Side::Right)?;
    if surface_normal.dot(normal) < 0.0 {
        normal = -normal;
    }
    let normal = normal.unitize()?;

    let mut along = Vec3::new(1.0, 0.0, 0.0);
    if normal.y.abs() < normal.x.abs() && normal.y.abs() <= normal.z.abs() {
        along = Vec3::new(0.0, 1.0, 0.0);
    } else if normal.z.abs() < normal.x.abs() {
        along = Vec3::new(0.0, 0.0, 1.0);
    }
    let x_axis = (along - normal * along.dot(normal)).unitize()?;
    let y_axis = normal.cross(x_axis).unitize()?;

    let face_box = qf1::calculate_bounding_box(k, &mut *brep, face_id, true)?;
    let (mut u_min, mut u_max) = (BIG_DOUBLE, -BIG_DOUBLE);
    let (mut v_min, mut v_max) = (BIG_DOUBLE, -BIG_DOUBLE);
    for corner in face_box.corners() {
        let to = corner - origin;
        u_min = u_min.min(to.dot(x_axis));
        u_max = u_max.max(to.dot(x_axis));
        v_min = v_min.min(to.dot(y_axis));
        v_max = v_max.max(to.dot(y_axis));
    }
    let margin = (u_max - u_min).max(v_max - v_min).max(1.0);
    let domain = Extent2d::from_bounds(
        u_min - margin,
        v_min - margin,
        u_max + margin,
        v_max + margin,
    );

    let mut seams: Vec<EdgeId> = Vec::new();
    for e in face4::edges(brep, face_id, None, false, None)? {
        if edge::is_seam_of_surface(k, brep, e, face_id)? {
            seams.push(e);
        }
    }

    let mut plane = Plane::new(origin, x_axis, y_axis, Vec2::new(1.0, 1.0), &domain);
    plane.make_nurb()?;
    let face_ref = (stores.key_of)(EntityRef::Face(face_id));
    NotifyState::from_kernel_stores(stores).with_kernel_env(k, |k, env| {
        bp2::replace_surface(
            k,
            brep,
            env,
            face_id,
            Surface::from(plane),
            face_ref,
            bp2::OldSurface::Delete,
            true,
        )?;
        for &e in &seams {
            bp4::delete_edge(k, brep, &mut bp4::DeleteEnv::from_notify(env), e, None)?;
        }
        Ok(())
    })
}

/// Extracts the manifold boundary `∂M` of all [`CellLabel::Material`] cells from `arrangement`
/// and `labelled` without sampling or Boolean subtraction.
///
/// Steps performed:
/// 1. Copies [`Arrangement::complex`] and maps every `Material` cell's `RegionId` into the copy.
/// 2. Calls [`bp5::make_manifold`] keeping only the mapped material regions (removing openings,
///    internal material/cavity baffles, exterior swallowtails, and stray wires/vertices).
/// 3. Resets the unbounded infinite region and assigns alternating void flags so sealed voids
///    are marked `is_void = 1` and material regions `is_void = 0`.
/// 4. Optionally canonicalizes planar faces, removes redundant split edges/vertices, and makes
///    edges on analytic faces exact.
/// 5. Verifies [`brep_is_manifold_solid`] before returning the extracted `Brep`.
///
/// # Errors
///
/// Returns [`OffsetFailure::ShellLeavesNoCavity`] (`SM_ERR_INVALID_INPUT`) if `labelled` has no
/// material cells, [`OffsetFailure::Defect`] if the extracted boundary fails region coloring or
/// manifoldness, or propagates kernel geometry/topology errors.
/// Copies [`Arrangement::complex`] and removes all non-`Material` regions via
/// [`bp5::make_manifold`].
pub(super) fn extract_material(
    k: &mut Kernel,
    arrangement: &Arrangement,
    labelled: &LabelledArrangement,
) -> Result<Brep> {
    extract_material_mapped(k, arrangement, labelled).map(|(brep, _)| brep)
}

/// [`extract_material`] with the map from the copy's entities back to the complex's: the
/// joined sheet offset's `extract_sheet` (tangency-labs/solidcraft#32027) reads its pieces
/// through it.
///
/// # Errors
///
/// As [`extract_material`].
pub(super) fn extract_material_mapped(
    k: &mut Kernel,
    arrangement: &Arrangement,
    labelled: &LabelledArrangement,
) -> Result<(Brep, CopyBrepMap<EntityRef>)> {
    k.check_cancelled(OP)?;

    let mut material_orig_regions = BTreeSet::new();
    for lc in &labelled.cells {
        if lc.label != CellLabel::Material {
            continue;
        }
        let cell = arrangement.cells.get(lc.id.0).ok_or_else(|| {
            failed(OffsetFailure::Defect {
                why: "labelled material cell id out of bounds for arrangement",
            })
        })?;
        material_orig_regions.insert(cell.region);
    }
    if material_orig_regions.is_empty() {
        return Err(failed_status(
            OffsetFailure::ShellLeavesNoCavity { distance: 0.0 },
            SM_ERR_INVALID_INPUT,
        ));
    }

    let mut copy_map: CopyBrepMap<EntityRef> = CopyBrepMap::new();
    let mut brep = copy_brep(
        k,
        &arrangement.complex,
        Some(&mut copy_map),
        None,
        false,
        true,
    )?;

    let mut material_copy_regions: Vec<RegionId> = Vec::new();
    for copy_region in bp1::regions(&brep, None)? {
        k.check_cancelled(OP)?;
        let Some(EntityRef::Region(orig_region)) =
            copy_map.get_at(Some(EntityRef::Region(copy_region)))?
        else {
            continue;
        };
        if material_orig_regions.contains(&orig_region) {
            material_copy_regions.push(copy_region);
        }
    }
    if material_copy_regions.is_empty() {
        return Err(failed(OffsetFailure::Defect {
            why: "copied arrangement is missing all labelled material regions",
        }));
    }

    bp5::make_manifold(k, &mut brep, Some(&material_copy_regions), false)?;
    Ok((brep, copy_map))
}

/// Resets the unbounded infinite region and assigns alternating void flags for sealed voids.
pub(super) fn set_void_flags(k: &mut Kernel, brep: &mut Brep) -> Result<()> {
    if bp1::regions(brep, None)?.len() > 1 {
        let prev_edit = brep.editing_enabled();
        brep.set_editing_enabled(false);
        let inf_status = stitch::find_and_set_infinite_region(
            k,
            brep,
            None,
            bp1::SetRegionVoidType::InfiniteRegionSwap,
            None,
        );
        brep.set_editing_enabled(prev_edit);
        inf_status?;
    }

    for region in bp1::regions(brep, None)? {
        let is_inf = Some(region) == brep.infinite_region();
        brep.region_mut(region)?.is_void = i32::from(is_inf);
    }
    if bp5::alternating_void_flags(brep)?.is_none() {
        return Err(failed(OffsetFailure::Defect {
            why: "extracted boundary faces do not alternate cleanly between material and void",
        }));
    }
    bp5::set_alternating_void_flags(brep)?;
    Ok(())
}

/// Canonicalizes planar faces, removes redundant arrangement splits (preserving `keep_edges`),
/// and restores exact analytic intersection curves on boundary edges.
pub(super) fn finish_extracted(
    k: &mut Kernel,
    brep: &mut Brep,
    options: ExtractOptions,
    keep_edges: Option<&[EdgeId]>,
) -> Result<()> {
    if options.canonicalize_planes {
        let prev_edit = brep.editing_enabled();
        brep.set_editing_enabled(true);
        let canon_res = with_simple_notification_stores(brep, |brep, stores| {
            let faces = bp1::faces(brep, None)?;
            for f in faces {
                k.check_cancelled(OP)?;
                canonicalize_planar_face(k, brep, f, stores)?;
            }
            Ok(())
        });
        brep.set_editing_enabled(prev_edit);
        canon_res?;
    }

    if options.merge_redundant_splits {
        let prev_edit = brep.editing_enabled();
        brep.set_editing_enabled(true);
        let merge_res = bp5::remove_topological_edges_and_vertices(k, brep, keep_edges, None);
        brep.set_editing_enabled(prev_edit);
        merge_res?;
    }

    if options.make_analytic_edges_exact {
        with_simple_notification_stores(brep, |brep, stores| {
            make_edges_on_analytics_exact(k, brep, stores)
        })?;
    }

    brep.refresh_cached_topology();
    Ok(())
}

/// Extracts the manifold boundary `∂M` of all [`CellLabel::Material`] cells from `arrangement`
/// and `labelled` without sampling or Boolean subtraction.
///
/// Steps performed:
/// 1. Copies [`Arrangement::complex`] and removes non-material regions via [`extract_material`].
/// 2. Resets the unbounded infinite region and assigns alternating void flags for sealed voids
///    via [`set_void_flags`].
/// 3. Optionally canonicalizes planar faces, removes redundant split edges/vertices, and makes
///    edges on analytic faces exact via [`finish_extracted`].
/// 4. Verifies [`brep_is_manifold_solid`] before returning the extracted `Brep`.
///
/// # Errors
///
/// Returns [`OffsetFailure::ShellLeavesNoCavity`] (`SM_ERR_INVALID_INPUT`) if `labelled` has no
/// material cells, [`OffsetFailure::Defect`] if the extracted boundary fails region coloring or
/// manifoldness, or propagates kernel geometry/topology errors.
pub fn extract_solid(
    k: &mut Kernel,
    arrangement: &Arrangement,
    labelled: &LabelledArrangement,
    options: &ExtractOptions,
) -> Result<Brep> {
    let mut brep = extract_material(k, arrangement, labelled)?;
    set_void_flags(k, &mut brep)?;
    finish_extracted(k, &mut brep, *options, None)?;
    if !brep_is_manifold_solid(&brep)? {
        return Err(failed(OffsetFailure::Defect {
            why: "extracted boundary failed manifold solid verification",
        }));
    }

    Ok(brep)
}

/// Runs the complete unified construction S1 -> S2 -> S3 -> S4 -> S5 (`tangency-labs/solidcraft#13827`)
/// on `source_brep` for `spec`, returning the extracted manifold solid `M`.
///
/// # Errors
///
/// Propagates all typed construction refusals (`Collapses`, `Folds`, `ShellLeavesNoCavity`,
/// `WallsTouch`, `NotCertified`, `FacesApart`, `VertexNotGiven`) and kernel errors across S1-S5.
pub fn construct_offset_solid(
    k: &mut Kernel,
    source_brep: &mut Brep,
    spec: &OffsetSpec,
    options: &ConstructionOptions,
) -> Result<Brep> {
    k.check_cancelled(OP)?;
    let raw = build_raw_offset_surface(k, source_brep, spec, &options.mitre)?;
    let source_opt = match spec {
        OffsetSpec::Thicken { .. } | OffsetSpec::ThickenEach { .. } => None,
        OffsetSpec::Shell { .. } | OffsetSpec::SolidOffset { .. } | OffsetSpec::PerFace { .. } => {
            Some(&*source_brep)
        }
    };
    let arrangement = build_arrangement(k, source_opt, &raw, &options.arrangement)?;
    let labelled = label_arrangement(k, &arrangement, Some(&raw), spec)?;
    extract_solid(k, &arrangement, &labelled, &options.extract)
}
