//! Command contracts for joint plates (#21885).
use super::gusset::FacePick;
use super::types::{AngleExpr, FeatureCommon, IdOrName, LengthExpr, feature_common};
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use solidcraft_doc::joint_plate::{Finish, Fixing, Overhang, Prep, Process};
use solidcraft_doc::joint_rules::{
    self, BoltGrade, Company, Confidence, EdgeCut, EdgeGrade, Exc, HoleMaking, Mode, PlateMaterial, Preset, Set, SteelGrade,
};

/// A member meeting at a joint.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemberPick {
    /// The member's body: a body a Frame Member made.
    pub body: String,
    /// This member's own reach, when it isn't the feature's.
    #[serde(default)]
    pub reach: Option<LengthExpr>,
    /// Whether the member's end at the joint is loaded (a timber member's end distance follows
    /// it). Default true.
    #[serde(default)]
    pub loaded: Option<bool>,
}

/// A joint: the face the plate lies on and the members meeting there.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct JointPick {
    /// A planar face of one of the members, on the side the plate goes.
    pub face: FacePick,
    #[schemars(length(min = 2, max = 6))]
    pub members: Vec<MemberPick>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Edges {
    #[default]
    Straight,
    Arc,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Sides {
    #[default]
    One,
    Both,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Lines {
    #[default]
    None,
    One,
    Two,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Pattern {
    #[default]
    Opposite,
    Staggered,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct JointPlateParams {
    #[schemars(length(min = 1, max = 64))]
    pub joints: Vec<JointPick>,
    /// How far the plate runs along each member from the joint.
    pub reach: LengthExpr,
    /// Fit each member's reach to this many holes (with hole lines) instead.
    #[serde(default)]
    #[schemars(range(min = 1, max = 60))]
    pub fit_holes: Option<u32>,
    #[serde(default)]
    pub edges: Edges,
    pub thickness: LengthExpr,
    #[serde(default)]
    pub sides: Sides,
    #[serde(default)]
    pub cutback: Option<LengthExpr>,
    #[serde(default)]
    pub setback: Option<LengthExpr>,
    /// Corners sharper than this angle are cut back by `sharp_corner_cutback`; 0° disables it.
    #[serde(default)]
    pub sharp_corner_angle: Option<AngleExpr>,
    /// Cut-back length applied to corners sharper than `sharp_corner_angle`. Default 0 mm.
    #[serde(default)]
    pub sharp_corner_cutback: Option<LengthExpr>,
    #[serde(default)]
    pub lines: Lines,
    #[serde(default)]
    pub pattern: Pattern,
    #[serde(default)]
    pub hole_diameter: Option<LengthExpr>,
    /// Hole diameter cut into the frame members (bolts and rivets); defaults to `hole_diameter`.
    #[serde(default)]
    pub member_hole_diameter: Option<LengthExpr>,
    #[serde(default)]
    pub edge_distance: Option<LengthExpr>,
    #[serde(default)]
    pub pitch: Option<LengthExpr>,
    #[serde(default)]
    pub gauge: Option<LengthExpr>,
    #[serde(default)]
    pub end_clearance: Option<LengthExpr>,
    /// What goes through the holes. Default bolt.
    #[serde(default)]
    #[schemars(schema_with = "fixing_schema")]
    pub fixing: Fixing,
    /// A setscrew's thread without a rule set: an ISO metric coarse size, M3…M36.
    #[serde(default)]
    pub thread: Option<String>,
    /// How deep a wood screw's pilot goes into the timber from each plated side; required for a
    /// wood screw.
    #[serde(default)]
    pub pilot_depth: Option<LengthExpr>,
    /// A wood screw's pilot diameter without a rule set, required then (under Timber, 0.7 d).
    #[serde(default)]
    pub pilot_diameter: Option<LengthExpr>,
    /// The rule set the plate follows; none (or `set: none`) checks geometry only.
    #[serde(default)]
    pub rules: Option<JointPlateRules>,
    /// The plate's edge preparation and welds. Default square edges, fillet welded.
    #[serde(default)]
    pub weld: Option<JointPlateWeld>,
    /// A chamfer on the holes' outer edges: 0 (none, the default) to t/3, at most 5 mm.
    #[serde(default)]
    pub hole_chamfer: Option<LengthExpr>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// A joint plate's rule set and the choices its checks read (#21885).
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct JointPlateRules {
    #[schemars(schema_with = "set_schema")]
    pub set: Set,
    /// Default enforce.
    #[serde(default)]
    #[schemars(schema_with = "mode_schema")]
    pub mode: Option<Mode>,
    /// Default typical.
    #[serde(default)]
    #[schemars(schema_with = "preset_schema")]
    pub preset: Option<Preset>,
    /// One of the set's bolts (M12…M36; AISC also 1/2 in…1-1/2 in), or under Timber for a wood
    /// screw one of its screws (4 mm…12 mm, default 6 mm); required with a rule set otherwise.
    #[serde(default)]
    pub bolt: Option<String>,
    /// One of the set's grades. Default the set's: 8.8 (Eurocode), a325 (AISC), 8.8/s (AS).
    #[serde(default)]
    #[schemars(schema_with = "bolt_grade_schema")]
    pub bolt_grade: Option<BoltGrade>,
    /// Default exc2.
    #[serde(default)]
    #[schemars(schema_with = "exc_schema")]
    pub exc: Option<Exc>,
    /// Default p1.
    #[serde(default)]
    #[schemars(schema_with = "edge_grade_schema")]
    pub edge_grade: Option<EdgeGrade>,
    /// Default drilled.
    #[serde(default)]
    #[schemars(schema_with = "holes_schema")]
    pub holes: Option<HoleMaking>,
    /// Default true.
    #[serde(default)]
    pub exposed: Option<bool>,
    /// The members' steel, one of the set's. Default the set's: s355 (Eurocode), a500c (AISC),
    /// c350l0 (AS).
    #[serde(default)]
    #[schemars(schema_with = "steel_schema")]
    pub steel: Option<SteelGrade>,
    /// How the plate's edges are cut, which sets AS 4100 9.5.2's least edge distance (kept, with
    /// no effect, under the other sets). Default sheared.
    #[serde(default)]
    #[schemars(schema_with = "edge_cut_schema")]
    pub edge_cut: Option<EdgeCut>,
    /// A company set made from `set`, only stricter, in full: the engine never reads preferences.
    #[serde(default)]
    #[schemars(schema_with = "company_schema")]
    pub company: Option<Company>,
    /// What the plate is made of, which the Timber set's checks read: steel (the default) or, under
    /// Timber only, plywood.
    #[serde(default)]
    #[schemars(schema_with = "plate_schema")]
    pub plate: Option<PlateMaterial>,
}

/// A joint plate's edge preparation and welds (#21885). A key that doesn't apply to `prep` is
/// kept, as the dialog keeps a hidden row.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct JointPlateWeld {
    /// Named from the plate's outer face. Default square.
    #[serde(default)]
    #[schemars(schema_with = "prep_schema")]
    pub prep: Option<Prep>,
    /// The fillet's leg, with `square`: 2 mm to the plate's thickness t. Default the set's default:
    /// min(6 mm, t), under AISC min(6 mm, J2.2b's t − 2 mm from 6 mm).
    #[serde(default)]
    pub leg: Option<LengthExpr>,
    /// The bevel's angle from the plate's normal: over 0° to 70°. Default 45°.
    #[serde(default)]
    pub angle: Option<AngleExpr>,
    /// The bevel's land, the edge left square: 0 to under t. Default 2 mm.
    #[serde(default)]
    pub land: Option<LengthExpr>,
    /// A chamfer round the outline's outer edges: 0 (none, the default) to t/3.
    #[serde(default)]
    pub top_chamfer: Option<LengthExpr>,
    /// Default flare.
    #[serde(default)]
    #[schemars(schema_with = "overhang_schema")]
    pub overhang: Option<Overhang>,
    /// Default gmaw.
    #[serde(default)]
    #[schemars(schema_with = "process_schema")]
    pub process: Option<Process>,
    /// Default paint.
    #[serde(default)]
    #[schemars(schema_with = "finish_schema")]
    pub finish: Option<Finish>,
}

fn prep_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"enum": ["square", "bevel_top", "bevel_under", null]})
}
fn overhang_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"enum": ["flare", "none", null]})
}
fn process_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"enum": ["gmaw", "smaw", null]})
}
fn finish_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"enum": ["paint", "galvanized", null]})
}
fn set_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"enum": ["none", "eurocode", "aisc", "as", "timber"]})
}
fn mode_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"enum": ["enforce", "warn", null]})
}
fn preset_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"enum": ["minimum", "typical", "custom", null]})
}
fn bolt_grade_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"enum": ["4.6", "5.6", "8.8", "10.9", "a307", "a325", "a490", "4.6/s", "8.8/s", "8.8/tb", "8.8/tf", null]})
}
fn exc_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"enum": ["exc1", "exc2", "exc3", "exc4", null]})
}
fn edge_grade_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"enum": ["p1", "p2", "p3", null]})
}
fn holes_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"enum": ["drilled", "punched", null]})
}
fn fixing_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"enum": ["bolt", "rivet", "setscrew", "plug_weld", "wood_screw"]})
}
fn steel_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"enum": ["s235", "s275", "s355", "s420", "s460", "a500c", "a1085", "a847", "c250l0", "c350l0", "c450l0", null]})
}
fn edge_cut_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"enum": ["sheared", "machine", "rolled", null]})
}
fn plate_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"enum": ["steel", "plywood", null]})
}
fn confidence_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"enum": ["checked", "unconfirmed", null]})
}
fn company_schema(_: &mut SchemaGenerator) -> Schema {
    let factor = json!({"type": "number", "minimum": joint_rules::MIN_FACTOR, "maximum": joint_rules::MAX_FACTOR});
    // The steel sets' bolts and Timber's wood screws, named as its snapshot names them.
    let mut bolts: Vec<String> = joint_rules::bolt_names().into_iter().map(String::from).collect();
    bolts.extend(joint_rules::SCREWS.iter().map(|d| format!("{d} mm")));
    json_schema!({"anyOf": [{
        "type": "object",
        "additionalProperties": false,
        "required": ["name", "base", "edge_factor", "pitch_factor", "bolts", "thicknesses", "punching"],
        "properties": {
            "name": {"type": "string", "minLength": 1, "maxLength": joint_rules::MAX_NAME_CHARS},
            "base": {"enum": ["eurocode", "aisc", "as", "timber"]},
            "edge_factor": factor,
            "pitch_factor": factor,
            "bolts": {"type": "array", "uniqueItems": true, "items": {"enum": bolts}},
            "thicknesses": {"type": "array", "uniqueItems": true, "maxItems": joint_rules::MAX_THICKNESSES,
                "items": {"type": "number", "exclusiveMinimum": 0, "maximum": joint_rules::MAX_THICKNESS}},
            "punching": {"type": "boolean"}
        }
    }, {"type": "null"}]})
}
fn plate_params_schema(generator: &mut SchemaGenerator) -> Schema {
    let params = generator.subschema_for::<JointPlateParams>();
    json_schema!({"anyOf": [params, {"type": "null"}]})
}

/// Exactly one of `feature` and `params`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct JointPlateCheckParams {
    /// The Joint Plate feature.
    #[serde(default)]
    pub feature: Option<IdOrName>,
    /// `frame.joint_plate`'s parameters: the plate they would make, checked without making it.
    #[serde(default)]
    #[schemars(schema_with = "plate_params_schema")]
    pub params: Option<Value>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CheckLevel {
    /// A rule's limit met.
    Ok,
    Info,
    Warn,
    Error,
}

/// What a joint plate's layout or its rule set says about it: with a rule, its clause, edition
/// and confidence.
#[derive(Debug, Serialize, JsonSchema)]
pub struct JointPlateCheck {
    pub level: CheckLevel,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clause: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edition: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "confidence_schema")]
    pub confidence: Option<Confidence>,
}

/// What `frame.joint_plate.check` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct JointPlateChecks {
    pub checks: Vec<JointPlateCheck>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct JointPlateJointsParams {
    /// A planar face of a frame member, on the side a plate would go.
    pub face: FacePick,
}

/// A joint found in the picked face's plane.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FoundJoint {
    /// The member bodies meeting there, as `frame.joint_plate`'s `members[].body` takes them.
    pub members: Vec<String>,
}

/// What `frame.joint_plate.joints` returns: the joints nearest the picked point first.
#[derive(Debug, Serialize, JsonSchema)]
pub struct JointPlateJoints {
    pub joints: Vec<FoundJoint>,
}
