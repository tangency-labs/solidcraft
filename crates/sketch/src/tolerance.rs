//! A dimension's tolerance and its role (RFC 0025, §4.3): one type for every dimension, so a sketch
//! dimension, a 3D annotation (a driven dimension on an annotation plane) and a drawing dimension
//! carry the same tolerance and the same rules. Drawings save it unchanged
//! (`drawing::dimension::DimensionTolerance` is this type).
//!
//! Deviations and limits are in internal units: model millimetres for a length, radians for an
//! angle.

use serde::{Deserialize, Serialize};

pub use crate::fit_limits::{Deviations, NoLimits, fit_deviations};

/// The largest deviation a tolerance may give, in internal units.
pub const MAX_DEVIATION: f64 = 1e6;
/// The largest limit a tolerance may give, in internal units: the largest number a design saves.
pub const MAX_LIMIT: f64 = 1e9;
/// The most features one dimension may count (`4×`).
pub const MAX_COUNT: u32 = 10_000;

/// A tolerance or ISO 286 fit code on a single dimension (#26390).
#[derive(Clone, Debug, PartialEq)]
pub enum DimensionTolerance {
    /// Deviations from the nominal: `+plus` above and `-minus` below.
    /// Equal positive deviations (`plus == minus`) display as `±deviation`;
    /// unequal deviations stack `+upper` over `-lower`.
    PlusMinus { plus: f64, minus: f64 },
    /// Absolute upper and lower limits, e.g. `20.1` over `19.9`.
    Limits { upper: f64, lower: f64 },
    /// An ISO 286 fit code, e.g. `H7`.
    Fit { fit: String },
}

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum DimensionToleranceWire {
    PlusMinus(PlusMinusWire),
    Limits(LimitsWire),
    Fit(FitWire),
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PlusMinusWire {
    plus: f64,
    minus: f64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LimitsWire {
    upper: f64,
    lower: f64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FitWire {
    fit: String,
}

impl Serialize for DimensionTolerance {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let wire = match self {
            DimensionTolerance::PlusMinus { plus, minus } => DimensionToleranceWire::PlusMinus(PlusMinusWire { plus: *plus, minus: *minus }),
            DimensionTolerance::Limits { upper, lower } => DimensionToleranceWire::Limits(LimitsWire { upper: *upper, lower: *lower }),
            DimensionTolerance::Fit { fit } => DimensionToleranceWire::Fit(FitWire { fit: fit.clone() }),
        };
        wire.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for DimensionTolerance {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        match DimensionToleranceWire::deserialize(deserializer)? {
            DimensionToleranceWire::PlusMinus(w) => Ok(DimensionTolerance::PlusMinus { plus: w.plus, minus: w.minus }),
            DimensionToleranceWire::Limits(w) => Ok(DimensionTolerance::Limits { upper: w.upper, lower: w.lower }),
            DimensionToleranceWire::Fit(w) => Ok(DimensionTolerance::Fit { fit: w.fit }),
        }
    }
}

impl DimensionTolerance {
    /// Checks this tolerance's numbers or fit code for a dimension that measures an angle when
    /// `is_angle` is true: why not, in a sentence.
    pub fn validate(&self, is_angle: bool) -> Result<(), String> {
        match self {
            DimensionTolerance::PlusMinus { plus, minus } => {
                if !plus.is_finite() || !minus.is_finite() {
                    return Err("tolerance deviations must be finite".into());
                }
                if *plus <= -*minus {
                    return Err(
                        "upper deviation (+plus) must be greater than lower deviation (-minus); for symmetric ±d use {plus: d, minus: d}".into()
                    );
                }
                for (v, name) in [(*plus, "upper"), (-*minus, "lower")] {
                    if v.abs() > MAX_DEVIATION {
                        return Err(format!("{name} deviation magnitude must be at most 1e6"));
                    }
                }
                Ok(())
            }
            DimensionTolerance::Limits { upper, lower } => {
                if !upper.is_finite() || !lower.is_finite() {
                    return Err("tolerance limits must be finite".into());
                }
                if upper.abs() > MAX_LIMIT || lower.abs() > MAX_LIMIT {
                    return Err(format!("tolerance limits must be at most {MAX_LIMIT} in magnitude"));
                }
                if upper <= lower {
                    return Err("upper limit must be greater than lower limit".into());
                }
                Ok(())
            }
            DimensionTolerance::Fit { fit } => {
                if is_angle {
                    return Err("an angle dimension cannot have an ISO fit code".into());
                }
                if !valid_fit(fit) {
                    return Err("fit class must have a permitted all-upper-case or all-lower-case letter code and grade 01, 0 or 1–18".into());
                }
                Ok(())
            }
        }
    }
}

impl DimensionTolerance {
    /// This tolerance of a dimension of `value`, for where the same size reads `shown`: without its
    /// sign, or an angle less a half turn (a sketch's 210° between lines 30° apart). Limits move with
    /// the value, and without the sign what was above it is below: -30° +1°/-2° is 30° +2°/-1°, and
    /// 210° within 211° and 209° is 30° within 31° and 29°. A fit is the size's, however it reads.
    #[must_use]
    pub fn beside(&self, value: f64, shown: f64) -> DimensionTolerance {
        let moved = shown - value.abs();
        match *self {
            DimensionTolerance::PlusMinus { plus, minus } if value < 0.0 => DimensionTolerance::PlusMinus { plus: minus, minus: plus },
            DimensionTolerance::Limits { upper, lower } if value < 0.0 => DimensionTolerance::Limits { upper: moved - lower, lower: moved - upper },
            DimensionTolerance::Limits { upper, lower } => DimensionTolerance::Limits { upper: upper + moved, lower: lower + moved },
            _ => self.clone(),
        }
    }

    /// What follows a dimension's value on screen: ` ±0.05`, ` +0.1/−0.05`, ` +0.1/+0.05`, ` H7`, or limits as
    /// ` (20.1/19.9)`. `shown` turns an internal value into the shown unit (mm to the design's unit,
    /// radians to degrees). Numbers keep at most four decimals, and a negative one has a minus sign
    /// (U+2212), as on a drawing: the text is to be read, never parsed or saved.
    pub fn suffix(&self, shown: impl Fn(f64) -> f64) -> String {
        let n = |v: f64| {
            let r = (shown(v) * 1e4).round() / 1e4;
            if r == 0.0 {
                "0".to_owned()
            } else if r < 0.0 {
                format!("−{}", -r)
            } else {
                format!("{r}")
            }
        };
        match self {
            DimensionTolerance::PlusMinus { plus, minus } if plus == minus => format!(" ±{}", n(*plus)),
            // The upper deviation is `plus` and the lower `-minus`, each with its own sign: an
            // upper and lower deviation both above the nominal read ` +0.1/+0.05`.
            DimensionTolerance::PlusMinus { plus, minus } => {
                let signed = |v: f64| match n(v.abs()) {
                    zero if zero == "0" => zero,
                    m if v < 0.0 => format!("−{m}"),
                    m => format!("+{m}"),
                };
                format!(" {}/{}", signed(*plus), signed(-*minus))
            }
            DimensionTolerance::Limits { upper, lower } => format!(" ({}/{})", n(*upper), n(*lower)),
            DimensionTolerance::Fit { fit } => format!(" {fit}"),
        }
    }
}

/// What a dimension is beside its value (ISO 129-1, ASME Y14.5): a normal one, an auxiliary
/// (reference) one shown in parentheses, or an exact (basic, theoretically exact) one shown in a box,
/// as a frame's true-position dimensions are. Auxiliary and exact dimensions take no tolerance.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DimensionRole {
    #[default]
    Normal,
    Auxiliary,
    Exact,
}

impl DimensionRole {
    pub fn is_normal(&self) -> bool {
        *self == DimensionRole::Normal
    }
}

/// Whether a dimension in `role` may carry `tolerance`, and how many features it may count: why
/// not, in a sentence.
pub fn check_annotation(role: DimensionRole, tolerance: Option<&DimensionTolerance>, count: Option<u32>, is_angle: bool) -> Result<(), String> {
    if let Some(tolerance) = tolerance {
        if !role.is_normal() {
            return Err("an auxiliary or exact dimension takes no tolerance".into());
        }
        tolerance.validate(is_angle)?;
    }
    if let Some(count) = count
        && !(2..=MAX_COUNT).contains(&count)
    {
        return Err(format!("a dimension counts 2 to {MAX_COUNT} features"));
    }
    Ok(())
}

/// Whether `class` is an ISO 286 fit code: a permitted letter code in one case, and grade 01, 0 or
/// 1 to 18.
pub fn valid_fit(class: &str) -> bool {
    fit_code(class).is_some()
}

/// An ISO 286 fit code taken apart.
pub(crate) struct FitCode {
    /// The letter code in lower case.
    pub letters: String,
    /// Whether it was in upper case: a hole's class, not a shaft's.
    pub hole: bool,
    /// The grade; -1 is the grade written 01, the one finer than 0.
    pub grade: i32,
}

/// `class` taken apart, or `None` when it isn't an ISO 286 fit code (see `valid_fit`).
pub(crate) fn fit_code(class: &str) -> Option<FitCode> {
    // The longest accepted code is two ASCII letters and a two-digit grade.
    // Refuse hostile strings before allocating or scanning their contents.
    if class.len() > 4 {
        return None;
    }
    let code = class.trim_end_matches(|c: char| c.is_ascii_digit());
    let letters = code.to_ascii_lowercase();
    let hole = code == code.to_ascii_uppercase();
    let permitted = matches!(
        letters.as_str(),
        "a" | "b"
            | "c"
            | "cd"
            | "d"
            | "e"
            | "ef"
            | "f"
            | "fg"
            | "g"
            | "h"
            | "j"
            | "js"
            | "k"
            | "m"
            | "n"
            | "p"
            | "r"
            | "s"
            | "t"
            | "u"
            | "v"
            | "x"
            | "y"
            | "z"
            | "za"
            | "zb"
            | "zc"
    );
    if !permitted || !(hole || code == letters) {
        return None;
    }
    let grade = match class.get(code.len()..)? {
        "01" => -1,
        digits if digits.len() > 1 && digits.starts_with('0') => return None,
        digits => digits.parse().ok().filter(|grade| (0..=18).contains(grade))?,
    };
    Some(FitCode { letters, hole, grade })
}
