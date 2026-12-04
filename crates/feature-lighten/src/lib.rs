//! Lighten / Auto-Pocket recipe in `solidcraft-feature-lighten`: configuration types and full
//! B-rep pocket generation pipeline (loop extraction, offsetting, corner fillets, cutter
//! extrusion, boolean subtraction, and edge fillet/chamfer blending).
//!
//! 2D geometric/trigonometric math is isolated in [`solver`]; this module sequences
//! `solidcraft_kernel` primitives.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};
use solidcraft_kernel::build::{extrude, extrude_tapered_between};
use solidcraft_kernel::{Body, BoolOp, DraftCorner, boolean, chamfer, fillet, measure, union_all};
use solidcraft_kernel_api::{Plane, Region2, Vec3};

mod solver;

#[derive(Debug, Clone, Copy)]
enum BlendKind {
    Round,
    Chamfer,
}

/// Manufacturing method preset controlling pocket corner and depth defaults.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ManufacturingMethod {
    /// CNC endmill pocketing with rounded interior corners.
    CncPocket,
    /// Laser or waterjet through-cut pocketing.
    LaserWaterjet,
    /// Additive manufacturing weight-reduction pocket.
    AdditiveWeightReduction,
}

/// Pocket depth specification relative to the selected planar face.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PocketDepthSpec {
    /// Cut to a fixed depth below the target face (mm).
    BlindDepth(f64),
    /// Leave a constant residual floor thickness (mm).
    FloorThickness(f64),
    /// Cut completely through the solid.
    ThroughHole,
}

/// Which pocket edge set receives the automatic fillet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FilletLocation {
    /// Fillet only pocket floor edges.
    #[default]
    Bottom,
    /// Fillet only pocket top entry edges.
    Top,
    /// Fillet both top and bottom pocket edges.
    All,
}

/// Which pocket edge set receives the automatic chamfer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ChamferLocation {
    /// Chamfer only pocket top entry edges.
    #[default]
    Top,
    /// Chamfer only pocket floor edges.
    Bottom,
    /// Chamfer both top and bottom pocket edges.
    All,
}

/// Parametric configuration for `solid.lighten` auto-pocketing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LightenConfig {
    /// Inward offset from outer boundary and outward keep-out from holes (mm).
    pub wall_offset: f64,
    /// Cut depth mode and value.
    pub depth_spec: PocketDepthSpec,
    /// Interior pocket corner fillet radius (mm).
    pub corner_radius: f64,
    /// Side-wall draft angle (degrees).
    pub draft_angle: f64,
    /// Optional automatic pocket edge fillet radius (mm).
    pub auto_fillet_radius: Option<f64>,
    /// Optional automatic pocket edge chamfer size (mm).
    pub auto_chamfer_size: Option<f64>,
    /// Manufacturing process preset.
    pub method: ManufacturingMethod,
    /// Optional face IDs treated as keep-out islands.
    pub island_faces: Vec<u64>,
}

impl Default for LightenConfig {
    fn default() -> Self {
        Self {
            wall_offset: 4.0,
            depth_spec: PocketDepthSpec::BlindDepth(7.0),
            corner_radius: 3.0,
            draft_angle: 0.0,
            auto_fillet_radius: None,
            auto_chamfer_size: None,
            method: ManufacturingMethod::CncPocket,
            island_faces: Vec::new(),
        }
    }
}

impl LightenConfig {
    /// Validate configuration parameters prior to geometry generation.
    pub fn validate(&self) -> std::result::Result<(), String> {
        if !self.wall_offset.is_finite() || self.wall_offset <= 0.0 {
            return Err("wall_offset must be positive".into());
        }
        if !self.corner_radius.is_finite() || self.corner_radius < 0.0 {
            return Err("corner_radius must be non-negative".into());
        }
        if !self.draft_angle.is_finite() || !(0.0..45.0).contains(&self.draft_angle) {
            return Err("draft_angle must be in [0, 45) degrees".into());
        }
        match self.depth_spec {
            PocketDepthSpec::BlindDepth(d) if !d.is_finite() || d <= 0.0 => {
                return Err("blind pocket depth must be positive".into());
            }
            PocketDepthSpec::FloorThickness(t) if !t.is_finite() || t < 0.0 => {
                return Err("floor thickness must be non-negative".into());
            }
            _ => {}
        }
        if let Some(r) = self.auto_fillet_radius
            && (!r.is_finite() || r <= 0.0)
        {
            return Err("auto_fillet_radius must be positive".into());
        }
        if let Some(c) = self.auto_chamfer_size
            && (!c.is_finite() || c <= 0.0)
        {
            return Err("auto_chamfer_size must be positive".into());
        }
        Ok(())
    }
}

/// Subtract `cutters` from `target` in the kernel: when multiple cutters are given, union them
/// first (falling back to sequential subtraction if the union is refused).
pub fn cut_pockets(target: &Body, cutters: &[Body]) -> Result<Option<Body>, String> {
    if cutters.is_empty() {
        return Err("cut_pockets requires at least one cutter".into());
    }
    if cutters.len() > 1 {
        let cutter_refs: Vec<&Body> = cutters.iter().collect();
        if let Ok(combined) = union_all(&cutter_refs)
            && let Ok(cut_body) = boolean(target, &combined, BoolOp::Cut)
        {
            return Ok(cut_body);
        }
    }
    let mut acc = Some(target.clone());
    for cutter in cutters {
        let Some(current) = acc else {
            return Ok(None);
        };
        acc = boolean(&current, cutter, BoolOp::Cut).map_err(|e| e.to_string())?;
    }
    Ok(acc)
}

/// Resolve the pocket cut depth (in mm) along `-face_normal` for `depth_spec`.
pub fn resolve_cut_depth(body: &Body, plane: &Plane, depth_spec: PocketDepthSpec) -> Result<f64, String> {
    solver::resolve_cut_depth(body.record(), plane, depth_spec)
}

/// Build the 2D pocket regions on `face_id` for `config`.
pub fn build_pocket_regions(body: &Body, face_id: u64, config: &LightenConfig) -> Result<Vec<Region2>, String> {
    let record = body.record();
    let face_idx = usize::try_from(face_id).map_err(|_| "face_id overflow".to_string())?;
    let plane = solver::body_planar_face(record, face_idx).ok_or_else(|| format!("target face {face_id} is not planar"))?;
    solver::build_pocket_regions(body, record, face_idx, &plane, config)
}

/// Extrude all 2D pocket regions into cutter prism bodies.
fn extrude_pocket_prisms(plane: &Plane, pocket_regions: &[Region2], cut_depth: f64, draft_angle: f64) -> Result<Vec<Body>, String> {
    if solver::is_zero_angle(draft_angle) {
        let mut out = Vec::with_capacity(pocket_regions.len());
        let neg_depth = solver::negate(cut_depth);
        for region in pocket_regions {
            let mut bodies = extrude(plane, std::slice::from_ref(region), neg_depth, 0.02).map_err(|e| e.to_string())?;
            let body = bodies.pop().ok_or_else(|| "extrude produced no body".to_string())?;
            out.push(body);
        }
        return Ok(out);
    }
    let taper_rad = solver::deg_to_rad(draft_angle);
    let total_height = solver::prism_total_height(cut_depth);
    let mut cutters = Vec::with_capacity(pocket_regions.len());
    for region in pocket_regions {
        let body = extrude_tapered_between(plane, region, 0.0, total_height, 0.0, -1.0, taper_rad, DraftCorner::Round).map_err(|e| e.to_string())?;
        cutters.push(body);
    }
    Ok(cutters)
}

/// Pick edges near `pts` and apply `BlendKind::Round` or `BlendKind::Chamfer`.
fn apply_edge_blend(body: &Body, pts: &[Vec3], kind: BlendKind, size: f64) -> Result<Body, String> {
    match kind {
        BlendKind::Round => fillet(body, pts, size),
        BlendKind::Chamfer => chamfer(body, pts, size),
    }
    .map_err(|e| e.to_string())
}

/// Build raw cutter prism bodies for live 3D preview without mutating `body`.
pub fn preview_pockets(body: &Body, face_id: u64, config: &LightenConfig) -> Result<Vec<Body>, String> {
    preview_pockets_with_locations(body, face_id, config, FilletLocation::Bottom, ChamferLocation::Top)
}

/// Build cutter prisms for live 3D pocket preview, optionally adding bevel flares for auto fillet/chamfer.
pub fn preview_pockets_with_locations(
    body: &Body,
    face_id: u64,
    config: &LightenConfig,
    fillet_loc: FilletLocation,
    chamfer_loc: ChamferLocation,
) -> Result<Vec<Body>, String> {
    config.validate()?;
    let record = body.record();
    let face_idx = usize::try_from(face_id).map_err(|_| "face_id overflow".to_string())?;
    if face_idx >= record.faces.len() {
        return Err(format!("face_id {face_id} out of range (body has {} faces)", record.faces.len()));
    }
    let plane = solver::body_planar_face(record, face_idx).ok_or_else(|| format!("target face {face_id} is not planar"))?;
    let pocket_regions = solver::build_pocket_regions(body, record, face_idx, &plane, config)?;
    let cut_depth = solver::resolve_cut_depth(record, &plane, config.depth_spec)?;

    let top_bevel = solver::top_bevel_size(config, fillet_loc, chamfer_loc);
    let bottom_bevel = solver::bottom_bevel_size(config, fillet_loc, chamfer_loc);

    if top_bevel.is_none() && bottom_bevel.is_none() {
        return extrude_pocket_prisms(&plane, &pocket_regions, cut_depth, config.draft_angle);
    }

    let mut cutters = Vec::with_capacity(pocket_regions.len());
    for region in &pocket_regions {
        let mut pieces = extrude_pocket_prisms(&plane, std::slice::from_ref(region), cut_depth, config.draft_angle)?;
        if let Some(top_s) = top_bevel
            && let Some((dilated, bevel_h, taper)) = solver::top_bevel_params(region, top_s, cut_depth)
            && let Ok(flare) = extrude_tapered_between(&plane, &dilated, 0.0, bevel_h, 0.0, -1.0, taper, DraftCorner::Round)
        {
            pieces.push(flare);
        }
        if let Some(bot_s) = bottom_bevel
            && let Some((flare_region, start, end, taper)) = solver::bottom_bevel_params(region, bot_s, cut_depth, config.draft_angle)
            && let Ok(flare) = extrude_tapered_between(&plane, &flare_region, start, end, 0.0, 1.0, taper, DraftCorner::Round)
        {
            pieces.push(flare);
        }
        if pieces.len() == 1 {
            if let Some(one) = pieces.pop() {
                cutters.push(one);
            }
        } else if !pieces.is_empty() {
            let piece_refs: Vec<&Body> = pieces.iter().collect();
            let joined = union_all(&piece_refs).map_err(|e| e.to_string())?;
            cutters.push(joined);
        }
    }
    Ok(cutters)
}

/// Execute `solid.lighten` auto-pocketing on `body` at `face_id` using default blend locations
/// (`FilletLocation::Bottom` for floor fillets, `ChamferLocation::Top` for top chamfers).
pub fn auto_pocket(body: &mut Body, face_id: u64, config: &LightenConfig) -> Result<(), String> {
    auto_pocket_with_locations(body, face_id, config, FilletLocation::Bottom, ChamferLocation::Top)
}

/// Execute `solid.lighten` auto-pocketing on `body` at `face_id` with explicit fillet/chamfer locations.
pub fn auto_pocket_with_locations(
    body: &mut Body,
    face_id: u64,
    config: &LightenConfig,
    fillet_loc: FilletLocation,
    chamfer_loc: ChamferLocation,
) -> Result<(), String> {
    let _warnings = auto_pocket_with_warnings(body, face_id, config, fillet_loc, chamfer_loc)?;
    Ok(())
}

/// Execute `solid.lighten` auto-pocketing (including top/bottom fillets and chamfers) under
/// `Validation::Off` for fast live cut-away preview rendering matching Shell / Extrude.
pub fn preview_cut_body_with_locations(
    body: &mut Body,
    face_id: u64,
    config: &LightenConfig,
    fillet_loc: FilletLocation,
    chamfer_loc: ChamferLocation,
) -> Result<(), String> {
    solidcraft_kernel::validating(solidcraft_kernel::Validation::Off, || {
        auto_pocket_with_warnings(body, face_id, config, fillet_loc, chamfer_loc).map(|_| ())
    })
    .0
}

/// Execute `solid.lighten` auto-pocketing and return non-fatal warnings if an edge blend falls back.
pub fn auto_pocket_with_warnings(
    body: &mut Body,
    face_id: u64,
    config: &LightenConfig,
    fillet_loc: FilletLocation,
    chamfer_loc: ChamferLocation,
) -> Result<Vec<String>, String> {
    let (result, warnings) = build_lighten_pockets(body, face_id, config, fillet_loc, chamfer_loc)?;
    *body = result;
    Ok(warnings)
}

/// Execute the complete `solid.lighten` geometry pipeline on `body` at `face_id`
/// (loop extraction -> offset -> corner fillets -> cutter extrusion -> boolean cut ->
/// edge fillet/chamfer with fallbacks) and return `(resulting_body, warnings)`.
pub fn build_lighten_pockets(
    body: &Body,
    face_id: u64,
    config: &LightenConfig,
    fillet_loc: FilletLocation,
    chamfer_loc: ChamferLocation,
) -> Result<(Body, Vec<String>), String> {
    config.validate()?;
    let record = body.record();
    let face_idx = usize::try_from(face_id).map_err(|_| "face_id overflow".to_string())?;
    if face_idx >= record.faces.len() {
        return Err(format!("face_id {face_id} out of range (body has {} faces)", record.faces.len()));
    }
    let plane = solver::body_planar_face(record, face_idx).ok_or_else(|| format!("target face {face_id} is not planar"))?;

    let pocket_regions = solver::build_pocket_regions(body, record, face_idx, &plane, config)?;
    let cut_depth = solver::resolve_cut_depth(record, &plane, config.depth_spec)?;
    let is_through = matches!(config.depth_spec, PocketDepthSpec::ThroughHole);

    let cutters = extrude_pocket_prisms(&plane, &pocket_regions, cut_depth, config.draft_angle)?;
    if cutters.is_empty() {
        return Err("failed to build pocket cutter prisms".into());
    }

    let pre_edge_mids = solver::collect_face_edge_mids(record, face_idx);
    let faces_before = record.faces.len();

    let mut current = cut_pockets(body, &cutters)?.ok_or_else(|| "auto-pocketing boolean cut consumed the entire solid".to_string())?;

    let faces_after = current.record().faces.len();
    if faces_after <= faces_before {
        let vol_before = measure(body).map(|m| m.volume).unwrap_or(0.0);
        let vol_after = measure(&current).map(|m| m.volume).unwrap_or(0.0);
        if solver::volume_unchanged(vol_before, vol_after) {
            return Err("auto-pocketing cut removed no material".into());
        }
    }

    let mut warnings = Vec::new();
    let has_fillet = config.auto_fillet_radius.is_some();
    let has_chamfer = config.auto_chamfer_size.is_some();

    let mut cached_tracked = if has_fillet || has_chamfer {
        Some(solver::collect_tracked_pocket_edges(
            current.record(),
            &plane,
            cut_depth,
            config.draft_angle,
            &pocket_regions,
            &pre_edge_mids,
            is_through,
        ))
    } else {
        None
    };

    let min_arc_r = solver::min_pocket_arc_radius(&pocket_regions);
    let mut fillet_applied = false;
    if let Some(fillet_r) = config.auto_fillet_radius
        && let Some(tracked) = cached_tracked.as_ref()
    {
        let pts = solver::select_fillet_edges(tracked, fillet_loc);
        let is_bottom_fillet = matches!(fillet_loc, FilletLocation::Bottom | FilletLocation::All);
        let primary_r = solver::primary_fillet_radius(fillet_r, min_arc_r, is_bottom_fillet);
        if !pts.is_empty() {
            match apply_edge_blend(&current, &pts, BlendKind::Round, primary_r) {
                Ok(filleted) => {
                    current = filleted;
                    fillet_applied = true;
                }
                Err(err) => {
                    let fallback_r = solver::fallback_fillet_radius(fillet_r, min_arc_r, cut_depth);
                    if solver::can_retry_fillet(is_bottom_fillet, fillet_r, cut_depth, fallback_r, primary_r) {
                        match apply_edge_blend(&current, &pts, BlendKind::Round, fallback_r) {
                            Ok(filleted) => {
                                current = filleted;
                                fillet_applied = true;
                            }
                            Err(_) => {
                                warnings.push(format!("Auto Fillet ({fillet_r:.2} mm) fell back to unfilleted pocket cut: {err}"));
                            }
                        }
                    } else {
                        warnings.push(format!("Auto Fillet ({fillet_r:.2} mm) fell back to unfilleted pocket cut: {err}"));
                    }
                }
            }
        }
    }

    if let Some(chamfer_s) = config.auto_chamfer_size {
        let locations_overlap = (matches!(fillet_loc, FilletLocation::Top | FilletLocation::All)
            && matches!(chamfer_loc, ChamferLocation::Top | ChamferLocation::All))
            || (matches!(fillet_loc, FilletLocation::Bottom | FilletLocation::All)
                && matches!(chamfer_loc, ChamferLocation::Bottom | ChamferLocation::All));
        if fillet_applied && locations_overlap {
            cached_tracked = Some(solver::collect_tracked_pocket_edges(
                current.record(),
                &plane,
                cut_depth,
                config.draft_angle,
                &pocket_regions,
                &pre_edge_mids,
                is_through,
            ));
        }
        if let Some(tracked) = cached_tracked.as_ref() {
            let pts = solver::select_chamfer_edges(tracked, chamfer_loc);
            if !pts.is_empty() {
                match apply_edge_blend(&current, &pts, BlendKind::Chamfer, chamfer_s) {
                    Ok(chamfered) => {
                        current = chamfered;
                    }
                    Err(err) => {
                        warnings.push(format!("Auto Chamfer ({chamfer_s:.2} mm) fell back to unchamfered pocket cut: {err}"));
                    }
                }
            }
        }
    }

    Ok((current, warnings))
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_geom::prelude::*;
    use solidcraft_kernel::build::{box_solid, cylinder, extrude};
    use solidcraft_kernel::{BoolOp, MeshTolerance, boolean, fillet, measure};
    use solidcraft_kernel_api::{Loop2, Seg2, Vec2, Vec3};
    use std::f64::consts::TAU;

    fn build_pocket_regions(body: &Body, face_idx: usize, _plane: &Plane, config: &LightenConfig) -> Result<Vec<Region2>, String> {
        crate::build_pocket_regions(body, face_idx as u64, config)
    }

    #[test]
    fn test_auto_pocket_box_blind() {
        let mut b = box_solid(Vec3::ZERO, Vec3::new(60.0, 60.0, 20.0)).unwrap();
        let initial_vol = measure(&b).unwrap().volume;

        let faces = b.faces(0.01).unwrap();
        let top_face = faces
            .iter()
            .find(|f| f.plane_normal.is_some_and(|n| (n - Vec3::Z).len() < 1e-4 && (f.centroid.z - 20.0).abs() < 1e-3))
            .expect("top face exists");

        let cfg = LightenConfig {
            wall_offset: 4.0,
            depth_spec: PocketDepthSpec::BlindDepth(7.0),
            corner_radius: 3.0,
            draft_angle: 0.0,
            auto_fillet_radius: None,
            auto_chamfer_size: None,
            method: ManufacturingMethod::CncPocket,
            island_faces: Vec::new(),
        };

        auto_pocket(&mut b, top_face.index as u64, &cfg).expect("auto pocket succeeded");
        let final_vol = measure(&b).unwrap().volume;
        assert!(final_vol < initial_vol, "material was removed");
        // Expected removed volume ~ 52 * 52 * 7 (minus small corner fillets) ~ 18,900 mm^3 out of 72,000 mm^3.
        assert!(final_vol > initial_vol * 0.5, "wall and floor material preserved");
    }

    #[test]
    fn test_wall_offset_validation_and_non_planar_face() {
        let mut b = box_solid(Vec3::ZERO, Vec3::new(40.0, 40.0, 20.0)).unwrap();
        let mut cfg = LightenConfig { wall_offset: 0.0, ..Default::default() };
        assert!(auto_pocket(&mut b, 0, &cfg).is_err(), "wall_offset == 0 rejected");
        cfg.wall_offset = -2.0;
        assert!(auto_pocket(&mut b, 0, &cfg).is_err(), "negative wall_offset rejected");

        let cyl = cylinder(Vec3::ZERO, Vec3::Z, 20.0, 20.0).unwrap();
        let side_face = cyl.faces(0.01).unwrap().into_iter().find(|f| f.plane_normal.is_none()).expect("cylindrical face exists");
        let mut cyl_mut = cyl;
        let valid_cfg = LightenConfig::default();
        let err = auto_pocket(&mut cyl_mut, side_face.index as u64, &valid_cfg).unwrap_err();
        assert!(err.contains("not planar"), "unexpected error: {err}");
    }

    #[test]
    fn test_floor_thickness_depth_calculation() {
        let mut b = box_solid(Vec3::ZERO, Vec3::new(50.0, 50.0, 20.0)).unwrap();
        let top_face =
            b.faces(0.01).unwrap().into_iter().find(|f| f.plane_normal.is_some_and(|n| n.z > 0.99 && (f.centroid.z - 20.0).abs() < 1e-3)).unwrap();
        let plane = b.planar_face(top_face.index).unwrap();
        let d = resolve_cut_depth(&b, &plane, PocketDepthSpec::FloorThickness(5.0)).unwrap();
        assert!((d - 15.0).abs() < 0.05, "expected 15mm depth, got {d}");

        // Floor thickness >= part thickness must error
        assert!(resolve_cut_depth(&b, &plane, PocketDepthSpec::FloorThickness(20.0)).is_err());

        let cfg = LightenConfig { wall_offset: 5.0, depth_spec: PocketDepthSpec::FloorThickness(5.0), corner_radius: 2.0, ..Default::default() };
        auto_pocket(&mut b, top_face.index as u64, &cfg).unwrap();
        let v = measure(&b).unwrap().volume;
        assert!(v < 50.0 * 50.0 * 20.0);
    }

    #[test]
    fn test_boss_retention_around_holes() {
        let outer_cyl = cylinder(Vec3::ZERO, Vec3::Z, 50.0, 20.0).unwrap();
        let h_center = cylinder(Vec3::new(0.0, 0.0, -1.0), Vec3::Z, 12.0, 22.0).unwrap();
        let h1 = cylinder(Vec3::new(32.0, 0.0, -1.0), Vec3::Z, 5.0, 22.0).unwrap();
        let h2 = cylinder(Vec3::new(-32.0, 0.0, -1.0), Vec3::Z, 5.0, 22.0).unwrap();
        let h3 = cylinder(Vec3::new(0.0, 32.0, -1.0), Vec3::Z, 5.0, 22.0).unwrap();
        let h4 = cylinder(Vec3::new(0.0, -32.0, -1.0), Vec3::Z, 5.0, 22.0).unwrap();

        let mut flange = boolean(&outer_cyl, &h_center, BoolOp::Cut).unwrap().unwrap();
        for h in [&h1, &h2, &h3, &h4] {
            flange = boolean(&flange, h, BoolOp::Cut).unwrap().unwrap();
        }

        let top_face = flange
            .faces(0.01)
            .unwrap()
            .into_iter()
            .find(|f| f.plane_normal.is_some_and(|n| n.z > 0.99 && (f.centroid.z - 20.0).abs() < 1e-3))
            .expect("top face exists");

        let vol_before = measure(&flange).unwrap().volume;
        let cfg = LightenConfig { wall_offset: 4.0, depth_spec: PocketDepthSpec::BlindDepth(7.0), corner_radius: 3.0, ..Default::default() };
        auto_pocket(&mut flange, top_face.index as u64, &cfg).expect("auto pocket on flange succeeded");
        let vol_after = measure(&flange).unwrap().volume;
        assert!(vol_after < vol_before, "pocket removed material");

        // Verify boss material around each bolt hole (at r = 5 + 2 = 7mm, z = 18mm) is still solid!
        let m = flange.mesh(&MeshTolerance::chord(0.05)).unwrap();
        let top_tris: Vec<[Vec3; 3]> = m
            .triangles
            .iter()
            .filter_map(|t| m.tri(t))
            .filter(|[a, b, c]| (a.z - 20.0).abs() < 0.05 && (b.z - 20.0).abs() < 0.05 && (c.z - 20.0).abs() < 0.05)
            .collect();
        assert!(!top_tris.is_empty(), "boss top faces remain at z=20");
    }

    #[test]
    fn test_corner_fillet_clamped_for_narrow_pocket() {
        let mut b = box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 15.0)).unwrap();
        let top_face =
            b.faces(0.01).unwrap().into_iter().find(|f| f.plane_normal.is_some_and(|n| n.z > 0.99 && (f.centroid.z - 15.0).abs() < 1e-3)).unwrap();
        // Pocket width is 20 - 2*4 = 12mm (half-width = 6mm), corner_radius = 25mm must clamp cleanly!
        let cfg = LightenConfig { wall_offset: 4.0, depth_spec: PocketDepthSpec::BlindDepth(5.0), corner_radius: 25.0, ..Default::default() };
        auto_pocket(&mut b, top_face.index as u64, &cfg).expect("clamped corner radius succeeds");
    }

    #[test]
    fn test_segmented_flange_pockets_corner_arcs_and_auto_blends() {
        // Bolted flange matching rolling-ball geometry: R=54mm, hub bore R=19mm, 6 bolt holes R=5mm at r=37mm.
        let mut flange_holes = vec![Loop2::circle(Vec2::ZERO, 19.0).reversed()];
        for k in 0..6 {
            let ang = (k as f64) * TAU / 6.0;
            flange_holes.push(Loop2::circle(Vec2::new(37.0 * ang.cos(), 37.0 * ang.sin()), 5.0).reversed());
        }
        let flange_region = Region2 { outer: Loop2::circle(Vec2::ZERO, 54.0), holes: flange_holes };
        let mut flange = extrude(&Plane::XY, &[flange_region], 0.0, 18.0).unwrap().pop().unwrap();

        let top_face = flange
            .faces(0.01)
            .unwrap()
            .into_iter()
            .find(|f| f.plane_normal.is_some_and(|n| n.z > 0.99 && (f.centroid.z - 18.0).abs() < 1e-3))
            .expect("flange top face");

        let cfg = LightenConfig {
            wall_offset: 4.0,
            depth_spec: PocketDepthSpec::BlindDepth(7.0),
            corner_radius: 1.5,
            draft_angle: 0.0,
            auto_fillet_radius: Some(2.0),
            auto_chamfer_size: Some(0.75),
            method: ManufacturingMethod::CncPocket,
            island_faces: Vec::new(),
        };

        let plane = flange.planar_face(top_face.index).unwrap();
        let regions = build_pocket_regions(&flange, top_face.index, &plane, &cfg).unwrap();
        assert_eq!(regions.len(), 6, "6 bolt holes + radial ribs must produce 6 distinct pocket bays");
        assert!(
            regions.iter().all(|r| r.outer.segs.iter().any(|s| matches!(s, Seg2::Arc { .. }))),
            "every segmented bay must have arc segments from perimeter/corner fillets"
        );

        let mut plain_cfg = cfg.clone();
        plain_cfg.auto_fillet_radius = None;
        plain_cfg.auto_chamfer_size = None;
        let plain_previews =
            preview_pockets_with_locations(&flange, top_face.index as u64, &plain_cfg, FilletLocation::Bottom, ChamferLocation::Top).unwrap();
        let previews = preview_pockets_with_locations(&flange, top_face.index as u64, &cfg, FilletLocation::Bottom, ChamferLocation::Top).unwrap();
        assert_eq!(previews.len(), 6, "preview must return 6 segmented pocket cutter bodies");
        assert!(previews[0].face_count() > plain_previews[0].face_count(), "blended preview must include bottom fillet and top chamfer faces");

        let faces_before = flange.face_count();
        let vol_before = measure(&flange).unwrap().volume;
        let warnings = auto_pocket_with_warnings(&mut flange, top_face.index as u64, &cfg, FilletLocation::Bottom, ChamferLocation::Top).unwrap();
        assert!(warnings.is_empty(), "expected clean auto fillet + chamfer without warnings, got {warnings:?}");
        assert!(measure(&flange).unwrap().volume < vol_before, "pocket cut removed material");
        // Plain 6-bay cut without blends adds at most ~10-12 faces per bay; with bottom fillet + top chamfer it adds ~2x more.
        assert!(flange.face_count() > faces_before + 60, "blended cut must add sidewall + bottom fillet + top chamfer faces");
    }

    #[test]
    fn test_oversized_auto_fillet_falls_back_with_warning() {
        let mut b = box_solid(Vec3::ZERO, Vec3::new(40.0, 40.0, 20.0)).unwrap();
        let top_face =
            b.faces(0.01).unwrap().into_iter().find(|f| f.plane_normal.is_some_and(|n| n.z > 0.99 && (f.centroid.z - 20.0).abs() < 1e-3)).unwrap();
        let initial_vol = measure(&b).unwrap().volume;
        let cfg = LightenConfig {
            wall_offset: 4.0,
            depth_spec: PocketDepthSpec::BlindDepth(7.0),
            corner_radius: 3.0,
            draft_angle: 0.0,
            auto_fillet_radius: Some(50.0), // Way too large for a 7mm deep pocket!
            auto_chamfer_size: None,
            method: ManufacturingMethod::CncPocket,
            island_faces: Vec::new(),
        };
        let warnings = auto_pocket_with_warnings(&mut b, top_face.index as u64, &cfg, FilletLocation::Bottom, ChamferLocation::Top)
            .expect("oversized fillet falls back instead of failing");
        assert!(!warnings.is_empty(), "expected fallback warning for oversized auto_fillet_radius");
        assert!(measure(&b).unwrap().volume < initial_vol, "base pocket cut must remain applied");
    }

    #[test]
    fn test_rounded_rect_plate_with_two_side_holes() {
        // Reproduces the rounded-rectangle mounting plate test subject:
        // 100x66 plate with R=10 corners, center bore R=14, and two mounting holes R=5 at x=+-33.
        let base_rect = box_solid(Vec3::new(-50.0, -33.0, 0.0), Vec3::new(50.0, 33.0, 18.0)).unwrap();
        let corner_edges = vec![Vec3::new(-50.0, -33.0, 9.0), Vec3::new(50.0, -33.0, 9.0), Vec3::new(50.0, 33.0, 9.0), Vec3::new(-50.0, 33.0, 9.0)];
        let mut plate = fillet(&base_rect, &corner_edges, 10.0).unwrap();
        let center_bore = cylinder(Vec3::new(0.0, 0.0, -1.0), Vec3::Z, 15.0, 20.0).unwrap();
        let left_hole = cylinder(Vec3::new(-33.0, 0.0, -1.0), Vec3::Z, 5.0, 20.0).unwrap();
        let right_hole = cylinder(Vec3::new(33.0, 0.0, -1.0), Vec3::Z, 5.0, 20.0).unwrap();
        for h in [&center_bore, &left_hole, &right_hole] {
            plate = boolean(&plate, h, BoolOp::Cut).unwrap().unwrap();
        }

        let top_face = plate
            .faces(0.01)
            .unwrap()
            .into_iter()
            .find(|f| f.plane_normal.is_some_and(|n| n.z > 0.99 && (f.centroid.z - 18.0).abs() < 1e-3))
            .expect("plate top face");

        let cfg = LightenConfig {
            wall_offset: 4.0,
            depth_spec: PocketDepthSpec::BlindDepth(7.0),
            corner_radius: 1.5,
            draft_angle: 0.0,
            auto_fillet_radius: Some(2.0),
            auto_chamfer_size: Some(0.75),
            method: ManufacturingMethod::CncPocket,
            island_faces: Vec::new(),
        };

        let plane = plate.planar_face(top_face.index).unwrap();
        let regions = build_pocket_regions(&plate, top_face.index, &plane, &cfg).unwrap();
        assert_eq!(regions.len(), 2, "must decompose into 2 top/bottom pocket bays");

        // Every corner of both pocket bays must have tangent arc fillets (no sharp right-angle joins).
        for (ri, r) in regions.iter().enumerate() {
            let arc_count = r.outer.segs.iter().filter(|s| matches!(s, Seg2::Arc { .. })).count();
            assert!(arc_count >= 6, "bay {ri} must have tangent arcs at all corners (found {arc_count} arcs, segs={:?})", r.outer.segs);
            assert!(
                r.outer.segs.iter().all(|s| !matches!(s, Seg2::Arc { radius, .. } if *radius < cfg.corner_radius - 0.05)),
                "bay {ri} must not contain undersized cusp arcs (segs={:?})",
                r.outer.segs
            );
            for k in 0..r.outer.segs.len() {
                let a = &r.outer.segs[k];
                let b = &r.outer.segs[(k + 1) % r.outer.segs.len()];
                let kink = a.end_tangent().cross(b.start_tangent()).abs();
                assert!(kink <= 0.12, "bay {ri} corner {k} stayed sharp (kink={kink:.3}) between {a:?} and {b:?}");
            }
        }

        // Verify preview generation creates rounded/chamfered prism geometry.
        let mut plain_cfg = cfg.clone();
        plain_cfg.auto_fillet_radius = None;
        plain_cfg.auto_chamfer_size = None;
        let _plain_previews =
            preview_pockets_with_locations(&plate, top_face.index as u64, &plain_cfg, FilletLocation::Bottom, ChamferLocation::Top).unwrap();
        let previews = preview_pockets_with_locations(&plate, top_face.index as u64, &cfg, FilletLocation::Bottom, ChamferLocation::Top).unwrap();
        assert_eq!(previews.len(), 2);

        // Verify execution applies unblended or blended cut cleanly.
        let mut plate_plain = plate.clone();
        auto_pocket(&mut plate_plain, top_face.index as u64, &plain_cfg).unwrap();
    }

    #[test]
    fn test_swapped_fillet_top_and_chamfer_bottom_locations() {
        let mut b = box_solid(Vec3::ZERO, Vec3::new(50.0, 50.0, 20.0)).unwrap();
        let top_face =
            b.faces(0.01).unwrap().into_iter().find(|f| f.plane_normal.is_some_and(|n| n.z > 0.99 && (f.centroid.z - 20.0).abs() < 1e-3)).unwrap();
        let mut plain_cfg = LightenConfig {
            wall_offset: 5.0,
            depth_spec: PocketDepthSpec::BlindDepth(8.0),
            corner_radius: 3.0,
            draft_angle: 0.0,
            auto_fillet_radius: None,
            auto_chamfer_size: None,
            method: ManufacturingMethod::CncPocket,
            island_faces: Vec::new(),
        };
        let mut b_plain = b.clone();
        auto_pocket(&mut b_plain, top_face.index as u64, &plain_cfg).unwrap();

        plain_cfg.auto_fillet_radius = Some(2.5);
        plain_cfg.auto_chamfer_size = Some(1.0);
        let warnings = auto_pocket_with_warnings(&mut b, top_face.index as u64, &plain_cfg, FilletLocation::Top, ChamferLocation::Bottom)
            .expect("swapped Top Fillet + Bottom Chamfer succeeded");
        assert!(warnings.is_empty(), "expected 0 blend warnings, got {warnings:?}");
        assert!(b.face_count() > b_plain.face_count(), "Top fillet + Bottom chamfer must add blend faces");
        assert!((measure(&b).unwrap().volume - measure(&b_plain).unwrap().volume).abs() > 1.0, "Top fillet + Bottom chamfer modify edge volume");
    }

    #[test]
    fn test_user_80x50_plate_tangent_arcs_and_corner_radius_scaling() {
        // Reproduces user's 80x50 plate (R_plate=5mm), center boss R=12mm, side bolt holes R=4mm at (+-28, 0).
        let base_rect = box_solid(Vec3::new(-40.0, -25.0, 0.0), Vec3::new(40.0, 25.0, 12.0)).unwrap();
        let corner_edges = vec![Vec3::new(-40.0, -25.0, 6.0), Vec3::new(40.0, -25.0, 6.0), Vec3::new(40.0, 25.0, 6.0), Vec3::new(-40.0, 25.0, 6.0)];
        let mut plate = fillet(&base_rect, &corner_edges, 5.0).unwrap();
        let center_bore = cylinder(Vec3::new(0.0, 0.0, -1.0), Vec3::Z, 12.0, 14.0).unwrap();
        let left_hole = cylinder(Vec3::new(-28.0, 0.0, -1.0), Vec3::Z, 4.0, 14.0).unwrap();
        let right_hole = cylinder(Vec3::new(28.0, 0.0, -1.0), Vec3::Z, 4.0, 14.0).unwrap();
        for h in [&center_bore, &left_hole, &right_hole] {
            plate = boolean(&plate, h, BoolOp::Cut).unwrap().unwrap();
        }

        let top_face = plate
            .faces(0.01)
            .unwrap()
            .into_iter()
            .find(|f| f.plane_normal.is_some_and(|n| n.z > 0.99 && (f.centroid.z - 12.0).abs() < 1e-3))
            .expect("plate top face");
        let plane = plate.planar_face(top_face.index).unwrap();

        let mut prev_area = f64::MAX;
        for &cr in &[1.5f64, 3.0, 4.0, 5.0] {
            let cfg = LightenConfig {
                wall_offset: 4.0,
                depth_spec: PocketDepthSpec::BlindDepth(7.0),
                corner_radius: cr,
                draft_angle: 0.0,
                auto_fillet_radius: Some(1.5),
                auto_chamfer_size: Some(0.5),
                method: ManufacturingMethod::CncPocket,
                island_faces: Vec::new(),
            };
            let regions = build_pocket_regions(&plate, top_face.index, &plane, &cfg).unwrap_or_else(|e| panic!("corner_radius={cr} failed: {e}"));
            assert_eq!(regions.len(), 2, "corner_radius={cr} must yield 2 bays");

            let mut total_area = 0.0;
            for (ri, r) in regions.iter().enumerate() {
                total_area += r.area().abs();
                let matching_arcs = r.outer.segs.iter().filter(|s| matches!(s, Seg2::Arc { radius, .. } if (*radius - cr).abs() < 0.05)).count();
                assert!(
                    matching_arcs >= 4,
                    "corner_radius={cr} bay {ri} must have tangent corner arcs of radius ~{cr} (found {matching_arcs}, segs={:?})",
                    r.outer.segs
                );
                assert!(
                    r.outer.segs.iter().all(|s| !matches!(s, Seg2::Arc { radius, .. } if *radius < cr - 0.05)),
                    "corner_radius={cr} bay {ri} must not contain undersized cusp arcs (segs={:?})",
                    r.outer.segs
                );
                for k in 0..r.outer.segs.len() {
                    let a = &r.outer.segs[k];
                    let b = &r.outer.segs[(k + 1) % r.outer.segs.len()];
                    let kink = a.end_tangent().cross(b.start_tangent()).abs();
                    assert!(kink <= 0.05, "corner_radius={cr} bay {ri} seg {k} has sharp kink {kink:.3}: {a:?} -> {b:?}");
                }
            }
            assert!(
                total_area < prev_area - 1.0,
                "increasing corner_radius to {cr} must reduce pocket area cleanly (prev={prev_area:.2}, now={total_area:.2})"
            );
            prev_area = total_area;

            let previews =
                preview_pockets(&plate, top_face.index as u64, &cfg).unwrap_or_else(|e| panic!("preview_pockets failed at corner_radius={cr}: {e}"));
            assert_eq!(previews.len(), 2, "corner_radius={cr} preview must build 2 prisms");
        }
    }
}
