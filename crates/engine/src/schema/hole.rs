//! The contract for `solid.hole` in `cmd/features.rs` (RFC #32260), kept apart from
//! `features.rs` for its size. It replies with `add_feature`'s reply, a
//! [`super::features::FeatureResult`].
//!
//! The handler (`features::hole_with`) reads its parameters from the raw JSON, so each key here
//! reads as the handler reads it and fails with the handler's message. Whether a sketch, a point,
//! an edge or a face exists, whether a value evaluates and fits the part, and which keys go
//! together (`sketch` or `position`, `diameter` or `thread` or `clearance`) stay the handler's to
//! check. Where the handler reads a value of the wrong type as if the key were absent (a `flip`
//! that isn't true or false, a `type` that isn't text), the contract refuses it.

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer};
use serde_json::Value;

use super::check::whole;
use super::features::{ThreadRunoutParam, thread_series};
use super::types::{
    AngleExpr, FeatureCommon, FeatureRefList, HoleToObject, IdOrName, LengthExpr, Point3, StringList, feature_common, present, whitespace_class,
};
use crate::cmd::named_picks::{On, named_pick};
use crate::params;

/// Drill holes: one at a point on a face of a body (`position`), or one at each point of a sketch
/// (`sketch`, with `points` or all of them). A hole is simple, drilled (with a drill point),
/// counterbored or countersunk, through all or to a depth or an object, sized by `diameter`, by a
/// tapped `thread` (drilled with the thread service's drill) or by a bolt's `clearance` (ISO 273),
/// optionally with a recess sized to a screw's `head`. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct HoleParams {
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "HolePosition")]
    pub position: Option<HolePosition>,
    /// True: start the hole at `position` itself, measuring its depths from there, with no run-on
    /// above it. Needs `direction`, a numeric or expression `position` (no sketch points, no
    /// `references`) and no `to`; refused when `position` is already on a face. Default: false.
    #[serde(default)]
    pub from_position: Option<bool>,
    /// The sketch whose points the holes go at, by id or name: one hole at each point, square to
    /// the sketch, into the material on whichever side of its plane it is. With no `points`, every
    /// standalone point and circle centre of the sketch (not line or arc ends, not the origin).
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "IdOrName")]
    pub sketch: Option<IdOrName>,
    /// With `sketch`: the ids of the sketch points to drill at, 1 to 10 000 of them. Default: every
    /// standalone point and circle centre of the sketch.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "StringList")]
    pub points: Option<StringList>,
    /// Upstream sketch features (by id or name) whose live hole-site points (standalone points and
    /// circle centres) are resolved dynamically on every rebuild alongside `sketch` / `points`.
    #[serde(default)]
    pub point_features: Option<FeatureRefList>,
    /// Individual points to exclude from sketches in `point_features`, each as
    /// `"<sketch>:<point_id>"` (or `"<point_id>"` when `point_features` has one sketch). Stored by
    /// each point's own id so excluded points stay out across sketch edits while new points still
    /// get holes.
    #[serde(default)]
    pub excluded_points: Option<StringList>,
    /// Sketch points: drill to the other side of the sketch. Default: false.
    #[serde(default)]
    pub flip: Option<bool>,
    /// With one sketch point and no `flip`: a Single hole that follows the point, drilled into the
    /// face there rather than square to the sketch. With a `position` on a face too, the point may
    /// lie off that face (a sketch on another plane, a projected circle centre): the hole goes
    /// where the point, moved along the face's normal (or `direction`), meets the face, and
    /// follows both the point and the face. Default: false.
    #[serde(default)]
    pub single: Option<bool>,
    #[serde(default)]
    pub direction: Option<HoleDirection>,
    /// The drill's diameter. Required unless `thread` (the thread service's drill) or `clearance`
    /// (ISO 273) sizes it; with either, another drill the thread or the fit takes. Blank text is
    /// the same as left out.
    #[serde(default, deserialize_with = "blank_or_length")]
    #[schemars(schema_with = "blank_or_length_schema")]
    pub diameter: Option<LengthExpr>,
    /// A clearance hole for a metric bolt size, `M1.6` to `M64` (or with its pitch, `M4x0.7`), its
    /// diameter from ISO 273 for `fit`; or a text parameter or words expression that comes to one,
    /// which the hole follows. Ignored for the size when `diameter` is given.
    #[serde(default)]
    pub clearance: Option<String>,
    /// With `clearance`: close, normal or loose (ISO 273; fine, medium and coarse are older names
    /// for them), any case. Default: normal.
    #[serde(default)]
    pub fit: Option<String>,
    /// With `clearance`: the recess the screw's head sits in. `ISO 4762` (socket head) and
    /// `ISO 7380-1` (button head) make a counterbore (so `type` defaults to counterbore), its
    /// diameter the head's dk plus `head_gap` each side, its depth the head's k plus `head_gap`.
    /// `ISO 10642` (countersunk head) makes a 90° countersink (unless `cs_angle` is given), its
    /// diameter the head's dk plus `head_gap` each side. A `cb_diameter`, `cb_depth` or
    /// `cs_diameter` given keeps its value.
    #[serde(default)]
    pub head: Option<String>,
    /// With `head`: the room left each side of the head and below it, 0 up to the head's diameter.
    /// An expression with parameters is kept, so the recess follows them. Default: 0.5 mm.
    #[serde(default)]
    pub head_gap: Option<LengthExpr>,
    /// A print allowance added to the diameter the hole has without it (`diameter`, the
    /// `clearance` bolt's ISO 273 size or the `thread`'s drill), negative to drill smaller; kept as
    /// given, so the hole follows its parameters while it keeps its standard. A recess `head` sizes
    /// grows by it too; one given keeps its size. Not with `modeled`. Blank text is the same as
    /// left out. Default: none.
    #[serde(default, deserialize_with = "blank_or_length")]
    #[schemars(schema_with = "blank_or_length_schema")]
    pub allowance: Option<LengthExpr>,
    /// How deep, measured from the face the hole enters (for a sketch point inside a body, from
    /// the sketch plane), or with `measure_from: "position"` from `position` along the axis.
    /// Default: through all. Blank text is the same as left out.
    #[serde(default, deserialize_with = "blank_or_length")]
    #[schemars(schema_with = "blank_or_length_schema")]
    pub depth: Option<LengthExpr>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "HoleTo")]
    pub to: Option<HoleTo>,
    #[serde(default, deserialize_with = "measure_from")]
    #[schemars(schema_with = "measure_from_schema")]
    pub measure_from: Option<String>,
    /// Up to two straight edges of the hole's face, each `{edge: [x, y, z], distance}`: the centre
    /// goes that far from each edge's line, in the face's plane, and follows the edges. Or one
    /// circle or arc edge, `{circle: [x, y, z], offset?: [x, y]}` (lengths): the centre goes on
    /// the circle's centre, put on the hole's face, moved by the offset square to the circle's
    /// axis (X along world X projected, else world Y), and follows the edge. With a numeric
    /// `position` only, not with `measure_from: "position"`. An edge or circle picked before a
    /// change that moved it goes by its name: `{point: [x, y, z], edge: name, body: name}`.
    #[serde(default)]
    #[schemars(with = "Option<Vec<serde_json::Value>>")]
    pub references: Option<Value>,
    #[serde(default, rename = "type", deserialize_with = "hole_type")]
    #[schemars(schema_with = "hole_type_schema")]
    pub hole_type: Option<String>,
    /// The drill point's angle, more than 0.115° and at most 180° (180° is a flat bottom). On a
    /// simple hole with a `depth` it makes a drilled one. Default for `type: drilled`: 118 deg.
    /// Blank text is the same as left out.
    #[serde(default, deserialize_with = "blank_or_angle")]
    #[schemars(schema_with = "blank_or_angle_schema")]
    pub tip_angle: Option<AngleExpr>,
    /// Counterbore: its diameter. Required with `type: counterbore` unless `head` sizes it.
    #[serde(default)]
    pub cb_diameter: Option<LengthExpr>,
    /// Counterbore: its depth, measured from where `depth` is. Required with `type: counterbore`
    /// unless `head` sizes it.
    #[serde(default)]
    pub cb_depth: Option<LengthExpr>,
    /// Counterbore only: two 3D-printing bridge layers this thick below its floor, a slot along X
    /// then a square (e.g. 0.2 mm).
    #[serde(default)]
    pub bridge: Option<LengthExpr>,
    /// Countersink: its diameter at the face. Required with `type: countersink` unless `head`
    /// sizes it.
    #[serde(default)]
    pub cs_diameter: Option<LengthExpr>,
    /// Countersink: the cone's included angle. Default: 90 deg. Blank text is the same as left
    /// out.
    #[serde(default, deserialize_with = "blank_or_angle")]
    #[schemars(schema_with = "blank_or_angle_schema")]
    pub cs_angle: Option<AngleExpr>,
    /// Countersink only: a cylindrical access pocket above the cone, this deep from where the hole
    /// starts (e.g. 1 mm), 0 or more.
    #[serde(default)]
    pub head_clearance: Option<LengthExpr>,
    /// The least material the hole must leave beside it, under a blind one and between its own
    /// holes, more than 0 (e.g. 1.6 mm for a heat-set insert). Measured from the drilled wall on
    /// every rebuild: the hole warns when there is less, and is cut all the same. Default: not
    /// measured.
    #[serde(default)]
    pub min_wall: Option<LengthExpr>,
    #[serde(default, deserialize_with = "far_seat")]
    #[schemars(schema_with = "far_seat_schema")]
    pub far: Option<Value>,
    /// A tapped hole: the thread's designation as the thread service reads it, of any of its
    /// series ("M6", "M7x0.9", "1/4-20 UNC", "G 1/4", "Rp 1/4", "1/4-18 NPT", "Tr20x4", or a
    /// custom "Custom 10x1.5x60"), or a text parameter or expression that comes to one. It has an
    /// internal side. Drilled with the service's drill unless `diameter` or `clearance` is
    /// given. Cosmetic unless `modeled`. Blank text is the same as left out.
    #[serde(default)]
    pub thread: Option<String>,
    #[serde(default, deserialize_with = "thread_series")]
    #[schemars(schema_with = "series_schema")]
    pub series: Option<String>,
    #[serde(default, deserialize_with = "hand")]
    #[schemars(schema_with = "hand_schema")]
    pub hand: Option<String>,
    /// Needs `thread`: the tapped thread's tolerance class, one of the internal classes the
    /// thread service gives it (6H, 2B, ...); a G or Rp hole takes `internal`, the one tolerance
    /// its standard gives it, with no class letter. Saved for drawings, it bounds a `diameter`
    /// given and, with `modeled`, sets the size the thread is made at, the middle of the class.
    /// Blank text is none.
    #[serde(default)]
    pub thread_class: Option<String>,
    /// Needs `thread`: how deep the thread goes, a positive length independent of the drill's
    /// depth. Default: the whole useful cylindrical wall.
    #[serde(default)]
    pub thread_depth: Option<LengthExpr>,
    /// Needs `thread`: cut the tapped thread into the wall, as `solid.thread`'s modelled thread,
    /// the hole drilled at the thread's minor diameter. False: a cosmetic thread, listed only.
    /// Default: false.
    #[serde(default)]
    pub modeled: Option<bool>,
    /// Needs `modeled`: the thread's inner end, towards the bottom, fades out over this length
    /// (standard 2.5 pitches, short 1.25 pitches, ISO 3508). 0 or left out: the groove stops
    /// square.
    #[serde(default)]
    pub ease_out: Option<ThreadRunoutParam>,
    /// The bodies to drill, as `participants` (which wins when both are given); `["*"]` every
    /// body. Default: `body` when given; else, for holes at the points of a sketch on a body's
    /// face, that body; else the bodies at `position` (the shown ones while some are hidden).
    #[serde(default)]
    pub targets: Option<StringList>,
    /// Upstream features whose live created or modified bodies are dynamically drilled alongside
    /// `targets`.
    #[serde(default)]
    pub target_features: Option<super::types::FeatureRefList>,
    /// The body the position was picked on: the point is read in that body's frame (a moved
    /// component's). With no `targets` or `participants` it is the only body drilled; when either
    /// is given it must be among them (or `["*"]`). `target_features` count like `targets`: the
    /// bodies they make are among those named. A name that no body has is refused.
    #[serde(default)]
    pub body: Option<String>,
    /// Sketch points: a point inside a body starts its hole at the body's surface whatever plane
    /// the sketch lies on, as designs saved before #11538 drilled. Set on those holes, so they stay
    /// as they were when edited. Default: false.
    #[serde(default)]
    pub old_surface_start: Option<bool>,
    /// A direction that leaves the face the hole starts on is mirrored into it, as designs saved
    /// before an explicit direction was kept drilled. Set on those holes, so they stay as they
    /// were when edited. Default: false.
    #[serde(default)]
    pub mirror_outward: Option<bool>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// Hole's `position`: `[x, y, z]` of numbers (or `{x, y, z}`), or `[x, y, z]` whose coordinates
/// may be length expressions, which the hole keeps and follows. As the handler reads it, with its
/// messages; whether the expressions evaluate is the handler's to check.
#[derive(Clone, Debug, PartialEq)]
pub struct HolePosition(pub Value);

impl<'de> Deserialize<'de> for HolePosition {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        match &v {
            Value::Array(a) if a.len() == 3 && a.iter().any(Value::is_string) => {
                if a.iter().all(|c| c.is_string() || c.is_number()) {
                    Ok(HolePosition(v))
                } else {
                    Err(D::Error::custom(whole("`position` must be [x, y, z]: numbers or length expressions")))
                }
            }
            _ if params::vec3(&v).is_some() => Ok(HolePosition(v)),
            _ if let Some(pick) = named_pick(&v) => match pick {
                Ok(pick) if pick.on == On::Face => Ok(HolePosition(v)),
                Ok(_) => Err(D::Error::custom(whole("`position` must be a place on a face"))),
                Err(why) => Err(D::Error::custom(whole(format!("`position`: {why}")))),
            },
            _ => Err(D::Error::custom(whole("`position` must be [x, y, z], numbers or length expressions (or give `sketch` and `points`)"))),
        }
    }
}

impl JsonSchema for HolePosition {
    fn schema_name() -> Cow<'static, str> {
        "HolePosition".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let length = generator.subschema_for::<LengthExpr>();
        let c = json_schema!({"type": "number", "exclusiveMinimum": -1e9, "exclusiveMaximum": 1e9});
        json_schema!({
            "description": "Where the hole starts, in mm: a point on a face of a body, as [x, y, z] of numbers or length expressions the hole follows (or {\"x\", \"y\", \"z\"} of numbers). The hole starts at that face and its depths are measured from it; material above it is left standing. A point off the part with a `direction` and a `depth` or `to` moves along the direction to the first face it meets (the reply's `note` says how far); a point on no face is otherwise refused. A place picked before a change of the design that moved its face goes by the face's name, {\"point\", \"face\", \"body\"}: the hole starts straight across from it on the face as it is now. Required unless `sketch` gives the points.",
            "anyOf": [
                {"type": "array", "items": length, "minItems": 3, "maxItems": 3},
                {"type": "object", "properties": {"x": c, "y": c, "z": c}, "required": ["x", "y", "z"]},
                named_schema(generator, "face")
            ]
        })
    }
}

/// A place on the face, edge or vertex that `key` names, as [`named_pick`] reads it.
fn named_schema(generator: &mut SchemaGenerator, key: &str) -> Schema {
    let point = generator.subschema_for::<Point3>();
    let name = json_schema!({"type": "string", "minLength": 1, "maxLength": 512});
    json_schema!({
        "type": "object",
        "properties": {"point": point, key: name, "body": name},
        "required": ["point", key, "body"],
        "additionalProperties": false,
        "description": "A place picked before a change of the design that moved what it lies on, by that one's name (as `model.faces` lists a face) and its body's: the place goes with it."
    })
}

/// Hole's `to`: a [`HoleToObject`], or a place on a named face, edge or vertex, as [`named_pick`]
/// reads it. Kept as given, for the handler.
#[derive(Clone, Debug, PartialEq)]
pub struct HoleTo(pub Value);

impl<'de> Deserialize<'de> for HoleTo {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        match named_pick(&v) {
            Some(Ok(_)) => Ok(HoleTo(v)),
            Some(Err(why)) => Err(D::Error::custom(whole(format!("`to`: {why}")))),
            None => HoleToObject::deserialize(v).map(|HoleToObject(v)| HoleTo(v)).map_err(D::Error::custom),
        }
    }
}

impl JsonSchema for HoleTo {
    fn schema_name() -> Cow<'static, str> {
        "HoleTo".into()
    }
    fn inline_schema() -> bool {
        true
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let object = generator.subschema_for::<HoleToObject>();
        let [face, edge, vertex] = ["face", "edge", "vertex"].map(|key| named_schema(generator, key));
        json_schema!({"anyOf": [object, face, edge, vertex]})
    }
}

/// Hole's `direction`: `[x, y, z]` (or `{x, y, z}`) of numbers or unitless expressions, as
/// `features::axis_expr_form` reads it, but not an axis's name (the handler refuses text), with the
/// handler's message.
#[derive(Clone, Debug, PartialEq)]
pub struct HoleDirection(pub Value);

impl<'de> Deserialize<'de> for HoleDirection {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        if !v.is_string() && crate::cmd::axis_expr_form(&v).is_ok() {
            return Ok(HoleDirection(v));
        }
        Err(D::Error::custom(whole("`direction` must be a non-zero [x, y, z] of numbers or unitless expressions such as \"-sin(t)\"")))
    }
}

impl JsonSchema for HoleDirection {
    fn schema_name() -> Cow<'static, str> {
        "HoleDirection".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let c = json_schema!({"anyOf": [{"type": "number"}, generator.subschema_for::<super::types::NumberExpr>()]});
        json_schema!({
            "description": "The way the hole is drilled: a non-zero [x, y, z] (or {\"x\", \"y\", \"z\"}), each a number or an expression with no unit such as \"-sin(t)\", which the hole follows as the parameters change. Default: into the face, against its outward normal (where faces of several bodies meet there, the face of a body in `targets`). One that leaves the face is kept: the hole removes nothing and says so. Ignored with sketch points unless `single`.",
            "anyOf": [
                {"type": "array", "items": c, "minItems": 3, "maxItems": 3},
                {"type": "object", "properties": {"x": c, "y": c, "z": c}, "required": ["x", "y", "z"]}
            ]
        })
    }
}

/// A schema for blank text, which the handler reads as the key left out.
fn blank_text() -> Value {
    serde_json::json!({"type": "string", "pattern": format!("^[{}]*$", whitespace_class())})
}

fn is_blank(v: &Value) -> bool {
    v.as_str().is_some_and(|t| t.trim().is_empty())
}

/// A length as [`LengthExpr`] reads it, where blank text and `null` are left out.
pub(super) fn blank_or_length<'de, D: Deserializer<'de>>(d: D) -> Result<Option<LengthExpr>, D::Error> {
    let v = Value::deserialize(d)?;
    if v.is_null() || is_blank(&v) {
        return Ok(None);
    }
    LengthExpr::deserialize(v).map(Some).map_err(D::Error::custom)
}

pub(super) fn blank_or_length_schema(generator: &mut SchemaGenerator) -> Schema {
    let length = generator.subschema_for::<LengthExpr>();
    json_schema!({"anyOf": [length, blank_text(), {"type": "null"}]})
}

/// An angle as [`AngleExpr`] reads it, where blank text and `null` are left out, as the handler
/// leaves them out (`tip_angle`, `cs_angle`).
fn blank_or_angle<'de, D: Deserializer<'de>>(d: D) -> Result<Option<AngleExpr>, D::Error> {
    let v = Value::deserialize(d)?;
    if v.is_null() || is_blank(&v) {
        return Ok(None);
    }
    AngleExpr::deserialize(v).map(Some).map_err(D::Error::custom)
}

fn blank_or_angle_schema(generator: &mut SchemaGenerator) -> Schema {
    let angle = generator.subschema_for::<AngleExpr>();
    json_schema!({"anyOf": [angle, blank_text(), {"type": "null"}]})
}

/// A word the handler takes from a closed list, refusing any other text with `unknown`'s message.
/// `null` is left out.
fn word<'de, D: Deserializer<'de>>(d: D, words: &[&str], unknown: impl Fn(&str) -> String) -> Result<Option<String>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        Value::String(s) if words.contains(&s.as_str()) => Ok(Some(s)),
        Value::String(s) => Err(D::Error::custom(whole(unknown(&s)))),
        _ => Err(D::Error::custom(format!("must be one of {}", words.join(", ")))),
    }
}

fn hole_type<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    word(d, &["simple", "drilled", "counterbore", "countersink"], |t| format!("unknown hole type `{t}`"))
}

fn hole_type_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "simple; drilled (with a drill point, `tip_angle`); counterbore (`cb_diameter`, `cb_depth`, `bridge`); countersink (`cs_diameter`, `cs_angle`, `head_clearance`). Default: counterbore or countersink as `head` needs, else simple.",
        "type": ["string", "null"],
        "enum": ["simple", "drilled", "counterbore", "countersink", null]
    })
}

fn hand<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    word(d, &["right", "left"], |h| format!("unknown hand `{h}` (right or left)"))
}

fn hand_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "Needs `thread`: the tapped thread's hand, right or left. Default: right.",
        "type": ["string", "null"],
        "enum": ["right", "left", null]
    })
}

/// Hole's `measure_from`, with the handler's message for anything but its two words.
fn measure_from<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        Value::String(s) if s == "entry_face" || s == "position" => Ok(Some(s)),
        _ => Err(D::Error::custom(whole("`measure_from` must be \"entry_face\" or \"position\""))),
    }
}

fn measure_from_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "Where `depth` and `cb_depth` start: entry_face, the face the hole enters; or position, `position` itself along the axis, which may then lie above the face (the depths reach that much less far into the material) or inside the body (that much further), with `direction` given for a position off every face. A depth that would end at or above the entry face is refused; `thread_depth` still counts from the wall's entry. Not with `references`. Default: entry_face.",
        "type": ["string", "null"],
        "enum": ["entry_face", "position", null]
    })
}

fn series_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "Needs `thread`: the series the tapped thread is of, by its key (iso_metric_coarse, iso_metric_fine, mj, unc, unf, unef, un_constant_pitch, uns, unj, npt, nptf, npsm, npsl, npsh, bspp_g, bspt_r, pg, acme, stub_acme, trapezoidal, square, buttress_metric, buttress_inch, whitworth_bsw, whitworth_bsf, ba, knuckle, sti_inch, sti_metric, camera_filter, custom) or the catalogue's name for it (`UNC`, `Whitworth BSW`, `Custom`); matching ignores case and surrounding spaces. The designation must name a thread of it. Blank text is the same as left out.",
        "type": ["string", "null"]
    })
}

/// Hole's `far`: `"same"`, or a seat object (whose keys the handler checks), with the handler's
/// message for anything else. `null` is left out.
fn far_seat<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        v @ Value::Object(_) => Ok(Some(v)),
        Value::String(s) if s == "same" => Ok(Some(Value::String(s))),
        _ => Err(D::Error::custom(whole("`far` must be \"same\" or {type: counterbore|countersink, …}"))),
    }
}

fn far_seat_schema(generator: &mut SchemaGenerator) -> Schema {
    let length = generator.subschema_for::<LengthExpr>();
    let angle = generator.subschema_for::<AngleExpr>();
    json_schema!({
        "description": "A seat on the far side, cut into the face where the hole comes out of the part for the last time along its axis: {type: counterbore, cb_diameter, cb_depth}, {type: countersink, cs_diameter, cs_angle? (default 90 deg)}, or \"same\" for the hole's own counterbore or countersink. Needs through all, or a `depth` or `to` that ends on that face.",
        "anyOf": [
            {"type": "string", "enum": ["same"]},
            {"type": "object", "properties": {
                "type": {"type": "string", "enum": ["counterbore", "countersink"]},
                "cb_diameter": length.clone(),
                "cb_depth": length.clone(),
                "cs_diameter": length,
                "cs_angle": angle
            }, "required": ["type"]},
            {"type": "null"}
        ]
    })
}

#[cfg(test)]
#[path = "hole_tests.rs"]
mod tests;
