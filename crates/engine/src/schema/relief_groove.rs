//! Contract and reply of `relief_groove.insert` (`cmd/relief_groove.rs`).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::features::FeatureResult;
use super::types::{FeatureCommon, LengthExpr, Point3, feature_common};

/// The form of relief groove.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
pub enum GrooveFormParam {
    /// A 15° runout, a flat floor and a round that meets the shoulder's face square: for a round face that is
    /// ground and a shoulder that is not.
    E,
    /// As E, with a recess `face_depth` deep in the shoulder's face, its flank 8° off it: for a round face and a
    /// shoulder that are both ground.
    F,
    /// A turning insert's shape with a 55° included angle (a 17.5° runout and flank), joined by the round.
    G,
    /// A turning insert's shape with a 60° included angle (a 15° runout and flank), joined by the round.
    H,
}

/// The column of the standard's table the size is chosen from.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum GrooveLoadParam {
    /// A shaft under a normal stress concentration.
    Normal,
    /// A shaft under higher fatigue loads: larger radii.
    Fatigue,
}

/// The standard the sizes come from, with its edition.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
pub enum GrooveStandardParam {
    /// ISO 18388:2016 (in Germany DIN EN ISO 18388:2020, which replaced DIN 509:2006).
    #[serde(rename = "iso_18388_2016")]
    Iso18388_2016,
}

/// The name the groove's designation starts with.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
pub enum GrooveDesignationParam {
    /// `DIN 509 - F 0.6 x 0.3`, the name most drawings use.
    #[serde(rename = "din_509")]
    Din509,
    /// `ISO 18388 - F 0.6 x 0.3`.
    #[serde(rename = "iso_18388")]
    Iso18388,
}

/// Cut a relief groove into a shaft where it meets a shoulder, so a grinding wheel or a turning tool runs out and
/// the shaft's round face and the shoulder's face can be finished up to the corner. The form is E, F, G or H of
/// ISO 18388 (DIN 509 is the name drawings use), the size its table's: by name, or with none the one the shaft's
/// diameter takes, chosen again at every rebuild. The Relief Groove is one feature in the History, cut again on
/// every rebuild, and its numbers stay parameters. Each number is a number or an expression, in the design's unit.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ReliefGrooveParams {
    /// A point on the round edge where the outside of the shaft meets the flat face of its shoulder.
    pub edge: Point3,
    /// The body the edge is on, where several bodies could hold it.
    #[serde(default)]
    pub body: Option<String>,
    /// The form (default E).
    #[serde(default)]
    pub form: Option<GrooveFormParam>,
    /// The column of the table the size is chosen from when none is named (default normal).
    #[serde(default)]
    pub load: Option<GrooveLoadParam>,
    /// The standard the sizes come from (default iso_18388_2016, the only one), saved with its edition.
    #[serde(default)]
    pub standard: Option<GrooveStandardParam>,
    /// The name the designation starts with (default din_509).
    #[serde(default)]
    pub designation: Option<GrooveDesignationParam>,
    /// The size by its radius and depth, such as `0.8x0.3`, `0.8 x 0.3` or `F 0.8 x 0.3` (a letter given is the
    /// form's), or `auto` (the default): the size the shaft's diameter takes, chosen again when the diameter
    /// changes, with a series 1 radius where the standard has one. A size given stays, with a warning that names
    /// the size for the diameter where it is not that one.
    #[serde(default)]
    pub size: Option<String>,
    /// The radius of the groove's round (r), instead of the size's.
    #[serde(default)]
    pub radius: Option<LengthExpr>,
    /// The depth of the groove under the shaft's round face (t1), instead of the size's.
    #[serde(default)]
    pub depth: Option<LengthExpr>,
    /// The width of the groove along the shaft (f), instead of the size's. Forms E and F only.
    #[serde(default)]
    pub width: Option<LengthExpr>,
    /// The depth the groove cuts into the shoulder's face (t2), instead of the size's. Forms F, G and H only.
    #[serde(default)]
    pub face_depth: Option<LengthExpr>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// The diameters a size is for.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DiameterRange {
    /// The size is for shafts over this diameter...
    pub over: f64,
    /// ...and up to and including this one; `null` for the largest size of a column.
    pub up_to: Option<f64>,
}

/// The numbers of a Relief Groove, as its reply carries them (mm).
#[derive(Debug, Serialize, JsonSchema)]
pub struct ReliefGrooveNumbers {
    /// `DIN 509 - F 0.6 x 0.3`: the groove's designation; `null` where the groove is not a size of the table as
    /// the table gives it (a number given instead of the size's).
    pub designation: Option<String>,
    /// The standard the sizes come from.
    pub standard: GrooveStandardParam,
    /// The standard and its edition, as a drawing cites it: `ISO 18388:2016`.
    pub standard_edition: String,
    /// The form.
    pub form: GrooveFormParam,
    /// The size's name (`0.8x0.3`); `null` where every number is given.
    pub size: Option<String>,
    /// The size's radius series: 1, which the standard prefers, or 2; `null` with no size.
    pub series: Option<u8>,
    /// The column the size is in: a named size's own, else the one asked for.
    pub load: GrooveLoadParam,
    /// The diameter of the shaft's round face (d).
    pub shaft_diameter: f64,
    /// The diameters the size is for; `null` with no size.
    pub diameter_range: Option<DiameterRange>,
    /// The radius of the groove's round (r).
    pub radius: f64,
    /// The depth under the shaft's round face (t1).
    pub depth: f64,
    /// The width along the shaft (f): the size's for E and F, what the insert's shape comes to for G and H.
    pub width: f64,
    /// The depth into the shoulder's face (t2); `null` for form E.
    pub face_depth: Option<f64>,
    /// The height of the recess in the shoulder's face (g), from the groove's floor; `null` for form E.
    pub face_height: Option<f64>,
    /// How far the groove's round rises above the shaft's round face on the shoulder's face: material the groove
    /// adds, which the mating hub clears with a chamfer.
    pub rise: f64,
    /// The least chamfer of the mating hub (a, the standard's table 3); `null` where the groove is not a size of
    /// the table.
    pub mating_chamfer: Option<f64>,
    /// What is built anyway but deserves a look: a size given for a shaft it is not for, a series 2 radius, a
    /// round that rises above the shaft. `warning` carries them too.
    pub warnings: Vec<String>,
}

/// What `relief_groove.insert` returns: a feature command's reply (the one Relief Groove feature and the body it
/// changed), together with the groove's numbers. A missing or invalid shoulder edge returns `BadParams` before
/// any feature is created (regardless of `Session::set_keep_failed_features`), so every successful reply carries
/// the groove's numbers.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ReliefGrooveAdded {
    #[serde(flatten)]
    pub feature: FeatureResult,
    #[serde(flatten)]
    pub numbers: ReliefGrooveNumbers,
}
