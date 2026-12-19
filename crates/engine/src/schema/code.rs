//! Editable design source. File access, when needed, is granted separately by the host.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct Enable {
    /// Explicitly replace an existing compact source with editable History.
    #[serde(default)]
    pub replace: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct Apply {
    /// Static History TSX. Never evaluated as a program.
    pub source: String,
    /// Required on an existing design. Obtain the current token from code.source.
    pub revision: Option<String>,
    /// Explicitly granted component files, keyed by logical filename.
    #[serde(default)]
    pub assets: BTreeMap<String, String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct Read {}

#[derive(Serialize, JsonSchema)]
pub struct Revision {
    pub revision: String,
}

#[derive(Serialize, JsonSchema)]
pub struct Source {
    pub revision: String,
    pub source: String,
}
