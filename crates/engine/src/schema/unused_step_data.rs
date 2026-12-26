//! Contract and reply types for `inspect.unused_step_data` in `cmd/unused_step_data.rs` (#39239).
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::edit::FeatureRef;
use super::insert_step::NotUsed;

/// The most parts of one import a reply lists; `more_parts` counts the others.
pub const MAX_PARTS: usize = 200;

/// List what the STEP files a design was made from hold that their import did not use, by the
/// part it belongs to, read from the text of the files the design keeps. Nothing is changed.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct UnusedStepDataParams {
    /// Only this import, by its id or name (default: every import of the design).
    #[serde(default)]
    pub feature: Option<FeatureRef>,
    /// Only the part this body was read from, by the body's name or a placed copy's, with what its
    /// file ties to no one part.
    #[serde(default)]
    pub body: Option<String>,
}

/// One part of a STEP file that something unused belongs to.
#[derive(Debug, Serialize, JsonSchema)]
pub struct UnusedStepPart {
    /// The part's name in the file.
    pub part: String,
    /// The design's bodies read from it, under their names now. Empty for an assembly, which has
    /// none of its own, and for a part none of whose bodies is left.
    pub bodies: Vec<String>,
    /// What belongs to the part as a whole, one entry for each kind.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub not_used: Vec<NotUsed>,
    /// What belongs to some of its faces, edges or corners, one entry for each kind.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub on_faces: Vec<NotUsed>,
}

/// One import and what its file holds that it did not use.
#[derive(Debug, Serialize, JsonSchema)]
pub struct UnusedStepImport {
    /// The import's feature id.
    pub feature: u64,
    /// The feature's name.
    pub name: String,
    /// The name of the file it was read from.
    pub file: String,
    /// The parts of the file something belongs to, in the file's order, at most 200.
    pub parts: Vec<UnusedStepPart>,
    /// How many more parts there are, when `parts` leaves some out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub more_parts: Option<usize>,
    /// What the file ties to none of its parts, or to several of them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub not_used: Vec<NotUsed>,
    /// Why the lists are empty or incomplete, when they are: the design keeps no text of the
    /// file, the text does not read, or which part a body was read from is not known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// The reply of `inspect.unused_step_data`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct UnusedStepData {
    /// The design's imports in timeline order, or the one asked for. Linked designs and meshes are
    /// not among them.
    pub imports: Vec<UnusedStepImport>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
