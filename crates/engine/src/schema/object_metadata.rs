//! Contracts and result types for the commands in `cmd/object_metadata.rs` (#23211).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A serialized typed metadata entry returned by `object.metadata.*`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ObjectMetadataEntry {
    /// Entry key (unique within its object's metadata map).
    pub key: String,
    /// Optional category or namespace (for example `"manufacturing"` or `"com.example.woodwork"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    /// Typed value payload (`{"type": "string"|"int"|"float"|"bool"|"timestamp"|"json", "value": …, "unit"?: …}`).
    #[schemars(with = "Value")]
    pub value: Value,
    /// Whether this entry is marked read-only (requires `force: true` to overwrite or remove).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub read_only: bool,
    /// Whether this entry was inherited from a component (only true for occurrences with `effective: true`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub inherited: bool,
}

/// Read one metadata entry from an object (`object.metadata.get`).
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ObjectMetadataGetParams {
    /// Target object kind: `"design"`, `"component"`, `"occurrence"`, `"body"`, `"feature"`, `"sketch"`, or `"datum"`.
    pub target_type: String,
    /// Target identifier (id or name). Omitted for `"design"`; required for all other target types.
    #[serde(default)]
    #[schemars(with = "Option<Value>")]
    pub target: Option<Value>,
    /// Metadata key to read.
    pub key: String,
    /// For occurrences: when true, fall back to the occurrence's component metadata if the key is not set directly on the occurrence.
    #[serde(default)]
    pub effective: bool,
}

/// What `object.metadata.get` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ObjectMetadataGetResult {
    /// Canonical target kind (`"design"`, `"component"`, `"occurrence"`, `"body"`, or `"feature"`).
    pub target_type: String,
    /// Canonical target identifier (id, body name, or null for `"design"`).
    #[schemars(with = "Value")]
    pub target: Value,
    /// Requested key.
    pub key: String,
    /// The entry if present, or null if absent.
    pub entry: Option<ObjectMetadataEntry>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// List metadata entries on an object (`object.metadata.list`).
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ObjectMetadataListParams {
    /// Target object kind: `"design"`, `"component"`, `"occurrence"`, `"body"`, `"feature"`, `"sketch"`, or `"datum"`.
    pub target_type: String,
    /// Target identifier (id or name). Omitted for `"design"`; required for all other target types.
    #[serde(default)]
    #[schemars(with = "Option<Value>")]
    pub target: Option<Value>,
    /// Optional category filter: return only entries whose category equals this string.
    #[serde(default)]
    pub category: Option<String>,
    /// For occurrences: when true, include inherited component metadata overridden by occurrence entries.
    #[serde(default)]
    pub effective: bool,
}

/// What `object.metadata.list` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ObjectMetadataListResult {
    /// Canonical target kind.
    pub target_type: String,
    /// Canonical target identifier.
    #[schemars(with = "Value")]
    pub target: Value,
    /// Matching metadata entries in sorted key order.
    pub entries: Vec<ObjectMetadataEntry>,
    /// Number of returned entries.
    pub count: usize,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Set a typed metadata entry on an object in one undo step (`object.metadata.set`).
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ObjectMetadataSetParams {
    /// Target object kind: `"design"`, `"component"`, `"occurrence"`, `"body"`, `"feature"`, `"sketch"`, or `"datum"`.
    pub target_type: String,
    /// Target identifier (id or name). Omitted for `"design"`; required for all other target types.
    #[serde(default)]
    #[schemars(with = "Option<Value>")]
    pub target: Option<Value>,
    /// Metadata key to set.
    pub key: String,
    /// Explicit value kind: `"string"`, `"int"`, `"float"`, `"bool"`, `"timestamp"`, or `"json"`.
    /// When omitted, `value` may be a tagged object `{"type": …, "value": …}` or inferred from JSON type.
    #[serde(default)]
    pub value_type: Option<String>,
    /// Value payload (raw JSON value matching `value_type`, or a tagged `MetadataValue` object).
    #[schemars(with = "Value")]
    pub value: Value,
    /// Optional unit label for `"float"` values (for example `"mm"`, `"deg"`, `"N*m"`).
    #[serde(default)]
    pub unit: Option<String>,
    /// Optional category or namespace label.
    #[serde(default)]
    pub category: Option<String>,
    /// Mark this entry read-only so future `set`/`remove` calls require `force: true`.
    #[serde(default)]
    pub read_only: bool,
    /// Allow overwriting an existing `read_only` entry.
    #[serde(default)]
    pub force: bool,
}

/// What `object.metadata.set` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ObjectMetadataSetResult {
    /// Canonical target kind.
    pub target_type: String,
    /// Canonical target identifier.
    #[schemars(with = "Value")]
    pub target: Value,
    /// Entry key.
    pub key: String,
    /// Whether the stored metadata actually changed.
    pub changed: bool,
    /// The stored entry after the operation.
    pub entry: ObjectMetadataEntry,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Remove a metadata entry from an object in one undo step (`object.metadata.remove`).
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ObjectMetadataRemoveParams {
    /// Target object kind: `"design"`, `"component"`, `"occurrence"`, `"body"`, `"feature"`, `"sketch"`, or `"datum"`.
    pub target_type: String,
    /// Target identifier (id or name). Omitted for `"design"`; required for all other target types.
    #[serde(default)]
    #[schemars(with = "Option<Value>")]
    pub target: Option<Value>,
    /// Metadata key to remove.
    pub key: String,
    /// Allow removing a `read_only` entry.
    #[serde(default)]
    pub force: bool,
}

/// What `object.metadata.remove` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ObjectMetadataRemoveResult {
    /// Canonical target kind.
    pub target_type: String,
    /// Canonical target identifier.
    #[schemars(with = "Value")]
    pub target: Value,
    /// Entry key.
    pub key: String,
    /// Whether an entry was present and removed.
    pub removed: bool,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Query objects across the design by metadata key, category, or value (`object.metadata.find`).
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ObjectMetadataFindParams {
    /// Match entries with this exact key.
    #[serde(default)]
    pub key: Option<String>,
    /// Match entries with this exact category/namespace.
    #[serde(default)]
    pub category: Option<String>,
    /// Match entries whose inner value equals this JSON value.
    #[serde(default)]
    #[schemars(with = "Option<Value>")]
    pub value: Option<Value>,
    /// Case-insensitive substring match against string, timestamp, or serialized JSON value (and key/category).
    #[serde(default)]
    pub value_contains: Option<String>,
    /// Restrict search to specific object kinds (`"design"`, `"component"`, `"occurrence"`, `"body"`, `"feature"`, `"sketch"`, `"datum"`).
    #[serde(default)]
    pub target_types: Option<Vec<String>>,
    /// Optional component scope (id or name): restrict matches to that component and its occurrences, bodies, and features.
    #[serde(default)]
    #[schemars(with = "Option<Value>")]
    pub component: Option<Value>,
    /// For occurrences: when true, also search effective metadata inherited from their component.
    #[serde(default)]
    pub effective: bool,
}

/// One matching object+entry from `object.metadata.find`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ObjectMetadataMatch {
    /// Canonical target kind (`"design"`, `"component"`, `"occurrence"`, `"body"`, or `"feature"`).
    pub target_type: String,
    /// Canonical target identifier (id, body name, or null for `"design"`).
    #[schemars(with = "Value")]
    pub target: Value,
    /// Human-readable display name of the matched object.
    pub name: String,
    /// The matched metadata entry.
    pub entry: ObjectMetadataEntry,
}

/// What `object.metadata.find` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ObjectMetadataFindResult {
    /// All matching object metadata entries in deterministic order.
    pub matches: Vec<ObjectMetadataMatch>,
    /// Number of matches returned.
    pub count: usize,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
