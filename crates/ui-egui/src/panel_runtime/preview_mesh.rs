//! A design's saved display triangles, shown only while its panel row is over the viewport.
//! The reader has already placed every occurrence. Keep the design origin for insertion.
use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use cad_geom::{affine, retained_triangle::triangle_unit_normal, vector};
use cad_values::Vec3;
use solidcraft_engine::doc::MeshData;
use solidcraft_engine::io::DesignPreview;

use crate::gpu::{GpuScene, MovingLayer, SceneSlot};

// Match the stored preview budget even when the reader regenerated a larger display mesh.
const MAX_TRIANGLES: usize = 100_000;
const MAX_POSITIONS: usize = 350_000;
const PREVIEW_KEYS: u64 = 1 << 62;
static NEXT_KEY: AtomicU64 = AtomicU64::new(PREVIEW_KEYS + 1);

pub(super) struct PreviewMesh {
    scene: GpuScene,
    key: u64,
    upload: Mutex<Upload>,
}

struct Upload {
    last: Option<(u64, Option<u64>)>,
    slot: Option<SceneSlot>,
}

// Display meshes may duplicate a vertex at every corner. Match the positions actually drawn,
// including both signs of zero, to keep the insides of smooth faces free of triangle lines.
type Edge = [[u32; 3]; 2];

fn edge(a: Vec3, b: Vec3) -> Edge {
    let key = |p: Vec3| p.to_f32().map(|v| (v + 0.0).to_bits());
    let (a, b) = (key(a), key(b));
    [a.min(b), a.max(b)]
}

/// Called on the reader's worker. The accent is the window's, passed across with the request.
pub(super) fn build(preview: DesignPreview, accent: egui::Color32) -> Option<PreviewMesh> {
    if preview.meshes.len() > 1024 || !preview.instances.is_empty() {
        return None;
    }
    let [r, g, b, _] = accent.to_srgba_unmultiplied();
    let mut scene = GpuScene::default();
    let fill = scene.color([r, g, b, crate::viewport::glass_alpha(0.42, 1.0)]);
    let ink = scene.color([r, g, b, 255]);
    let mut corners_left = 3 * MAX_TRIANGLES;
    let mut positions_left = 3 * MAX_POSITIONS;
    for MeshData { positions, triangles, corner_normals, fan_diagonals, .. } in preview.meshes {
        corners_left = corners_left.checked_sub(triangles.len())?;
        positions_left = positions_left.checked_sub(positions.len())?;
        let (vertices, extra) = positions.as_chunks::<3>();
        let (faces, trailing) = triangles.as_chunks::<3>();
        let (diagonals, odd) = fan_diagonals.as_chunks::<2>();
        if !extra.is_empty()
            || !trailing.is_empty()
            || !odd.is_empty()
            || diagonals.len() > faces.len()
            || (!corner_normals.is_empty() && corner_normals.len() != 3 * triangles.len())
            || positions.iter().any(|x| !x.is_finite() || x.abs() > 1e9)
        {
            return None;
        }
        let point = |index: u32| vertices.get(index as usize).copied().map(Vec3::from);
        let mut hidden = HashSet::new();
        for &[a, b] in diagonals {
            hidden.insert(edge(point(a)?, point(b)?));
        }
        let normals = corner_normals.as_chunks::<3>().0;
        let mut sides = Vec::with_capacity(triangles.len());
        for (i, &[a, b, c]) in faces.iter().enumerate() {
            let points @ [a, b, c] = [point(a)?, point(b)?, point(c)?];
            let Some(face) = triangle_unit_normal(points) else { continue };
            for (corner, p) in points.into_iter().enumerate() {
                let normal = match normals.get(i * 3 + corner) {
                    Some(n) => Vec3::from(vector::length_and_unit(*n)?.1),
                    None => face,
                };
                scene.glass_tri(p.to_f32(), normal.to_f32(), fill);
            }
            for side in [edge(a, b), edge(b, c), edge(c, a)] {
                sides.push((side, face));
            }
        }
        // Draw each boundary and crease once, including on models without shading normals.
        sides.sort_unstable_by_key(|s| s.0);
        for neighbours in sides.chunk_by(|a, b| a.0 == b.0) {
            // Avoid severe alpha overdraw from a cache repeating the same triangle.
            if neighbours.len() > 32 {
                return None;
            }
            let side @ [a, b] = neighbours.first()?.0;
            if let [(_, left), (_, right)] = neighbours
                && (hidden.contains(&side) || affine::directions_parallel((*left).into(), (*right).into(), std::f64::consts::FRAC_PI_6))
            {
                continue;
            }
            scene.line(a.map(f32::from_bits), b.map(f32::from_bits), ink, 1.4, false);
        }
    }
    if scene.glass.is_empty() {
        return None;
    }
    let upload = Mutex::new(Upload { last: None, slot: Some(Arc::new(Mutex::new(Some(scene.clone())))) });
    Some(PreviewMesh { scene, key: NEXT_KEY.fetch_add(1, Ordering::Relaxed), upload })
}

impl PreviewMesh {
    /// Each tile consumes its own upload after layout and releases the buffers when a
    /// frame omits the layer. Reuse the upload only while the pointer stays in that tile.
    pub(super) fn layer(&self, point_mm: [f64; 3], frame: u64, tile: Option<u64>) -> MovingLayer {
        let mut upload = self.upload.lock().unwrap_or_else(PoisonError::into_inner);
        if point_mm.iter().any(|&v| !(v as f32).is_finite()) {
            upload.slot = None;
            return MovingLayer {
                key: PREVIEW_KEYS,
                slot: Arc::new(Mutex::new(Some(GpuScene::default()))),
                transform: affine::IDENTITY.map(|row| row.map(|v| v as f32)),
            };
        }
        if upload.last.replace((frame, tile)).is_some_and(|(last, view)| view != tile || last.abs_diff(frame) > 1) {
            upload.slot = None;
        }
        let slot = upload.slot.get_or_insert_with(|| Arc::new(Mutex::new(Some(self.scene.clone())))).clone();
        let transform = affine::translation_of(point_mm).map(|row| row.map(|v| v as f32));
        MovingLayer { key: self.key, slot, transform }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::{LINE_SIZE, TRI_SIZE};

    fn sheet() -> DesignPreview {
        // Deliberately split the shared diagonal and keep the sheet away from its origin.
        let mesh = MeshData {
            name: "Plate".into(),
            positions: vec![5., 0., 2., 9., 0., 2., 9., 4., 2., 5., -0., 2., 9., 4., 2., 5., 4., 2.].into(),
            triangles: vec![0, 1, 2, 3, 4, 5].into(),
            corner_normals: Default::default(),
            fan_diagonals: Default::default(),
            color: None,
        };
        DesignPreview { meshes: vec![mesh], ..Default::default() }
    }

    #[test]
    fn plugin_drag_preview_keeps_placements_shading_and_only_the_outline() {
        let mut preview = sheet();
        let mut smooth = preview.meshes[0].clone();
        smooth.corner_normals = [0., 1., 0.].repeat(6).into();
        preview.meshes.push(smooth);
        let mesh = build(preview, egui::Color32::BLUE).unwrap();
        assert_eq!(mesh.scene.glass.len(), 12 * TRI_SIZE);
        assert_eq!(mesh.scene.lines.len(), 8 * LINE_SIZE);
        assert!(mesh.scene.tris.is_empty());
        let read = |at: usize| f32::from_le_bytes(mesh.scene.glass[at..at + 4].try_into().unwrap());
        assert_eq!(read(0), 5.0);
        assert_eq!(read(20), 1.0, "flat face normal along Z");
        assert_eq!(read(6 * TRI_SIZE + 16), 1.0, "saved corner normal along Y");
        assert!(mesh.scene.palette.entries().iter().any(|c| c[2] == 255 && (1..255).contains(&c[3])));
    }

    #[test]
    fn plugin_drag_preview_reuses_the_upload_until_the_pointer_leaves_the_view() {
        let mesh = build(sheet(), egui::Color32::BLUE).unwrap();
        let first = mesh.layer([2., 3., 4.], 10, None);
        assert!(first.slot.lock().unwrap().take().is_some());
        let next = mesh.layer([-5., 9., 0.], 11, None);
        assert_eq!(first.key, next.key);
        assert_eq!(next.transform[3], [-5., 9., 0., 1.]);
        assert!(Arc::ptr_eq(&first.slot, &next.slot));
        assert!(next.slot.lock().unwrap().is_none());
        let again = mesh.layer([0.; 3], 14, None);
        assert!(again.slot.lock().unwrap().take().is_some());
        assert_ne!(first.key, build(sheet(), egui::Color32::BLUE).unwrap().key);
        let invalid = mesh.layer([f64::MAX; 3], 15, None);
        assert!(invalid.slot.lock().unwrap().as_ref().unwrap().glass.is_empty());
        assert!(mesh.layer([0.; 3], 16, None).slot.lock().unwrap().is_some());
    }

    #[test]
    fn plugin_drag_preview_rearms_each_tile_on_consecutive_frames() {
        let mesh = build(sheet(), egui::Color32::BLUE).unwrap();
        let first = mesh.layer([0.; 3], 10, Some(7));
        assert!(first.slot.lock().unwrap().take().is_some());
        let other = mesh.layer([0.; 3], 11, Some(8));
        assert!(other.slot.lock().unwrap().take().is_some());
        assert!(mesh.layer([0.; 3], 12, Some(8)).slot.lock().unwrap().is_none());
        let back = mesh.layer([0.; 3], 13, Some(7));
        let ground = mesh.layer([0.; 3], 13, None);
        // The callbacks can consume their slots after both views have been laid out.
        assert!(back.slot.lock().unwrap().take().is_some());
        assert!(ground.slot.lock().unwrap().take().is_some());
    }

    #[test]
    fn plugin_drag_preview_rejects_bad_or_oversized_display_data() {
        let refused = |preview| assert!(build(preview, egui::Color32::BLUE).is_none());
        refused(DesignPreview::default());
        let mut bad = sheet();
        Arc::make_mut(&mut bad.meshes[0].positions)[0] = f64::NAN;
        refused(bad);
        let mut bad = sheet();
        bad.meshes[0].triangles = vec![0, 1, u32::MAX].into();
        refused(bad);
        let mut bad = sheet();
        bad.meshes[0].corner_normals = vec![f64::INFINITY; 18].into();
        refused(bad);
        let mut bad = sheet();
        bad.meshes[0].triangles = [0, 1, 2].repeat(1000).into();
        refused(bad);
        let mut bad = sheet();
        bad.meshes[0].triangles = vec![0; MAX_TRIANGLES * 3 + 3].into();
        refused(bad);
    }
}
