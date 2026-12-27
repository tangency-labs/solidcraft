//! Contracts and result types for an export's provenance stamp (`cmd/export_stamp.rs`): what
//! `drawing.export` and a STEP `file.export` report they stamped, and `file.verify_export`.

use schemars::JsonSchema;
use serde::Deserialize;

/// Check an exported drawing PDF or SVG, or a STEP file, against the design it was made from.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct VerifyExportParams {
    /// The exported file: a .pdf, .svg or .step written with a provenance stamp.
    pub path: String,
    /// The design file to check it against. Default: the design's current file.
    #[serde(default)]
    pub design: Option<String>,
}

/// What a provenance stamp says, as an export carries it. Digests are SHA-256 in lowercase hex.
#[derive(Clone, Debug, Default, PartialEq, Eq, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct StampReport {
    /// The design's name.
    pub design: String,
    /// The drawing the export shows (drawing exports only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drawing: Option<String>,
    /// The drawing's newest revision when it was exported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    /// The design's content fingerprint: SHA-256 of its document and every authoritative part,
    /// the content a signature binds (caches, previews and signatures left out).
    pub design_hash: String,
    /// The SHA-256 of the newest record of the design's provenance chain, when it had one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance_head: Option<String>,
    /// Who signed exactly the content exported: an OpenPGP user id, or a key's short id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signer: Option<String>,
    /// That signer's key fingerprint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signer_fingerprint: Option<String>,
    /// The SolidCraft version that wrote the export.
    pub version: String,
    /// The line drawn on the sheet (drawing exports only). It names the signer by name and the
    /// last 8 hex digits of its key's fingerprint, never the user id's email address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<String>,
}

/// What the design's signature says about the export.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct ExportSignature {
    /// The design file's signature: `unsigned`, `valid`, `not_covered` (signed earlier, saved since
    /// without a key), `invalid` or `unsupported`, as `file.verify` reports it.
    pub status: String,
    /// Why the signature is invalid or unsupported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// A verified signed save of the design signed exactly the content the export was made from.
    pub covers_export: bool,
    /// Which record did, counted from 0, oldest first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record: Option<usize>,
    /// That record's signer: an OpenPGP user id, or a key's short id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signer: Option<String>,
    /// That record's key fingerprint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
}

/// What `file.verify_export` returns.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct VerifyExportResult {
    /// The export checked.
    pub path: String,
    /// Its kind: pdf, svg or step.
    pub kind: String,
    /// The design file it was checked against.
    pub design: String,
    /// `match`: the export was made from exactly the design's current content; `changed`: the
    /// design changed since (or the export is of another design); `not_stamped`: the export carries
    /// no stamp to check.
    pub status: String,
    /// What the export's stamp says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stamp: Option<StampReport>,
    /// The design file's content fingerprint now.
    pub design_hash: String,
    /// The head of the design file's provenance chain now, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance_head: Option<String>,
    /// The stamped provenance head is the design's head now. None when the export named none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance_head_matches: Option<bool>,
    /// The stamped revision is one the design's drawing of that name still lists. None for an
    /// export with no revision, or a drawing the design no longer has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision_in_design: Option<bool>,
    /// That drawing's newest revision in the design now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub newest_revision: Option<String>,
    pub signature: ExportSignature,
}
