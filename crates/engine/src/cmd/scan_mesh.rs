//! Mesh the measured rows of a placed cloud. The report and the embedded
//! triangles come from the same kernel call. Neither path reads the source file.

use cad_values::Vec3;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use solidcraft_doc::point_cloud::PointCloud;
use solidcraft_doc::scan_mesh::ScanMeshSource;
use solidcraft_doc::{FeatureKind, MeshData};
use solidcraft_kernel::mesh_fit::{self, HeightMesh, HeightPatch, MAX_HEIGHT_SAMPLES, MeshFitError};

use super::CommandSpec;
use crate::params::bad;
use crate::schema::scan_mesh::{ScanMeshParams, ScanMeshReport, ScanMeshSourceParams, ScanMeshSourceReport, ScanPatch, ScanSource};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const MESH: &str = "scan.mesh";
const SOURCE: &str = "scan.mesh_source";
const ROWS: usize = 4096;
const PATCHES: usize = 100;
const INPUT: TypedContract<ScanMeshParams> = TypedContract::new();
const LOOKUP: TypedContract<ScanMeshSourceParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("scan.mesh", "Mesh from Height Samples", crate::checked!("scan.mesh", mesh))
        .begins_edit_when(|p| p.get("preview") != Some(&Value::Bool(true)))
        .icon("import")
        .contract(&INPUT)
        .output(output_schema_for::<ScanMeshReport>)
        .params(
            "cloud: id or name; direction: [x,y,z] in the design; max_edge: positive mm, inclusive; \
             rows?: distinct zero-based stored point indices (default all, at most 2000000); preview?: true for a report only (default false); \
             expected_digest?: scan revision from preview; body_name? → patches, triangles, open edges and loops, discarded triangles, \
             unused and duplicate rows, source, feature and body. Lists show up to 100 patches and 4096 rows per category. \
             One height per projected location. No filling.",
        ),
    // Checking a revision can visit a large cloud. Keep this explicit, outside read-only plugin callbacks.
    CommandSpec::new("scan.mesh_source", "Scan Mesh Source", crate::checked!("scan.mesh_source", source))
        .noundo()
        .doc_only()
        .icon("list")
        .contract(&LOOKUP)
        .output(output_schema_for::<ScanMeshSourceReport>)
        .params("feature: scan mesh feature id; offset?: start in each row list (default 0) → saved settings, stale and missing flags, vertex and unused source rows (up to 4096 each)"),
];

fn reply(value: impl Serialize) -> Result<Value> {
    serde_json::to_value(value).map_err(|e| EngineError::Other(e.to_string()))
}

fn progress(cmd: &str, stage: &'static str, done: usize, total: usize) -> Result<()> {
    if let Some(watch) = solidcraft_kernel::watch::current() {
        watch.progress(stage, done, total);
        if watch.cancelled() {
            return Err(EngineError::Cancelled(cmd.into()));
        }
    }
    Ok(())
}

// Hash the stored measurements, not display colours, the path or file timestamps.
// Row order matters: a row number must still refer to the same measurement.
fn revision(cmd: &str, cloud: &PointCloud) -> Result<String> {
    let mut hash = Sha256::new();
    hash.update(cloud.id.bits().to_le_bytes());
    hash.update(cloud.units.as_bytes());
    hash.update(cloud.up.name().as_bytes());
    hash.update(cloud.source_points.to_le_bytes());
    for x in [cloud.origin.x, cloud.origin.y, cloud.origin.z].into_iter().chain(cloud.transform.into_iter().flatten()) {
        hash.update(x.to_le_bytes());
    }
    for (i, p) in cloud.points.iter().enumerate() {
        if i % ROWS == 0 {
            progress(cmd, "Checking scan", i, cloud.len())?;
        }
        for x in p {
            hash.update(x.to_le_bytes());
        }
    }
    Ok(format!("{:x}", hash.finalize()))
}

fn describe(m: &ScanMeshSource) -> ScanSource {
    ScanSource {
        cloud: m.cloud,
        name: m.name.clone(),
        units: m.units.clone(),
        up: m.up.clone(),
        placement: m.placement,
        digest: m.digest.clone(),
        points: m.points,
        direction: m.direction,
        max_edge: m.max_edge,
    }
}

fn source(s: &mut Session, p: &Value) -> Result<Value> {
    let ScanMeshSourceParams { feature, offset } = ScanMeshSourceParams::deserialize(p).map_err(|e| bad(SOURCE, e.to_string()))?;
    let saved = s
        .doc
        .feature(feature)
        .filter(|f| matches!(f.kind, FeatureKind::MeshImport { .. }))
        .and_then(|f| f.scan_mesh_source.as_deref())
        .ok_or_else(|| bad(SOURCE, format!("feature {feature} has no scan mesh source")))?;
    let cloud = s.doc.point_clouds.iter().find(|c| !c.id.is_nil() && c.id == saved.cloud);
    let digest = cloud.map(|c| revision(SOURCE, c)).transpose()?;
    let page = |rows: &[u32]| rows.iter().skip(offset).take(ROWS).copied().collect();
    reply(ScanMeshSourceReport {
        feature,
        source: describe(saved),
        stale: digest.as_ref() != Some(&saved.digest),
        missing: cloud.is_none(),
        used: saved.vertex_rows.len(),
        unused: saved.unused_rows.len(),
        offset,
        vertex_rows: page(&saved.vertex_rows),
        unused_rows: page(&saved.unused_rows),
    })
}

fn selection(count: usize, rows: Option<Vec<u32>>) -> Result<Vec<u32>> {
    let n = rows.as_ref().map_or(count, Vec::len);
    if !(3..=MAX_HEIGHT_SAMPLES).contains(&n) {
        return Err(bad(MESH, format!("select 3 to {MAX_HEIGHT_SAMPLES} samples (got {n})")));
    }
    let Some(mut rows) = rows else { return Ok((0..n as u32).collect()) };
    rows.sort_unstable();
    if rows.last().is_some_and(|r| *r as usize >= count) || rows.windows(2).any(|w| w[0] == w[1]) {
        return Err(bad(MESH, format!("give distinct stored cloud rows from 0 to {}", count.saturating_sub(1))));
    }
    Ok(rows)
}

fn row(rows: &[u32], index: u32) -> Result<u32> {
    rows.get(index as usize).copied().ok_or_else(|| bad(MESH, "missing sample in the scan mesh"))
}

fn patch_details(patches: &[HeightPatch], rows: &[u32]) -> Result<(Vec<ScanPatch>, bool)> {
    let mut details = Vec::new();
    let mut left = ROWS;
    let mut truncated = patches.len() > PATCHES;
    for patch in patches.iter().take(PATCHES) {
        let mut boundaries = Vec::new();
        for boundary in &patch.boundaries {
            // Do not present an incomplete boundary as a closed walk.
            if boundary.len() > left {
                truncated = true;
                break;
            }
            left -= boundary.len();
            boundaries.push(boundary.iter().map(|&i| row(rows, i)).collect::<Result<_>>()?);
        }
        details.push(ScanPatch {
            triangles: patch.faces,
            area_mm2: patch.area,
            open_edges: patch.boundaries.iter().map(Vec::len).sum(),
            loops: patch.boundaries.len(),
            boundaries,
        });
    }
    Ok((details, truncated))
}

fn mesh(s: &mut Session, p: &Value) -> Result<Value> {
    if let Some(rows) = p.get("rows").and_then(Value::as_array)
        && rows.len() > MAX_HEIGHT_SAMPLES
    {
        return Err(bad(MESH, format!("select at most {MAX_HEIGHT_SAMPLES} samples (got {})", rows.len())));
    }
    let params = ScanMeshParams::deserialize(p).map_err(|e| bad(MESH, e.to_string()))?;
    if params.max_edge <= 0.0 || !params.max_edge.is_finite() {
        return Err(bad(MESH, "max_edge must be positive and finite in mm"));
    }
    if !params.preview && s.active_component != 0 {
        return Err(bad(MESH, "activate the root component to create a mesh in the scan's placed frame"));
    }
    let mut name = params.body_name.filter(|v| !v.trim().is_empty()).unwrap_or_else(|| "Scan Mesh".into());
    super::features::checked_body_names(std::slice::from_mut(&mut name)).map_err(|why| bad(MESH, why))?;
    let index = super::point_cloud::find(s, p, MESH)?;
    let cloud = s.doc.point_clouds.get(index).ok_or_else(|| bad(MESH, "missing cloud"))?;
    let rows = selection(cloud.len(), params.rows)?;
    let digest = revision(MESH, cloud)?;
    if params.expected_digest.as_ref().is_some_and(|d| d != &digest) {
        return Err(bad(MESH, "the scan changed since preview; preview it again"));
    }
    let mut points = Vec::with_capacity(rows.len());
    for (i, &r) in rows.iter().enumerate() {
        if i % ROWS == 0 {
            progress(MESH, "Reading placed samples", i, rows.len())?;
        }
        points.push(cloud.world_point(r as usize).ok_or_else(|| bad(MESH, "missing cloud row"))?);
    }
    progress(MESH, "Meshing height samples", 0, 1)?;
    let [x, y, z] = params.direction;
    let result = mesh_fit::mesh_heights(&points, Vec3::new(x, y, z), params.max_edge).map_err(|e| match e {
        MeshFitError::Cancelled(_) => EngineError::Cancelled(MESH.into()),
        MeshFitError::Failed(reason) => bad(MESH, reason.to_string()),
    })?;
    let (patches, discarded, unused, duplicates, vertex_rows, indices, spacing) = match result {
        HeightMesh::Conflict([a, b]) => {
            let (a, b) = (row(&rows, a)?, row(&rows, b)?);
            return Err(bad(MESH, format!("cloud rows {a} and {b} have different heights at the same projected location")));
        }
        HeightMesh::Patches { patches, discarded, unused, duplicates, vertex_rows, indices, spacing } => {
            (patches, discarded, unused, duplicates, vertex_rows, indices, spacing)
        }
    };
    progress(MESH, "Meshing height samples", 1, 1)?;
    if patches.is_empty() && !params.preview {
        return Err(bad(MESH, format!("no supported triangles ({discarded} discarded); check the selection and edge limit")));
    }
    let mut saved = ScanMeshSource {
        cloud: cloud.id,
        name: cloud.name.clone(),
        units: cloud.units.clone(),
        up: cloud.up.name().into(),
        placement: cloud.transform,
        digest,
        points: cloud.len(),
        direction: params.direction,
        max_edge: params.max_edge,
        vertex_rows: Vec::new(),
        unused_rows: unused.iter().map(|&i| row(&rows, i)).collect::<Result<_>>()?,
    };
    let (patch_details, truncated) = patch_details(&patches, &rows)?;
    let mut report = ScanMeshReport {
        preview: params.preview,
        source: describe(&saved),
        selected: rows.len(),
        used: vertex_rows.len(),
        triangles: indices.len() / 3,
        discarded,
        patches: patches.len(),
        open_edges: patches.iter().flat_map(|p| &p.boundaries).map(Vec::len).sum(),
        open_loops: patches.iter().map(|p| p.boundaries.len()).sum(),
        spacing_mm: spacing,
        unused: unused.len(),
        unused_rows: saved.unused_rows.iter().take(ROWS).copied().collect(),
        duplicates: duplicates.len(),
        duplicate_rows: duplicates.iter().take(ROWS).map(|&i| row(&rows, i)).collect::<Result<_>>()?,
        patch_details,
        truncated: truncated || unused.len() > ROWS || duplicates.len() > ROWS,
        feature: None,
        body: None,
    };
    if !params.preview {
        let mut positions = Vec::with_capacity(vertex_rows.len() * 3);
        for (i, &r) in vertex_rows.iter().enumerate() {
            if i % ROWS == 0 {
                progress(MESH, "Storing scan vertices", i, vertex_rows.len())?;
            }
            let point = points.get(r as usize).ok_or_else(|| bad(MESH, "missing triangle vertex"))?;
            positions.extend([point.x, point.y, point.z]);
            saved.vertex_rows.push(row(&rows, r)?);
        }
        progress(MESH, "Storing scan vertices", vertex_rows.len(), vertex_rows.len())?;
        let data = MeshData {
            name: name.clone(),
            positions: positions.into(),
            triangles: indices.into(),
            corner_normals: Default::default(),
            fan_diagonals: Default::default(),
            placement: None,
            color: None,
        };
        // Release the working set before the normal feature evaluation creates the mesh body.
        drop((points, rows, patches, unused, duplicates, vertex_rows));
        let kind = FeatureKind::MeshImport { file: cloud.file.clone(), meshes: vec![data] };
        let result = super::features::add_feature_local(s, &json!({"body_name":name, "name":"Mesh from Height Samples"}), kind)?;
        if let Some(error) = result.get("error").and_then(Value::as_str) {
            return Err(bad(MESH, error));
        }
        let id = result["feature"].as_u64().ok_or_else(|| bad(MESH, "missing mesh feature"))?;
        let body = result["created_bodies"]
            .as_array()
            .and_then(|a| a.first())
            .and_then(Value::as_str)
            .ok_or_else(|| bad(MESH, "could not build the scan mesh"))?;
        // The provenance is saved on the evaluated feature. Its embedded geometry
        // did not change, so keep the model current without building the mesh twice.
        let keep = s.model.pinned_prefix(&s.doc, &[id]);
        let feature = s.doc_mut().feature_mut(id).ok_or_else(|| bad(MESH, "missing mesh feature"))?;
        feature.scan_mesh_source = Some(saved.into());
        s.model.refingerprint_shared(&s.doc, keep);
        report.feature = Some(id);
        report.body = Some(body.to_owned());
    }
    reply(report)
}
