//! Contracts and result types for the commands in `cmd/sketch_import.rs`: `sketch.insert_dxf`,
//! `sketch.insert_svg`, `sketch.insert_airfoil`, `sketch.drawing_bounds`, `sketch.export_dxf` and
//! `sketch.export_svg`.
//!
//! The handlers read their parameters from the raw JSON, so each key here reads as its handler
//! reads it and fails with the handler's message. Whether a file can be read or written, a sketch
//! exists or a drawing has anything to import stays the handler's to check. A call with several
//! problems may get a different one first in strict than with the check off (the check goes key
//! by key, the handlers in their own order).
//!
//! Two insert keys are read only in some cases, and the contract reads them in the same cases:
//! `path` only when `text` is not given, and of `width`, `height` and `scale` only the first one
//! given, in that order (a `height` next to a `width`, or a `scale` next to either, is never read).
//! A value of the wrong type that the handler reads as if the key were left out (`text: 5` next
//! to a good `path`, a text for `scale`) is refused by the contract, as schemas.md has it: that
//! difference is what warn and strict report.
//! `plane` and `name` are read only when no sketch is being edited, which the check can't see
//! (it has no session), so they take any value.

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use solidcraft_io::{AirfoilFormat, MAX_AIRFOIL_BYTES, MAX_DRAWING_BYTES};

use super::check::{located, whole};
use super::sketch_ends::SketchTarget;
use super::sketch_shapes::Created;
use super::types::{Point2, not_blank_pattern};

/// A key that, once given (`null` included), must parse as `T`, as the handler reads it.
fn some<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

/// The keys the two insert commands read. See [`InsertDxfParams`] and [`InsertSvgParams`], which
/// leave `path`, `height` and `scale` unread in the cases the handler does.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = source_required)]
pub struct InsertDrawingKeys {
    /// The drawing itself, as text. Wins over `path`. At most 64 MiB (`MAX_DRAWING_BYTES`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<DrawingText>,
    /// The drawing file to read (not blank, fewer than 4096 UTF-8 bytes). Used when `text` is
    /// not given; ignored when it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "path_schema")]
    pub path: Option<DrawingPath>,
    /// An offset, in mm, [x, y]. Default: [0, 0]. With `align` "origin" it is where the file's
    /// origin goes; with "center", where the drawing's middle goes.
    #[serde(default)]
    pub at: Option<Point2>,
    /// DXF 3D import only (`three_d`), mm. Moves the placed drawing up or down, as `at` moves it
    /// across. It shifts the file's own heights (after `scale`) for both `align` choices, which
    /// leave the heights as they are. A value that is not finite is read as 0. Default: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_z: Option<f64>,
    /// A size factor, 1e-9 to 1e6 (a value outside is read as 1). Default: 1. Used only when
    /// neither `width` nor `height` is given.
    #[serde(default)]
    pub scale: Option<f64>,
    /// The drawing's width in mm after sizing, before rotation; the aspect ratio is kept. Wins
    /// over `height` and `scale`. The drawing must have a width.
    #[serde(default, deserialize_with = "some", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "PositiveMm")]
    pub width: Option<PositiveMm>,
    /// The drawing's height in mm after sizing, before rotation; the aspect ratio is kept. Wins
    /// over `scale`; ignored when `width` is given. The drawing must have a height.
    #[serde(default, deserialize_with = "some", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "PositiveMm")]
    pub height: Option<PositiveMm>,
    /// A turn in degrees, about the drawing's origin (with `align` "center": about its middle).
    /// Default: 0.
    #[serde(default, deserialize_with = "some", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "AngleDegrees")]
    pub angle: Option<AngleDegrees>,
    /// What `at` places: the file's origin ("origin") or the drawing's middle ("center", which it
    /// then also turns and scales about). Default: origin.
    #[serde(default)]
    pub align: Option<DrawingAlign>,
    /// What `width`, `height` and the middle of `align` "center" refer to: the bounds of the
    /// drawn geometry ("geometry") or the SVG sheet ("viewbox": its viewBox, else its width and
    /// height). Default: geometry. "viewbox" is for SVG drawings that have a sheet; a DXF has none.
    #[serde(default)]
    pub size_from: Option<DrawingSizeFrom>,
    /// The dots per inch an SVG's pixels (its user units, and lengths without a unit) are read at,
    /// 1 to 10000: a file drawn at 72 dpi comes in at the size it was drawn at with 72. Lengths
    /// with their own unit (`mm`, `in`, `pt`) keep it. Default: 96, as CSS has it. For SVG
    /// drawings; a DXF has no pixels.
    #[serde(default)]
    pub dpi: Option<f64>,
    /// SVG only. `true` mirrors the drawing left to right about the anchor (the file's origin
    /// with `align` "origin", or the drawing's or sheet's middle with `align` "center"), before
    /// `angle` turns it. Text keeps readable letters at its mirrored position, with a warning.
    /// Default: false.
    #[serde(default)]
    pub flip_x: Option<bool>,
    /// SVG only. `true` mirrors the drawing top to bottom about the anchor (the file's origin
    /// with `align` "origin", or the drawing's or sheet's middle with `align` "center"), before
    /// `angle` turns it. Text keeps readable letters at its mirrored position, with a warning.
    /// With `flip_x` too, the drawing turns 180 degrees (including its text). Default: false.
    #[serde(default)]
    pub flip_y: Option<bool>,
    /// The distance in mm within which ends join into one point, 1e-9 to 10 (a value outside is
    /// brought inside; one that is not above 0 reads as the default). Default: 0.0001.
    #[serde(default)]
    pub tolerance: Option<f64>,
    /// How far in mm a removed vertex may lie from the outline kept, measured on the drawing as
    /// it is drawn (the same at any `scale`), 0 to 100 (a value outside is brought inside, and
    /// never more than a hundredth of the drawing). Runs of consecutive lines that meet end to
    /// end are replaced by fewer lines that follow them within it, so a dense drawing comes in
    /// with fewer curves; arcs, circles, ellipses, splines, conics and text stay as drawn.
    /// Default: 0, every edge as drawn.
    #[serde(default)]
    pub simplify: Option<f64>,
    /// `true` makes the curves the drawing adds one group, as `sketch.group.make` makes one, with Fixed
    /// scale: they keep their shape and move and turn as one. The group's origin goes where `at`
    /// puts the file's origin (with `align` "center", the drawing's middle; with `size_from`
    /// "viewbox" as well, the sheet's middle) and its axis runs along `angle`, about as long as
    /// the drawing is large. Text in the drawing joins the group too.
    /// The reply's `group` gives the group. Default: false.
    #[serde(default)]
    pub group: Option<bool>,
    /// `true` puts a Fix constraint on every point the drawing adds (as `sketch.constraint.fix`
    /// does), so it stays where it is put; a circle's or ellipse's radius stays free, and text and
    /// the points the sketch already had are not touched. With `group`, only the group's two
    /// axis ends are fixed (and any point no curve holds), which holds the whole group; Ungroup
    /// Group then leaves its curves free and only the axis line fixed. Default: false.
    #[serde(default)]
    pub fixed: Option<bool>,
    /// DXF only. `true` reads the drawing in 3D: LINE, POINT, POLYLINE (3D vertices) and LWPOLYLINE
    /// keep their Z and come in as 3D lines and points in a 3D sketch (turned on for the sketch).
    /// Arcs, circles, splines, text and blocks are left out. The file's `$INSUNITS` apply, and
    /// `scale`, `width`, `height`, `angle` (about Z), `align` and `at` ([x, y]) place the drawing
    /// as they do in 2D. `group` and `simplify` are refused with it. Default: false, which
    /// flattens onto the sketch plane as before.
    #[serde(default)]
    pub three_d: Option<bool>,
    /// DXF with `three_d` only. The layers to read, by name (any case): only the entities on them
    /// come in. A name the file has no layer for is refused, and the message lists the layers it
    /// does have. Default: every layer.
    #[serde(default)]
    pub layers: Option<Vec<String>>,
    /// DXF 3D import only. `true` puts each layer in a 3D sketch of its own, named after the layer,
    /// when no sketch is being edited; `false` puts everything in one sketch. An edited sketch
    /// always takes everything. Default: true.
    #[serde(default)]
    pub by_layer: Option<bool>,
    /// DXF 3D import only. A closed polyline whose corners lie within this many mm of one plane,
    /// measured after the drawing is placed, is snapped onto that plane (loops that share corners are flattened together and stay joined),
    /// so it is found as a planar 3D loop; one further off is left as measured. Default: none (0):
    /// nothing is moved.
    #[serde(default)]
    pub flatten: Option<f64>,
    /// DXF only. `true` puts the drawing's text in a sketch of its own named "Text", on the same
    /// plane, when no sketch is being edited (an edited sketch keeps its text as before). With
    /// `three_d` this is also the only way text comes in: flat, at each label's X and Y, placed
    /// like the rest, from the `layers` read and not from inside blocks. That sketch lies at the
    /// mean height of the file's points, else the middle of the placed heights. Both sketches are finished. Default: false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_sketch: Option<bool>,
    /// Read only when no sketch is being edited: the plane of the new sketch, as `sketch.create`
    /// takes it. Default: XY. Ignored (and not checked) while a sketch is being edited.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plane: Option<Value>,
    /// Read only when no sketch is being edited: the new sketch's name. Ignored (and not checked)
    /// while a sketch is being edited.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<Value>,
    /// The sketch to insert into: its feature id or its name. Default: the one being edited (a
    /// new one when none is).
    #[serde(default)]
    pub sketch: Option<SketchTarget>,
}

/// Leaves out the keys the handler never reads for this call: `path` next to a `text` that is
/// text, `height` next to a `width`, and `scale` next to either.
fn leave_unread(value: &mut Value) {
    let Some(keys) = value.as_object_mut() else { return };
    if keys.get("text").is_some_and(Value::is_string) {
        keys.remove("path");
    }
    if keys.contains_key("width") {
        keys.remove("height");
    }
    if keys.contains_key("width") || keys.contains_key("height") {
        keys.remove("scale");
    }
}

fn read_keys<'de, D: Deserializer<'de>>(d: D) -> Result<InsertDrawingKeys, D::Error> {
    let mut value = Value::deserialize(d)?;
    leave_unread(&mut value);
    super::path_de::deserialize_value(&value).map_err(|e| D::Error::custom(located(&e)))
}

/// Insert a DXF drawing into a sketch as curves: the active sketch, or a new one when none is
/// being edited. Give the drawing as `path` (an ASCII or a binary DXF file) or as `text` (ASCII
/// DXF). Blocks are expanded. It can be
/// sized, turned and placed. Text in the drawing becomes sketch text. One undo step.
#[derive(Debug)]
pub struct InsertDxfParams(pub InsertDrawingKeys);

/// The keys only an SVG insert reads.
const SVG_ONLY_KEYS: [&str; 2] = ["flip_x", "flip_y"];

impl<'de> Deserialize<'de> for InsertDxfParams {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(d)?;
        if let Some(key) = SVG_ONLY_KEYS.iter().find(|k| value.get(**k).is_some_and(|v| !v.is_null())) {
            return Err(D::Error::custom(whole(format!("`{key}` is for SVG drawings; a DXF is not mirrored on insert"))));
        }
        read_keys(value).map(InsertDxfParams).map_err(D::Error::custom)
    }
}

impl JsonSchema for InsertDxfParams {
    fn schema_name() -> Cow<'static, str> {
        "InsertDxfParams".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let mut schema = InsertDrawingKeys::json_schema(generator);
        schema.insert("description".into(), INSERT_DXF.into());
        schema
    }
}

const INSERT_DXF: &str = "Insert a DXF drawing into a sketch as curves: the active sketch, or a new one when none is being edited. Give the drawing as `path` (an ASCII or a binary DXF file) or as `text` (ASCII DXF). Blocks are expanded. It can be sized, turned and placed. Text in the drawing becomes sketch text. One undo step.";

/// Insert an SVG drawing into a sketch as curves: the active sketch, or a new one when none is
/// being edited. Give the drawing as `path` or as `text`. It can be sized, turned and placed.
/// Text in the drawing becomes sketch text. One undo step.
#[derive(Debug)]
pub struct InsertSvgParams(pub InsertDrawingKeys);

/// The keys only a DXF insert reads.
const DXF_ONLY_KEYS: [&str; 6] = ["three_d", "layers", "by_layer", "flatten", "at_z", "text_sketch"];

impl<'de> Deserialize<'de> for InsertSvgParams {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(d)?;
        if let Some(key) = DXF_ONLY_KEYS.iter().find(|k| value.get(**k).is_some_and(|v| !v.is_null())) {
            return Err(D::Error::custom(whole(format!("`{key}` is for DXF drawings; an SVG has no layers or Z"))));
        }
        read_keys(value).map(InsertSvgParams).map_err(D::Error::custom)
    }
}

impl JsonSchema for InsertSvgParams {
    fn schema_name() -> Cow<'static, str> {
        "InsertSvgParams".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let mut schema = InsertDrawingKeys::json_schema(generator);
        if let Some(props) = schema.get_mut("properties").and_then(Value::as_object_mut) {
            for k in DXF_ONLY_KEYS {
                props.remove(k);
            }
        }
        schema.insert("description".into(), INSERT_SVG.into());
        schema
    }
}

const INSERT_SVG: &str = "Insert an SVG drawing into a sketch as curves: the active sketch, or a new one when none is being edited. Give the drawing as `path` or as `text`. It can be sized, turned and placed. Text in the drawing becomes sketch text. One undo step.";

/// The insert commands need `path` or `text`; the handler says so when both are left out. A
/// `path` it reads (no `text`) is not blank and under 4096 bytes; `maxLength` counts
/// characters, so 4095 is as close as the schema gets. `height` is read only without a `width`
/// and `scale` only without either, so their shapes apply only then, as [`leave_unread`] has it.
fn source_required(schema: &mut Schema) {
    schema.insert("anyOf".into(), source_any_of());
    let Some(props) = schema.get_mut("properties").and_then(Value::as_object_mut) else { return };
    let mut read_only_without = |key: &str| {
        let shape = props.get_mut(key).map(Value::take).unwrap_or_default();
        props.insert(key.into(), serde_json::json!({"description": shape.get("description").cloned().unwrap_or_default()}));
        shape
    };
    let height = read_only_without("height");
    let scale = read_only_without("scale");
    schema.insert(
        "allOf".into(),
        serde_json::json!([
            {"anyOf": [{"required": ["width"]}, {"properties": {"height": height}}]},
            {"anyOf": [{"required": ["width"]}, {"required": ["height"]}, {"properties": {"scale": scale}}]},
        ]),
    );
}

/// `path` is checked by [`source_required`] only when it is read (no `text`).
fn path_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({})
}

/// A drawing's text, as `source_text` reads it: at most 16 MiB, or the handler's refusal.
#[derive(Clone, Debug, PartialEq)]
pub struct DrawingText(pub String);

impl<'de> Deserialize<'de> for DrawingText {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        if text.len() > MAX_DRAWING_BYTES {
            return Err(D::Error::custom(whole("the drawing is too large")));
        }
        Ok(DrawingText(text))
    }
}

impl JsonSchema for DrawingText {
    fn schema_name() -> Cow<'static, str> {
        "DrawingText".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"type": "string"})
    }
}

/// A drawing file name, as `source_text` reads `path`: not blank and under 4096 bytes, or the
/// handler's "give `path` or `text`" (anything but text reads as no `path`).
#[derive(Clone, Debug, PartialEq)]
pub struct DrawingPath(pub String);

impl<'de> Deserialize<'de> for DrawingPath {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::String(s) if !s.trim().is_empty() && s.len() < 4096 => Ok(DrawingPath(s)),
            _ => Err(D::Error::custom(whole("give `path` or `text`"))),
        }
    }
}

/// A size in mm above 0, as the insert commands' `width` and `height` are read.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PositiveMm(pub f64);

/// The message the insert commands give for `width` or `height`: the check puts the key first.
const POSITIVE_MM: &str = "must be a positive number (mm)";

impl<'de> Deserialize<'de> for PositiveMm {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Value::deserialize(d)?.as_f64().filter(|w| w.is_finite() && *w > 0.0).map(PositiveMm).ok_or_else(|| D::Error::custom(POSITIVE_MM))
    }
}

impl JsonSchema for PositiveMm {
    fn schema_name() -> Cow<'static, str> {
        "PositiveMm".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "A size in mm, above 0.", "type": "number", "exclusiveMinimum": 0})
    }
}

/// An angle in degrees as `angle` is read: a number, as large as a design file holds it in
/// radians (it is saved as the group's axis and a text's turn, and the file holds no number past
/// [`solidcraft_doc::format::MAX_REAL`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AngleDegrees(pub f64);

impl AngleDegrees {
    /// `degrees` if a design file can hold it as radians, else why not (the words that follow the
    /// parameter's name).
    pub(crate) fn within_file(degrees: f64) -> Result<f64, String> {
        let most = solidcraft_doc::format::MAX_REAL.to_degrees();
        if degrees.abs() > most {
            return Err(format!(
                "must be a number of degrees within ±{most:e} (a design file holds no angle past {:e} radians), not {degrees:e}",
                solidcraft_doc::format::MAX_REAL
            ));
        }
        Ok(degrees)
    }
}

impl<'de> Deserialize<'de> for AngleDegrees {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let a = Value::deserialize(d)?.as_f64().filter(|a| a.is_finite()).ok_or_else(|| D::Error::custom("must be a number (degrees)"))?;
        Self::within_file(a).map(AngleDegrees).map_err(D::Error::custom)
    }
}

impl JsonSchema for AngleDegrees {
    fn schema_name() -> Cow<'static, str> {
        "AngleDegrees".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "An angle in degrees.", "type": "number"})
    }
}

/// What an insert's `at` places, as `align` is read (the words are case-sensitive).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DrawingAlign {
    /// `at` is where the file's origin goes.
    Origin,
    /// `at` is where the drawing's middle goes, and it turns and scales about it.
    Center,
}

impl JsonSchema for DrawingAlign {
    fn schema_name() -> Cow<'static, str> {
        "DrawingAlign".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "What `at` places: \"origin\" (the file's origin goes there) or \"center\" (the drawing's middle goes there, and it turns and scales about it). Lower case only.",
            "type": "string",
            "enum": ["origin", "center"]
        })
    }
}

impl<'de> Deserialize<'de> for DrawingAlign {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)?.as_str() {
            Some("origin") => Ok(DrawingAlign::Origin),
            Some("center") => Ok(DrawingAlign::Center),
            _ => Err(D::Error::custom("must be \"origin\" or \"center\"")),
        }
    }
}

/// What an insert's `width` and `height` size, as `size_from` is read (the words are
/// case-sensitive).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DrawingSizeFrom {
    /// The bounds of the drawn geometry.
    Geometry,
    /// The SVG sheet: its viewBox, else its width and height.
    Viewbox,
}

impl JsonSchema for DrawingSizeFrom {
    fn schema_name() -> Cow<'static, str> {
        "DrawingSizeFrom".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "What `width` and `height` size: \"geometry\" (the bounds of the drawn geometry) or \"viewbox\" (the SVG sheet: its viewBox, else its width and height). Lower case only.",
            "type": "string",
            "enum": ["geometry", "viewbox"]
        })
    }
}

impl<'de> Deserialize<'de> for DrawingSizeFrom {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)?.as_str() {
            Some("geometry") => Ok(DrawingSizeFrom::Geometry),
            Some("viewbox") => Ok(DrawingSizeFrom::Viewbox),
            _ => Err(D::Error::custom("must be \"geometry\" or \"viewbox\"")),
        }
    }
}

/// The keys `sketch.insert_airfoil` reads. See [`InsertAirfoilParams`], which leaves `path`
/// unread next to a `text`, as the handler does.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = airfoil_source_required)]
pub struct InsertAirfoilKeys {
    /// The file itself, as text. Wins over `path`. At most 1 MiB (`MAX_AIRFOIL_BYTES`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<AirfoilText>,
    /// The file to read (not blank, fewer than 4096 UTF-8 bytes). Used when `text` is not given;
    /// ignored when it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "path_schema")]
    pub path: Option<DrawingPath>,
    /// In place of a file: the number of a NACA 4- or 5-digit section, as text, "2412" or "23012",
    /// with or without "NACA" before it. A third digit of 1 in a 5-digit number is a reflexed
    /// camber line. Refused next to `path` or `text`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub naca: Option<String>,
    /// With `naca`: `true` closes the trailing edge to a point (the last factor of the thickness
    /// formula is 0.1036, not 0.1015). Default: false, open as published, by 2.1 % of the thickness.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sharp: Option<bool>,
    /// The chord in mm, above 0: the file's `x` from 0 to 1 becomes 0 to `chord`.
    #[schemars(with = "PositiveMm")]
    pub chord: PositiveMm,
    /// Where along the chord the section is placed and turned, as a share of the chord: 0 is the
    /// leading edge, 0.25 the quarter-chord point, 1 the trailing edge. Default: 0.
    #[serde(default, deserialize_with = "some", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ChordShare")]
    pub pivot: Option<ChordShare>,
    /// The sketch point, in mm, [x, y], where the pivot goes. Default: [0, 0].
    #[serde(default)]
    pub at: Option<Point2>,
    /// A turn in degrees about the pivot, counter-clockwise in the sketch. Default: 0.
    #[serde(default, deserialize_with = "some", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "AngleDegrees")]
    pub angle: Option<AngleDegrees>,
    /// `true` mirrors the section across its chord line (the upper side goes to negative y),
    /// before the turn. Default: false.
    #[serde(default, deserialize_with = "airfoil_flip")]
    pub flip: Option<bool>,
    /// The distance in mm within which points of the file become one sketch point, 1e-9 to 10 (a
    /// value outside is brought inside; one that is not above 0 reads as the default). Within it
    /// the trailing edge counts as closed. Default: 0.0001.
    #[serde(default)]
    pub tolerance: Option<f64>,
    /// The file's layout, when the content should not decide: "selig" or "lednicer", any case.
    /// Default: told apart by the content.
    #[serde(default)]
    pub format: Option<AirfoilFormatParam>,
    /// Read only when no sketch is being edited: the plane of the new sketch, as `sketch.create`
    /// takes it. Default: XY. Ignored (and not checked) while a sketch is being edited.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plane: Option<Value>,
    /// Read only when no sketch is being edited: the new sketch's name. Ignored (and not checked)
    /// while a sketch is being edited.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<Value>,
    /// The sketch to insert into: its feature id or its name. Default: the one being edited (a
    /// new one when none is).
    #[serde(default)]
    pub sketch: Option<SketchTarget>,
}

/// Insert an airfoil coordinate file (`.dat`, Selig or Lednicer) into a sketch as one fit point
/// spline through every point of the file, at the chord given, with a line across an open
/// trailing edge: into the active sketch, or a new one when none is being edited. Give the file as
/// `path` or as `text`, or a NACA section's number as `naca`. One undo step.
#[derive(Debug)]
pub struct InsertAirfoilParams(pub InsertAirfoilKeys);

impl<'de> Deserialize<'de> for InsertAirfoilParams {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let mut value = Value::deserialize(d)?;
        if let Some(keys) = value.as_object_mut()
            && keys.get("text").is_some_and(Value::is_string)
        {
            keys.remove("path");
        }
        super::path_de::deserialize_value(&value).map(InsertAirfoilParams).map_err(|e| D::Error::custom(located(&e)))
    }
}

impl JsonSchema for InsertAirfoilParams {
    fn schema_name() -> Cow<'static, str> {
        "InsertAirfoilParams".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let mut schema = InsertAirfoilKeys::json_schema(generator);
        schema.insert("description".into(), INSERT_AIRFOIL.into());
        schema
    }
}

const INSERT_AIRFOIL: &str = "Insert an airfoil coordinate file (.dat, Selig or Lednicer) into a sketch as one fit point spline through every point of the file, at the chord given, with a line across an open trailing edge: the active sketch, or a new one when none is being edited. Give the file as `path` or as `text`, or a NACA section's number as `naca`. One undo step.";

/// The command needs `path`, `text` or `naca`; the handler says so when all are left out. A `path` it
/// reads (no `text`) is not blank and under 4096 bytes (`maxLength` counts characters, so 4095 is
/// as close as the schema gets).
fn airfoil_source_required(schema: &mut Schema) {
    let read_path = serde_json::json!({"type": "string", "maxLength": 4095, "pattern": not_blank_pattern()});
    schema.insert(
        "anyOf".into(),
        serde_json::json!([{"required": ["text"]}, {"required": ["path"], "properties": {"path": read_path}}, {"required": ["naca"]}]),
    );
}

/// An airfoil file's text, as the handler reads it: at most 1 MiB, or its refusal.
#[derive(Clone, Debug, PartialEq)]
pub struct AirfoilText(pub String);

impl<'de> Deserialize<'de> for AirfoilText {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        if text.len() > MAX_AIRFOIL_BYTES {
            return Err(D::Error::custom(whole("the airfoil file is too large")));
        }
        Ok(AirfoilText(text))
    }
}

impl JsonSchema for AirfoilText {
    fn schema_name() -> Cow<'static, str> {
        "AirfoilText".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"type": "string"})
    }
}

/// A share of the chord as `pivot` is read: a finite number (0 the leading edge, 1 the trailing
/// edge; outside 0..1 is allowed).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChordShare(pub f64);

impl<'de> Deserialize<'de> for ChordShare {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Value::deserialize(d)?
            .as_f64()
            .filter(|a| a.is_finite())
            .map(ChordShare)
            .ok_or_else(|| D::Error::custom("must be a number (a share of the chord)"))
    }
}

impl JsonSchema for ChordShare {
    fn schema_name() -> Cow<'static, str> {
        "ChordShare".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "A share of the chord: 0 is the leading edge, 1 the trailing edge.", "type": "number"})
    }
}

fn airfoil_flip<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    match Option::<Value>::deserialize(d)? {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(flip)) => Ok(Some(flip)),
        Some(_) => Err(D::Error::custom(whole("`flip` must be true or false"))),
    }
}

/// An airfoil file's layout as `format` is read: "selig" or "lednicer", in any case.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AirfoilFormatParam(pub AirfoilFormat);

impl JsonSchema for AirfoilFormatParam {
    fn schema_name() -> Cow<'static, str> {
        "AirfoilFormat".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "The file's layout: \"selig\" (one loop from the trailing edge) or \"lednicer\" (point counts, then each side from the leading edge), in any case.",
            "type": "string"
        })
    }
}

impl<'de> Deserialize<'de> for AirfoilFormatParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Value::deserialize(d)?
            .as_str()
            .and_then(AirfoilFormat::parse)
            .map(AirfoilFormatParam)
            .ok_or_else(|| D::Error::custom("must be \"selig\" or \"lednicer\""))
    }
}

/// What `sketch.insert_airfoil` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AirfoilInserted {
    /// The sketch the section went into, by feature id.
    pub sketch: u64,
    /// The new sketch's id when no sketch was being edited and one was made; else null.
    pub created_sketch: Option<u64>,
    /// How many curves were added: the spline, and a line across an open trailing edge.
    pub curves: usize,
    /// The name line of the file (empty when it has none), or "NACA" and the number.
    pub name: String,
    /// The layout the file was read as: "selig" or "lednicer"; "naca" for a section drawn from its
    /// number.
    pub format: String,
    /// How many points the file gave (or the section was drawn with), a point written twice in a row counted once.
    pub points: usize,
    /// How many of those became one sketch point with the point before them (within
    /// `tolerance`), so the spline passes near, not through, them.
    pub merged: usize,
    /// "closed" when the first and the last point are within `tolerance` of each other (the
    /// spline ends where it starts, sharp), else "open" (a line across the gap closes the profile).
    pub trailing_edge: String,
    /// The distance in mm between the first and the last point, at the chord given.
    pub te_gap: f64,
    /// How far, at most, in mm a merged point (or the last point of a trailing edge closed within
    /// `tolerance`) is from the spline point that stands for it, at the chord given: the kernel's
    /// certified bound, 0 when no point was merged.
    pub deviation: f64,
    /// How far, at most, in mm the spline strays from the straight lines between the file's
    /// points, at the chord given: the kernel's certified bound of how far the curve bows
    /// between points, most at the nose.
    pub bulge: f64,
    /// The sketch's solve afterwards; null when it was not solved.
    pub info: Option<SketchSolve>,
    /// Everything the call added to the sketch: `{points, curves, constraints, dimensions}`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<Created>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `sketch.insert_dxf` and `sketch.insert_svg` return.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DrawingInserted {
    /// The sketch the drawing went into, by feature id.
    pub sketch: u64,
    /// The new sketch's id when no sketch was being edited and one was made; else null.
    pub created_sketch: Option<u64>,
    /// How many curves were added.
    pub curves: usize,
    /// How many sketch texts were added.
    pub texts: usize,
    /// With `fixed: true`: how many points got a Fix constraint. Left out otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fixed: Option<usize>,
    /// With `group: true`: the group the drawing's curves became. Left out otherwise, and when
    /// the drawing added no curves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<InsertedGroup>,
    /// The sketch's solve afterwards; null when it was not solved.
    pub info: Option<SketchSolve>,
    /// Everything the call added to the sketch: `{points, curves, constraints, dimensions}`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<Created>,
    /// With `text_sketch`: the sketch the drawing's text went into. Left out otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_sketch: Option<u64>,
    /// With a 3D DXF import into one sketch per layer: each layer, its sketch and how many curves
    /// and points it holds. Left out otherwise.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layers: Vec<InsertedLayer>,
    /// What the reading kept as drawn but warns about: each SVG curve SolidCraft's curve check
    /// refuses, by its number in the drawing and its ends, so a body made from it would fail.
    /// Left out when there is none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// One DXF layer of a per-layer 3D import.
#[derive(Debug, Serialize, JsonSchema)]
pub struct InsertedLayer {
    /// The layer's name in the file.
    pub layer: String,
    /// The 3D sketch it went into, by feature id.
    pub sketch: u64,
    /// How many curves and points it holds.
    pub curves: usize,
}

/// The group an insert with `group: true` made: its id, with the axis and origin `sketch.group.make`
/// also replies with.
#[derive(Debug, Serialize, JsonSchema)]
pub struct InsertedGroup {
    /// The group's id.
    pub id: String,
    /// The group's axis, a construction line from its origin along the insert angle: constrain
    /// it to turn the group.
    pub axis: String,
    /// The group's origin, the axis start: constrain it to place the group.
    pub origin: String,
}

/// A sketch's solve, as the sketch commands report it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SketchSolve {
    /// Whether the solve kept the sketch's orientation.
    pub solved: bool,
    /// The degrees of freedom left (0 = fully constrained).
    pub dof: usize,
}

/// Save a sketch's curves as an ASCII DXF: to the file `path`, or, without it, as text in the
/// reply. Construction curves are left out; without `curves`, splines and other curves are
/// written as line segments.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ExportDxfParams {
    /// The sketch: its feature id or its name. Default: the one being edited.
    #[serde(default)]
    pub sketch: Option<SketchTarget>,
    /// The file to write. Default (also when blank): none, and the DXF text is returned.
    #[serde(default)]
    pub path: Option<String>,
    /// The drawing's units (any case): `design` (the design's length unit), `mm`, `in` or
    /// `inch`, `cm`, `m` or `ft`. Default: mm.
    #[serde(default, deserialize_with = "dxf_units")]
    #[schemars(schema_with = "dxf_units_schema")]
    pub units: Option<String>,
    /// The layer of the profiles (blank: the default). Default: `0`.
    #[serde(default, deserialize_with = "dxf_layer")]
    #[schemars(schema_with = "dxf_layer_schema")]
    pub layer: Option<String>,
    /// `single` (any case, the default): everything on `layer`; `roles`: outer loops on
    /// `OUTLINE` and holes on `CUT`.
    #[serde(default, deserialize_with = "dxf_layers")]
    #[schemars(schema_with = "dxf_layers_schema")]
    pub layers: Option<String>,
    /// `true` writes closed loops as LWPOLYLINE with arc bulges. Default: false (LINE and ARC).
    #[serde(default, deserialize_with = "dxf_join")]
    pub join: Option<bool>,
    /// As the flat pattern's DXF. exact: an ellipse as ELLIPSE, splines and the other curves as
    /// SPLINE (an AutoCAD 2000 file). arcs: tangent arcs and lines within 0.001 mm, for machines
    /// that read only those. Default: splines and other curves as line segments.
    #[serde(default)]
    pub curves: Option<super::sheet::DxfCurvesParam>,
}

/// The units `sketch.export_dxf` takes, in lower case (the handler reads them in any case).
const DXF_UNITS: [&str; 7] = ["design", "mm", "in", "inch", "cm", "m", "ft"];

fn dxf_units<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    match Option::<Value>::deserialize(d)? {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(units)) => {
            let lower = units.to_ascii_lowercase();
            if DXF_UNITS.contains(&lower.as_str()) {
                Ok(Some(lower))
            } else {
                Err(D::Error::custom(whole(format!("unsupported unit `{lower}` (use \"design\", \"mm\", \"in\", \"cm\", \"m\", or \"ft\")"))))
            }
        }
        Some(_) => Err(D::Error::custom(whole("`units` must be a string"))),
    }
}

fn dxf_units_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": ["string", "null"], "description": "design, mm, in, inch, cm, m or ft, in any case. Default: mm."})
}

fn dxf_layer<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    match Option::<Value>::deserialize(d)? {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(layer)) => Ok(Some(layer)),
        Some(_) => Err(D::Error::custom(whole("`layer` must be a string"))),
    }
}

fn dxf_layer_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": ["string", "null"], "description": "The profiles' layer (blank: the default). Default: 0."})
}

fn dxf_layers<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    match Option::<Value>::deserialize(d)? {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(layers)) if ["single", "roles"].contains(&layers.to_ascii_lowercase().as_str()) => Ok(Some(layers.to_ascii_lowercase())),
        Some(_) => Err(D::Error::custom(whole("`layers` must be \"single\" or \"roles\""))),
    }
}

fn dxf_layers_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": ["string", "null"], "description": "single or roles, in any case. Default: single."})
}

fn dxf_join<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    match Option::<Value>::deserialize(d)? {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(join)) => Ok(Some(join)),
        Some(_) => Err(D::Error::custom(whole("`join` must be true or false"))),
    }
}

/// What `sketch.export_dxf` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ExportDxfResult {
    #[serde(flatten)]
    pub exported: DxfExported,
    /// What the sketch holds that the file does not.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Where the DXF went.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum DxfExported {
    /// With a `path`: the file was written.
    Written {
        /// The file written, as given.
        path: String,
        /// How many entities it holds.
        entities: usize,
    },
    /// Without one: the DXF as text.
    Text {
        /// The DXF file's text.
        dxf: String,
        /// How many entities it holds.
        entities: usize,
    },
}

/// Save a sketch as an SVG drawing at its real size: to the file `path`, or, without it, as text in
/// the reply. The file's `width` and `height` carry the unit and its `viewBox` is the same size
/// without one, so it opens 1:1. Each closed profile is one closed path with its holes as further
/// sub-paths; circles, arcs and lines stay what they are and other curves are written as line
/// segments. Construction curves are left out.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ExportSvgParams {
    /// The sketch: its feature id or its name. Default: the one being edited.
    #[serde(default)]
    pub sketch: Option<SketchTarget>,
    /// The file to write. Default (also when blank): none, and the SVG text is returned.
    #[serde(default)]
    pub path: Option<String>,
    /// The drawing's unit (any case): `mm`, `cm`, or `in` or `inch`. Default: mm.
    #[serde(default, deserialize_with = "svg_units")]
    #[schemars(schema_with = "svg_units_schema")]
    pub units: Option<String>,
}

/// The units `sketch.export_svg` takes, in lower case (the handler reads them in any case).
const SVG_UNITS: [&str; 4] = ["mm", "cm", "in", "inch"];

fn svg_units<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    match Option::<Value>::deserialize(d)? {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(units)) => {
            let lower = units.to_ascii_lowercase();
            if SVG_UNITS.contains(&lower.as_str()) {
                Ok(Some(lower))
            } else {
                Err(D::Error::custom(whole(format!("unsupported unit `{lower}` (use \"mm\", \"cm\" or \"in\")"))))
            }
        }
        Some(_) => Err(D::Error::custom(whole("`units` must be a string"))),
    }
}

fn svg_units_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": ["string", "null"], "description": "mm, cm, in or inch, in any case. Default: mm."})
}

/// What `sketch.export_svg` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ExportSvgResult {
    #[serde(flatten)]
    pub exported: SvgExported,
    /// What the sketch holds that the file does not.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Where the SVG went.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum SvgExported {
    /// With a `path`: the file was written.
    Written {
        /// The file written, as given.
        path: String,
        /// How many drawn elements it holds (a closed profile with its holes is one).
        elements: usize,
    },
    /// Without one: the SVG as text.
    Text {
        /// The SVG file's text.
        svg: String,
        /// How many drawn elements it holds (a closed profile with its holes is one).
        elements: usize,
    },
}

/// How big a drawing is in its own file, to size it before inserting it: the drawing is read as
/// `sketch.insert_dxf` and `sketch.insert_svg` read it, and its bounds are the answer. Nothing is
/// added to a sketch, so it needs no sketch and changes nothing.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = bounds_source_required)]
pub struct DrawingBoundsParams {
    /// The drawing itself, as text. Wins over `path`. At most 16 MiB (`MAX_DRAWING_BYTES`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<DrawingText>,
    /// The drawing file to read (not blank, fewer than 4096 UTF-8 bytes). Used when `text` is
    /// not given; ignored when it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "path_schema")]
    pub path: Option<DrawingPath>,
    /// Which reader the drawing is read with, in any case: `dxf` reads a DXF, and so does any
    /// other text (`format: "png"` reads an SVG). Left out: a `path` ending in `.dxf` is a DXF,
    /// anything else an SVG.
    #[serde(default, deserialize_with = "drawing_format", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "drawing_format_schema")]
    pub format: Option<String>,
    /// The dots per inch an SVG's pixels are read at, 1 to 10000, as `sketch.insert_svg`'s
    /// `dpi`. Default: 96. For SVG drawings; a DXF has no pixels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dpi: Option<f64>,
    /// Whether to also work out the smallest Simplify distance at which the insert fits a
    /// sketch, as `auto_simplify`. Default: false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fit: Option<bool>,
}

/// The `anyOf` saying a drawing must come from `text` or from a `path` the handler reads.
fn source_any_of() -> Value {
    let read_path = serde_json::json!({"type": "string", "maxLength": 4095, "pattern": not_blank_pattern()});
    serde_json::json!([{"required": ["text"]}, {"required": ["path"], "properties": {"path": read_path}}])
}

/// `sketch.drawing_bounds` has no rule across its keys but the source one.
fn bounds_source_required(schema: &mut Schema) {
    schema.insert("anyOf".into(), source_any_of());
}

/// The drawing's format as `drawing_bounds` reads it: text, and anything but `dxf` (in any case)
/// reads an SVG. A value that is not text is read as no `format` by the handler, and refused here.
fn drawing_format<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    match Option::<Value>::deserialize(d)? {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(format)) => Ok(Some(format)),
        Some(_) => Err(D::Error::custom(whole("`format` must be a string"))),
    }
}

fn drawing_format_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": ["string", "null"], "description": "dxf or any other text, in any case: only dxf reads a DXF. Default: dxf for a path ending in .dxf, otherwise svg."})
}

/// A box around drawn geometry, in millimetres: what `sketch.insert_dxf` and `sketch.insert_svg`
/// size against when the caller gives a `width`. A DXF's coordinates are taken as they are; an
/// SVG's user units are scaled by what its `width` and `viewBox` say, and a file that names no
/// size is read at 96 dpi. The box is in SolidCraft's y-up coordinates, so a file whose y axis
/// points down (an SVG) comes back turned over: a viewBox `0 0 20 10` at 1 mm per unit is
/// `min: [0, -10]`, `max: [20, 0]`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DrawingBox {
    /// The box's lower left corner, `[x, y]` in mm.
    pub min: [f64; 2],
    /// The box's upper right corner, `[x, y]` in mm.
    pub max: [f64; 2],
    /// `max[0] - min[0]`: the box's width in mm.
    pub width: f64,
    /// `max[1] - min[1]`: the box's height in mm.
    pub height: f64,
}

/// What `sketch.drawing_bounds` returns: the box around the drawing's geometry, and the SVG
/// sheet's box when the file has a sheet.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DrawingBoundsResult {
    #[serde(flatten)]
    pub drawing: DrawingBox,
    /// The SVG's sheet: its viewBox, else its width and height. Left out for a DXF, and for an
    /// SVG that names no sheet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sheet: Option<DrawingBox>,
    /// How many drawn entities the file has (lines, arcs, circles, ellipses, splines, conics and
    /// texts): about what the insert adds curves for, so a window can tell whether the sketch
    /// takes the drawing as drawn. This includes text and points, which do not become curves,
    /// and short edges that insertion may collapse when it welds endpoints. Placement, scale
    /// and the insertion tolerance can therefore change the number of curves actually added.
    pub edges: usize,
    /// With `fit`: the smallest Simplify distance, mm on the drawing to 0.01, at which the insert
    /// adds it to a sketch without running out of points or curves: 0 when it fits as drawn.
    /// Left out when no distance up to the cap (a hundredth of the drawing's span, and 100 mm)
    /// does, and when `fit` is not given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_simplify: Option<f64>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

#[cfg(test)]
#[path = "sketch_import_tests.rs"]
mod tests;
