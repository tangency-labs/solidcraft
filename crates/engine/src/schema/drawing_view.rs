//! Contracts and result types for the commands in `cmd/drawing_view.rs`.
//!
//! The view's own settings are `solidcraft_doc::drawing_view::ViewSettings`, which a saved view
//! (W12) keeps too. The contract lists the same fields, each read by that type's own reader, and
//! `the_contract_lists_the_view_settings` keeps the two lists the same. A saved view's own
//! settings (`ViewOverrides`) are read and changed through `drawing.view.inspect` and
//! `drawing.view.edit`, each setting with where its value comes from.

use std::borrow::Cow;

use cad_values::Seg2;
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use solidcraft_doc::drawing::cutting_line::{ArrowSide, CuttingLine, SectionKind};
use solidcraft_doc::drawing::fold::Axonometry;
use solidcraft_doc::drawing::view::{Beside, CutOnly, DetailBoundary, Diagonal, QuarterTurn, ViewPlace};
use solidcraft_doc::drawing_view::{HiddenBody, MAX_JOINT_VALUES, MAX_POSE_JOINTS, Shows, TangentEdges, ViewDirection, ViewSettings};
use solidcraft_geom::drawing_sheet::{Orientation, PaperSize, SheetSize};
use solidcraft_geom::drawing_view::{NamedView, ProjectedSide, Scale};
use solidcraft_geom::paper::annotate::EndStyle;
use solidcraft_geom::paper::line::LineGroup;
use solidcraft_geom::paper::{MAX_DASH_MM, ObjectKind};
use solidcraft_geom::section::CurveAccuracy;
use solidcraft_render::VisualStyle;

use crate::drawing_view::{CHORD_MM, CHORD_RANGE, Stats};

use super::Point2;
use super::drawing_dimension::{EdgeParam, FaceParam};
use super::types::Point3;

/// The lowest and highest picture resolution a sheet takes, in dots per inch.
pub const DPI_RANGE: std::ops::RangeInclusive<f64> = 25.0..=2400.0;

/// What `drawing.view.snapshot` takes: the view's settings, the page it fits on, and where its
/// centre goes.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct SnapshotParams {
    pub view: ViewParam,
    #[serde(deserialize_with = "super::present")]
    #[schemars(with = "ScaleParam")]
    pub scale: Option<ScaleParam>,
    pub visual_style: StyleParam,
    pub reference_style: StyleParam,
    /// Whether reference parts hide the model's lines behind them (false when not given).
    pub reference_hides_model: bool,
    /// How far the view's boundary grows from the model's box towards the box that also holds its
    /// reference parts, each side on its own: 0 to 100 (0 when not given).
    #[schemars(range(min = 0.0, max = 100.0))]
    pub reference_shown_percent: f64,
    pub tangent_edges: TangentEdgesParam,
    pub sheet: SheetParam,
    /// Where the view's centre goes on the sheet, in paper millimetres from its lower-left
    /// corner (the sheet's centre when not given).
    #[serde(deserialize_with = "super::present")]
    #[schemars(with = "Point2")]
    pub position_mm: Option<Point2>,
    pub chord_mm: ChordParam,
    /// The accuracy the lines must certify, in paper millimetres: a check, never a setting. When
    /// not given, the reply says what they achieved.
    #[serde(deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "f64")]
    pub max_error_mm: Option<f64>,
    /// Whether the reply carries the view's lines as a paper scene of the sheet (`scene`), the
    /// strokes the sheet writers draw (false when not given).
    pub scene: bool,
    /// The occurrence subtrees the view draws (every body the design places when not given).
    #[serde(deserialize_with = "super::present")]
    #[schemars(with = "SourceParam")]
    pub source: Option<SourceParam>,
    /// Occurrence paths left out of this view, with everything under them (none when not given).
    pub hide: Vec<Vec<u64>>,
    /// Bodies of its parts left out of this view, each on its own (none when not given).
    pub hide_bodies: Vec<HiddenBodyParam>,
    /// Which bodies it draws: `all` (the default), or `design`, only those the design shows.
    pub shows: ShowsParam,
    /// Values to read on the view, as it shows them, with their labels: at most 100.
    pub measure: Vec<MeasureParam>,
    /// The length unit of the labels, `mm`, `cm`, `m`, `in` or `ft` (the design's when not given).
    #[serde(deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub units: Option<String>,
    /// The decimals of the labels, 0 to 6 (2 when not given).
    #[serde(deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "u8", range(min = 0, max = 6))]
    pub decimals: Option<u8>,
}

/// A value to read on a view, from model points in the design's frame.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum MeasureParam {
    /// How far apart two points are along the view's x or y.
    Linear { along: AlongParam, from: Point3, to: Point3 },
    /// How far apart two points are as the view shows them.
    Aligned { from: Point3, to: Point3 },
    /// The angle of the line `edge` runs, from its first point, as the view shows it.
    Angle { edge: [Point3; 2], from: AngleFromParam },
    /// A circle's or an arc's radius: the view must see it face on.
    Radius { edge: EdgeParam },
}

/// Which way a linear measurement reads.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AlongParam {
    X,
    Y,
}

/// The line an angle is read from: the view's own, or a line through two model points.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum AngleFromParam {
    View(ViewLineParam),
    Line([Point3; 2]),
}

/// One of the view's own lines.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ViewLineParam {
    Horizontal,
    Vertical,
}

/// What a view draws: occurrence paths from the design's root, each the subtree it places, with
/// `[]` for the design's own bodies.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct SourceParam {
    pub occurrences: Vec<Vec<u64>>,
}

/// One body of a part a view leaves out (#22107): the occurrences that place it, from the design's root
/// (`[]`, the default, for the design's own bodies), and its definition's body name, as
/// `drawing.view.inspect` lists the bodies a view draws.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct HiddenBodyParam {
    #[serde(default)]
    pub path: Vec<u64>,
    pub body: String,
}

impl From<&HiddenBodyParam> for HiddenBody {
    fn from(b: &HiddenBodyParam) -> HiddenBody {
        HiddenBody { path: b.path.clone(), body: b.body.clone() }
    }
}

impl From<&HiddenBody> for HiddenBodyParam {
    fn from(b: &HiddenBody) -> HiddenBodyParam {
        HiddenBodyParam { path: b.path.clone(), body: b.body.clone() }
    }
}

impl SnapshotParams {
    /// The view's settings, looking along `view`: what its `view` names in the design.
    pub fn settings(&self, view: ViewDirection) -> ViewSettings {
        ViewSettings {
            view,
            scale: self.scale.map(|s| s.0),
            visual_style: self.visual_style.0,
            reference_style: self.reference_style.0,
            reference_hides_model: self.reference_hides_model,
            reference_shown_percent: self.reference_shown_percent,
            tangent_edges: self.tangent_edges.0,
        }
    }
}

// Each parameter type below reads as the type it wraps, so the contract accepts exactly what the
// view's settings do; it is there for its schema.

/// Which way the view looks: a direction of its own, or the one a named view of the design has.
#[derive(Clone, Debug, PartialEq)]
pub enum ViewParam {
    Toward(ViewDirection),
    /// The name of one of the design's named views, as `view.save` keeps them.
    Saved(String),
}

impl Default for ViewParam {
    fn default() -> Self {
        ViewParam::Toward(ViewDirection::default())
    }
}

impl<'de> Deserialize<'de> for ViewParam {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<ViewParam, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Saved {
            saved: String,
        }
        let value = Value::deserialize(d)?;
        if let Ok(Saved { saved }) = Saved::deserialize(&value) {
            return Ok(ViewParam::Saved(saved));
        }
        let direction = ViewDirection::deserialize(value).map_err(|e| serde::de::Error::custom(format!("{e}, or {{saved: a named view's name}}")))?;
        Ok(ViewParam::Toward(direction))
    }
}

impl JsonSchema for ViewParam {
    fn schema_name() -> Cow<'static, str> {
        "DrawingView".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        let names: Vec<Value> = NamedView::ALL.iter().filter_map(|v| serde_json::to_value(v).ok()).chain([json!("iso")]).collect();
        let vector = json!({"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3});
        json_schema!({
            "description": "Which way the view looks: a named view (front when not given; iso is iso_front_right), or {direction, up, origin?}: the line of sight, the way up the paper (not along the direction) and the point the view's plane passes through (the world origin when not given); or {saved}: the way the design's named view of that name looks now, without its zoom or perspective.",
            "anyOf": [
                {"type": "string", "enum": names},
                {"type": "object", "properties": {"direction": vector, "up": vector, "origin": vector}, "required": ["direction", "up"], "additionalProperties": false},
                {"type": "object", "properties": {"saved": {"type": "string"}}, "required": ["saved"], "additionalProperties": false}
            ]
        })
    }
}

/// A drawing scale, paper:model.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(transparent)]
pub struct ScaleParam(pub Scale);

impl JsonSchema for ScaleParam {
    fn schema_name() -> Cow<'static, str> {
        "DrawingScale".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        let ws = super::types::whitespace_class();
        json_schema!({
            "description": "The scale as paper:model text, such as \"1:2\" or \"5:1\", from 1:100000 to 1000:1; spaces round each number are ignored. When not given, the largest preset scale at which the view keeps the room two rows of dimensions take to the sheet's drawing border and title block.",
            "type": "string",
            "pattern": format!("^[{ws}]*[0-9]+(\\.[0-9]+)?[{ws}]*:[{ws}]*[0-9]+(\\.[0-9]+)?[{ws}]*$")
        })
    }
}

/// How the model draws.
#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(transparent)]
pub struct StyleParam(pub VisualStyle);

impl JsonSchema for StyleParam {
    fn schema_name() -> Cow<'static, str> {
        "VisualStyle".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        let names: Vec<Value> = VisualStyle::ALL.iter().filter_map(|s| serde_json::to_value(s).ok()).collect();
        json_schema!({
            "description": "How the model draws: visible (the default), visible_hidden, shaded, shaded_visible, shaded_visible_hidden or unlit_visible (assigned colours without lighting, with visible edges).",
            "type": "string",
            "enum": names
        })
    }
}

/// Tangent edges hidden or shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(transparent)]
pub struct TangentEdgesParam(pub TangentEdges);

impl JsonSchema for TangentEdgesParam {
    fn schema_name() -> Cow<'static, str> {
        "TangentEdges".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "Edges where faces meet smoothly: hide (the default) or show.", "type": "string", "enum": ["hide", "show"]})
    }
}

/// Which bodies a view draws (#22107).
#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(transparent)]
pub struct ShowsParam(pub Shows);

impl JsonSchema for ShowsParam {
    fn schema_name() -> Cow<'static, str> {
        "Shows".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "Which bodies the view draws: all (the default, whatever the browser shows) or design (only those the design shows: the browser's eyes on bodies, placements, folders and groups).",
            "type": "string",
            "enum": ["all", "design"]
        })
    }
}

/// An ISO 128 line group, by its wide line. Every command that takes one refuses anything else in
/// these words, after the key.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineGroupParam(pub LineGroup);

impl<'de> Deserialize<'de> for LineGroupParam {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        serde_json::from_value(Value::deserialize(d)?).map(LineGroupParam).map_err(|_| {
            let (last, rest) = LineGroup::NAMES.split_last().map_or(("", &[][..]), |(last, rest)| (*last, rest));
            serde::de::Error::custom(format!("must be one of {} or {last}", rest.join(", ")))
        })
    }
}

impl JsonSchema for LineGroupParam {
    fn schema_name() -> Cow<'static, str> {
        "LineGroup".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "An ISO 128 line group, by its wide line in millimetres.", "type": "string", "enum": LineGroup::NAMES})
    }
}

/// How dimension lines and leaders end, by name. Every command that takes one refuses anything
/// else in these words, after the key.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EndStyleParam(pub EndStyle);

impl<'de> Deserialize<'de> for EndStyleParam {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        serde_json::from_value(Value::deserialize(d)?).map(EndStyleParam).map_err(|_| {
            let (last, rest) = EndStyle::NAMES.split_last().map_or(("", &[][..]), |(last, rest)| (*last, rest));
            serde::de::Error::custom(format!("must be one of {} or {last}", rest.join(", ")))
        })
    }
}

impl JsonSchema for EndStyleParam {
    fn schema_name() -> Cow<'static, str> {
        "EndStyle".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "How dimension lines and leaders end: a filled, closed or open arrowhead, an oblique stroke, a dot, an open circle or none.",
            "type": "string",
            "enum": EndStyle::NAMES
        })
    }
}

/// Which state of the assembly a view draws (#13048), as given: `"assembled"`, or one of the
/// design's exploded views by its name or id.
#[derive(Clone, Debug, PartialEq)]
pub enum ExplodedParam {
    Assembled,
    Id(u64),
    Name(String),
}

/// A view's choice of something in the design, as given: `keyword` in any case, or the thing by its
/// id (a whole number) or its name (text). Anything else is refused with one `message`, rather than
/// serde's "did not match any variant".
enum Named {
    Keyword,
    Id(u64),
    Name(String),
}

fn named<'de, D: serde::Deserializer<'de>>(d: D, keyword: &str, message: &str) -> Result<Named, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Either {
        Id(u64),
        Name(String),
    }
    Ok(match Either::deserialize(d).map_err(|_| serde::de::Error::custom(message))? {
        Either::Id(id) => Named::Id(id),
        Either::Name(name) if name.eq_ignore_ascii_case(keyword) => Named::Keyword,
        Either::Name(name) => Named::Name(name),
    })
}

impl<'de> Deserialize<'de> for ExplodedParam {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<ExplodedParam, D::Error> {
        let message = "exploded is \"assembled\", or an exploded view of the design by its name or id";
        Ok(match named(d, "assembled", message)? {
            Named::Keyword => ExplodedParam::Assembled,
            Named::Id(id) => ExplodedParam::Id(id),
            Named::Name(name) => ExplodedParam::Name(name),
        })
    }
}

impl JsonSchema for ExplodedParam {
    fn schema_name() -> Cow<'static, str> {
        "ViewExploded".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "Which state of the assembly the view draws: \"assembled\" (as the design places its parts), or one of the design's exploded views by its name or id. \"assembled\" in any case is the assembly: choose an exploded view of that name by its id. The design never changes.",
            "oneOf": [{"type": "string"}, {"type": "integer", "minimum": 0}]
        })
    }
}

/// Which configuration of the design a view draws (#13048), as given: `"active"`, or a row of the
/// design's configuration table by its id (a whole number) or its name (text).
#[derive(Clone, Debug, PartialEq)]
pub enum ConfigurationParam {
    Active,
    Id(u64),
    Name(String),
}

impl<'de> Deserialize<'de> for ConfigurationParam {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<ConfigurationParam, D::Error> {
        let message = "configuration is \"active\", or a row of the design's configuration table by its name or id";
        Ok(match named(d, "active", message)? {
            Named::Keyword => ConfigurationParam::Active,
            Named::Id(id) => ConfigurationParam::Id(id),
            Named::Name(name) => ConfigurationParam::Name(name),
        })
    }
}

impl JsonSchema for ConfigurationParam {
    fn schema_name() -> Cow<'static, str> {
        "ViewConfiguration".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "Which configuration of the design the view draws: \"active\" (the design's active configuration, as the design is now), or a row of its configuration table by its id (a number, as config.table lists it) or its name (text). \"active\" in any case is the active configuration: choose a row of that name by its id. The view saves the row's id, so a rename keeps it. The design never changes.",
            "oneOf": [{"type": "string"}, {"type": "integer", "minimum": 0}]
        })
    }
}

/// The position of its assembly a view draws (#13048), as given: `"designed"`, some of the design's
/// joints at values of their own, or a step of one of its motion studies.
#[derive(Clone, Debug, PartialEq)]
pub enum PoseParam {
    Designed,
    Joints(Vec<JointPoseParam>),
    Study(StudyPoseParam),
}

/// One joint of a position, as given: the joint by its id or name, and its values as `joint.drive` takes
/// them (degrees and millimetres, numbers or expressions).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JointPoseParam {
    pub joint: Value,
    pub values: Vec<Value>,
}

/// A step of a motion study, as given: the study by its id or name, as `motion.play` finds it, and a
/// whole step of its timeline.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StudyPoseParam {
    pub study: Value,
    pub step: Value,
}

impl<'de> Deserialize<'de> for PoseParam {
    /// One message for anything that is neither, rather than serde's "did not match any variant".
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<PoseParam, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Either {
            Name(String),
            Joints(Vec<JointPoseParam>),
            Study(StudyPoseParam),
        }
        let message = "pose is \"designed\", a list of joints, each {\"joint\": its id or name, \"values\": [...]}, \
                       or a motion study's step, {\"study\": its id or name, \"step\": n}";
        match Either::deserialize(d).map_err(|_| serde::de::Error::custom(message))? {
            Either::Name(name) if name.eq_ignore_ascii_case("designed") => Ok(PoseParam::Designed),
            Either::Name(_) => Err(serde::de::Error::custom(message)),
            Either::Joints(joints) => Ok(PoseParam::Joints(joints)),
            Either::Study(study) => Ok(PoseParam::Study(study)),
        }
    }
}

impl JsonSchema for PoseParam {
    fn schema_name() -> Cow<'static, str> {
        "ViewPose".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        let joint = json!({
            "type": "object",
            "properties": {
                "joint": {"description": "The joint, by its id or name.", "oneOf": [{"type": "string"}, {"type": "integer", "minimum": 0}]},
                "values": {
                    "description": "Its values in the order `joint.drive` takes them: degrees and millimetres, numbers or expressions.",
                    "type": "array",
                    "items": {"oneOf": [{"type": "number"}, {"type": "string"}]},
                    "minItems": 1,
                    "maxItems": MAX_JOINT_VALUES
                }
            },
            "required": ["joint", "values"],
            "additionalProperties": false
        });
        let study = json!({
            "type": "object",
            "properties": {
                "study": {"description": "The motion study, by its id or name.", "oneOf": [{"type": "string"}, {"type": "integer", "minimum": 0}]},
                "step": {"description": "A whole step of its timeline, 0 to its steps.", "type": "integer", "minimum": 0}
            },
            "required": ["study", "step"],
            "additionalProperties": false
        });
        json_schema!({
            "description": "The position of its assembly the view draws: \"designed\" (as the design places its parts), some of the design's joints at values of their own, driven as `joint.drive` drives them (limits, closed loops and motion links alike), or a step of one of its motion studies, driven as `motion.play` drives it. A study step follows the study when it changes. The design never changes.",
            "oneOf": [{"type": "string", "enum": ["designed"]}, {"type": "array", "items": joint, "minItems": 1, "maxItems": MAX_POSE_JOINTS}, study]
        })
    }
}

/// The chord the lines are sampled at, in paper millimetres.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(transparent)]
pub struct ChordParam(pub f64);

impl Default for ChordParam {
    fn default() -> Self {
        ChordParam(CHORD_MM)
    }
}

impl JsonSchema for ChordParam {
    fn schema_name() -> Cow<'static, str> {
        "ViewChord".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "The chord, in paper millimetres, of the meshes a view's lines are sampled from (0.01 when not given): a sampling setting, never an accuracy promise.",
            "type": "number",
            "minimum": *CHORD_RANGE.start(),
            "maximum": *CHORD_RANGE.end()
        })
    }
}

/// The page the view fits on: its size, the way it lies and its picture resolution.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct SheetParam {
    pub size: SheetSize,
    pub orientation: Orientation,
    pub dpi: f64,
}

impl Default for SheetParam {
    fn default() -> Self {
        SheetParam { size: SheetSize::Standard(PaperSize::A3), orientation: Orientation::Landscape, dpi: 300.0 }
    }
}

impl JsonSchema for SheetParam {
    fn schema_name() -> Cow<'static, str> {
        "SnapshotSheet".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        let papers: Vec<Value> = PaperSize::ALL.iter().filter_map(|p| serde_json::to_value(p).ok()).collect();
        let sides = json!({"type": "array", "items": {"type": "number", "exclusiveMinimum": 0}, "minItems": 2, "maxItems": 2});
        let standard = json!({"type": "object", "properties": {"standard": {"type": "string", "enum": papers}}, "required": ["standard"], "additionalProperties": false});
        let custom = json!({
            "type": "object",
            "properties": {"custom": {"type": "object", "properties": {"sides_mm": sides}, "required": ["sides_mm"], "additionalProperties": false}},
            "required": ["custom"],
            "additionalProperties": false
        });
        json_schema!({
            "description": "The page the view fits and centres on (A3 landscape at 300 dpi when not given).",
            "type": "object",
            "properties": {
                "size": {"anyOf": [standard, custom]},
                "orientation": {"type": "string", "enum": ["landscape", "portrait"]},
                "dpi": {"type": "number", "minimum": *DPI_RANGE.start(), "maximum": *DPI_RANGE.end()}
            },
            "additionalProperties": false
        })
    }
}

/// A view in the open drawing, by id, saved Browser name, printed label text, or structural label.
/// Ids take priority; text is trimmed, case-sensitive, and unambiguous across all forms.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(transparent)]
pub struct ViewIdParam(pub String);

impl ViewIdParam {
    pub(crate) fn resolve(&self, s: &crate::Session, cmd: &str) -> crate::Result<u64> {
        crate::cmd::resolve_view_label(s, cmd, &self.0)
    }
}

impl JsonSchema for ViewIdParam {
    fn schema_name() -> Cow<'static, str> {
        "DrawingViewId".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "An existing view id (priority), saved Browser name, printed label text (e.g. B-B), or structural label (e.g. Section of Front) in the open drawing. Text is trimmed, case-sensitive, and must identify exactly one view across all forms.", "type": "string"})
    }
}

/// Where a saved view's centre sits on its sheet, in paper millimetres. Like the parameter types
/// above, it reads and writes as the record's own [`ViewPlace`] and is there for its schema.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PlaceParam(pub ViewPlace);

impl JsonSchema for PlaceParam {
    fn schema_name() -> Cow<'static, str> {
        "PlaceParam".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        // One object per kind of place, keyed by its name, as the record writes it.
        let kind = |key: &str, value: Value, description: &str| json!({"type": "object", "properties": {key: value}, "required": [key], "additionalProperties": false, "description": description});
        let number = json!({"type": "number", "format": "double"});
        let point = json!({"type": "array", "items": number, "minItems": 2, "maxItems": 2});
        json_schema!({
            "description": "Where a saved view's centre sits on its sheet, in paper millimetres.",
            "oneOf": [
                kind("at", point, "At this point of the sheet, from its lower-left corner."),
                kind("aligned", number, "Lined up with its parent, this far along the free axis (a projected view only).")
            ]
        })
    }
}

/// What `drawing.view.inspect` takes.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct InspectParams {
    /// An existing view id (priority), saved Browser name, printed label text, or structural label in the open drawing; text is trimmed, case-sensitive, and must identify exactly one view across all forms.
    pub view: ViewIdParam,
}

/// What `drawing.view.edit` takes: the view, and what to change.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct EditParams {
    /// An existing view id (priority), saved Browser name, printed label text, or structural label in the open drawing; text is trimmed, case-sensitive, and must identify exactly one view across all forms.
    pub view: ViewIdParam,
    pub set: ViewSet,
}

/// The settings `drawing.view.edit` changes, each only when given. For those that can follow
/// the view's parent, `null` means follow it (a base
/// or flat pattern view's scale follows its sheet's, and can't when the sheet has none; a base view's
/// line group follows its sheet's, then its drawing's).
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct ViewSet {
    #[serde(deserialize_with = "super::present")]
    pub scale: Option<Option<ScaleParam>>,
    #[serde(deserialize_with = "super::present")]
    pub visual_style: Option<Option<StyleParam>>,
    #[serde(deserialize_with = "super::present")]
    pub reference_style: Option<Option<StyleParam>>,
    #[serde(deserialize_with = "super::present")]
    pub reference_hides_model: Option<Option<bool>>,
    #[serde(deserialize_with = "super::present")]
    pub tangent_edges: Option<Option<TangentEdgesParam>>,
    /// The line group its lines and dimensions are drawn in.
    #[serde(deserialize_with = "super::present")]
    pub line_group: Option<Option<LineGroupParam>>,
    /// The occurrence subtrees it draws.
    #[serde(deserialize_with = "super::present")]
    pub source: Option<Option<SourceParam>>,
    /// Occurrence paths it leaves out, with everything under them.
    #[serde(deserialize_with = "super::present")]
    pub hide: Option<Option<Vec<Vec<u64>>>>,
    /// Bodies of its parts it leaves out, each on its own.
    #[serde(deserialize_with = "super::present")]
    pub hide_bodies: Option<Option<Vec<HiddenBodyParam>>>,
    /// Which bodies it draws: every one, or only those the design shows.
    #[serde(deserialize_with = "super::present")]
    pub shows: Option<Option<ShowsParam>>,
    /// Whether it leaves out the lines of the bodies whose edge lines the design hides
    /// (`body.edge_lines`).
    #[serde(deserialize_with = "super::present")]
    pub follow_edge_lines: Option<Option<bool>>,
    /// The state of the assembly it draws.
    #[serde(deserialize_with = "super::present")]
    pub exploded: Option<Option<ExplodedParam>>,
    /// The position of its assembly it draws.
    #[serde(deserialize_with = "super::present")]
    pub pose: Option<Option<PoseParam>>,
    /// The other positions of its assembly it draws over its own, in phantom lines.
    #[serde(deserialize_with = "super::present")]
    pub overlays: Option<Option<Vec<PoseParam>>>,
    /// The configuration of the design it draws.
    #[serde(deserialize_with = "super::present")]
    pub configuration: Option<Option<ConfigurationParam>>,
    /// Whether it draws the design's modeled threads as thread symbols.
    #[serde(deserialize_with = "super::present")]
    pub thread_symbols: Option<Option<bool>>,
    /// How far the view's boundary grows from the model's box towards the box that also holds its
    /// reference parts, each side on its own: 0 to 100.
    #[serde(deserialize_with = "super::present")]
    #[schemars(with = "f64", range(min = 0.0, max = 100.0))]
    pub reference_shown_percent: Option<f64>,
    /// How far it is turned on its sheet about its centre, in degrees anticlockwise (#13044): any angle,
    /// kept as 0 up to 360 to 0.01°; 0 turns it back. Its lines, dimensions, notes and balloons turn with
    /// it, the way it looks doesn't, and a view lined up with it, or it with its parent, is placed apart
    /// where it is.
    #[serde(deserialize_with = "super::present")]
    #[schemars(with = "f64")]
    pub rotation: Option<f64>,
    /// Resolve a current flat bend or its longest straight outer edge once, saving only rotation.
    #[serde(deserialize_with = "super::present")]
    #[schemars(with = "FlatAlignment")]
    pub align: Option<FlatAlignment>,
    /// A base view's direction.
    #[serde(deserialize_with = "super::present")]
    #[schemars(with = "ViewParam")]
    pub view: Option<ViewParam>,
    /// A section view's cutting line, as `drawing.view.section` takes it: the cut moved or reshaped.
    #[serde(deserialize_with = "super::present")]
    #[schemars(with = "CuttingLineParam")]
    pub line: Option<CuttingLineParam>,
    /// Resolve once: a full section view's cutting line turned about its middle to lie horizontal or
    /// vertical on the sheet, or moved across itself through its parent's centre, saving only `line`.
    #[serde(deserialize_with = "super::present")]
    #[schemars(with = "LineAlignment")]
    pub line_align: Option<LineAlignment>,
    /// Hatch thin faces in this section view instead of painting them solid. Not available for offset sections.
    #[serde(deserialize_with = "super::present")]
    #[schemars(with = "bool")]
    pub hatch_thin_faces: Option<bool>,
    #[serde(deserialize_with = "super::present")]
    #[schemars(with = "PlaceParam")]
    pub place: Option<PlaceParam>,
    /// A projected view's display settings (styles, reference parts, tangent edges, line group) all following
    /// its parent (true), or all its own, at the values they have now (false).
    #[serde(deserialize_with = "super::present")]
    #[schemars(with = "bool")]
    pub linked: Option<bool>,
    /// Its label's parts (a view placed apart from its projection place has one).
    #[serde(deserialize_with = "super::present")]
    #[schemars(with = "LabelSet")]
    pub label: Option<LabelSet>,
    /// A pictorial view's axonometry.
    #[serde(deserialize_with = "super::present")]
    #[schemars(with = "AxonometryParam")]
    pub axonometry: Option<AxonometryParam>,
    /// A detail view's region on its parent's plane, in model millimetres (give this or `boundary_mm`).
    #[serde(deserialize_with = "super::present")]
    #[schemars(with = "DetailBoundaryParam")]
    pub boundary: Option<DetailBoundaryParam>,
    /// A detail view's region as drawn round its parent on the sheet, in paper millimetres (give this
    /// or `boundary`).
    #[serde(deserialize_with = "super::present")]
    #[schemars(with = "DetailBoundaryParam")]
    pub boundary_mm: Option<DetailBoundaryParam>,
    /// Whether a detail view draws its region's outline round itself, thin.
    #[serde(deserialize_with = "super::present")]
    #[schemars(with = "bool")]
    pub border: Option<bool>,
    /// The sheet metal body whose flat a flat pattern view shows, by name (#37216).
    #[serde(deserialize_with = "super::present")]
    #[schemars(with = "String")]
    pub body: Option<String>,
    /// What it is called wherever the app names it (#24734): one line, printed as its label's name
    /// line when the label has none of its own; "" for the name the app gives it.
    #[serde(deserialize_with = "super::present")]
    #[schemars(with = "String")]
    pub name: Option<String>,
}

/// The parts of a view's label `drawing.view.edit` changes, each only when given (#13044).
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct LabelSet {
    /// Its letter: one to three capitals, one no other view of the drawing holds.
    #[serde(deserialize_with = "super::present")]
    #[schemars(with = "String")]
    pub letter: Option<String>,
    /// The words before its letter (`VIEW`); "" for the letter alone.
    #[serde(deserialize_with = "super::present")]
    #[schemars(with = "String")]
    pub words: Option<String>,
    /// The words before its scale (`SCALE`).
    #[serde(deserialize_with = "super::present")]
    #[schemars(with = "String")]
    pub scale_words: Option<String>,
    /// A name under its letter's line; "" for none.
    #[serde(deserialize_with = "super::present")]
    #[schemars(with = "String")]
    pub name: Option<String>,
    #[serde(deserialize_with = "super::present")]
    #[schemars(with = "bool")]
    pub show_letter: Option<bool>,
    /// A section view's only: its cutting line on its parent, arrows and letters with it.
    #[serde(deserialize_with = "super::present")]
    #[schemars(with = "bool")]
    pub show_cutting_line: Option<bool>,
    /// Its scale, shown when it isn't its sheet's.
    #[serde(deserialize_with = "super::present")]
    #[schemars(with = "bool")]
    pub show_scale: Option<bool>,
    /// Whether it is drawn at all: false takes it off the sheet, and the view keeps its letter.
    #[serde(deserialize_with = "super::present")]
    #[schemars(with = "bool")]
    pub shown: Option<bool>,
    /// Where its middle sits from the view's centre, in paper millimetres; null puts it back above the view.
    #[serde(deserialize_with = "super::present")]
    pub offset: Option<Option<[f64; 2]>>,
}

/// A view's label as inspect answers it (#13044).
#[derive(Debug, Serialize, JsonSchema)]
pub struct LabelResult {
    pub letter: String,
    /// The words before its letter as the sheet prints them: built-in words in the drawing's language.
    pub words: String,
    /// The words before its scale, printed the same way.
    pub scale_words: String,
    pub name: String,
    pub show_letter: bool,
    /// Whether its cutting line is drawn on its parent; left out for a view that isn't a section.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub show_cutting_line: Option<bool>,
    pub show_scale: bool,
    pub shown: bool,
    /// From the view's centre; none: above the view.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offset: Option<[f64; 2]>,
    /// Whether the view needs its label: it is placed apart from its projection place.
    pub needed: bool,
    /// What it reads on the sheet, a line for each part shown; null when it isn't drawn.
    pub text: Option<String>,
    /// The box round it on the sheet, when it is drawn and its text is set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub box_mm: Option<BoxResult>,
}

/// Where a setting's value comes from.
#[derive(Clone, Copy, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FromResult {
    This,
    Parent,
    /// No view of the chain sets it: the view's sheet does.
    Sheet,
    /// No view of the chain nor its sheet sets it: the drawing does.
    Drawing,
    Default,
}

/// One of a saved view's settings: its value, where it comes from (the parent's id when it is a
/// parent), and what the view sets itself (null when it follows).
#[derive(Debug, Serialize, JsonSchema)]
pub struct SettingResult<T> {
    pub value: T,
    pub from: FromResult,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    pub set: Option<T>,
}

/// A saved view's settings.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SettingsResult {
    pub scale: SettingResult<String>,
    pub visual_style: SettingResult<String>,
    pub reference_style: SettingResult<String>,
    pub reference_hides_model: SettingResult<bool>,
    pub tangent_edges: SettingResult<String>,
    /// The ISO 128 line group it is drawn in, by its wide line.
    pub line_group: SettingResult<String>,
    /// The occurrence subtrees it draws: every body when null.
    pub occurrences: SettingResult<Option<Vec<Vec<u64>>>>,
    /// Occurrence paths it leaves out, with everything under them: none when null.
    pub hide: SettingResult<Option<Vec<Vec<u64>>>>,
    /// Bodies of its parts it leaves out, each on its own: none when null.
    pub hide_bodies: SettingResult<Option<Vec<HiddenBodyParam>>>,
    /// Which bodies it draws: `all`, or `design` for only those the design shows.
    pub shows: SettingResult<String>,
    /// Whether it leaves out the lines of the bodies whose edge lines the design hides.
    pub follow_edge_lines: SettingResult<bool>,
    /// The state of the assembly it draws: `"assembled"`, or `{"view": id}` for an exploded view.
    pub exploded: SettingResult<Value>,
    /// The position of its assembly it draws: `"designed"`, `{"joints": [...]}` as saved (radians
    /// and mm), or `{"study": {"id": .., "step": ..}}`.
    pub pose: PoseResult,
    /// The other positions it draws over its own, in phantom lines: a list of positions as `pose`
    /// shows one.
    pub overlays: OverlaysResult,
    /// The configuration of the design it draws: `"active"`, or `{"row": id}` for a row of the
    /// design's configuration table.
    pub configuration: ConfigurationResult,
    /// Whether it draws the design's modeled threads as thread symbols.
    pub thread_symbols: SettingResult<bool>,
}

/// A view's configuration as inspect shows it: the setting, and what it draws.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ConfigurationResult {
    #[serde(flatten)]
    pub setting: SettingResult<Value>,
    /// The row it draws: the one it names, or for `"active"` the design's active row while the design
    /// matches it. Null when it draws none: the row is no longer in the design or can't be applied to
    /// it, or the design matches none of its rows.
    pub drawn: Option<DrawnRowResult>,
    /// The features its row, or its thread symbols, fail to build that the design builds, each as `name: error`, as
    /// `config.activate` lists them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<String>,
}

/// A row of the design's configuration table as a view draws it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DrawnRowResult {
    pub id: u64,
    pub name: String,
}

/// A view's position as inspect shows it: the setting, and for a position of its own what it draws.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PoseResult {
    #[serde(flatten)]
    pub setting: SettingResult<Value>,
    #[serde(flatten)]
    pub drawn: PositionResult,
}

/// A view's overlays as inspect shows them (#13048): the setting, and what each draws, in its order.
#[derive(Debug, Serialize, JsonSchema)]
pub struct OverlaysResult {
    #[serde(flatten)]
    pub setting: SettingResult<Value>,
    pub drawn: Vec<PositionResult>,
}

/// What a position of a view's assembly draws, for one other than the design's own placement.
#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct PositionResult {
    /// The joints it draws, at the values they take once driven (a value past a limit draws at the
    /// limit), in degrees and mm. Empty when the joints can't be driven.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drawn: Option<Vec<DrawnJointResult>>,
    /// The ids of the joints it names that the design no longer has.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skipped: Option<Vec<u64>>,
    /// The motion study step it draws, for a step of a study the design has: a saved step past the
    /// study's end draws its last.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub study: Option<StudyStepResult>,
}

/// A motion study's step as a view draws it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyStepResult {
    pub id: u64,
    pub name: String,
    pub step: u32,
}

/// One joint as a view in a position of its own draws it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DrawnJointResult {
    pub joint: u64,
    pub name: String,
    pub values: Vec<f64>,
}

/// The values a window offers for a view's settings.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ChoicesResult {
    pub visual_style: Vec<String>,
    /// The preset scales, largest first: ISO 5455's, with 1.5:1, 1:3, 1:4, 1:6 and 1:8.
    pub scale: Vec<String>,
}

/// One body a view's design places, as `drawing.view.inspect` lists it (#22107).
#[derive(Debug, Serialize, JsonSchema)]
pub struct ViewBodyResult {
    /// The occurrences that place it, from the design's root: `[]` for the design's own bodies.
    pub path: Vec<u64>,
    /// Its definition's body name.
    pub body: String,
    /// Whether the view draws it: false when its source doesn't choose it, a `hide` path covers it,
    /// or `hide_bodies` names it.
    pub drawn: bool,
}

/// What `drawing.view.inspect` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct InspectResult {
    pub view: String,
    pub sheet: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub breaks: Option<super::drawing_break::SavedBreaks>,
    /// `base`, `projected`, `section`, `pictorial`, `auxiliary` or `flat`.
    pub kind: &'static str,
    /// The design it draws: its own source, or its base view's.
    pub source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// The side of its parent a projected view sits on, or the diagonal a pictorial view sits on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub side: Option<String>,
    /// The side of its parent an auxiliary view sits on: a unit `[dx, dy]` on the parent's paper.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub toward: Option<[f64; 2]>,
    /// A pictorial view's axonometry.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub axonometry: Option<AxonometryParam>,
    /// A detail view's region on its parent's plane, in model millimetres.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub boundary: Option<DetailBoundaryResult>,
    /// Whether a detail view draws its region's outline round itself.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub border: Option<bool>,
    /// Whether thin faces are hatched, for section views that offer the choice.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hatch_thin_faces: Option<bool>,
    /// For a section view that shows only its cut faces, where it puts them: `revolved` or `removed`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cut_only: Option<CutOnlyParam>,
    /// Which way it looks, as resolved through its parents.
    pub direction: ViewResult,
    pub place: PlaceParam,
    pub settings: SettingsResult,
    /// The entries of its `hide_bodies` that name no body its design places there: a body renamed or
    /// deleted since, which the view draws again if it comes back under its old name. Left out when
    /// every entry matches.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unmatched: Vec<HiddenBodyParam>,
    /// Every body its design places, in the order the design places them, before its source, `hide` and
    /// `hide_bodies` leave any out, each by the key `hide_bodies` names it by, with whether it draws it
    /// now. Empty when the design places nothing it can read (`extents.provenance` says why).
    pub bodies: Vec<ViewBodyResult>,
    pub reference_shown_percent: f64,
    /// How far it is turned on its sheet about its centre, in degrees anticlockwise: 0 unturned.
    pub rotation: f64,
    /// Where it sits on its sheet: its extents grown by `reference_shown_percent`, at its scale,
    /// with the model's middle on its centre; a placeholder 20 mm each way when there's nothing to measure.
    pub boundary_mm: BoxResult,
    /// The extents on its plane of what it shows.
    pub extents: ExtentsResult,
    /// A projected or pictorial view's display settings: `true` when all follow its parent, `false`
    /// when none does, `"partly"` otherwise. None for a base view.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Value")]
    pub linked: Option<Value>,
    /// Its dimensions' ids, in id order.
    pub dimensions: Vec<String>,
    /// Its balloons' ids, in id order.
    pub balloons: Vec<String>,
    /// Its manual centre marks, in id order; absent when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub centre_marks: Vec<String>,
    /// Its manual centre lines, in id order; absent when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub centre_lines: Vec<String>,
    /// Its pitch circles, in id order; absent when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub centre_circles: Vec<String>,
    /// What the person named it, when they have.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Its label, when it has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<LabelResult>,
    pub choices: ChoicesResult,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `drawing.view.edit` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct EditResult {
    pub view: String,
    /// The fields the edit changed.
    pub changed: Vec<String>,
    /// The other views whose resolved settings changed with it: the views projected from it.
    pub followers: Vec<String>,
    /// It and the views lined up with it, when the edit moved it or changed its size and their
    /// boundary leaves the sheet's drawing space or lies over its title block; none is moved back in.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outside: Vec<OutsideResult>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `drawing.view.standard` takes: the sheet, and how its standard views are drawn and spaced.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct StandardParams {
    /// The sheet, by id or name.
    #[serde(deserialize_with = "super::drawing_sheet::sheet_ref")]
    pub sheet: String,
    /// Which way the main view looks (front when not given); the other two are projected from it.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ViewParam")]
    pub view: Option<ViewParam>,
    /// The scale they are all drawn at (when not given, the largest preset at which they keep `gap_mm` to the
    /// sheet's border and title block and twice it between them); saved either way.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ScaleParam")]
    pub scale: Option<ScaleParam>,
    /// The least paper gap from each view to the sheet's border and title block, 0 to 1000 mm (when not given,
    /// the room one row of dimensions takes, with the main view at most a third of the sheet's width, down to two
    /// thirds of the scale at which they fit 20 mm apart; else 20 mm between the views and none to the border); the
    /// views keep twice it between them.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "f64", range(min = 0.0, max = 1000.0))]
    pub gap_mm: Option<f64>,
    /// Whether an isometric view goes in the fourth corner (true when not given).
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub iso: Option<bool>,
}

/// What `drawing.view.standard` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StandardResult {
    /// The main view, a base view.
    pub view: String,
    /// The view above or below it, lined up with it: its top view in the drawing's projection.
    pub top: String,
    /// The view beside it, lined up with it: its right view in the drawing's projection.
    pub right: String,
    /// The isometric view, a base view of its own, when one was asked for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub iso: Option<String>,
    pub sheet: String,
    /// The scale they all draw at.
    pub scale: ScaleResult,
    /// Those whose boundary leaves the sheet's drawing space or lies over its title block, at a
    /// given scale that doesn't fit; none is moved back in.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outside: Vec<OutsideResult>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `drawing.view.move_to_sheet` takes.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct MoveParams {
    /// An existing view id (priority), saved Browser name, printed label text, or structural label in the open drawing; text is trimmed, case-sensitive, and must identify exactly one view across all forms.
    pub view: ViewIdParam,
    /// The sheet, by id or name.
    #[serde(deserialize_with = "super::drawing_sheet::sheet_ref")]
    pub sheet: String,
    /// Where its centre goes, in paper millimetres from the sheet's lower-left corner.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Point2")]
    pub position_mm: Option<Point2>,
    /// A view lined up with its parent moves only when this is true, and is then placed apart.
    #[serde(default)]
    pub break_alignment: bool,
}

/// What `drawing.view.move` takes.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct ViewMoveParams {
    /// An existing view id (priority), saved Browser name, printed label text, or structural label in the open drawing; text is trimmed, case-sensitive, and must identify exactly one view across all forms.
    pub view: ViewIdParam,
    /// Where its centre is dragged to, in paper millimetres from the sheet's lower-left corner.
    pub to_mm: Point2,
    /// A view lined up with its parent stays on its line unless this is true, and is then placed apart.
    #[serde(default)]
    pub break_alignment: bool,
}

/// What `drawing.view.move` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ViewMoveResult {
    pub view: String,
    /// Its place now.
    pub place: PlaceParam,
    /// Where its centre sits now.
    pub centre_mm: [f64; 2],
    /// The views lined up with it that went with it.
    pub followers: Vec<String>,
    /// Those of them, and it, now outside the sheet's drawing space.
    pub outside: Vec<OutsideResult>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `drawing.view.copy_to_sheet` takes.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct CopyParams {
    /// An existing view id (priority), saved Browser name, printed label text, or structural label in the open drawing; text is trimmed, case-sensitive, and must identify exactly one view across all forms.
    pub view: ViewIdParam,
    /// The sheet, by id or name.
    #[serde(deserialize_with = "super::drawing_sheet::sheet_ref")]
    pub sheet: String,
    /// Where the copy's centre goes, in paper millimetres from the sheet's lower-left corner.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Point2")]
    pub position_mm: Option<Point2>,
    /// Whether the views lined up with it are copied too, lined up with the copy. Needed when it
    /// has any.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub with_linked: Option<bool>,
}

/// What `drawing.view.base` takes: the sheet, which way the view looks, its scale and where its
/// centre goes, and each setting it sets itself (a setting left out follows the default).
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct BaseParams {
    /// The sheet, by id or name.
    #[serde(deserialize_with = "super::drawing_sheet::sheet_ref")]
    pub sheet: String,
    /// Which way it looks (front when not given).
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ViewParam")]
    pub view: Option<ViewParam>,
    /// Its scale. When not given, it follows the sheet's scale if the sheet has one; else it is the
    /// largest preset at which it keeps the room two rows of dimensions take to the sheet's drawing
    /// border and title block, or 1:1 with nothing to measure, and is saved.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ScaleParam")]
    pub scale: Option<ScaleParam>,
    /// Where its centre goes, in paper millimetres from the sheet's lower-left corner (when not given,
    /// the sheet's centre; with its scale fitted, the middle of the room above, below or beside the
    /// title block when that holds it at a larger preset).
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Point2")]
    pub position_mm: Option<Point2>,
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "StyleParam")]
    pub visual_style: Option<StyleParam>,
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "StyleParam")]
    pub reference_style: Option<StyleParam>,
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub reference_hides_model: Option<bool>,
    /// How far the view's boundary grows from the model's box towards the box that also holds its
    /// reference parts, each side on its own: 0 to 100 (0 when not given).
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "f64", range(min = 0.0, max = 100.0))]
    pub reference_shown_percent: Option<f64>,
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "TangentEdgesParam")]
    pub tangent_edges: Option<TangentEdgesParam>,
    /// The occurrence subtrees it draws (every body the design places when not given).
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "SourceParam")]
    pub source: Option<SourceParam>,
    /// Occurrence paths it leaves out, with everything under them (none when not given).
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Vec<Vec<u64>>")]
    pub hide: Option<Vec<Vec<u64>>>,
    /// Bodies of its parts it leaves out, each on its own (none when not given).
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Vec<HiddenBodyParam>")]
    pub hide_bodies: Option<Vec<HiddenBodyParam>>,
    /// Which bodies it draws: `all` (the default) or `design`, only those the design shows.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ShowsParam")]
    pub shows: Option<ShowsParam>,
    /// Whether it leaves out the lines of the bodies whose edge lines the design hides, as
    /// `body.edge_lines` does (false when not given): they still hide what is behind them.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub follow_edge_lines: Option<bool>,
    /// The state of the assembly it draws (assembled when not given).
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ExplodedParam")]
    pub exploded: Option<ExplodedParam>,
    /// The position of its assembly it draws (designed when not given).
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "PoseParam")]
    pub pose: Option<PoseParam>,
    /// The other positions of its assembly it draws over its own, in phantom lines (none when not given).
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Vec<PoseParam>")]
    pub overlays: Option<Vec<PoseParam>>,
    /// The configuration of the design it draws (the active one when not given).
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ConfigurationParam")]
    pub configuration: Option<ConfigurationParam>,
    /// Whether it draws the design's modeled threads as thread symbols (false when not given).
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub thread_symbols: Option<bool>,
}

/// What `drawing.view.projected` takes: its parent, the side of it it sits on, and where.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct ProjectedParams {
    /// An existing view id (priority), saved Browser name, printed label text, or structural label in the open drawing; text is trimmed, case-sensitive, and must identify exactly one view across all forms.
    pub parent: ViewIdParam,
    pub side: SideParam,
    /// Where it sits (when not given, lined up with its parent, a gap past the parent's boundary).
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "PlaceParam")]
    pub place: Option<PlaceParam>,
    /// A pictorial view's axonometry (isometric when not given); refused with a side.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "AxonometryParam")]
    pub axonometry: Option<AxonometryParam>,
}

/// How an auxiliary view looks at the edge or face it is given.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AuxiliaryMode {
    /// Folded from its parent, square to the edge or along an edge-on face's normal.
    Folded,
    /// Looking along the edge or the face's normal.
    AlongReference,
}

/// What `drawing.view.auxiliary` takes: its parent, the edge or the face it looks square to (one of
/// them), the side of its parent it sits on, and where.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct AuxiliaryParams {
    /// An existing view id (priority), saved Browser name, printed label text, or structural label in the open drawing; text is trimmed, case-sensitive, and must identify exactly one view across all forms.
    pub parent: ViewIdParam,
    /// `folded` (when not given): the view looks square to the edge or along the normal of an
    /// edge-on face, as its parent folds. `along_reference`: the view looks along the edge (seen
    /// end-on) or square onto the face (at its true shape), whichever way the parent sees it.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "AuxiliaryMode")]
    pub mode: Option<AuxiliaryMode>,
    /// A straight edge the parent shows as a line: the view looks square to it, so it shows at its
    /// true length.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "EdgeParam")]
    pub edge: Option<EdgeParam>,
    /// A flat face the parent shows edge-on: the view looks along its normal, so it shows at its true
    /// shape.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "FaceParam")]
    pub face: Option<FaceParam>,
    /// The side of its parent it sits on, a direction on paper `[dx, dy]` (when not given, the side
    /// away from the middle of what the parent shows).
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "[f64; 2]")]
    pub toward: Option<[f64; 2]>,
    /// Where its centre goes: `{at: [x, y]}` only (when not given, lined up with its parent, its
    /// boundary a gap past the parent's).
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "PlaceParam")]
    pub place: Option<PlaceParam>,
}

/// What `drawing.view.flat` takes: the sheet, the sheet-metal body whose flat pattern it draws, its
/// scale, where its centre goes and how far it is turned.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct FlatParams {
    /// The sheet, by id or name.
    #[serde(deserialize_with = "super::drawing_sheet::sheet_ref")]
    pub sheet: String,
    /// The sheet-metal body, by name (the last one made when not given).
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub body: Option<String>,
    /// Its scale (when not given, the largest preset at which it keeps the room two rows of dimensions
    /// take to the sheet's drawing border and title block); saved either way.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ScaleParam")]
    pub scale: Option<ScaleParam>,
    /// Where its centre goes, in paper millimetres from the sheet's lower-left corner (when not given,
    /// the sheet's centre; with its scale fitted, the middle of the room above, below or beside the
    /// title block when that holds it at a larger preset).
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Point2")]
    pub position_mm: Option<Point2>,
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "TurnParam")]
    pub turn: Option<TurnParam>,
    /// Resolve a current flat bend or its longest straight outer edge once; cannot be combined with turn.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "FlatAlignment")]
    pub align: Option<FlatAlignment>,
}

/// Where `drawing.view.edit`'s `line_align` puts a full section view's cutting line (#33230).
#[derive(Clone, Copy, Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LineAlignment {
    /// Horizontal on the sheet, turned about its middle.
    Horizontal,
    /// Vertical on the sheet, turned about its middle.
    Vertical,
    /// Through its parent view's centre, in the direction it has.
    ParentCentre,
}

/// A flat view's resolve-once alignment. No flat reference is saved.
#[derive(Clone, Copy, Debug, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum FlatAlignment {
    Edge(FlatEdgeAlignment),
    Bend(FlatBendAlignment),
}

#[derive(Clone, Copy, Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FlatEdgeAlignment {
    LongestEdge,
}

#[derive(Clone, Copy, Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FlatBendAlignment {
    /// A current bend number from sheet.flat_pattern, numbered from 1, not a persistent reference.
    pub bend: usize,
    pub to: FlatAlignmentAxis,
}

#[derive(Clone, Copy, Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FlatAlignmentAxis {
    Horizontal,
    Vertical,
}

/// How far a flat pattern view is turned on its sheet, counter-clockwise.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(transparent)]
pub struct TurnParam(pub QuarterTurn);

impl JsonSchema for TurnParam {
    fn schema_name() -> Cow<'static, str> {
        "QuarterTurn".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        let degrees: Vec<u16> = QuarterTurn::ALL.iter().map(|turn| u16::from(*turn)).collect();
        json_schema!({
            "description": "How far it is turned on the sheet, counter-clockwise, in degrees: 0 (when not given), 90, 180 or 270.",
            "type": "integer",
            "enum": degrees
        })
    }
}

/// Where a view made from its parent sits by it: a side (a projected view) or a diagonal (a
/// pictorial view).
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(transparent)]
pub struct SideParam(pub Beside);

impl JsonSchema for SideParam {
    fn schema_name() -> Cow<'static, str> {
        "ProjectedSide".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        let sides = ProjectedSide::ALL.map(Beside::Side).into_iter();
        let names: Vec<Value> = sides.chain(Diagonal::ALL.map(Beside::Diagonal)).filter_map(|s| serde_json::to_value(s).ok()).collect();
        json_schema!({
            "description": "Where it sits by its parent: left, right, above or below for a projected view (the drawing's projection says which side of the model it shows), or above_right, above_left, below_right or below_left for a pictorial view on that diagonal (isometric unless an axonometry is given).",
            "type": "string",
            "enum": names
        })
    }
}

/// Which axonometry a pictorial view is (ISO 5456-3 §5).
#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(transparent)]
pub struct AxonometryParam(pub Axonometry);

impl JsonSchema for AxonometryParam {
    fn schema_name() -> Cow<'static, str> {
        "Axonometry".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        let scales = json!({"type": "array", "items": {"type": "number", "exclusiveMinimum": 0}, "minItems": 3, "maxItems": 3});
        json_schema!({
            "description": "A pictorial view's axonometry: isometric (the default: its parent's paper x, paper y and depth at one scale), dimetric (ISO 5456-3's: the depth at half, for a view of main importance), or {scales: [x, y, depth]}, any three scales in proportion (a trimetric view's; each squared at most the other two squared together).",
            "oneOf": [
                {"type": "string", "enum": ["isometric", "dimetric"]},
                {"type": "object", "properties": {"scales": scales}, "required": ["scales"], "additionalProperties": false}
            ]
        })
    }
}

/// What `drawing.view.projection_for` takes: the parent, a point by its offset from the parent's
/// centre, and the axonometry of a pictorial view there.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct ProjectionForParams {
    /// An existing view id (priority), saved Browser name, printed label text, or structural label in the open drawing; text is trimmed, case-sensitive, and must identify exactly one view across all forms.
    pub parent: ViewIdParam,
    /// The point, in paper millimetres from the parent's centre: `[dx, dy]`, each at most 10000
    /// either way.
    pub offset_mm: [f64; 2],
    /// The axonometry of the pictorial view a diagonal gives (isometric when not given); a side's
    /// view has none.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "AxonometryParam")]
    pub axonometry: Option<AxonometryParam>,
}

/// What `drawing.view.projection_for` returns: the view `drawing.view.projected` would make there.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ProjectionForResult {
    /// `orthographic` (a projected view, lined up), `pictorial` (a pictorial view, placed apart) or
    /// `none`.
    pub kind: &'static str,
    /// Where it would sit, as `drawing.view.projected`'s `side` takes it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub side: Option<String>,
    /// Whether it would be lined up with its parent.
    pub lined_up: bool,
    /// Which way it would look, as `drawing.view.inspect` gives it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub direction: Option<ViewResult>,
    /// The scale it would draw at: its parent's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scale: Option<ScaleResult>,
    /// The drawing's projection, `first` or `third`.
    pub projection: String,
    /// For `none`: on the parent's centre, or why no view is made from the parent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

/// What `drawing.view.detail` takes: its parent, the region of the parent it shows (on the parent's
/// plane, or as drawn on the sheet), its scale and where it sits.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct DetailParams {
    /// An existing view id (priority), saved Browser name, printed label text, or structural label in the open drawing; text is trimmed, case-sensitive, and must identify exactly one view across all forms.
    pub parent: ViewIdParam,
    /// The region on the parent's plane, in model millimetres from its origin (give this or
    /// `boundary_mm`).
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "DetailBoundaryParam")]
    pub boundary: Option<DetailBoundaryParam>,
    /// The region as drawn round the parent on its sheet, in paper millimetres (give this or
    /// `boundary`).
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "DetailBoundaryParam")]
    pub boundary_mm: Option<DetailBoundaryParam>,
    /// Its scale (twice its parent's when not given).
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ScaleParam")]
    pub scale: Option<ScaleParam>,
    /// Where its centre sits on the sheet (right of its parent, a gap past the parent's boundary,
    /// when not given).
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "PlaceParam")]
    pub place: Option<PlaceParam>,
}

/// A detail's region: a circle or a rectangle with its sides along x and y.
#[derive(Clone, Copy, Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum DetailBoundaryParam {
    Circle { centre: Point2, radius: f64 },
    Rectangle { min: Point2, max: Point2 },
}

/// A detail's region as `drawing.view.inspect` reports it, in the form `boundary` takes.
#[derive(Clone, Copy, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DetailBoundaryResult {
    Circle { centre: [f64; 2], radius: f64 },
    Rectangle { min: [f64; 2], max: [f64; 2] },
}

impl From<DetailBoundary> for DetailBoundaryResult {
    fn from(b: DetailBoundary) -> Self {
        match b {
            DetailBoundary::Circle { centre, radius } => DetailBoundaryResult::Circle { centre, radius },
            DetailBoundary::Rectangle { min, max } => DetailBoundaryResult::Rectangle { min, max },
        }
    }
}

/// What `drawing.view.section` takes: its parent, the cutting line drawn across the parent, and
/// where it sits.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct SectionParams {
    /// An existing view id (priority), saved Browser name, printed label text, or structural label in the open drawing; text is trimmed, case-sensitive, and must identify exactly one view across all forms.
    pub parent: ViewIdParam,
    /// The cutting line on the parent's plane, in model millimetres from its origin (give this or
    /// `line_mm`).
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "CuttingLineParam")]
    pub line: Option<CuttingLineParam>,
    /// The same line as drawn across the parent on its sheet, its points in paper millimetres (give
    /// this or `line`).
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "CuttingLineParam")]
    pub line_mm: Option<CuttingLineParam>,
    /// Where it sits: a point (when not given, where the projected view looking its way would sit,
    /// lined up with its parent, a gap past the parent's boundary).
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "PlaceParam")]
    pub place: Option<PlaceParam>,
    /// Show only the hatched cut faces, with nothing of what lies behind them, for a line of kind
    /// `full` (when not given, the whole part behind the cut). `revolved` turns them into the parent
    /// view at the cutting line, and takes no `place`; `removed` puts them at `place`.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "CutOnlyParam")]
    pub cut_only: Option<CutOnlyParam>,
}

/// Where a section that shows its cut faces alone puts them: `revolved` or `removed`.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(transparent)]
pub struct CutOnlyParam(pub CutOnly);

impl JsonSchema for CutOnlyParam {
    fn schema_name() -> Cow<'static, str> {
        "CutOnly".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "Where a section that shows its cut faces alone puts them: turned into its parent view at the cutting line, or at a place of its own.",
            "type": "string",
            "enum": CutOnly::ALL.map(CutOnly::name)
        })
    }
}

/// A section view's cutting line, as the drawing saves it.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct CuttingLineParam {
    pub kind: SectionKindParam,
    /// 2 to 32 points on the parent view's plane, in model millimetres from its origin: full 2, half
    /// and aligned 3, offset an even number from 4.
    #[schemars(length(min = 2, max = 32))]
    pub points: Vec<Point2>,
    pub arrows: ArrowSideParam,
}

impl CuttingLineParam {
    /// The line as the drawing saves it, or why it is refused: the one rule a new section view and
    /// a moved cut both keep. A kind not cut yet ([`crate::drawing_view::not_cut_yet_kind`]) is
    /// refused first, then the shape by [`CuttingLine::new`].
    pub fn line(&self) -> std::result::Result<CuttingLine, String> {
        if let Some(why) = crate::drawing_view::not_cut_yet_kind(self.kind.0) {
            return Err(why.to_string());
        }
        CuttingLine::new(self.kind.0, self.points.iter().map(|point| point.0).collect(), self.arrows.0).map_err(|e| e.to_string())
    }
}

/// A cutting line's shape.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(transparent)]
pub struct SectionKindParam(pub SectionKind);

impl JsonSchema for SectionKindParam {
    fn schema_name() -> Cow<'static, str> {
        "SectionKind".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        let names: Vec<Value> = SectionKind::ALL.iter().filter_map(|k| serde_json::to_value(k).ok()).collect();
        json_schema!({
            "description": "full: one straight cut; half: a cut to the middle that turns away from its arrows; offset: a stepped cut; aligned is refused as not supported yet.",
            "type": "string",
            "enum": names
        })
    }
}

/// The side of a cutting line, walked from its first point, its arrows point to.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(transparent)]
pub struct ArrowSideParam(pub ArrowSide);

impl JsonSchema for ArrowSideParam {
    fn schema_name() -> Cow<'static, str> {
        "ArrowSide".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        let names: Vec<Value> = ArrowSide::ALL.iter().filter_map(|a| serde_json::to_value(a).ok()).collect();
        json_schema!({
            "description": "The side of the line, walked from its first point, its arrows point to: the side kept and seen.",
            "type": "string",
            "enum": names
        })
    }
}

/// What `drawing.view.base`, `drawing.view.projected`, `drawing.view.auxiliary`, `drawing.view.flat` and
/// `drawing.view.section` return.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CreateResult {
    /// The new view.
    pub view: String,
    pub sheet: String,
    /// The scale it draws at: given or fitted for a base or flat pattern view, its parent's for a
    /// projected one.
    pub scale: ScaleResult,
    pub boundary_mm: BoxResult,
    /// The letter it was given, placed apart from its projection place.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub letter: Option<String>,
    /// It, when its boundary leaves the sheet's drawing space; it isn't moved back in.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outside: Vec<OutsideResult>,
    /// A projected view lined up on the other side of its parent than the one asked for, or a flat pattern
    /// view whose perforations have more holes than a sheet draws.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `drawing.view.move_to_sheet` and `drawing.view.copy_to_sheet` return.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ToSheetResult {
    /// The view moved, or its copy.
    pub view: String,
    pub sheet: String,
    /// Every view moved or made: the view's first, then the views lined up with it.
    pub views: Vec<String>,
    /// Those of them whose boundary leaves the sheet's drawing space; none is moved back in.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outside: Vec<OutsideResult>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// A view whose boundary leaves its sheet's drawing space, and where it sits.
#[derive(Debug, Serialize, JsonSchema)]
pub struct OutsideResult {
    pub view: String,
    pub boundary_mm: BoxResult,
    /// With nothing to measure, why its boundary is the placeholder's, as `extents.provenance`
    /// names it in `drawing.view.inspect`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unmeasured: Option<&'static str>,
}

/// A view's extents on its own plane, in model millimetres.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ExtentsResult {
    pub min: [f64; 2],
    pub max: [f64; 2],
    /// How far the display mesh may lie inside a curved face: the largest display tolerance. For cut
    /// faces, how far a free-form edge may lie outside the box.
    pub error_mm: f64,
    /// `approximate`: measured on the display mesh, or on cut faces with a free-form edge; `exact`: a
    /// flat pattern view's flat, or cut faces; `placeholder`: nothing to measure, so the box is the
    /// placeholder's.
    pub status: &'static str,
    /// `display_mesh`, `flat_pattern` or `cut_faces`; with a placeholder, why: `past_walk_limit`,
    /// `no_bodies`, `not_placed`, `nothing_chosen`, `no_flat`, `cut_away`, `not_cut`, `no_cut_faces`
    /// or `tessellation_failed`.
    pub provenance: &'static str,
}

/// A view's picture: the pixel grid of its boundary at the sheet's dpi, rounded outward.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PictureResult {
    pub pixels: [u32; 2],
    pub dpi: f64,
    pub rect_mm: BoxResult,
}

/// A box on the sheet, in paper millimetres.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BoxResult {
    pub min: [f64; 2],
    pub max: [f64; 2],
}

/// The scale the view was drawn at.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ScaleResult {
    pub text: String,
    pub factor: f64,
    /// Whether the scale was worked out to fit the sheet rather than given.
    pub fitted: bool,
}

/// The view's basis as resolved: its name when it has one, the line of sight and the paper axes.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ViewResult {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub named: Option<String>,
    pub direction: [f64; 3],
    pub x: [f64; 3],
    pub y: [f64; 3],
    pub origin: [f64; 3],
}

/// What the view was drawn from.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SourceResult {
    pub bodies: usize,
    /// Whether the timeline marker is at the end; otherwise the view shows the rolled-back model.
    pub timeline_at_end: bool,
}

/// One source's lines in a view: a placed body's edge or silhouette.
#[derive(Debug, Serialize, JsonSchema)]
pub struct LineResult {
    /// The occurrences that place its body, from the design's root.
    pub occurrence: Vec<u64>,
    /// Its body's name in its definition.
    pub body: String,
    /// Whether the body is a reference part: an occurrence on its path counts as reference.
    pub reference: bool,
    pub source: LineSourceResult,
    pub pieces: Vec<PieceResult>,
}

/// One cosmetic thread's lines in a view.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ThreadResult {
    /// The occurrences that place its body, from the design's root.
    pub occurrence: Vec<u64>,
    /// Its body's name in its definition.
    pub body: String,
    /// Whether the body is a reference part.
    pub reference: bool,
    pub pieces: Vec<ThreadPieceResult>,
}

/// A run of a thread line at one visibility, in paper millimetres.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ThreadPieceResult {
    /// `root`: the root diameter's line, drawn thin (a three-quarter arc seen end on); `limit`: the
    /// line across where the thread stops inside its face.
    pub stroke: &'static str,
    /// `visible` or `hidden`.
    pub visibility: &'static str,
    pub path: Vec<PathSegResult>,
}

/// What drew a line: an edge of the body (as `model.edges` numbers them), or a silhouette across
/// one of its faces.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LineSourceResult {
    Edge { edge: usize, tangent: bool },
    Silhouette { face: usize },
}

impl From<solidcraft_kernel::hlr::Source> for LineSourceResult {
    fn from(source: solidcraft_kernel::hlr::Source) -> Self {
        match source {
            solidcraft_kernel::hlr::Source::Edge { edge, tangent } => LineSourceResult::Edge { edge, tangent },
            solidcraft_kernel::hlr::Source::Silhouette { face } => LineSourceResult::Silhouette { face },
        }
    }
}

/// A run of a line at one visibility, on the sheet.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PieceResult {
    /// `visible` or `hidden`.
    pub visibility: &'static str,
    pub path: Vec<PathSegResult>,
    pub accuracy: AccuracyResult,
}

/// A segment of a piece in paper millimetres: a line, or an arc from `start` sweeping `sweep`
/// radians (counter-clockwise when positive).
#[derive(Debug, Serialize)]
#[serde(transparent)]
pub struct PathSegResult(pub Seg2);

impl JsonSchema for PathSegResult {
    fn schema_name() -> Cow<'static, str> {
        "PaperSegment".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        let point = json!({"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2});
        json_schema!({
            "anyOf": [
                {"type": "object", "properties": {"type": {"const": "line"}, "a": point, "b": point}, "required": ["type", "a", "b"], "additionalProperties": false},
                {"type": "object", "properties": {"type": {"const": "arc"}, "center": point, "radius": {"type": "number"}, "start": {"type": "number"}, "sweep": {"type": "number"}}, "required": ["type", "center", "radius", "start", "sweep"], "additionalProperties": false}
            ]
        })
    }
}

/// How closely a piece follows the true projected curve, on paper: `analytic`, `bounded` by
/// `max_deviation_mm`, or `sampled` (measured at its points only, `max_sample_deviation_mm`).
#[derive(Debug, Serialize)]
#[serde(transparent)]
pub struct AccuracyResult(pub CurveAccuracy);

impl JsonSchema for AccuracyResult {
    fn schema_name() -> Cow<'static, str> {
        "CurveAccuracy".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        let mm = json!({"type": "number", "minimum": 0});
        json_schema!({
            "anyOf": [
                {"type": "object", "properties": {"kind": {"const": "analytic"}}, "required": ["kind"], "additionalProperties": false},
                {"type": "object", "properties": {"kind": {"const": "bounded"}, "max_deviation_mm": mm}, "required": ["kind", "max_deviation_mm"], "additionalProperties": false},
                {"type": "object", "properties": {"kind": {"const": "sampled"}, "max_sample_deviation_mm": mm}, "required": ["kind", "max_sample_deviation_mm"], "additionalProperties": false}
            ]
        })
    }
}

/// What a view's lines are and how they were made.
#[derive(Debug, Serialize, JsonSchema)]
pub struct LinesStatusResult {
    /// `exact` when no piece is sampled (analytic, or within a proven bound), else `approximate`.
    pub lines: &'static str,
    /// `hidden_lines` (every body drawn from its exact curves and surfaces), `mesh_projection` (every
    /// body from its mesh) or `hidden_lines_and_mesh_projection`.
    pub provenance: &'static str,
    /// The chord asked for on paper, and of the meshes in model millimetres.
    pub chord_mm: f64,
    pub model_chord_mm: f64,
    /// Exact pieces whose visibility couldn't be told, drawn as visible (none from the meshes).
    pub uncertain_pieces: usize,
    /// Pieces drawn where another source lay too.
    pub covered_pieces: usize,
}

/// What working out the lines cost, as the view DXF reports it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct LinesStatsResult {
    pub bodies: usize,
    pub shared_meshes: usize,
    pub triangles: usize,
    pub segments: usize,
    pub prepare_ms: f64,
    pub projection_ms: f64,
    pub occlusion_ms: f64,
}

impl From<Stats> for LinesStatsResult {
    fn from(s: Stats) -> Self {
        LinesStatsResult {
            bodies: s.bodies,
            shared_meshes: s.shared_meshes,
            triangles: s.triangles,
            segments: s.segments,
            prepare_ms: s.prepare_ms,
            projection_ms: s.projection_ms,
            occlusion_ms: s.occlusion_ms,
        }
    }
}

/// A view's lines as a paper scene: the sheet's size and the view's one group of strokes (kind
/// `view`, object 0), in paint order, in paper millimetres from the sheet's lower-left corner.
#[derive(Debug, Serialize)]
#[serde(transparent)]
pub struct SceneResult(pub solidcraft_geom::paper::Scene);

impl JsonSchema for SceneResult {
    fn schema_name() -> Cow<'static, str> {
        "ViewPaperScene".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        paper_scene_schema::<PathSegResult>(generator, &[ObjectKind::View], false)
    }
}

/// A paper scene's schema ([`solidcraft_geom::paper::Scene`]): its groups of `kinds`, each holding
/// strokes, and fills, pictures, text and its fonts too when it is a `whole_sheet`'s.
pub(super) fn paper_scene_schema<S: JsonSchema>(generator: &mut SchemaGenerator, kinds: &[ObjectKind], whole_sheet: bool) -> Schema {
    let point = json!({"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2});
    let segment = generator.subschema_for::<S>();
    // A dashed stroke's pattern, as `solidcraft_geom::paper::Dashes` checks it; a solid one has none.
    let dashes = json!({
        "type": "object",
        "properties": {
            "lengths_mm": {"type": "array", "items": {"type": "number", "exclusiveMinimum": 0, "maximum": MAX_DASH_MM}, "minItems": 2, "maxItems": 12},
            "phase_mm": {"type": "number", "minimum": 0}
        },
        "required": ["lengths_mm", "phase_mm"],
        "additionalProperties": false
    });
    let stroke = json!({
        "type": "object",
        "properties": {
            "kind": {"const": "stroke"},
            "path": {"type": "array", "items": segment},
            "closed": {"type": "boolean"},
            "width_mm": {"type": "number", "exclusiveMinimum": 0},
            "pattern": dashes,
            // The layer it is on, where its group's kind and its dashes don't say (#33220).
            "layer": {"enum": solidcraft_geom::paper::line::Layer::ALL.iter().map(|layer| layer.name()).collect::<Vec<_>>()}
        },
        "required": ["kind", "path", "closed", "width_mm"],
        "additionalProperties": false
    });
    let ring = json!({
        "type": "object",
        "properties": {"segs": {"type": "array", "items": segment}},
        "required": ["segs"],
        "additionalProperties": false
    });
    let region = json!({
        "type": "object",
        "properties": {"outer": ring, "holes": {"type": "array", "items": ring}},
        "required": ["outer", "holes"],
        "additionalProperties": false
    });
    let fill = json!({
        "type": "object",
        "properties": {"kind": {"const": "fill"}, "region": region},
        "required": ["kind", "region"],
        "additionalProperties": false
    });
    let rect = json!({
        "type": "object",
        "properties": {"min": point, "max": point},
        "required": ["min", "max"],
        "additionalProperties": false
    });
    // A picture's own clip, as `solidcraft_geom::paper::Clip` is written: a rectangle or a circle.
    let circle = json!({
        "type": "object",
        "properties": {"center": point, "radius": {"type": "number", "exclusiveMinimum": 0}},
        "required": ["center", "radius"],
        "additionalProperties": false
    });
    let clip = json!({"anyOf": [
        {"type": "object", "properties": {"rect": rect}, "required": ["rect"], "additionalProperties": false},
        {"type": "object", "properties": {"circle": circle}, "required": ["circle"], "additionalProperties": false}
    ]});
    let picture = json!({
        "type": "object",
        "properties": {
            "kind": {"const": "picture"},
            "source": {"type": "integer", "minimum": 0},
            "rect": rect,
            "opacity": {"type": "number"},
            "clip": clip
        },
        "required": ["kind", "source", "rect", "opacity"],
        "additionalProperties": false
    });
    let items = if whole_sheet { json!({"anyOf": [stroke, fill, picture, text_item_schema(point.clone())]}) } else { stroke };
    let kinds: Vec<Value> = kinds.iter().filter_map(|kind| serde_json::to_value(kind).ok()).collect();
    let group = json!({
        "type": "object",
        "properties": {"object": {"type": "integer", "minimum": 0}, "kind": {"enum": kinds}, "items": {"type": "array", "items": items}},
        "required": ["object", "kind", "items"],
        "additionalProperties": false
    });
    let mut properties = json!({"size_mm": point, "groups": {"type": "array", "items": group}});
    if whole_sheet {
        properties["fonts"] = json!({"type": "array", "items": font_schema(ring)});
    }
    json_schema!({
        "type": "object",
        "properties": properties,
        "required": ["size_mm", "groups"],
        "additionalProperties": false
    })
}

/// A font's id: a hash of its face.
fn font_id_schema() -> Value {
    json!({"type": "array", "items": {"type": "integer", "minimum": 0, "maximum": 255}, "minItems": 32, "maxItems": 32})
}

/// One run of text in a paper scene.
fn text_item_schema(point: Value) -> Value {
    let glyph = json!({
        "type": "object",
        "properties": {"id": {"type": "integer", "minimum": 0}, "x": {"type": "number"}, "rise": {"type": "number"}, "advance": {"type": "number"}},
        "required": ["id", "x", "rise", "advance"],
        "additionalProperties": false
    });
    let range = json!({
        "type": "object",
        "properties": {"start": {"type": "integer", "minimum": 0}, "end": {"type": "integer", "minimum": 0}},
        "required": ["start", "end"],
        "additionalProperties": false
    });
    let cluster = json!({
        "type": "object",
        "properties": {"glyphs": range, "text": range},
        "required": ["glyphs", "text"],
        "additionalProperties": false
    });
    json!({
        "type": "object",
        "properties": {
            "kind": {"const": "text"}, "font": font_id_schema(), "scale": {"type": "number"}, "origin": point, "angle": {"type": "number"},
            "slant": {"type": "number"}, "glyphs": {"type": "array", "items": glyph}, "text": {"type": "string"},
            "clusters": {"type": "array", "items": cluster}, "rtl": {"type": "boolean"}
        },
        "required": ["kind", "font", "scale", "origin", "angle", "slant", "glyphs", "text", "clusters", "rtl"],
        "additionalProperties": false
    })
}

/// One font a paper scene's text uses: never its bytes.
fn font_schema(ring: Value) -> Value {
    let int = json!({"type": "integer"});
    let flags = json!({
        "type": "object",
        "properties": {"fixed_pitch": {"type": "boolean"}, "serif": {"type": "boolean"}, "italic": {"type": "boolean"}, "symbolic": {"type": "boolean"}},
        "required": ["fixed_pitch", "serif", "italic", "symbolic"],
        "additionalProperties": false
    });
    let metrics = json!({
        "type": "object",
        "properties": {
            "ascent": int, "descent": int, "cap_height": int, "bbox": {"type": "array", "items": int, "minItems": 4, "maxItems": 4},
            "italic_angle": {"type": "number"}, "flags": flags, "stem_v": int
        },
        "required": ["ascent", "descent", "cap_height", "bbox", "italic_angle", "flags", "stem_v"],
        "additionalProperties": false
    });
    let glyph = json!({
        "type": "object",
        "properties": {"advance": int, "outline": {"type": "array", "items": ring}},
        "required": ["advance", "outline"],
        "additionalProperties": false
    });
    json!({
        "type": "object",
        "properties": {
            "id": font_id_schema(), "face": int, "postscript_name": {"type": "string"}, "family": {"type": "string"},
            "embed": {"enum": ["subset", "whole", "outlines"]}, "num_glyphs": int, "units_per_em": int, "metrics": metrics,
            "glyphs": {"type": "object", "additionalProperties": glyph}
        },
        "required": ["id", "face", "postscript_name", "family", "embed", "num_glyphs", "units_per_em", "metrics", "glyphs"],
        "additionalProperties": false
    })
}

/// What `drawing.view.snapshot` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SnapshotResult {
    pub view: ViewResult,
    pub scale: ScaleResult,
    pub position_mm: [f64; 2],
    /// The sheet the view is placed on, its defaults filled in.
    pub sheet: SheetParam,
    pub visual_style: String,
    pub reference_style: String,
    pub extents: ExtentsResult,
    /// The view's box on the sheet: `position_mm` at its centre, the extents at the scale.
    pub boundary_mm: BoxResult,
    /// Each placed source's lines, in placement order, then edges before silhouettes.
    pub lines: Vec<LineResult>,
    /// Each cosmetic thread's lines, in placement order: drawn by ISO 6410's convention where the
    /// view drew the thread's crest, and seen where that crest is seen.
    pub threads: Vec<ThreadResult>,
    pub status: LinesStatusResult,
    pub stats: LinesStatsResult,
    /// With `scene: true`: the lines as a paper scene of the sheet.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scene: Option<SceneResult>,
    /// The view's picture, when something in it is shaded.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub picture: Option<PictureResult>,
    /// What `measure` asked for, in its order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub measurements: Vec<MeasurementResult>,
    pub source: SourceResult,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// A value read on a view.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MeasurementResult {
    /// `linear`, `aligned`, `angle` or `radius`.
    pub kind: &'static str,
    /// A length, in model millimetres.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value_mm: Option<f64>,
    /// That length on paper, at the view's scale.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paper_mm: Option<f64>,
    /// An angle, in radians.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value_rad: Option<f64>,
    pub label: String,
    /// Always `projected`: as the view shows it.
    pub meaning: &'static str,
    /// A measured line isn't parallel to the view's plane, so the model's value differs.
    pub foreshortened: bool,
    /// `exact`, or `approximate` for an edge found again only by its pieces.
    pub status: &'static str,
}
