//! Command contracts for the frame cut list: the pieces a saw cuts for the Frame Members.
use super::edit::FeatureRef;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CutListParams {
    /// One Frame Member (id or name); every Frame Member when left out.
    #[serde(default)]
    pub feature: Option<FeatureRef>,
}

#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct CutListResult {
    /// One row per set of pieces cut alike, longest first.
    pub rows: Vec<CutRow>,
    /// Frame member bodies left off the rows, with why.
    pub left_out: Vec<LeftOutPiece>,
    /// Pieces on the rows.
    pub total_pieces: usize,
}

/// Pieces cut alike from a length of one profile. A coped or fitted piece is a row of its own: the end records do not
/// hold the shape of its cut.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct CutRow {
    /// 1, 2, … in row order.
    pub item: usize,
    /// The profile's standard size or description (`SHS 100x100x5`, `Rect Tube 40x40x3`), or the profile sketch's name.
    /// Two profiles of one name with different sizes are two rows.
    pub profile: String,
    /// The length to cut (mm, three decimal places): from the farthest point of one end to the farthest point of the
    /// other, along the piece.
    pub length: f64,
    /// The two ends, the lesser cut first: a piece may be turned end for end.
    pub ends: [CutEnd; 2],
    /// Degrees (two decimal places), signed: the turn about the piece's axis from one end's cut to the other's, when both ends are cut
    /// at an angle (0: both lean the same way, a trapezoid; 180: opposite ways, a parallelogram).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub twist: Option<f64>,
    /// `L` or `R` when the twist is neither 0 nor 180: a piece and its mirror image are two rows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hand: Option<String>,
    pub count: usize,
    /// The pieces' bodies, by name.
    pub bodies: Vec<String>,
}

/// One end of a piece.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct CutEnd {
    /// `square`, `angle` (one plane), `coped` or `fitted` (cut to the tubes it meets, not one plane).
    pub cut: String,
    /// Degrees from square (two decimal places), for `square` (0) and `angle`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle: Option<f64>,
    /// For `angle` on a profile that is not round: degrees about the piece's axis from the profile's x to the side
    /// the cut leaves longest, the least of those the profile's own turns give (it comes onto itself every 90° for
    /// a square tube or bar, every 180° for a rectangle or an I-beam).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lean: Option<f64>,
}

/// A frame member body that is not on the rows.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct LeftOutPiece {
    pub body: String,
    pub reason: String,
}
