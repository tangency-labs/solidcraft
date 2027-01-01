//! Contract and result types of `inspect.cavity_openings` (`cmd/cavity_openings.rs`).
use super::types::LengthExpr;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct CavityOpeningsParams {
    /// Placed body name. Omit to check all visible bodies, 64 at most.
    pub body: Option<String>,
    /// The clear width a way out must have all along: a number in the design's length unit, or an
    /// expression. More than 0 and less than 1e6 mm. Default 4 mm. What a powder and a printer need
    /// is for their makers to say.
    #[serde(default)]
    pub min_opening: Option<LengthExpr>,
}

/// What is known of a cavity's way out.
#[derive(Clone, Copy, Debug, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CavityStatus {
    /// The body closes the cavity all round: nothing gets out.
    Sealed,
    /// It opens, but every way out is narrower than the chosen width.
    TooSmall,
    /// A ball of the chosen width gets out along some way. No proof that powder flows or that the
    /// cavity can be cleaned.
    WideEnough,
    /// It opens or may open, and the check could not tell whether the way out is wide enough.
    Unchecked,
}

/// The cavities of the checked bodies and the narrowest place on the widest way out of each.
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize)]
pub struct CavityOpeningsReport {
    pub min_opening_mm: f64,
    /// Open cavities without room for a ball of this diameter are not looked for. Sealed ones are
    /// listed whatever their size.
    pub smallest_cavity_mm: Option<f64>,
    /// Whether every body was checked whole and every cavity has a way out of the chosen width.
    /// A size check only: no proof that powder flows or that the part can be cleaned.
    pub passes: bool,
    pub cavities: Vec<CavityReport>,
    /// Bodies that were not checked, or not whole, with the reason.
    pub unchecked: Vec<UncheckedBody>,
    /// Whether every body asked for was checked whole. When false, cavities may be missing.
    pub complete: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// A cavity: a closed void, or an open hollow larger than its way out.
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize)]
pub struct CavityReport {
    /// The placed body name.
    pub body: String,
    pub status: CavityStatus,
    /// The middle of the largest ball found in the cavity, in world mm. Null for a sealed cavity
    /// too small to be measured.
    pub center_mm: Option<[f64; 3]>,
    /// That ball's diameter.
    pub ball_diameter_mm: Option<f64>,
    /// The narrowest place on the widest way out. Null for a sealed cavity, and where no way out
    /// was found.
    pub opening: Option<OpeningReport>,
    /// No ball wider than this gets out. Null when sealed or not known.
    pub at_most_mm: Option<f64>,
    /// The zero-based B-rep faces round a sealed cavity, as in `model.faces`.
    pub faces: Vec<usize>,
}

/// The narrowest place on the widest way out of a cavity.
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize)]
pub struct OpeningReport {
    /// Its middle, in world mm.
    pub center_mm: [f64; 3],
    /// The way out there, a unit vector.
    pub direction: [f64; 3],
    /// The diameter of the largest ball that passes, measured to a thousandth of `min_opening`.
    pub clear_width_mm: f64,
    /// A ball this wide gets out: the lower bound of the measurement.
    pub at_least_mm: f64,
}

/// A body that was not checked, or not whole.
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize)]
pub struct UncheckedBody {
    pub body: String,
    pub reason: String,
}
