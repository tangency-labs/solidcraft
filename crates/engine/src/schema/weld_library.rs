//! Contracts and replies of `weld.library.*` (#24180 W38), and the library's file.
use super::weld_certificate::{WelderCertificateParams, untold};
use super::weld_procedure::{WeldFillerParams, WeldProcedureParams};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use solidcraft_doc::weld_procedure::{Filler, WeldProcedure};
use std::collections::BTreeMap;

// (a file's text holds certificates, and a file may be named after somebody)
untold!(WeldLibraryImportParams, WeldLibraryExportParams, WeldLibraryExported);

/// A weld library file, version 1 to 3 (`docs/formats/weld-library.md`): a key it does not know is refused.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WeldLibraryFile {
    pub format: String,
    pub version: u32,
    #[serde(default)]
    pub procedures: Vec<WeldProcedureParams>,
    #[serde(default)]
    pub fillers: Vec<WeldFillerParams>,
    #[serde(default)]
    pub certificates: Vec<WelderCertificateParams>,
    #[serde(default)]
    pub origins: BTreeMap<String, String>,
}

/// List your own weld library. Read only; empty until you enter something.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WeldLibraryListParams {}
/// Your weld library.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldLibrary {
    pub procedures: Vec<WeldLibraryProcedure>,
    #[schemars(with = "Vec<WeldFillerParams>")]
    pub fillers: Vec<Filler>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
/// One procedure of the library.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldLibraryProcedure {
    #[schemars(with = "WeldProcedureParams")]
    pub procedure: WeldProcedure,
    pub in_design: WeldLibraryCopy,
}
/// The design's own copy of a library procedure.
#[derive(Clone, Copy, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WeldLibraryCopy {
    /// The design has no procedure of this number.
    None,
    /// It has this one.
    Same,
    /// It has a copy from this library, which was changed here since: weld.library.apply takes this one.
    Different,
    /// It has one of this number from elsewhere, as another shop's. That one counts for its welds, and nothing is out of date.
    Another,
}
/// Enter a procedure, a filler or both in your weld library, each in place of the one of its number or
/// designation. The design is not changed.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(extend("anyOf" = [{"required": ["procedure"]}, {"required": ["filler"]}]))]
pub struct WeldLibrarySetParams {
    /// The whole procedure, as weld.procedure.set takes it.
    #[serde(default)]
    pub procedure: Option<WeldProcedureParams>,
    /// The whole filler.
    #[serde(default)]
    pub filler: Option<WeldFillerParams>,
}
/// Remove a procedure, a filler or both from your weld library. Designs keep their own copies.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(extend("anyOf" = [{"required": ["procedure"]}, {"required": ["filler"]}]))]
pub struct WeldLibraryDeleteParams {
    /// The procedure's number.
    #[serde(default)]
    pub procedure: Option<String>,
    /// The filler's designation.
    #[serde(default)]
    pub filler: Option<String>,
}
/// What the library holds after a change.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldLibraryChanged {
    /// How many procedures it holds now.
    pub procedures: usize,
    /// How many fillers it holds now.
    pub fillers: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
/// Give welds what a procedure of your library says; the design takes its copy of it.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WeldLibraryApplyParams {
    /// The procedure's number.
    pub number: String,
    /// The welds, by the identities weld.create returned, at most 1000; left out: every weld that names the
    /// procedure.
    #[serde(default)]
    #[schemars(length(max = 1000))]
    pub ids: Option<Vec<u64>>,
}
/// Take the procedures and fillers of a weld library file into your own library.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(extend("anyOf" = [{"required": ["path"]}, {"required": ["text"]}]))]
pub struct WeldLibraryImportParams {
    /// The JSON file to read; this or `text`.
    #[serde(default)]
    pub path: Option<String>,
    /// The file's text.
    #[serde(default)]
    pub text: Option<String>,
    /// Take the file's procedure or filler where yours of the same name says something else. Default:
    /// false, yours stays and is listed in `skipped`.
    #[serde(default)]
    pub replace: bool,
}
/// What an import did, by procedure numbers, filler designations, and certificates by their place in the
/// file (`certificate 2`).
#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct WeldLibraryImported {
    /// New in your library.
    pub added: Vec<String>,
    /// Replaced by the file's.
    pub replaced: Vec<String>,
    /// Left as yours, which says something else: `replace` takes the file's.
    pub skipped: Vec<String>,
    /// The same in both.
    pub unchanged: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
/// Write your weld library as a JSON file to share.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WeldLibraryExportParams {
    /// The file to write, ending in .json; left out: the text comes back in the reply.
    #[serde(default)]
    pub path: Option<String>,
    /// Write the welder certificates too, which are data about people: for the app's own Assistant, refused
    /// to an outside program. Default: false, they are left out and counted in `certificates_left_out`.
    #[serde(default)]
    pub certificates: bool,
}
/// What an export wrote.
#[derive(Serialize, JsonSchema)]
pub struct WeldLibraryExported {
    pub procedures: usize,
    pub fillers: usize,
    /// How many welder certificates were written, when there are any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub certificates: Option<usize>,
    /// How many welder certificates your library holds that were not written, when there are any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub certificates_left_out: Option<usize>,
    /// The file written, when a path was given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The file's text, when no path was given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
