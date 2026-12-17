//! The contract of `sketch.constraint.pierce` (#3599),
//! a point of this sketch held where a curve of an earlier sketch crosses this sketch's plane.
//! The handler reads its parameters from the raw JSON; what only the design can tell (whether the
//! point, the sketch and its curve exist, and whether the curve crosses the plane) stays its to
//! check. `point` and `curve` are optional in the type, so the handler keeps its own message, and
//! required in the schema.

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::Deserialize;
use serde_json::Value;

use super::motion::require;
use super::sketch_ends::SketchTarget;

/// Hold a point of the sketch being edited where a curve of an earlier sketch crosses this
/// sketch's plane (a Pierce constraint). The point follows the curve when that sketch changes.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = pierce_required)]
pub struct PierceParams {
    /// The point of this sketch (its id, or `<curve>.start` / `.end` / `.center`).
    #[serde(default)]
    #[schemars(with = "String", transform = drop_default)]
    pub point: Option<Value>,
    /// The pierced curve: `{sketch, curve}`, an earlier sketch (its id or name) and the id of one
    /// of its curves.
    #[serde(default)]
    #[schemars(with = "PiercedCurve", transform = drop_default)]
    pub curve: Option<Value>,
    /// The sketch (default: the one being edited).
    #[serde(default)]
    pub sketch: Option<SketchTarget>,
    /// `refuse` (any case) refuses the constraint when the others already determine it. Anything
    /// else keeps it, shown dimmed as redundant. Read only then.
    #[serde(default)]
    pub if_redundant: Option<String>,
}

/// `serde(default)` makes schemars publish `"default": null` on a key the schema requires; drop it.
fn drop_default(schema: &mut Schema) {
    schema.remove("default");
}

fn pierce_required(schema: &mut Schema) {
    require(schema, "point");
    require(schema, "curve");
}

/// A curve of another sketch, as `curve` names it.
pub struct PiercedCurve;

impl JsonSchema for PiercedCurve {
    fn schema_name() -> Cow<'static, str> {
        "PiercedCurve".into()
    }
    fn inline_schema() -> bool {
        true
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "A curve of an earlier sketch: the sketch (its id or name) and the curve's id in it.",
            "type": "object",
            "properties": {
                "sketch": {"anyOf": [{"type": "integer", "minimum": 0}, {"type": "string"}]},
                "curve": {"type": "string"}
            },
            "required": ["sketch", "curve"],
            "additionalProperties": false
        })
    }
}
