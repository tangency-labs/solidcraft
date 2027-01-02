//! Contract and result type of `sketch.cell_grid` (`cmd/sketch_cell_grid.rs`, #33160).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::cell_grid::{CellShapeParam, DotGridParam};
use super::sketch_ends::SketchTarget;
use super::sketch_shapes::Created;

/// Fill the closed loops of the sketch's construction curves with whole cells of one shape, added
/// as plain closed profiles (lines, arcs and circles) for Extrude, Emboss and other sketch features.
/// The outermost construction loop is the field and a loop inside it is a keep-out, as in
/// `solid.cell_grid`. The cells are not linked to the settings: editing the outline does not move them.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SketchCellGridParams {
    /// The sketch: its feature id or name. Default: the one being edited.
    #[serde(default)]
    pub sketch: Option<SketchTarget>,
    /// The cell's shape (default hexagon). `voronoi` and `sketch` are refused: whole regular cells only.
    #[serde(default)]
    pub shape: Option<CellShapeParam>,
    /// A cell's inscribed diameter, in mm.
    pub size: f64,
    /// The wall between cells, in mm.
    pub web: f64,
    /// Polygon cells: the number of sides, 3 to 64 (default 8).
    #[serde(default)]
    pub sides: Option<u32>,
    /// Where circle and polygon cells sit (default hexagonal).
    #[serde(default)]
    pub dot_grid: Option<DotGridParam>,
    /// The grid's rotation about the anchor, in degrees (default 0).
    #[serde(default)]
    pub angle: Option<f64>,
    /// A cell's centre, `[x, y]` in the sketch (default the sketch origin).
    #[serde(default)]
    pub anchor: Option<[f64; 2]>,
    /// The least clearance from a cell to the outline and every keep-out, in mm (default 0).
    #[serde(default)]
    pub margin: Option<f64>,
}

/// What `sketch.cell_grid` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SketchCellGridResult {
    /// The number of cells added, each one closed profile.
    pub cells: usize,
    /// The ids of the curves added.
    pub curves: Vec<String>,
    /// The cells' boundary segments in total: what Emboss counts against its segment budget.
    pub segments: usize,
    /// The planner's notes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// The sketch's solve: `{solved, dof}`.
    pub sketch: Value,
    /// Everything the call added to the sketch: `{points, curves, constraints, dimensions}`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<Created>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
