//! Contract and reply types for `inspect.layups` in `cmd/file_layups.rs`, and the `file_layups` of
//! an import's reply (#36640).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// `inspect.layups`: the layups imported STEP files describe for the design's composite parts.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct LayupsParams {
    /// Only the layup of the part this body is of (default: every part's).
    #[serde(default)]
    pub body: Option<String>,
}

/// The layups a STEP file describes, as it states them. Nothing here is worked out from the shape,
/// and what the file leaves out is absent.
#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
pub struct FileLayups {
    /// The parts the file describes a layup for.
    pub parts: Vec<PartLayup>,
    /// What of the file's layup records is not among them, one sentence each.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_read: Vec<String>,
}

impl FileLayups {
    /// There is a layup, or something that was not read.
    pub fn says_something(&self) -> bool {
        !self.parts.is_empty() || !self.not_read.is_empty()
    }
}

/// The layup of one part. Lengths are in mm and angles in degrees, whatever the file's units.
/// Points and directions are in the part's own coordinates in the file, not in the design's.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct PartLayup {
    /// The part's name in the file; absent when the file ties the layup to no part.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub part: String,
    /// The entity id of the part in the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<u64>,
    /// The bodies of the design it is given for; none when the design has no body of the part.
    pub bodies: Vec<String>,
    /// Where the list comes from: always `file`.
    pub source: String,
    /// The tables, by their ids in the file.
    pub tables: Vec<LayupTable>,
    /// The areas, lines and points with a rule of their own, by their ids in the file.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub areas: Vec<LayupArea>,
    /// The counts the file states for the part, beside those that were read.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub counts: Vec<LayupCount>,
    /// What is wrong with the layup as a whole.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<LayupFinding>,
}

/// One table of a layup.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct LayupTable {
    /// The entity id of the table in the file.
    pub id: u64,
    /// Its name.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// Its description, which files name a zone by.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// `plies` (all plies of the part, layer by layer) or `zone` (the plies found in one zone).
    /// Not read yet: `percentage`, `assembly` (with cores), `smeared` (one material for all plies)
    /// and `unstated`.
    pub kind: String,
    /// The record that defines it, such as `PLY_LAMINATE_TABLE`.
    pub record: String,
    /// How many layers it has.
    pub layers: usize,
    /// The thickness of all its layers on one another. Absent when a layer states none and when the
    /// chain of layers has a break.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thickness: Option<f64>,
    /// Its plies, from the layer on the base surface outwards.
    pub plies: Vec<LayupPly>,
    /// The counts the file states for the table, beside those that were read.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub counts: Vec<LayupCount>,
    /// What is wrong with the table as a whole.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<LayupFinding>,
}

/// One row of a table.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct LayupPly {
    /// The layer it is in, counted from 1 at the base surface. Plies side by side share one.
    pub layer: usize,
    /// The name of that layer.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub layer_name: String,
    /// The entity id of the ply in the file.
    pub id: u64,
    /// Its name.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// `ply`, or `core`, `filament_laminate` or `laminate`, of which not everything is read yet.
    pub kind: String,
    /// What it is made of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material: Option<LayupMaterial>,
    /// Its thickness.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thickness: Option<f64>,
    /// The angle of its fibres to `reference`, as the file writes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle_deg: Option<f64>,
    /// The direction the angle starts from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<LayupReference>,
    /// What is wrong with the ply.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<LayupFinding>,
}

/// The material of a ply.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct LayupMaterial {
    /// Its name.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// Its number.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub number: String,
    /// What sort of material the file says it is, such as `filament_assembly`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub category: String,
    /// The numbers of the documents that specify it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub specifications: Vec<String>,
}

/// The direction an angle starts from.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct LayupReference {
    /// Its entity id in the file. Angles with the same one can be compared.
    pub id: u64,
    /// Its name.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// `frame` (the x axis of a coordinate frame), `curve` (along a guide curve), `cylinder` (along
    /// a cylinder), `pole` (outwards from a point), `points` (given at single points) or
    /// `user_defined` (a rule the file only names).
    pub kind: String,
    /// The origin of the frame or the pole.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<[f64; 3]>,
    /// The direction of 0°, a unit vector: a frame's only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<[f64; 3]>,
    /// The axis the angles turn about by the right-hand rule, a unit vector: a frame's only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normal: Option<[f64; 3]>,
    /// The angle a guide curve adds to each angle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset_deg: Option<f64>,
    /// Whether the guide curve counts backwards.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reversed: Option<bool>,
}

/// An area, line or point of a layup with a rule of its own, such as an area where no ply may be
/// spliced.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct LayupArea {
    /// The entity id of the area in the file.
    pub id: u64,
    /// Its name.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// The rule: its record's name in lower case, such as `no_splice_area` or `strategy_point`;
    /// `user_defined` when the file says it is one of its own; `other` for a record SolidCraft does
    /// not know.
    pub kind: String,
    /// The record that defines it, such as `NO_SPLICE_AREA`.
    pub record: String,
    /// What a `user_defined` rule is, in the file's words.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub user_type: String,
    /// `area`, `line` or `point`; absent when its record does not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extent: Option<String>,
    /// The `id` of the table it belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table: Option<u64>,
    /// The layer of that table it belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<usize>,
    /// The `id` of the ply it belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ply: Option<u64>,
    /// Where it is; absent when the file gives no place.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub places: Vec<LayupPlace>,
    /// The documents that specify it. They are named and never opened.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub documents: Vec<LayupDocument>,
    /// What is wrong with it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<LayupFinding>,
}

/// A place a rule applies at.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct LayupPlace {
    /// Its entity id in the file.
    pub id: u64,
    /// Its name.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// Its description.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// The records of its geometry, such as `CARTESIAN_POINT`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub geometry: Vec<String>,
    /// The point it is, when its geometry is one point.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub point: Option<[f64; 3]>,
}

/// A document the file refers to.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct LayupDocument {
    /// Its number.
    pub number: String,
    /// Its name.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
}

/// A count the file states, to check a reader by.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct LayupCount {
    /// `tables`, `sequences` (layers), `plies`, `cores`, `materials`, `orientations` (different
    /// angles) or `rosettes` (different directions angles start from).
    pub what: String,
    /// How many the file says there are.
    pub stated: i64,
    /// How many were read; absent when that is not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read: Option<usize>,
}

/// One thing that is wrong.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct LayupFinding {
    /// `broken_chain`, `empty_layer`, `too_many`, `table_not_read`, `not_a_ply`, `no_material`,
    /// `material_without_name`, `no_thickness`, `no_angle`, `angle_without_reference`,
    /// `reference_not_of_table`, `not_read`, `ambiguous`, `count_differs`, `no_place`, `not_tied`,
    /// `mirrored_part` or `scaled_part`.
    pub kind: String,
    /// One sentence on it.
    pub detail: String,
}
