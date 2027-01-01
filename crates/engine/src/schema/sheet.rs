//! Contracts for sheet metal feature, rule, flat pattern, DXF export and bend table commands in
//! `cmd/sheet.rs`. Feature commands return [`FeatureResult`](super::features::FeatureResult); the
//! others have their own replies.
//!
//! A sheet metal rule sets the sheet's thickness, K-factor, bend radius and reliefs: the
//! commands refuse those keys with a pointer to `sheet.manage_rules`, so they are no keys of
//! these contracts (strict refuses them as unknown keys). The same goes for the nested `base`
//! object an old base flange call may carry, which the handler reads only to refuse rule keys
//! in it.
//!
//! The value types below are used by these commands only. Like the shared ones in
//! [`types`](super::types), each calls the handler's own reader (split out of `cmd/sheet.rs`)
//! and gives its message.

use std::borrow::Cow;

use cad_values::Vec3;
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer};
use serde_json::Value;
use solidcraft_doc::FlangeEdge;

use super::check::whole;
use super::types::{
    AngleExpr, Direction3, FaceRef, FeatureCommon, IdOrName, LengthExpr, Point3, ProfilesParam, SketchRef, StringList, feature_common, present,
};

/// A persistent central edge name, obtained from the built body's naming engine.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(transparent)]
pub struct SheetRimName(pub solidcraft_doc::SheetEdgeName);

impl JsonSchema for SheetRimName {
    fn schema_name() -> Cow<'static, str> {
        "SheetRimName".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "A central edge name from the built flange: <face>|<face>.",
            "type": "string",
            "pattern": "^[^|]+(?:\\|[^|]+)+$"
        })
    }
}

/// The way two flanges meet at a corner.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(transparent)]
pub struct CornerJoinType(pub solidcraft_doc::CornerJoinKind);

impl JsonSchema for CornerJoinType {
    fn schema_name() -> Cow<'static, str> {
        "CornerJoinType".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"type": "string", "enum": ["butt", "partial_overlap", "full_overlap"]})
    }
}

/// Join two edge flanges by their centrally named cap/bend boundaries.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct CornerJoinParams {
    /// The central edge name of the flange that covers the other.
    pub covering: SheetRimName,
    /// The central edge name of the covered flange.
    pub covered: SheetRimName,
    /// Butt by default, including an explicit null: a rip, with both flanges cut back square from
    /// the corner's diagonal by half the gap.
    #[serde(default)]
    pub kind: Option<CornerJoinType>,
    /// Partial overlap's distance. Ignored by Butt and Full Overlap.
    #[serde(default)]
    pub overlap: Option<LengthExpr>,
    /// Clearance between the flanges. Default: the sheet rule's gap.
    #[serde(default)]
    pub gap: Option<LengthExpr>,
    /// Sheet body. Without it, the two source names must identify exactly one sheet.
    #[serde(default)]
    pub body: Option<String>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// One corner choice made with an edge flange, without a separate feature or body target.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FlangeCornerParams {
    /// The source rim of the flange that covers the other.
    pub covering: SheetRimName,
    /// The source rim of the covered flange.
    pub covered: SheetRimName,
    /// Butt by default, including an explicit null: a rip, with both flanges cut back square from
    /// the corner's diagonal by half the gap.
    #[serde(default)]
    pub kind: Option<CornerJoinType>,
    /// Partial overlap's distance. Ignored by Butt and Full Overlap.
    #[serde(default)]
    pub overlap: Option<LengthExpr>,
    /// Clearance between the flanges. Default: the sheet rule's gap.
    #[serde(default)]
    pub gap: Option<LengthExpr>,
}

/// Points on sheet edges, as the `edges` of a hem and the `bends` of a conversion: 1 to 1000
/// points `[x, y, z]`, `{x, y, z}` or `{point}` (read by `sheet::sheet_points`).
#[derive(Clone, Debug, PartialEq)]
pub struct SheetPoints(pub Vec<Vec3>);

impl<'de> Deserialize<'de> for SheetPoints {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        crate::cmd::sheet_points(Some(&Value::deserialize(d)?)).map(SheetPoints).map_err(D::Error::custom)
    }
}

impl JsonSchema for SheetPoints {
    fn schema_name() -> Cow<'static, str> {
        "SheetPoints".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let point = generator.subschema_for::<Point3>();
        json_schema!({
            "description": "Points in mm on sheet edges, 1 to 1000: each [x, y, z], {\"x\", \"y\", \"z\"} or {\"point\": [x, y, z]}.",
            "type": "array",
            "items": {"anyOf": [point, {"type": "object", "properties": {"point": point}, "required": ["point"]}]},
            "minItems": 1,
            "maxItems": 1000
        })
    }
}

/// The `edges` of an edge flange: 1 to 1000 points on sheet edges, each `[x, y, z]` (or
/// `{x, y, z}`) or `{point, angle?, height?}` for an edge with its own angle and height (read by
/// `sheet::flange_edge`). Whether the expressions suit the design is checked by the handler.
#[derive(Clone, Debug, PartialEq)]
pub struct FlangeEdges(pub Vec<FlangeEdge>);

impl<'de> Deserialize<'de> for FlangeEdges {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        let items = crate::cmd::flange_edge_list(Some(&v)).map_err(|why| D::Error::custom(whole(why)))?;
        items
            .iter()
            .enumerate()
            .map(|(i, item)| crate::cmd::flange_edge(i, item).map_err(|why| D::Error::custom(whole(why))))
            .collect::<Result<_, _>>()
            .map(FlangeEdges)
    }
}

impl JsonSchema for FlangeEdges {
    fn schema_name() -> Cow<'static, str> {
        "FlangeEdges".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let point = generator.subschema_for::<Point3>();
        let angle = generator.subschema_for::<AngleExpr>();
        let height = generator.subschema_for::<LengthExpr>();
        let relief = json_schema!({
            "description": "The bend relief asked for at the junction after this segment (never the last segment of an edge, nor a junction the next segment merges across): a notch `width` across the junction, centred on it, from `depth` before the deeper bend line out to the nearer far edge; width and depth default to the rule's relief_width and relief_depth. `notch` is no relief; `tear` is the junction's own cut with no width, started `depth` deeper; `round` is refused.",
            "type": "object",
            "properties": {
                "shape": {"enum": ["straight", "rectangular", "obround", "tear", "notch"]},
                "width": {"anyOf": [height.clone(), {"type": "null"}]},
                "depth": {"anyOf": [height.clone(), {"type": "null"}]}
            },
            "required": ["shape"],
            "additionalProperties": false
        });
        let segment = json_schema!({
            "description": "One stretch of the edge: from and to are fractions 0…1 of the stretch the sheet still has there (the first from is 0, the last to is 1, and each from is the to of the one before); angle, height, flip and relief are its own where given.",
            "type": "object",
            "properties": {
                "from": {"type": "number", "minimum": 0, "maximum": 1},
                "to": {"type": "number", "minimum": 0, "maximum": 1},
                "angle": {"anyOf": [angle, {"type": "null"}]},
                "height": {"anyOf": [height, {"type": "null"}]},
                "flip": {"anyOf": [{"type": "boolean"}, {"type": "null"}]},
                "relief": {"anyOf": [relief, {"type": "null"}]}
            },
            "required": ["from", "to"],
            "additionalProperties": false
        });
        json_schema!({
            "description": "Points in mm on the sheet's top or bottom edges, 1 to 1000: each [x, y, z] or {\"x\", \"y\", \"z\"}, or {point: [x, y, z], angle?, height?, segments?} for an edge with its own angle and height (null: the feature's), or split into 1 to 64 segments that tile it.",
            "type": "array",
            "items": {
                "anyOf": [
                    // An object with any of the edge's keys is an edge, never a bare point.
                    {"anyOf": [point], "not": {"type": "object", "anyOf": [{"required": ["point"]}, {"required": ["angle"]}, {"required": ["height"]}, {"required": ["segments"]}]}},
                    {
                        "type": "object",
                        "properties": {
                            "point": point,
                            "angle": {"anyOf": [angle, {"type": "null"}]},
                            "height": {"anyOf": [height, {"type": "null"}]},
                            "segments": {"anyOf": [{"type": "array", "items": segment, "minItems": 1, "maxItems": 64}, {"type": "null"}]}
                        },
                        "required": ["point"],
                        "additionalProperties": false
                    }
                ]
            },
            "minItems": 1,
            "maxItems": 1000
        })
    }
}

/// A fold line's two ends, `[[x, y, z], [x, y, z]]` (read by `sheet::fold_points`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FoldPoints(pub Vec3, pub Vec3);

impl<'de> Deserialize<'de> for FoldPoints {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        crate::cmd::fold_points(&Value::deserialize(d)?).map(|(a, b)| FoldPoints(a, b)).map_err(D::Error::custom)
    }
}

impl JsonSchema for FoldPoints {
    fn schema_name() -> Cow<'static, str> {
        "FoldPoints".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let point = generator.subschema_for::<Point3>();
        json_schema!({"description": "The fold line's two ends, in mm.", "type": "array", "items": point, "minItems": 2, "maxItems": 2})
    }
}

/// A point in mm, `[x, y, z]` or `{x, y, z}`, with a fold's message for `fixed` (`Point3` says
/// "of numbers" after it).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FixedPoint(pub Vec3);

impl<'de> Deserialize<'de> for FixedPoint {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        crate::params::vec3(&Value::deserialize(d)?).map(FixedPoint).ok_or_else(|| D::Error::custom("must be a point [x, y, z]"))
    }
}

impl JsonSchema for FixedPoint {
    fn schema_name() -> Cow<'static, str> {
        "FixedPoint".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        Point3::json_schema(generator)
    }
}

/// A flange's `type`, in any case (read by `sheet::flange_type`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlangeTypeParam(pub(crate) crate::cmd::FlangeType);

impl<'de> Deserialize<'de> for FlangeTypeParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        let t = v.as_str().ok_or_else(|| D::Error::custom("must be base, edge or contour"))?;
        crate::cmd::flange_type(t).map(FlangeTypeParam).map_err(|why| D::Error::custom(whole(why)))
    }
}

impl JsonSchema for FlangeTypeParam {
    fn schema_name() -> Cow<'static, str> {
        "FlangeType".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "base, edge or contour, in any case.",
            "type": "string",
            "pattern": "^([Bb][Aa][Ss][Ee]|[Ee][Dd][Gg][Ee]|[Cc][Oo][Nn][Tt][Oo][Uu][Rr])$"
        })
    }
}

/// A word from a short list, in any case, read by a handler's reader that returns `None` for
/// any other text; `$message` is the handler's.
macro_rules! word {
    ($(#[$doc:meta])* $name:ident, $reader:path, $message:literal, $description:literal, [$($word:literal),+]) => {
        $(#[$doc])*
        #[derive(Clone, Debug, PartialEq)]
        pub struct $name(pub String);

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                Value::deserialize(d)?.as_str().and_then($reader).map($name).ok_or_else(|| D::Error::custom($message))
            }
        }

        impl JsonSchema for $name {
            fn schema_name() -> Cow<'static, str> {
                stringify!($name).into()
            }
            fn json_schema(_: &mut SchemaGenerator) -> Schema {
                let any_case = |w: &str| w.chars().map(|c| format!("[{}{}]", c.to_ascii_uppercase(), c)).collect::<String>();
                let words: Vec<String> = [$($word),+].iter().map(|w| any_case(w)).collect();
                json_schema!({"description": $description, "type": "string", "pattern": format!("^({})$", words.join("|"))})
            }
        }
    };
}

word!(
    /// An edge flange's `position` (read by `sheet::flange_position`).
    FlangePosition,
    crate::cmd::flange_position,
    "must be inside, outside, middle, material_outside or tangent",
    "inside, outside (bend_outside is the same), middle, material_outside or tangent, in any case.",
    ["inside", "outside", "bend_outside", "middle", "material_outside", "tangent"]
);
word!(
    /// A conversion's `direction` (read by `sheet::material_side`).
    MaterialSide,
    crate::cmd::material_side,
    "must be inside or outside",
    "inside or outside, in any case.",
    ["inside", "outside"]
);
word!(
    /// A fold's `position` (read by `sheet::fold_position`).
    FoldPosition,
    crate::cmd::fold_position,
    "must be centerline, start, end or mould",
    "centerline, start, end or mould (or mold), in any case.",
    ["centerline", "start", "end", "mould", "mold"]
);
word!(
    /// A jog's `measure` (read by `sheet::jog_measure`).
    JogMeasure,
    crate::cmd::jog_measure,
    "must be outside, inside or faces",
    "outside (outer face to outer face), inside (inner face to inner face) or faces (a face to the same face), in any case.",
    ["outside", "inside", "faces"]
);
word!(
    /// A jog's `position` (read by `sheet::jog_position`).
    JogPosition,
    crate::cmd::jog_position,
    "must be start, middle or end",
    "start, middle or end of the jog, from the line toward the side that moves, in any case.",
    ["start", "middle", "end"]
);
word!(
    /// A fold's `stays` (read by `sheet::fold_stays`).
    FoldStays,
    crate::cmd::fold_stays,
    "must be left or right",
    "left or right of the fold line as drawn, seen from the sheet's surface, in any case.",
    ["left", "right"]
);

/// Where a contour flange's chain lies across the sheet thickness: center, side1 or side2, lower
/// case (read by `sheet::flange`).
#[derive(Clone, Debug, PartialEq)]
pub struct ContourOrientation(pub String);

impl<'de> Deserialize<'de> for ContourOrientation {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)?.as_str() {
            Some(w @ ("center" | "side1" | "side2")) => Ok(ContourOrientation(w.to_string())),
            _ => Err(D::Error::custom("must be center, side1 or side2")),
        }
    }
}

impl JsonSchema for ContourOrientation {
    fn schema_name() -> Cow<'static, str> {
        "ContourOrientation".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "center, side1 or side2, lower case.", "enum": ["center", "side1", "side2"]})
    }
}

/// A corner relief's shape: notch, round, rectangular or tear, in any case and with blanks
/// around it (read by `ReliefShape::parse`).
#[derive(Clone, Debug, PartialEq)]
pub struct ReliefShapeParam(pub solidcraft_doc::sheet::ReliefShape);

impl<'de> Deserialize<'de> for ReliefShapeParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Value::deserialize(d)?
            .as_str()
            .and_then(solidcraft_doc::sheet::ReliefShape::parse)
            .map(ReliefShapeParam)
            .ok_or_else(|| D::Error::custom("must be notch, round, rectangular or tear"))
    }
}

impl JsonSchema for ReliefShapeParam {
    fn schema_name() -> Cow<'static, str> {
        "ReliefShape".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "notch, round, rectangular or tear, in any case (blanks around it are ignored).",
            "type": "string",
            "pattern": format!("^{blank}({words}){blank}$", blank = blanks(), words = "[Nn][Oo][Tt][Cc][Hh]|[Rr][Oo][Uu][Nn][Dd]|[Rr][Ee][Cc][Tt][Aa][Nn][Gg][Uu][Ll][Aa][Rr]|[Tt][Ee][Aa][Rr]")
        })
    }
}

/// A rule's bend relief shape, checked by the same parser as the handler.
#[derive(Debug)]
pub struct BendReliefShapeParam(pub solidcraft_doc::sheet::BendReliefShape);

impl<'de> Deserialize<'de> for BendReliefShapeParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Value::deserialize(d)?
            .as_str()
            .and_then(solidcraft_doc::sheet::BendReliefShape::parse)
            .map(BendReliefShapeParam)
            .ok_or_else(|| D::Error::custom("must be rectangular, obround or tear"))
    }
}

impl JsonSchema for BendReliefShapeParam {
    fn schema_name() -> Cow<'static, str> {
        "BendReliefShape".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "rectangular, obround or tear, in any case (blanks around it are ignored).",
            "type": "string",
            "pattern": format!("^{blank}({words}){blank}$", blank = blanks(), words = "[Rr][Ee][Cc][Tt][Aa][Nn][Gg][Uu][Ll][Aa][Rr]|[Oo][Bb][Rr][Oo][Uu][Nn][Dd]|[Tt][Ee][Aa][Rr]")
        })
    }
}

/// Where an edge flange's height is measured from: outer, inner or tangent, in any case and with
/// blanks around it (read by `HeightFrom::parse`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeightFromParam(pub solidcraft_doc::sheet::HeightFrom);

impl<'de> Deserialize<'de> for HeightFromParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Value::deserialize(d)?
            .as_str()
            .and_then(solidcraft_doc::sheet::HeightFrom::parse)
            .map(HeightFromParam)
            .ok_or_else(|| D::Error::custom("must be outer, inner or tangent"))
    }
}

impl JsonSchema for HeightFromParam {
    fn schema_name() -> Cow<'static, str> {
        "HeightFrom".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "outer, inner or tangent, in any case (blanks around it are ignored).",
            "type": "string",
            "pattern": format!("^{blank}({words}){blank}$", blank = blanks(), words = "[Oo][Uu][Tt][Ee][Rr]|[Ii][Nn][Nn][Ee][Rr]|[Tt][Aa][Nn][Gg][Ee][Nn][Tt]")
        })
    }
}

/// An edge flange's further bends (`then`): up to 16, each `{angle?, height, flip?}`, made on the
/// far edge of the flange before it (read by `sheet::then_list`). Whether the expressions suit
/// the design is checked by the handler. The handler reads an `angle` that is no expression as
/// left out (90°); this type refuses it.
#[derive(Clone, Debug, PartialEq)]
pub struct ThenSteps(pub Vec<crate::cmd::ThenStep>);

impl<'de> Deserialize<'de> for ThenSteps {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        let steps = crate::cmd::then_list(Some(&v)).map_err(|why| D::Error::custom(whole(why)))?;
        let bends = v.as_array().map(Vec::as_slice).unwrap_or_default();
        let wrong = bends
            .iter()
            .enumerate()
            .find_map(|(i, b)| b.get("angle").filter(|a| !a.is_null() && crate::params::expr(b, "angle").is_none()).map(|a| (i, a)));
        match wrong {
            Some((i, a)) => Err(D::Error::custom(whole(format!("then[{i}]: `angle` {}", crate::params::expr_problem(Some(a)))))),
            None => Ok(ThenSteps(steps)),
        }
    }
}

impl JsonSchema for ThenSteps {
    fn schema_name() -> Cow<'static, str> {
        "ThenSteps".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let angle = generator.subschema_for::<AngleExpr>();
        let height = generator.subschema_for::<LengthExpr>();
        json_schema!({
            "description": "Further bends, at most 16, each a flange on the far edge of the one before: its height, its angle (default 90 deg) and flip (true turns that bend the other way; default: the flange's).",
            "type": "array",
            "items": {
                "type": "object",
                "properties": {"angle": {"anyOf": [angle, {"type": "null"}]}, "height": height, "flip": {"type": ["boolean", "null"]}},
                "required": ["height"],
                "additionalProperties": false
            },
            "maxItems": 16
        })
    }
}

/// Any run of the characters Rust's `trim` removes, as a regex.
fn blanks() -> String {
    let u = |c: char| format!("\\u{:04x}", c as u32);
    let class: String = super::types::WHITESPACE.iter().map(|&(a, b)| if a == b { u(a) } else { format!("{}-{}", u(a), u(b)) }).collect();
    format!("[{class}]*")
}

/// A perforation's `pattern` (read by `sheet::perforation_pattern`).
#[derive(Clone, Debug, PartialEq)]
pub struct PerforationPattern(pub String);

impl<'de> Deserialize<'de> for PerforationPattern {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        let t = v.as_str().unwrap_or_default();
        crate::cmd::perforation_pattern(t).map(|t| PerforationPattern(t.to_string())).map_err(|why| D::Error::custom(whole(why)))
    }
}

impl JsonSchema for PerforationPattern {
    fn schema_name() -> Cow<'static, str> {
        "PerforationPattern".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "staggered (rows offset for a 60° pattern) or square, lower case.", "enum": ["staggered", "square"]})
    }
}

/// A perforation's `cut` (read by `sheet::perforation_cut`).
#[derive(Clone, Debug, PartialEq)]
pub struct PerforationCutParam(pub String);

impl<'de> Deserialize<'de> for PerforationCutParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        let t = v.as_str().unwrap_or_default();
        crate::cmd::perforation_cut(t).map(|t| PerforationCutParam(t.to_string())).map_err(|why| D::Error::custom(whole(why)))
    }
}

impl JsonSchema for PerforationCutParam {
    fn schema_name() -> Cow<'static, str> {
        "PerforationCut".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "annotate (the holes in the flat pattern, its DXF and the measured mass) or model (cut into the solid too), lower case.",
            "enum": ["annotate", "model"]
        })
    }
}

/// Add a sheet metal flange: a base flange from sketch profiles, a contour flange along an open
/// chain of sketch lines and tangent arcs, or edge flanges on a sheet's edges. Thickness, K-factor, bend radius
/// and reliefs come from the sheet metal rule (`sheet.manage_rules`), so those keys are refused;
/// an edge flange may set its own `radius` and corner relief. `participants` changes nothing.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct FlangeParams {
    /// Copy unambiguous source face appearances to new flange and bend faces on the corresponding sheet side. Defaults to true on creation.
    #[serde(default)]
    pub transfer_appearance: Option<bool>,
    /// Which flange: base, edge or contour, in any case. Default: edge when `edges` is given,
    /// else contour when `curves` is given, else base.
    #[serde(default)]
    pub r#type: Option<FlangeTypeParam>,
    /// Base and contour: the sketch, by id or name. A base flange's default is the active sketch,
    /// else the last one; a contour flange needs it.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "IdOrName")]
    pub sketch: Option<IdOrName>,
    /// Base: which of the sketch's profiles become the sheet. When omitted, nested loops
    /// alternate material and holes, as for Extrude. Explicit "all" includes every profile.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ProfilesParam")]
    pub profiles: Option<ProfilesParam>,
    /// Base and contour: the sheet metal rule, by name. Default: the active rule. An edge flange
    /// takes its sheet's: that rule's name is accepted, another is refused (`k_factor` or
    /// `bend_allowance` gives its bends another K-factor; the rule was ignored before #32315).
    #[serde(default)]
    pub rule: Option<String>,
    /// Base: the thickness goes to the other side of the sketch plane. Contour: the material goes
    /// to the other side of the chain. Edge: the flanges bend the other way. Default: false.
    #[serde(default)]
    pub flip: Option<bool>,
    /// Contour: the open chain's lines and arcs (curve ids), 1 to 1000. Draw its corners sharp:
    /// each bends at the rule's radius. An arc between two lines, its inside radius under about
    /// five thicknesses and turning at most 150 degrees, is read as such a corner, drawn in; any
    /// other arc is a roll that keeps its radius. An arc must meet the curves beside it tangentially.
    #[serde(default)]
    pub curves: Option<StringList>,
    /// Contour: how far the flange runs from the sketch plane, positive.
    #[serde(default)]
    pub distance: Option<LengthExpr>,
    /// Contour: the flange runs from the sketch plane the other way. Default: false.
    #[serde(default)]
    pub reverse: Option<bool>,
    /// Contour: where the chain lies across the sheet thickness. Default: side1.
    #[serde(default)]
    pub orientation: Option<ContourOrientation>,
    /// Contour: the flange runs `distance` each way across the sketch plane (twice as wide).
    /// Default: false.
    #[serde(default)]
    pub symmetric: Option<bool>,
    /// Edge: the edges that get a flange.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "FlangeEdges")]
    pub edges: Option<FlangeEdges>,
    /// Edge: each flange's height, along the flange to its far edge, from where `height_from` says
    /// (an edge's own `height` replaces it). Required for an edge flange.
    #[serde(default)]
    pub height: Option<LengthExpr>,
    /// Edge: where the height is measured from: the outer virtual sharp (outer), the inner virtual
    /// sharp (inner), or past 90° the line square to the flange touching the bend's outside
    /// (tangent; up to 90° the outer sharp). Default: outer.
    #[serde(default)]
    pub height_from: Option<HeightFromParam>,
    /// Edge: the bend angle, more than 0 and at most 180° (an edge's own `angle` replaces it).
    /// Default: 90 deg.
    #[serde(default)]
    pub angle: Option<AngleExpr>,
    /// Edge: the inner bend radius. Default: the sheet's rule's.
    #[serde(default)]
    pub radius: Option<LengthExpr>,
    /// Edge: where the bend starts: inside (the outer virtual sharp on the edge), outside or
    /// bend_outside (the bend starting at the edge), middle (half-way), material_outside (the
    /// inner virtual sharp on the edge) or tangent (the bend's outer face tangent to the edge's
    /// face; below 90° the bend's end on that face). Default: inside.
    #[serde(default)]
    pub position: Option<FlangePosition>,
    /// Edge: how far each bend moves out past where `position` starts it, away from the panel it
    /// stands on, the panel growing by the strip between; negative moves it in. Default: 0.
    #[serde(default)]
    pub offset: Option<LengthExpr>,
    /// Edge: how far each flange, its bend with it, stops short of its edge's start (met first
    /// walking along the edge with the sheet on the left). Default: 0.
    #[serde(default)]
    pub start_setback: Option<LengthExpr>,
    /// Edge: how far each flange stops short of its edge's end. Default: 0.
    #[serde(default)]
    pub end_setback: Option<LengthExpr>,
    /// Edge: how far each flange's flat runs on past its bend's start; the bend stays as long as
    /// the edge. Default: 0.
    #[serde(default)]
    pub start_extension: Option<LengthExpr>,
    /// Edge: how far each flange's flat runs on past its bend's end. Default: 0.
    #[serde(default)]
    pub end_extension: Option<LengthExpr>,
    /// Edge: the K-factor these flanges' bends unfold by, 0 to 1, in place of the rule's; the
    /// folded part is the same, the flat differs. Not with `bend_allowance`. Refused on a base or
    /// contour flange. Default: the rule's.
    #[serde(default)]
    pub k_factor: Option<super::types::NumberExpr>,
    /// Edge: the bend allowance of each of these flanges' bends, the flat length of its bend
    /// zone at the bend's own angle, more than 0, in place of the rule's K-factor: the bend
    /// unfolds by the K-factor (allowance / angle in radians − radius) / thickness, which may lie
    /// outside 0 to 1 as a measured allowance does. Not with `k_factor`. Refused on a base or
    /// contour flange. Default: none.
    #[serde(default)]
    pub bend_allowance: Option<LengthExpr>,
    /// Edge: the sheet metal body. Default: the active component's sheet with an edge nearest the
    /// first point, else one of a component inside it. Needed where two are as near.
    #[serde(default)]
    pub body: Option<String>,
    /// Edge: the shape of the relief cut where these flanges meet at a corner, in place of the
    /// rule's. Refused on a base or contour flange.
    #[serde(default)]
    pub corner_relief_shape: Option<ReliefShapeParam>,
    /// Edge: the size across of a round or rectangular corner relief, in place of the rule's.
    /// Refused on a base or contour flange.
    #[serde(default)]
    pub corner_relief: Option<LengthExpr>,
    /// Edge: the shape of the bend relief beside these flanges' bend ends where the sheet runs on
    /// past them (rectangular, obround or tear), in place of the rule's. Refused on a base or
    /// contour flange.
    #[serde(default)]
    pub bend_relief_shape: Option<BendReliefShapeParam>,
    /// Edge: corner choices by source rim names, applied after these flanges are made.
    /// Each corner must include one of this feature's bends. Refused on base and contour flanges.
    #[serde(default)]
    #[schemars(length(max = 2000))]
    pub corners: Option<Vec<FlangeCornerParams>>,
    /// Edge: further bends, each a flange on the far edge of the one before (at most 16). Refused
    /// on a base or contour flange.
    #[serde(default)]
    pub then: Option<ThenSteps>,
    /// Edge: segments belong inside an `edges` item (`{point, segments}`), not here. A top-level
    /// `segments` is refused, naming where it goes, rather than ignored as an unknown key.
    #[serde(default)]
    pub segments: Option<Value>,
    /// Edge: the flange's profile sketch, by id or name (#3516): one closed profile drawn on the
    /// flange's plane with its bottom line on the edge. Past the bend the flange is that profile,
    /// laid flat, its holes cut out; the bend runs along the edge as far as the profile does; the
    /// flange is as high as the profile. One edge, a plain point, no `then` or `height_from`.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "IdOrName")]
    pub profile: Option<IdOrName>,
    /// Edge: draw the flange's profile sketch first (named after the flange, `<name> Profile`,
    /// or `Flange Profile`, numbered where that is taken): a rectangle as long as the edge and
    /// `height` high on the flange's outer face, four joined lines with no constraints or
    /// dimensions, and build the flange from it; edit that sketch to change the flange's outline.
    /// One undo step. Default: false.
    #[serde(default)]
    pub profile_sketch: Option<bool>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// What press-in hardware a mounting hole is for (`sheet.hardware`'s `kind`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, serde::Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HardwareKindParam {
    /// A self-clinching nut.
    Nut,
    /// A self-clinching nut that ends flush with the sheet on its far side.
    FlushNut,
    /// A self-clinching stud; needs `length`.
    Stud,
    /// A self-clinching standoff; needs `length`.
    Standoff,
}

/// Cut the mounting hole of press-in hardware (a self-clinching nut, flush nut, stud or standoff)
/// in a sheet metal part, at the points of a sketch on a face of the sheet or at a point on it,
/// and record the hardware on the hole. The hole is a plain through hole of the hardware's size
/// (`docs/hardware-catalogue.md`), in the folded part, the flat pattern and the DXF. A sheet
/// thinner than the hardware's minimum is refused; a hole centre closer to an edge, a cut-out or a
/// bend than the hardware's minimum is a warning.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct HardwareParams {
    /// The kind of hardware.
    pub kind: HardwareKindParam,
    /// The thread, an ISO metric coarse size the table has for the kind (`M3`).
    pub thread: String,
    /// A stud's or standoff's length, more than 0; refused for a nut. It does not change the hole.
    #[serde(default)]
    pub length: Option<LengthExpr>,
    /// The mounting hole's diameter, from the table's size to 0.08 mm over it. Default: the table's.
    #[serde(default)]
    pub diameter: Option<LengthExpr>,
    /// A sketch, by id or name, whose points are the holes' centres (as `solid.hole`'s `sketch`).
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "SketchRef")]
    pub sketch: Option<SketchRef>,
    /// The sketch's point ids; default: every point of the sketch.
    #[serde(default)]
    pub points: Option<StringList>,
    /// One hole at one sketch point, drilled into the face there, that follows the point.
    #[serde(default)]
    pub single: Option<bool>,
    /// Sketch points: drill to the other side of the sketch.
    #[serde(default)]
    pub flip: Option<bool>,
    /// A point [x, y, z] on the sheet's face, in place of a sketch.
    #[serde(default)]
    pub position: Option<Point3>,
    /// The way into the sheet (single holes and positions). Default: against the face's normal.
    #[serde(default)]
    pub direction: Option<Direction3>,
    /// The bodies to drill (as `solid.hole`'s `targets`). Default: the sheet the points lie on.
    #[serde(default)]
    pub targets: Option<StringList>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// A hardware feature's reply: the feature's (`FeatureResult`) and the hardware it recorded.
#[derive(Debug, serde::Serialize, JsonSchema)]
pub struct HardwareResult {
    #[serde(flatten)]
    pub feature: super::features::FeatureResult,
    /// What the hole is the mounting hole of.
    pub hardware: HardwareInfo,
}

/// The hardware recorded on a hole, with the table's numbers it was checked against (mm).
#[derive(Debug, serde::Serialize, JsonSchema)]
pub struct HardwareInfo {
    pub kind: HardwareKindParam,
    pub thread: String,
    /// A stud's or standoff's length.
    pub length: Option<f64>,
    /// The part id a component or a drawing can name it by (`nut.m3`).
    pub part: String,
    /// The table's mounting hole size (the hole may be up to 0.08 mm over it).
    pub hole_diameter: f64,
    /// The thinnest sheet the hardware is made for.
    pub min_sheet_thickness: f64,
    /// The least distance from the hole's centre to an edge, a cut-out or a bend.
    pub min_edge_distance: f64,
}

/// Add a field of round perforations over a whole flat sheet, or inside a sketch's outline: holes
/// in the flat pattern, the DXF (layer PERFORATION) and the measured volume, and with `cut: model`
/// in the solid too. `participants` changes nothing.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct PerforateParams {
    /// The holes' diameter, more than 0.
    pub diameter: LengthExpr,
    /// The distance between hole centres, more than the diameter.
    pub pitch: LengthExpr,
    /// How far the holes stay clear of the sheet's edges, cut-outs and bends, and of the outline,
    /// at least 0. Default: the diameter.
    #[serde(default)]
    pub margin: Option<LengthExpr>,
    /// How the holes are laid out. Default: staggered.
    #[serde(default)]
    pub pattern: Option<PerforationPattern>,
    /// `model`: the holes are cut into the solid too, each that lies on a flat panel clear of every
    /// bend, so interference, STEP and the 3D view see them; it needs a margin of at least
    /// 0.01 mm. Default `annotate`: the flat pattern, its DXF and the measured mass only.
    #[serde(default)]
    pub cut: Option<PerforationCutParam>,
    /// The sheet metal body. Default: the one sheet the outline lies on, else the only sheet there
    /// is. Needed where more than one fits.
    #[serde(default)]
    pub body: Option<String>,
    /// The field's outline: a sketch, by id or name, on a face of the sheet (or on the flat sheet
    /// while it is unfolded). Holes go only inside its closed profiles, out of their inner loops,
    /// on a grid from the outline's lower-left corner; on a folded sheet only in the panels the
    /// sketch lies on. Default: the whole sheet.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "IdOrName")]
    pub sketch: Option<IdOrName>,
    /// Which of the outline sketch's profiles bound the field. Needs `sketch`. Default: all of
    /// them.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ProfilesParam")]
    pub profiles: Option<ProfilesParam>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// Add a tab to a sheet metal body: the closed profiles of a sketch drawn on a flat face of the
/// sheet (either side, or in a plane level with one) join that panel through the sheet's
/// thickness, part of its outline. The body stays one sheet: the tab unfolds with its panel (the
/// flat pattern and DXF carry it), and later flanges, hems and folds can use its edges. Refused
/// when the profile doesn't touch or overlap the face's outline, adds nothing to it, reaches into
/// a bend zone, or would overlap another panel once folded or in the flat pattern, and while the
/// sheet is unfolded. Makes no body.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct TabParams {
    /// The tab's sketch, by id or name, drawn on a flat face of the sheet. Default: the active
    /// sketch, else the last one.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "IdOrName")]
    pub sketch: Option<IdOrName>,
    /// Which of the sketch's closed profiles make the tab. Default: all of them.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "ProfilesParam")]
    pub profiles: Option<ProfilesParam>,
    /// Each index or point pick in `profiles` is exactly the region it names. Without it, a pick
    /// on a drawn profile that reference geometry (the face's projected outline) cuts into
    /// regions takes the whole drawn profile. The dialogs send `true`.
    #[serde(default)]
    pub exact_regions: Option<bool>,
    /// The sheet metal body to add the tab to. Default: the first sheet with a face in the
    /// sketch's plane that the profile meets.
    #[serde(default)]
    pub body: Option<String>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// Press formed beads (stiffening ribs) into a sheet along straight sketch lines on a face of one
/// of its planar panels: each keeps the sheet's thickness, is in the folded solid, and is listed
/// in the flat pattern and drawn in its DXF (the flat blank stays flat).
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct BeadParams {
    /// The sketch holding the centrelines, by id or name: on a face of a planar panel of the
    /// sheet. Default: the active sketch, else the last one.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "IdOrName")]
    pub sketch: Option<IdOrName>,
    /// The centrelines: straight sketch lines (curve ids), 1 to 200; each makes one bead from
    /// end to end (its ends are where the end ramps meet the face).
    pub curves: StringList,
    /// The cross-section: trapezoid (the only one so far). Default: trapezoid.
    #[serde(default)]
    pub shape: Option<String>,
    /// From the face the bead stands out of to its crown on that side, more than 0.
    pub depth: LengthExpr,
    /// Across, between the flanks' virtual sharps on the face it stands out of, more than 0.
    pub width: LengthExpr,
    /// The flanks' angle to the face, between 0 and 90 deg. Give it or `crown_width`, not both.
    /// Default: 45 deg.
    #[serde(default)]
    pub angle: Option<AngleExpr>,
    /// Across the crown, between the flanks' virtual sharps there: sets the angle instead.
    #[serde(default)]
    pub crown_width: Option<LengthExpr>,
    /// The inner radius of the bends at the base. Default: the rule's bend radius.
    #[serde(default)]
    pub base_radius: Option<LengthExpr>,
    /// The inner radius of the bends at the crown. Default: the rule's bend radius.
    #[serde(default)]
    pub crown_radius: Option<LengthExpr>,
    /// Along the centreline, how long each end's ramp is between its virtual sharps. Default: 3 ×
    /// the depth.
    #[serde(default)]
    pub end_length: Option<LengthExpr>,
    /// How near the bead may come to edges, cut-outs, bends and other beads before the feature
    /// warns. Default: 3 × the thickness.
    #[serde(default)]
    pub margin: Option<LengthExpr>,
    /// The bead stands out of the other face of the sheet. Default: false (out of the face the
    /// sketch is on).
    #[serde(default)]
    pub flip: Option<bool>,
    /// The sheet metal body. Default: the one sheet with a planar panel the first centreline
    /// lies on.
    #[serde(default)]
    pub body: Option<String>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// Add hems: the sheet folded back on itself along edges. `participants` changes nothing.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct HemParams {
    /// The edges to hem.
    pub edges: SheetPoints,
    /// The hem's length, to its outer face.
    pub length: LengthExpr,
    /// The gap between the hem's leg and the face it folds over, twice the bend's inner radius.
    /// Default: the sheet's rule's hem gap.
    #[serde(default)]
    pub gap: Option<LengthExpr>,
    /// Hem to the other side. Default: false.
    #[serde(default)]
    pub flip: Option<bool>,
    /// The sheet metal body. Default: the active component's sheet with an edge nearest the first
    /// point, else one of a component inside it. Needed where two are as near.
    #[serde(default)]
    pub body: Option<String>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// Fold a sheet along a line on its top or bottom face: a sketch line (followed when the sketch
/// changes) or two points. The bend zone comes out of the sheet, so the flat pattern keeps its
/// size. `participants` changes nothing.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct FoldParams {
    /// The fold line's two ends, instead of `sketch` and `curve`.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "FoldPoints")]
    pub points: Option<FoldPoints>,
    /// The sketch holding the fold line, by id or name. Required unless `points` is given;
    /// ignored then.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "SketchRef")]
    pub sketch: Option<SketchRef>,
    /// The fold line: a line of `sketch`, by id. Required unless `points` is given; ignored then.
    #[serde(default)]
    pub curve: Option<String>,
    /// The bend angle: more than 0 and at most 180 deg. Default: 90 deg.
    #[serde(default)]
    pub angle: Option<AngleExpr>,
    /// The inner bend radius. Default: the sheet's rule's.
    #[serde(default)]
    pub radius: Option<LengthExpr>,
    /// Where the line sits in the bend zone: its centre (centerline), its start or end, from the
    /// side that stays, or the mould line (mould: where the outer faces meet; a fold of 180 deg has
    /// none). Default: centerline.
    #[serde(default)]
    pub position: Option<FoldPosition>,
    /// A point on the side that stays, on the sheet. The fold is made with the side it lies on,
    /// kept in `stays`: the point is converted, so a later edit that moves the line past it
    /// keeps that side. Ignored where `stays` is given: neither checked against the sheet nor
    /// kept.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "FixedPoint")]
    pub fixed: Option<FixedPoint>,
    /// The side of the fold line that stays put: left or right of the line as drawn (from its
    /// first point to its second, or along the sketch line), seen from the sheet's surface.
    /// Decided once, as the fold is made, and kept with it: every rebuild folds the other side,
    /// wherever the line moves. Default: the side `fixed` lies on, else the side with more of
    /// the sheet joined to it (on a panel bent from another, the side toward that bend; on a
    /// lone panel, the larger side).
    #[serde(default)]
    pub stays: Option<FoldStays>,
    /// Fold the other way. Default: false.
    #[serde(default)]
    pub flip: Option<bool>,
    /// The sheet metal body. Default: the sheet with a flat face the line lies on; of several, the
    /// one `fixed` is on, else the one that alone holds more than half of the line. Needed where
    /// that leaves two.
    #[serde(default)]
    pub body: Option<String>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// Jog a sheet: an offset step across a flat panel, two bends and a straight wall in one feature,
/// along a sketch line (followed when the sketch changes) or two points. The bend zones come out
/// of the sheet, so the flat pattern keeps its size. An offset too small for the two bends is
/// refused with the smallest that fits. `participants` changes nothing.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct JogParams {
    /// The jog line's two ends, instead of `sketch` and `curve`.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "FoldPoints")]
    pub points: Option<FoldPoints>,
    /// The sketch holding the jog line, by id or name. Required unless `points` is given;
    /// ignored then.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "SketchRef")]
    pub sketch: Option<SketchRef>,
    /// The jog line: a line of `sketch`, by id. Required unless `points` is given; ignored then.
    #[serde(default)]
    pub curve: Option<String>,
    /// The height of the step, measured as `measure` says.
    pub offset: LengthExpr,
    /// What the offset is measured between. Default: outside.
    #[serde(default)]
    pub measure: Option<JogMeasure>,
    /// The angle of both bends. Default: 90 deg.
    #[serde(default)]
    pub angle: Option<AngleExpr>,
    /// The inner radius of both bends. Default: the sheet's rule's.
    #[serde(default)]
    pub radius: Option<LengthExpr>,
    /// Where the line sits in the jog, from the line toward the side that moves. Default: start.
    #[serde(default)]
    pub position: Option<JogPosition>,
    /// A point on the side that stays, on the sheet. The jog is made with the side it lies on,
    /// kept in `stays`; a point off the sheet is refused. Ignored where `stays` is given.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "FixedPoint")]
    pub fixed: Option<FixedPoint>,
    /// The side of the jog line that stays put: left or right of the line as drawn, seen from the
    /// sheet's surface. Decided once, as the jog is made, and kept with it. Default: the side
    /// `fixed` lies on, else the side with more of the sheet joined to it.
    #[serde(default)]
    pub stays: Option<FoldStays>,
    /// Step the other way. Default: false.
    #[serde(default)]
    pub flip: Option<bool>,
    /// The sheet metal body. Default: the sheet with a flat face the line lies on; of several, the
    /// one `fixed` is on, else the one that alone holds more than half of the line. Needed where
    /// that leaves two.
    #[serde(default)]
    pub body: Option<String>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// Unfold every bend of a sheet (`sheet.unfold`), or fold an unfolded sheet back
/// (`sheet.refold`). `participants` changes nothing.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct UnfoldParams {
    /// The sheet metal body. Default: the one sheet with a flat panel at `fixed`, else the only one
    /// that isn't flat yet (unfold), or that is (refold). Needed where more than one fits.
    #[serde(default)]
    pub body: Option<String>,
    /// Unfold: a point on the flat panel that stays where it is, so the flat lies in its plane.
    /// Default: the largest flat panel, or the one an earlier unfold of the sheet fixed.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "FixedPoint")]
    pub fixed: Option<FixedPoint>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// Convert to Sheet Metal (#6748): surfaces become the rule's sheet. The surfaces are the faces
/// of a solid or a surface body: every face but the `skip`ped ones, or with `face` (and `faces`)
/// those and every face a bend joins to them, each a panel however thin the body (Recognize reads
/// a body that is sheet metal already). The sharp edges at `bends` become bends, and every other
/// sharp edge between two faces of the sheet is cut open with the rule's gap; a cylinder modelled
/// between two planes is a bend, and other cylinders and cones are rolls. The faces of a recess
/// picked to `engrave` are a pocket of the panel round it. The thickness, radius and reliefs are
/// the rule's, whatever the body's; the material lies on the faces' `direction` side, and panels
/// whose material would overlap are refused. `participants` changes nothing.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ConvertParams {
    /// The body to convert: a solid or a surface body.
    pub body: String,
    /// A face of the sheet: the sheet is this face, `faces`, and every face a bend joins to them.
    /// Default: every face but `skip`.
    #[serde(default)]
    pub face: Option<FaceRef>,
    /// More faces of the sheet, with `face`.
    #[serde(default)]
    pub faces: Option<Vec<FaceRef>>,
    /// The faces left out of the sheet, where no face is picked.
    #[serde(default)]
    pub skip: Option<Vec<FaceRef>>,
    /// The walls and floors of recesses in faces of the sheet, kept as engravings: each recess a
    /// pocket of the panel round it, as deep as its floor lies, not panels of its own. Default:
    /// none (a recess's faces are panels).
    #[serde(default)]
    pub engrave: Option<Vec<FaceRef>>,
    /// The sharp edges that become bends of the rule's radius at their virtual sharp. A point on
    /// a bend modelled with its radius (a cylinder tangent to two flat faces) picks that bend.
    /// Default: none.
    #[serde(default)]
    pub bends: Option<SheetPoints>,
    /// The sheet metal rule, by name. Default: the active rule.
    #[serde(default)]
    pub rule: Option<String>,
    /// The side of the faces the material lies on: inside (default) or outside.
    #[serde(default)]
    pub direction: Option<MaterialSide>,
    /// Keep the body as it was and make the sheet a new body beside it, so one body can be the
    /// template for several sheets. Default: false (the body becomes the sheet).
    #[serde(default)]
    pub keep_body: Option<bool>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// Recognize Sheet Metal (#6748): a body that is sheet metal already (a shell, a plate, an
/// imported part) becomes the rule's sheet with no picks: its surface is the side of `face`, or
/// of its largest face; its bends modelled with their radius are bends, its other cylinders and
/// cones rolls, and its sharp edges are cut open but the `bends`. A body of walls of more than one
/// thickness is refused. `new_rule` first makes a rule from the body (its thickness and the
/// radius most of its modelled bends have; the rest the active rule's), and the sheet takes it.
/// `participants` changes nothing.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct RecognizeParams {
    /// The body that is sheet metal already.
    pub body: String,
    /// A face whose side is the sheet's surface. Default: the body's largest face's side.
    #[serde(default)]
    pub face: Option<FaceRef>,
    /// The faces left out of the sheet.
    #[serde(default)]
    pub skip: Option<Vec<FaceRef>>,
    /// Sharp edges that become bends of the rule's radius at their virtual sharp. Default: none.
    #[serde(default)]
    pub bends: Option<SheetPoints>,
    /// The sheet metal rule, by name. Default: the active rule.
    #[serde(default)]
    pub rule: Option<String>,
    /// The name of a new rule made from the body, which the sheet takes (not with `rule`).
    #[serde(default)]
    pub new_rule: Option<RuleName>,
    /// Whether each bend modelled with its radius keeps it, in place of the rule's. Default:
    /// false.
    #[serde(default)]
    pub keep_radii: Option<bool>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// Measure a body as sheet metal (#6748), as Recognize reads it. Reads only.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MeasureBodyParams {
    /// The body to measure.
    pub body: String,
    /// A face whose side is the sheet's surface. Default: the body's largest face's side.
    #[serde(default)]
    pub face: Option<FaceRef>,
}

/// A body measured as sheet metal (#6748): its own thickness, the inside radius of each bend
/// modelled with its radius, and a point on a face of its surface side.
#[derive(Debug, serde::Serialize, JsonSchema)]
pub struct SheetBodyMeasure {
    pub thickness_mm: f64,
    pub bend_radii_mm: Vec<f64>,
    pub surface: [f64; 3],
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// List the design's sheet metal rules (the built-in steel rule if none are saved).
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct RulesParams {}

/// Create or edit a sheet metal rule, activate it, or delete it. Expressions may use design
/// parameters; `Thickness` inside a rule's other expressions is that rule's thickness.
/// The handler evaluates dimensions and ranges against the design after checking the contract.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ManageRulesParams {
    /// The rule's name (trimmed, nonempty, at most 128 bytes). A new rule inherits the active
    /// rule's fields; an existing rule keeps fields not given here.
    pub name: RuleName,
    /// Thickness, more than 0 and less than 10000 mm. Ignored when deleting.
    pub thickness: Option<LengthExpr>,
    /// Neutral-axis fraction, from 0 to 1. Ignored when deleting.
    pub k_factor: Option<super::types::NumberExpr>,
    /// Inner bend radius, nonnegative. Ignored when deleting.
    pub bend_radius: Option<LengthExpr>,
    /// Bend relief width. Ignored when deleting.
    pub relief_width: Option<LengthExpr>,
    /// Bend relief depth. Ignored when deleting.
    pub relief_depth: Option<LengthExpr>,
    /// Corner relief size across. Ignored when deleting.
    pub corner_relief: Option<LengthExpr>,
    /// Corner relief shape. Ignored when deleting.
    pub corner_relief_shape: Option<ReliefShapeParam>,
    /// Bend relief shape: rectangular (default), obround or tear. Ignored when deleting.
    pub bend_relief_shape: Option<BendReliefShapeParam>,
    /// Inner radius of flat hems. Ignored when deleting.
    pub hem_gap: Option<LengthExpr>,
    /// Gap between meeting flanges. Ignored when deleting.
    pub gap: Option<LengthExpr>,
    /// How DXF bend notes show angles: bend or included, ignoring case and surrounding blanks.
    /// Ignored when deleting.
    pub angle_display: Option<AngleDisplayParam>,
    /// Where the bends' K-factor comes from: k_factor (the rule's `k_factor`), or deduction or
    /// allowance (worked out from `unfold_value`), ignoring case and surrounding blanks.
    /// Ignored when deleting.
    pub unfold_method: Option<UnfoldMethodParam>,
    /// The 90° bend deduction or allowance a press brake chart gives for the rule's thickness and
    /// bend radius; read only when `unfold_method` is deduction or allowance. Ignored when deleting.
    pub unfold_value: Option<LengthExpr>,
    /// Make this the active rule. Default: true if there is no saved active rule, otherwise false.
    /// False leaves the active choice unchanged; ignored when deleting.
    pub active: Option<bool>,
    /// Delete the named saved rule instead of editing it. Default: false. Deleting the active
    /// rule clears that choice; listing then uses the first remaining rule, else built-in steel.
    pub delete: Option<bool>,
    /// The material the rule is for: a label of at most 128 characters on one line, saved with
    /// the rule; empty clears it. With `gauge`, a material of the standard library
    /// (`sheet.rule_library`). Ignored when deleting.
    pub material: Option<String>,
    /// A gauge or metric thickness of `material` in the standard library (`16`, `16 ga`,
    /// `1.5 mm`): the rule takes its
    /// thickness and keeps its own bend radius; its K-factor is the bend model's estimate, unless
    /// `k_factor` is given. Needs `material`. Ignored when deleting.
    pub gauge: Option<String>,
    /// With `gauge`, the bend method the K-factor estimate is for: air (default), bottoming or
    /// coining. Ignored otherwise.
    pub bend_method: Option<String>,
}

/// The standard library of sheet metal materials and gauges, each value with its sources.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct RuleLibraryParams {
    /// Only this material's gauges (ignoring case). Default: every material.
    pub material: Option<String>,
}

/// A source of the library's values.
#[derive(Debug, serde::Serialize, JsonSchema)]
pub struct LibrarySource {
    pub id: String,
    pub title: String,
    pub url: String,
}

/// One material in one gauge: the rule `sheet.manage_rules` makes from `material` and `gauge`.
#[derive(Debug, serde::Serialize, JsonSchema)]
pub struct LibraryRule {
    pub name: String,
    pub material: String,
    pub gauge: String,
    /// Whose gauge chart `gauge` is from.
    pub chart: String,
    /// The thickness as the rule takes it, and in millimetres.
    pub thickness: String,
    pub thickness_mm: f64,
    /// The column of the generic K-factor chart the material reads: soft, medium or hard.
    pub hardness: Option<String>,
    /// The material's published minimum inside radius at this thickness (an expression, and in
    /// millimetres), when there is one. The working radius is the tooling's.
    pub min_bend_radius: Option<String>,
    pub min_bend_radius_mm: Option<f64>,
    /// Ids of the sources of these values.
    pub sources: Vec<String>,
}

/// The library and where its values come from.
#[derive(Debug, serde::Serialize, JsonSchema)]
pub struct RuleLibraryResult {
    pub name: String,
    pub note: String,
    pub materials: Vec<String>,
    pub sources: Vec<LibrarySource>,
    pub rules: Vec<LibraryRule>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// A rule name, checked by the handler's reader.
#[derive(Debug)]
pub struct RuleName(pub String);

impl<'de> Deserialize<'de> for RuleName {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        crate::cmd::sheet_rule_name(&v).map(|n| RuleName(n.to_string())).map_err(|why| D::Error::custom(whole(why)))
    }
}

impl JsonSchema for RuleName {
    fn schema_name() -> Cow<'static, str> {
        "SheetRuleName".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"type": "string", "description": "Trimmed, nonempty rule name, at most 128 bytes after trimming."})
    }
}

/// A rule's bend-note angle display, checked by the same parser as the handler.
#[derive(Debug)]
pub struct AngleDisplayParam(pub solidcraft_doc::sheet::AngleDisplay);

impl<'de> Deserialize<'de> for AngleDisplayParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Value::deserialize(d)?
            .as_str()
            .and_then(solidcraft_doc::sheet::AngleDisplay::parse)
            .map(AngleDisplayParam)
            .ok_or_else(|| D::Error::custom("must be bend or included"))
    }
}

impl JsonSchema for AngleDisplayParam {
    fn schema_name() -> Cow<'static, str> {
        "SheetAngleDisplay".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"type": "string", "description": "bend or included, ignoring case and surrounding blanks.",
            "pattern": format!("^{blank}([Bb][Ee][Nn][Dd]|[Ii][Nn][Cc][Ll][Uu][Dd][Ee][Dd]){blank}$", blank = blanks())})
    }
}

/// A rule's unfold method, checked by the same parser as the handler.
#[derive(Debug)]
pub struct UnfoldMethodParam(pub solidcraft_doc::sheet::UnfoldMethod);

impl<'de> Deserialize<'de> for UnfoldMethodParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Value::deserialize(d)?
            .as_str()
            .and_then(solidcraft_doc::sheet::UnfoldMethod::parse)
            .map(UnfoldMethodParam)
            .ok_or_else(|| D::Error::custom("must be k_factor, deduction or allowance"))
    }
}

impl JsonSchema for UnfoldMethodParam {
    fn schema_name() -> Cow<'static, str> {
        "SheetUnfoldMethod".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"type": "string", "description": "k_factor, deduction or allowance, ignoring case and surrounding blanks \
            (also k-factor, k factor, kfactor, bend_deduction and bend_allowance)."})
    }
}

/// A saved rule's expressions, including the default bend-angle display and unfold method which
/// the saved design omits. These are expressions, not evaluated values.
#[derive(Debug, serde::Serialize, JsonSchema)]
pub struct RuleReply {
    pub name: String,
    pub thickness: String,
    pub k_factor: String,
    pub bend_radius: String,
    pub relief_width: String,
    pub relief_depth: String,
    pub corner_relief: String,
    pub corner_relief_shape: String,
    pub bend_relief_shape: String,
    pub hem_gap: String,
    pub gap: String,
    pub angle_display: String,
    /// The material the rule is for; left out when none is set.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub material: String,
    pub unfold_method: String,
    /// Empty unless the rule has a 90° bend deduction or allowance.
    pub unfold_value: String,
}

impl From<&solidcraft_doc::sheet::SheetRule> for RuleReply {
    fn from(r: &solidcraft_doc::sheet::SheetRule) -> Self {
        Self {
            name: r.name.clone(),
            thickness: r.thickness.clone(),
            k_factor: r.k_factor.clone(),
            bend_radius: r.bend_radius.clone(),
            relief_width: r.relief_width.clone(),
            relief_depth: r.relief_depth.clone(),
            corner_relief: r.corner_relief.clone(),
            corner_relief_shape: r.corner_relief_shape.clone(),
            bend_relief_shape: r.bend_relief_shape.clone(),
            hem_gap: r.hem_gap.clone(),
            gap: r.gap.clone(),
            angle_display: r.angle_display.clone(),
            material: r.material.clone(),
            unfold_method: r.unfold_method.clone(),
            unfold_value: r.unfold_value.clone(),
        }
    }
}

/// Evaluated rule values: lengths in millimetres, dimensionless K-factor and canonical choices.
/// A rule that unfolds by bend deduction or allowance gives the K-factor its 90° value works out to.
#[derive(Debug, serde::Serialize, JsonSchema)]
pub struct RuleValuesReply {
    pub thickness: f64,
    pub k_factor: f64,
    pub bend_radius: f64,
    pub relief_width: f64,
    pub relief_depth: f64,
    pub corner_relief: f64,
    pub corner_relief_shape: String,
    pub bend_relief_shape: String,
    pub hem_gap: f64,
    pub gap: f64,
    pub angle_display: String,
}

impl From<solidcraft_doc::sheet::RuleValues> for RuleValuesReply {
    fn from(r: solidcraft_doc::sheet::RuleValues) -> Self {
        Self {
            thickness: r.thickness,
            k_factor: r.k_factor,
            bend_radius: r.bend_radius,
            relief_width: r.relief_width,
            relief_depth: r.relief_depth,
            corner_relief: r.corner_relief,
            corner_relief_shape: r.corner_relief_shape.name().into(),
            bend_relief_shape: r.bend_relief_shape.name().into(),
            hem_gap: r.hem_gap,
            gap: r.gap,
            angle_display: r.angle_display.name().into(),
        }
    }
}

/// A rule and its evaluated values, or null values if its expressions no longer evaluate.
#[derive(Debug, serde::Serialize, JsonSchema)]
pub struct ListedRule {
    pub rule: RuleReply,
    pub values: Option<RuleValuesReply>,
}

/// The rule list and effective active name.
#[derive(Debug, serde::Serialize, JsonSchema)]
pub struct RulesResult {
    pub rules: Vec<ListedRule>,
    pub active: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// A feature that failed to rebuild after a rule was edited.
#[derive(Debug, serde::Serialize, JsonSchema)]
pub struct RuleFeatureError {
    pub feature: String,
    pub error: String,
}

/// A successful rule edit or deletion, preserving the existing reply alternatives.
#[derive(Debug, serde::Serialize, JsonSchema)]
#[serde(untagged)]
pub enum ManageRulesResult {
    Changed {
        rule: Box<RuleReply>,
        values: RuleValuesReply,
        errors: Vec<RuleFeatureError>,
        /// What a standard library pick estimated or found (#18304): a K-factor from the bend
        /// model, a radius under the material's published minimum.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        notes: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        param_warnings: Vec<String>,
    },
    Deleted {
        deleted: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        param_warnings: Vec<String>,
    },
}

/// A point in mm on a sheet edge, `[x, y, z]` or `{x, y, z}`, with a path flange's message for
/// `edge`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SheetEdgePoint(pub Vec3);

impl<'de> Deserialize<'de> for SheetEdgePoint {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        crate::params::vec3(&Value::deserialize(d)?).map(SheetEdgePoint).ok_or_else(|| D::Error::custom("must be a point [x, y, z] on a sheet edge"))
    }
}

impl JsonSchema for SheetEdgePoint {
    fn schema_name() -> Cow<'static, str> {
        "SheetEdgePoint".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        Point3::json_schema(generator)
    }
}

/// Add a path flange: flanges along an open chain of sketch lines drawn on a plane across a
/// sheet edge, from the edge out. Each line is one flange as long as the line (to the outer face
/// from the virtual sharp) and each corner one bend, turning the way the lines turn. One
/// feature, one body. `participants` changes nothing.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct PathFlangeParams {
    /// A point on a top or bottom edge of the sheet, where the path starts.
    pub edge: SheetEdgePoint,
    /// The sketch holding the path, by id or name.
    pub sketch: SketchRef,
    /// The path's lines: 1 to 64 lines of `sketch`, by id, in one open chain, in any order. Arcs
    /// are refused.
    pub curves: StringList,
    /// The inner bend radius. Default: the sheet's rule's.
    #[serde(default)]
    pub radius: Option<LengthExpr>,
    /// The sheet metal body. Default: the sheet with an edge nearest `edge`.
    #[serde(default)]
    pub body: Option<String>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// Read a sheet's flat pattern: its size, outline, cut-outs, pockets, bends and perforations, in
/// flat coordinates (mm, in the sheet's flat: the plane its surface is laid out in, where the
/// feature that made the sheet put it, its sketch's plane or the converted face's). Refused while
/// a feature that is not sheet metal (a fillet, a join) has changed the body.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct FlatPatternParams {
    /// The sheet metal body. Default: the last sheet.
    #[serde(default)]
    pub body: Option<String>,
    /// Return compact outlines and cut-outs instead of duplicate point lists. Default: false.
    #[serde(default)]
    pub summary: bool,
}

/// Export a sheet's bend table: a row per bend, in mm and degrees, with the rule and the bend's
/// centre line in flat coordinates. A bend that cut-outs split has a row for each piece.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct BendTableParams {
    /// The sheet metal body. Default: the last sheet.
    #[serde(default)]
    pub body: Option<String>,
    /// csv (a header and a row per bend, quoted body and rule names, CRLF line ends) or json (the
    /// flat pattern that `sheet.flat_pattern` returns, as text). Default: csv.
    #[serde(default)]
    pub format: Option<BendTableFormatParam>,
    /// The file to write. Default (or blank): no file; the reply holds the table's text.
    #[serde(default)]
    pub path: Option<String>,
}

/// Export a sheet's flat pattern as a DXF drawing (AutoCAD 2000, mm): the outline, the cut-outs,
/// the letters, the bend lines and their notes, each on the layer for its role.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ExportDxfParams {
    /// The sheet metal body. Default: the last sheet. Not with `per_body`.
    #[serde(default)]
    pub body: Option<String>,
    /// The file to write. Default (or blank): no file, and the reply holds the DXF text. With
    /// `per_body`, one file per sheet body, `<path>-<body>.dxf`.
    #[serde(default)]
    pub path: Option<String>,
    /// mm: the drawing in millimetres ($INSUNITS 4). inches: every coordinate, radius and text
    /// height in inches ($INSUNITS 1, $MEASUREMENT 0), the bend notes' radii and the pocket
    /// layers' depths in inches too. Default: mm.
    #[serde(default)]
    pub units: Option<DxfUnitsParam>,
    /// exact: an ellipse as ELLIPSE, splines, text outlines and the other Béziers as SPLINE.
    /// arcs: tangent arcs and lines within 0.001 mm, for machines that read only those.
    /// Default: exact.
    #[serde(default)]
    pub curves: Option<DxfCurvesParam>,
    /// cut: the letters text cut through the sheet are cut contours on layer TEXT. etch: single
    /// contours on layer ETCH, and the sheet keeps its material there. Text machined to a depth
    /// is always on ETCH. Default: cut.
    #[serde(default)]
    pub text: Option<DxfTextParam>,
    /// A note beside each bend line, `B1 UP 90° R1`, and each formed bead, `BEAD UP D2 W10`, on
    /// layer BEND_NOTES. Default: false.
    #[serde(default)]
    pub bend_notes: Option<bool>,
    /// How high the letters of `bend_notes` and `hardware_notes` are, in mm. Default: 3; a call
    /// with neither doesn't use it, but a value out of range is refused either way.
    #[serde(default)]
    pub note_height: Option<DxfNoteHeight>,
    /// A note beside each press-in hardware hole on layer HARDWARE, `M3 nut`, as high as
    /// `note_height`; not with `layers: single`. Default: false, so the file for a shop is the
    /// sheet and its mounting holes only.
    #[serde(default)]
    pub hardware_notes: Option<bool>,
    /// The bend lines on layers BEND_UP and BEND_DOWN. Default: true; false leaves them out, for
    /// a cutter that would cut them.
    #[serde(default)]
    pub bend_lines: Option<bool>,
    /// The markings: the letters' contours on TEXT/ETCH and the notes of bends and formed beads.
    /// Default: true; false leaves them out, for a cutter that would etch them. The notes beside
    /// hardware holes are asked for on their own (`hardware_notes`).
    #[serde(default)]
    pub markings: Option<bool>,
    /// roles: the layer for each role (and, with `hardware_notes`, layer HARDWARE).
    /// single: every entity on layer 0, with no hardware notes. Default: roles.
    #[serde(default)]
    pub layers: Option<DxfLayersParam>,
    /// A DXF profile: which layer, colour and linetype each role is written with, and the roles
    /// left out. A profile file's path, or the profile itself as an object
    /// (`docs/formats/dxf-profiles.md`). Default: the standard layers. Not with `layers: single`.
    #[serde(default)]
    pub profile: Option<DxfProfileParam>,
    /// A file for every sheet body, or their DXF texts when there is no `path`. Not with `body`.
    /// Default: false.
    #[serde(default)]
    pub per_body: Option<bool>,
}

/// A DXF export's `units`: millimetres or inches, in any case (read by `sheet::dxf_units`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DxfUnitsParam(pub(crate) crate::cmd::DxfUnits);

impl<'de> Deserialize<'de> for DxfUnitsParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        v.as_str().and_then(crate::cmd::dxf_units).map(DxfUnitsParam).ok_or_else(|| D::Error::custom("must be mm or inches"))
    }
}

impl JsonSchema for DxfUnitsParam {
    fn schema_name() -> Cow<'static, str> {
        "DxfUnits".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "mm or inches, in any case.", "type": "string", "pattern": "^([Mm][Mm]|[Ii][Nn][Cc][Hh][Ee][Ss])$"})
    }
}

/// A DXF export's `curves`: exact or arcs, in any case (read by `sheet::dxf_curves`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DxfCurvesParam(pub(crate) crate::cmd::DxfCurves);

impl<'de> Deserialize<'de> for DxfCurvesParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        v.as_str().and_then(crate::cmd::dxf_curves).map(DxfCurvesParam).ok_or_else(|| D::Error::custom("must be exact or arcs"))
    }
}

impl JsonSchema for DxfCurvesParam {
    fn schema_name() -> Cow<'static, str> {
        "DxfCurves".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "exact or arcs, in any case.", "type": "string", "pattern": "^([Ee][Xx][Aa][Cc][Tt]|[Aa][Rr][Cc][Ss])$"})
    }
}

/// A DXF export's `text`: cut or etch, in any case (read by `sheet::dxf_text`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DxfTextParam(pub(crate) crate::cmd::DxfText);

impl<'de> Deserialize<'de> for DxfTextParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        v.as_str().and_then(crate::cmd::dxf_text).map(DxfTextParam).ok_or_else(|| D::Error::custom("must be cut or etch"))
    }
}

impl JsonSchema for DxfTextParam {
    fn schema_name() -> Cow<'static, str> {
        "DxfText".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "cut or etch, in any case.", "type": "string", "pattern": "^([Cc][Uu][Tt]|[Ee][Tt][Cc][Hh])$"})
    }
}

/// A DXF export's `layers`: false for the layer of each role, true for everything on layer 0, in
/// any case (read by `sheet::dxf_layers`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DxfLayersParam(pub(crate) bool);

impl<'de> Deserialize<'de> for DxfLayersParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        v.as_str().and_then(crate::cmd::dxf_layers).map(DxfLayersParam).ok_or_else(|| D::Error::custom("must be roles or single"))
    }
}

impl JsonSchema for DxfLayersParam {
    fn schema_name() -> Cow<'static, str> {
        "DxfLayers".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "roles or single, in any case.", "type": "string", "pattern": "^([Rr][Oo][Ll][Ee][Ss]|[Ss][Ii][Nn][Gg][Ll][Ee])$"})
    }
}

/// A DXF export's `profile`: the path of a profile file, or the profile as an object. The export
/// reads and checks it (`sheet::dxf_profile`), so its refusals name the role and the value.
#[derive(Clone, Debug, PartialEq)]
pub enum DxfProfileParam {
    Path(String),
    Profile(serde_json::Map<String, Value>),
}

impl<'de> Deserialize<'de> for DxfProfileParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::String(path) if !path.trim().is_empty() => Ok(DxfProfileParam::Path(path)),
            Value::Object(profile) => Ok(DxfProfileParam::Profile(profile)),
            _ => Err(D::Error::custom("must be a DXF profile file's path or a profile object")),
        }
    }
}

impl JsonSchema for DxfProfileParam {
    fn schema_name() -> Cow<'static, str> {
        "DxfProfile".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "A DXF profile file's path, or the profile itself: {format: \"solidcraft-dxf-profile\", version?, name?, note?, roles?: {<role>: {on?, layer?, color?, linetype?}}}.",
            "anyOf": [
                {"type": "string", "minLength": 1},
                {"type": "object", "required": ["format"]}
            ]
        })
    }
}

/// A DXF bend note's height: a number of mm from 0.1 to 100 (read by `sheet::dxf_note_height`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DxfNoteHeight(pub f64);

impl<'de> Deserialize<'de> for DxfNoteHeight {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        v.as_f64().and_then(crate::cmd::dxf_note_height).map(DxfNoteHeight).ok_or_else(|| D::Error::custom("must be a number of mm from 0.1 to 100"))
    }
}

impl JsonSchema for DxfNoteHeight {
    fn schema_name() -> Cow<'static, str> {
        "DxfNoteHeight".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "How high a bend note's letters are, in mm.",
            "type": "number",
            "minimum": 0.1,
            "maximum": 100.0
        })
    }
}

/// What `sheet.export_dxf` returns: the file it wrote, the DXF text, or one of each per sheet body.
#[derive(Debug, serde::Serialize, JsonSchema)]
#[serde(untagged)]
pub enum ExportDxfResult {
    /// The DXF went to `path`.
    Written {
        path: String,
        /// How many bend lines the drawing has, which its notes and bend layers describe.
        bends: usize,
        /// In the warn parameter-check mode: what the call's parameters got wrong.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        param_warnings: Vec<String>,
    },
    /// No `path`: the DXF text.
    Text {
        dxf: String,
        /// How many bend lines the drawing has.
        bends: usize,
        /// In the warn parameter-check mode: what the call's parameters got wrong.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        param_warnings: Vec<String>,
    },
    /// `per_body`: one entry per sheet body, in the order the design lists them.
    Files {
        files: Vec<DxfFile>,
        /// In the warn parameter-check mode: what the call's parameters got wrong.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        param_warnings: Vec<String>,
    },
}

/// One sheet's DXF in a `per_body` reply: the file it wrote, or its text when there is no path.
#[derive(Debug, serde::Serialize, JsonSchema)]
pub struct DxfFile {
    /// The sheet metal body this drawing is for.
    pub body: String,
    /// The file this drawing went to. Left out when there is no `path`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The DXF text. Left out when it went to a file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dxf: Option<String>,
    /// How many bend lines this drawing has.
    pub bends: usize,
}

/// The form of a bend table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum BendTableFormat {
    Csv,
    Json,
}

/// A bend table's `format`, in any case (read by `sheet::bend_table_format`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BendTableFormatParam(pub BendTableFormat);

impl<'de> Deserialize<'de> for BendTableFormatParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        v.as_str().and_then(crate::cmd::bend_table_format).map(BendTableFormatParam).ok_or_else(|| D::Error::custom("must be csv or json"))
    }
}

impl JsonSchema for BendTableFormatParam {
    fn schema_name() -> Cow<'static, str> {
        "BendTableFormat".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "csv or json, in any case.", "type": "string", "pattern": "^([Cc][Ss][Vv]|[Jj][Ss][Oo][Nn])$"})
    }
}

/// A point `[x, y]` in flat coordinates, in mm.
pub type FlatPoint = [f64; 2];

/// One curve of a cut-out's exact shape.
#[derive(Debug, serde::Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum FlatSegment {
    /// A straight line from its first point to its second.
    Line([FlatPoint; 2]),
    /// A circular arc.
    Arc {
        center: FlatPoint,
        radius: f64,
        /// Where the arc starts, in degrees counterclockwise from +X.
        start_deg: f64,
        /// How far it turns, in degrees: positive counterclockwise.
        sweep_deg: f64,
    },
    /// Any other curve (an ellipse, a spline), as points within 0.001 mm of it.
    Polyline(Vec<FlatPoint>),
}

/// A circle's centre and radius, in mm.
#[derive(Debug, serde::Serialize, JsonSchema)]
pub struct FlatCircle {
    pub center: FlatPoint,
    pub radius: f64,
}

/// A cut-out's exact shape: a whole circle, or its curves in order.
#[derive(Debug, serde::Serialize, JsonSchema)]
#[serde(untagged)]
pub enum FlatShape {
    Circle { circle: FlatCircle },
    Segments { segments: Vec<FlatSegment> },
}

/// Which side of the sheet a pocket is machined from.
#[derive(Debug, serde::Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum PocketSide {
    /// From the flat's bottom face.
    Bottom,
    /// From its top face.
    Top,
    /// Inside the sheet, open to neither face.
    Internal,
}

/// A pocket: material machined to a depth, not through the sheet.
#[derive(Debug, serde::Serialize, JsonSchema)]
pub struct FlatPocket {
    /// Its outer contour, as points within 0.001 mm (omitted in a summary).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outline: Option<Vec<FlatPoint>>,
    /// The same contour exactly; in a summary, compactly.
    pub outline_shape: FlatShape,
    /// Islands inside it that keep their material, as points within 0.001 mm (omitted in a summary).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cutouts: Option<Vec<Vec<FlatPoint>>>,
    /// The same islands exactly, in the same order.
    pub cutout_shapes: Vec<FlatShape>,
    pub side: PocketSide,
    /// `z1_mm` less `z0_mm`.
    pub depth_mm: f64,
    /// The pocket's bottom and top, measured from the flat's bottom face, in mm.
    pub z0_mm: f64,
    pub z1_mm: f64,
}

/// Which way a bend folds: up toward the flat's top face (+z), down toward its bottom.
#[derive(Debug, serde::Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum BendDirection {
    Up,
    Down,
}

/// A bend of the flat pattern.
#[derive(Debug, serde::Serialize, JsonSchema)]
pub struct FlatBend {
    /// The bend's number, from 1. The stretches that cut-outs leave of one bend each have a row,
    /// with the same number.
    pub bend: usize,
    /// The bend angle, in degrees.
    pub angle_deg: f64,
    /// The angle left between the bend's sides, in degrees: 180 less `angle_deg`.
    pub included_angle_deg: f64,
    /// The inner bend radius, in mm.
    pub radius: f64,
    pub direction: BendDirection,
    /// The bend allowance (the bend zone's width in the flat), in mm.
    pub allowance: f64,
    /// The length of this stretch of the bend's centre line, in mm.
    pub length: f64,
    /// The bend's centre line, from `start` to `end`.
    pub start: FlatPoint,
    pub end: FlatPoint,
}

/// How a perforation field lays out its holes.
#[derive(Debug, serde::Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum FlatPerforationPattern {
    /// Rows offset for a 60° pattern.
    Staggered,
    Square,
}

/// The mounting hole of press-in hardware (a nut, stud or standoff) in the flat pattern
/// (`sheet.hardware`, #17752).
#[derive(Debug, serde::Serialize, JsonSchema)]
pub struct FlatHardware {
    /// The hole feature's id (a pattern's or mirror's, for a copy).
    pub feature: u64,
    /// Which of the feature's holes it is, from 0, as cut: a later cut that removes another of them
    /// doesn't change it (`drawing.hardware_callout.add` names a hole by it).
    pub copy: u32,
    /// The kind of hardware.
    pub kind: HardwareKindParam,
    /// The thread (`M3`).
    pub thread: String,
    /// A stud's or standoff's length, in mm; null for a nut.
    pub length: Option<f64>,
    /// The part id a component or a drawing can name it by (`nut.m3`).
    pub part: String,
    /// The hole's centre in the flat pattern, in mm.
    pub position: FlatPoint,
    /// The hole's diameter, in mm.
    pub hole_diameter: f64,
}

/// A perforation field: round holes in the flat pattern, not cut into the solid.
#[derive(Debug, serde::Serialize, JsonSchema)]
pub struct FlatPerforation {
    /// The `sheet.perforate` feature's id.
    pub feature: u64,
    /// The holes' diameter, the distance between their centres and how far they stay clear of
    /// edges, cut-outs and bends, in mm.
    pub diameter: f64,
    pub pitch: f64,
    pub margin: f64,
    pub pattern: FlatPerforationPattern,
    /// How many holes the field has.
    pub count: usize,
    /// The holes' area together, in mm².
    pub open_area_mm2: f64,
}

/// A hole drilled along a panel into its rim, drilled after cutting and not in the outline.
#[derive(Debug, serde::Serialize, JsonSchema)]
pub struct FlatBore {
    /// The panel it is drilled into, by number from 0.
    pub panel: usize,
    /// Where it starts, in flat coordinates with z up from the bottom face, in mm.
    pub start: [f64; 3],
    /// Its direction, a unit vector.
    pub axis: [f64; 3],
    /// Its diameter and length, in mm.
    pub diameter: f64,
    pub length: f64,
}

/// Which of a roll's lines a [`FlatRollLine`] is.
#[derive(Debug, serde::Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum FlatRollEdge {
    /// Where the roll starts.
    Start,
    /// Where it ends.
    End,
    /// Its middle.
    Middle,
}

/// A line across a roll in the flat, along its rulings, as a bend has its centre line.
#[derive(Debug, serde::Serialize, JsonSchema)]
pub struct FlatRollLine {
    /// The roll's panel, by number from 0.
    pub panel: usize,
    pub line: FlatRollEdge,
    /// The line, from `start` to `end`.
    pub start: FlatPoint,
    pub end: FlatPoint,
}

/// A roll of the flat (a rolled panel: part of a cylinder or a cone), as a bend has its row.
#[derive(Debug, serde::Serialize, JsonSchema)]
pub struct FlatRoll {
    /// The roll's number, from 1.
    pub roll: usize,
    /// Its panel, by number from 0.
    pub panel: usize,
    /// The inside radius, in mm; `null` for a cone, whose radius runs along it.
    pub radius: Option<f64>,
    /// How far it turns, in degrees.
    pub angle_deg: f64,
    /// Its length along its rulings, and how wide it lies in the flat, in mm.
    pub length: f64,
    pub width: f64,
}

/// Which side a formed bead stands out of: up out of the sheet's surface, the side the flat is
/// drawn from, or down out of the other.
#[derive(Debug, serde::Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum FlatBeadDirection {
    Up,
    Down,
}

/// A formed bead (`sheet.bead`): pressed after cutting, not in the outline (the blank is flat).
#[derive(Debug, serde::Serialize, JsonSchema)]
pub struct FlatBead {
    /// The `sheet.bead` feature's id, and the sketch curve its centreline is.
    pub feature: u64,
    pub curve: String,
    pub direction: FlatBeadDirection,
    /// Its centreline's ends, where the end ramps meet the face, and its footprint's four corners.
    pub start: FlatPoint,
    pub end: FlatPoint,
    pub footprint: [FlatPoint; 4],
    /// Its depth and width on the side it stands out of, in mm, and its flanks' angle to the
    /// face, in degrees.
    pub depth: f64,
    pub width: f64,
    pub angle_deg: f64,
    /// Its crown's width and length between the virtual sharps, in mm.
    pub crown_width: f64,
    pub crown_length: f64,
    /// The inner radii of its bends at the base and at the crown, and each end ramp's length, in
    /// mm.
    pub base_radius: f64,
    pub crown_radius: f64,
    pub end_length: f64,
}

/// How a flat pattern's own blank axes were chosen (`sheet.flat_pattern`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BlankAxes {
    /// Aligned to the flat's bend lines.
    Bends,
    /// Minimum-area enclosing rectangle around the flat's outer contours (used when there are no
    /// bend lines).
    MinArea,
}

/// What `sheet.flat_pattern` returns: the sheet's flat pattern in flat coordinates (mm, in the
/// sheet's flat: the plane its surface is laid out in, where the feature that made the sheet put
/// it, its sketch's plane or the converted face's). The `json` form of `sheet.export_bend_table`
/// is this as text.
#[derive(Debug, serde::Serialize, JsonSchema)]
pub struct FlatPatternResult {
    /// The sheet metal body.
    pub body: String,
    /// Its sheet metal rule, by name.
    pub rule: String,
    /// The sheet's thickness, in mm.
    pub thickness: f64,
    /// The K-factor its bends unfold with.
    pub k_factor: f64,
    /// The flat pattern's width and height (its bounding box) and its thickness, in mm.
    pub flat_size_mm: [f64; 3],
    /// The blank's own length and width along its own axes (`[length, width]`, `length >= width`),
    /// in mm.
    pub blank_size_mm: [f64; 2],
    /// The counter-clockwise turn in degrees `[0, 360)`, kept to 0.01°, that brings the blank's
    /// length horizontal.
    pub blank_angle_deg: f64,
    /// How the blank's own axes were chosen: `"bends"` when aligned to bend lines, or `"min_area"`
    /// when taken from the minimum-area enclosing rectangle around the outline.
    pub blank_axes: BlankAxes,
    /// The outer contours, one per piece, as points within 0.001 mm (omitted in a summary).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outline: Option<Vec<Vec<FlatPoint>>>,
    /// The compact outer contours, one per piece, in a summary.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outline_shapes: Option<Vec<FlatShape>>,
    /// The cut-outs through the sheet, as points within 0.001 mm (omitted in a summary).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cutouts: Option<Vec<Vec<FlatPoint>>>,
    /// The same cut-outs exactly, in the same order.
    pub cutout_shapes: Vec<FlatShape>,
    pub pockets: Vec<FlatPocket>,
    pub bends: Vec<FlatBend>,
    /// The lines across each roll: where it starts, where it ends and its middle.
    pub roll_lines: Vec<FlatRollLine>,
    /// Each roll's row.
    pub roll_table: Vec<FlatRoll>,
    /// How many of the sheet's panels are rolls.
    pub rolls: usize,
    /// Whether the sheet is unfolded now.
    pub unfolded: bool,
    pub perforations: Vec<FlatPerforation>,
    /// The mounting holes of press-in hardware the flat has, in the order they were cut. Left out
    /// when none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hardware: Vec<FlatHardware>,
    /// One box per original bend in order, `[min x, max x, min y, max y]` in mm, or `null` if the whole zone was cut away.
    pub bend_zones: Vec<Option<[f64; 4]>>,
    /// Left out when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bores: Vec<FlatBore>,
    /// Left out when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub beads: Vec<FlatBead>,
    /// The cuts with no width, each from its start to its end: a tear relief's, where the stretches of a
    /// split edge part, and along the sides of a flange that fills its hole's edge. They aren't in the
    /// outline. Left out when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub slits: Vec<[FlatPoint; 2]>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `sheet.export_bend_table` returns: the file it wrote, or the table's text.
#[derive(Debug, serde::Serialize, JsonSchema)]
#[serde(untagged)]
pub enum BendTableResult {
    /// The table went to `path`.
    Written {
        path: String,
        format: BendTableFormat,
        /// How many rows the table has: one per bend, or per stretch of a bend that cut-outs split.
        bends: usize,
        /// In the warn parameter-check mode: what the call's parameters got wrong.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        param_warnings: Vec<String>,
    },
    /// No `path`: the table's text.
    Text {
        format: BendTableFormat,
        text: String,
        /// How many rows the table has: one per bend, or per stretch of a bend that cut-outs split.
        bends: usize,
        /// In the warn parameter-check mode: what the call's parameters got wrong.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        param_warnings: Vec<String>,
    },
}

#[cfg(test)]
#[path = "sheet_tests.rs"]
mod tests;
