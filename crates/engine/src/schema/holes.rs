//! Contract and reply types for `inspect.holes` in `cmd/holes.rs` (#23889).

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::params;

/// The angle, in degrees, a hole's axis may deviate from its face's normal and still count as
/// square to it (`angle_tolerance_deg` default).
pub const DEFAULT_ANGLE_TOLERANCE_DEG: f64 = 0.001;
/// Largest `angle_tolerance_deg`, in degrees.
pub const MAX_ANGLE_TOLERANCE_DEG: f64 = 90.0;

/// `angle_tolerance_deg`: a number of degrees from 0 to [`MAX_ANGLE_TOLERANCE_DEG`], read as the
/// handler reads it; `null` is the default.
fn tolerance<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        v => v
            .as_f64()
            .and_then(params::finite)
            .filter(|x| (0.0..=MAX_ANGLE_TOLERANCE_DEG).contains(x))
            .map(Some)
            .ok_or_else(|| D::Error::custom(format!("`angle_tolerance_deg` must be a number of degrees from 0 to {MAX_ANGLE_TOLERANCE_DEG}"))),
    }
}

fn tolerance_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": ["number", "null"], "minimum": 0, "maximum": MAX_ANGLE_TOLERANCE_DEG})
}

/// `inspect.holes`: the holes of the final bodies.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct HolesParams {
    /// The body to inspect (default: every solid body).
    #[serde(default)]
    pub body: Option<String>,
    /// How far a hole's axis may lean from its face's normal and still be square to it, in
    /// degrees from 0 to 90 (default 0.001).
    #[serde(default, deserialize_with = "tolerance")]
    #[schemars(schema_with = "tolerance_schema")]
    pub angle_tolerance_deg: Option<f64>,
    /// Only the holes whose entry point lies in this world-coordinate box (mm), its boundary
    /// included, as `inspect.measure`'s `within` writes it: `{min: [x, y, z], max: [x, y, z]}`.
    /// `groups` and `quantity` then count those holes only. Default: every hole.
    #[serde(default, deserialize_with = "super::types::present")]
    #[schemars(with = "super::inspect::MeasureRegion")]
    pub within: Option<super::inspect::MeasureRegion>,
}

/// `inspect.holes`'s reply: the holes, and the holes grouped by specification.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Holes {
    /// The holes, body by body, each body's in coordinate order.
    pub holes: Vec<Hole>,
    /// The holes grouped by identical specification, ready for a hole table.
    pub groups: Vec<HoleGroup>,
    /// The tolerance `off_normal` was judged with, in degrees.
    pub angle_tolerance_deg: f64,
    /// Bodies that could not be inspected, with why (a mesh body, a body the kernel refuses).
    pub unchecked: Vec<Unchecked>,
    /// With `within`: how many holes lie outside the box, so are not in `holes`. Absent without it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outside_within: Option<usize>,
    /// The holes imported STEP files describe on the bodies, as the files state them, at every
    /// place a part has in the design, in world coordinates. Read beside `holes` and never merged
    /// with them; with `within`, only those whose centre lies in the box or is not known. Absent
    /// when no file describes any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_holes: Option<FileHoles>,
}

/// One hole, read from the exact faces of the final body.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Hole {
    /// The body the hole is in.
    pub body: String,
    /// The entry point: the centre of the hole where it starts, in world coordinates.
    pub center: [f64; 3],
    /// The unit axis, from the entry point into the material.
    pub axis: [f64; 3],
    /// The hole's diameter, in mm (its narrowest part: a counterbore's or countersink's is its own).
    pub diameter: f64,
    /// The depth from the entry point, in mm: the full run of the walls, a counterbore or
    /// countersink included, a drill point's cone not.
    pub depth: f64,
    /// Whether the hole runs through (open at both ends).
    pub through: bool,
    /// The thread from a tapped hole or a modeled thread cut into its wall.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<HoleThread>,
    /// How much of `depth` the thread covers, in mm: a counterbore above it and an unthreaded
    /// length are not counted. Absent without a thread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_depth: Option<f64>,
    /// The bolt a clearance hole's feature was made for (#36051), its standard as the hole keeps it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clearance: Option<HoleBolt>,
    /// The print allowance the hole's feature drills it with, in mm (#36051): `diameter` has it
    /// already, and so has a counterbore or countersink sized to the screw's head.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allowance: Option<f64>,
    /// The counterbore at the entry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub counterbore: Option<Counterbore>,
    /// The countersink (or chamfer) at the entry, or at the floor of the counterbore there (a
    /// countersink's head clearance).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub countersink: Option<Countersink>,
    /// The whole axial profile, from the entry on: listed only when `diameter`, `counterbore`
    /// and `countersink` don't describe all of it (a further step, a chamfer at the far end).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stages: Vec<HoleStage>,
    /// The feature that made the hole's wall, when its face name traces to one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_feature: Option<SourceFeature>,
    /// The angle between the hole's axis and the inward normal of the planar face it starts on,
    /// in degrees; absent when it starts on no planar face.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normal_deviation_deg: Option<f64>,
    /// Whether the axis leans more than `angle_tolerance_deg` from the face's normal.
    pub off_normal: bool,
}

/// A tapped hole's thread: its designation, class and whether it is modelled as its feature
/// records them, its hand as the thread turns in the model (see `hand`).
#[derive(Debug, Serialize, JsonSchema)]
pub struct HoleThread {
    /// The designation as written (`M6`, `1/4-20 UNC`); one given as a text parameter or
    /// expression, the size it comes to now. A body mirror's copy keeps it as written, `-LH`
    /// included, though its `hand` is the other one.
    pub designation: String,
    /// `right`, `left` or `both`: the hand the thread turns in the model. `left` for a designation
    /// that ends in `LH`, except on a body mirror's copy, which turns the other way (the copy of
    /// an `M6-LH` hole is right-hand, as `model.threads` records it).
    pub hand: String,
    /// The tolerance class, when one was given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class: Option<String>,
    /// Whether the thread is cut into the wall (otherwise it is listed only).
    pub modeled: bool,
}

/// The bolt a clearance hole was made for (#36051), as its feature records it, while the hole is
/// ISO 273's for it.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct HoleBolt {
    /// The bolt size (`M4`); one given as a text parameter, the size it comes to now.
    pub size: String,
    /// The ISO 273 fit: `close`, `normal` or `loose`.
    pub fit: String,
}

/// A counterbore.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct Counterbore {
    /// Its diameter, in mm.
    pub diameter: f64,
    /// Its depth from the entry, in mm.
    pub depth: f64,
}

/// A countersink or chamfer.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct Countersink {
    /// Its diameter at the entry, in mm.
    pub diameter: f64,
    /// Its included angle, in degrees.
    pub angle_deg: f64,
}

/// One stage of a hole's axial profile.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct HoleStage {
    /// `cylinder` or `cone`.
    pub kind: String,
    /// The depth from the entry where it starts, in mm.
    pub from: f64,
    /// The depth from the entry where it ends, in mm.
    pub to: f64,
    /// Its diameter at `from`, in mm.
    pub diameter: f64,
    /// A cone's diameter at `to`, in mm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_diameter: Option<f64>,
    /// A cone's included angle, in degrees.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle_deg: Option<f64>,
}

/// The feature a hole traces to.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SourceFeature {
    /// Its id.
    pub id: u64,
    /// Its name.
    pub name: String,
}

/// Holes of one specification.
#[derive(Debug, Serialize, JsonSchema)]
pub struct HoleGroup {
    /// The diameter, in mm.
    pub diameter: f64,
    /// The depth, in mm.
    pub depth: f64,
    /// Whether the holes run through.
    pub through: bool,
    /// The thread designation, when tapped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
    /// How much of the depth the thread covers, in mm, when tapped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_depth: Option<f64>,
    /// The counterbore, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub counterbore: Option<Counterbore>,
    /// The countersink, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub countersink: Option<Countersink>,
    /// The whole axial profile, as the first member's `stages`; absent when the fields above
    /// describe all of it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stages: Vec<HoleStage>,
    /// How many holes have this specification.
    pub quantity: usize,
    /// The members, as indices into `holes`.
    pub holes: Vec<usize>,
}

/// A body that could not be inspected.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Unchecked {
    /// The body's name.
    pub body: String,
    /// Why not.
    pub reason: String,
}

/// The holes an imported STEP file describes, as it states them: nothing here is recognised from
/// the shape, and what the file leaves out is absent.
#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
pub struct FileHoles {
    /// The bodies the file describes holes for.
    pub bodies: Vec<BodyFileHoles>,
    /// What of the file's hole records is not among them, one sentence each.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_read: Vec<String>,
}

impl FileHoles {
    /// There is a hole, or something that was not read.
    pub fn says_something(&self) -> bool {
        !self.bodies.is_empty() || !self.not_read.is_empty()
    }
}

/// The holes a file describes for one body.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct BodyFileHoles {
    /// The body.
    pub body: String,
    /// Where the list comes from: always `file`.
    pub source: String,
    /// The holes, by their ids in the file.
    pub holes: Vec<FileHole>,
}

/// One hole as a STEP file describes it. Lengths are in mm, whatever the file's unit.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct FileHole {
    /// The entity id of the hole in the file.
    pub id: u64,
    /// Its name in the file; absent when it has none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// `simple`, `counterbore`, `countersink`, `counterdrill` or `spotface`.
    pub kind: String,
    /// The record that defines it, such as `BASIC_ROUND_HOLE`: the standard has two ways to
    /// describe a hole, and this tells which the file uses.
    pub record: String,
    /// The point where it starts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub center: Option<[f64; 3]>,
    /// Its unit axis, as the file has it; the standard has it point into the material.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub axis: Option<[f64; 3]>,
    /// The diameter of the hole itself, below any wider part.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diameter: Option<f64>,
    /// The tolerance of `diameter`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diameter_tolerance: Option<StatedTolerance>,
    /// Its depth.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth: Option<f64>,
    /// The tolerance of `depth`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth_tolerance: Option<StatedTolerance>,
    /// Whether it goes through.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub through: Option<bool>,
    /// Its bottom.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bottom: Option<StatedBottom>,
    /// The wider parts at its entry (counterbores, a counterdrill's drill, a spotface), in the
    /// file's order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<StatedStep>,
    /// The cone of a countersink or counterdrill.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cone: Option<StatedCone>,
    /// How a simple hole narrows along its depth.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub taper: Option<StatedTaper>,
    /// Its faces on the body, as the face indices the body has now.
    pub faces: Vec<usize>,
    /// What is wrong with the description, or with it on this body.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<StatedFinding>,
}

/// The tolerance a file gives a size: `lower` and `upper`, or `fit`.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct StatedTolerance {
    /// How far below its value the size may be, signed: mm, or degrees for an angle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lower: Option<f64>,
    /// How far above its value the size may be, signed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upper: Option<f64>,
    /// The class of fit, such as `H7`; its deviations are not worked out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fit: Option<String>,
    /// The standard the file names for `fit`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fit_source: Option<String>,
}

/// The bottom of a hole.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct StatedBottom {
    /// `flat`, `flat_with_radius`, `flat_with_taper`, `spherical` or `conical`.
    pub kind: String,
    /// The radius of the round, or of the sphere, in mm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius: Option<f64>,
    /// The diameter of the flat a cone ends in, in mm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub final_diameter: Option<f64>,
    /// The angle of that cone, in degrees, as the file states it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub taper_angle_deg: Option<f64>,
    /// The angle of the drill's tip, in degrees, as the file states it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tip_angle_deg: Option<f64>,
    /// The radius of the drill's tip, in mm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tip_radius: Option<f64>,
}

/// A wider part at the entry of a hole.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct StatedStep {
    /// Its diameter, in mm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diameter: Option<f64>,
    /// The tolerance of `diameter`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diameter_tolerance: Option<StatedTolerance>,
    /// Its depth, in mm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth: Option<f64>,
    /// The tolerance of `depth`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth_tolerance: Option<StatedTolerance>,
    /// A spotface's radius, in mm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spotface_radius: Option<f64>,
    /// The tolerance of `spotface_radius`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spotface_radius_tolerance: Option<StatedTolerance>,
}

/// The cone of a countersink or counterdrill.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct StatedCone {
    /// Its diameter at the entry, in mm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diameter: Option<f64>,
    /// The tolerance of `diameter`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diameter_tolerance: Option<StatedTolerance>,
    /// Its angle, in degrees, as the file states it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle_deg: Option<f64>,
    /// The tolerance of `angle_deg`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle_tolerance: Option<StatedTolerance>,
    /// Its depth, in mm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth: Option<f64>,
    /// The tolerance of `depth`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth_tolerance: Option<StatedTolerance>,
    /// How it narrows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub taper: Option<StatedTaper>,
}

/// How a hole or a cone narrows: by an angle, or by the diameter it ends in.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct StatedTaper {
    /// The angle, in degrees, as the file states it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle_deg: Option<f64>,
    /// The diameter at the end, in mm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub final_diameter: Option<f64>,
}

/// One thing wrong with a hole's description.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct StatedFinding {
    /// `no_face` (the file ties no face to it), `face_gone` (none of its faces is on the body: cut
    /// away, or made anew by an edit), `shared_face` (a face is another hole's too), `no_unit` (a
    /// size without a unit is left out), `diameter_differs` (its cylinder is not as wide as
    /// stated), `contradiction` (two statements exclude each other), `no_position` (the file does
    /// not say where it is), `position_differs` (none of its cylinders is on the stated axis, so
    /// `center` and `axis` are left out), `not_read` (something its record names cannot be read)
    /// or `scaled_part` (the file places the part scaled, and the sizes are those before that).
    pub kind: String,
    /// The same, in a sentence.
    pub detail: String,
}
