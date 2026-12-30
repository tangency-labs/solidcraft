//! What the commands on a design's stored exact geometry read and return
//! (`document.geometry`, `document.load_geometry`, `document.release_geometry`).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::types::IdOrName;

/// `document.geometry`: which parts' exact geometry is in memory.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct GeometryParams {
    /// Also list each component with bodies of its own. Default: false.
    #[serde(default)]
    pub components: Option<bool>,
}

/// `document.load_geometry`: the parts to load. One of `components`, `bodies` and `all`.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct LoadGeometryParams {
    /// Components by id or name; 0 is the design itself.
    #[serde(default)]
    pub components: Option<Vec<IdOrName>>,
    /// With `components`: also what is placed inside them, at any depth. Default: true.
    #[serde(default)]
    pub nested: Option<bool>,
    /// Bodies by name.
    #[serde(default)]
    pub bodies: Option<Vec<String>>,
    /// Every body of the design. Default: false.
    #[serde(default)]
    pub all: Option<bool>,
}

/// `document.release_geometry` reads no keys.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ReleaseGeometryParams {}

/// How much of the design's exact geometry is in memory. A shape several bodies place counts once.
#[derive(Debug, Serialize, JsonSchema)]
pub struct GeometryCounts {
    /// Whether some shape of the design is shown without its exact geometry in memory.
    pub viewing: bool,
    /// Bodies the design shows, counted in their components (not once for each placement).
    pub bodies: usize,
    /// Different shapes among them.
    pub shapes: usize,
    /// How many of these have their exact geometry in memory.
    pub shapes_loaded: usize,
    /// Different shapes the timeline's earlier steps hold and the design no longer shows.
    pub earlier_shapes: usize,
    /// How many of these have their exact geometry in memory.
    pub earlier_shapes_loaded: usize,
    /// What the shapes not loaded take as they are stored, in bytes.
    pub stored_bytes: usize,
}

/// A component's share of [`GeometryCounts`].
#[derive(Debug, Serialize, JsonSchema)]
pub struct ComponentGeometry {
    /// The component's id; 0 is the design itself.
    pub id: u64,
    /// Its name.
    pub name: String,
    /// Bodies of its own.
    pub bodies: usize,
    /// How many of them have their exact geometry in memory.
    pub loaded: usize,
}

/// What `document.geometry` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct GeometryResult {
    #[serde(flatten)]
    pub counts: GeometryCounts,
    /// With `components: true`: each component with bodies of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub components: Option<Vec<ComponentGeometry>>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `document.load_geometry` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct LoadGeometryResult {
    /// Shapes this call loaded.
    pub newly_loaded: usize,
    /// The bodies asked for, by name.
    pub loaded: Vec<String>,
    /// Bodies loaded with them because a feature that makes one of them reads them, by name.
    pub dependencies: Vec<String>,
    #[serde(flatten)]
    pub counts: GeometryCounts,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `document.release_geometry` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ReleaseGeometryResult {
    /// Features evaluated again because their result can't be stored. Usually 0.
    pub recomputed: usize,
    #[serde(flatten)]
    pub counts: GeometryCounts,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
