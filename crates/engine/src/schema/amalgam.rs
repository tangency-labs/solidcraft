//! Command contracts for Amalgamate, the commands of `cmd/amalgam.rs`.
use super::align::{FrameSchema, frame_problem};
use super::component_link::{configuration, path_required, path_schema};
use super::config::RowRef;
use super::{ConstructionCommon, StringList, feature_common};
use schemars::JsonSchema;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer};
use serde_json::Value;

/// Label bodies of this design as a tool that other designs place with Amalgamate. At least one
/// body in all; a body has one role. Whether each body exists, and that Remove and Add bodies
/// are closed solids, stays the feature's to check. The tag's name is the feature's `name`.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct AmalgamTagParams {
    /// Bodies cut from the bodies an Amalgamate names for Remove, before any Add is joined.
    /// Closed solids.
    #[serde(default)]
    pub remove: Option<StringList>,
    /// Bodies joined into the bodies an Amalgamate names for Add, after every Remove is cut.
    /// Closed solids.
    #[serde(default)]
    pub add: Option<StringList>,
    /// Bodies brought in as a part of their own.
    #[serde(default)]
    pub new: Option<StringList>,
    /// The tool's origin, which goes onto each place the tool is placed, its z on the place's z:
    /// a frame on this design, as `solid.align`'s `from_frame` takes one. Default: the design's
    /// origin.
    #[serde(default, deserialize_with = "seat")]
    #[schemars(with = "Option<FrameSchema>")]
    pub seat: Option<Value>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: ConstructionCommon,
}

/// Place a tool at seeds on this design: the bodies an Amalgam Tag labels in another design file,
/// read now and kept in this design. At every seed the tool's Remove bodies are cut from
/// `remove_from` first, and only then are its Add bodies joined into `add_to`. Whether the
/// bodies exist and the seeds resolve stays the handler's to check.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = path_only_required)]
pub struct AmalgamateParams {
    // Optional in the type and required in the schema (`path_only_required`).
    /// The tool design (`.sc`), by file path.
    #[serde(default, deserialize_with = "path_required", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "path_schema")]
    pub path: Option<String>,
    /// The tool design's configuration row, by name or stable id. Omitted or null: its saved state.
    #[serde(default, deserialize_with = "configuration")]
    pub configuration: Option<RowRef>,
    /// Tool parameter values on top of the configuration row, checked by the tool's rules.
    #[serde(default)]
    pub parameters: Option<serde_json::Map<String, Value>>,
    /// The tag to place, by its feature's name in the tool design. Default: the last tag there.
    #[serde(default)]
    #[schemars(length(min = 1, max = 256))]
    pub tag: Option<String>,
    /// Where the tool goes: sketch points, circle centres or joint origins, found again whenever
    /// the design changes. A saved joint origin takes its name or stable id; an inline origin
    /// between two faces is also allowed. Direct face centres, ordinary edges and bare points
    /// are refused. Copies are named by their seed, never their list position.
    #[serde(deserialize_with = "seeds")]
    #[schemars(with = "Vec<SeedSchema>", length(min = 1, max = 256))]
    pub seeds: Vec<Value>,
    /// Quarter turns about each seed's z, the same for every copy. Default: 0.
    #[serde(default)]
    #[schemars(range(max = 3))]
    pub turns: Option<u32>,
    /// Turn every copy over, its z against the seed's. Default: false.
    #[serde(default)]
    pub flip: Option<bool>,
    /// The bodies the tool's Remove bodies are cut from: required when it has any.
    #[serde(default)]
    pub remove_from: Option<StringList>,
    /// The bodies the tool's Add bodies are joined into: required when it has any.
    #[serde(default)]
    pub add_to: Option<StringList>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: ConstructionCommon,
}

fn path_only_required(schema: &mut schemars::Schema) {
    super::component_link::require(schema, "path");
}

/// A saved joint origin by stable id or name, or an inline frame.
struct SeedSchema;

impl JsonSchema for SeedSchema {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "AmalgamSeed".into()
    }
    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        let sketch = generator.subschema_for::<super::types::SketchRef>();
        let origin = generator.subschema_for::<super::joints::JointOriginArg>();
        let id = serde_json::json!({"type": "string", "minLength": 1, "maxLength": 256});
        schemars::json_schema!({
            "description": "Pick a sketch point, a circle centre or a joint origin. Direct face centres, ordinary edges and bare points are refused.",
            "anyOf": [
                {"type": "object", "properties": {"sketch": sketch, "point": id, "curve": id}, "required": ["sketch"],
                 "anyOf": [{"required": ["point"], "not": {"required": ["curve"]}}, {"required": ["curve"], "not": {"required": ["point"]}}],
                 "not": {"anyOf": [{"required": ["face"]}, {"required": ["edge"]}, {"required": ["origin"]}]}},
                {"allOf": [origin], "type": "object", "anyOf": [{"required": ["circle"]}, {"required": ["faces"]}],
                 "not": {"anyOf": [{"required": ["sketch"]}, {"required": ["face"]}, {"required": ["edge"]}, {"required": ["point"]}, {"required": ["origin"]}]}},
                {"type": "integer", "minimum": 1}, {"type": "string", "minLength": 1, "maxLength": 256}
            ]
        })
    }
}

/// `seeds`: 1 to 256 frames, each checked as Align checks one.
fn seeds<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Value>, D::Error> {
    let list = match Value::deserialize(d)? {
        Value::Array(list) if !list.is_empty() && list.len() <= 256 => list,
        _ => return Err(D::Error::custom("must be a list of 1 to 256 frames")),
    };
    for (i, v) in list.iter().enumerate() {
        if v.as_u64().is_some_and(|id| id > 0) || v.as_str().is_some_and(|name| !name.trim().is_empty() && name.chars().count() <= 256) {
            continue;
        }
        if v.get("sketch").is_none() && v.get("circle").is_none() && v.get("faces").is_none()
            || ["face", "edge", "origin"].iter().any(|key| v.get(key).is_some())
            || v.get("sketch").is_none() && v.get("point").is_some()
        {
            return Err(D::Error::custom(format!(
                "seeds[{i}]: pick a sketch point, a circle centre or a joint origin; direct face centres and ordinary edges are refused; a bare point is not a seed"
            )));
        }
        if let Some(problem) = frame_problem(v, &format!("seeds[{i}]")) {
            return Err(D::Error::custom(problem));
        }
    }
    Ok(list)
}

/// `seat`: a frame, checked as Align checks one, or `null` (no seat).
fn seat<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        v => frame_problem(&v, "seat").map_or(Ok(Some(v)), |problem| Err(D::Error::custom(problem))),
    }
}

#[cfg(test)]
#[path = "amalgam_tests.rs"]
mod tests;
