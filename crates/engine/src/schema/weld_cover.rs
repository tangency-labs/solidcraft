//! Contracts and replies of `weld.procedure.check` and `weld.library.check` (#24180 W72): welds
//! compared with what procedures cover.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use solidcraft_doc::weld_cover::{Fit, Point, clause};

/// Compare welds with what your procedures cover. Read only.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WeldCoverCheckParams {
    /// The welds, by the identities weld.create returned, at most 1000; left out: every weld.
    #[serde(default)]
    #[schemars(length(max = 1000))]
    pub ids: Option<Vec<u64>>,
    /// One procedure's number; left out: every procedure.
    #[serde(default)]
    pub number: Option<String>,
}
/// The welds compared; none where there is no procedure.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldCoverChecked {
    pub welds: Vec<WeldAgainstProcedures>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
/// One weld against the procedures.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldAgainstProcedures {
    /// The weld, by the identity weld.create returned.
    pub id: u64,
    /// Its label, else W and its number.
    pub name: String,
    /// The procedures, the ones that fit first and the ones it is outside of last.
    pub procedures: Vec<WeldProcedureFit>,
}
/// How a weld stands to one procedure.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldProcedureFit {
    pub number: String,
    /// Whether it is a preliminary procedure (pWPS), not yet qualified.
    pub preliminary: bool,
    /// As at its worst point.
    pub fit: WeldCoverFit,
    pub points: Vec<WeldCoverPoint>,
}
/// How a weld stands to what a document covers.
#[derive(Clone, Copy, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WeldCoverFit {
    /// The document covers it.
    Fits,
    /// The document or the weld does not say, or only a person can tell: a material that is not
    /// listed by its name may be of the group covered.
    NotChecked,
    /// The document does not cover it.
    Outside,
}
impl From<Fit> for WeldCoverFit {
    fn from(fit: Fit) -> Self {
        match fit {
            Fit::Fits => Self::Fits,
            Fit::NotChecked => Self::NotChecked,
            Fit::Outside => Self::Outside,
        }
    }
}
/// One point compared.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldCoverPoint {
    /// The document's field: processes, weld_kinds, positions, materials, thickness_mm,
    /// outside_diameter_mm.
    pub on: String,
    /// Where the standard asks a procedure for it; left out for the weld type, for which it asks a
    /// sketch of the joint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clause: Option<String>,
    pub fit: WeldCoverFit,
    /// What the weld has there, for each part where it is one of the parts ("Base: 8 mm", its
    /// thickness where the weld joins it, in the design's unit); a part's name alone where that is not known for certain.
    pub found: Vec<String>,
}
impl WeldCoverPoint {
    /// `point` of a procedure, with its clause.
    pub fn of_procedure(point: Point) -> Self {
        Self { clause: clause(point.on).map(str::to_owned), ..Self::from(point) }
    }
}
impl From<Point> for WeldCoverPoint {
    fn from(point: Point) -> Self {
        Self { on: point.on.to_owned(), clause: None, fit: point.fit.into(), found: point.found }
    }
}
