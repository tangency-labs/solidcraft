//! Contracts and replies of `weld.library.certificate.*` (#24180 W72). The record mirrors
//! `solidcraft_doc::weld_certificate`, which checks its values; here a key it does not know is refused.
use super::weld_cover::{WeldCoverFit, WeldCoverPoint};
use super::weld_procedure::WeldCoverParams;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use solidcraft_doc::weld_certificate::WelderCertificate;
use solidcraft_doc::weld_procedure::Cover;

/// A `Debug` that prints nothing of a type with data about people: such text ends in logs and problem reports.
macro_rules! untold {
    ($($of:ident),+) => {$(
        impl std::fmt::Debug for $of {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.debug_struct(stringify!($of)).finish_non_exhaustive()
            }
        }
    )+};
}
pub(super) use untold;
untold!(WelderCertificateParams, WelderCertificateRangeParams, WelderCertificateDeleteParams, WelderCertificateFit);

/// A welder's certificate as it is printed (the variables of AWS D1.1/D1.1M:2025 Table 6.13). Each text
/// is one plain line. The app derives no range from it and never says a welder is qualified.
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WelderCertificateParams {
    /// The welder's identity or stamp, at most 64 bytes.
    pub welder_id: String,
    /// The certificate's number, at most 64 bytes. A welder has one of each number.
    pub certificate_no: String,
    /// The welder's name, where you want it kept, at most 128 bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The standard it is to, at most 128 bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub standard: Option<String>,
    /// Its designation as printed, at most 256 bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// What it covers, the ranges as printed.
    #[serde(default)]
    pub cover: WeldCoverParams,
    /// Vertical progression, up or down, at most 64 bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progression: Option<String>,
    /// With or without backing, at most 128 bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backing: Option<String>,
    /// The filler or electrode group, at most 128 bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filler_group: Option<String>,
    /// The coverings or cores of the filler it covers, by their letters (ISO 9606-1:2012 Tables 4 and 5): `S, M`, at most
    /// 128 bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filler_types: Option<String>,
    /// For fillet welds, `sl` or `sl, ml` (ISO 9606-1:2012 Table 12), at most 64 bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layers: Option<String>,
    /// Its further ranges, where it is over several test pieces, weld types or processes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub more: Vec<WelderCertificateRangeParams>,
    /// Whether it is for multiple electrodes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub multiple_electrodes: Option<bool>,
    /// The last day it is valid, YYYY-MM-DD.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub valid_until: Option<String>,
    /// Anything else, at most 256 bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// One more range of a certificate: of another test piece, weld type or process.
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WelderCertificateRangeParams {
    /// What it covers, the ranges as printed.
    #[serde(default)]
    pub cover: WeldCoverParams,
    /// With or without backing, at most 128 bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backing: Option<String>,
    /// The filler or electrode group, at most 128 bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filler_group: Option<String>,
    /// The coverings or cores of the filler, at most 128 bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filler_types: Option<String>,
    /// For fillet welds, `sl` or `sl, ml`, at most 64 bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layers: Option<String>,
}

/// Enter a welder's certificate in your weld library, in place of the one of its welder and number. It is
/// kept in your profile alone, never in a design.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WelderCertificateSetParams {
    /// The whole certificate.
    pub certificate: WelderCertificateParams,
}
/// Remove a welder's certificate from your weld library.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WelderCertificateDeleteParams {
    pub welder_id: String,
    pub certificate_no: String,
}
/// What the library holds after a change.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WelderCertificatesHeld {
    /// How many certificates it holds now.
    pub certificates: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
/// List the welder certificates of your weld library. Read only; none until you enter one. An outside
/// program is told the row, what is covered and the last day, never whose a certificate is.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WelderCertificateListParams {
    /// Give the app's own Assistant the welders' names and the notes too. Default: false, they are left out
    /// and counted in `names_left_out`. An outside program gets none, whatever it asks for.
    #[serde(default)]
    pub names: bool,
}
/// One welder certificate.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WelderCertificateRow {
    /// Its place in your library, from 1: the `row` of weld.library.certificate.check.
    pub row: usize,
    /// What it covers.
    #[schemars(with = "WeldCoverParams")]
    pub cover: Cover,
    /// The last day it is valid; left out where the certificate gives none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub valid_until: Option<String>,
    /// All it says, whose it is with it: for the app's own Assistant alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<WelderCertificateParams>")]
    pub certificate: Option<WelderCertificate>,
}
/// Your welder certificates.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WelderCertificates {
    pub certificates: Vec<WelderCertificateRow>,
    /// True where whose they are is left out, for an outside program asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub personal_details_left_out: Option<bool>,
    /// How many of them have a name or a note that is not given here, when there are any: `names` gives
    /// them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub names_left_out: Option<usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
/// Compare welds with what your welder certificates cover. Read only.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WelderCertificateCheckParams {
    /// The welds, by the identities weld.create returned, at most 1000; left out: every weld.
    #[serde(default)]
    #[schemars(length(max = 1000))]
    pub ids: Option<Vec<u64>>,
    /// The day of welding, YYYY-MM-DD, that `expired` is told for. Default: today, UTC.
    #[serde(default)]
    pub on: Option<String>,
}
/// The welds compared; none where there is no certificate.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WelderCertificateChecked {
    /// The day `expired` is told for.
    pub on: String,
    pub welds: Vec<WeldAgainstCertificates>,
    /// True where whose they are is left out, for an outside program asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub personal_details_left_out: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
/// One weld against the certificates.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldAgainstCertificates {
    /// The weld, by the identity weld.create returned.
    pub id: u64,
    /// Its label, else W and its number.
    pub name: String,
    /// The certificates: the valid ones first, of those the ones that fit first.
    pub certificates: Vec<WelderCertificateFit>,
}
/// How a weld stands to one certificate.
#[derive(Serialize, JsonSchema)]
pub struct WelderCertificateFit {
    /// Its place in your library, from 1: the `row` of weld.library.certificate.list.
    pub row: usize,
    /// The welder's identity: for the app's own Assistant alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub welder_id: Option<String>,
    /// The certificate's number: for the app's own Assistant alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub certificate_no: Option<String>,
    /// The last day it is valid; left out where the certificate gives none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub valid_until: Option<String>,
    /// Whether that day is before `on`.
    pub expired: bool,
    /// As at its worst point, whether it is expired or not.
    pub fit: WeldCoverFit,
    /// As weld.library.check gives them, and progression, backing, filler_group and
    /// multiple_electrodes where the certificate says something of them: a weld does not hold those.
    pub points: Vec<WeldCoverPoint>,
}
