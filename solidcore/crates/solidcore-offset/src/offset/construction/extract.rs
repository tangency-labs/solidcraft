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

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use solidcore_kernel::boolean::merge::p3::copy_brep;
use solidcore_kernel::error::offset::OffsetFailure;
use solidcore_kernel::error::{
    EntityRef, Failure, Result, SolidError, SM_ERR, SM_ERR_INVALID_INPUT,
};
use solidcore_kernel::geom::attribute::{ids, Attribute, AttributeStore, Behavior};
use solidcore_kernel::geom::extent2d::Extent2d;
use solidcore_kernel::geom::object::NotifyOperation;
use solidcore_kernel::geom::vector2d::Vec2;
use solidcore_kernel::geom::vector3d::Vec3;
use solidcore_kernel::kernel::Kernel;
use solidcore_kernel::math::{det, BIG_DOUBLE, EFF_ZERO, PI};
use solidcore_kernel::nurbs::knots::Side;
use solidcore_kernel::query::api_queries::brep_is_manifold_solid;
use solidcore_kernel::query::face::p1 as qf1;
use solidcore_kernel::surface::plane::p1::Plane;
use solidcore_kernel::surface::surface::p2::{Surface, SurfaceKind};
use solidcore_kernel::topology::brep::enclosing;
use solidcore_kernel::topology::brep::p1 as bp1;
use solidcore_kernel::topology::brep::p2 as bp2;
use solidcore_kernel::topology::brep::p4 as bp4;
use solidcore_kernel::topology::brep::p5 as bp5;
use solidcore_kernel::topology::brep::seam_turn;
use solidcore_kernel::topology::edge::{self, NotificationStores, NotifyState};
use solidcore_kernel::topology::face::p4 as face4;
use solidcore_kernel::topology::proto_topology::p1::CopyBrepMap;
use solidcore_kernel::topology::topology::{notify as notify_topology, Topology};
use solidcore_kernel::topology::{vertex, Brep, BrepId, EdgeId, FaceId, RegionId, VertexId};

use crate::heal::stitch::p2 as stitch;
use crate::offset::offset_executive::attributes;
use crate::offset::offset_executive::p2::OffsetNotifications;
use crate::offset::offset_geometry_creation::make_edges_on_analytics_exact;

use super::arrangement::{build_arrangement, Arrangement, ArrangementOptions};
use super::labels::{label_arrangement, CellLabel, LabelledArrangement};
use super::mitres::{
    build_raw_offset_surface, MitreOptions, OffsetSpec, RawOffsetSurface, SheetId, SheetRole,
    SheetSide,
};

const OP: &str = "offset::construction::extract";

fn failed(reason: OffsetFailure) -> SolidError {
    Failure::new(OP, reason).with_status(SM_ERR).into_error()
}

fn failed_status(reason: OffsetFailure, status: i32) -> SolidError {
    Failure::new(OP, reason).with_status(status).into_error()
}

/// Pure options controlling Stage S5 boundary extraction and post-extraction cleanup.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExtractOptions {
    /// Replace non-`Plane` planar faces (such as planar B-splines or planar step walls) with
    /// exact [`Plane`] surfaces and remove obsolete seam edges.
    pub canonicalize_planes: bool,
    /// Remove redundant topological edges and vertices left behind after deleting internal
    /// arrangement faces (`remove_topological_edges_and_vertices`).
    pub merge_redundant_splits: bool,
    /// When [`Self::merge_redundant_splits`] is enabled, restrict redundant-edge removal to
    /// edges separating two `StepWall` faces while keeping all input/offset face splits and
    /// topological vertices (`merge_sheet_side_walls`).
    pub merge_step_walls_only: bool,
    /// Re-intersect adjacent analytic faces so boundary edges keep exact analytic curves
    /// (`make_edges_on_analytics_exact`).
    pub make_analytic_edges_exact: bool,
    /// Run full level-2 B-rep validation (`check_brep(..., CheckLevel::Level2)`) on caller-named
    /// extracted solids before accepting the result.
    pub validate_level2: bool,
}

impl Default for ExtractOptions {
    fn default() -> Self {
        Self {
            canonicalize_planes: true,
            merge_redundant_splits: true,
            merge_step_walls_only: false,
            make_analytic_edges_exact: true,
            validate_level2: false,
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
fn with_simple_notification_stores<R>(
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
    if matches!(
        surface.kind(),
        SurfaceKind::Plane(_)
            | SurfaceKind::Sphere(_)
            | SurfaceKind::Cone(_)
            | SurfaceKind::Torus(_)
    ) {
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
fn seed_missing_live_records(
    brep: &Brep,
    key_of: &dyn Fn(EntityRef) -> solidcore_kernel::geom::object::ObjectRef,
    records: &mut solidcore_kernel::topology::topology::NotifyRecords,
) {
    let brep_key = key_of(EntityRef::Brep(BrepId::from_index(0))).key;
    if !records.contains_key(&brep_key) {
        records.insert(brep_key, Topology::new());
    }
    for entity in attributes::live_entities(brep) {
        let key = key_of(entity).key;
        if !records.contains_key(&key) {
            records.insert(key, Topology::new());
        }
    }
}

fn copy_provenance(
    k: &mut Kernel,
    brep: &Brep,
    raw: &RawOffsetSurface,
    arrangement: &Arrangement,
    copy_map: &CopyBrepMap<EntityRef>,
    source_brep: Option<&Brep>,
    notifications: &mut OffsetNotifications<'_>,
) -> Result<()> {
    let mut piece_by_face: BTreeMap<FaceId, usize> = BTreeMap::new();
    for (idx, piece) in arrangement.pieces.iter().enumerate() {
        piece_by_face.insert(piece.face, idx);
    }

    let mut thickened_sources: BTreeSet<FaceId> = BTreeSet::new();
    for sheet in &raw.sheets {
        if let SheetRole::OffsetFace {
            source,
            side: SheetSide::Reversed,
            ..
        } = sheet.role
        {
            thickened_sources.insert(source);
        }
    }

    let mut face_source: BTreeMap<FaceId, FaceId> = BTreeMap::new();
    let mut step_wall_edge: BTreeMap<FaceId, EdgeId> = BTreeMap::new();
    let mut offset_roles: BTreeMap<FaceId, i64> = BTreeMap::new();
    for copy_f in bp1::faces(brep, None)? {
        let Some(EntityRef::Face(orig_f)) = copy_map.get_at(Some(EntityRef::Face(copy_f)))? else {
            continue;
        };
        let Some(&piece_idx) = piece_by_face.get(&orig_f) else {
            continue;
        };
        let Some(piece) = arrangement.pieces.get(piece_idx) else {
            continue;
        };
        if let Some(&(src_f, _)) = piece.sources_b.first() {
            face_source.insert(copy_f, src_f);
            continue;
        }
        let mut role_set = false;
        for &(sid, _) in &piece.sources_sigma {
            let Some(sheet) = raw.sheets.get(sid.0) else {
                continue;
            };
            match sheet.role {
                SheetRole::OffsetFace {
                    source,
                    displacement,
                    ..
                } => {
                    face_source.insert(copy_f, source);
                    if !(thickened_sources.contains(&source) && displacement == 0.0) {
                        offset_roles.insert(copy_f, ids::OFFSET_ROLE_COPY);
                    }
                    role_set = true;
                    break;
                }
                SheetRole::StepWall { edge, .. } => {
                    step_wall_edge.entry(copy_f).or_insert(edge);
                }
                SheetRole::ApexCap { .. } | SheetRole::CornerStep { .. } => {}
            }
        }
        if !role_set && step_wall_edge.contains_key(&copy_f) {
            offset_roles.insert(copy_f, ids::OFFSET_ROLE_EDGE);
        }
    }

    seed_missing_live_records(brep, notifications.result_key_of, notifications.records);
    let brep_entity = EntityRef::Brep(BrepId::from_index(0));
    let mut copy_attr =
        |k: &mut Kernel, entity_from: EntityRef, entity_to: EntityRef| -> Result<()> {
            let from = (notifications.original_key_of)(entity_from);
            let to = (notifications.result_key_of)(entity_to);
            if !notifications.records.contains_key(&from.key) {
                notifications.records.insert(from.key, Topology::new());
            }
            if !notifications.records.contains_key(&to.key) {
                notifications.records.insert(to.key, Topology::new());
            }
            notify_topology(
                notifications.records,
                notifications.attributes,
                Some(&mut k.context),
                NotifyOperation::Copy,
                from,
                Some(to),
                None,
                None,
            )
        };

    let mut orig_edges_by_face_pair: BTreeMap<(FaceId, FaceId), Vec<EdgeId>> = BTreeMap::new();
    if let Some(src) = source_brep {
        for src_edge in bp1::edges(src, None)? {
            k.check_cancelled(OP)?;
            let faces = edge::faces(src, src_edge, None)?;
            for (i, &fa) in faces.iter().enumerate() {
                for &fb in faces.iter().skip(i + 1) {
                    if fa != fb {
                        let key = if fa < fb { (fa, fb) } else { (fb, fa) };
                        orig_edges_by_face_pair
                            .entry(key)
                            .or_default()
                            .push(src_edge);
                    }
                }
            }
        }
    }

    copy_attr(k, brep_entity, brep_entity)?;
    for (&copy_f, &src_f) in &face_source {
        copy_attr(k, EntityRef::Face(src_f), EntityRef::Face(copy_f))?;
    }
    for copy_e in bp1::edges(brep, None)? {
        let incident = edge::faces(brep, copy_e, None)?;
        let has_offset_face = incident.iter().any(|f| face_source.contains_key(f));
        if !has_offset_face {
            continue;
        }
        let step_src_edge = incident.iter().find_map(|f| step_wall_edge.get(f).copied());
        if let Some(src_edge) = step_src_edge {
            copy_attr(k, EntityRef::Edge(src_edge), EntityRef::Edge(copy_e))?;
        } else if let Some(src) = source_brep {
            let mut src_faces: BTreeSet<FaceId> = BTreeSet::new();
            for f in &incident {
                if let Some(&sf) = face_source.get(f) {
                    src_faces.insert(sf);
                }
            }
            if src_faces.len() == 2 {
                let mut iter = src_faces.into_iter();
                if let (Some(sf0), Some(sf1)) = (iter.next(), iter.next()) {
                    let key = if sf0 < sf1 { (sf0, sf1) } else { (sf1, sf0) };
                    if let Some(candidates) = orig_edges_by_face_pair.get(&key) {
                        if let [only] = candidates.as_slice() {
                            copy_attr(k, EntityRef::Edge(*only), EntityRef::Edge(copy_e))?;
                        } else if !candidates.is_empty() {
                            if let Ok(Some(c_curve)) = edge::curve(brep, copy_e) {
                                if let Ok(c_ivl) = edge::interval(brep, copy_e) {
                                    if let Ok(c_mid) = c_curve.evaluate_point(k, c_ivl.mid()) {
                                        let mut best: Option<(f64, EdgeId)> = None;
                                        for &cand_e in candidates {
                                            k.check_cancelled(OP)?;
                                            let Ok(Some(s_curve)) = edge::curve(src, cand_e) else {
                                                continue;
                                            };
                                            let Ok(s_ivl) = edge::interval(src, cand_e) else {
                                                continue;
                                            };
                                            let Ok(s_mid) = s_curve.evaluate_point(k, s_ivl.mid())
                                            else {
                                                continue;
                                            };
                                            let dist = c_mid.distance(s_mid);
                                            if best.is_none_or(|(bd, _)| dist < bd) {
                                                best = Some((dist, cand_e));
                                            }
                                        }
                                        if let Some((_, best_edge)) = best {
                                            copy_attr(
                                                k,
                                                EntityRef::Edge(best_edge),
                                                EntityRef::Edge(copy_e),
                                            )?;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    for (copy_f, role) in offset_roles {
        let key = (notifications.result_key_of)(EntityRef::Face(copy_f)).key;
        let attr = Attribute::long(ids::OFFSET_ROLE, role, Behavior::Copy);
        let handle = notifications.attributes.insert(attr)?;
        notifications.attributes.add_attribute(key, handle)?;
    }
    Ok(())
}

fn collect_step_wall_faces(
    brep: &Brep,
    raw: &RawOffsetSurface,
    arrangement: &Arrangement,
    copy_map: &CopyBrepMap<EntityRef>,
) -> Result<BTreeSet<FaceId>> {
    let mut piece_by_face: BTreeMap<FaceId, usize> = BTreeMap::new();
    for (idx, piece) in arrangement.pieces.iter().enumerate() {
        piece_by_face.insert(piece.face, idx);
    }
    let mut step_walls = BTreeSet::new();
    for copy_f in bp1::faces(brep, None)? {
        let Some(EntityRef::Face(orig_f)) = copy_map.get_at(Some(EntityRef::Face(copy_f)))? else {
            continue;
        };
        let Some(&piece_idx) = piece_by_face.get(&orig_f) else {
            continue;
        };
        let Some(piece) = arrangement.pieces.get(piece_idx) else {
            continue;
        };
        if !piece.sources_b.is_empty() {
            continue;
        }
        let mut has_step_wall = false;
        let mut has_offset_face = false;
        for &(sid, _) in &piece.sources_sigma {
            if let Some(sheet) = raw.sheets.get(sid.0) {
                match sheet.role {
                    SheetRole::StepWall { .. } | SheetRole::CornerStep { .. } => {
                        has_step_wall = true;
                    }
                    SheetRole::OffsetFace { .. } => has_offset_face = true,
                    SheetRole::ApexCap { .. } => {}
                }
            }
        }
        if has_step_wall && !has_offset_face {
            step_walls.insert(copy_f);
        }
    }
    Ok(step_walls)
}

type FaceProvenanceMap = BTreeMap<FaceId, (Vec<FaceId>, Vec<SheetId>)>;

fn collect_face_provenance(
    brep: &Brep,
    arrangement: &Arrangement,
    copy_map: &CopyBrepMap<EntityRef>,
) -> Result<FaceProvenanceMap> {
    let mut piece_by_face: BTreeMap<FaceId, usize> = BTreeMap::new();
    for (idx, piece) in arrangement.pieces.iter().enumerate() {
        piece_by_face.insert(piece.face, idx);
    }
    let mut prov: FaceProvenanceMap = BTreeMap::new();
    for copy_f in bp1::faces(brep, None)? {
        let Some(EntityRef::Face(orig_f)) = copy_map.get_at(Some(EntityRef::Face(copy_f)))? else {
            continue;
        };
        let Some(&piece_idx) = piece_by_face.get(&orig_f) else {
            continue;
        };
        let Some(piece) = arrangement.pieces.get(piece_idx) else {
            continue;
        };
        let mut src_b: Vec<FaceId> = piece.sources_b.iter().map(|&(f, _)| f).collect();
        src_b.sort();
        src_b.dedup();
        let mut src_s: Vec<SheetId> = piece.sources_sigma.iter().map(|&(s, _)| s).collect();
        src_s.sort();
        src_s.dedup();
        if !src_b.is_empty() || !src_s.is_empty() {
            prov.insert(copy_f, (src_b, src_s));
        }
    }
    Ok(prov)
}

fn sphere_seam_split_wide(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
) -> Result<Option<seam_turn::SeamSplit>> {
    if let Some(split) = seam_turn::sphere_seam_split(k, b, e, &[])? {
        return Ok(Some(split));
    }
    let faces = edge::faces(b, e, None)?;
    let &[f, g] = faces.as_slice() else {
        return Ok(None);
    };
    if f == g {
        return Ok(None);
    }
    let Some(surface) = b.face(f)?.surface.clone() else {
        return Ok(None);
    };
    let SurfaceKind::Sphere(sphere) = surface.kind() else {
        return Ok(None);
    };
    let domain = sphere.base.anal_uv_domain.u_interval();
    if domain.length() < 360.0 {
        return Ok(None);
    }
    let position = *sphere.base.position();
    let within = b.tolerance();
    match b.face(g)?.surface.as_ref().map(Surface::kind) {
        Some(SurfaceKind::Sphere(other))
            if (other.base.position().origin() - position.origin()).length() <= within
                && (other.radius - sphere.radius).abs() <= within
                && other.inside_out() == sphere.inside_out() => {}
        _ => return Ok(None),
    }
    let (Some(s), Some(z)) = edge::start_end_vertices(b, e)? else {
        return Ok(None);
    };
    if s == z {
        return Ok(None);
    }
    let turn = 2.0 * PI;
    let seam = domain.min().to_radians();
    let (sin, cos) = det::sin_cos(seam);
    let ruling = position.x_axis() * cos + position.y_axis() * sin;
    let across = position.z_axis().cross(ruling);
    for v in [s, z] {
        let d = b.vertex(v)?.point - position.origin();
        let vtol = vertex::tolerance(b, v)?.max(k.tolerances.zone_tol_3d);
        let off_axis = det::hypot(d.dot(position.x_axis()), d.dot(position.y_axis()));
        if off_axis > vtol && (d.dot(ruling) <= vtol || d.dot(across).abs() > vtol) {
            return Ok(None);
        }
    }
    let mut windows = Vec::new();
    for face in [f, g] {
        for fe in face4::edges(b, face, None, false, None)? {
            k.check_cancelled(OP)?;
            if edge::faces(b, fe, None)?.as_slice() == [face] && edge::is_seam(k, b, fe)? {
                return Ok(None);
            }
            if let Some(w) = seam_turn::edges_arc_off_axis(k, b, &position, &[fe])? {
                if w.1 < PI {
                    windows.push(w);
                    continue;
                }
            }
            match seam_turn::edge_arcs(k, b, &position, fe)? {
                Some(arcs) => windows.extend(arcs),
                None => return Ok(None),
            }
        }
    }
    let Some(gap) = seam_turn::widest_gap(&mut windows) else {
        return Ok(None);
    };
    let by = (gap.0 + 0.5 * gap.1 - seam).rem_euclid(turn);
    Ok(Some(seam_turn::SeamSplit {
        edge: e,
        faces: [f, g],
        ends: [s, z],
        turned: seam_turn::turned_by(k, &surface, &position, by)?,
        was: surface,
    }))
}

fn find_mapped_edge(
    trial: &Brep,
    map: &CopyBrepMap<EntityRef>,
    orig: EdgeId,
) -> Result<Option<EdgeId>> {
    for e in bp1::edges(trial, None)? {
        if map.get_at(Some(EntityRef::Edge(e)))? == Some(EntityRef::Edge(orig)) {
            return Ok(Some(e));
        }
    }
    Ok(None)
}

fn find_mapped_face(
    trial: &Brep,
    map: &CopyBrepMap<EntityRef>,
    orig: FaceId,
) -> Result<Option<FaceId>> {
    for f in bp1::faces(trial, None)? {
        if map.get_at(Some(EntityRef::Face(f)))? == Some(EntityRef::Face(orig)) {
            return Ok(Some(f));
        }
    }
    Ok(None)
}

fn find_mapped_vertex(
    trial: &Brep,
    map: &CopyBrepMap<EntityRef>,
    orig: VertexId,
) -> Result<Option<VertexId>> {
    for v in bp1::vertices(trial, None)? {
        if map.get_at(Some(EntityRef::Vertex(v)))? == Some(EntityRef::Vertex(orig)) {
            return Ok(Some(v));
        }
    }
    Ok(None)
}

fn join_same_source_seam_splits(
    k: &mut Kernel,
    brep: &mut Brep,
    face_prov: &FaceProvenanceMap,
) -> Result<()> {
    let max_iters = bp1::edges(brep, None)?.len();
    for _ in 0..max_iters {
        k.check_cancelled(OP)?;
        let mut joined_any = false;
        let edges = bp1::edges(brep, None)?;
        for e in edges {
            k.check_cancelled(OP)?;
            let edge_faces = edge::faces(brep, e, None)?;
            let &[f0, f1] = edge_faces.as_slice() else {
                continue;
            };
            let same_source = match (face_prov.get(&f0), face_prov.get(&f1)) {
                (Some((b0, s0)), Some((b1, s1))) => {
                    b0.is_empty() && b1.is_empty() && !s0.is_empty() && s0 == s1
                }
                _ => false,
            };
            if !same_source {
                continue;
            }
            let split = match seam_turn::seam_split(k, brep, e, &[])? {
                Some(s) => Some(s),
                None => sphere_seam_split_wide(k, brep, e)?,
            };
            let Some(split) = split else {
                continue;
            };
            let [fa, fb] = split.faces;
            let [va, vb] = split.ends;

            let mut trial_map: CopyBrepMap<EntityRef> = CopyBrepMap::new();
            let mut trial = copy_brep(k, brep, Some(&mut trial_map), None, false, true)?;
            let (Some(e_t), Some(fa_t), Some(fb_t), Some(va_t), Some(vb_t)) = (
                find_mapped_edge(&trial, &trial_map, split.edge)?,
                find_mapped_face(&trial, &trial_map, fa)?,
                find_mapped_face(&trial, &trial_map, fb)?,
                find_mapped_vertex(&trial, &trial_map, va)?,
                find_mapped_vertex(&trial, &trial_map, vb)?,
            ) else {
                continue;
            };

            let before_faces = bp1::faces(brep, None)?.len();
            match seam_turn::join_across_seam(
                k,
                &mut trial,
                e_t,
                [fa_t, fb_t],
                [va_t, vb_t],
                &split.turned,
            ) {
                Err(err) if err.is_cancelled() => return Err(err),
                Err(_) => continue,
                Ok(_) => {}
            }
            trial.refresh_cached_topology();
            if bp1::faces(&trial, None)?.len() >= before_faces || !brep_is_manifold_solid(&trial)? {
                continue;
            }

            let prev_edit = brep.editing_enabled();
            brep.set_editing_enabled(false);
            let join_res = seam_turn::join_across_seam(
                k,
                brep,
                split.edge,
                split.faces,
                split.ends,
                &split.turned,
            );
            brep.set_editing_enabled(prev_edit);
            join_res?;
            brep.refresh_cached_topology();
            joined_any = true;
            break;
        }
        if !joined_any {
            break;
        }
    }
    Ok(())
}

fn run_post_extract_pass(
    k: &mut Kernel,
    brep: &mut Brep,
    options: ExtractOptions,
    step_wall_faces: &BTreeSet<FaceId>,
    face_prov: &FaceProvenanceMap,
    notifications: Option<&mut OffsetNotifications<'_>>,
) -> Result<()> {
    let run_with_stores = |k: &mut Kernel,
                           brep: &mut Brep,
                           stores: &mut NotificationStores<'_>|
     -> Result<()> {
        if options.canonicalize_planes {
            let prev_edit = brep.editing_enabled();
            brep.set_editing_enabled(true);
            let canon_res = (|| -> Result<()> {
                let faces = bp1::faces(brep, None)?;
                for f in faces {
                    k.check_cancelled(OP)?;
                    canonicalize_planar_face(k, brep, f, stores)?;
                }
                Ok(())
            })();
            brep.set_editing_enabled(prev_edit);
            canon_res?;
        }

        if options.merge_redundant_splits {
            let restrict_step_walls = options.merge_step_walls_only && !step_wall_faces.is_empty();
            if std::env::var_os("DIAG_OPS").is_some() {
                eprintln!(
                    "DIAG_OPS post_extract start: faces={} edges={} restrict_step_walls={} manifold={:?}",
                    bp1::faces(brep, None)?.len(),
                    bp1::edges(brep, None)?.len(),
                    restrict_step_walls,
                    brep_is_manifold_solid(brep)
                );
                for f in bp1::faces(brep, None)? {
                    let kind_name = brep.face(f)?.surface.as_ref().map(|s| match s.kind() {
                        SurfaceKind::Sphere(_) => "Sphere",
                        SurfaceKind::Cone(_) => "Cone",
                        SurfaceKind::Torus(_) => "Torus",
                        SurfaceKind::BSpline(_) => "BSpline",
                        SurfaceKind::Plane(_) => "Plane",
                        _ => "Other",
                    });
                    if let Some(kind_name) = kind_name {
                        if kind_name != "Plane" {
                            let mut has_seam = false;
                            for fe in face4::edges(brep, f, None, false, None)? {
                                if edge::is_seam_of_surface(k, brep, fe, f)? {
                                    has_seam = true;
                                }
                            }
                            eprintln!(
                                "DIAG_OPS non-plane face {f:?}: kind={kind_name} has_seam={has_seam}"
                            );
                        }
                    }
                }
            }
            if !restrict_step_walls {
                join_same_source_seam_splits(k, brep, face_prov)?;
            }
            if std::env::var_os("DIAG_OPS").is_some() {
                eprintln!(
                    "DIAG_OPS post_extract after join_seam: faces={} edges={}",
                    bp1::faces(brep, None)?.len(),
                    bp1::edges(brep, None)?.len()
                );
            }
            let mut keep_edges = Vec::new();
            let mut keep_vertices = Vec::new();
            let mut keep_distinct_edges = Vec::new();
            let mut keep_distinct_verts = Vec::new();
            let mut has_same_source_edge = false;
            if restrict_step_walls {
                for e in bp1::edges(brep, None)? {
                    let edge_faces = edge::faces(brep, e, None)?;
                    let between_walls = edge_faces.len() == 2
                        && edge_faces.iter().all(|f| step_wall_faces.contains(f));
                    if !between_walls {
                        keep_edges.push(e);
                    }
                }
                keep_vertices = bp1::topological_vertices(k, brep)?;
            } else {
                let mut same_source_verts: BTreeSet<VertexId> = BTreeSet::new();
                for e in bp1::edges(brep, None)? {
                    let edge_faces = edge::faces(brep, e, None)?;
                    let same_source = edge_faces.len() == 2
                        && match (
                            edge_faces.first().and_then(|f| face_prov.get(f)),
                            edge_faces.get(1).and_then(|f| face_prov.get(f)),
                        ) {
                            (Some(p0), Some(p1)) => p0 == p1,
                            _ => false,
                        };
                    if same_source {
                        has_same_source_edge = true;
                        for v in brep.edge(e)?.vertices {
                            same_source_verts.insert(v);
                        }
                    } else {
                        keep_distinct_edges.push(e);
                    }
                }
                if has_same_source_edge {
                    keep_distinct_verts = bp1::vertices(brep, None)?
                        .into_iter()
                        .filter(|v| !same_source_verts.contains(v))
                        .collect();
                }
            }
            let mut seam_edges: Vec<EdgeId> = Vec::new();
            for e in bp1::edges(brep, None)? {
                let e_faces = edge::faces(brep, e, None)?;
                let mut is_seam = edge::is_seam(k, brep, e)?;
                if !is_seam {
                    for f in e_faces {
                        if edge::is_seam_of_surface(k, brep, e, f)? {
                            is_seam = true;
                            break;
                        }
                    }
                }
                if is_seam {
                    seam_edges.push(e);
                }
            }
            for se in &seam_edges {
                if !keep_edges.contains(se) {
                    keep_edges.push(*se);
                }
                if !keep_distinct_edges.contains(se) {
                    keep_distinct_edges.push(*se);
                }
            }
            let prev_edit = brep.editing_enabled();
            brep.set_editing_enabled(true);
            let merge_res = NotifyState::from_kernel_stores(stores).with_kernel_env(k, |k, env| {
                if restrict_step_walls {
                    bp5::remove_topological_with_notifications(
                        k,
                        brep,
                        Some(keep_edges.as_slice()),
                        Some(keep_vertices.as_slice()),
                        Some(env),
                    )
                } else {
                    if has_same_source_edge {
                        bp5::remove_splits_of_one_sweep_with_notifications(
                            k,
                            brep,
                            Some(keep_distinct_edges.as_slice()),
                            Some(keep_distinct_verts.as_slice()),
                            Some(env),
                        )?;
                    }
                    let keep_seams = (!seam_edges.is_empty()).then_some(seam_edges.as_slice());
                    bp5::remove_topological_with_notifications(k, brep, keep_seams, None, Some(env))
                }
            });
            brep.set_editing_enabled(prev_edit);
            merge_res?;
            if std::env::var_os("DIAG_OPS").is_some() {
                eprintln!(
                    "DIAG_OPS post_extract after merge: faces={} edges={} manifold={:?}",
                    bp1::faces(brep, None)?.len(),
                    bp1::edges(brep, None)?.len(),
                    brep_is_manifold_solid(brep)
                );
            }
        }

        if options.make_analytic_edges_exact {
            make_edges_on_analytics_exact(k, brep, stores)?;
            if std::env::var_os("DIAG_OPS").is_some() {
                eprintln!(
                    "DIAG_OPS post_extract after make_analytic_exact: faces={} edges={} manifold={:?}",
                    bp1::faces(brep, None)?.len(),
                    bp1::edges(brep, None)?.len(),
                    brep_is_manifold_solid(brep)
                );
            }
        }
        Ok(())
    };

    match notifications {
        Some(n) => {
            let mut stores = NotificationStores {
                records: &mut *n.records,
                attributes: &mut *n.attributes,
                key_of: n.result_key_of,
            };
            run_with_stores(k, brep, &mut stores)
        }
        None => {
            with_simple_notification_stores(brep, |brep, stores| run_with_stores(k, brep, stores))
        }
    }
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
/// 4. Optionally canonicalizes planar faces, removes redundant split edges/vertices, makes
///    edges on analytic faces exact, and shrinks face `uv_domain` bounds tightly to trim loops.
/// 5. Verifies [`brep_is_manifold_solid`] before returning the extracted `Brep`.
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
    extract_solid_inner(k, arrangement, labelled, *options, None, None, None)
}

fn order_regions_from_infinite(k: &Kernel, brep: &mut Brep) -> Result<()> {
    let listed = bp1::regions(brep, None)?;
    if listed.len() <= 2 {
        return Ok(());
    }
    let Some(inf) = brep.infinite_region() else {
        return Ok(());
    };
    let mut visited: BTreeSet<RegionId> = BTreeSet::new();
    let mut bfs_order: Vec<RegionId> = Vec::new();
    let mut queue: VecDeque<RegionId> = VecDeque::new();
    if visited.insert(inf) {
        bfs_order.push(inf);
        queue.push_back(inf);
    }
    while let Some(reg) = queue.pop_front() {
        k.check_cancelled(OP)?;
        let shells = brep.region(reg)?.shells.clone();
        for s in shells {
            let fus = brep.shell(s)?.get_faceuses()?;
            for fu in fus {
                let Some(mate) = brep.faceuse(fu)?.mate else {
                    continue;
                };
                let Some(mate_shell) = brep.faceuse(mate)?.shell else {
                    continue;
                };
                let Some(mate_reg) = brep.shell(mate_shell)?.region else {
                    continue;
                };
                if visited.insert(mate_reg) {
                    bfs_order.push(mate_reg);
                    queue.push_back(mate_reg);
                }
            }
        }
    }
    for &reg in &listed {
        if visited.insert(reg) {
            bfs_order.push(reg);
        }
    }
    if bfs_order == listed || bfs_order.len() != listed.len() {
        return Ok(());
    }
    let mut snapshots: Vec<(Vec<solidcore_kernel::topology::ShellId>, i32)> = Vec::new();
    for &r in &bfs_order {
        let rec = brep.region(r)?;
        snapshots.push((rec.shells.clone(), rec.is_void));
    }
    for (slot_r, (shells, is_void)) in listed.iter().copied().zip(snapshots) {
        {
            let reg_mut = brep.region_mut(slot_r)?;
            reg_mut.shells.clone_from(&shells);
            reg_mut.is_void = is_void;
        }
        for s in shells {
            brep.shell_mut(s)?.region = Some(slot_r);
        }
    }
    brep.set_infinite_region_record(listed.first().copied());
    brep.refresh_cached_topology();
    Ok(())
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

fn extract_solid_inner(
    k: &mut Kernel,
    arrangement: &Arrangement,
    labelled: &LabelledArrangement,
    options: ExtractOptions,
    raw: Option<&RawOffsetSurface>,
    source_brep: Option<&Brep>,
    mut notifications: Option<&mut OffsetNotifications<'_>>,
) -> Result<Brep> {
    let (mut brep, copy_map) = extract_material_mapped(k, arrangement, labelled)?;
    if let Some(ref notifications) = notifications {
        brep.set_key(notifications.result_brep.key);
    }

    if bp1::regions(&brep, None)?.len() > 1 {
        let prev_edit = brep.editing_enabled();
        brep.set_editing_enabled(false);
        let inf_status = stitch::find_and_set_infinite_region(
            k,
            &mut brep,
            None,
            bp1::SetRegionVoidType::NestedSolid,
            None,
        )
        .and_then(|()| enclosing::put_enclosing_shells_first(k, &mut brep));
        brep.set_editing_enabled(prev_edit);
        inf_status?;
    }

    if bp5::alternating_void_flags(&brep)?.is_none() {
        return Err(failed(OffsetFailure::Defect {
            why: "extracted boundary faces do not alternate cleanly between material and void",
        }));
    }
    bp5::set_alternating_void_flags(&mut brep)?;
    order_regions_from_infinite(k, &mut brep)?;

    if let (Some(raw), Some(ref mut notif)) = (raw, notifications.as_deref_mut()) {
        copy_provenance(k, &brep, raw, arrangement, &copy_map, source_brep, notif)?;
    }

    let step_wall_faces = if options.merge_step_walls_only {
        match raw {
            Some(r) => collect_step_wall_faces(&brep, r, arrangement, &copy_map)?,
            None => BTreeSet::new(),
        }
    } else {
        BTreeSet::new()
    };

    let face_prov = if options.merge_redundant_splits {
        collect_face_provenance(&brep, arrangement, &copy_map)?
    } else {
        BTreeMap::new()
    };

    run_post_extract_pass(
        k,
        &mut brep,
        options,
        &step_wall_faces,
        &face_prov,
        notifications.as_deref_mut(),
    )?;

    bp4::shrink_geometry(k, &mut brep)?;
    bp2::create_missing_uv_trim_curves(k, &mut brep)?;
    super::arrangement::repair_periodic_seam_uv_trims(k, &mut brep)?;
    for e in bp1::edges(&brep, None)? {
        if let Some(solidcore_kernel::curve::curve::CurveKind::Line(l)) = brep
            .edge_mut(e)?
            .curve
            .as_mut()
            .map(solidcore_kernel::curve::curve::Curve::kind_mut)
        {
            if l.base().gw_nurb().is_none() {
                let _ = l.make_nurb();
            }
        }
    }
    if let Some(notif) = notifications {
        if source_brep
            .is_some_and(|s| s.naming() == solidcore_kernel::topology::NamingScheme::Caller)
        {
            for f in bp1::faces(&brep, None)? {
                let owner = (notif.result_key_of)(EntityRef::Face(f));
                let face_tol = brep.face(f)?.tolerance;
                if let Some(surf) = brep.face_mut(f)?.surface.as_mut() {
                    surf.set_owner(Some(owner));
                    surf.set_owner_zone_tol_3d(Some(face_tol));
                }
                brep.set_geometry_owner_key(EntityRef::Face(f), Some(owner));
            }
            for e in bp1::edges(&brep, None)? {
                let owner = (notif.result_key_of)(EntityRef::Edge(e));
                let edge_tol = brep.edge(e)?.tolerance;
                if let Some(crv) = brep.edge_mut(e)?.curve.as_mut() {
                    crv.set_owner(Some(owner), None);
                    crv.set_owner_zone_tol_3d(Some(edge_tol));
                }
                brep.set_geometry_owner_key(EntityRef::Edge(e), Some(owner));
            }
            let eu_ids: Vec<_> = brep.edgeuses().iter().map(|(id, _)| id).collect();
            for eu in eu_ids {
                let owner = (notif.result_key_of)(EntityRef::Edgeuse(eu));
                if let Some(uv) = brep.edgeuse_mut(eu)?.uv_trim_curve.as_mut() {
                    uv.set_owner(Some(owner), None);
                }
                brep.set_geometry_owner_key(EntityRef::Edgeuse(eu), Some(owner));
            }
            brep.set_naming(solidcore_kernel::topology::NamingScheme::Caller);
        }
    }
    brep.refresh_cached_topology();
    if !brep_is_manifold_solid(&brep)? {
        return Err(failed(OffsetFailure::Defect {
            why: "extracted boundary failed manifold solid verification",
        }));
    }
    if options.validate_level2 && brep.naming() != solidcore_kernel::topology::NamingScheme::Unknown
    {
        match crate::topology::brep::validation::check_brep(
            k,
            &mut brep,
            crate::topology::brep::validation::CheckLevel::Level2,
        ) {
            Ok(check) if check.is_valid() => {}
            Ok(_) => {
                return Err(failed(OffsetFailure::Defect {
                    why: "extracted boundary failed level-2 B-rep validation",
                }));
            }
            Err(SolidError::Unported { .. }) => {}
            Err(e) => return Err(e),
        }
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
    construct_offset_solid_inner(k, source_brep, spec, options, None)
}

/// Runs [`construct_offset_solid`] while copying caller provenance and attributes into `notifications`.
pub(in crate::offset) fn construct_offset_solid_with_notifications(
    k: &mut Kernel,
    source_brep: &mut Brep,
    spec: &OffsetSpec,
    options: &ConstructionOptions,
    notifications: &mut OffsetNotifications<'_>,
) -> Result<Brep> {
    construct_offset_solid_inner(k, source_brep, spec, options, Some(notifications))
}

fn construct_offset_solid_inner(
    k: &mut Kernel,
    source_brep: &mut Brep,
    spec: &OffsetSpec,
    options: &ConstructionOptions,
    notifications: Option<&mut OffsetNotifications<'_>>,
) -> Result<Brep> {
    construct_offset_solid_with_optional_notifications(k, source_brep, spec, options, notifications)
}

fn construct_offset_solid_with_optional_notifications(
    k: &mut Kernel,
    source_brep: &mut Brep,
    spec: &OffsetSpec,
    options: &ConstructionOptions,
    notifications: Option<&mut OffsetNotifications<'_>>,
) -> Result<Brep> {
    k.check_cancelled(OP)?;
    let mut min_src_tol = f64::INFINITY;
    for e in bp1::edges(source_brep, None)? {
        min_src_tol = min_src_tol.min(source_brep.edge(e)?.tolerance);
    }
    for v in bp1::vertices(source_brep, None)? {
        min_src_tol = min_src_tol.min(source_brep.vertex(v)?.tolerance);
    }
    let preserve_tol_floor = min_src_tol.is_finite() && min_src_tol > source_brep.tolerance();

    let raw = build_raw_offset_surface(k, source_brep, spec, &options.mitre)?;
    let source_opt = match spec {
        OffsetSpec::Thicken { .. } => None,
        OffsetSpec::Shell { .. } | OffsetSpec::SolidOffset { .. } | OffsetSpec::PerFace { .. } => {
            Some(&*source_brep)
        }
    };
    let arrangement = build_arrangement(k, source_opt, &raw, &options.arrangement)?;
    let labelled = label_arrangement(k, &arrangement, Some(&raw), spec)?;
    let mut out = extract_solid_inner(
        k,
        &arrangement,
        &labelled,
        options.extract,
        Some(&raw),
        Some(&*source_brep),
        notifications,
    )?;

    if matches!(spec, OffsetSpec::Shell { thickness, .. } if *thickness < 0.0) {
        let src_material = bp1::regions(source_brep, None)?
            .into_iter()
            .filter(|&r| source_brep.region(r).is_ok_and(|reg| reg.is_void == 0))
            .count();
        let out_material = bp1::regions(&out, None)?
            .into_iter()
            .filter(|&r| out.region(r).is_ok_and(|reg| reg.is_void == 0))
            .count();
        if src_material == 1 && out_material > 1 {
            return Err(failed(OffsetFailure::Defect {
                why: "inward shell split a connected solid into disconnected material bodies",
            }));
        }
    }

    if preserve_tol_floor {
        for e in bp1::edges(&out, None)? {
            let edge_rec = out.edge_mut(e)?;
            if edge_rec.tolerance < min_src_tol {
                edge_rec.tolerance = min_src_tol;
            }
        }
        for v in bp1::vertices(&out, None)? {
            let vertex_rec = out.vertex_mut(v)?;
            if vertex_rec.tolerance < min_src_tol {
                vertex_rec.tolerance = min_src_tol;
            }
        }
        out.refresh_cached_topology();
    }

    Ok(out)
}
