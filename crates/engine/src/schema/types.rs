//! Shared parameter types. Each one decides acceptance with the helper the handlers already
//! use, applied to the raw JSON value, so a contract can never accept a value its handler's own
//! reader would refuse. Their schemas describe the accepted forms.

use std::borrow::Cow;

use cad_values::{Vec2, Vec3};
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer};
use serde_json::{Value, json};
use solidcraft_doc::{Expr, OffsetEdges, Operation, ThinEnds, ThinSide, Touching};

use super::check::{keyed, whole};
use crate::params;

/// For optional fields whose key may be absent but not `null`: absent is `None` (with
/// `#[serde(default)]`), a present value, `null` included, goes to `T`'s deserializer. Pair it
/// with `#[schemars(with = "T")]` so the schema has no `null` branch.
pub fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

/// A coordinate's schema: a number below 1e9 in size, as `params::finite` requires.
fn coordinate() -> Value {
    json!({"type": "number", "exclusiveMinimum": -1e9, "exclusiveMaximum": 1e9})
}

/// The characters Rust's `trim` removes (Unicode `White_Space`), as ranges. A regex's `\s`
/// differs (it has U+FEFF and lacks U+0085), so the expression schema spells them out.
pub(crate) const WHITESPACE: [(char, char); 10] = [
    ('\u{9}', '\u{d}'),
    (' ', ' '),
    ('\u{85}', '\u{85}'),
    ('\u{a0}', '\u{a0}'),
    ('\u{1680}', '\u{1680}'),
    ('\u{2000}', '\u{200a}'),
    ('\u{2028}', '\u{2029}'),
    ('\u{202f}', '\u{202f}'),
    ('\u{205f}', '\u{205f}'),
    ('\u{3000}', '\u{3000}'),
];

/// [`WHITESPACE`] as the inside of a regex character class.
#[doc(hidden)]
pub fn whitespace_class() -> String {
    let u = |c: char| format!("\\u{:04x}", c as u32);
    WHITESPACE.iter().map(|&(a, b)| if a == b { u(a) } else { format!("{}-{}", u(a), u(b)) }).collect()
}

/// A pattern for text that isn't blank once trimmed: a character outside [`WHITESPACE`].
#[doc(hidden)]
pub fn not_blank_pattern() -> String {
    format!("[^{}]", whitespace_class())
}

/// `v` as the only key of an object, for the helpers that read `p.get(key)`.
fn wrap(v: Value) -> Value {
    json!({ "v": v })
}

macro_rules! expr_type {
    ($(#[$doc:meta])* $name:ident, $title:literal, $description:literal) => {
        $(#[$doc])*
        #[derive(Clone, Debug, PartialEq)]
        pub struct $name(pub Expr);

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let v = wrap(Value::deserialize(d)?);
                params::expr(&v, "v").map($name).ok_or_else(|| D::Error::custom(params::expr_problem(v.get("v"))))
            }
        }

        impl JsonSchema for $name {
            fn schema_name() -> Cow<'static, str> {
                $title.into()
            }
            fn json_schema(_: &mut SchemaGenerator) -> Schema {
                json_schema!({
                    "description": $description,
                    "anyOf": [
                        {"type": "number", "exclusiveMinimum": -1e9, "exclusiveMaximum": 1e9},
                        {"type": "string", "minLength": 1, "maxLength": 4096, "pattern": not_blank_pattern()}
                    ]
                })
            }
        }
    };
}

expr_type!(
    /// A length: a number, read in the design's length unit, or an expression such as
    /// `"w / 2"` or `"30 mm"`.
    LengthExpr,
    "LengthExpr",
    "A length: a number in the design's length unit, or an expression such as \"w / 2\" or \"30 mm\"."
);
expr_type!(
    /// An angle: a number of degrees, or an expression such as `"30 deg"` or `"a / 2"`.
    AngleExpr,
    "AngleExpr",
    "An angle: a number of degrees, or an expression such as \"30 deg\" or \"a / 2\"."
);
expr_type!(
    /// A plain number, or an expression such as `"k / 2"`: a ratio or a factor, with no unit.
    NumberExpr,
    "NumberExpr",
    "A number with no unit, or an expression such as \"k / 2\"."
);

/// Scale's `factors`: three factors, along X, Y and Z, each a [`NumberExpr`]. The handler takes
/// any three values, reading an item that isn't text as its JSON text (`true`, `null`), and
/// reports one that doesn't evaluate as a bad expression. Strict refuses, with this type's
/// message, a blank item, a number of 1e9 or more in size, text over 4 KB, or one that isn't a
/// number or an expression.
#[derive(Clone, Debug, PartialEq)]
pub struct ScaleFactors(pub [NumberExpr; 3]);

impl<'de> Deserialize<'de> for ScaleFactors {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::Array(a) if a.len() == 3 => {
                let factors = a.into_iter().map(|v| params::expr(&wrap(v), "v").map(NumberExpr)).collect::<Option<Vec<_>>>();
                factors
                    .and_then(|f| <[NumberExpr; 3]>::try_from(f).ok())
                    .map(ScaleFactors)
                    .ok_or_else(|| D::Error::custom("must be three numbers or expressions"))
            }
            Value::Array(_) => Err(D::Error::custom(whole("`factors` must have three values"))),
            _ => Err(D::Error::custom("must be three numbers or expressions")),
        }
    }
}

impl JsonSchema for ScaleFactors {
    fn schema_name() -> Cow<'static, str> {
        "ScaleFactors".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let f = generator.subschema_for::<NumberExpr>();
        json_schema!({
            "description": "Factors along X, Y and Z: three numbers or expressions.",
            "type": "array",
            "items": f,
            "minItems": 3,
            "maxItems": 3
        })
    }
}

/// Scale's `size`: three lengths, along X, Y and Z, each a [`LengthExpr`], or null for an axis that
/// keeps its size.
#[derive(Clone, Debug, PartialEq)]
pub struct ScaleSize(pub [Option<LengthExpr>; 3]);

impl<'de> Deserialize<'de> for ScaleSize {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let Value::Array(given) = Value::deserialize(d)? else {
            return Err(D::Error::custom("must be three lengths, null for an axis that keeps its size"));
        };
        let lengths = given.into_iter().map(|v| Option::<LengthExpr>::deserialize(v).map_err(D::Error::custom)).collect::<Result<Vec<_>, _>>()?;
        <[Option<LengthExpr>; 3]>::try_from(lengths).map(ScaleSize).map_err(|_| D::Error::custom(whole("`size` must have three values")))
    }
}

impl JsonSchema for ScaleSize {
    fn schema_name() -> Cow<'static, str> {
        "ScaleSize".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let length = generator.subschema_for::<LengthExpr>();
        json_schema!({
            "description": "Sizes along X, Y and Z: three lengths, null for an axis that keeps its size.",
            "type": "array",
            "items": {"anyOf": [length, {"type": "null"}]},
            "minItems": 3,
            "maxItems": 3
        })
    }
}

/// A point in mm: `[x, y, z]` or `{x, y, z}` of finite numbers (read by `params::vec3`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point3(pub Vec3);

impl<'de> Deserialize<'de> for Point3 {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        params::vec3(&Value::deserialize(d)?).map(Point3).ok_or_else(|| D::Error::custom("must be a point [x, y, z] of numbers"))
    }
}

impl JsonSchema for Point3 {
    fn schema_name() -> Cow<'static, str> {
        "Point3".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        let c = coordinate();
        json_schema!({
            "description": "A point in mm: [x, y, z] or {\"x\", \"y\", \"z\"}.",
            "anyOf": [
                {"type": "array", "items": c, "minItems": 3, "maxItems": 3},
                {"type": "object", "properties": {"x": c, "y": c, "z": c}, "required": ["x", "y", "z"]}
            ]
        })
    }
}

/// A direction: `[x, y, z]` or `{x, y, z}` of finite numbers (read by `params::direction3`).
/// Only which way it points counts, so it has no unit. Whether it may be zero is the handler's
/// check.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Direction3(pub Vec3);

impl<'de> Deserialize<'de> for Direction3 {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        params::direction3(&Value::deserialize(d)?).map(Direction3).ok_or_else(|| D::Error::custom("must be a direction [x, y, z] of numbers"))
    }
}

impl JsonSchema for Direction3 {
    fn schema_name() -> Cow<'static, str> {
        "Direction3".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        let c = coordinate();
        json_schema!({
            "description": "A direction: [x, y, z] or {\"x\", \"y\", \"z\"}. Only which way it points counts, so it has no unit.",
            "anyOf": [
                {"type": "array", "items": c, "minItems": 3, "maxItems": 3},
                {"type": "object", "properties": {"x": c, "y": c, "z": c}, "required": ["x", "y", "z"]}
            ]
        })
    }
}

/// A move in mm: `[dx, dy, dz]` or `{x, y, z}` of finite numbers (read by `params::move3`), how
/// far along each axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Move3(pub Vec3);

impl<'de> Deserialize<'de> for Move3 {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        params::move3(&Value::deserialize(d)?).map(Move3).ok_or_else(|| D::Error::custom("must be a move [x, y, z] of numbers"))
    }
}

impl JsonSchema for Move3 {
    fn schema_name() -> Cow<'static, str> {
        "Move3".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        let c = coordinate();
        json_schema!({
            "description": "A move in mm, how far along X, Y and Z: [x, y, z] or {\"x\", \"y\", \"z\"}.",
            "anyOf": [
                {"type": "array", "items": c, "minItems": 3, "maxItems": 3},
                {"type": "object", "properties": {"x": c, "y": c, "z": c}, "required": ["x", "y", "z"]}
            ]
        })
    }
}

macro_rules! target_point {
    ($(#[$doc:meta])* $name:ident, $message:literal) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq)]
        pub struct $name(pub Vec3);

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                params::vec3(&Value::deserialize(d)?).map($name).ok_or_else(|| D::Error::custom($message))
            }
        }

        impl JsonSchema for $name {
            fn schema_name() -> Cow<'static, str> {
                stringify!($name).into()
            }
            fn inline_schema() -> bool {
                true
            }
            fn json_schema(generator: &mut SchemaGenerator) -> Schema {
                generator.subschema_for::<Point3>()
            }
        }
    };
}

target_point!(
    /// Surface Extrude's `to`: a [`Point3`], with the handler's message.
    ToPoint,
    "must be a point [x, y, z] on the face, vertex or point to extrude to"
);

/// The saved reference types (`solidcraft_doc::construct::GeoRef`) an `object_target!`
/// takes, as its reader does.
const OBJECT_TARGET_SAVED_REFS: &[&str] = &["plane", "construct_point", "sketch_point", "origin"];

/// Extrude's `to`, `from` and `to2` and Revolve's `to`: a [`Point3`], or a construction plane or
/// point (#8527) or a sketch point (#29553) the feature follows, as `object_param` reads them.
/// Kept as given, for the handler. The schema says what a plane, a construction point and a
/// sketch point do: by default, for an extrude's `to`.
macro_rules! object_target {
    ($(#[$doc:meta])* $name:ident, $message:literal) => {
        object_target!(
            $(#[$doc])* $name,
            $message,
            "A plane the extent follows when it moves: XY, XZ, YZ or a construction plane's name. A plane parallel to the sketch ends the extrude on it; a plane at a slant cuts the end along it; a plane the extrusion runs along is refused.",
            "A construction point by name: the extrude ends on the plane through it, parallel to the sketch, and follows it when it moves.",
            "A point of another sketch, by the sketch's id or name and the point's id: the extrude ends on the plane through it, parallel to the sketch, and follows it (and its part) when it moves."
        );
    };
    ($(#[$doc:meta])* $name:ident, $message:literal, $plane:literal, $point:literal, $sketch:literal) => {
        $(#[$doc])*
        #[derive(Clone, Debug, PartialEq)]
        pub struct $name(pub Value);

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                use crate::cmd::{GeoForm, SketchPart};
                use solidcraft_doc::construct::GeoRef;
                let v = Value::deserialize(d)?;
                let fits = params::vec3(&v).is_some()
                    || (v.is_object() || v.is_string())
                        && match crate::cmd::geo_form(&v) {
                            Ok(GeoForm::Plane(plane)) => plane_problem(plane).is_none(),
                            Ok(GeoForm::ConstructPoint(_)) => true,
                            // A sketch by its id or name, as the handler reads it.
                            Ok(GeoForm::Sketch { part: Some(SketchPart::Point(_)), .. }) => crate::cmd::sketch_key(v.get("sketch")).is_some(),
                            Ok(GeoForm::Saved(g)) => {
                                matches!(g, GeoRef::Plane { .. } | GeoRef::ConstructPoint { .. } | GeoRef::SketchPoint { .. } | GeoRef::Origin)
                            }
                            _ => false,
                        };
                if fits { Ok($name(v)) } else { Err(D::Error::custom($message)) }
            }
        }

        impl JsonSchema for $name {
            fn schema_name() -> Cow<'static, str> {
                stringify!($name).into()
            }
            fn inline_schema() -> bool {
                true
            }
            fn json_schema(generator: &mut SchemaGenerator) -> Schema {
                let point = generator.subschema_for::<Point3>();
                let plane = generator.subschema_for::<PlaneParam>();
                json_schema!({
                    "anyOf": [
                        point,
                        {"type": "object", "properties": {"plane": plane}, "required": ["plane"], "description": $plane},
                        {"type": "object", "properties": {"construct_point": {"type": "string"}}, "required": ["construct_point"], "description": $point},
                        {"type": "object", "properties": {"sketch": {"type": ["integer", "string"]}, "point": {"type": "string"}}, "required": ["sketch", "point"], "description": $sketch},
                        {"type": "string", "description": "A plane's name, as {plane: name}."},
                        {"type": "object", "properties": {"type": {"enum": OBJECT_TARGET_SAVED_REFS}}, "required": ["type"], "description": "A target as saved ({\"type\": …}, as timeline.inspect gives it back in `to_ref`): a plane, a construction point, a sketch point or the origin."}
                    ]
                })
            }
        }
    };
}

object_target!(
    /// Extrude's `to`: a point, a plane, a construction point or a sketch point, with the handler's message.
    ToObject,
    "must be a point [x, y, z] on the face, vertex or point to extrude to, a plane ({plane: XY|name}), a construction point ({construct_point: name}) or a sketch point ({sketch, point})"
);
object_target!(
    /// Extrude's `from`: a point, a plane, a construction point or a sketch point, with the handler's message.
    FromObject,
    "must be a point [x, y, z] on the face or point to start from, a plane ({plane: XY|name}), a construction point ({construct_point: name}) or a sketch point ({sketch, point})"
);
object_target!(
    /// Extrude's `to2`: a point, a plane, a construction point or a sketch point, with the handler's message.
    ToObject2,
    "must be a point [x, y, z] on the face, vertex or point the second side extrudes to, a plane ({plane: XY|name}), a construction point ({construct_point: name}) or a sketch point ({sketch, point})",
    "A plane the second side follows when it moves: XY, XZ, YZ or a construction plane's name. A plane parallel to the sketch ends the second side on it; a plane at a slant or one the extrusion runs along is refused.",
    "A construction point by name: the second side ends on the plane through it, parallel to the sketch, and follows it when it moves.",
    "A point of another sketch, by the sketch's id or name and the point's id: the second side ends on the plane through it, parallel to the sketch, and follows it (and its part) when it moves."
);

object_target!(
    /// Hole's `to`: a point, a plane, a construction point or a sketch point, with the handler's message.
    HoleToObject,
    "must be a point [x, y, z] on the face to drill to, a plane ({plane: XY|name}), a construction point ({construct_point: name}) or a sketch point ({sketch, point})",
    "A plane the hole follows when it moves: XY, XZ, YZ or a construction plane's name. The hole is drilled to where its axis meets the plane; a plane the hole runs along is refused.",
    "A construction point by name: the hole is drilled level with it, along its axis, and follows it when it moves.",
    "A point of another sketch, by the sketch's id or name and the point's id: the hole is drilled level with it, along its axis, and follows it when it moves."
);
object_target!(
    /// Revolve's `to` other than a planar face: a point, a plane, a construction point or a sketch
    /// point, with the handler's message.
    RevolveToObject,
    "must be a point [x, y, z] to turn to, a plane ({plane: XY|name}), a construction point ({construct_point: name}), a sketch point ({sketch, point}) or a planar face ({face: [x, y, z]})",
    "A plane, followed when it moves: XY, XZ, YZ or a construction plane's name. A plane through the revolve's axis stops it at the first half of the plane it meets, turning its own way; a plane that does not hold the axis ends the solid in that plane, each point of the profile turning until it meets it.",
    "A construction point by name: the revolve turns to it, and follows it when it moves.",
    "A point of another sketch, by the sketch's id or name and the point's id: the revolve turns to it, and follows it (and its part) when it moves."
);

/// Revolve's `to`: a [`RevolveToObject`], or a planar face of a body (`{face: [x, y, z]}`, as
/// `sketch::face::capture` reads it) whose plane the solid ends in. Kept as given, for the handler.
#[derive(Clone, Debug, PartialEq)]
pub struct RevolveToPoint(pub Value);

impl<'de> Deserialize<'de> for RevolveToPoint {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        if v.get("face").is_some() && params::vec3(&v).is_none() {
            return match crate::cmd::face_pick_form(&v) {
                Ok(_) => Ok(RevolveToPoint(v)),
                Err(why) => Err(D::Error::custom(whole(why))),
            };
        }
        RevolveToObject::deserialize(v).map(|RevolveToObject(v)| RevolveToPoint(v)).map_err(D::Error::custom)
    }
}

impl JsonSchema for RevolveToPoint {
    fn schema_name() -> Cow<'static, str> {
        "RevolveToPoint".into()
    }
    fn inline_schema() -> bool {
        true
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let object = generator.subschema_for::<RevolveToObject>();
        let point = generator.subschema_for::<Point3>();
        let index_max = u64::try_from(usize::MAX).unwrap_or(u64::MAX);
        json_schema!({
            "anyOf": [
                object,
                {
                    "type": "object",
                    "description": "A planar face of a body {\"face\": [x, y, z] in world coordinates, \"body\"?, \"index\"?, \"path\"?, \"fixed\"?}: the solid ends in the face's plane, each point of the profile turning until it meets it, and follows the face as the model changes (\"fixed\": true keeps the plane where the face is now). \"body\" and \"index\" pick the face exactly and go together; \"path\" is the occurrence path of the body's placement, at most 64 ids.",
                    "properties": {
                        "face": point,
                        "fixed": {"type": "boolean"},
                        "body": {"type": "string", "minLength": 1},
                        "index": {"type": "integer", "minimum": 0, "maximum": index_max},
                        "path": {"type": "array", "maxItems": 64, "items": {"type": "integer", "minimum": 1, "maximum": u64::MAX}}
                    },
                    "required": ["face"],
                    "anyOf": [{"required": ["body", "index"]}, {"not": {"anyOf": [{"required": ["body"]}, {"required": ["index"]}]}}]
                }
            ]
        })
    }
}

target_point!(
    /// Emboss's `face`: a [`Point3`], with the handler's message.
    EmbossFacePoint,
    "must be a finite point [x,y,z]"
);

target_point!(
    /// Thread's `from`: a [`Point3`], with the handler's message.
    ThreadFromPoint,
    "must be a point [x, y, z] near the end the thread starts at"
);

/// Extrude's `faces`: 1 to 1024 points on coplanar faces of one body, read as the handler reads
/// them, with its messages.
#[derive(Clone, Debug, PartialEq)]
pub struct FacesParam(pub Vec<Vec3>);

impl<'de> Deserialize<'de> for FacesParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        let faces = v
            .as_array()
            .filter(|faces| !faces.is_empty() && faces.len() <= 1024)
            .ok_or_else(|| D::Error::custom(whole("faces must contain between 1 and 1024 points")))?;
        faces
            .iter()
            .map(params::vec3)
            .collect::<Option<Vec<_>>>()
            .map(FacesParam)
            .ok_or_else(|| D::Error::custom(whole("faces must be points [x,y,z]")))
    }
}

impl JsonSchema for FacesParam {
    fn schema_name() -> Cow<'static, str> {
        "Faces".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let point = generator.subschema_for::<Point3>();
        json_schema!({
            "description": "Points in mm, one on each of the coplanar faces of one body to extrude together.",
            "type": "array", "items": point, "minItems": 1, "maxItems": 1024
        })
    }
}

/// A direction given as an axis, as `features::axis_dir_form` reads it: X, Y or Z (trimmed, any
/// case) or a non-zero `[x, y, z]` (or `{x, y, z}`), with its messages.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AxisDir(pub Vec3);

impl<'de> Deserialize<'de> for AxisDir {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        crate::cmd::axis_dir_form(&Value::deserialize(d)?).map(AxisDir).map_err(|why| D::Error::custom(whole(why)))
    }
}

impl JsonSchema for AxisDir {
    fn schema_name() -> Cow<'static, str> {
        "AxisDir".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let direction = generator.subschema_for::<Direction3>();
        json_schema!({
            "description": "An axis: X, Y or Z (any case), or a direction [x, y, z] that isn't zero.",
            "anyOf": [{"type": "string", "pattern": format!("^[{ws}]*[XYZxyz][{ws}]*$", ws = whitespace_class())}, direction]
        })
    }
}

/// Coil's direction, read as [`AxisDirExpr`] (#21932), or a picked axis, in the same forms as
/// Revolve's axis.
/// References are resolved against the design by the command handler.
#[derive(Clone, Debug, PartialEq)]
pub struct CoilAxis(pub Value);

impl<'de> Deserialize<'de> for CoilAxis {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(d)?;
        if value.get("type").and_then(Value::as_str) == Some("placed_edge") {
            return match geo_problem(&value) {
                Some(why) => Err(D::Error::custom(why)),
                None => Ok(Self(value)),
            };
        }
        match crate::cmd::axis_expr_form(&value) {
            Ok(_) => Ok(Self(value)),
            Err(_)
                if value.as_str().is_some_and(|name| !name.trim().is_empty())
                    || value
                        .as_object()
                        .is_some_and(|object| ["origin", "dir", "curve", "edge", "face", "type"].iter().any(|key| object.contains_key(*key))) =>
            {
                RevolveAxis::deserialize(value).map(|axis| Self(axis.0)).map_err(D::Error::custom)
            }
            Err(why) => Err(D::Error::custom(whole(why))),
        }
    }
}

impl JsonSchema for CoilAxis {
    fn schema_name() -> Cow<'static, str> {
        "CoilAxis".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let direction = generator.subschema_for::<AxisDirExpr>();
        let reference = generator.subschema_for::<RevolveAxis>();
        let point = generator.subschema_for::<Point3>();
        json_schema!({
            "description": "X, Y or Z (any case), a non-zero direction [x, y, z] of numbers or unitless expressions, a named or picked axis in the same forms as Revolve, a flat end face (`{face: [x, y, z]}`: the coil starts at its centre and grows along its outward normal), or an edge on a specific occurrence. Use the tagged sketch_axis form for the profile sketch's x or y axis. A placed edge names the definition body and persistent edge and records the pick point in the body's frame.",
            "anyOf": [{
                "type": "object",
                "properties": {
                    "type": {"enum": ["placed_edge"]},
                    "body": {"type": "string"},
                    "path": {"type": "array", "maxItems": solidcraft_doc::MAX_PLACEMENT_DEPTH + 1, "items": {"type": "integer", "minimum": 1}},
                    "author_path": {"type": "array", "maxItems": solidcraft_doc::MAX_PLACEMENT_DEPTH + 1, "items": {"type": "integer", "minimum": 1}},
                    "at": point,
                    "name": {"type": "string"}
                },
                "required": ["type", "body", "path", "at", "name"]
            }, {
                "not": {"type": "object", "required": ["type"], "properties": {"type": {"enum": ["placed_edge"]}}},
                "anyOf": [direction, {
                    "allOf": [reference, {"anyOf": [
                        {"type": "string", "minLength": 1, "pattern": not_blank_pattern()},
                        {"type": "object"}
                    ]}]
                }]
            }]
        })
    }
}

/// A camera, as the view commands read it (`cmd::view_navigation::camera_form`): the render
/// `Camera`, with finite fields, a positive distance and a field of view in [0, π), and the
/// handlers' message, "invalid camera", for anything else (#10898).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraParam(pub solidcraft_viewport::Camera);

impl<'de> Deserialize<'de> for CameraParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        crate::cmd::camera_form(&Value::deserialize(d)?).map(CameraParam).ok_or_else(|| D::Error::custom(whole("invalid camera")))
    }
}

impl JsonSchema for CameraParam {
    fn schema_name() -> Cow<'static, str> {
        "Camera".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "A camera orbiting a target point, as the view commands give it back. Angles are in radians, about the design frame in `frame` when there is one, else about the up axis.",
            "type": "object",
            "properties": {
                "target": {"description": "The point the camera looks at, in mm: [x, y, z].", "type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3},
                "yaw": {"description": "Turn about the up axis; 0 looks along +Y, from the front.", "type": "number"},
                "pitch": {"description": "Elevation above the ground plane, from -π/2 (looking up) to π/2 (looking down).", "type": "number"},
                "roll": {"description": "Turn about the viewing direction; 0 keeps the up axis upright. Default: 0.", "type": "number", "default": 0.0},
                "distance": {"description": "From the target to the eye, in mm.", "type": "number", "exclusiveMinimum": 0},
                "fov": {"description": "Vertical field of view; 0 is orthographic. Default: 0.", "type": "number", "minimum": 0, "exclusiveMaximum": std::f64::consts::PI, "default": 0.0},
                "up": {"description": "The world's up axis. Default: z.", "enum": ["z", "y"], "default": "z"},
                "frame": {"description": "The design's own frame the angles are in (#6455): {front, top}, two principal world axes at right angles, or null for none (the up axis). Every camera the view commands and `ui.camera` give back has it, null for none. Given to a command that takes this camera: omitted or null is the up axis, and a frame that is not two principal axes at right angles reads as none.", "type": ["object", "null"]}
            },
            "required": ["target", "yaw", "pitch", "distance"]
        })
    }
}

/// A sketch point in mm: `[x, y]` or `{x, y}` of finite numbers (read by `params::vec2`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point2(pub Vec2);

impl<'de> Deserialize<'de> for Point2 {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        params::vec2(&Value::deserialize(d)?).map(Point2).ok_or_else(|| D::Error::custom("must be a point [x, y] of numbers"))
    }
}

impl JsonSchema for Point2 {
    fn schema_name() -> Cow<'static, str> {
        "Point2".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        let c = coordinate();
        json_schema!({
            "description": "A sketch point in mm: [x, y] or {\"x\", \"y\"}.",
            "anyOf": [
                {"type": "array", "items": c, "minItems": 2, "maxItems": 2},
                {"type": "object", "properties": {"x": c, "y": c}, "required": ["x", "y"]}
            ]
        })
    }
}

/// A direction in a sketch: `[x, y]` or `{x, y}` of finite numbers (read by
/// `params::direction2`). Only which way it points counts, so it has no unit. Whether it may be
/// zero is the handler's check.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Direction2(pub Vec2);

impl<'de> Deserialize<'de> for Direction2 {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        params::direction2(&Value::deserialize(d)?).map(Direction2).ok_or_else(|| D::Error::custom("must be a direction [x, y] of numbers"))
    }
}

impl JsonSchema for Direction2 {
    fn schema_name() -> Cow<'static, str> {
        "Direction2".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        let c = coordinate();
        json_schema!({
            "description": "A direction in the sketch: [x, y] or {\"x\", \"y\"}. Only which way it points counts, so it has no unit.",
            "anyOf": [
                {"type": "array", "items": c, "minItems": 2, "maxItems": 2},
                {"type": "object", "properties": {"x": c, "y": c}, "required": ["x", "y"]}
            ]
        })
    }
}

/// A move in a sketch, in mm: `[dx, dy]` or `{x, y}` of finite numbers (read by
/// `params::move2`), how far along each sketch axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Move2(pub Vec2);

impl<'de> Deserialize<'de> for Move2 {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        params::move2(&Value::deserialize(d)?).map(Move2).ok_or_else(|| D::Error::custom("must be a move [x, y] of numbers"))
    }
}

impl JsonSchema for Move2 {
    fn schema_name() -> Cow<'static, str> {
        "Move2".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        let c = coordinate();
        json_schema!({
            "description": "A move in the sketch, in mm, how far along its X and Y: [x, y] or {\"x\", \"y\"}.",
            "anyOf": [
                {"type": "array", "items": c, "minItems": 2, "maxItems": 2},
                {"type": "object", "properties": {"x": c, "y": c}, "required": ["x", "y"]}
            ]
        })
    }
}

/// A cylinder's, a cone's or a coil's axis (#18822, #21932), as `features::axis_expr_form` reads it: X, Y or Z (any case), a
/// non-zero `[x, y, z]` of numbers, or `[x, y, z]` (or `{x, y, z}`) whose components are
/// numbers or unitless expressions. Whether the expressions evaluate, and to a direction that
/// isn't zero, is checked by the handler, which has the design.
#[derive(Clone, Debug, PartialEq)]
pub struct AxisDirExpr(pub [Expr; 3]);

impl<'de> Deserialize<'de> for AxisDirExpr {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        crate::cmd::axis_expr_form(&Value::deserialize(d)?).map(AxisDirExpr).map_err(|why| D::Error::custom(whole(why)))
    }
}

impl JsonSchema for AxisDirExpr {
    fn schema_name() -> Cow<'static, str> {
        "AxisDirExpr".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        // A number of any size gives a direction; an expression is a `NumberExpr`.
        let c = json_schema!({"anyOf": [{"type": "number"}, generator.subschema_for::<NumberExpr>()]});
        json_schema!({
            "description": "An axis: X, Y or Z (any case), or a direction [x, y, z] that isn't zero, each a number or an expression with no unit such as \"-sin(t)\" (a parameter added as a plain number is a length: \"n / 1 mm\").",
            "anyOf": [
                {"type": "string", "pattern": format!("^[{ws}]*[XYZxyz][{ws}]*$", ws = whitespace_class())},
                {"type": "array", "items": c, "minItems": 3, "maxItems": 3},
                {"type": "object", "properties": {"x": c, "y": c, "z": c}, "required": ["x", "y", "z"]}
            ]
        })
    }
}

/// A placement point: `[x, y, z]` or `{x, y, z}`, each a number (mm) or a length expression,
/// as `features::point_param` reads it. Whether the expressions evaluate is checked by the
/// handler, which has the design.
#[derive(Clone, Debug, PartialEq)]
pub struct PointExpr3(pub [Expr; 3]);

impl<'de> Deserialize<'de> for PointExpr3 {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        let coords: Option<Vec<&Value>> = match &v {
            Value::Array(a) if a.len() == 3 => Some(a.iter().collect()),
            Value::Object(o) => ["x", "y", "z"].iter().map(|k| o.get(*k)).collect(),
            _ => None,
        };
        coords
            .and_then(|c| c.into_iter().map(|c| params::expr(&wrap(c.clone()), "v")).collect::<Option<Vec<Expr>>>())
            .and_then(|c| <[Expr; 3]>::try_from(c).ok())
            .map(PointExpr3)
            .ok_or_else(|| D::Error::custom("must be a point [x, y, z] of numbers or length expressions"))
    }
}

impl JsonSchema for PointExpr3 {
    fn schema_name() -> Cow<'static, str> {
        "PointExpr3".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let c = generator.subschema_for::<LengthExpr>();
        json_schema!({
            "description": "A point: [x, y, z] or {\"x\", \"y\", \"z\"}, each a number in mm or a length expression.",
            "anyOf": [
                {"type": "array", "items": c, "minItems": 3, "maxItems": 3},
                {"type": "object", "properties": {"x": c, "y": c, "z": c}, "required": ["x", "y", "z"]}
            ]
        })
    }
}

/// A point of a sketch's own plane: `[x, y]` or `{"x", "y"}`, each a number or a length
/// expression, as `cell_grid::cell_origin` reads it. Whether the expressions evaluate is checked
/// by the handler, which has the design.
#[derive(Clone, Debug, PartialEq)]
pub struct PointExpr2(pub [Expr; 2]);

impl<'de> Deserialize<'de> for PointExpr2 {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        let coords: Option<Vec<&Value>> = match &v {
            Value::Array(a) if a.len() == 2 => Some(a.iter().collect()),
            Value::Object(o) => ["x", "y"].iter().map(|k| o.get(*k)).collect(),
            _ => None,
        };
        coords
            .and_then(|c| c.into_iter().map(|c| params::expr(&wrap(c.clone()), "v")).collect::<Option<Vec<Expr>>>())
            .and_then(|c| <[Expr; 2]>::try_from(c).ok())
            .map(PointExpr2)
            .ok_or_else(|| D::Error::custom("must be a point [x, y] of numbers or length expressions"))
    }
}

impl JsonSchema for PointExpr2 {
    fn schema_name() -> Cow<'static, str> {
        "PointExpr2".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let c = generator.subschema_for::<LengthExpr>();
        json_schema!({
            "description": "A point of a sketch: [x, y] or {\"x\", \"y\"}, each a number in mm or a length expression.",
            "anyOf": [
                {"type": "array", "items": c, "minItems": 2, "maxItems": 2},
                {"type": "object", "properties": {"x": c, "y": c}, "required": ["x", "y"]}
            ]
        })
    }
}

/// A feature referred to by its id (a number) or its name (a string).
#[derive(Clone, Debug, PartialEq)]
pub struct IdOrName(pub String);

impl<'de> Deserialize<'de> for IdOrName {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::Number(n) => Ok(IdOrName(n.to_string())),
            Value::String(s) => Ok(IdOrName(s)),
            _ => Err(D::Error::custom("must be an id or name")),
        }
    }
}

impl JsonSchema for IdOrName {
    fn schema_name() -> Cow<'static, str> {
        "IdOrName".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "A feature's id (a number) or its name.", "type": ["number", "string"]})
    }
}

/// One name or a list of names, at most 10 000.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StringList(pub Vec<String>);

impl<'de> Deserialize<'de> for StringList {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let fail = || D::Error::custom("must be a name or a list of names");
        match Value::deserialize(d)? {
            Value::String(s) => Ok(StringList(vec![s])),
            Value::Array(a) if a.len() > 10_000 => Err(D::Error::custom("must have at most 10000 items")),
            Value::Array(a) => a
                .into_iter()
                .map(|v| if let Value::String(s) = v { Some(s) } else { None })
                .collect::<Option<Vec<_>>>()
                .map(StringList)
                .ok_or_else(fail),
            _ => Err(fail()),
        }
    }
}

impl JsonSchema for StringList {
    fn schema_name() -> Cow<'static, str> {
        "StringList".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "A name, or a list of names.",
            "anyOf": [{"type": "string"}, {"type": "array", "items": {"type": "string"}, "maxItems": 10000}]
        })
    }
}

/// One upstream feature reference (id or name) or a list of them, at most 10 000.
/// `MIN_ONE` requires at least one entry when the key is given.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FeatureRefList<const MIN_ONE: bool = false>(pub Vec<Value>);

impl<'de, const MIN_ONE: bool> Deserialize<'de> for FeatureRefList<MIN_ONE> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let is_ref = |v: &Value| v.as_u64().is_some() || v.is_string();
        let fail = || D::Error::custom("must be a feature id/name or a list of feature ids or names");
        match Value::deserialize(d)? {
            v if is_ref(&v) => Ok(FeatureRefList(vec![v])),
            Value::Array(a) if a.len() > 10_000 => Err(D::Error::custom("must have at most 10000 items")),
            Value::Array(a) if MIN_ONE && a.is_empty() => Err(D::Error::custom("must list at least one feature")),
            Value::Array(a) if a.iter().all(is_ref) => Ok(FeatureRefList(a)),
            _ => Err(fail()),
        }
    }
}

impl<const MIN_ONE: bool> JsonSchema for FeatureRefList<MIN_ONE> {
    fn schema_name() -> Cow<'static, str> {
        if MIN_ONE { "FeatureRefListNonEmpty" } else { "FeatureRefList" }.into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        let item = json!({"description": "A feature by id (a whole number) or by name.", "type": ["integer", "string"], "minimum": 0});
        json_schema!({
            "description": "Upstream feature(s), by id or name, whose live created bodies are dynamically selected.",
            "anyOf": [
                item,
                {"type": "array", "items": item, "minItems": usize::from(MIN_ONE), "maxItems": 10000}
            ]
        })
    }
}

/// A sweep's path (#16168): curve ids of the path's sketch, or `{"sketch", "curve"}` entries for
/// curves of other sketches. Accepted exactly when the handler reads it; kept as the raw values.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PathList(pub Vec<Value>);

impl<'de> Deserialize<'de> for PathList {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let fail = || D::Error::custom("must be a curve id or a list of path entries");
        let entries = match Value::deserialize(d)? {
            Value::String(s) => vec![Value::String(s)],
            Value::Array(a) if a.len() > 1000 => return Err(D::Error::custom("must have at most 1000 items")),
            Value::Array(a) => a,
            _ => return Err(fail()),
        };
        for v in &entries {
            match v {
                Value::String(_) => {}
                Value::Object(o) => {
                    if !o.get("curve").is_some_and(Value::is_string) {
                        return Err(D::Error::custom("each path entry must be a curve id or {\"sketch\", \"curve\"}"));
                    }
                    if crate::cmd::sketch_key(o.get("sketch")).is_none() {
                        return Err(D::Error::custom("a path entry's `sketch` must be a sketch id or name"));
                    }
                }
                _ => return Err(D::Error::custom("each path entry must be a curve id or {\"sketch\", \"curve\"}")),
            }
        }
        Ok(PathList(entries))
    }
}

impl JsonSchema for PathList {
    fn schema_name() -> Cow<'static, str> {
        "PathList".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        let entry = json!({"anyOf": [
            {"type": "string"},
            {"type": "object", "required": ["sketch", "curve"], "properties": {
                "sketch": {"description": "The sketch the curve is in.", "type": ["number", "string"]},
                "curve": {"type": "string"}
            }}
        ]});
        json_schema!({
            "description": "A curve id of the path's sketch, or a list of path entries; an entry is a curve id or {\"sketch\": <sketch>, \"curve\": <id>} for a curve of another sketch.",
            "anyOf": [{"type": "string"}, {"type": "array", "items": entry, "maxItems": 1000}]
        })
    }
}

/// The spellings `Operation::parse` accepts, canonical ones first (it also ignores case, spaces,
/// '_' and '-', which an enum can't say).
const OPERATIONS: &[&str] = &[
    "new",
    "join",
    "cut",
    "intersect",
    "new_body",
    "newbody",
    "new_component",
    "newcomponent",
    "union",
    "add",
    "subtract",
    "difference",
    "intersection",
];

/// A string `ok` accepts. A string it refuses gets `unknown(s)` (the handler's own message,
/// marked [`whole`]); anything else, which the handlers ignore, "must be one of `expected`".
fn string_matching<'de, D: Deserializer<'de>>(
    d: D,
    ok: impl Fn(&str) -> bool,
    expected: &str,
    unknown: impl Fn(&str) -> String,
) -> Result<String, D::Error> {
    match Value::deserialize(d)? {
        Value::String(s) if ok(&s) => Ok(s),
        Value::String(s) => Err(D::Error::custom(unknown(&s))),
        _ => Err(D::Error::custom(format!("must be one of {expected}"))),
    }
}

/// `features::operation`'s message for an operation it doesn't know.
fn unknown_operation(s: &str) -> String {
    whole(format!("unknown operation `{s}` (new, join, cut, intersect)"))
}

fn enum_schema(values: &[&str], description: &str) -> Schema {
    json_schema!({"description": description, "type": "string", "enum": values})
}

/// A keyword a handler reads with `str_` and lowercases, refusing any other word with `unknown
/// <what> `<word>` (<expected>)`; the lowercased word is kept for the handler.
macro_rules! keyword_param {
    ($(#[$doc:meta])* $name:ident, $what:literal, $values:expr, $expected:literal, $description:literal) => {
        $(#[$doc])*
        #[derive(Clone, Debug, PartialEq)]
        pub struct $name(pub String);

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let ok = |s: &str| $values.contains(&s.to_ascii_lowercase().as_str());
                let unknown = |s: &str| whole(format!(concat!("unknown ", $what, " `{}` (", $expected, ")"), s.to_ascii_lowercase()));
                string_matching(d, ok, $expected, unknown).map(|s| $name(s.to_ascii_lowercase()))
            }
        }

        impl JsonSchema for $name {
            fn schema_name() -> Cow<'static, str> {
                stringify!($name).into()
            }
            fn json_schema(_: &mut SchemaGenerator) -> Schema {
                enum_schema($values, $description)
            }
        }
    };
}

keyword_param!(
    /// `solid.rib`'s and `solid.web`'s `direction`.
    RibDirectionParam,
    "direction",
    &["in_plane", "plane", "normal", "custom"],
    "in_plane, normal or custom",
    "Which way the wall grows: in_plane (the default; plane is an alias), normal to the sketch, or custom along the given growth vector or reference. Matching ignores case."
);
keyword_param!(
    /// `solid.rib`'s and `solid.web`'s `thickness_side`.
    RibThicknessSideParam,
    "thickness side",
    &["center", "centre", "centered", "centred", "symmetric", "side1", "side_1", "one_side", "side2", "side_2", "other_side"],
    "center, side1 or side2",
    "Which side of the sketch curve (with direction: normal) or sketch plane (with direction: in_plane) the wall places its thickness on: center (the default; centre, centered, centred, symmetric), side1 (side_1, one_side: whole thickness on side 1), or side2 (side_2, other_side: whole thickness on side 2). Matching ignores case."
);

keyword_param!(
    /// Operation for a rib or web.
    RibOperationParam,
    "operation",
    &["join", "new"],
    "join or new",
    "Join the walls to the part (join, the default) or keep the fitted walls separate (new)."
);
keyword_param!(
    /// `solid.coil`'s `section`.
    CoilSectionParam,
    "section",
    &["circular", "circle", "square", "triangle", "triangular"],
    "circular, square or triangle",
    "The shape swept along the helix: circular (the default; circle is an alias), square, or triangle (triangular is an alias): an equilateral triangle pointing at the axis, for a thread-like groove or thread. Any case."
);
keyword_param!(
    /// `solid.coil`'s `section_position`.
    CoilSectionPositionParam,
    "section position",
    &["inside", "center", "on", "on_center", "outside"],
    "inside, center or outside",
    "Where the section sits against the coil's diameter: center (the default; on and on_center are aliases) on it, inside it or outside it. Any case."
);
keyword_param!(
    /// `solid.coil`'s `end_cut`.
    CoilEndCutParam,
    "end cut",
    &["axial", "square"],
    "axial or square",
    "Where the wire ends: axial (the default), in a plane through the coil's axis, or square, across the wire. Any case."
);
keyword_param!(
    /// `solid.coil`'s `height_measure`.
    CoilHeightMeasureParam,
    "height measure",
    &["center_line", "centre_line", "overall"],
    "center_line or overall",
    "What `height` measures: center_line (the default; centre_line is an alias), the helix's own height from the section's centre at one end to the other, or overall, end to end, from where the wire starts along the axis to where it stops. Any case."
);
keyword_param!(
    /// `solid.emboss`'s `mode`.
    EmbossModeParam,
    "mode",
    &["emboss", "deboss"],
    "emboss or deboss",
    "Whether the profiles are raised from the face (emboss, the default) or sunk into it (deboss). Any case."
);
keyword_param!(
    /// `solid.dome`'s `shape`.
    DomeShapeParam,
    "shape",
    &["elliptical", "spherical"],
    "elliptical or spherical",
    "The dome's meridian: elliptical (a quarter ellipse, the default; on a circle, a half ellipsoid of revolution) or spherical (the sphere through the rim and the apex, on a circle). Any case."
);
keyword_param!(
    /// `surface.ruled`'s `mode`.
    RuledModeParam,
    "mode",
    &["normal", "tangent", "angle", "direction"],
    "normal, tangent, angle or direction",
    "Which way the rulings run from each edge: normal (the default: along the normal of the face beside the edge), tangent (continuing that face), angle (`angle` from `direction`, else from the face's normal, turned away from the face) or direction (along `direction`). Matching ignores case."
);
keyword_param!(
    /// `surface.ruled`'s `corners`.
    RuledCornersParam,
    "corners",
    &["mitre", "miter", "round"],
    "mitre or round",
    "How the strip turns the chain's sharp corners: mitre (the default; miter is an alias) or round. Inside corners are always cut back. Matching ignores case."
);
keyword_param!(
    /// `solid.fillet`'s `type`.
    FilletTypeParam,
    "fillet type",
    &["constant", "rolling_ball", "chord", "chord_length", "curvature", "g2", "variable", "spline", "two_distance", "full_round"],
    "constant, chord, two_distance, full_round, variable, spline or curvature",
    "The round's section: constant (the default; rolling_ball is an alias), chord (`radius` is the width across; alias chord_length), curvature (alias g2: matches the curvature of both faces, including along a closed spline edge or between lofted spline faces, `radius` sets the equivalent circular setback), full_round (three planes, automatic radius), variable (`radius` at the end nearest `start`, `radius2` at the other), two_distance (a tangent conic between `distance` and `distance2`), or spline (the radius a clamped B-spline from `start`: `radius`, then `radii`, over `knots`). Matching ignores case."
);
keyword_param!(
    /// `solid.fillet`'s `fit`.
    FilletFitParam,
    "fit",
    &["exact", "reduce", "taper", "keep_edge"],
    "exact, reduce or taper",
    "What a radius too large for the geometry around the edges does: exact (the default) refuses it naming the largest that fits, reduce reduces it where it doesn't fit, taper follows the room along straight edges between planar faces; keep_edge is kept for older scripts and is the same as exact. reduce and taper take type: constant. Matching ignores case."
);
keyword_param!(
    /// `solid.fillet`'s `corner`.
    FilletCornerParam,
    "corner",
    &["rolling", "g2"],
    "rolling or g2",
    "What fills a corner where three rounded edges meet: rolling (the default), the rolling ball's sphere, or g2, a set-back patch meeting the rounds to the second order (type: constant, fit: exact only). Matching ignores case."
);
keyword_param!(
    /// `solid.chamfer`'s `corner`.
    ChamferCornerParam,
    "corner",
    &["mitre", "miter", "chamfer"],
    "mitre or chamfer",
    "How the chamfers close a corner where every edge meeting it is chamfered, such as a box corner with its three edges picked: mitre (the default; miter is an alias) runs the chamfer faces on until they meet in a point; chamfer cuts the corner itself off with a flat face through the points where the chamfers' edges cross (a triangle where three chamfers meet). Equal-distance chamfers only: not with `distance2` or `angle`. Matching ignores case."
);
keyword_param!(
    /// `solid.chamfer`'s `overflow`.
    ChamferOverflowParam,
    "overflow",
    &["keep_edges", "roll_past"],
    "keep_edges or roll_past",
    "What a chamfer bigger than a face beside its edge does at that face's far edge: roll_past (the default) cuts on past the edge at the same angle, also into the floor beside a low step; keep_edges runs the chamfer from its distance on the wider face to that far edge, so the edge and the face beyond it stay where they are and the chamfer is flatter or steeper than an equal one. Applies to one straight edge chamfered by equal distances; other chamfers cut past. The edge is kept only at the foot of a step: where the narrow face ends at an outside edge, such as the bottom of a plate, where both faces beside the edge are narrower than the chamfer, or where something stands on the step or is cut into it across the line the chamfer starts on, it cuts past with a warning. Matching ignores case."
);
keyword_param!(
    /// `solid.fillet`'s `overflow`.
    FilletOverflowParam,
    "overflow",
    &["keep_edges", "roll_past"],
    "keep_edges or roll_past",
    "What a round bigger than a face beside its edge does at that face's far edge: keep_edges (the default for a new fillet) ends the round on that edge, so the edge and the face beyond it stay where they are; roll_past rolls the round past the edge on the face continued and swallows it, as fillets were built before the option (and as a fillet in a design saved without it rebuilds). Applies to a lone constant round; other fillets roll past. Matching ignores case."
);
keyword_param!(
    /// `solid.fillet`'s `turn`.
    FilletTurnParam,
    "turn",
    &["auto", "mitre", "swept"],
    "auto, mitre or swept",
    "How two rounds turn where they meet at a sharp side edge on a face they share (the rounds along a boss's base at its upright edges, a tray's rim at its inside corners): auto (the default) mitres them, and sweeps a turn only where the mitre does not build; mitre runs them on to meet in a mitre; swept rounds the turn where it can, ending the rounds at the side edge and filling the corner with their section revolved about it, a torus, and mitres every turn it cannot sweep (unequal or variable rounds, a curved or tangent side edge, a side edge the ball cannot pass: a box's outside corner edge), so it is never refused where the mitre builds. With edge_radii, auto and mitre build the mitre. Matching ignores case."
);
keyword_param!(
    /// `plastic.lip`'s `type`.
    LipTypeParam,
    "type",
    &["lip", "groove"],
    "lip or groove",
    "What the feature makes along the rim: lip (the default), a raised band, or groove, a band cut into the rim for another part's lip. Matching ignores case."
);
keyword_param!(
    /// `plastic.lip`'s `side`.
    LipSideParam,
    "side",
    &["inside", "outside"],
    "inside or outside",
    "Which edge of the rim face the band runs along: inside (the default) or outside. Matching ignores case."
);
keyword_param!(
    /// `solid.dogbone`'s `style`.
    DogboneStyleParam,
    "style",
    &["normal", "minimal", "t_bone", "tbone"],
    "normal, minimal or t_bone",
    "Where each relief sits in its corner: normal (the default), on the corner's bisector, the circle through the sharp corner; minimal, on the bisector, stopping `gap` short of the sharp corner; or t_bone (alias tbone), centred on one wall's line, the longer or the shorter one (`side`), the circle through the corner: at a square corner it bites that wall only, at a sharper corner it also bites the other wall. Matching ignores case."
);
keyword_param!(
    /// `solid.tab_slot`'s `relief`.
    TabSlotReliefParam,
    "relief",
    &["none", "dogbone", "tbone", "t_bone"],
    "none, dogbone or tbone",
    "The router relief cut at the joint's inside corners, so a router bit's round leaves room for the square tab: none (the default), a laser joint as before; dogbone, a round across each corner (Dogbone's normal style); or tbone (alias t_bone), a round into one wall of each corner (`relief_side`). Needs `bit_diameter`. Matching ignores case."
);
keyword_param!(
    /// `solid.dogbone`'s `side`.
    DogboneSideParam,
    "side",
    &["longer", "long", "shorter", "short"],
    "longer or shorter",
    "T-bone style only: which wall at each corner a relief bites, longer (the default; alias long) or shorter (alias short). Matching ignores case."
);

/// How a feature combines with existing bodies, as `features::operation` reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct OperationParam(pub Operation);

impl<'de> Deserialize<'de> for OperationParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = string_matching(d, |s| Operation::parse(s).is_some(), "new, join, cut or intersect", unknown_operation)?;
        Operation::parse(&s).map(OperationParam).ok_or_else(|| D::Error::custom("must be one of new, join, cut or intersect"))
    }
}

impl JsonSchema for OperationParam {
    fn schema_name() -> Cow<'static, str> {
        "Operation".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        enum_schema(
            OPERATIONS,
            "How the feature combines with existing bodies: new, join, cut or intersect. The others are aliases. Matching ignores case, spaces, '_' and '-'.",
        )
    }
}

/// What a join makes of pieces that share no face, as `Touching::parse` reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct TouchingParam(pub Touching);

/// The feature commands' message for a `touching` they don't know.
const TOUCHING_MESSAGE: &str = "`touching` must be separate or one_body";

impl<'de> Deserialize<'de> for TouchingParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::String(s) => Touching::parse(&s).map(TouchingParam).ok_or_else(|| D::Error::custom(whole(TOUCHING_MESSAGE))),
            _ => Err(D::Error::custom(whole(TOUCHING_MESSAGE))),
        }
    }
}

impl JsonSchema for TouchingParam {
    fn schema_name() -> Cow<'static, str> {
        "Touching".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        enum_schema(
            &["separate", "one_body"],
            "What a join makes of pieces that share no face: separate (the default) makes each piece that touches another only along an edge or at a point a body of its own and keeps pieces that touch nothing in one body; one_body keeps every piece in one body.",
        )
    }
}

/// Combine's `offset_faces`: 1 to 1000 faces of the tools, each as [`FaceRef`] reads it (a point
/// on the face or its name), as the handler's `face::face_ref` reads them.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolFacesParam(pub Vec<FaceRef>);

/// Combine's message for an `offset_faces` that isn't a list of 1 to 1000 faces.
const TOOL_FACES_MESSAGE: &str = "`offset_faces` must list 1…1000 points on tool faces";

impl<'de> Deserialize<'de> for ToolFacesParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        let faces = v.as_array().filter(|a| !a.is_empty() && a.len() <= 1000).ok_or_else(|| D::Error::custom(whole(TOOL_FACES_MESSAGE)))?;
        faces.iter().map(|f| FaceRef::deserialize(f).map_err(D::Error::custom)).collect::<Result<Vec<_>, _>>().map(ToolFacesParam)
    }
}

impl JsonSchema for ToolFacesParam {
    fn schema_name() -> Cow<'static, str> {
        "ToolFaces".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let face = generator.subschema_for::<FaceRef>();
        json_schema!({
            "description": "The tool faces that move, one entry on each: a point on the face or its name.",
            "type": "array", "items": face, "minItems": 1, "maxItems": 1000
        })
    }
}

/// What a grown tool's convex edges become, as `OffsetEdges::parse` reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct OffsetEdgesParam(pub OffsetEdges);

/// Combine's message for an `offset_edges` it doesn't know.
const OFFSET_EDGES_MESSAGE: &str = "`offset_edges` must be sharp or round";

impl<'de> Deserialize<'de> for OffsetEdgesParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::String(s) => OffsetEdges::parse(&s).map(OffsetEdgesParam).ok_or_else(|| D::Error::custom(whole(OFFSET_EDGES_MESSAGE))),
            _ => Err(D::Error::custom(whole(OFFSET_EDGES_MESSAGE))),
        }
    }
}

impl JsonSchema for OffsetEdgesParam {
    fn schema_name() -> Cow<'static, str> {
        "OffsetEdges".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        enum_schema(
            &["sharp", "round"],
            "What a grown tool's convex edges become: sharp (the default) extends the grown faces until they meet; round rounds each convex edge with the offset as its radius.",
        )
    }
}

/// Extrude's operation: the above or `auto` (matched with `eq_ignore_ascii_case`, as the
/// handler does).
#[derive(Clone, Debug, PartialEq)]
pub struct ExtrudeOperation(pub String);

impl<'de> Deserialize<'de> for ExtrudeOperation {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let ok = |s: &str| s.eq_ignore_ascii_case("auto") || Operation::parse(s).is_some();
        string_matching(d, ok, "new, join, cut, intersect or auto", unknown_operation).map(ExtrudeOperation)
    }
}

impl JsonSchema for ExtrudeOperation {
    fn schema_name() -> Cow<'static, str> {
        "ExtrudeOperation".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        let mut values = vec!["auto"];
        values.extend_from_slice(OPERATIONS);
        enum_schema(
            &values,
            "How the extrusion combines with existing bodies: auto (cut into a body, otherwise join; new in an empty component), new, join, cut or intersect. The others are aliases. Matching ignores case, spaces, '_' and '-' (only case for auto).",
        )
    }
}

/// What Combine's tools do to its target, as `features::combine` reads `operation`: a spelling
/// of join, cut or intersect that `Operation::parse` accepts. A spelling of new, or any other
/// word, gets the handler's message.
#[derive(Clone, Debug, PartialEq)]
pub struct CombineOperation(pub Operation);

/// The handler's message for an operation Combine doesn't take.
const COMBINE_OPERATION_MESSAGE: &str = "operation must be join, cut or intersect";

/// Combine's operation for `s`: `Operation::parse`'s, but not new.
fn combine_operation(s: &str) -> Option<Operation> {
    Operation::parse(s).filter(|o| *o != Operation::NewBody)
}

impl<'de> Deserialize<'de> for CombineOperation {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let ok = |s: &str| combine_operation(s).is_some();
        let s = string_matching(d, ok, "join, cut or intersect", |_| whole(COMBINE_OPERATION_MESSAGE))?;
        combine_operation(&s).map(CombineOperation).ok_or_else(|| D::Error::custom(whole(COMBINE_OPERATION_MESSAGE)))
    }
}

impl JsonSchema for CombineOperation {
    fn schema_name() -> Cow<'static, str> {
        "CombineOperation".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        let values: Vec<&str> = OPERATIONS.iter().copied().filter(|s| combine_operation(s).is_some()).collect();
        enum_schema(
            &values,
            "What the tools do to the target: join (the default), cut or intersect. The others are aliases. Matching ignores case, spaces, '_' and '-'.",
        )
    }
}

const DIRECTIONS: &[&str] = &["positive", "negative", "symmetric", "one_side", "reverse", "flip"];

/// Extrude's direction, as `extent_param` reads it (lowercased, not trimmed).
#[derive(Clone, Debug, PartialEq)]
pub struct DirectionParam(pub String);

impl<'de> Deserialize<'de> for DirectionParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let ok = |s: &str| DIRECTIONS.contains(&s.to_ascii_lowercase().as_str());
        // The handler names the direction lowercased.
        let unknown = |s: &str| whole(format!("unknown direction `{}`", s.to_ascii_lowercase()));
        string_matching(d, ok, "positive, negative or symmetric", unknown).map(DirectionParam)
    }
}

impl JsonSchema for DirectionParam {
    fn schema_name() -> Cow<'static, str> {
        "Direction".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        enum_schema(
            DIRECTIONS,
            "Which way to extrude: positive (the default), negative, or symmetric (the distance is the total thickness, split evenly around the start plane). one_side is an alias of positive; reverse and flip of negative. Matching ignores case.",
        )
    }
}

/// The `extent` keyword: `through_all` or `to_next` (ignoring case).
#[derive(Clone, Debug, PartialEq)]
pub enum ExtentKeyword {
    /// The same as `through_all: true`.
    ThroughAll,
    /// The same as `to_next: true`.
    ToNext,
}

impl<'de> Deserialize<'de> for ExtentKeyword {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::String(s) if s.eq_ignore_ascii_case("through_all") => Ok(ExtentKeyword::ThroughAll),
            Value::String(s) if s.eq_ignore_ascii_case("to_next") => Ok(ExtentKeyword::ToNext),
            // The same hint as `extent_param`, so every route answers alike (#31759).
            _ => Err(D::Error::custom("must be through_all or to_next; give the distance and taper at the top level (`distance`, `taper`)")),
        }
    }
}

impl JsonSchema for ExtentKeyword {
    fn schema_name() -> Cow<'static, str> {
        "ExtentKeyword".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        enum_schema(&["through_all", "to_next"], "\"through_all\" (any case) is the same as through_all: true, \"to_next\" as to_next: true.")
    }
}

/// Extrude's distance convention, as `extent_param` reads it (serde, case-sensitive).
#[derive(Clone, Debug, PartialEq)]
pub struct ConventionParam(pub solidcraft_doc::ExtrudeConvention);

impl<'de> Deserialize<'de> for ConventionParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        serde_json::from_value(Value::deserialize(d)?).map(ConventionParam).map_err(|_| D::Error::custom("must be total_distance or legacy_per_side"))
    }
}

impl JsonSchema for ConventionParam {
    fn schema_name() -> Cow<'static, str> {
        "ExtrudeConvention".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        enum_schema(
            &["total_distance", "legacy_per_side"],
            "total_distance (the default): a symmetric distance is the total thickness. legacy_per_side keeps older designs' per-side meaning.",
        )
    }
}

/// How a taper closes a sharp corner, as `extent_param` reads it (serde, case-sensitive).
#[derive(Clone, Debug, PartialEq)]
pub struct DraftCornerParam(pub solidcraft_kernel::DraftCorner);

impl<'de> Deserialize<'de> for DraftCornerParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        serde_json::from_value(Value::deserialize(d)?)
            .map(DraftCornerParam)
            .map_err(|_| D::Error::custom("must be preserve_curvature, tangent or round"))
    }
}

impl JsonSchema for DraftCornerParam {
    fn schema_name() -> Cow<'static, str> {
        "DraftCorner".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        enum_schema(
            &["preserve_curvature", "tangent", "round"],
            "How a taper closes the gap its offset opens at a sharp corner of the profile. preserve_curvature: each wall continues as itself (a line's plane, an arc's cone) until it meets its neighbour. tangent: each continues straight along its end tangent. round: an arc about the corner. Without it, a profile of lines and arcs preserves curvature and one with another curve at a corner takes tangent, and the feature's warning says so.",
        )
    }
}

/// A thin wall's side, as `ThinSide::parse` reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct ThinSideParam(pub ThinSide);

impl<'de> Deserialize<'de> for ThinSideParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = string_matching(
            d,
            |s| ThinSide::parse(s).is_some(),
            "center, inside, outside or two_sides",
            |s| whole(format!("unknown side `{s}` (center, inside, outside or two_sides)")),
        )?;
        ThinSide::parse(&s).map(ThinSideParam).ok_or_else(|| D::Error::custom("must be one of center, inside, outside or two_sides"))
    }
}

impl JsonSchema for ThinSideParam {
    fn schema_name() -> Cow<'static, str> {
        "ThinSide".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        enum_schema(
            &["center", "inside", "outside", "two_sides", "centre", "centered", "centred", "symmetric", "side1", "side_1", "side2", "side_2", "both"],
            "Which side of the curves the wall lies on: center (the default), inside, outside or two_sides. The others are aliases. Matching ignores case and surrounding spaces, and reads ' ' and '-' as '_'.",
        )
    }
}

/// Which ends of a thin wall are closed, as `ThinEnds::parse` reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct ThinEndsParam(pub ThinEnds);

impl<'de> Deserialize<'de> for ThinEndsParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = string_matching(
            d,
            |s| ThinEnds::parse(s).is_some(),
            "none, start, end or both",
            |_| whole("`close_ends` must be none, start, end or both".to_string()),
        )?;
        ThinEnds::parse(&s).map(ThinEndsParam).ok_or_else(|| D::Error::custom("must be one of none, start, end or both"))
    }
}

impl JsonSchema for ThinEndsParam {
    fn schema_name() -> Cow<'static, str> {
        "ThinEnds".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        enum_schema(
            &["none", "start", "end", "both"],
            "Which ends of a thin wall are closed: none (the default), start (the end at the sketch, with two sides the second side's end, with symmetric the low end), end (the other end) or both. Matching ignores case and surrounding spaces.",
        )
    }
}

/// Which sketch profiles a feature uses. Accepted exactly when `features::profiles` accepts
/// it or `features::mixed_picks` reads it as a mixed list; kept as the raw value for the handler.
#[derive(Clone, Debug, PartialEq)]
pub struct ProfilesParam(pub Value);

impl<'de> Deserialize<'de> for ProfilesParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        // A list that mixes forms is read with the feature's sketch (`features::sketch_profiles`).
        match crate::cmd::feature_profiles(&json!({ "profiles": v }), "profiles").map(drop).or_else(|e| {
            match crate::cmd::mixed_profile_picks(&v, "profiles") {
                Ok(Some(_)) => Ok(()),
                // A list that mixes forms but names one wrongly says so, as a list of one form does.
                Err(mixed) => Err(mixed),
                Ok(None) => Err(e),
            }
        }) {
            Ok(()) => Ok(ProfilesParam(v)),
            // The helper's messages as they are, apart from two terse ones, which get the
            // contract's `must be` wording.
            Err(crate::EngineError::BadParams { msg, .. }) => Err(D::Error::custom(match msg.as_str() {
                "profile index" => "must be \"all\", an index or a list".to_string(),
                "too many profiles" => "must have at most 10000 items".to_string(),
                _ => whole(msg),
            })),
            Err(e) => Err(D::Error::custom(e.to_string())),
        }
    }
}

impl JsonSchema for ProfilesParam {
    fn schema_name() -> Cow<'static, str> {
        "Profiles".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let point = generator.subschema_for::<Point2>();
        let curves = json!({"type": "array", "items": {"type": "string"}, "minItems": 1});
        let named = json!({"anyOf": [{"type": "string"}, curves]});
        let list = |items: Value| json!({"type": "array", "minItems": 1, "maxItems": 10000, "items": items});
        // An index is what the helper reads as a u64.
        let index = json!({"type": "integer", "minimum": 0, "maximum": u64::MAX});
        let loops = json!({"type": "array", "minItems": 1, "items": {
            "type": "object", "properties": {"outer": {"type": "boolean"}, "curves": named}, "required": ["curves"]
        }});
        let associations = json!({
            "type": "array", "minItems": 1, "maxItems": 128, "uniqueItems": true,
            "items": {"type": "string", "minLength": 1, "maxLength": 512}
        });
        // A list is all indices, all points, or all curve selections, as the helper reads it;
        // the `not`s give its precedence (a list whose items all have `point` is points, an
        // item's `curves` wins over its `loops`; `type: whole_boundaries` wins over an
        // `offset_boundaries` key, which wins over `type: offset_boundaries`). Narrower than
        // the helper in one way: every curve id and every loop must be well formed, where the
        // helper drops non-text ids and reads only the outer loop.
        let curve_object = json!({"type": "object", "properties": {"curves": named}, "required": ["curves"]});
        let loops_object = json!({
            "type": "object", "properties": {"loops": loops}, "required": ["loops"], "not": {"required": ["curves"]}
        });
        let curve_list = json!({
            "type": "array", "minItems": 1, "maxItems": 10000, "items": {"anyOf": [curves.clone(), curve_object.clone(), loops_object.clone()]},
            "not": {"items": {"type": "object", "required": ["point"]}}
        });
        // A list that mixes forms is read with the feature's sketch: each item an index, a point
        // object (one with `curves` or `loops` is a curve selection) or a curve selection. A list
        // whose items all have `point` is points, as above.
        let point_object = json!({
            "type": "object", "properties": {"point": point}, "required": ["point"],
            "not": {"anyOf": [{"required": ["curves"]}, {"required": ["loops"]}]}
        });
        let mixed_list = json!({
            "type": "array", "minItems": 1, "maxItems": 10000,
            "items": {"anyOf": [index.clone(), point_object, curves, curve_object, loops_object]},
            "not": {"items": {"type": "object", "required": ["point"]}}
        });
        json_schema!({
            "description": "Which sketch profiles to use: \"all\" (every drawn profile, drawn holes filled, letters keeping their counters; any case), an index, or a list of indices, of {\"point\": [x, y]} inside a profile, or of curve selections (a list of curve ids, {\"curves\": [ids]} or {\"loops\": [...]}), or a list mixing those picks, read with the feature's sketch. Picks by index or point are stored by the curves around the profile. Left out, a solid feature takes every drawn profile, a loop inside another its hole, projected edges neither adding nor cutting; where the sketch has such a loop that is usually saved as {\"type\": \"drawn_material_filled\"}, worked out again on every rebuild (a sketch past the size the nesting is worked out within saves \"all\", and whole faces a projection outlines keep their face pick).",
            "anyOf": [
                {"type": "string", "pattern": "^[Aa][Ll][Ll]$"},
                index.clone(),
                list(index),
                list(json!({"type": "object", "properties": {"point": point}, "required": ["point"]})),
                curve_list,
                mixed_list,
                {
                    "description": "Internal selections written by the app.",
                    "anyOf": [
                        {"type": "object", "properties": {"type": {"enum": ["whole_boundaries"]}}, "required": ["type"]},
                        {"type": "object", "properties": {"type": {"enum": ["drawn_material", "drawn_material_filled"]}}, "required": ["type"], "additionalProperties": false},
                        {"type": "object", "properties": {"type": {"enum": ["text_regions"]}, "links": associations}, "required": ["type", "links"]},
                        {"type": "object", "properties": {"type": {"enum": ["linked_faces"]}, "links": associations}, "required": ["type", "links"]},
                        {
                            "type": "object",
                            "properties": {
                                "type": {"enum": ["sided_curves"]},
                                "loops": {"description": "At most 65,536 curve entries across all loops.",
                                    "type": "array", "minItems": 1, "maxItems": solidcraft_doc::MAX_SIDED_PROFILES, "items": {
                                    "type": "array", "minItems": 1, "maxItems": 512, "items": {
                                        "type": "object",
                                        "properties": {"curve": {"type": "string"}, "side": {"enum": ["inside", "outside", "left", "right", "both"]}},
                                        "required": ["curve", "side"], "additionalProperties": false
                                    }
                                }}
                            },
                            "required": ["type", "loops"]
                        },
                        {
                            "type": "object", "properties": {"offset_boundaries": associations}, "required": ["offset_boundaries"],
                            "not": {"properties": {"type": {"enum": ["whole_boundaries", "drawn_material", "drawn_material_filled"]}}, "required": ["type"]}
                        },
                        {
                            "type": "object", "properties": {"type": {"enum": ["offset_boundaries"]}, "associations": associations},
                            "required": ["type", "associations"], "not": {"required": ["offset_boundaries"]}
                        }
                    ]
                }
            ]
        })
    }
}

/// A face given to a command, as `face::face_ref` reads it: a point on the face (`[x, y, z]`,
/// `{x, y, z}` or `{point}`) or its name as `model.faces` lists it (1 to 512 bytes; the
/// schema's `maxLength` counts characters, so it can't say bytes). Whether it finds a face is
/// checked by the handler, which has the design. (Not `solidcraft_doc::FacePick`, the stored
/// pick.)
#[derive(Clone, Debug, PartialEq)]
pub enum FaceRef {
    Point(Vec3),
    Name(String),
}

impl<'de> Deserialize<'de> for FaceRef {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match crate::cmd::face_ref_form(&Value::deserialize(d)?) {
            Ok(crate::cmd::FaceRefForm::Point(p)) => Ok(FaceRef::Point(p)),
            Ok(crate::cmd::FaceRefForm::Name(n)) => Ok(FaceRef::Name(n.to_string())),
            Err(why) => Err(D::Error::custom(whole(why))),
        }
    }
}

impl JsonSchema for FaceRef {
    fn schema_name() -> Cow<'static, str> {
        "FaceRef".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let point = generator.subschema_for::<Point3>();
        json_schema!({
            "description": "A face: a point in mm on it ([x, y, z], {\"x\", \"y\", \"z\"} or {\"point\": [x, y, z]}), or its name as model.faces lists it (at most 512 bytes of UTF-8).",
            "anyOf": [
                point,
                {"type": "object", "properties": {"point": point}, "required": ["point"]},
                {"type": "string", "minLength": 1, "maxLength": 512}
            ]
        })
    }
}

/// An edge given to a fillet or chamfer, as `features::edge_points` reads it: a point on the
/// edge (`[x, y, z]`, `{x, y, z}` or `{point}`), else `{body, index}` in the body's edge order.
/// The index is whole-number JSON, as `Value::as_u64` reads it: JSON Schema also counts `1.0`
/// as an integer, which the reader refuses. Whether it finds an edge is checked by the handler,
/// which has the design. (Not `solidcraft_doc::EdgeRef`, the stored edge position.)
#[derive(Clone, Debug, PartialEq)]
pub enum EdgeRef {
    Point(Vec3),
    Index { body: String, index: u64 },
}

impl<'de> Deserialize<'de> for EdgeRef {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match crate::cmd::edge_ref_form(&Value::deserialize(d)?) {
            Ok(crate::cmd::EdgeRefForm::Point(p)) => Ok(EdgeRef::Point(p)),
            Ok(crate::cmd::EdgeRefForm::Index { body, index }) => Ok(EdgeRef::Index { body: body.to_string(), index }),
            Err(why) => Err(D::Error::custom(whole(why))),
        }
    }
}

impl JsonSchema for EdgeRef {
    fn schema_name() -> Cow<'static, str> {
        "EdgeRef".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let point = generator.subschema_for::<Point3>();
        json_schema!({
            "description": "An edge: a point in mm on it ([x, y, z], {\"x\", \"y\", \"z\"} or {\"point\": [x, y, z]}), or {\"body\", \"index\"} in the body's edge order (an index written without a fraction).",
            "anyOf": [
                point,
                {"type": "object", "properties": {"point": point}, "required": ["point"]},
                {
                    "type": "object",
                    "properties": {"body": {"type": "string"}, "index": {"type": "integer", "minimum": 0, "maximum": u64::MAX}},
                    "required": ["body", "index"]
                }
            ]
        })
    }
}

/// The most faces one command takes in a `faces` list (#28161). A finely faceted body, such as a
/// converted mesh, has thousands of small faces in one region, so the limit is far above what a
/// user picks. It is the most faces SMLib's Shell, Offset Face and Draft open or move
/// (`MAX_POINTS`, checked in `crates/smlib/src/core/offset.rs`): a longer list would pass here and
/// then be refused by the kernel without saying why. It stays a limit because input is hostile.
pub const MAX_FACE_PICKS: usize = 4096;

/// The refusal for a `faces` list of `sent` items, when it is empty or longer than
/// [`MAX_FACE_PICKS`]. The handler (`features::face_points`) and [`FaceRefs`] both give it.
pub fn face_count_message(sent: usize) -> String {
    format!("select 1…{MAX_FACE_PICKS} faces, not {sent}")
}

/// The refusal for an `edges` list of `sent` items, when it is empty or longer than
/// [`MAX_EDGE_PICKS`]. The handler (`features::edge_points`) and [`EdgeRefs`] both give it, and
/// the Fillet and Chamfer windows show it before OK: a face pick stands for every edge of the
/// face, so a list that is too long names its length, the limit and the way out (#35866).
pub fn edge_count_message(sent: usize) -> String {
    if sent == 0 {
        format!("select 1…{MAX_EDGE_PICKS} edges")
    } else {
        format!("the selection has {sent} edges and one feature takes at most {MAX_EDGE_PICKS}: select fewer edges, or one face at a time")
    }
}

/// The most edges one fillet or chamfer takes in an `edges` list (#35335): the kernel's
/// [`solidcraft_kernel::MAX_BLEND_EDGES`], the most SMLib's blend takes, as [`MAX_FACE_PICKS`]
/// is the most faces its Shell opens. A pattern of 256 studs has 1,024 upright edges to round.
pub const MAX_EDGE_PICKS: usize = solidcraft_kernel::MAX_BLEND_EDGES;
// `EdgeRefs`' schema description states the limit in words.
const _: () = assert!(MAX_EDGE_PICKS == 4096);

/// A list of 1 to `$max` picks, with the handler's messages for the list itself: `$count` gives
/// the message for a list of the wrong length from the number of items sent. Like the handler,
/// it refuses `null`: an optional field of this type takes `present`.
///
/// The handler looks each pick up in the design before reading the next, so a call with a pick
/// that finds nothing and a later malformed one fails today on the first and in strict on the
/// second.
macro_rules! pick_list {
    ($(#[$doc:meta])* $name:ident, $item:ty, $not_list:literal, $max:expr, $count:expr, $description:literal) => {
        $(#[$doc])*
        #[derive(Clone, Debug, PartialEq)]
        pub struct $name(pub Vec<$item>);

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let v = Value::deserialize(d)?;
                let items = v.as_array().ok_or_else(|| D::Error::custom(whole($not_list)))?;
                if items.is_empty() || items.len() > $max {
                    return Err(D::Error::custom(whole($count(items.len()))));
                }
                items.iter().map(|item| <$item>::deserialize(item).map_err(D::Error::custom)).collect::<Result<_, _>>().map($name)
            }
        }

        impl JsonSchema for $name {
            fn schema_name() -> Cow<'static, str> {
                stringify!($name).into()
            }
            fn json_schema(generator: &mut SchemaGenerator) -> Schema {
                let item = generator.subschema_for::<$item>();
                json_schema!({"description": $description, "type": "array", "items": item, "minItems": 1, "maxItems": $max})
            }
        }
    };
}

pick_list!(
    /// The `faces` of `solid.shell`, `solid.draft`, `solid.offset_face`, `solid.split_face` and
    /// `face.delete`, as `features::face_points` reads them; `solid.shell` also takes an empty
    /// list (a closed hollow body). (Extrude's `faces` is a [`FacesParam`].)
    FaceRefs,
    FaceRef,
    "`faces` must be a list of points or face names",
    MAX_FACE_PICKS,
    face_count_message,
    "The faces, 1 to 4096."
);
pick_list!(
    /// The `edges` of `solid.fillet` and `solid.chamfer`, as `features::edge_points` reads them.
    EdgeRefs,
    EdgeRef,
    "`edges` must be a list",
    MAX_EDGE_PICKS,
    edge_count_message,
    "The edges, 1 to 4096."
);

/// The `edges` of `solid.fillet` and `solid.chamfer`: picks ([`EdgeRefs`]), or the named selection
/// the feature takes them from and follows (#40203).
#[derive(Clone, Debug, PartialEq)]
pub enum BlendEdges {
    Picks(EdgeRefs),
    Selection(String),
}

impl<'de> Deserialize<'de> for BlendEdges {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        match crate::cmd::selection_of(&v) {
            Some(Value::String(name)) => Ok(BlendEdges::Selection(name.clone())),
            Some(_) => Err(D::Error::custom(whole("`edges.selection` must be the name of a named selection"))),
            None => EdgeRefs::deserialize(v).map(BlendEdges::Picks).map_err(D::Error::custom),
        }
    }
}

impl JsonSchema for BlendEdges {
    fn schema_name() -> Cow<'static, str> {
        "BlendEdges".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let picks = generator.subschema_for::<EdgeRefs>();
        json_schema!({
            "description": "The edges, 1 to 4096, or {\"selection\": name}: the edges of a named selection (named_selection.save), all on one body. The feature follows the selection: named_selection.update rebuilds it.",
            "anyOf": [
                picks,
                {"type": "object", "properties": {"selection": {"type": "string"}}, "required": ["selection"]}
            ]
        })
    }
}

/// `edges` that the command may also take from a named selection it follows (#40203). The picks
/// reach the handler as points (`cmd::given_selection`), so its own type never sees the name.
pub(crate) fn edges_or_selection(schema: &mut Schema) {
    or_selection(schema, "edges");
}

/// `faces` that the command may also take from a named selection, as [`edges_or_selection`].
pub(crate) fn faces_or_selection(schema: &mut Schema) {
    or_selection(schema, "faces");
}

fn or_selection(schema: &mut Schema, field: &str) {
    let Some(slot) = schema.get_mut("properties").and_then(|p| p.get_mut(field)) else { return };
    let mut picks = slot.take();
    let said = picks.as_object_mut().and_then(|p| p.remove("description")).and_then(|d| d.as_str().map(str::to_string));
    let said = said.map(|d| format!("{d} ")).unwrap_or_default();
    *slot = serde_json::json!({
        "description": format!("{said}Or {{\"selection\": name}}: the {field} of a named selection (named_selection.save), all on one body. The feature follows the selection: named_selection.update rebuilds it."),
        "anyOf": [
            picks,
            {"type": "object", "properties": {"selection": {"type": "string"}}, "required": ["selection"]}
        ]
    });
}

/// A face of a body whose surface, extended, cuts like a plane: the `tool` of `solid.split_body`,
/// `solid.split_face` and `surface.trim`, which read `tool.body` and then `tool.point` with these
/// messages. Other keys in it are ignored, as the handlers ignore them. Whether the body exists
/// and the point is on one of its faces is the handler's to check.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolFace {
    pub body: String,
    pub point: Vec3,
}

impl<'de> Deserialize<'de> for ToolFace {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        // In the handlers' order: the body (anything but an object has none), then the point.
        let body = v.get("body").and_then(Value::as_str).ok_or_else(|| D::Error::custom(whole("`tool.body` must name a body")))?;
        let point =
            v.get("point").and_then(params::vec3).ok_or_else(|| D::Error::custom(whole("`tool.point` must be [x, y, z] on the tool face")))?;
        Ok(ToolFace { body: body.to_string(), point })
    }
}

impl JsonSchema for ToolFace {
    fn schema_name() -> Cow<'static, str> {
        "ToolFace".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let point = generator.subschema_for::<Point3>();
        json_schema!({
            "description": "A face of a body, its surface extended (a plane, a cylinder or a cone runs on by itself; a bounded surface, such as a spline's, is continued straight past the edges where its cut would end inside what it cuts): the body's name and a point in mm on the face.",
            "type": "object",
            "properties": {"body": {"type": "string"}, "point": point},
            "required": ["body", "point"]
        })
    }
}

/// A sketch referred to by its feature id (a number) or its name, as `features::sketch_id` reads
/// it, with its message for a top-level key (`path_sketch`, `solid.split_face`'s `sketch`…);
/// for a nested one (a section's `sketch`) the message names the key as `sections[0].sketch`
/// where the handler says `sections[].sketch`. The `sketch` that `features::feature_sketch`
/// reads (extrude's, revolve's…) has another message and is an [`IdOrName`]. Where the reader
/// refuses `null`, an optional field of this type takes `present`. Whether a sketch has that id
/// or name is checked by the handler.
#[derive(Clone, Debug, PartialEq)]
pub struct SketchRef(pub String);

impl<'de> Deserialize<'de> for SketchRef {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        crate::cmd::sketch_key(Some(&Value::deserialize(d)?)).map(SketchRef).ok_or_else(|| D::Error::custom("must be a sketch id or name"))
    }
}

impl JsonSchema for SketchRef {
    fn schema_name() -> Cow<'static, str> {
        "SketchRef".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "A sketch's feature id (a number) or its name.", "type": ["number", "string"]})
    }
}

/// A sweep's `orientation`, as `features::sweep_orientation` reads it, with its messages.
/// `null` is the default, as the handler reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct SweepOrientationParam(pub solidcraft_doc::SweepOrientation);

impl<'de> Deserialize<'de> for SweepOrientationParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        crate::cmd::sweep_orientation(&Value::deserialize(d)?).map(SweepOrientationParam).map_err(|e| D::Error::custom(whole(e)))
    }
}

impl JsonSchema for SweepOrientationParam {
    fn schema_name() -> Cow<'static, str> {
        "SweepOrientation".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let direction = generator.subschema_for::<Direction3>();
        let point = generator.subschema_for::<Point3>();
        let angle = generator.subschema_for::<AngleExpr>();
        let on = json!({
            "type": "object",
            "properties": {
                "faces": {"type": "array", "items": point, "minItems": 1, "maxItems": 1000},
                "body": {"type": "string", "minLength": 1},
                "angle": {"anyOf": [angle, {"type": "null"}]}
            },
            "required": ["faces", "body"]
        });
        json_schema!({
            "description": "How the profile turns as it follows the path: perpendicular (the default), square to the path and turning with it; parallel, as drawn, moving without turning (the path must keep crossing the profile's plane); a direction, [x, y, z], {\"x\", \"y\", \"z\"} or {\"direction\": [x, y, z]}, not zero: square to the path, its turn about the path fixed so that the direction's projection onto the profile stays where it was at the start; or the faces the path lies on, {\"faces\": [points on them], \"body\": name, \"angle\"}: square to the path, the profile keeping the angle to the faces' normal it has at the start, turned by `angle` there (default 0, right hand about the path). The path must lie on the faces within 0.01 mm. Matching ignores case.",
            "anyOf": [
                {"type": "string", "enum": ["perpendicular", "parallel"]},
                direction,
                {"type": "object", "properties": {"direction": direction}, "required": ["direction"]},
                on,
                {"type": "object", "properties": {"faces": on}, "required": ["faces"]}
            ]
        })
    }
}

/// A sweep's `twist`: an expression as [`AngleExpr`] reads one, with the handler's message for
/// anything else. Whether it evaluates, and to within 50 turns, is the handler's to check.
#[derive(Clone, Debug, PartialEq)]
pub struct SweepTwist(pub Expr);

impl<'de> Deserialize<'de> for SweepTwist {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        params::expr(&wrap(Value::deserialize(d)?), "v")
            .map(SweepTwist)
            .ok_or_else(|| D::Error::custom(whole("`twist` must be an angle or an expression")))
    }
}

/// Guide rails' `rail_fit`, as `features::rail_fit_form` reads it, with its message.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RailFitParam(pub solidcraft_doc::RailFit);

impl<'de> Deserialize<'de> for RailFitParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        crate::cmd::rail_fit_form(&Value::deserialize(d)?).map(RailFitParam).map_err(|e| D::Error::custom(whole(e)))
    }
}

impl JsonSchema for RailFitParam {
    fn schema_name() -> Cow<'static, str> {
        "RailFit".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        enum_schema(
            &["scale", "stretch"],
            "How guide rails reshape the profile: scale (the default) grows and shrinks it evenly with the distance from the path to the rail (between the rails); stretch only across to the rail (between the rails). Matching ignores case.",
        )
    }
}

/// What `features::guide_rails` says about a sweep's or a loft's `rails`, as given (not `null`),
/// before it looks a sketch up: its message, or `None`. `count_for`: the command whose one or two
/// rails to count; `None` leaves the count to the handler. `default_sketch`: a rail may
/// leave its `sketch` out. A key a rail doesn't take, which the handler ignores, is refused too.
pub(super) fn guide_rails_problem(v: &Value, count_for: Option<&str>, default_sketch: bool) -> Option<String> {
    let Value::Array(given) = v else { return Some(whole("`rails` must list guide rails: [{sketch, curves: [ids]}]")) };
    if let Some(what) = count_for
        && !(1..=2).contains(&given.len())
    {
        return Some(whole(format!("a {what} takes one or two guide rails")));
    }
    for (i, rail) in given.iter().enumerate() {
        match rail.get("sketch").filter(|v| !v.is_null()) {
            None if !default_sketch => return Some(whole("each rail needs the `sketch` its curves are in")),
            Some(sketch) if crate::cmd::sketch_key(Some(sketch)).is_none() => return Some(whole("`rails[].sketch` must be a sketch id or name")),
            _ => {}
        }
        match crate::cmd::rail_curves_form(params::UNKNOWN_COMMAND, rail) {
            Ok(_) => {}
            Err(crate::EngineError::BadParams { msg, .. }) => return Some(whole(msg)),
            Err(e) => return Some(whole(e)),
        }
        if let Some(pieces) = rail.get("curves").and_then(Value::as_array) {
            for (j, piece) in pieces.iter().enumerate() {
                if let Some(key) = piece.as_object().and_then(|o| o.keys().find(|k| !matches!(k.as_str(), "sketch" | "curve"))) {
                    let key = super::check::truncate(key, 64);
                    return Some(whole(format!("unknown key `{key}` in `rails[{i}].curves[{j}]`: a piece takes `sketch` and `curve`")));
                }
            }
        }
        if let Some(key) = rail.as_object().and_then(|o| o.keys().find(|k| !matches!(k.as_str(), "sketch" | "curves"))) {
            let key = super::check::truncate(key, 64);
            return Some(whole(format!("unknown key `{key}` in `rails[{i}]`: a rail takes `sketch` and `curves`")));
        }
    }
    None
}

/// [`guide_rails_problem`] for rails whose pieces may be edges of a body too (#15267), as
/// `edge_rail::included` reads them.
pub(super) fn edge_rails_problem(v: &Value, count_for: Option<&str>, default_sketch: bool) -> Option<String> {
    let Value::Array(given) = v else { return guide_rails_problem(v, count_for, default_sketch) };
    let read: Result<Vec<Value>, String> = given.iter().map(|rail| crate::cmd::edges_as_curves(rail).map(Cow::into_owned)).collect();
    match read {
        Ok(read) => guide_rails_problem(&Value::Array(read), count_for, default_sketch),
        Err(why) => Some(whole(why)),
    }
}

/// The schema of a rail's or a centerline's piece that is an edge of a body.
pub(super) fn rail_edge_schema() -> Value {
    json!({"type": "object", "required": ["edge"], "additionalProperties": false, "properties": {
        "edge": {"description": "A point [x, y, z] on an edge of a body.", "type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3},
        "body": {"description": "The edge's body, needed where edges of two bodies lie on each other.", "type": ["string", "null"]}
    }})
}

/// The schema of one rail's `curves` where a piece may be an edge of a body: [`rail_curves_schema`]
/// and [`rail_edge_schema`].
pub(super) fn rail_pieces_schema() -> Value {
    let mut curves = rail_curves_schema();
    if let Some(pieces) = curves.pointer_mut("/anyOf/1/items/anyOf").and_then(Value::as_array_mut) {
        pieces.push(rail_edge_schema());
    }
    curves
}

/// The schema of one rail's `curves`: curve ids of the rail's sketch, or `{sketch, curve}` for a
/// piece of the rail drawn in another sketch (#15267); one id may be given as text.
pub(super) fn rail_curves_schema() -> Value {
    let piece = json!({"anyOf": [
        {"type": "string"},
        {"type": "object", "required": ["sketch", "curve"], "additionalProperties": false, "properties": {
            "sketch": {"description": "The sketch the curve is in.", "type": ["number", "string"]},
            "curve": {"type": "string"}
        }}
    ]});
    json!({"anyOf": [{"type": "string"}, {"type": "array", "items": piece, "minItems": 1, "maxItems": 1000}]})
}

/// A sweep's guide `rails`, as `features::guide_rails` reads them before it looks the sketches up,
/// with its messages: one or two `{sketch?, curves}`, each rail's sketch the path's when it
/// names none. Kept as given, for the handler. Whether the sketches and curves exist, and that
/// `orientation`, `twist` and `scale` are left out, is the handler's to check.
#[derive(Clone, Debug, PartialEq)]
pub struct SweepRails(pub Value);

impl<'de> Deserialize<'de> for SweepRails {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        match edge_rails_problem(&v, Some("sweep"), true) {
            Some(why) => Err(D::Error::custom(why)),
            None => Ok(SweepRails(v)),
        }
    }
}

impl JsonSchema for SweepRails {
    fn schema_name() -> Cow<'static, str> {
        "SweepRails".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let sketch = generator.subschema_for::<SketchRef>();
        let curves = rail_pieces_schema();
        json_schema!({
            "description": "One or two guide rails, each {\"sketch\"?: the sketch its curves are in (default: the path's sketch), \"curves\": its curve ids in order, 1 to 1000 (one id may be given as text)}. A piece of the rail drawn in another sketch is given as {\"sketch\": <sketch>, \"curve\": <id>}; the pieces must meet end to end. A piece on a body is {\"edge\": [x, y, z], \"body\"?: <name>}: the edge comes into a new 3D sketch as a linked curve, so the rail follows it; a rail of edges alone needs no sketch.",
            "type": "array",
            "minItems": 1,
            "maxItems": 2,
            "items": {
                "type": "object",
                "properties": {
                    "sketch": {"anyOf": [sketch, {"type": "null"}]},
                    "curves": curves
                },
                "required": ["curves"],
                "additionalProperties": false
            }
        })
    }
}

/// What `features::plane_param_named` says about `v` as a plane before it looks anything up, as a
/// complete message, or `None`. Names and ids are the handler's to look up.
pub(crate) fn plane_problem_named(v: &Value, key: &str) -> Option<String> {
    let forms = || whole(format!("`{key}` must be {}", crate::cmd::PLANE_FORMS));
    match v {
        Value::String(_) => None,
        Value::Number(n) => n.as_u64().map_or_else(|| Some(forms()), |_| None),
        Value::Object(o) => {
            // The handler evaluates each coordinate after reading it; an expression that doesn't
            // evaluate is its to report.
            if o.get("origin").is_some_and(|origin| PointExpr3::deserialize(origin).is_err()) {
                return Some(whole("`origin` must be a point [x, y, z] of numbers or length expressions"));
            }
            crate::cmd::explicit_plane(v, Vec3::ZERO).map_or_else(|| Some(whole(format!("`{key}` needs x_dir and y_dir, or normal"))), |_| None)
        }
        _ => Some(forms()),
    }
}

fn plane_problem(v: &Value) -> Option<String> {
    plane_problem_named(v, "plane")
}

/// A plane, as `features::plane_param` reads it: an origin plane's name or alias, a construction
/// plane's name or feature id, or an explicit plane object. Kept as given, for the handler.
/// Whether a name or id names a plane is checked by the handler, which has the design.
#[derive(Clone, Debug, PartialEq)]
pub struct PlaneParam(pub Value);

impl<'de> Deserialize<'de> for PlaneParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        match plane_problem(&v) {
            Some(why) => Err(D::Error::custom(why)),
            None => Ok(PlaneParam(v)),
        }
    }
}

impl JsonSchema for PlaneParam {
    fn schema_name() -> Cow<'static, str> {
        "Plane".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let direction = generator.subschema_for::<Direction3>();
        let origin = generator.subschema_for::<PointExpr3>();
        json_schema!({
            "description": "A plane: XY, XZ or YZ (or Top, Front or Right; any case), a construction plane's name or feature id, or an explicit plane {\"origin\"?, \"x_dir\", \"y_dir\"} or {\"origin\"?, \"normal\"}: directions [x, y, z] (two that aren't parallel, or a normal that isn't zero; the two directions win over normal when both are points) and an origin in mm, each coordinate a number or a length expression (default: the origin).",
            "anyOf": [
                {"type": "string"},
                {"type": "integer", "minimum": 0, "maximum": u64::MAX},
                {
                    "type": "object",
                    "properties": {"origin": origin},
                    "anyOf": [
                        {"properties": {"x_dir": direction, "y_dir": direction}, "required": ["x_dir", "y_dir"]},
                        {"properties": {"normal": direction}, "required": ["normal"]}
                    ]
                }
            ]
        })
    }
}

/// What `construct::geo` says about `v` as a reference before it looks anything up, in the
/// contract's style (the key goes in front), or `None`. Sketches, axes and construction points
/// are the handler's to look up.
fn geo_problem(v: &Value) -> Option<String> {
    use crate::cmd::{GeoForm, GeoFormError};
    match crate::cmd::geo_form(v) {
        Ok(GeoForm::Sketch { sketch, part }) => {
            if crate::cmd::sketch_key(Some(sketch)).is_none() {
                Some("must be a sketch id or name".into())
            } else {
                part.is_none().then(|| crate::cmd::SKETCH_PART.into())
            }
        }
        Ok(GeoForm::Plane(plane)) => plane_problem(plane),
        Ok(_) => None,
        Err(GeoFormError::Saved(why)) => Some(keyed(why)),
        Err(GeoFormError::Unknown) => Some(format!("must be {}", crate::cmd::GEO_REF_FORMS)),
    }
}

/// The reference types a saved reference's `type` names (`solidcraft_doc::construct::GeoRef`).
const SAVED_REFS: &[&str] = &[
    "point",
    "datum",
    "origin",
    "vertex",
    "edge",
    "face",
    "plane",
    "world",
    "axis",
    "construct_point",
    "sketch_point",
    "sketch_curve",
    "sketch_plane",
    "snap",
];

/// `{key: point}`, unless it has `type` (then it is a saved reference).
pub(super) fn picked_at(key: &str, point: &Schema) -> Value {
    json!({"type": "object", "properties": {key: point}, "required": [key], "not": {"required": ["type"]}})
}

/// A reference to geometry for a construction axis, point or plane, as `construct::geo` reads
/// it. Kept as given, for the handler. What the reference must be (a plane, a line…) depends on
/// the key and is checked when the feature is evaluated; whether a sketch, axis or construction
/// point it names exists is checked by the handler.
#[derive(Clone, Debug, PartialEq)]
pub struct GeoRefParam(pub Value);

impl<'de> Deserialize<'de> for GeoRefParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        match geo_problem(&v) {
            Some(why) => Err(D::Error::custom(why)),
            None => Ok(GeoRefParam(v)),
        }
    }
}

impl JsonSchema for GeoRefParam {
    fn schema_name() -> Cow<'static, str> {
        "GeoRef".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let point = generator.subschema_for::<Point3>();
        let plane = generator.subschema_for::<PlaneParam>();
        let sketch = generator.subschema_for::<SketchRef>();
        let text = json!({"type": "string"});
        // The reader takes the first form that fits, in the order below; the `not`s keep a later
        // form from taking an object an earlier one refuses.
        let earlier = |keys: &[&str]| json!({"anyOf": keys.iter().map(|k| json!({"required": [k]})).collect::<Vec<_>>()});
        json_schema!({
            "description": "Geometry to build from, the first of these forms that fits: a reference as saved ({\"type\": …}, as timeline.inspect gives one back); a point in mm on a face, edge or vertex of a body ({\"face\": [x, y, z]}, {\"edge\": …} or {\"vertex\": …}), kept by its persistent name; a sketch's point or curve ({\"sketch\": id or name, \"point\" or \"curve\": its id}); a fixed point {\"point\": [x, y, z]}; a plane {\"plane\": …}; an axis {\"axis\": X, Y, Z or a construction axis's name}; a construction point {\"construct_point\": name}; or a plane's name.",
            "anyOf": [
                {"type": "object", "properties": {"type": {"enum": SAVED_REFS}}, "required": ["type"]},
                picked_at("face", &point),
                picked_at("edge", &point),
                picked_at("vertex", &point),
                {
                    "type": "object",
                    "properties": {"sketch": sketch},
                    "required": ["sketch"],
                    "anyOf": [{"properties": {"point": text}, "required": ["point"]}, {"properties": {"curve": text}, "required": ["curve"]}],
                    "not": earlier(&["type"])
                },
                {"type": "object", "properties": {"point": point}, "required": ["point"], "not": earlier(&["type", "sketch"])},
                {"type": "object", "properties": {"plane": plane}, "required": ["plane"], "not": earlier(&["type", "sketch"])},
                {"type": "object", "properties": {"axis": text}, "required": ["axis"], "not": earlier(&["type", "sketch", "plane"])},
                {"type": "object", "properties": {"construct_point": text}, "required": ["construct_point"], "not": earlier(&["type", "sketch", "plane"])},
                text
            ]
        })
    }
}

/// A point a plane is fitted to, as `construct::fit_point` reads it: a point of a point cloud, or
/// a [`GeoRefParam`]. Kept as given, for the handler.
#[derive(Clone, Debug, PartialEq)]
pub struct FitPointParam(pub Value);

impl<'de> Deserialize<'de> for FitPointParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        let problem = match crate::cmd::scan_point_form(&v) {
            Some(form) => form.err(),
            None => geo_problem(&v),
        };
        match problem {
            Some(why) => Err(D::Error::custom(why)),
            None => Ok(FitPointParam(v)),
        }
    }
}

impl JsonSchema for FitPointParam {
    fn schema_name() -> Cow<'static, str> {
        "FitPoint".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let point = generator.subschema_for::<Point3>();
        let reference = generator.subschema_for::<GeoRefParam>();
        json_schema!({
            "description": "A point to fit to: a point of a point cloud {\"cloud\": its id or name, \"point\": [x, y, z] in mm in the design}, which takes the shown point nearest there; one as saved ({\"type\": \"cloud_point\", …}, as timeline.inspect gives it back); or any other point reference.",
            "anyOf": [
                {
                    "type": "object",
                    "properties": {"cloud": {"type": ["integer", "string"]}, "point": point},
                    "required": ["cloud", "point"],
                    "not": {"required": ["type"]}
                },
                {"type": "object", "properties": {"type": {"const": "cloud_point"}}, "required": ["type"]},
                reference
            ]
        })
    }
}

/// A construction plane's `base`, as `construct.plane.offset` and `construct.plane.at_angle`
/// read it: a planar face of a body when it has `face` (as `sketch::face::capture` reads it),
/// otherwise a [`PlaneParam`]. Kept as given, for the handler.
#[derive(Clone, Debug, PartialEq)]
pub struct PlaneOrFace(pub Value);

impl<'de> Deserialize<'de> for PlaneOrFace {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        let problem = match v.get("face") {
            Some(_) => crate::cmd::face_pick_form(&v).err().map(whole),
            None => plane_problem(&v),
        };
        match problem {
            Some(why) => Err(D::Error::custom(why)),
            None => Ok(PlaneOrFace(v)),
        }
    }
}

impl JsonSchema for PlaneOrFace {
    fn schema_name() -> Cow<'static, str> {
        "PlaneOrFace".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let point = generator.subschema_for::<Point3>();
        let plane = generator.subschema_for::<PlaneParam>();
        let index_max = u64::try_from(usize::MAX).unwrap_or(u64::MAX);
        json_schema!({
            "description": "A plane, or a planar face of a body {\"face\": [x, y, z] in world coordinates, \"body\"?, \"index\"?, \"path\"?, \"fixed\"?}, which the plane follows as the model changes (\"fixed\": true keeps it where the face is now). \"body\" (the picked body's world name) and \"index\" (the face's index in it) pick the face exactly and go together; \"path\" is the occurrence path of the body's placement, at most 64 ids.",
            "anyOf": [
                {
                    "type": "object",
                    "properties": {
                        "face": point,
                        "fixed": {"type": "boolean"},
                        "body": {"type": "string", "minLength": 1},
                        "index": {"type": "integer", "minimum": 0, "maximum": index_max},
                        "path": {"type": "array", "maxItems": 64, "items": {"type": "integer", "minimum": 1, "maximum": u64::MAX}}
                    },
                    "required": ["face"],
                    "anyOf": [{"required": ["body", "index"]}, {"not": {"anyOf": [{"required": ["body"]}, {"required": ["index"]}]}}]
                },
                {"anyOf": [plane], "not": {"type": "object", "required": ["face"]}}
            ]
        })
    }
}

/// Offset Plane's `base`, as `features::plane_offset` reads it: a sketch `{sketch: id or name}`,
/// whose plane it is parallel to, else a [`PlaneOrFace`]. Kept as given, for the handler, which
/// checks that the sketch exists.
#[derive(Clone, Debug, PartialEq)]
pub struct OffsetBase(pub Value);

impl<'de> Deserialize<'de> for OffsetBase {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        match v.get("sketch") {
            Some(Value::Number(n)) if n.as_u64().is_some() => {}
            Some(Value::String(name)) if !name.trim().is_empty() => {}
            Some(_) => return Err(D::Error::custom(whole("`base.sketch` must be a sketch id or name"))),
            None => return PlaneOrFace::deserialize(v).map(|base| OffsetBase(base.0)).map_err(D::Error::custom),
        }
        match v.as_object().map(|o| o.len()) {
            Some(1) => Ok(OffsetBase(v)),
            _ => Err(D::Error::custom(whole("a sketch base is {\"sketch\": id or name} alone"))),
        }
    }
}

impl JsonSchema for OffsetBase {
    fn schema_name() -> Cow<'static, str> {
        "OffsetBase".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let plane_or_face = generator.subschema_for::<PlaneOrFace>();
        json_schema!({
            "description": "A plane or planar face, as PlaneOrFace (a face gives the plane its origin at the face's middle), or a sketch {\"sketch\": id or name}: the plane the sketch lies on, with its origin at the middle of the sketch's geometry, which it follows as the sketch changes.",
            "anyOf": [
                {
                    "type": "object",
                    "properties": {"sketch": {"anyOf": [{"type": "integer", "minimum": 0, "maximum": u64::MAX}, {"type": "string", "minLength": 1}]}},
                    "required": ["sketch"],
                    "additionalProperties": false
                },
                {"anyOf": [plane_or_face], "not": {"type": "object", "required": ["sketch"]}}
            ]
        })
    }
}

/// What `construct::model_axis_param` finds wrong with an edge or face axis before it looks
/// anything up in the design: a reference that isn't a picked or saved face or edge.
fn model_axis_problem(v: &Value) -> Option<String> {
    use crate::cmd::GeoForm;
    use solidcraft_doc::construct::GeoRef;
    geo_problem(v).or_else(|| match crate::cmd::geo_form(v) {
        Ok(GeoForm::Face(_) | GeoForm::Edge(_) | GeoForm::Saved(GeoRef::Face { .. } | GeoRef::Edge { .. })) => None,
        _ => Some(solidcraft_doc::construct::MODEL_AXIS_REFS.to_string()),
    })
}

/// The line Plane at Angle and Circular Pattern turn about (inside [`PlaneAxis`] and
/// [`PatternAxis`]), as `features::axis_line_exprs` reads it: an edge or face of the model (as
/// `construct::model_axis_param` reads it), else X, Y, Z, a construction axis's name or
/// `{origin?, dir}`, whose origin may be length expressions. Kept as
/// given, for the handler. Whether a picked edge or face gives a line, a name names an axis, or an
/// origin's expressions evaluate, is checked by the handler, which has the design.
#[derive(Clone, Debug, PartialEq)]
pub struct AxisLine(pub Value);

impl<'de> Deserialize<'de> for AxisLine {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        let problem = if crate::cmd::is_model_axis(&v) {
            model_axis_problem(&v)
        } else {
            match &v {
                Value::String(_) => None,
                Value::Object(o) if o.contains_key("origin") => {
                    if serde_json::from_value::<PointExpr3>(o.get("origin").cloned().unwrap_or(Value::Null)).is_err() {
                        Some(whole("`axis.origin` must be a point [x, y, z] of numbers or length expressions"))
                    } else if v.get("dir").and_then(params::direction3).and_then(solidcraft_geom::Vec3Geom::normalized).is_none() {
                        Some(whole("axis needs a non-zero `dir`"))
                    } else {
                        None
                    }
                }
                Value::Object(_) if crate::cmd::stored_axis_key(&v).is_some() => None,
                Value::Object(_) => crate::cmd::axis_line_object(&v).err().map(whole),
                _ => Some(whole("`axis` is required")),
            }
        };
        match problem {
            Some(why) => Err(D::Error::custom(why)),
            None => Ok(AxisLine(v)),
        }
    }
}

impl JsonSchema for AxisLine {
    fn schema_name() -> Cow<'static, str> {
        "AxisLine".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let point = generator.subschema_for::<Point3>();
        let direction = generator.subschema_for::<Direction3>();
        let origin = generator.subschema_for::<PointExpr3>();
        let saved = json!({"required": ["type"], "properties": {"type": {"enum": ["edge", "face"]}}});
        json_schema!({
            "description": "An axis: X, Y or Z (any case), a construction axis's name (the plane follows it as it moves), {\"origin\"?: [x, y, z] of numbers in mm or length expressions such as \"r - 2 mm\" (default: the origin; the plane follows the expressions as the parameters change), \"dir\": [x, y, z] that isn't zero}, a construction or origin axis as saved ({\"type\": \"axis\", \"feature\"} or {\"type\": \"datum\", …}), or a straight or circular edge, or a cylinder, cone or torus face, of a body ({\"edge\": [x, y, z]} or {\"face\": [x, y, z]}, a point on it, or as saved: {\"type\": \"edge\" or \"face\", \"at\", \"name\"?}), whose axis the plane follows as the model changes.",
            "anyOf": [
                {"type": "string"},
                {
                    "type": "object",
                    "properties": {"origin": origin, "dir": direction},
                    "required": ["dir"],
                    "not": {"anyOf": [{"required": ["edge"]}, {"required": ["face"]}, saved]}
                },
                picked_at("face", &point),
                picked_at("edge", &point),
                {"type": "object", "properties": {"type": {"enum": ["edge", "face"]}}, "required": ["type"]},
                {"type": "object", "properties": {"type": {"enum": ["axis", "datum"]}}, "required": ["type"]}
            ]
        })
    }
}

fn deserialize_axis_or_sketch_line<'de, D: Deserializer<'de>>(d: D) -> Result<Value, D::Error> {
    use crate::cmd::{GeoForm, SketchPart};
    let v = Value::deserialize(d)?;
    if !crate::cmd::is_sketch_curve_ref(&v) {
        return AxisLine::deserialize(v).map(|axis| axis.0).map_err(D::Error::custom);
    }
    let problem = geo_problem(&v).or_else(|| match crate::cmd::geo_form(&v) {
        Ok(GeoForm::Sketch { part: Some(SketchPart::Curve(_)), .. } | GeoForm::Saved(solidcraft_doc::construct::GeoRef::SketchCurve { .. })) => None,
        _ => Some("a sketch line needs `curve`".to_string()),
    });
    match problem {
        Some(why) => Err(D::Error::custom(why)),
        None => Ok(v),
    }
}

fn axis_or_sketch_line_schema(generator: &mut SchemaGenerator, description: &str) -> Schema {
    let axis = generator.subschema_for::<AxisLine>();
    let sketch = generator.subschema_for::<SketchRef>();
    let vertex = generator.subschema_for::<Point3>();
    // The forms `geo_form` reads before a sketch's curve.
    let earlier = json!({"anyOf": [
        {"required": ["type"]},
        {"required": ["edge"]},
        {"required": ["face"]},
        {"properties": {"vertex": vertex}, "required": ["vertex"]},
        {"properties": {"point": {"type": "string"}}, "required": ["point"]}
    ]});
    json_schema!({
        "description": description,
        "anyOf": [
            axis,
            {"type": "object", "properties": {"sketch": sketch, "curve": {"type": "string"}}, "required": ["sketch", "curve"], "not": earlier},
            {"type": "object", "properties": {"type": {"enum": ["sketch_curve"]}}, "required": ["type"]}
        ]
    })
}

/// Circular Pattern's `axis`, as `features::axis_line_exprs` reads it: an [`AxisLine`], or a
/// sketch line `{sketch, curve}` (or as saved, `{type: "sketch_curve", …}`) that the pattern
/// follows as the sketch changes (#33822). Under its own name so the commands that build an axis
/// from a pick do not take it for one. Kept as given, for the handler.
#[derive(Clone, Debug, PartialEq)]
pub struct PatternAxis(pub Value);

impl<'de> Deserialize<'de> for PatternAxis {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        deserialize_axis_or_sketch_line(d).map(PatternAxis)
    }
}

impl JsonSchema for PatternAxis {
    fn schema_name() -> Cow<'static, str> {
        "PatternAxis".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        axis_or_sketch_line_schema(
            generator,
            "An axis as AxisLine reads it, or a line of a sketch ({\"sketch\": id or name, \"curve\": its id}, or as saved: {\"type\": \"sketch_curve\", \"sketch\", \"curve\"}), which the pattern follows as the sketch changes.",
        )
    }
}

/// Plane at Angle's `axis`, as `features::plane_angle` reads it: an [`AxisLine`], or a sketch
/// line `{sketch, curve}` (or as saved, `{type: "sketch_curve", …}`) that the plane goes through
/// and follows (#17274), with or without a `base` (#28545). Kept as given, for the handler, which
/// checks that the sketch and line exist.
#[derive(Clone, Debug, PartialEq)]
pub struct PlaneAxis(pub Value);

impl<'de> Deserialize<'de> for PlaneAxis {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        deserialize_axis_or_sketch_line(d).map(PlaneAxis)
    }
}

impl JsonSchema for PlaneAxis {
    fn schema_name() -> Cow<'static, str> {
        "PlaneAxis".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        axis_or_sketch_line_schema(
            generator,
            "An axis as AxisLine reads it, or a line of a sketch ({\"sketch\": id or name, \"curve\": its id}, or as saved: {\"type\": \"sketch_curve\", \"sketch\", \"curve\"}), which the plane goes through when no `base` is given.",
        )
    }
}

/// What `features::axis_param` says to an `axis` that is none of its forms.
const REVOLVE_AXIS_MESSAGE: &str =
    "`axis` must be a sketch line id, x, y (sketch axes), X, Y, Z, a construction axis, {origin, dir} or {edge|face: [x,y,z]}";

/// What `features::axis_param` finds wrong with an object axis that isn't an edge or face of the
/// model, before it looks anything up in the design.
fn revolve_axis_object_problem(o: &Value) -> Option<String> {
    if o.get("type").and_then(Value::as_str) == Some("sketch_axis") {
        let ok = o.get("axis").and_then(Value::as_str).is_some_and(|a| matches!(a, "x" | "y"));
        return (!ok).then(|| whole("sketch axis requires `axis` to be x or y"));
    }
    if o.get("type").and_then(Value::as_str) == Some("world") {
        let ok = o.get("axis").and_then(Value::as_str).is_some_and(|a| matches!(a, "X" | "Y" | "Z"));
        return (!ok).then(|| whole("world axis requires `axis` to be X, Y or Z"));
    }
    if o.get("curve").and_then(Value::as_str).is_some() {
        // A line of a named sketch (#6548): {sketch?, curve}, also saved as {type: "sketch_line", …}.
        // Whether that sketch and line exist is the handler's, which has the design.
        return None;
    }
    if let Some(origin) = o.get("origin")
        && serde_json::from_value::<PointExpr3>(origin.clone()).is_err()
    {
        return Some(whole("`origin` must be a point [x, y, z] of numbers or length expressions"));
    }
    match o.get("dir") {
        None => Some(whole("axis needs `dir`")),
        Some(dir) => params::direction3(dir).is_none().then(|| whole("axis `dir` must be a direction [x, y, z] of numbers")),
    }
}

/// Revolve's `axis`, as `features::axis_param` reads it before it looks anything up: a sketch
/// line's id or name, `x` or `y` (also as `{type: "sketch_axis", axis}`), X, Y or Z, a
/// construction axis's name (any text), `{type: "world", axis}`, `{sketch?, curve}` (a line of
/// another sketch, #6548), `{origin?, dir}`, or an edge or
/// face of the model (as `construct::model_axis_param`
/// reads it). Kept as given, for the handler. Whether a line or axis exists, and whether a picked
/// edge or face gives an axis, is checked by the handler, which has the design.
#[derive(Clone, Debug, PartialEq)]
pub struct RevolveAxis(pub Value);

impl<'de> Deserialize<'de> for RevolveAxis {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        let problem = if crate::cmd::is_model_axis(&v) {
            model_axis_problem(&v)
        } else {
            match &v {
                Value::String(_) => None,
                Value::Object(_) => revolve_axis_object_problem(&v),
                _ => Some(whole(REVOLVE_AXIS_MESSAGE)),
            }
        };
        match problem {
            Some(why) => Err(D::Error::custom(why)),
            None => Ok(RevolveAxis(v)),
        }
    }
}

impl JsonSchema for RevolveAxis {
    fn schema_name() -> Cow<'static, str> {
        "RevolveAxis".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let point = generator.subschema_for::<Point3>();
        let direction = generator.subschema_for::<Direction3>();
        let origin = generator.subschema_for::<PointExpr3>();
        let id_or_name = generator.subschema_for::<IdOrName>();
        // The parser resolves a model pick or tagged coordinate axis before reading a curve or direction.
        let model_pick = json!({"anyOf": [{"required": ["edge"]}, {"required": ["face"]}]});
        let model_or_coordinate_axis = json!({"anyOf": [
            model_pick,
            {"required": ["type"], "properties": {"type": {"enum": ["edge", "face", "sketch_axis", "world"]}}}
        ]});
        json_schema!({
            "description": "The axis to turn about: a sketch line's id or name (a line of the profile's sketch wins over a construction axis of the same name); {\"sketch\"?: an id or name, \"curve\": an id} — a line of that sketch, which the revolve follows when that sketch is edited; x or y, the sketch's own axes; X, Y or Z, the world axes (any other case is a name); a construction axis's name, which the revolve follows when it is edited; {\"type\": \"world\", \"axis\": X, Y or Z}, as timeline.inspect gives one back; {\"origin\"?: [x, y, z] (numbers or length expressions; default: the world origin), \"dir\": [x, y, z]}, which the revolve follows when parameters change; or an edge or face of a body ({\"edge\": [x, y, z]} or {\"face\": [x, y, z]}, a point on a straight or circular edge, or on a cylinder, cone or torus face, or as saved: {\"type\": \"edge\" or \"face\", \"at\", \"name\"?}), about whose axis it turns, followed as the model changes.",
            "anyOf": [
                {"type": "string"},
                {"type": "object", "properties": {"type": {"enum": ["sketch_axis"]}, "axis": {"enum": ["x", "y"]}}, "required": ["type", "axis"], "not": model_pick},
                {"type": "object", "properties": {"type": {"enum": ["world"]}, "axis": {"enum": ["X", "Y", "Z"]}}, "required": ["type", "axis"], "not": model_pick},
                {
                    "type": "object",
                    "properties": {"sketch": id_or_name, "curve": {"type": "string"}},
                    "required": ["curve"],
                    "not": model_or_coordinate_axis
                },
                {
                    "type": "object",
                    "properties": {"origin": origin, "dir": direction},
                    "required": ["dir"],
                    "not": model_or_coordinate_axis
                },
                picked_at("face", &point),
                picked_at("edge", &point),
                {"type": "object", "properties": {"type": {"enum": ["edge", "face"]}}, "required": ["type"]}
            ]
        })
    }
}

/// Revolve's `direction`: `symmetric` or `positive` (any case, not trimmed); the command reads
/// which from the text, and refuses every other value, `null` aside, whatever the parameter check.
#[derive(Clone, Debug, PartialEq)]
pub struct RevolveDirection;

impl<'de> Deserialize<'de> for RevolveDirection {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::String(s) if s.eq_ignore_ascii_case("symmetric") || s.eq_ignore_ascii_case("positive") => Ok(RevolveDirection),
            _ => Err(D::Error::custom("must be symmetric or positive")),
        }
    }
}

impl JsonSchema for RevolveDirection {
    fn schema_name() -> Cow<'static, str> {
        "RevolveDirection".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        enum_schema(
            &["symmetric", "positive"],
            "symmetric: the angle is split either side of the sketch plane, whichever way the axis points. The same as `symmetric: true`. positive: the angle turns one way, the same as no direction. Matching ignores case.",
        )
    }
}

/// Revolve's angular start, as the handler reads `convention` (serde, case-sensitive).
#[derive(Clone, Debug, PartialEq)]
pub struct RevolveConventionParam(pub solidcraft_doc::RevolveConvention);

impl<'de> Deserialize<'de> for RevolveConventionParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        serde_json::from_value(Value::deserialize(d)?)
            .map(RevolveConventionParam)
            .map_err(|_| D::Error::custom("must be sketch_normal or legacy_axis_start"))
    }
}

impl JsonSchema for RevolveConventionParam {
    fn schema_name() -> Cow<'static, str> {
        "RevolveConvention".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        enum_schema(
            &["sketch_normal", "legacy_axis_start"],
            "sketch_normal (the default): the angle is measured from the sketch plane, turning about the axis as the sketch's normal sweeps. legacy_axis_start keeps the angular start older designs had.",
        )
    }
}

/// A construction plane's name, which `features::check_plane_name` refuses when it names an
/// origin plane. Strict gives the same message but names the command that was called, where the
/// handler (`add_feature`, which isn't given it) says `construct.plane`.
#[derive(Clone, Debug, PartialEq)]
pub struct PlaneName(pub String);

impl<'de> Deserialize<'de> for PlaneName {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::String(name) => match crate::cmd::plane_name_problem(&name) {
                Some(why) => Err(D::Error::custom(whole(why))),
                None => Ok(PlaneName(name)),
            },
            _ => Err(D::Error::custom("must be text")),
        }
    }
}

impl JsonSchema for PlaneName {
    fn schema_name() -> Cow<'static, str> {
        "PlaneName".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        // The schema can't say which names are refused: a pattern would need a lookahead, which
        // not every validator has.
        json_schema!({
            "description": "The plane's name in the timeline: not XY, XZ, YZ, Top, Front or Right (any case, with or without spaces around it), which name the origin planes.",
            "type": "string"
        })
    }
}

/// The keys `features::add_feature` reads that a construction axis or point takes besides its
/// references, flattened into its parameters with [`feature_common`]. Not [`FeatureCommon`]: it
/// makes no body, so `body_name` and `body_names` would do nothing. `participants` stays because
/// `timeline.redefine` passes a feature's own back.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, JsonSchema)]
pub struct ConstructionCommon {
    /// The feature's name in the timeline.
    #[serde(default)]
    pub name: Option<String>,
    /// The bodies taking part, which every feature records; each an existing body or `*`. A
    /// construction feature changes no body, whatever this lists.
    #[serde(default)]
    pub participants: Option<StringList>,
}

/// [`ConstructionCommon`] for a construction plane, whose name may not name an origin plane.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, JsonSchema)]
pub struct PlaneCommon {
    /// Optional local origin, axis alignment, offsets and rotations on the support.
    #[serde(default)]
    pub attachment: Option<super::construct::AttachmentParams>,
    #[serde(default)]
    pub name: Option<PlaneName>,
    /// The bodies taking part, which every feature records; each an existing body or `*`. A
    /// construction feature changes no body, whatever this lists.
    #[serde(default)]
    pub participants: Option<StringList>,
    /// Reverse normal (#30164): the plane, in the same place, faces the other way (its normal and
    /// y axis reversed), so a sketch on it turns over and an offset plane from it goes to the
    /// other side. Default false.
    #[serde(default)]
    pub reverse: Option<bool>,
}

/// [`ConstructionCommon`] for a construction axis, which can be reversed.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, JsonSchema)]
pub struct AxisCommon {
    /// The feature's name in the timeline.
    #[serde(default)]
    pub name: Option<String>,
    /// The bodies taking part, which every feature records; each an existing body or `*`. A
    /// construction feature changes no body, whatever this lists.
    #[serde(default)]
    pub participants: Option<StringList>,
    /// Reverse direction (#30164): the axis points the other way, so a circular pattern or a
    /// plane at an angle about it turns the other way; a revolve keeps its own direction option.
    /// Default false.
    #[serde(default)]
    pub reverse: Option<bool>,
}

/// The keys `features::add_feature` reads for every feature command, whatever else it takes:
/// the feature's name, the new bodies' names and the bodies taking part. A feature command's
/// parameters include it with
///
/// ```ignore
/// #[serde(flatten, deserialize_with = "feature_common")]
/// pub common: FeatureCommon,
/// ```
///
/// Two keys `add_feature` also reads aren't here. `targets` it reads only for primitives; the
/// other commands that read it are the ones that combine bodies. `operation` it reads for every
/// feature (a cut where the active component has no bodies takes part in all of them), but only
/// the commands that combine bodies take one; those declare it with their own type
/// ([`OperationParam`] or [`ExtrudeOperation`]), and for the rest it is a caller's mistake.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, JsonSchema)]
pub struct FeatureCommon {
    /// The feature's name in the timeline.
    #[serde(default)]
    pub name: Option<String>,
    /// The new body's name.
    #[serde(default)]
    pub body_name: Option<String>,
    /// Names for the new bodies, in order.
    #[serde(default)]
    pub body_names: Option<StringList>,
    /// The bodies taking part, each an existing body or `*`; what that changes depends on the
    /// feature.
    #[serde(default)]
    pub participants: Option<StringList>,
}

/// Deserializes a flattened [`FeatureCommon`] (or [`ConstructionCommon`], [`PlaneCommon`]) from
/// the keys the parent doesn't take, and reports a problem as if its fields were the parent's
/// own, with the key in the message and in the issue's path (serde's flatten otherwise loses the
/// key). serde reads a flattened field after all the parent's own, so its problems come after
/// theirs, including a missing key.
pub fn feature_common<'de, D: Deserializer<'de>, T: serde::de::DeserializeOwned>(d: D) -> Result<T, D::Error> {
    let v = Value::deserialize(d)?;
    super::path_de::deserialize_value(&v).map_err(|e| D::Error::custom(super::check::located(&e)))
}

/// Deserializes any flattened part of a contract as [`feature_common`] does `FeatureCommon`:
/// its problems name their keys as the parent's own would.
pub fn flattened<'de, D: Deserializer<'de>, T: serde::de::DeserializeOwned>(d: D) -> Result<T, D::Error> {
    feature_common(d)
}
