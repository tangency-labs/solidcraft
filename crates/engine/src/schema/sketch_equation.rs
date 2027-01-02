//! Contracts and result types for the commands in `cmd/sketch_equation.rs`.

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Deserializer, Serialize, de::Error as _};
use serde_json::Value;

use super::types::{SketchRef, present};

/// A formula or a range end: an expression (text) or a number.
#[derive(Clone, Debug, PartialEq)]
pub struct Formula(pub String);

impl<'de> Deserialize<'de> for Formula {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::String(s) if !s.trim().is_empty() => Ok(Formula(s)),
            Value::Number(n) => match n.as_f64().and_then(crate::params::finite) {
                Some(v) => Ok(Formula(format!("{v}"))),
                None => Err(D::Error::custom("must be a finite number")),
            },
            _ => Err(D::Error::custom("must be a formula (a string) or a number")),
        }
    }
}

impl JsonSchema for Formula {
    fn schema_name() -> Cow<'static, str> {
        "Formula".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "A number or formula. With law, use local coefficients and numeric range limits. Otherwise use the design's expressions and parameters.",
            "anyOf": [
                {"type": "number", "exclusiveMinimum": -1e9, "exclusiveMaximum": 1e9},
                {"type": "string", "minLength": 1, "maxLength": 1024, "pattern": "\\S"}
            ]
        })
    }
}

/// How far (mm) the curve may stray from its formulas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tolerance(pub f64);

impl<'de> Deserialize<'de> for Tolerance {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Value::deserialize(d)?
            .as_f64()
            .filter(|t| t.is_finite() && (1e-4..=10.0).contains(t))
            .map(Tolerance)
            .ok_or_else(|| D::Error::custom("must be a number of mm from 0.0001 to 10"))
    }
}

impl JsonSchema for Tolerance {
    fn schema_name() -> Cow<'static, str> {
        "EquationTolerance".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "Maximum deviation in mm from 0.0001 to 10. Defaults to 0.005 for Law Curve and 0.01 otherwise.",
            "type": "number",
            "minimum": 0.0001,
            "maximum": 10.0
        })
    }
}

/// What the curve's variable is in its formulas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VariableUnitParam(pub solidcraft_sketch::VariableUnit);

impl<'de> Deserialize<'de> for VariableUnitParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Value::deserialize(d)?
            .as_str()
            .and_then(solidcraft_sketch::VariableUnit::parse)
            .map(VariableUnitParam)
            .ok_or_else(|| D::Error::custom("must be \"number\" or \"range\""))
    }
}

impl JsonSchema for VariableUnitParam {
    fn schema_name() -> Cow<'static, str> {
        "EquationVariableUnit".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "What the variable is in the formulas. \"number\": a plain number. \"range\": a length, as the range is; start and end must then both be lengths, or one a length and the other a plain number, which is in the design's unit. Default \"number\".",
            "type": "string",
            "enum": ["number", "range"]
        })
    }
}

/// What the curve's three formulas give (#35574).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CoordinatesParam(pub solidcraft_sketch::Coordinates);

impl<'de> Deserialize<'de> for CoordinatesParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Value::deserialize(d)?
            .as_str()
            .and_then(solidcraft_sketch::Coordinates::parse)
            .map(CoordinatesParam)
            .ok_or_else(|| D::Error::custom("must be \"cartesian\", \"cylindrical\" or \"spherical\""))
    }
}

impl JsonSchema for CoordinatesParam {
    fn schema_name() -> Cow<'static, str> {
        "EquationCoordinates".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "What the formulas give. \"cartesian\": x, y and z. \"cylindrical\": `x` is rho, the distance from the z axis; `y` is phi, the angle about it from x; `z` is the height, or left out for a plane curve in polar coordinates. \"spherical\": `x` is r, the distance from the origin; `y` is theta, the angle from the z axis; `z` is phi, the angle about it from x. A plain angle is in degrees. Default \"cartesian\".",
            "type": "string",
            "enum": ["cartesian", "cylindrical", "spherical"]
        })
    }
}

/// An equation curve's id.
#[derive(Clone, Debug, PartialEq)]
pub struct CurveId(pub String);

impl<'de> Deserialize<'de> for CurveId {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::String(s) => Ok(CurveId(s)),
            _ => Err(D::Error::custom("must be an equation curve's id")),
        }
    }
}

impl JsonSchema for CurveId {
    fn schema_name() -> Cow<'static, str> {
        "EquationCurveId".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "An equation curve's id (a curve id of the sketch).", "type": "string"})
    }
}

fn curve_law_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type":"object","additionalProperties":false,"required":["version"],
        "properties":{"version":{"const":"curve.v1"},"parameters":{"type":"array","maxItems":16,
            "items":{"type":"object","additionalProperties":false,"required":["name","value","bounds"],
                "properties":{"name":{"type":"string","minLength":1,"maxLength":1024},"value":{"type":"number"},
                    "bounds":{"type":"array","minItems":2,"maxItems":2,"items":{"type":"number"}}}}}}})
}

fn edit_law_schema(generator: &mut SchemaGenerator) -> Schema {
    let law = curve_law_schema(generator);
    json_schema!({"anyOf":[law, {"type":"null"}]})
}

/// Draw a curve from formulas: x(t) and y(t) over a range of t, or y = f(x) over a range of x;
/// with a `z` formula, a 3D curve of x(t), y(t) and z(t).
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct EquationCurveParams {
    /// Cartesian equations in mm and radians with local coefficients and numeric start < end.
    /// Supports sin, cos, exp, ln and sqrt. Omit for ordinary sketch formulas.
    #[serde(default)]
    #[schemars(schema_with = "curve_law_schema")]
    pub law: Option<solidcraft_sketch::CurveLaw>,
    /// x(t), a formula of t. Leave it out with `explicit: true`. For radians use
    /// `cos(t)` with law or `cos(t rad)` in ordinary sketch formulas.
    #[serde(default)]
    pub x: Option<Formula>,
    /// y(t), a formula of t; or f(x), a formula of x, with `explicit: true`. Required.
    /// Bare trig arguments use radians with law and degrees otherwise.
    #[serde(default)]
    pub y: Option<Formula>,
    /// z(t), a formula of t: the curve leaves the sketch plane and becomes a 3D curve, which
    /// needs the sketch's 3D Sketch option. The explicit form takes no `z`.
    #[serde(default)]
    pub z: Option<Formula>,
    /// What `x`, `y` and `z` give: x, y and z themselves, or distances and angles. The explicit
    /// form takes only "cartesian". Default "cartesian".
    #[serde(default)]
    pub coordinates: Option<CoordinatesParam>,
    /// The explicit form, y = f(x): `y` is a formula of x and `x` is left out. Default false.
    #[serde(default)]
    pub explicit: Option<bool>,
    /// Where the variable starts: a number, an angle (giving its number of radians), or a length
    /// (giving its number in the design's unit). Required.
    #[serde(default)]
    pub start: Option<Formula>,
    /// Where the variable ends, as `start`. Required.
    #[serde(default)]
    pub end: Option<Formula>,
    /// Maximum deviation in mm. Defaults to 0.005 for Law Curve and 0.01 otherwise.
    #[serde(default)]
    pub tolerance: Option<Tolerance>,
    /// What the variable is in the formulas. Default "number".
    #[serde(default)]
    pub variable_unit: Option<VariableUnitParam>,
    /// Make it construction geometry. Default false.
    #[serde(default)]
    pub construction: Option<bool>,
    /// The sketch (default: the one being edited).
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "SketchRef")]
    pub sketch: Option<SketchRef>,
}

/// Change an equation curve's formulas, range or tolerance.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct EquationEditParams {
    /// Replace the curve.v1 coefficients. Omit to keep the current law or pass null for ordinary sketch formulas.
    #[serde(default)]
    #[schemars(schema_with = "edit_law_schema")]
    pub law: Option<solidcraft_sketch::CurveLaw>,
    /// The equation curve. Required.
    #[serde(default)]
    pub curve: Option<CurveId>,
    /// x(t). Kept when left out; `explicit: true` drops it.
    #[serde(default)]
    pub x: Option<Formula>,
    /// y(t), or f(x) for an explicit curve. Kept when left out.
    #[serde(default)]
    pub y: Option<Formula>,
    /// z(t): the curve is a 3D curve (of x(t), y(t) and z(t)). Kept when left out; `explicit:
    /// true` drops it, the explicit form being a plane curve.
    #[serde(default)]
    pub z: Option<Formula>,
    /// What `x`, `y` and `z` give. Kept when left out; `explicit: true` makes it "cartesian".
    #[serde(default)]
    pub coordinates: Option<CoordinatesParam>,
    /// The explicit form, y = f(x). Kept when left out; false needs `x` (given or kept).
    #[serde(default)]
    pub explicit: Option<bool>,
    /// Where the variable starts. Kept when left out.
    #[serde(default)]
    pub start: Option<Formula>,
    /// Where the variable ends. Kept when left out.
    #[serde(default)]
    pub end: Option<Formula>,
    /// How far (mm) the curve may stray from its formulas. Kept when left out.
    #[serde(default)]
    pub tolerance: Option<Tolerance>,
    /// What the variable is in the formulas. Kept when left out.
    #[serde(default)]
    pub variable_unit: Option<VariableUnitParam>,
    /// The sketch (default: the one being edited).
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "SketchRef")]
    pub sketch: Option<SketchRef>,
}

/// What `sketch.equation_curve` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct EquationCurveResult {
    /// The new curve's id, as a list (as other drawing commands return it).
    pub curves: Vec<String>,
    /// The new curve's id.
    pub curve: String,
    /// How many points the spline goes through (a closed curve's start counted once), or how many
    /// fit points a 3D curve is drawn through.
    pub points: usize,
    /// The curve ends where it starts and closes smoothly there.
    pub closed: bool,
    /// The largest distance (mm) found between the spline and the formulas.
    pub deviation: f64,
    /// The sketch's solve: `{solved, dof}`.
    pub sketch: Value,
    /// What it added: `{points, curves, constraints, dimensions}`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<Value>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `sketch.equation_curve.edit` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct EquationEditResult {
    /// The curve's id: unchanged, unless the edit changed the curve between a plane curve and a
    /// 3D curve (giving `z` or `explicit: true`), which is a new curve of the sketch.
    pub curve: String,
    /// How many points the spline now goes through (a closed curve's start counted once), or how
    /// many fit points a 3D curve is drawn through.
    pub points: usize,
    /// The curve ends where it starts and closes smoothly there.
    pub closed: bool,
    /// The largest distance (mm) found between the spline and the formulas.
    pub deviation: f64,
    /// The sketch's solve: `{solved, dof}`.
    pub sketch: Value,
    /// What the edit added (the new points in between): `{points, curves, constraints, dimensions}`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<Value>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
