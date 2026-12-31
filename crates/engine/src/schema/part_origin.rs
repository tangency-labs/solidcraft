//! Where a component was taken from, as replies give it: the `origin` of `component.links`,
//! `component.metadata`, `component.properties` and `occurrence.properties`, and the list
//! `assembly.sources` makes of them.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use solidcraft_doc::part_origin::PartOrigin;

/// The published parts library a component was inserted from, as it was then. What the library
/// didn't state is left out.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct PartOriginInfo {
    /// The library's id.
    pub library: String,
    /// The library's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The version that was installed.
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    /// The license, as the library states it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    /// The address of the repository it was released from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
    /// The release's tag in that repository.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    /// The file's path inside the library.
    pub file: String,
    /// The SHA-256 of the file's bytes when it was inserted.
    pub sha256: String,
}

impl From<&PartOrigin> for PartOriginInfo {
    fn from(origin: &PartOrigin) -> Self {
        let PartOrigin { library, name, version, author, license, repository, tag, file, sha256 } = origin.clone();
        Self { library, name, version, author, license, repository, tag, file, sha256 }
    }
}

/// `assembly.sources` takes no parameters.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SourcesParams {}

/// What `assembly.sources` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SourcesResult {
    /// The sources, by library id and version.
    pub sources: Vec<SourceInfo>,
    /// How many of the design's components have no known source.
    pub unknown: usize,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// One published library the design's components were inserted from, at one version. What the
/// library didn't state is left out.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SourceInfo {
    /// The library's id.
    pub library: String,
    /// The library's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    /// The license, as the library states it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    /// The address of the repository it was released from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
    /// The release's tag in that repository.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    /// The components taken from it, by id.
    pub components: Vec<u64>,
}
