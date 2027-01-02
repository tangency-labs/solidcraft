//! Contracts and result types for the commands in `cmd/parts.rs`: standard parts (#11003).

use std::borrow::Cow;
use std::collections::BTreeMap;

use cad_values::Vec3;
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::check::whole;
use super::types::{Direction3, Point3};
use crate::params;

/// List the standard part families, or one family's sizes with their dimensions (mm).
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct PartsLibraryParams {
    /// One family, as the list names it (default: every family).
    #[serde(default)]
    pub family: Option<String>,
}

/// Insert a standard part as a new component: seated in holes with a rigid joint each (`at`),
/// placed at a point (`point`) or at many (`placements`), or at the origin. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct PartsInsertParams {
    /// The family, as `parts.library` lists it: socket_head_cap_screw, button_head_cap_screw,
    /// countersunk_socket_screw, pan_head_screw, socket_head_cap_screw_hexalobular (Torx, ISO 14579;
    /// also taken as iso_14579), pan_head_screw_hexalobular (Torx, ISO 14583; also taken as
    /// iso_14583), countersunk_screw_hexalobular (Torx, ISO 14581; also taken as iso_14581), hex_bolt, hex_nut, hex_nut_thin (ISO 4035; also taken
    /// as iso_4035), coupling_nut (DIN 6334; also taken as din_6334),
    /// hex_nut_flange (ISO 4161; also taken as iso_4161 or flange_nut),
    /// washer, set_screw, dowel_pin, parallel_pin_unhardened (ISO 2338; also taken as iso_2338),
    /// bearing, hex_bolt_gost, socket_head_cap_screw_gost, set_screw_gost, hex_nut_gost,
    /// hex_nut_thin_gost, washer_gost, washer_large_gost, dowel_pin_gost, hex_cap_screw_inch,
    /// socket_head_cap_screw_inch, button_head_cap_screw_inch, countersunk_socket_screw_inch (82°),
    /// set_screw_cup_inch, hex_nut_inch, machine_screw_nut_inch, washer_sae, washer_uss,
    /// lock_washer_inch, washer_narrow (ISO 7092 / DIN 433; also taken as iso_7092, din_433 or
    /// narrow_washer), washer_large (ISO 7093-1 / DIN 9021; also taken as iso_7093, din_9021 or
    /// fender_washer), washer_extra_large (ISO 7094; also taken as iso_7094), wood_screw or tee_nut.
    #[serde(deserialize_with = "family")]
    pub family: String,
    /// The size, as `parts.library` lists it: `M6`, `M10x1` with one of the size's `fine_pitches`
    /// (hex_bolt, hex_nut, socket_head_cap_screw), `608` or `683ZZ` for a bearing, `1/2-13 UNC` or
    /// `#10-32 UNF` for an inch screw or nut, `1/2` or `#10` for an inch washer, `4` for a wood screw. Left out with `at` or
    /// `picks`: the size the first picked hole was made for.
    #[serde(default, deserialize_with = "size")]
    #[schemars(schema_with = "size_schema")]
    pub size: Option<String>,
    #[serde(default, deserialize_with = "length")]
    #[schemars(schema_with = "length_schema")]
    pub length: Option<f64>,
    #[serde(default)]
    pub at: Option<HolePicks>,
    /// Structured face or edge selections on bore walls, countersinks, their rims, or flat faces
    /// (at most 1000). Preserves the exact picked surface when coordinates would be ambiguous.
    /// Mutually exclusive with `at`.
    #[serde(default)]
    #[schemars(length(min = 1, max = 1000))]
    pub picks: Option<Vec<BorePick>>,
    /// Without `at`: where the part's origin goes, with no joint.
    #[serde(default)]
    pub point: Option<Point3>,
    /// With `point`: the direction the part's +Z turns to (default +Z), a non-zero `[x, y, z]`.
    #[serde(default)]
    pub direction: Option<Direction3>,
    /// Many free poses at once: one component, placed once per item (at most 1000), with no
    /// joints, in the parent component's frame. Each item is `{point, direction?, x_axis?}` or
    /// `{matrix}`. Not with `at`, `picks`, `point` or `direction`.
    #[serde(default)]
    #[schemars(length(min = 1, max = 1000))]
    pub placements: Option<Vec<PartPlacement>>,
    /// The component the new part goes inside, by id or name (default: the active component).
    /// Its placements (`point`, `placements`) are in this component's frame.
    #[serde(default, deserialize_with = "parent")]
    #[schemars(schema_with = "parent_schema")]
    pub parent: Option<String>,
    /// The component's name (default: the part's, such as `Socket Head Cap Screw M6x20`).
    #[serde(default)]
    pub name: Option<String>,
    /// The new body's name (default: the next free `Body1`, `Body2`…), as `solid.box` takes it: a
    /// name another body has isn't given twice. `created_bodies` replies with the name it got.
    #[serde(default)]
    pub body_name: Option<String>,
    /// Turn the part over from the way it is placed: with `at`, head into the material and shank
    /// out of the face; with `point`, its +Z against `direction`; with `placements`, each turned
    /// over about its own X axis, its +X kept (default false).
    #[serde(default)]
    pub flip: Option<bool>,
    /// With `at` or `picks`: how far each part is moved out of its face along the hole, in mm, negative into the hole.
    /// It is its joint's offset, so an expression makes the part follow the parameters it names.
    #[serde(default)]
    pub offset: Option<super::joints::JointValue>,
    /// Physical material for the generated solid (default: "Steel").
    #[serde(default)]
    pub material: Option<String>,
    /// For a part with a metric thread: `cosmetic` (default: recorded on the face, the body
    /// unchanged) or `modeled` (cut into the body over the standard's thread length from the tip,
    /// the start chamfered; slower, and refused past 80 turns).
    #[serde(default)]
    pub thread: Option<String>,
    /// For an ISO plain washer (`washer`, `washer_narrow`): its hardness class, `200 HV`, `300 HV`
    /// or `380 HV`, saved as a part property. Left out: none is recorded.
    #[serde(default)]
    #[schemars(schema_with = "hardness_class_schema")]
    pub hardness_class: Option<String>,
    /// For a screw or bolt: its property class (ISO 898-1), saved as a part property. A washer
    /// of 200 HV under a screw of 10.9 or 12.9 makes the insert warn.
    #[serde(default)]
    #[schemars(schema_with = "property_class_schema")]
    pub property_class: Option<String>,
    /// The material it is made in, one of the family's own (`materials` in `parts.library`: `8.8`,
    /// `10.9`, `12.9`, `A2`, `A4`, `Aluminium` for a threaded part and a washer, `Steel`, `A1`,
    /// `A4` for a pin), saved as a part property and added to the name the insert gives it
    /// (`Socket Head Cap Screw M3x20 A2`). Left out: the name keeps to the size.
    #[serde(default)]
    #[schemars(schema_with = "grade_schema")]
    pub grade: Option<String>,
    /// A screw's length from the stack of its hole (default false; `length` wins when given):
    /// with `at`, the coaxial bores under each picked rim are measured (clamped plates with
    /// clearance holes, then a tapped hole) and the shortest standard length that engages the
    /// tapped layer by `min_engagement_d` diameters without passing a blind tapped hole's floor
    /// less two thread pitches (bottoming clearance) is taken. The engagement is capped at the
    /// tapped layer's depth, with a warning. With no tapped layer and `through_bolt`, it clears a
    /// nut and two thread pitches.
    /// When nothing fits, the default length stays and `warnings` says why. A boolean rather
    /// than `length: "auto"`, which `length`'s number contract (shared with `parts.resize`)
    /// would refuse.
    #[serde(default)]
    pub auto_length: Option<bool>,
    /// With `auto_length`: the thread's engagement as a multiple of the nominal diameter
    /// (above 0, at most 10; default 1.5).
    #[serde(default)]
    #[schemars(schema_with = "engagement_schema")]
    pub min_engagement_d: Option<f64>,
    /// With `auto_length`: the thickness in mm of washers under the head that are NOT placed in
    /// the model (0 to 100, default 0). A pick on a placed washer already counts it, and this is
    /// then ignored with a warning.
    #[serde(default)]
    #[schemars(range(min = 0.0, max = 100.0))]
    pub washer_thickness_mm: Option<f64>,
    /// With `auto_length`: with no tapped layer, size the screw for a nut (its height) and two
    /// thread pitches of protrusion (default false).
    #[serde(default)]
    pub through_bolt: Option<bool>,
}

/// One free pose of `parts.insert`'s `placements`: `point` with `direction?` and `x_axis?`, or a
/// `matrix`, in the parent component's frame.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct PartPlacement {
    /// Where the part's seating plane's centre (its origin) goes.
    #[serde(default)]
    pub point: Option<Point3>,
    /// The way the part's +Z points, from the shank's tip toward the head (default `[0, 0, 1]`);
    /// non-zero.
    #[serde(default)]
    pub direction: Option<Direction3>,
    /// The way the part's +X points, which sets its turn about `direction` (only its part across
    /// `direction` counts; not parallel to it). Default: the shortest turn from +Z to
    /// `direction`, as `point` places a single part.
    #[serde(default)]
    pub x_axis: Option<Direction3>,
    /// Instead of `point`, `direction` and `x_axis`: the whole pose as a rigid row-major 3x4 or
    /// 4x4 matrix, as `occurrence.move`'s `to_matrix` takes it.
    #[serde(default)]
    pub matrix: Option<super::component::MatrixParam>,
}

fn parent<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        Value::Number(n) => Ok(Some(n.to_string())),
        Value::String(s) => Ok(Some(s)),
        _ => Err(D::Error::custom("`parent` must be a component's id or name")),
    }
}

fn parent_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "The component the new part goes inside, by id or name (default: the active component).",
        "type": ["number", "string", "null"]
    })
}

fn hardness_class_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "For an ISO plain washer (washer, washer_narrow): its hardness class, saved as a part property (default: none recorded). The spelling is one of the listed values; the command also reads `300hv`.",
        "type": ["string", "null"],
        "enum": ["200 HV", "300 HV", "380 HV", null]
    })
}

fn grade_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "The material the part is made in: one of the family's own, as `parts.library` lists them under `materials` (8.8, 10.9, 12.9, A2, A4, Aluminium for a screw, bolt, nut or washer; Steel, A1, A4 for a pin; none for a bearing or an ASME B18.3 inch screw). Saved as a part property and added to the generated name.",
        "type": ["string", "null"]
    })
}

fn property_class_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "For a screw or bolt: its property class (ISO 898-1), saved as a part property. A washer of 200 HV under a 10.9 or 12.9 screw makes the insert warn.",
        "type": ["string", "null"],
        "enum": ["4.6", "4.8", "5.6", "5.8", "6.8", "8.8", "9.8", "10.9", "12.9", null]
    })
}

/// Resolve bore picks before placing custom hardware. Each pick names its world body.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct PartsSeatsParams {
    #[schemars(length(min = 1, max = 1000))]
    pub picks: Vec<BorePick>,
    /// Major shank diameter in mm for a 90-degree countersunk head.
    #[serde(default)]
    pub countersunk_shank_diameter: Option<f64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct BorePick {
    #[serde(rename = "type")]
    pub kind: BorePickKind,
    pub body: String,
    pub index: usize,
    pub point: Point3,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum BorePickKind {
    Edge,
    Face,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct PartsSeats {
    pub seats: Vec<BoreSeat>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// The size the hole a pick names was made for, in one family: what `parts.insert` makes there
/// when it is given no `size`.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct PartsHoleSizeParams {
    /// The family, as `parts.library` lists it.
    #[serde(deserialize_with = "family")]
    pub family: String,
    /// One face or edge selection on a hole's bore wall or rim (the first pick is answered).
    #[serde(default)]
    #[schemars(length(min = 1, max = 1000))]
    pub picks: Vec<BorePick>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct PartsHoleSize {
    /// The hole's diameter (mm).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diameter: Option<f64>,
    /// The family's size the hole was made for, when one fits it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<String>,
    /// The thread the hole's own feature taps it with, when one does.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct BoreSeat {
    /// Index of the first pick of this hole.
    pub pick_index: usize,
    /// Use as the host side of joint.create.
    pub origin: BoreOrigin,
    pub point: [f64; 3],
    pub normal: [f64; 3],
    pub x_dir: [f64; 3],
    /// From the bore end to the shank/head junction along the outward normal, in mm.
    pub shank_offset: f64,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct BoreOrigin {
    pub body: String,
    pub occurrence: u64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub path: Vec<u64>,
    pub circle: String,
    pub end: String,
    /// The flat end is reached over widening internal cones from the cylindrical wall.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub past_chamfer: bool,
}

/// Change an inserted standard part's size or length, rebuilding it in place; its joints keep it
/// seated. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct PartsResizeParams {
    /// The part's component, by id or name.
    #[serde(deserialize_with = "component")]
    #[schemars(schema_with = "component_schema")]
    pub component: String,
    /// The new size (default: the part's).
    #[serde(default)]
    pub size: Option<String>,
    /// A weld-on part's dimensions in mm by their keys, as `weld.part.edit` takes them.
    #[serde(default)]
    pub typed: Option<BTreeMap<String, f64>>,
    #[serde(default, deserialize_with = "length")]
    #[schemars(schema_with = "length_schema")]
    pub length: Option<f64>,
    /// `cosmetic` or `modeled`, as `parts.insert` takes it (left out: as the part has it).
    #[serde(default)]
    pub thread: Option<String>,
}

/// The family, with the handler's message for anything that isn't text.
fn family<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    match Value::deserialize(d)? {
        Value::String(s) => Ok(s),
        _ => Err(D::Error::custom(whole("`family` is required (parts.library)"))),
    }
}

/// The size, with the handler's message for anything that isn't text: left out or `null` where the
/// hole picked chooses it.
fn size<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    match Value::deserialize(d)? {
        Value::String(s) => Ok(Some(s)),
        Value::Null => Ok(None),
        _ => Err(D::Error::custom(whole("`size` must be text"))),
    }
}

fn size_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "The size, as parts.library lists it (M6, M10x1 with one of its fine_pitches, 608 for a bearing, 1/2-13 UNC for an inch screw). Left out with `at` or `picks`: the size the first picked hole was made for.",
        "type": ["string", "null"]
    })
}

/// A part's length, as the handler reads it: `null` is the default, else above 0 and at most
/// 2000 mm.
fn length<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        v => v
            .as_f64()
            .and_then(params::finite)
            .filter(|l| *l > 0.0 && *l <= 2000.0)
            .map(Some)
            .ok_or_else(|| D::Error::custom(whole("`length` must be 0…2000 mm"))),
    }
}

fn length_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "For screws, bolts, set screws, pins and wood screws: the length in mm, inch parts too (default: a standard length near 2.5 diameters); for a tee nut, its overall height, one of its size's (default: the lowest).",
        "type": ["number", "null"],
        "exclusiveMinimum": 0,
        "maximum": 2000
    })
}

fn engagement_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "With auto_length: the thread's engagement as a multiple of the nominal diameter (above 0, at most 10; default 1.5).",
        "type": ["number", "null"],
        "exclusiveMinimum": 0,
        "maximum": 10
    })
}

/// A component's id or name, as the resize reads it, with its message.
fn component<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    match Value::deserialize(d)? {
        Value::Number(n) => Ok(n.to_string()),
        Value::String(s) => Ok(s),
        _ => Err(D::Error::custom("must be an id or a name")),
    }
}

fn component_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"description": "The part's component, by id or name.", "type": ["number", "string"]})
}

/// The most holes one insert seats a part in.
const MAX_HOLES: usize = 1000;

/// Points on the rims or walls of holes, as the insert reads them: one point, or a list of up to
/// 1000 (a list's first item is a list, or it is empty), with its messages. The part seats on
/// each hole's face with a rigid joint, placed once per hole as one component.
#[derive(Clone, Debug, PartialEq)]
pub struct HolePicks(pub Vec<Vec3>);

impl<'de> Deserialize<'de> for HolePicks {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let fail = || D::Error::custom(whole("`at` must be [x,y,z] or a list of them"));
        let one = |v: &Value| params::vec3(v).ok_or_else(fail);
        match Value::deserialize(d)? {
            Value::Array(list) if list.first().is_some_and(Value::is_array) || list.is_empty() => {
                if list.len() > MAX_HOLES {
                    return Err(D::Error::custom(whole(format!("`at` takes at most {MAX_HOLES} holes"))));
                }
                list.iter().map(one).collect::<Result<_, _>>().map(HolePicks)
            }
            v => Ok(HolePicks(vec![one(&v)?])),
        }
    }
}

impl JsonSchema for HolePicks {
    fn schema_name() -> Cow<'static, str> {
        "HolePicks".into()
    }
    fn inline_schema() -> bool {
        true
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let point = generator.subschema_for::<Point3>();
        json_schema!({
            "description": "A point on a hole's rim or wall, or a list of them (one per hole, at most 1000): the part seats on each hole's face with a rigid joint.",
            "anyOf": [point.clone(), {"type": "array", "prefixItems": [{"allOf": [{"type": "array"}, point.clone()]}], "items": point, "maxItems": MAX_HOLES}]
        })
    }
}

/// What `parts.library` returns: every family, or the one asked for.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PartsLibrary {
    /// Without `family`: every family.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub families: Option<Vec<PartFamily>>,
    /// With `family`: that family.
    #[serde(flatten)]
    pub family: Option<PartFamily>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// A standard part family.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PartFamily {
    /// Its id, as `parts.insert` takes it.
    pub family: String,
    pub name: String,
    /// The standard its sizes follow.
    pub standard: String,
    /// `metric` or `inch`.
    pub system: String,
    /// Each size with its dimensions in mm (which depend on the family), `default_length`
    /// where the part has a length, and `fine_pitches` (mm) where its standard also has the size
    /// with a fine pitch: `M10x1` is such a size.
    #[schemars(schema_with = "sizes_schema")]
    pub sizes: Vec<Value>,
    /// The standard lengths (mm), for the families that have one; else `null`.
    pub lengths: Option<Vec<f64>>,
    /// For a family with a metric thread, the ways it can be made, as `thread` takes them
    /// (`cosmetic`, `modeled`); left out for the others.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub threads: Option<Vec<String>>,
    /// The materials its parts are made in, the first its default, as `grade` takes them; left out
    /// for a family with none, such as a bearing, which is bought as a unit, or an inch socket screw.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub materials: Option<Vec<String>>,
}

fn sizes_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": "array", "items": {"type": "object", "properties": {"size": {"type": "string"}}, "required": ["size"]}})
}

/// What `parts.insert` and `parts.fastener` return.
#[derive(Debug, Serialize, JsonSchema)]
pub struct InsertedPart {
    /// The new component's id.
    pub component: u64,
    /// Its first occurrence's id.
    pub occurrence: u64,
    /// The size it was made in.
    pub size: String,
    /// The component's name.
    pub name: String,
    /// The bodies made, by name, as solid features list them: the part's one body, which its
    /// further occurrences show again.
    pub created_bodies: Vec<String>,
    /// How its thread was made (`cosmetic` or `modeled`), for a part with a metric thread.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
    /// With `at`: the first hole's joint.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub joint: Option<u64>,
    /// With `at` or `picks`: an occurrence per hole, in pick order; with `placements`: one per
    /// placement, in order.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub occurrences: Option<Vec<u64>>,
    /// With `at`: a joint per hole, in pick order.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub joints: Option<Vec<u64>>,
    /// The way each placement's head points (its +Z, from the shank's tip toward the head), in
    /// world coordinates and in pick order: the direction that was chosen.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub directions: Vec<[f64; 3]>,
    /// The washer's hardness class (`200 HV`, `300 HV` or `380 HV`), when one was given.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hardness_class: Option<String>,
    /// The screw's property class, when one was given.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub property_class: Option<String>,
    /// The material it was made in, when one was given.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grade: Option<String>,
    /// Non-blocking notes on what was placed: a washer under 300 HV with a screw of property
    /// class 10.9 or 12.9. Left out when there are none.
    /// With `auto_length`: the length it chose, in mm (left out when none was).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length_mm: Option<f64>,
    /// With `auto_length`: what kept it from a length, or from the engagement asked for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `parts.resize` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ResizedPart {
    pub component: u64,
    /// The component's new name.
    pub name: String,
    pub size: String,
    /// Its length (mm), for a part that has one; else `null`.
    pub length: Option<f64>,
    /// How its thread is made now (`cosmetic` or `modeled`), for a part with a metric thread.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
