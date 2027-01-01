//! Evidence for a mesh made from measurements. The feature keeps the triangles
//! separately, exactly like an imported mesh. Rebuilding never reads the scan.

use serde::{Deserialize, Serialize};

/// The sample numbers are zero-based in the stored cloud, after any thinning at insert.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScanMeshSource {
    pub cloud: crate::ids::ObjectId,
    pub name: String,
    pub units: String,
    pub up: String,
    pub placement: crate::Mat,
    pub digest: String,
    pub points: usize,
    pub direction: [f64; 3],
    pub max_edge: f64,
    /// Source row of each vertex, in the order of the embedded mesh's positions.
    pub vertex_rows: Vec<u32>,
    /// Remaining rows from the requested region, including exact duplicates.
    pub unused_rows: Vec<u32>,
}
