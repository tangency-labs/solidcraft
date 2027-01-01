//! Contracts and replies for the general tolerance of a component (`cmd/annotation_general.rs`,
//! #36553).

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Deserializer, Serialize, de::Error as _};
use serde_json::Value;
use solidcraft_doc::annotations::general::{Covers, Edition};

use super::annotation::ReferenceResult;
use super::annotation_query::{ToleranceResult, Unit};
use super::drawing_dimension::FaceParam;
use super::drawing_gdt::DatumRefParam;

/// A field that is given, `null` as well: `null` takes away what the record has.
fn some<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

fn editions_schema(_: &mut SchemaGenerator) -> Schema {
    let words: Vec<Value> = Edition::ALL.iter().filter_map(|e| serde_json::to_value(e).ok()).chain([Value::Null]).collect();
    json_schema!({"description": "The standard it is given by, with its date, or null for none", "enum": words})
}

/// What a table applies to.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(transparent)]
pub struct CoversParam(pub Covers);

impl JsonSchema for CoversParam {
    fn schema_name() -> Cow<'static, str> {
        "GeneralToleranceCovers".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "sizes: of one feature, as a diameter or the width between two opposite faces. distances: any other length, as between two holes. angles.",
            "type": "string", "enum": ["sizes", "distances", "angles"]
        })
    }
}

/// The table for dimensions, its lengths and deviations in `unit`.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct TableParam {
    /// A length unit (default: the design's).
    #[serde(default)]
    pub unit: Option<String>,
    /// Going up, each from the end of the one before.
    pub ranges: Vec<RangeParam>,
    /// The ± an angle takes, in degrees.
    #[serde(default)]
    pub angle_deg: Option<f64>,
}

/// A length up to and including `up_to` takes ± `deviation`.
#[derive(Clone, Copy, Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct RangeParam {
    /// None: every length above the range before. Only the last range can have none.
    #[serde(default)]
    pub up_to: Option<f64>,
    pub deviation: f64,
}

/// Faces, as [`FaceParam`] reads each, with every way to give one written out.
fn faces_schema(_: &mut SchemaGenerator) -> Schema {
    let point = serde_json::json!({"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3});
    json_schema!({
        "description": "The faces it isn't for, each a point on it [x, y, z] in the design's frame, or {point} or {body, index} (its index among the body's faces as the model lists them), with path?: the ids of the occurrences its body is placed through, from the top. One on the list already can be given as {body, name}, by the names the design has it with: it stays as it is, also while the model doesn't have it.",
        "type": "array",
        "items": {"anyOf": [point, {"type": "object", "additionalProperties": false, "properties": {
            "point": point,
            "body": {"type": "string"},
            "index": {"type": "integer", "minimum": 0},
            "name": {"type": "string"},
            "path": {"type": "array", "items": {"type": "integer", "minimum": 0}}
        }}]}
    })
}

/// A face the surface profile isn't for, as the command takes one.
#[derive(Clone, Debug)]
pub enum ExceptParam {
    Picked(FaceParam),
    /// One on the list already, by the names it is saved with: it stays as it is, also while the model doesn't
    /// have it.
    Listed {
        body: String,
        name: String,
    },
}

impl<'de> Deserialize<'de> for ExceptParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Listed {
            body: String,
            name: String,
        }
        let given = Value::deserialize(d)?;
        if given.get("name").is_some() {
            let Listed { body, name } = serde_json::from_value(given).map_err(D::Error::custom)?;
            return Ok(ExceptParam::Listed { body, name });
        }
        serde_json::from_value(given).map(ExceptParam::Picked).map_err(D::Error::custom)
    }
}

/// The surface profile for faces without one of their own.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct SurfaceParam {
    pub tolerance_mm: f64,
    /// Primary, secondary and tertiary, as many as it has: letters of datum features of the component.
    #[serde(default)]
    pub datums: Vec<DatumRefParam>,
    /// The faces it isn't for.
    #[serde(default)]
    #[schemars(schema_with = "faces_schema")]
    pub except: Vec<ExceptParam>,
}

/// What `annotation.general.set` takes: what is given changes, `null` takes it away, what is left out
/// stays as it is.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct GeneralSetParams {
    /// The component it is for (default 0, the design's root).
    #[serde(default)]
    pub component: u64,
    #[serde(default, deserialize_with = "some")]
    #[schemars(schema_with = "editions_schema")]
    pub standard: Option<Option<Edition>>,
    #[serde(default, deserialize_with = "some")]
    pub sizes: Option<Option<TableParam>>,
    /// In place of `sizes`: a CSV file with the header `up_to_mm,deviation_mm` (or another length unit),
    /// a row for each range, the last one's end left empty for no end, and a row `angle_deg,1` for angles.
    #[serde(default)]
    pub path: Option<String>,
    /// What the table applies to. A new one's default: sizes, and angles when it has a value for them.
    #[serde(default)]
    pub applies_to: Option<Vec<CoversParam>>,
    #[serde(default, deserialize_with = "some")]
    pub surface: Option<Option<SurfaceParam>>,
    /// One line for people to read. It gives no values: "ISO 2768-mK" is a text.
    #[serde(default, deserialize_with = "some")]
    pub text: Option<Option<String>>,
    /// Check and answer without changing anything.
    #[serde(default)]
    pub dry_run: bool,
}

/// What `annotation.general.clear` takes.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct GeneralClearParams {
    #[serde(default)]
    pub component: u64,
    #[serde(default)]
    pub dry_run: bool,
}

/// What `annotation.general.inspect` takes.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct GeneralInspectParams {
    #[serde(default)]
    pub component: u64,
}

/// Which tolerance holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// Its own.
    Own,
    /// The component's general tolerance.
    General,
    /// None: a dimension that is theoretically exact.
    Exact,
    /// None: an auxiliary dimension.
    Auxiliary,
    /// None: a face the general tolerance leaves out.
    LeftOut,
    /// None, though it needs one.
    None,
    /// It can't be told.
    Unchecked,
}

/// Why that one, as a word that stays the same. `why` says it as a sentence.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    /// It has its own.
    Own,
    Exact,
    Auxiliary,
    /// The length is in a range of the table.
    Range,
    /// The table's value for angles.
    Angle,
    /// The general surface profile holds for it.
    Surface,
    /// A surface profile is on an edge of the face, and nothing says which of the edge's two faces it is for.
    OnEdge,
    /// The general tolerance names this face as left out.
    LeftOut,
    /// The component has no general tolerance.
    NoGeneral,
    /// The general tolerance has no table for dimensions.
    NoTable,
    /// The general tolerance has no surface profile.
    NoSurface,
    /// The table isn't for this kind of dimension.
    NotChosen,
    /// No range of the table takes in the length.
    NoRange,
    /// The length is outside the scope of the standard the general tolerance names.
    OutsideStandard,
    /// What it measures isn't found, so its length isn't known.
    NotMeasured,
    /// The table is for sizes or for distances, and the model doesn't tell which of them this is.
    SizeOrDistance,
}

/// Which tolerance holds for a dimension now, worked out when asked for and never saved.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct EffectiveTolerance {
    pub from: Source,
    /// Where it is given: `general/31`, or the dimension's own id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub reason: Reason,
    /// `sizes`, `distances` or `angles`: what the dimension counts as. None where the model doesn't tell.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "CoversParam")]
    pub counts_as: Option<Covers>,
    /// The ± the general tolerance gives, in `unit`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deviation: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upper: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lower: Option<f64>,
    pub unit: Unit,
    pub why: String,
    /// Another tolerance that says something else about the same feature.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub conflicts: Vec<String>,
    /// What the standard it names may say and nobody has checked here.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unchecked: Vec<String>,
}

/// What the general tolerance requires of one face, or, with no face asked about, of the component.
#[derive(Debug, Serialize, JsonSchema)]
pub struct GeneralRequirement {
    /// `general/31`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub component: u64,
    /// The face.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on: Option<ReferenceResult>,
    /// `own`, `general`, `left_out` or `none`.
    pub from: Source,
    pub reason: Reason,
    pub why: String,
    /// The general surface profile, where it holds.
    #[serde(flatten)]
    pub tolerance: Option<ToleranceResult>,
    /// The surface profiles of its own that hold in its place.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub replaced_by: Vec<String>,
    /// Other tolerances on the face. They hold as well: only a surface profile replaces the general one.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub beside: Vec<String>,
    /// Surface profiles that an assembly gives one placement of the face. They hold for that placement, and don't
    /// replace the general one, which is the part's.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub on_one_placement: Vec<String>,
    /// With no face asked about: how many faces it holds for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub faces: Option<usize>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub conflicts: Vec<String>,
    /// What is wrong with the general tolerance itself, such as a datum it names that is missing.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub attention: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unchecked: Vec<String>,
}

/// The faces something is about: how many, and the first of them.
#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct FacesResult {
    pub count: usize,
    /// At most 20 of them, by the names `model.faces` gives.
    pub first: Vec<ReferenceResult>,
}

/// One dimension of the component, by its id, with what holds for it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DimensionTolerance {
    /// `dimension/4/k1`: the annotation plane or the sketch, then the dimension.
    pub id: String,
    /// As the window writes it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    pub effective: EffectiveTolerance,
}

/// The dimensions a change moves: how many, and the first of them, as they are after it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MovedResult {
    pub count: usize,
    /// At most 100 of them.
    pub first: Vec<DimensionTolerance>,
}

/// How many dimensions take their tolerance from where.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, JsonSchema)]
pub struct CoveredCount {
    /// From the general tolerance.
    pub general: usize,
    /// From their own.
    pub own: usize,
    /// Exact and auxiliary ones, which take none.
    pub needs_none: usize,
    /// None, though they need one.
    pub none: usize,
    pub unchecked: usize,
}

/// A component's general tolerance, as inspect gives it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct GeneralResult {
    pub component: u64,
    /// None: the component has no general tolerance.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// The record as saved: ends in the table's unit, deviations in mm, angles in radians.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub record: Option<Value>,
    /// The record in one line.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    pub dimensions: Vec<DimensionTolerance>,
    pub covered: CoveredCount,
    /// The faces the general surface profile holds for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub faces: Option<FacesResult>,
    /// What is wrong with it: a datum it names is missing, its standard refuses it, a face it leaves out
    /// is gone.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub attention: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unchecked: Vec<String>,
}

/// What `annotation.general.set` and `.clear` did, or would do.
#[derive(Debug, Serialize, JsonSchema)]
pub struct GeneralChange {
    pub component: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// `standard`, `sizes`, `applies_to`, `surface`, `text`, or `removed`.
    pub changed: Vec<String>,
    /// The record in one line, none once it is removed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// How many dimensions take their tolerance from where, after the change.
    pub covered: CoveredCount,
    /// The dimensions that take one from it only after the change.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gains: Option<MovedResult>,
    /// The dimensions that took one from it before, and after the change take none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub loses: Option<MovedResult>,
    /// How many faces its surface profile holds for, after the change.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub faces: Option<usize>,
    /// What the change had to alter besides what was asked, such as distances a standard doesn't cover.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub attention: Vec<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub dry_run: bool,
}

/// That a component has a general tolerance, for a list.
#[derive(Debug, Serialize, JsonSchema)]
pub struct GeneralSummary {
    /// `general/31`.
    pub id: String,
    pub component: u64,
    /// The record in one line.
    pub text: String,
}
