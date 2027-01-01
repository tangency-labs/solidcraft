//! Contracts and replies for the GD&T commands in `cmd/drawing_gdt.rs` (#26059): feature control
//! frames and datum features on a drawing's views, and the drawing's ISO or ASME choice.

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use solidcraft_geom::gdt::{Characteristic, CommonDatum, DatumReference, MaterialModifier, Standard};

use super::drawing_dimension::{ArrowResult, DimensionIdParam, EdgeParam, FaceParam};
use super::drawing_view::ViewIdParam;

/// A drawing object's id, of one kind, named by `what` in errors and the schema.
macro_rules! object_id {
    ($name:ident, $schema:literal, $what:literal) => {
        #[derive(Clone, Copy, Debug, PartialEq)]
        pub struct $name(pub u64);

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                match Value::deserialize(d)? {
                    Value::String(s) => solidcraft_doc::ids::decode(&s).map($name).ok_or_else(|| D::Error::custom(concat!("must be a ", $what, " id"))),
                    _ => Err(D::Error::custom(concat!("must be a ", $what, " id"))),
                }
            }
        }

        impl JsonSchema for $name {
            fn schema_name() -> Cow<'static, str> {
                $schema.into()
            }
            fn json_schema(_: &mut SchemaGenerator) -> Schema {
                json_schema!({"description": concat!($what, " id, in lowercase Crockford base32"), "type": "string", "pattern": "^[0-9a-hjkmnp-tv-z]{13}$"})
            }
        }
    };
}

object_id!(FrameId, "DrawingFeatureFrameId", "feature control frame");
object_id!(DatumId, "DrawingDatumFeatureId", "datum feature");

/// The characteristic words, as the saved record writes them.
pub const CHARACTERISTICS: &[&str] = &[
    "straightness",
    "flatness",
    "roundness",
    "cylindricity",
    "line_profile",
    "surface_profile",
    "parallelism",
    "perpendicularity",
    "angularity",
    "position",
    "concentricity",
    "symmetry",
    "circular_runout",
    "total_runout",
];

/// A characteristic, by its word.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CharacteristicParam(pub Characteristic);

impl<'de> Deserialize<'de> for CharacteristicParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Characteristic::deserialize(d)
            .map(CharacteristicParam)
            .map_err(|_| D::Error::custom(format!("a characteristic is one of {}", CHARACTERISTICS.join(", "))))
    }
}

impl JsonSchema for CharacteristicParam {
    fn schema_name() -> Cow<'static, str> {
        "GdtCharacteristic".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "The geometric characteristic a frame controls", "type": "string", "enum": CHARACTERISTICS})
    }
}

/// `iso` (ISO 1101:2017 with ISO 5459:2024) or `asme` (ASME Y14.5-2018).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StandardParam(pub Standard);

impl<'de> Deserialize<'de> for StandardParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match String::deserialize(d)?.as_str() {
            "iso" => Ok(StandardParam(Standard::Iso1101_2017Iso5459_2024)),
            "asme" => Ok(StandardParam(Standard::AsmeY14_5_2018)),
            _ => Err(D::Error::custom("a standard is `iso` or `asme`")),
        }
    }
}

impl JsonSchema for StandardParam {
    fn schema_name() -> Cow<'static, str> {
        "GdtStandard".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "iso: ISO 1101:2017 with ISO 5459:2024; asme: ASME Y14.5-2018", "type": "string", "enum": ["iso", "asme"]})
    }
}

/// The word a reply gives a standard.
pub fn standard_word(standard: Standard) -> &'static str {
    match standard {
        Standard::Iso1101_2017Iso5459_2024 => "iso",
        Standard::AsmeY14_5_2018 => "asme",
    }
}

/// A material modifier, or none.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MaterialParam {
    /// No modifier: the standard's default.
    None,
    /// Maximum material (Ⓜ).
    Maximum,
    /// Least material (Ⓛ).
    Least,
}

impl MaterialParam {
    pub fn modifier(self) -> Option<MaterialModifier> {
        match self {
            MaterialParam::None => None,
            MaterialParam::Maximum => Some(MaterialModifier::Maximum),
            MaterialParam::Least => Some(MaterialModifier::Least),
        }
    }
}

/// What a frame controls, or what a datum feature is: `{edge}` a model edge of the view (a face seen
/// edge-on shows as one), `{face, end}` a curved face by its outline with the leader's end on paper
/// from the view's centre, or `{dimension}` a size dimension of the same view. Runout goes on a
/// cylinder's or a circular edge's diameter dimension: it controls the surface the diameter measures.
/// For a position or concentricity frame, a rim or the wall of a whole round hole or boss controls its
/// axis: the record then shows `{"axis": {"edge": …}}` or `{"axis": {"face": {"face": …, "end": […]}}}`.
/// `drawing.gdt.choices` with `pick: surface` doesn't know a pick is such a rim or wall.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum ControlsParam {
    Edge(EdgeParam),
    Face { face: FaceParam, end: [f64; 2] },
    Dimension(DimensionIdParam),
}

/// One datum compartment: its letters and an optional modifier on the datum.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct DatumRefParam {
    pub letters: String,
    #[serde(default)]
    pub material: Option<MaterialParam>,
    /// The other datums of a common datum: `{letters: "A", common: [{letters: "B"}]}` is A-B in one
    /// compartment, at most four datums together.
    #[serde(default)]
    pub common: Vec<CommonDatumParam>,
}

/// A further datum of a common datum, with its own modifier.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct CommonDatumParam {
    pub letters: String,
    #[serde(default)]
    pub material: Option<MaterialParam>,
}

impl DatumRefParam {
    /// It as a frame saves it.
    pub(crate) fn reference(&self) -> DatumReference {
        let material = |m: Option<MaterialParam>| m.and_then(|m| m.modifier());
        DatumReference {
            identifier: self.letters.clone(),
            material: material(self.material),
            common: self.common.iter().map(|d| CommonDatum { identifier: d.letters.clone(), material: material(d.material) }).collect(),
        }
    }

    /// It as a command takes it.
    pub(crate) fn params(&self) -> serde_json::Value {
        let one = |letters: &str, material: Option<MaterialParam>| match material {
            None => serde_json::json!({"letters": letters}),
            Some(material) => serde_json::json!({"letters": letters, "material": material}),
        };
        let mut out = one(&self.letters, self.material);
        if let (false, Some(o)) = (self.common.is_empty(), out.as_object_mut()) {
            o.insert("common".into(), self.common.iter().map(|d| one(&d.letters, d.material)).collect());
        }
        out
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct FrameAddParams {
    /// An existing view id (priority), saved Browser name, printed label text, or structural label in the open drawing; text is trimmed, case-sensitive, and must identify exactly one view across all forms.
    pub view: ViewIdParam,
    pub controls: ControlsParam,
    /// The frame's lower-left corner, in millimetres of paper from the view's centre.
    pub at: [f64; 2],
    pub characteristic: CharacteristicParam,
    pub tolerance_mm: f64,
    /// Words or a mark right after the number, such as TBD: at most 24 capital letters, digits,
    /// spaces and . , - / ( ) *, starting with a letter, a bracket or *. The standard's checks don't read it.
    #[serde(default)]
    pub tolerance_text: Option<String>,
    /// A diameter (⌀) zone.
    #[serde(default)]
    pub diameter: bool,
    #[serde(default)]
    pub material: Option<MaterialParam>,
    /// A projected tolerance zone's height (Ⓟ), ASME position only.
    #[serde(default)]
    pub projected_height_mm: Option<f64>,
    /// Primary, secondary and tertiary, as many as it has.
    #[serde(default)]
    pub datums: Vec<DatumRefParam>,
    /// Check and answer without adding.
    #[serde(default)]
    pub dry_run: bool,
}

/// A frame's changes: each given field replaces the frame's.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct FrameSet {
    pub controls: Option<ControlsParam>,
    pub at: Option<[f64; 2]>,
    pub characteristic: Option<CharacteristicParam>,
    pub tolerance_mm: Option<f64>,
    /// Words or a mark right after the number, or "" to take them away.
    pub tolerance_text: Option<String>,
    pub diameter: Option<bool>,
    pub material: Option<MaterialParam>,
    /// A height, or 0 to take the projected zone away.
    pub projected_height_mm: Option<f64>,
    pub datums: Option<Vec<DatumRefParam>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct FrameEditParams {
    pub frame: FrameId,
    pub set: FrameSet,
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct FrameParams {
    pub frame: FrameId,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct DatumAddParams {
    /// An existing view id (priority), saved Browser name, printed label text, or structural label in the open drawing; text is trimmed, case-sensitive, and must identify exactly one view across all forms.
    pub view: ViewIdParam,
    pub controls: ControlsParam,
    /// The middle of the box's lower side, in millimetres of paper from the view's centre.
    pub at: [f64; 2],
    /// One or two capitals without I, O and Q; default: the next free letter.
    #[serde(default)]
    pub letters: Option<String>,
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct DatumSet {
    pub controls: Option<ControlsParam>,
    pub at: Option<[f64; 2]>,
    pub letters: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct DatumEditParams {
    pub datum: DatumId,
    pub set: DatumSet,
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct DatumParams {
    pub datum: DatumId,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct StandardParams {
    pub standard: StandardParam,
}

/// What a pick of `controls` (or frame `frame`'s) may take, for `characteristic`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct ChoicesParams {
    /// `surface` (an edge or a face), `diameter` (a cylinder's or a circular edge's diameter
    /// dimension) or `size` (any other size dimension).
    pub pick: PickKind,
    pub characteristic: CharacteristicParam,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PickKind {
    Surface,
    Size,
    Diameter,
}

/// One choice and why it is closed, when it is.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ChoiceResult {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why_not: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ChoicesResult {
    pub standard: String,
    pub characteristics: Vec<ChoiceResult>,
    /// diameter, maximum/least material, projected and datums, each with why it is closed.
    pub options: Vec<ChoiceResult>,
    pub needs_datum: bool,
    /// The datum letters on the drawing, by id.
    pub letters: Vec<String>,
    /// The letter a new datum feature gets.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_letter: Option<String>,
}

/// Where a frame's or datum feature's parts sit on its sheet, in paper millimetres from the sheet's
/// lower-left corner (the frame of `drawing.scene`), as the sheet draws them.
#[derive(Debug, Serialize, JsonSchema)]
pub struct GdtLayoutResult {
    /// Its box along the middle of its lines, its corners in the order of a note's: start and end along its foot, then
    /// end and start along its top.
    pub text_box: [[f64; 2]; 4],
    /// Its leader, when it has one: from what it marks to its box, before the arrowhead or the
    /// triangle takes its part of the line.
    pub leaders: Vec<Vec<[f64; 2]>>,
    /// The leader's arrowhead, for a frame.
    pub arrows: Vec<ArrowResult>,
    /// A datum feature's filled triangle, when it has one: one end of its base on what it marks, its
    /// apex, the other end.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub triangle: Option<[[f64; 2]; 3]>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct FrameResult {
    pub frame: String,
    pub view: String,
    pub record: Value,
    pub standard: String,
    /// `⌖ | ⌀0.1Ⓜ | A | B`, when its grammar stands.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Its reference's status: ok, lost, ambiguous, suppressed or failed; unmeasurable for an
    /// axis whose hole or boss is no longer whole.
    pub status: String,
    /// Why it needs attention, each in a sentence: its reference, a datum letter no datum feature
    /// has, or a grammar its standard or pick refuses.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attention: Vec<String>,
    /// Where it sits on its sheet now, the model read as it is now; none when it isn't drawn.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout: Option<GdtLayoutResult>,
    /// Why it has no layout.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout_why: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dry_run: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct DatumResult {
    pub datum: String,
    pub view: String,
    pub record: Value,
    pub letters: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attention: Vec<String>,
    /// The frames that name its letters.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub frames: Vec<String>,
    /// Where it sits on its sheet now, the model read as it is now; none when it isn't drawn.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout: Option<GdtLayoutResult>,
    /// Why it has no layout, or no triangle on the dimension it is on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout_why: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dry_run: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ChangeResult {
    /// The frame or datum feature changed or removed.
    pub id: String,
    pub changed: Vec<String>,
    /// Frames that now need attention because of the change: a datum letter they name is gone, or
    /// the standard refuses their grammar.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub needs_attention: Vec<String>,
    /// After an edit, where the frame or datum feature sits on its sheet, as inspecting it answers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout: Option<GdtLayoutResult>,
    /// Why it has no layout, or no triangle on the dimension it is on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout_why: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dry_run: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct StandardResult {
    pub standard: String,
    pub changed: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub needs_attention: Vec<String>,
}
