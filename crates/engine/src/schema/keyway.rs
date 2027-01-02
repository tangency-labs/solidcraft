//! Contract and reply of `keyway.insert` (`cmd/keyway.rs`).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::features::FeatureResult;
use super::types::{AngleExpr, FeatureCommon, LengthExpr, Point3, feature_common};

/// The standard the key sizes come from.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
pub enum KeyStandardParam {
    /// DIN 6885-1 parallel keys, the same sizes as ISO/R 773 and BS 4235-1: shafts over 6 mm and up to 500 mm.
    #[serde(rename = "din6885_1")]
    Din6885Part1,
}

/// How the ends of the keyseat in the shaft are made.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum KeyEndsParam {
    /// Both ends round, a half circle of the keyseat's width: the seat of a key with round ends.
    Rounded,
    /// Both ends square: the seat of a key with square ends.
    Square,
    /// It runs out of the shaft at the end it starts from (`offset` 0); the far end round.
    OpenStart,
    /// It runs out of the shaft at the far end (`offset` and `length` reach it); the end it starts from round.
    OpenEnd,
    /// It runs the whole round face and out of both ends (no `length` or `offset`).
    Through,
}

/// Which of the size's hub depths the keyway takes.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HubFitParam {
    /// The deeper keyway: the key slides into the hub with a clearance over its back.
    Clearance,
    /// The shallower keyway: the key is driven in tight, with an interference over its back.
    Interference,
}

/// Cut a parallel key's seat into a picked shaft (the keyseat), its slot into a picked bore (the keyway), or
/// both with one size and one angle. The size is DIN 6885-1's: by name, or with none the one the shaft's
/// diameter takes (the bore's where no shaft is picked), chosen again at every rebuild. The Keyway is one
/// feature in the History, cut again on every rebuild, and its numbers stay parameters. Angle 0 is a Shaft
/// Spline's (on +X for a shaft along Z), from the world axes. Each number is a number or an expression:
/// lengths in the design's unit, the angle in degrees.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct KeywayParams {
    /// A point on the outside of the shaft the keyseat is cut into.
    #[serde(default)]
    pub shaft_face: Option<Point3>,
    /// A point on the face the keyseat starts from: the shaft's end, a shoulder, a chamfer. It starts at the end
    /// of the shaft's round face nearest it. Only with `shaft_face`. Left out, it starts at the end nearest
    /// `shaft_face`, and that end is stored as the start.
    #[serde(default)]
    pub shaft_start: Option<Point3>,
    /// A point on the bore the keyway is cut into. The keyway runs the whole bore.
    #[serde(default)]
    pub bore_face: Option<Point3>,
    /// The standard the sizes come from (default din6885_1, the only one).
    #[serde(default)]
    pub standard: Option<KeyStandardParam>,
    /// The size by its width and height, such as `8x7`, or `auto` (the default): the size the diameter takes,
    /// chosen again when the diameter changes. A size given stays, with a warning that names the size for the
    /// diameter where it is not that one.
    #[serde(default)]
    pub size: Option<String>,
    /// The width of both slots, instead of the size's.
    #[serde(default)]
    pub width: Option<LengthExpr>,
    /// The depth of the keyseat in from the shaft's surface (t1), instead of the size's. Only with `shaft_face`.
    #[serde(default)]
    pub shaft_depth: Option<LengthExpr>,
    /// The depth of the keyway out from the bore (t2), instead of the size's. Only with `bore_face`.
    #[serde(default)]
    pub hub_depth: Option<LengthExpr>,
    /// How far the keyseat runs along the shaft. Required with `shaft_face`, but for `through` ends.
    #[serde(default)]
    pub length: Option<LengthExpr>,
    /// How far from the end it starts from the keyseat starts (default 0). Only with `shaft_face`.
    #[serde(default)]
    pub offset: Option<LengthExpr>,
    /// Where the slots are about the axis, counter-clockwise from angle 0 (default 0).
    #[serde(default)]
    pub angle: Option<AngleExpr>,
    /// How the keyseat's ends are made (default rounded). Only with `shaft_face`.
    #[serde(default)]
    pub ends: Option<KeyEndsParam>,
    /// Which of the size's hub depths the keyway takes (default clearance). Only with `bore_face`.
    #[serde(default)]
    pub hub_fit: Option<HubFitParam>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// The numbers of a Keyway, as its reply carries them (mm).
#[derive(Debug, Serialize, JsonSchema)]
pub struct KeywayNumbers {
    /// The standard the size comes from.
    pub standard: KeyStandardParam,
    /// The size's name (`6x6`); `null` where the width and the depths are all given.
    pub size: Option<String>,
    /// The diameters the size is for: over the first and up to the second; `null` with no size.
    pub size_range: Option<[f64; 2]>,
    /// The diameter the key is sized for: the shaft's, else the bore's.
    pub diameter: f64,
    /// The width of both slots (b).
    pub width: f64,
    /// The key's height (h); `null` with no size.
    pub key_height: Option<f64>,
    /// The depth of the keyseat in from the shaft's surface (t1); `null` where it is neither the size's nor given.
    pub shaft_depth: Option<f64>,
    /// The depth of the keyway out from the bore (t2), for the hub fit asked for; `null` where it is neither the
    /// size's nor given.
    pub hub_depth: Option<f64>,
    /// How far the keyseat runs along the shaft; `null` with no shaft.
    pub length: Option<f64>,
    /// What is built anyway but deserves a look: a size given for a shaft it is not for, a length no key is made
    /// in, a shaft and a bore of different diameters. `warning` carries them too.
    pub warnings: Vec<String>,
}

/// What `keyway.insert` returns: a feature command's reply (the one Keyway feature and the bodies it changed),
/// with the Keyway's numbers (omitted only when the feature was kept in a failed state via
/// `Session::set_keep_failed_features` because a picked face was not found).
#[derive(Debug, Serialize, JsonSchema)]
pub struct KeywayAdded {
    #[serde(flatten)]
    pub feature: FeatureResult,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    pub numbers: Option<KeywayNumbers>,
}
