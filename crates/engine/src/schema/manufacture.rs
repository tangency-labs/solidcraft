//! Contracts and result types for the commands in `cmd/cam.rs`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::types::{IdOrName, LengthExpr, Point3, ProfilesParam, present};

/// Change whether a CAM operation is included in the program.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct OpSetEnabledParams {
    /// The operation, by id or name.
    pub op: IdOrName,
    /// The setup it is in (default: the only setup).
    #[serde(default)]
    pub setup: Option<IdOrName>,
    /// Whether the operation is cut.
    pub enabled: bool,
}

/// What `cam.op.set_enabled` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct OpSetEnabledResult {
    /// The operation's id.
    pub operation: u64,
    /// Its name.
    pub name: String,
    /// Whether it is cut now.
    pub enabled: bool,
}

/// A planar face to cut, by a point on it.
#[derive(Clone, Debug, PartialEq, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct CamFace {
    /// A point on the face, in mm.
    pub point: Point3,
    /// The body whose face to use.
    #[serde(default)]
    pub body: Option<String>,
}

/// Add a V-carve operation: a conical bit follows successive inward offsets of a closed region,
/// at a depth that follows the distance to the boundary, down to a flat floor.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct VCarveParams {
    /// The flat floor depth, a length expression, at most the tool's flute length.
    pub depth_limit: LengthExpr,
    /// The distance between the V rings, a length expression (default 0.2 mm).
    #[serde(default)]
    pub step: Option<LengthExpr>,
    /// The sketch to cut, by id or name.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "IdOrName")]
    pub sketch: Option<IdOrName>,
    /// Which of the sketch's profiles to cut (default: all).
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "ProfilesParam")]
    pub profiles: Option<ProfilesParam>,
    /// Planar faces to cut, by a point on each.
    #[serde(default)]
    pub faces: Option<Vec<CamFace>>,
    /// The tool number.
    pub tool: u64,
    /// Spindle speed (rev/min), else the tool's own.
    #[serde(default)]
    pub spindle_rpm: Option<f64>,
    /// Cut feed (mm/min), else the tool's own.
    #[serde(default)]
    pub feed: Option<f64>,
    /// Plunge feed (mm/min), else the tool's own or the cut feed over three.
    #[serde(default)]
    pub plunge_feed: Option<f64>,
    /// The top of the material, a length expression; a sketch gives its plane.
    #[serde(default)]
    pub top: Option<LengthExpr>,
    /// The final depth; for a v-carve it is always `top − depth_limit`.
    #[serde(default)]
    pub bottom: Option<LengthExpr>,
    /// The retract height, a length expression (default: the top + 2 mm).
    #[serde(default)]
    pub retract: Option<LengthExpr>,
    /// The clearance height, a length expression (default: 10 mm above the body).
    #[serde(default)]
    pub clearance: Option<LengthExpr>,
    /// Depth per pass; a v-carve's V rings do not use it.
    #[serde(default)]
    pub stepdown: Option<LengthExpr>,
    /// Whether coolant is on.
    #[serde(default)]
    pub coolant: Option<bool>,
    /// The operation's name.
    #[serde(default)]
    pub name: Option<String>,
    /// The setup, by id or name.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "IdOrName")]
    pub setup: Option<IdOrName>,
    /// The machine's tool library file.
    #[serde(default)]
    pub library: Option<String>,
}

/// What `cam.op.vcarve` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct VCarveResult {
    /// The new operation's id.
    pub operation: u64,
    /// The new operation's name.
    pub name: String,
    /// The setup it was added to.
    pub setup: u64,
    /// Distance travelled at feed (mm).
    pub cut_length: f64,
    /// Distance travelled at rapid (mm).
    pub rapid_length: f64,
    /// Time at feed, including dwells (minutes).
    pub cut_minutes: f64,
    /// Lowest Z reached (mm).
    pub lowest_z: Option<f64>,
    /// Number of moves.
    pub moves: usize,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn cam_enable_contract_matches_handler_forms_and_reply() {
        let cmd = "cam.op.set_enabled";
        for params in [json!({"op": 1, "setup": "Top", "enabled": true}), json!({"op": "Pocket", "enabled": false})] {
            assert!(crate::schema::issues(cmd, &params).is_empty(), "{params}");
        }
        let schema = crate::schema::output_schema_for::<OpSetEnabledResult>();
        let schema = schema.as_value();
        let reply = json!(OpSetEnabledResult { operation: 1, name: "Pocket".into(), enabled: false });
        assert!(crate::schema::tests::conforms(schema, schema, &reply), "{reply}");
    }
}
