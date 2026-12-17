//! Contracts and result types for the commands in `cmd/cam.rs`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::types::{AngleExpr, IdOrName, LengthExpr, NumberExpr, Point3, ProfilesParam, present};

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

/// Copy an operation, with a new id and name, right after the original.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct OpCopyParams {
    /// The operation, by id or name.
    pub op: IdOrName,
    /// The setup it is in (default: the only setup).
    #[serde(default)]
    pub setup: Option<IdOrName>,
    /// The copy's name (default: `<name> copy`).
    #[serde(default)]
    pub name: Option<String>,
}

/// What `cam.op.copy` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct OpCopyResult {
    /// The copy's id.
    pub operation: u64,
    /// Its name.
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
    /// The warnings the copy's cut leaves.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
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

/// Check how much of the cutter's rim each pass of an operation cuts with.
///
/// The cutter is a disc of the tool's radius. At each sampled point of a cutting move the engaged
/// arc is the part of that disc's rim still in material: inside the operation's area, and not
/// swept by the tool's own earlier cutting. `plunge` moves go down where they are, `ramp` moves
/// descend, `cut` moves hold their depth.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct CamEngagementParams {
    /// The operation, by id or name. Default: every operation of the setup.
    #[serde(default)]
    pub op: Option<IdOrName>,
    /// The setup, by id or name. Default: the design's only setup.
    #[serde(default)]
    pub setup: Option<IdOrName>,
    /// The engaged arc above which a move counts as over it. Default: 90 deg.
    #[serde(default)]
    pub limit: Option<AngleExpr>,
    /// Distance between samples along a move. Default: half the tool's radius, from 0.05 to 5 mm.
    #[serde(default)]
    pub step: Option<LengthExpr>,
    /// Most samples to take. Default: 20000; at most 200000.
    #[serde(default)]
    pub samples: Option<u32>,
    /// Also list every cutting move. Default: true; false gives each operation's summary alone.
    #[serde(default)]
    pub moves: Option<bool>,
}

/// The engagement of one cutting move.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MoveEngagementReply {
    /// Its position in the operation's toolpath.
    pub index: usize,
    /// `cut`, `plunge` or `ramp`.
    pub kind: String,
    /// Samples taken along it.
    pub samples: usize,
    /// The largest engaged arc anywhere on it, in degrees.
    pub max_arc_deg: f64,
    /// The radial depth of cut that arc reads as, `R(1 − cos arc)` in mm: what a straight wall
    /// would have to take off to engage this much.
    pub max_depth: f64,
    /// The largest chip thickness at that arc, `feed / (rpm · flutes) · sin(arc/2)` in mm. Absent
    /// when the operation has no spindle speed or the move has no feed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_chip: Option<f64>,
    /// Where that arc is, in world coordinates.
    pub at: [f64; 3],
    /// Whether it is above the limit.
    pub over: bool,
}

/// The engagement of one operation.
#[derive(Debug, Serialize, JsonSchema)]
pub struct OperationEngagementReply {
    /// The operation's id.
    pub id: u64,
    pub name: String,
    /// `face`, `contour`, `pocket`, `engagement-driven` or `drill`.
    pub kind: String,
    /// The tool's number.
    pub tool: u32,
    /// Cutting moves (rapids and dwells are not cutting).
    pub cut_moves: usize,
    /// Samples taken over all of them.
    pub samples: usize,
    /// The largest engaged arc of the whole operation, in degrees.
    pub max_arc_deg: f64,
    /// The radial depth that arc reads as, in mm.
    pub max_depth: f64,
    /// How many moves are over the limit.
    pub over_limit: usize,
    /// Every cutting move, in path order, unless `moves` was false.
    pub moves: Vec<MoveEngagementReply>,
}

/// What `cam.engagement` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CamEngagementResult {
    /// The setup's id.
    pub setup: u64,
    /// Always `engagement-checked`: these toolpaths have been measured against the material they
    /// cut, not made to hold a constant engagement.
    pub checked: String,
    /// The limit the moves were compared with, in degrees.
    pub limit_deg: f64,
    /// One entry per operation analysed.
    pub operations: Vec<OperationEngagementReply>,
}

/// One face an engagement-driven clearing cuts, given as a point on it.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct CamFacePick {
    /// The body it belongs to. Default: any body with a face at `point`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    /// A point on the face, in mm.
    pub point: Point3,
}

/// Clear the area a profile or a picked face encloses by choosing each step from the measured
/// engaged arc, instead of a fixed stepover.
///
/// The plan measures every candidate pass against the material still there and keeps the largest
/// step that stays under the limit; where no step can, a loop clears the place. It is slow: the
/// measurement runs inside the generator, and a part-sized pocket takes tens of seconds.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct CamEngagementDrivenParams {
    /// The setup, by id or name. Default: the design's only setup.
    #[serde(default)]
    pub setup: Option<IdOrName>,
    /// The sketch holding the profiles to clear, by id or name.
    #[serde(default)]
    pub sketch: Option<IdOrName>,
    /// Which of the sketch's profiles to clear. Default: all of them.
    #[serde(default)]
    pub profiles: Option<ProfilesParam>,
    /// Picked planar faces to clear, each the face holding its point.
    #[serde(default)]
    pub faces: Option<Vec<CamFacePick>>,
    /// The machine's tool library file. Default: this machine's.
    #[serde(default)]
    pub library: Option<String>,
    /// The tool's number, from this design or the machine's library.
    pub tool: u32,
    /// The spindle speed (rpm). Default: the tool's own.
    #[serde(default)]
    pub spindle_rpm: Option<f64>,
    /// The cutting feed (mm/min). Default: the tool's own.
    #[serde(default)]
    pub feed: Option<f64>,
    /// The plunge feed (mm/min). Default: the tool's own, else the feed / 3.
    #[serde(default)]
    pub plunge_feed: Option<f64>,
    /// The operation's name. Default: `Engagement` and its number.
    #[serde(default)]
    pub name: Option<String>,
    /// Flood coolant. Default: false.
    #[serde(default)]
    pub coolant: Option<bool>,
    /// The clearance height, in the setup's Z. Default: 10 mm above the top and the body.
    #[serde(default)]
    pub clearance: Option<LengthExpr>,
    /// The retract height, in the setup's Z. Default: 2 mm above the top.
    #[serde(default)]
    pub retract: Option<LengthExpr>,
    /// The top of the cut, in the setup's Z. Default: the sketch plane or the picked face.
    #[serde(default)]
    pub top: Option<LengthExpr>,
    /// The bottom of the cut, in the setup's Z. Default: a sketch needs it; a picked face gives
    /// the pocket's floor.
    #[serde(default)]
    pub bottom: Option<LengthExpr>,
    /// Depth per pass. Default: the tool's own, else half its diameter.
    #[serde(default)]
    pub stepdown: Option<LengthExpr>,
    /// The engaged arc above which a step is refused, above 0 and at most 360 deg. Default: 90 deg.
    #[serde(default)]
    pub max_arc: Option<AngleExpr>,
    /// The shortest cut worth taking, above 0. Default: a tenth of the tool's diameter.
    #[serde(default)]
    pub min_cut: Option<LengthExpr>,
    /// Material left on the walls, 0 or more. Default: 0.
    #[serde(default)]
    pub wall_allowance: Option<LengthExpr>,
    /// Material left on the floor, 0 or more. Default: 0.
    #[serde(default)]
    pub floor_allowance: Option<LengthExpr>,
    /// Chord error allowed on curved boundaries, above 0 and at most 1 mm. Default: 0.01 mm.
    #[serde(default)]
    pub tolerance: Option<LengthExpr>,
    /// Climb milling. Default: true.
    #[serde(default)]
    pub climb: Option<bool>,
    /// The most passes to generate, from 1 to 20000. Default: 5000.
    #[serde(default)]
    pub max_steps: Option<NumberExpr>,
    /// The most feed any move may run at (mm/min), above 0. Default: the operation's cutting feed.
    #[serde(default)]
    pub max_feed: Option<NumberExpr>,
    /// The steepest descent into a depth pass, 0 to 90 deg; 0 plunges. Default: 3 deg.
    #[serde(default)]
    pub ramp_angle: Option<AngleExpr>,
}

/// What `cam.op.engagement_driven` returns: the operation it added. Its path is not worked out
/// here — the command checks the parameters, the tool and the tool fit and stores the operation —
/// so there are no path stats; `cam.list` and `cam.toolpath` report the cut lengths, the time, the
/// rest and the warnings, and run off the window thread.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CamEngagementDrivenResult {
    /// The operation's id.
    pub operation: u64,
    pub name: String,
    /// The setup's id.
    pub setup: u64,
}

#[cfg(test)]
#[path = "manufacture_tests.rs"]
mod manufacture_tests;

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
