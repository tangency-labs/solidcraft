//! Contract and reply types for `inspect.loft_handles` in `cmd/loft_handles.rs` (#16528): the
//! reply is [`solidcraft_doc::LoftHandles`], described here for its schema.

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// `inspect.loft_handles`: what the app draws to edit a loft's shape, for an existing loft or for
/// the loft a command would make.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct LoftHandlesParams {
    /// An existing loft or surface loft, by name (instead of `command`).
    #[serde(default)]
    pub feature: Option<String>,
    /// The loft command whose parameters `params` are (instead of `feature`).
    #[serde(default)]
    #[schemars(schema_with = "loft_command_schema")]
    pub command: Option<String>,
    /// That command's parameters, as a window's preview has them.
    #[serde(default)]
    #[schemars(schema_with = "loft_params_schema")]
    pub params: Option<Value>,
}

fn loft_command_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"description": "The loft command whose parameters `params` are.", "type": ["string", "null"], "enum": ["solid.loft", "surface.loft", null]})
}

fn loft_params_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"description": "The parameters of `command`, as it takes them.", "type": ["object", "null"]})
}

/// A point of a loft section: where it is, the sketch curve it lies on (`null` where its segment
/// lies on no one curve) and the fraction of that curve's parameter there.
#[derive(Debug, Serialize, JsonSchema)]
pub struct LoftHandlePoint {
    /// The point, in the frame the loft is built in, mm.
    pub at: [f64; 3],
    /// The id of the sketch curve it lies on.
    pub curve: Option<String>,
    /// The fraction of that curve's own parameter, 0 to 1 (0 with no curve).
    pub fraction: f64,
}

/// A section's outline as a polyline.
#[derive(Debug, Serialize, JsonSchema)]
pub struct LoftHandleSection {
    /// Its points, each placed on its curve.
    pub outline: Vec<LoftHandlePoint>,
}

/// A connector the loft shows.
#[derive(Debug, Serialize, JsonSchema)]
pub struct LoftHandleConnector {
    /// Its place in the loft's `connectors`; `null` for a pair of vertices the loft pairs by
    /// itself.
    pub stored: Option<usize>,
    /// Its point on every section, in order.
    pub points: Vec<LoftHandlePoint>,
}

/// The arrows at the first or the last section.
#[derive(Debug, Serialize, JsonSchema)]
pub struct LoftHandleEnd {
    /// On the section: the middle of its first curve as the loft takes it.
    pub foot: LoftHandlePoint,
    /// The unit direction the loft without end conditions leaves the section in, into the loft.
    pub leaving: Option<[f64; 3]>,
    /// The length of its derivative across the sections.
    pub speed: Option<f64>,
    /// The section's unit tangent.
    pub tangent: Option<[f64; 3]>,
    /// The section plane's unit normal towards the loft (`null` off a plane).
    pub normal: Option<[f64; 3]>,
    /// The section's unit outward normal in its plane (`null` off a plane).
    pub outward: Option<[f64; 3]>,
    /// The end's angle as stored, degrees (0 when none).
    pub angle: f64,
    /// The end's strength as stored (1 when none).
    pub strength: f64,
}

/// `inspect.loft_handles`'s reply ([`solidcraft_doc::LoftHandles`]).
#[derive(Debug, Serialize, JsonSchema)]
pub struct LoftHandles {
    /// Each section's outline, in order.
    pub sections: Vec<LoftHandleSection>,
    /// Every connector the loft shows.
    pub connectors: Vec<LoftHandleConnector>,
    /// The first section's arrows, then the last's.
    pub ends: Vec<LoftHandleEnd>,
    /// Why connectors are missing, if any are.
    pub problems: Vec<String>,
}

impl From<solidcraft_doc::LoftHandlePoint> for LoftHandlePoint {
    fn from(p: solidcraft_doc::LoftHandlePoint) -> Self {
        let solidcraft_doc::LoftHandlePoint { at, curve, fraction } = p;
        LoftHandlePoint { at, curve, fraction }
    }
}

impl From<solidcraft_doc::LoftHandles> for LoftHandles {
    fn from(h: solidcraft_doc::LoftHandles) -> Self {
        let solidcraft_doc::LoftHandles { sections, connectors, ends, problems } = h;
        LoftHandles {
            sections: sections.into_iter().map(|s| LoftHandleSection { outline: s.outline.into_iter().map(Into::into).collect() }).collect(),
            connectors: connectors
                .into_iter()
                .map(|c| LoftHandleConnector { stored: c.stored, points: c.points.into_iter().map(Into::into).collect() })
                .collect(),
            ends: ends
                .into_iter()
                .map(|e| {
                    let solidcraft_doc::LoftHandleEnd { foot, leaving, speed, tangent, normal, outward, angle, strength } = e;
                    LoftHandleEnd { foot: foot.into(), leaving, speed, tangent, normal, outward, angle, strength }
                })
                .collect(),
            problems,
        }
    }
}
