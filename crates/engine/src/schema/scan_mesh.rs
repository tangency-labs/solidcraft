//! Single-height point cloud meshing and the source of a saved mesh.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::types::IdOrName;

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScanMeshParams {
    /// Stored point cloud by id or name.
    pub cloud: IdOrName,
    /// Optional region as distinct zero-based rows of the stored cloud. Defaults to all rows.
    pub rows: Option<Vec<u32>>,
    /// Projection direction in the design frame, for example [0,0,1] for XY.
    pub direction: [f64; 3],
    /// Longest allowed 3D triangle edge in mm, inclusive.
    pub max_edge: f64,
    /// True for a report without creating a body. Defaults to false.
    #[serde(default)]
    pub preview: bool,
    /// Refuse if the placed scan has changed since this preview digest.
    pub expected_digest: Option<String>,
    /// Name for the generated mesh body.
    pub body_name: Option<String>,
}

/// Description of the measured data used by the command.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ScanSource {
    #[schemars(with = "u64")]
    pub cloud: solidcraft_doc::ids::ObjectId,
    pub name: String,
    /// File units at insert. Coordinates and lengths in the command are in mm.
    pub units: String,
    pub up: String,
    /// Cloud placement, column-major.
    pub placement: [[f64; 4]; 4],
    /// Revision of the placed scan, including row order.
    pub digest: String,
    pub points: usize,
    pub direction: [f64; 3],
    pub max_edge: f64,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ScanPatch {
    pub triangles: usize,
    pub area_mm2: f64,
    pub open_edges: usize,
    pub loops: usize,
    /// Oriented boundary walks as original row numbers, last row connects to first.
    pub boundaries: Vec<Vec<u32>>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ScanMeshReport {
    pub preview: bool,
    pub source: ScanSource,
    pub selected: usize,
    pub used: usize,
    pub triangles: usize,
    pub discarded: usize,
    pub patches: usize,
    pub open_edges: usize,
    pub open_loops: usize,
    /// Median shortest incident edge at vertices of retained triangles, in mm.
    pub spacing_mm: Option<f64>,
    pub unused: usize,
    /// Includes duplicates.
    pub unused_rows: Vec<u32>,
    pub duplicates: usize,
    pub duplicate_rows: Vec<u32>,
    /// At most 100 patches and 4096 boundary rows in total.
    pub patch_details: Vec<ScanPatch>,
    /// Whether any list was shortened. Counts always cover the entire selection.
    pub truncated: bool,
    /// Only present after applying.
    pub feature: Option<u64>,
    pub body: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScanMeshSourceParams {
    /// Feature returned by scan.mesh.
    pub feature: u64,
    /// First entry to return in each list. Defaults to zero.
    #[serde(default)]
    pub offset: usize,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ScanMeshSourceReport {
    pub feature: u64,
    pub source: ScanSource,
    pub stale: bool,
    pub missing: bool,
    pub used: usize,
    pub unused: usize,
    pub offset: usize,
    /// Stored cloud row of each mesh vertex, up to 4096 entries from offset.
    pub vertex_rows: Vec<u32>,
    /// Selected rows absent from the mesh, up to 4096 entries from offset.
    pub unused_rows: Vec<u32>,
}
