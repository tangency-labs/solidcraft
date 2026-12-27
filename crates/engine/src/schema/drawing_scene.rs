//! Contracts and result types for `drawing.scene` (`cmd/drawing_scene.rs`, #4890).

use std::borrow::Cow;

use cad_values::{MAX_BEZIER_CTRL, MAX_BEZIER_DEGREE, Seg2};
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Serialize};
use serde_json::json;
use solidcraft_doc::ids;
use solidcraft_geom::paper::ObjectKind;

use super::Point2;
use super::drawing_sheet::sheet_ref;
use super::drawing_view::{BoxResult, LineSourceResult, LinesStatsResult, PathSegResult, paper_scene_schema};
use crate::drawing_scene::{FillState, FillStatus, SheetObject, SketchState, SketchStatus, ViewState};

/// Draw one sheet of the open drawing. Read-only.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SheetSceneParams {
    /// The sheet, by id or name.
    #[serde(deserialize_with = "sheet_ref")]
    pub sheet: String,
}

/// A sheet's paper scene: its size and its groups in paint order, in paper millimetres from the
/// sheet's lower-left corner: the drawing border's (object: the sheet), then each image's picture
/// (object and source: the placement), then each view's strokes (object: the view), then each
/// dimension's lines and arrowheads (object: the dimension), each note of a view (object: the
/// note), each view's label, balloons, centre marks and centre lines, then parts lists and revision
/// tables, sheet notes and revision tags, sheet fills and sketches, placed symbols (object: the
/// placement), and the title block.
#[derive(Debug, solidcraft_derive::SerializeJson)]
#[serde(transparent)]
pub struct SheetPaperScene(pub solidcraft_geom::paper::Scene);

impl JsonSchema for SheetPaperScene {
    fn schema_name() -> Cow<'static, str> {
        "SheetPaperScene".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        paper_scene_schema::<SheetPathSegResult>(
            generator,
            &[
                ObjectKind::DrawingBorder,
                ObjectKind::SheetImage,
                ObjectKind::View,
                ObjectKind::Dimension,
                ObjectKind::Note,
                ObjectKind::ViewLabel,
                ObjectKind::CentreMark,
                ObjectKind::CentreLine,
                ObjectKind::Balloon,
                ObjectKind::PartsList,
                ObjectKind::RevisionTable,
                ObjectKind::Fill,
                ObjectKind::Sketch,
                ObjectKind::PlacedSymbol,
                ObjectKind::RevisionTag,
                ObjectKind::TitleBlock,
            ],
            true,
        )
    }
}

/// A sheet's exact paper geometry, including freeforms independently of writer support.
/// Projected-view paths retain their separate line/arc-only `PathSegResult` contract.
#[derive(Debug, solidcraft_derive::SerializeJson)]
#[serde(transparent)]
pub struct SheetPathSegResult(pub Seg2);

impl JsonSchema for SheetPathSegResult {
    fn schema_name() -> Cow<'static, str> {
        "SheetPaperSegment".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let projected = generator.subschema_for::<PathSegResult>();
        let point = json!({"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2});
        json_schema!({
            "anyOf": [
                projected,
                {"type": "object", "properties": {"type": {"const": "cubic"}, "p0": point, "p1": point, "p2": point, "p3": point}, "required": ["type", "p0", "p1", "p2", "p3"], "additionalProperties": false},
                {"type": "object", "properties": {"type": {"const": "conic"}, "a": point, "apex": point, "b": point, "w": {"type": "number", "exclusiveMinimum": 0}}, "required": ["type", "a", "apex", "b", "w"], "additionalProperties": false},
                {"type": "object", "properties": {"type": {"const": "bezier"}, "n": {"type": "integer", "minimum": 4, "maximum": MAX_BEZIER_DEGREE}, "p": {"type": "array", "items": point, "minItems": MAX_BEZIER_CTRL, "maxItems": MAX_BEZIER_CTRL}}, "required": ["type", "n", "p"], "additionalProperties": false}
            ]
        })
    }
}

/// One view on the sheet: `drawn`, `placeholder` (nothing to measure, so no lines) or `failed`,
/// with why. A drawn view can say why too, as a note does: its position names joints that are gone, or
/// a flat pattern view leaves its perforations' holes out.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct SheetSceneView {
    pub view: String,
    pub status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// What working out its lines cost, when they were.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stats: Option<LinesStatsResult>,
    /// Its label, when it draws one (a view placed apart from its projection place).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<SheetSceneLabel>,
    /// A section view's hatching, one entry per body it cut, in the order the view shows them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hatches: Vec<SheetSceneHatch>,
}

/// One body's hatching in a section view: its lines' angle on paper (45 or 135 degrees) and
/// spacing, or painted solid when its cut faces are too thin to hatch.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct SheetSceneHatch {
    pub body: String,
    pub angle_deg: f64,
    pub spacing_mm: f64,
    pub filled: bool,
    /// How many hatch lines it drew: none when it is filled.
    pub strokes: usize,
}

impl From<ViewState> for SheetSceneView {
    fn from(v: ViewState) -> Self {
        let label = v.label.map(|label| SheetSceneLabel { drawn: label.drawn, why: label.why });
        SheetSceneView {
            view: ids::encode(v.view),
            status: v.status.name(),
            reason: v.status.reason().or(v.why).or(v.left_out),
            stats: v.stats.map(Into::into),
            label,
            hatches: v
                .hatches
                .into_iter()
                .map(|h| SheetSceneHatch {
                    body: h.body,
                    angle_deg: h.angle.to_degrees(),
                    spacing_mm: h.spacing_mm,
                    filled: h.filled,
                    strokes: h.strokes,
                })
                .collect(),
        }
    }
}

/// A view's label on the sheet: whether it is in the scene, with why not, or why its text is left out.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct SheetSceneLabel {
    pub drawn: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

/// One dimension of a view on the sheet: where it stands with the model, in
/// `drawing.dimension.inspect`'s words, and whether its lines are in the scene, with why not.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct SheetSceneDimension {
    pub dimension: String,
    pub view: String,
    pub status: &'static str,
    pub drawn: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

/// One note of the sheet: on a view (or what it shows) or on the sheet itself; where what it points
/// at stands with the model, in `drawing.dimension.inspect`'s words (ok when it points at nothing);
/// and whether it is in the scene, with why not, or what of it is left out.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct SheetSceneNote {
    pub note: String,
    /// The view it moves with; none for a note on the sheet.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub view: Option<String>,
    pub status: &'static str,
    pub drawn: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

/// A centre annotation omitted from the scene and why.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct SheetAnnotationFailure {
    pub object: String,
    pub view: String,
    #[schemars(with = "String")]
    pub kind: ObjectKind,
    pub reason: String,
}

/// One automatic centre mark or centre line on the sheet, with the rim that names it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SheetAutoMark {
    pub view: String,
    /// A centre line along a round feature's axis, not a mark across a circle.
    pub line: bool,
    /// The rim, as `drawing.auto_center_mark.exclude` takes it in `reference`.
    pub reference: serde_json::Value,
    pub bounds_mm: BoxResult,
}

impl From<crate::drawing_scene::AutoMarkState> for SheetAutoMark {
    fn from(mark: crate::drawing_scene::AutoMarkState) -> Self {
        Self {
            view: ids::encode(mark.view),
            line: mark.line,
            reference: solidcraft_doc::json_layout::to_value(&mark.reference).unwrap_or(serde_json::Value::Null),
            bounds_mm: BoxResult { min: mark.bounds_mm.min.into(), max: mark.bounds_mm.max.into() },
        }
    }
}

impl From<crate::drawing_scene::AnnotationFailure> for SheetAnnotationFailure {
    fn from(failure: crate::drawing_scene::AnnotationFailure) -> Self {
        Self { object: ids::encode(failure.object), view: ids::encode(failure.view), kind: failure.kind, reason: failure.reason }
    }
}

/// One table on the sheet: `ok`, or `failed` when it can't be read or laid out, and whether its lines
/// are in the scene, with why not. The rest of the sheet still draws.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct SheetSceneTable {
    pub table: String,
    pub status: &'static str,
    pub drawn: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

/// One balloon of a view on the sheet: where the edge its arrow ends on stands with the model, in
/// `drawing.dimension.inspect`'s words; what it reads of its parts list, in
/// `drawing.balloon.inspect`'s words, and its number when it has one; and whether it is in the scene,
/// with why not, or what of it is left out.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct SheetSceneBalloon {
    pub balloon: String,
    pub view: String,
    pub status: &'static str,
    /// `ok`, `no_list`, `not_found`, `reference`, `no_row` or `unread` (its list's design can't be read).
    pub row_status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item: Option<String>,
    pub drawn: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

/// One revision tag on the sheet: whether it is in the scene, with why not, or why its text is left out.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct SheetSceneTag {
    pub tag: String,
    pub drawn: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

/// Where one object of the scene sits on paper: the box round what it draws, along its lines' paths
/// (with no lines, its boundary), and a view's boundary.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct SheetObjectResult {
    pub object: String,
    #[schemars(with = "String")]
    pub kind: ObjectKind,
    pub bounds_mm: BoxResult,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub boundary_mm: Option<BoxResult>,
}

impl From<SheetObject> for SheetObjectResult {
    fn from(o: SheetObject) -> Self {
        let on_paper = |b: solidcraft_geom::Aabb2| BoxResult { min: b.min.into(), max: b.max.into() };
        SheetObjectResult { object: ids::encode(o.object), kind: o.kind, bounds_mm: on_paper(o.bounds_mm), boundary_mm: o.boundary_mm.map(on_paper) }
    }
}

/// What is under a point of one sheet of the open drawing. Read-only.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct SheetHitParams {
    /// The sheet, by id or name.
    #[serde(deserialize_with = "sheet_ref")]
    pub sheet: String,
    /// The point, in paper millimetres from the sheet's lower-left corner.
    pub point_mm: Point2,
    /// How near a box's edge counts as on it, in paper millimetres: 0 or more (0 when not given).
    #[serde(default)]
    pub band_mm: f64,
}

/// The object a point hit, with its kind as `drawing.scene`'s objects give it, and whether the point
/// is on its box's edge.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct HitResult {
    pub object: String,
    #[schemars(with = "String")]
    pub kind: ObjectKind,
    pub on_edge: bool,
}

/// What `drawing.scene.hit` returns: the object, or null when the point hits nothing.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct SheetHitResult {
    pub hit: Option<HitResult>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// The line under a point of one sheet of the open drawing. Read-only.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct SheetLineParams {
    /// The sheet, by id or name.
    #[serde(deserialize_with = "sheet_ref")]
    pub sheet: String,
    /// The point, in paper millimetres from the sheet's lower-left corner.
    pub point_mm: Point2,
    /// How far from a line the point may be and still name it, in paper millimetres: 0 or more (1
    /// when not given).
    #[serde(default = "one_mm")]
    pub band_mm: f64,
    /// Prefer a hidden model edge in the band. The ordinary nearest line wins by default.
    #[serde(default)]
    pub prefer_hidden: bool,
}

fn one_mm() -> f64 {
    1.0
}

/// The line a point names: its view, what drew it in `drawing.view.snapshot`'s words, and how far
/// the point is from it.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct LineHitResult {
    pub view: String,
    /// The occurrences that place its body, from the design's root.
    pub occurrence: Vec<u64>,
    /// Its body's name in its definition.
    pub body: String,
    /// Whether the body is a reference part.
    pub reference: bool,
    pub source: LineSourceResult,
    pub distance_mm: f64,
}

/// A place of a flat pattern view's flat a point names (#19754): a straight edge, a bend line or a
/// round cut-out.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct FlatHitResult {
    pub view: String,
    /// The sheet metal body whose flat the view draws.
    pub body: String,
    /// `{edge: [x, y]}`, `{bend: [x, y]}` or `{hole: [x, y]}`: a point on it (a hole's centre) in the
    /// flat's own millimetres, as `drawing.dimension.add`'s flat kinds take a place.
    #[schemars(with = "serde_json::Value")]
    pub place: serde_json::Value,
    pub distance_mm: f64,
}

/// What `drawing.scene.line` returns: the line, or null when the point names none.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct SheetLineResult {
    pub line: Option<LineHitResult>,
    /// On a flat pattern view, which draws no model lines: the place of its flat the point names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flat: Option<FlatHitResult>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Where the drawing open stands. It takes nothing.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct DrawingStatusParams {}

/// Lets the drawing open draw from the model as it is now. It takes nothing.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct DrawingUpdateParams {}

/// What `drawing.update` returns.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct DrawingUpdateResult {
    /// How many views wait to be drawn on the sheet page. For a deferred drawing a command that reads
    /// their sheet draws them too; an automatic drawing's scenes and exports draw from the model at
    /// once and leave this as it is.
    pub waiting: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// One view: `current`, `out_of_date`, `placeholder` or `failed`, with why for the last two.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct ViewStatusResult {
    pub view: String,
    pub sheet: String,
    pub status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// One dimension, in the words `drawing.dimension.inspect` uses.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct DimensionStatusResult {
    pub dimension: String,
    pub status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// Its sheet shows it as it last was, or not at all: its view is out of date, or it was read from
    /// another model or record than it has now.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub out_of_date: bool,
}

/// What `drawing.status` returns.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct DrawingStatusResult {
    /// Each view of the drawing, in id order.
    pub views: Vec<ViewStatusResult>,
    /// Each dimension, in id order.
    pub dimensions: Vec<DimensionStatusResult>,
    /// How many views are out of date on the sheet page. An automatic drawing's scenes and exports
    /// draw from the model at once and don't change it.
    pub waiting: usize,
    /// A deferred drawing: its views and dimensions out of date wait for `drawing.update`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub held: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// One sheet sketch, in id order. `drawn` admits exact scene geometry; a selected writer can
/// still refuse that geometry. A failed sketch draws nothing and reports why.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SheetSceneSketch {
    pub sketch: String,
    #[schemars(schema_with = "sketch_status_schema")]
    pub status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

fn sketch_status_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": "string", "enum": ["drawn", "failed"]})
}

impl From<SketchState> for SheetSceneSketch {
    fn from(sketch: SketchState) -> Self {
        let status = sketch.status.name();
        let reason = match sketch.status {
            SketchStatus::Drawn => None,
            SketchStatus::Failed(why) => Some(why),
        };
        Self { sketch: ids::encode(sketch.sketch), status, reason }
    }
}

/// A fill retains its saved last region when its exact boundary is lost.
/// Failed expansion draws nothing. Both conditions prevent export.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SheetSceneFill {
    pub fill: String,
    pub sketch: String,
    #[schemars(schema_with = "fill_status_schema")]
    pub status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

fn fill_status_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": "string", "enum": ["drawn", "lost_boundary", "failed"]})
}

impl From<FillState> for SheetSceneFill {
    fn from(fill: FillState) -> Self {
        let status = fill.status.name();
        let reason = match fill.status {
            FillStatus::Drawn => None,
            FillStatus::LostBoundary(reason) | FillStatus::Failed(reason) => Some(reason),
        };
        Self { fill: ids::encode(fill.fill), sketch: ids::encode(fill.sketch), status, reason }
    }
}

/// What `drawing.scene` returns.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct SheetSceneResult {
    pub sheet: String,
    pub scene: SheetPaperScene,
    /// Each view on the sheet, in id order.
    pub views: Vec<SheetSceneView>,
    /// The sheet's border, then each view on it, then each dimension, note, balloon, table and sketch drawn, in paint order:
    /// each that is on paper. What draws nothing and has no boundary isn't one.
    pub objects: Vec<SheetObjectResult>,
    /// Each dimension of a view on the sheet, by view and id.
    pub dimensions: Vec<SheetSceneDimension>,
    /// Each note of a view on the sheet, by view and id, then each note on the sheet, by id.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<SheetSceneNote>,
    /// Centre annotations omitted and why.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub annotation_failures: Vec<SheetAnnotationFailure>,
    /// Each automatic centre mark and centre line drawn, in paint order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub auto_marks: Vec<SheetAutoMark>,
    /// Each balloon of a view on the sheet, by view and id.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub balloons: Vec<SheetSceneBalloon>,
    /// Each table on the sheet, by id.
    pub tables: Vec<SheetSceneTable>,
    /// Each revision tag on the sheet, in the drawing's order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<SheetSceneTag>,
    /// The views, dimensions, notes, balloons and sketches a deferred drawing shows as they last were.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub out_of_date: Vec<String>,
    /// Each sheet sketch on the sheet, in id order.
    pub sketches: Vec<SheetSceneSketch>,
    /// Each authored fill, separately from the owning sketches and views.
    pub fills: Vec<SheetSceneFill>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
