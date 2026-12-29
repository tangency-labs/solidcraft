//! Contracts and result types for environment inspection commands (`env.layers`, #42504).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use solidcraft_io::custom_dirs::{DiagnosticKind, Layer, LayerDiagnostic, LayerOrigin, LayerScope, LayerSource, LayerStatus};

/// Parameters for `env.layers`. Takes no fields.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvLayersParams {}

/// Compact provenance for an item loaded from a customization layer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LayerOriginInfo {
    pub name: String,
    pub scope: String,
    pub source: String,
    pub writable: bool,
    pub root: String,
}

impl From<&LayerOrigin> for LayerOriginInfo {
    fn from(origin: &LayerOrigin) -> Self {
        Self {
            name: origin.name.clone(),
            scope: scope_str(origin.scope).to_string(),
            source: source_str(origin.source).to_string(),
            writable: origin.writable,
            root: origin.root.clone(),
        }
    }
}

/// One resolved customization layer in precedence order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct LayerInfo {
    pub name: String,
    pub root: String,
    pub scope: String,
    pub source: String,
    pub writable: bool,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl From<&Layer> for LayerInfo {
    fn from(layer: &Layer) -> Self {
        let (status, reason) = match &layer.status {
            LayerStatus::Active => ("active", None),
            LayerStatus::Missing => ("missing", None),
            LayerStatus::Unreadable => ("unreadable", None),
            LayerStatus::Refused { reason } => ("refused", Some(reason.clone())),
        };
        Self {
            name: layer.name.clone(),
            root: layer.root.to_string_lossy().into_owned(),
            scope: scope_str(layer.scope).to_string(),
            source: source_str(layer.source).to_string(),
            writable: layer.writable,
            status: status.to_string(),
            reason,
        }
    }
}

/// One non-fatal diagnostic recorded while resolving customization directories.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct LayerDiagnosticInfo {
    pub source: String,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
    pub message: String,
}

impl From<&LayerDiagnostic> for LayerDiagnosticInfo {
    fn from(diag: &LayerDiagnostic) -> Self {
        Self {
            source: source_str(diag.source).to_string(),
            kind: diagnostic_kind_str(diag.kind).to_string(),
            entry: diag.entry.clone(),
            message: diag.message.clone(),
        }
    }
}

/// Active plugin directory root in discovery order (highest precedence first).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct PluginRootInfo {
    pub origin: LayerOriginInfo,
    pub path: String,
}

/// Output of `env.layers`.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct EnvLayersResult {
    pub layers: Vec<LayerInfo>,
    pub diagnostics: Vec<LayerDiagnosticInfo>,
    pub plugin_roots: Vec<PluginRootInfo>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

fn scope_str(scope: LayerScope) -> &'static str {
    match scope {
        LayerScope::Site => "site",
        LayerScope::Group => "group",
        LayerScope::Project => "project",
        LayerScope::User => "user",
        LayerScope::Custom => "custom",
    }
}

fn source_str(source: LayerSource) -> &'static str {
    match source {
        LayerSource::Policy => "policy",
        LayerSource::Cli => "cli",
        LayerSource::Env => "env",
        LayerSource::User => "user",
    }
}

fn diagnostic_kind_str(kind: DiagnosticKind) -> &'static str {
    match kind {
        DiagnosticKind::MissingDir => "missing_dir",
        DiagnosticKind::UnreadableDir => "unreadable_dir",
        DiagnosticKind::RefusedPath => "refused_path",
        DiagnosticKind::UndefinedVariable => "undefined_variable",
        DiagnosticKind::InvalidSyntax => "invalid_syntax",
        DiagnosticKind::InvalidFile => "invalid_file",
        DiagnosticKind::DuplicateLayer => "duplicate_layer",
        DiagnosticKind::LayerLimitReached => "layer_limit_reached",
        DiagnosticKind::InvalidMetadata => "invalid_metadata",
    }
}
