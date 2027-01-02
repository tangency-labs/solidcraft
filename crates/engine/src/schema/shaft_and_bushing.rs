//! Contract and reply types for `inspect.shaft_and_bushing` (#36659), whose handler is in
//! `cmd/shaft_and_bushing.rs`: the reactions, bending and stresses of a round shaft on two
//! supports, and the pressure and sliding speed of a plain bushing, from values typed in or read
//! off the model. It changes nothing.

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::LengthExpr;

/// The units a quantity may be typed in, and what one of each is in the first one.
type Units = &'static [(&'static str, f64)];

const FORCE: Units = &[("N", 1.0), ("kN", 1e3), ("lbf", 4.448_221_615_260_5)];
const MOMENT: Units = &[
    ("N m", 1.0),
    ("N·m", 1.0),
    ("Nm", 1.0),
    ("N mm", 1e-3),
    ("N·mm", 1e-3),
    ("Nmm", 1e-3),
    ("kN m", 1e3),
    ("kN·m", 1e3),
    ("kNm", 1e3),
    ("lbf in", 0.112_984_829_027_616_7),
    ("lbf ft", 1.355_817_948_331_400_4),
];
const STRESS: Units = &[
    ("MPa", 1.0),
    ("N/mm²", 1.0),
    ("N/mm2", 1.0),
    ("Pa", 1e-6),
    ("kPa", 1e-3),
    ("GPa", 1e3),
    ("psi", 6.894_757_293_168_361e-3),
    ("ksi", 6.894_757_293_168_361),
];
const TURNING: Units = &[("rpm", 1.0), ("rev/min", 1.0), ("rev/s", 60.0), ("rad/s", 30.0 / std::f64::consts::PI)];
const SLIDING: Units = &[("m/s", 1.0), ("mm/s", 1e-3), ("m/min", 1.0 / 60.0), ("ft/min", 0.005_08)];

/// The largest size of a typed quantity in its first unit.
const MOST: f64 = 1e12;
/// The longest text of a typed quantity, in bytes.
const MAX_TEXT: usize = 64;

/// A quantity as typed: its value in the first of its units, and the text when it was one.
#[derive(Clone, Debug, PartialEq)]
pub struct Typed {
    pub value: f64,
    pub given: Option<String>,
}

fn typed<'de, D: Deserializer<'de>>(d: D, units: Units) -> Result<Typed, D::Error> {
    let names = || units.iter().map(|(name, _)| *name).collect::<Vec<_>>().join(", ");
    let first = units.first().map_or("", |(name, _)| *name);
    let wrong = || D::Error::custom(format!("must be a number (in {first}) or text with a unit such as \"5 {first}\"; the units are {}", names()));
    let (value, given) = match Value::deserialize(d)? {
        Value::Number(n) => (n.as_f64().ok_or_else(wrong)?, None),
        Value::String(text) if text.len() <= MAX_TEXT => {
            let bare = text.trim();
            let number = |t: &str| t.trim().parse::<f64>().ok();
            let read = number(bare).or_else(|| units.iter().find_map(|(name, size)| Some(number(bare.strip_suffix(name)?)? * size)));
            (read.ok_or_else(wrong)?, Some(bare.to_string()))
        }
        _ => return Err(wrong()),
    };
    if value.is_finite() && value.abs() <= MOST {
        Ok(Typed { value, given })
    } else {
        Err(D::Error::custom(format!("must be a number of {first} no larger than {MOST:e}")))
    }
}

fn typed_schema(what: &str, units: Units) -> Schema {
    let names = units.iter().map(|(name, _)| *name).collect::<Vec<_>>();
    let first = names.first().copied().unwrap_or_default();
    json_schema!({
        "description": format!("{what}: a number in {first}, or text with one of the units {}, such as \"5 {first}\".", names.join(", ")),
        "anyOf": [
            {"type": "number", "minimum": -MOST, "maximum": MOST},
            {"type": "string", "minLength": 1, "maxLength": MAX_TEXT, "pattern": format!("^\\s*[+-]?([0-9]+\\.?[0-9]*|\\.[0-9]+)([eE][+-]?[0-9]+)?\\s*({})?\\s*$", names.join("|"))}
        ]
    })
}

macro_rules! quantity {
    ($(#[$doc:meta])* $name:ident, $what:literal, $units:ident) => {
        $(#[$doc])*
        #[derive(Clone, Debug, PartialEq)]
        pub struct $name(pub Typed);

        impl $name {
            /// The unit its value is in.
            pub const UNIT: &'static str = $units[0].0;
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                typed(d, $units).map(Self)
            }
        }

        impl JsonSchema for $name {
            fn schema_name() -> Cow<'static, str> {
                stringify!($name).into()
            }
            fn json_schema(_: &mut SchemaGenerator) -> Schema {
                typed_schema($what, $units)
            }
        }
    };
}

quantity!(
    /// A force, held in N.
    ForceQuantity,
    "A force",
    FORCE
);
quantity!(
    /// A moment or torque, held in N·m.
    MomentQuantity,
    "A moment",
    MOMENT
);
quantity!(
    /// A stress or pressure, held in MPa.
    StressQuantity,
    "A stress or pressure",
    STRESS
);
quantity!(
    /// How fast something turns, held in turns a minute.
    TurningQuantity,
    "A speed of rotation",
    TURNING
);
quantity!(
    /// How fast one surface slides on another, held in m/s.
    SlidingQuantity,
    "A sliding speed",
    SLIDING
);

/// A cylindrical face of the design to measure, as `model.faces` lists it.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CylinderPick {
    /// The body's name.
    pub body: String,
    /// The face's index, or its name, which stays the same when other faces come and go.
    pub face: FaceKey,
}

/// A face's index or name.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum FaceKey {
    Index(usize),
    Name(String),
}

/// A diameter or length: typed in, or measured on a cylindrical face of the design.
#[derive(Clone, Debug, PartialEq)]
pub enum SizeParam {
    Typed(LengthExpr),
    Measured(CylinderPick),
}

impl<'de> Deserialize<'de> for SizeParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        if v.is_object() {
            return serde_json::from_value(v)
                .map(Self::Measured)
                .map_err(|e| D::Error::custom(format!("must be a length or {{body, face}} of a cylindrical face: {e}")));
        }
        serde_json::from_value(v).map(Self::Typed).map_err(D::Error::custom)
    }
}

impl JsonSchema for SizeParam {
    fn schema_name() -> Cow<'static, str> {
        "SizeParam".into()
    }
    fn json_schema(g: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "A length (a number in the design's length unit, or an expression), or {body, face} to measure it on a cylindrical face.",
            "anyOf": [g.subschema_for::<LengthExpr>(), g.subschema_for::<CylinderPick>()]
        })
    }
}

/// `inspect.shaft_and_bushing`: at least one of `shaft` and `bushing`. What is left out is named
/// in the reply, never assumed.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ShaftAndBushingParams {
    /// A straight shaft of one round section on two supports.
    pub shaft: Option<ShaftParams>,
    /// A plain bushing, or any journal in a bore.
    pub bushing: Option<BushingParams>,
    /// The `basis` of an earlier reply: `outdated` then says whether a value it was worked out
    /// from has changed since, in the call or in the model.
    pub previous: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ShaftParams {
    /// The outside diameter; measured, the diameter of an outside face.
    pub diameter: Option<SizeParam>,
    /// The diameter of a bore on the axis (default: solid); measured, the diameter of a hole.
    pub bore: Option<SizeParam>,
    /// Where the two supports are along the shaft, from any zero on its axis, in either order.
    pub supports: Option<[LengthExpr; 2]>,
    /// The one load across the shaft, with `supports`.
    pub load: Option<TransverseLoad>,
    /// The torque the shaft carries. Give 0 when it carries none: without it no equivalent stress
    /// is worked out.
    pub torque: Option<MomentQuantity>,
    /// What the equivalent stress may be, with every safety factor in it. Without it nothing is
    /// said about whether the shaft bears the load.
    pub allowable_stress: Option<StressQuantity>,
    /// How bending and torsion are taken as one stress (default `distortion_energy`).
    pub hypothesis: Option<Hypothesis>,
}

/// One load across the shaft.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TransverseLoad {
    /// Where it acts, on the same scale as `supports`; between them or beyond one.
    pub at: LengthExpr,
    /// The force; negative turns it round.
    pub force: ForceQuantity,
}

/// How a bending and a shear stress are taken as one stress to compare with the allowable one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Hypothesis {
    /// Energy of the change of shape (von Mises): √(σ² + 3τ²).
    #[default]
    DistortionEnergy,
    /// Greatest shear stress (Tresca): √(σ² + 4τ²).
    MaximumShear,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BushingParams {
    /// The load across the bushing, such as a reaction of the shaft.
    pub force: Option<ForceQuantity>,
    /// The diameter the shaft runs on.
    pub diameter: Option<SizeParam>,
    /// The length that carries; measured, how far the face reaches along its axis.
    pub length: Option<SizeParam>,
    /// How fast the shaft turns in the bushing, either way round; 0 at a standstill.
    pub speed: Option<TurningQuantity>,
    /// A number of revolutions to give as running hours at `speed`.
    pub revolutions: Option<f64>,
    /// What the mean pressure may be.
    pub allowable_pressure: Option<StressQuantity>,
    /// What the sliding speed may be.
    pub allowable_speed: Option<SlidingQuantity>,
}

/// How a value compares with the allowable one given for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LimitStatus {
    /// It is over the allowable value.
    OverAllowable,
    /// It was not compared: the value or the allowable value is missing.
    NotChecked,
    /// It is not over the allowable value.
    WithinAllowable,
}

/// Where a value comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ValueSource {
    /// Given in the call, as a number, a text with a unit or an expression.
    Typed,
    /// Read off a cylindrical face of the design as it is now.
    Measured,
}

/// One value the results are worked out from.
#[derive(Debug, Serialize, JsonSchema)]
pub struct InputUsed {
    /// Its place in the call, such as `shaft.diameter`.
    pub input: String,
    pub value: f64,
    /// The unit of `value`; empty for a plain number.
    pub unit: String,
    pub source: ValueSource,
    /// The text it was typed as, when it was one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub given: Option<String>,
    /// The face it was measured on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub measured_on: Option<MeasuredFace>,
}

/// The cylindrical face a value was measured on.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MeasuredFace {
    pub body: String,
    /// Its index in `model.faces` now.
    pub face: usize,
    /// Its name, when it has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Whether it is the wall of a hole.
    pub internal: bool,
}

/// What a support puts against the load.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Reaction {
    /// Where the support is, mm.
    pub at_mm: f64,
    /// N, positive against a positive load; negative where the support has to hold the other way.
    pub force_n: f64,
}

/// The shaft's results; those a value is missing for are left out and named in `not_calculated`.
#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct ShaftResult {
    /// In the order of `supports`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reactions: Option<Vec<Reaction>>,
    /// The bending moment of the greatest size, N·m: positive under a positive load between the
    /// supports, negative at a support the load is beyond.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_bending_moment_nm: Option<f64>,
    /// Where it is, mm on the scale of `supports`; left out when nothing bends the shaft.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_bending_at_mm: Option<f64>,
    /// `I = π(D⁴ − d⁴)/64` of the section, mm⁴.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub second_moment_mm4: Option<f64>,
    /// `σ = |M|·(D/2)/I` at the outside where the shaft bends most, MPa.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bending_stress_mpa: Option<f64>,
    /// `τ = |T|·(D/2)/(2I)` at the outside, MPa.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub torsion_stress_mpa: Option<f64>,
    /// Both as one stress by `hypothesis`, MPa.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub equivalent_stress_mpa: Option<f64>,
    pub hypothesis: Hypothesis,
}

/// The bushing's results; those a value is missing for are left out and named in
/// `not_calculated`.
#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct BushingResult {
    /// `diameter · length`, mm².
    #[serde(skip_serializing_if = "Option::is_none")]
    pub projected_area_mm2: Option<f64>,
    /// `|F|/(diameter · length)`, MPa.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pressure_mpa: Option<f64>,
    /// `π · diameter · speed`, m/s.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sliding_speed_m_s: Option<f64>,
    /// `revolutions / (60 · speed)`, h: how long they take, not how long the bushing lasts.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub running_hours: Option<f64>,
}

/// One result compared with the allowable value given for it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct LimitCheck {
    /// The result, such as `shaft.equivalent_stress_mpa`.
    pub result: String,
    pub status: LimitStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
    /// The allowable value, in the result's unit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allowable: Option<f64>,
    /// Why it was not compared.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

/// A result that is not there, or a question the check leaves open, and why.
#[derive(Debug, Serialize, JsonSchema)]
pub struct LeftOpen {
    /// The result (`bushing.running_hours`) or the question (`fatigue`).
    pub what: String,
    pub why: String,
}

/// The reply of `inspect.shaft_and_bushing`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ShaftAndBushingCheck {
    /// The worst of `checks`: `over_allowable` before `not_checked` before `within_allowable`.
    pub status: LimitStatus,
    /// Every value used, with its unit and where it comes from.
    pub inputs: Vec<InputUsed>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shaft: Option<ShaftResult>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bushing: Option<BushingResult>,
    pub checks: Vec<LimitCheck>,
    /// The results a value is missing for.
    pub not_calculated: Vec<LeftOpen>,
    /// What the formulas take for granted.
    pub assumptions: Vec<String>,
    /// What this check doesn't look at.
    pub not_checked: Vec<LeftOpen>,
    /// Stands for every value in `inputs` and the hypothesis: the same as long as they are.
    pub basis: String,
    /// With `previous`: whether that result was worked out from other values.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outdated: Option<bool>,
    /// What to look at in the measured faces.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
