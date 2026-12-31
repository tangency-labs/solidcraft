//! Contracts and result types for the commands in `cmd/drawing_object.rs`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// What `drawing.object.move` takes.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct MoveParams {
    /// The things on the open drawing's sheets to move, by id: views, dimensions, notes (hole and
    /// hardware callouts too), balloons, feature control frames, datum features, weld annotations,
    /// edge indications, tables, revision tags, placed symbols, images, and a view's label by its
    /// view's id with `labels`.
    pub objects: Vec<String>,
    /// How far, `[x, y]` in millimetres of paper.
    pub by_mm: [f64; 2],
    /// Views whose label moves, not the view itself.
    #[serde(default)]
    pub labels: Vec<String>,
}

/// One thing `drawing.object.move` left where it is, and why.
#[derive(Debug, Serialize, JsonSchema)]
pub struct NotMoved {
    pub object: String,
    pub why: String,
}

/// What `drawing.object.move` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MoveResult {
    /// What moved, by id: each one asked for, the views lined up with a moved view, and the labels
    /// asked for by their views' ids.
    pub moved: Vec<String>,
    /// What stayed: a centre mark or line sits on what it marks, a sheet sketch or fill moves by its
    /// sketch, a set's line stands outside what it measures, a thing that goes with a view moved too.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_moved: Vec<NotMoved>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
