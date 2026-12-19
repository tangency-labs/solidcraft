//! Versioned parameter import and export interchange (CSV, legacy flat JSON arrays, and
//! Generation 3 structured JSON carrying groups, namespaces, empty groups, and tags).
//!
//! External JSON payloads always deserialize through [`ParameterInterchange`] and normalize
//! immediately into [`CanonicalParameterImport`] so document, engine, and UI layers never branch
//! on historical wire versions.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::expr;
use crate::params::{import_order, qualified_group};
use crate::{DocError, Document, MAX_PARAMS, Result};

/// Schema identifier written on Generation 3 structured parameter JSON exports.
pub const STRUCTURED_SCHEMA_V3: &str = "solidcraft.parameters/v3";

/// Wire-format origin of a parsed parameter import.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InterchangeSourceKind {
    LegacyFlatJson,
    StructuredV3Json,
    Csv,
}

/// External JSON wire contract for parameter import and export.
///
/// Custom `Deserialize` inspects the root JSON shape (array vs. object with `schema`) so
/// malformed structured payloads return exact field-level diagnostics instead of generic
/// untagged-enum failures.
#[derive(Clone, Debug, PartialEq)]
pub enum ParameterInterchange {
    /// Pre-Gen 1, Gen 1, and Gen 2 flat JSON arrays: `[{name, expression|value, unit?, comment?, favorite?}]`.
    LegacyFlatArray(Vec<LegacyParamRecord>),
    /// Generation 3 structured interchange (`"schema": "solidcraft.parameters/v3"`).
    StructuredV3(StructuredV3Payload),
}

/// One row of a legacy flat JSON array export/import.
///
/// Accepts and ignores read-only exported columns (`value` when `expression` is present,
/// `source`, `owner`, `input`) and harmless optional metadata so SolidCraft's own flat exports
/// round-trip cleanly.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LegacyParamRecord {
    pub name: String,
    #[serde(default, deserialize_with = "deserialize_opt_string_or_number")]
    pub expression: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "deserialize_opt_string_or_number")]
    pub value: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "deserialize_opt_string_or_number")]
    pub unit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "deserialize_opt_string_or_number")]
    pub comment: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub favorite: Option<bool>,
}

/// Generation 3 structured JSON interchange payload.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StructuredV3Payload {
    pub schema: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<InterchangeGroup>,
    #[serde(default)]
    pub parameters: Vec<InterchangeParam>,
}

/// One user parameter group or namespace in structured JSON interchange.
///
/// Storing `parent_path` as exact path segments preserves arbitrary organizational folder labels
/// (including labels containing `/` or `.`) losslessly.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InterchangeGroup {
    pub name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parent_path: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub namespace: bool,
}

/// One parameter row in a Generation 3 structured JSON payload.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InterchangeParam {
    pub name: String,
    #[serde(default, deserialize_with = "deserialize_opt_string_or_number")]
    pub expression: Option<String>,
    /// Optional human-readable evaluated value written on export; ignored on import whenever
    /// `expression` is present, and accepted as a fallback when `expression` is omitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "deserialize_opt_string_or_number")]
    pub unit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "deserialize_opt_string_or_number")]
    pub comment: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub favorite: Option<bool>,
    /// Organizational folder segment path (e.g. `["Enclosure"]`) for flat user parameters.
    /// Qualified parameters (`servo.width`) derive their namespace from their name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<Vec<String>>,
    /// Global classification tags assigned to this parameter.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
}

/// Single normalized parameter row consumed by validation and document import.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CanonicalParamRow {
    pub name: String,
    pub expression: String,
    pub unit: Option<String>,
    pub comment: Option<String>,
    pub favorite: Option<bool>,
    pub group: Option<Vec<String>>,
    pub tags: Vec<String>,
}

/// Canonical in-memory representation produced from any supported import format.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CanonicalParameterImport {
    pub source_kind: InterchangeSourceKind,
    pub explicit_groups: Vec<InterchangeGroup>,
    pub parameters: Vec<CanonicalParamRow>,
}

/// Read-only pre-flight summary used by the UI before executing `parameters.import`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportPreview {
    pub source_kind: InterchangeSourceKind,
    pub parameter_count: usize,
    pub explicit_group_count: usize,
    /// Missing dot-notated namespace paths (parent-before-child, e.g. `["servo", "servo.mounting"]`)
    /// detected in a flat JSON or CSV import. Empty for `StructuredV3` payloads and when every
    /// referenced namespace already exists in the target document.
    pub missing_namespace_paths: Vec<String>,
}

/// Options controlling headless and UI-confirmed parameter import behavior.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImportOptions {
    /// Atomically create missing namespace groups inferred from dotted parameter names in flat
    /// JSON/CSV imports. Defaults to `false` to preserve legacy refusal semantics.
    pub create_namespace_groups: bool,
}

/// Result of an atomic parameter import.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportOutcome {
    pub imported: Vec<String>,
    pub created_groups: Vec<String>,
}

fn value_as_string_or_number(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => n.as_f64().filter(|x| x.is_finite()).map(|x| x.to_string()),
        _ => None,
    }
}

fn deserialize_opt_string_or_number<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<Option<String>, D::Error> {
    let raw = Option::<Value>::deserialize(d)?;
    Ok(raw.as_ref().and_then(value_as_string_or_number))
}

impl<'de> Deserialize<'de> for ParameterInterchange {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let raw = Value::deserialize(d)?;
        match raw {
            Value::Array(items) => {
                let mut records = Vec::with_capacity(items.len());
                for item in items {
                    let obj = item.as_object().ok_or_else(|| serde::de::Error::custom("each parameter entry must be an object"))?;
                    if obj.get("name").and_then(value_as_string_or_number).is_none() {
                        return Err(serde::de::Error::custom("a parameter without `name`"));
                    }
                    let rec: LegacyParamRecord = serde_json::from_value(item).map_err(serde::de::Error::custom)?;
                    records.push(rec);
                }
                Ok(Self::LegacyFlatArray(records))
            }
            Value::Object(ref map) => {
                let schema = map
                    .get("schema")
                    .and_then(Value::as_str)
                    .ok_or_else(|| serde::de::Error::custom(format!("parameters JSON object must declare `schema`: `{STRUCTURED_SCHEMA_V3}`")))?;
                if schema != STRUCTURED_SCHEMA_V3 {
                    return Err(serde::de::Error::custom(format!("unsupported parameters schema `{schema}` (expected `{STRUCTURED_SCHEMA_V3}`)")));
                }
                let payload: StructuredV3Payload = serde_json::from_value(raw).map_err(serde::de::Error::custom)?;
                Ok(Self::StructuredV3(payload))
            }
            _ => Err(serde::de::Error::custom("parameters JSON must be a list or a structured parameters object")),
        }
    }
}

impl ParameterInterchange {
    /// Normalize any supported JSON wire variant into one canonical representation.
    pub fn into_canonical(self) -> Result<CanonicalParameterImport> {
        match self {
            Self::LegacyFlatArray(records) => {
                if records.len() > MAX_PARAMS {
                    return Err(DocError::Invalid("too many parameters".into()));
                }
                let parameters = records
                    .into_iter()
                    .map(|r| CanonicalParamRow {
                        name: r.name,
                        expression: r.expression.or(r.value).unwrap_or_default(),
                        unit: r.unit,
                        comment: r.comment,
                        favorite: r.favorite,
                        group: None,
                        tags: Vec::new(),
                    })
                    .collect();
                Ok(CanonicalParameterImport { source_kind: InterchangeSourceKind::LegacyFlatJson, explicit_groups: Vec::new(), parameters })
            }
            Self::StructuredV3(payload) => {
                if payload.schema != STRUCTURED_SCHEMA_V3 {
                    return Err(DocError::Invalid(format!("unsupported parameters schema `{}` (expected `{STRUCTURED_SCHEMA_V3}`)", payload.schema)));
                }
                if payload.groups.len() > MAX_PARAMS {
                    return Err(DocError::Invalid("too many parameter groups".into()));
                }
                if payload.parameters.len() > MAX_PARAMS {
                    return Err(DocError::Invalid("too many parameters".into()));
                }
                let parameters = payload
                    .parameters
                    .into_iter()
                    .map(|p| {
                        let expression = p.expression.or_else(|| p.value.as_ref().and_then(value_as_string_or_number)).unwrap_or_default();
                        let group = p.group.and_then(|path| {
                            let cleaned: Vec<String> = path.into_iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
                            (!cleaned.is_empty()).then_some(cleaned)
                        });
                        CanonicalParamRow { name: p.name, expression, unit: p.unit, comment: p.comment, favorite: p.favorite, group, tags: p.tags }
                    })
                    .collect();
                Ok(CanonicalParameterImport { source_kind: InterchangeSourceKind::StructuredV3Json, explicit_groups: payload.groups, parameters })
            }
        }
    }
}

/// Parse CSV, legacy flat JSON array, or Generation 3 structured JSON into the canonical model.
pub fn parse_import(text: &str) -> Result<CanonicalParameterImport> {
    let stripped = text.strip_prefix('\u{feff}').unwrap_or(text);
    let trimmed = stripped.trim_start();
    if trimmed.starts_with('[') || trimmed.starts_with('{') {
        let parsed: ParameterInterchange = serde_json::from_str(trimmed).map_err(|e| DocError::Invalid(format!("parameters JSON: {e}")))?;
        return parsed.into_canonical();
    }
    parse_csv_import(stripped)
}

fn parse_csv_import(text: &str) -> Result<CanonicalParameterImport> {
    let mut records = crate::params::split_csv(text, '\n');
    let header = crate::params::csv_fields(records.next().unwrap_or_default())?;
    let col = |n: &str| header.iter().position(|h| h.trim().eq_ignore_ascii_case(n));
    let (Some(ni), Some(ei)) = (col("name"), col("expression").or_else(|| col("value"))) else {
        return Err(DocError::Invalid("the CSV needs `name` and `expression` columns".into()));
    };
    let (ui, ci, fi, gi, ti) = (col("unit"), col("comment"), col("favorite"), col("group"), col("tags"));
    let mut parameters = Vec::new();
    let mut explicit_groups = Vec::new();
    let mut seen_org_groups = BTreeSet::<Vec<String>>::new();
    for record in records.filter(|r| !r.trim().is_empty()).take(MAX_PARAMS + 1) {
        let c = crate::params::csv_fields(record)?;
        let get = |i: Option<usize>| i.and_then(|idx| c.get(idx)).map(|s| s.trim().to_string());
        let name = get(Some(ni)).unwrap_or_default();
        let expression = get(Some(ei)).unwrap_or_default();
        let unit = get(ui);
        let comment = ci.and_then(|idx| c.get(idx)).cloned();
        let favorite = fi.and_then(|idx| c.get(idx)).and_then(|s| match s.trim().to_ascii_lowercase().as_str() {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        });
        let group = gi.and_then(|idx| c.get(idx)).and_then(|raw| {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return None;
            }
            let segs: Vec<String> = trimmed.split(" / ").map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
            (!segs.is_empty()).then_some(segs)
        });
        if let Some(path) = &group
            && !name.contains('.')
        {
            for depth in 1..=path.len() {
                let prefix = path[..depth].to_vec();
                if seen_org_groups.insert(prefix.clone())
                    && let Some((last, parent)) = prefix.split_last()
                {
                    explicit_groups.push(InterchangeGroup { name: last.clone(), parent_path: parent.to_vec(), namespace: false });
                }
            }
        }
        let tags = ti
            .and_then(|idx| c.get(idx))
            .map(|raw| raw.split(';').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect::<Vec<_>>())
            .unwrap_or_default();
        parameters.push(CanonicalParamRow { name, expression, unit, comment, favorite, group, tags });
    }
    if parameters.len() > MAX_PARAMS {
        return Err(DocError::Invalid("too many parameters".into()));
    }
    Ok(CanonicalParameterImport { source_kind: InterchangeSourceKind::Csv, explicit_groups, parameters })
}

/// Extract the parent namespace segment chains required by a dotted parameter name (e.g.
/// `"servo.mounting.hole"` -> `[["servo"], ["servo", "mounting"]]`) after verifying Gen 2
/// syntax, UTF-8 byte length (<= 64 bytes), depth (<= 8 levels), reserved words, and `.x`/`.y`
/// coordinate leaf protection.
fn dotted_namespace_chains(name: &str) -> Result<Vec<Vec<String>>> {
    if name.len() > 64 || !expr::parameter_path(name) || name.split('.').any(expr::is_reserved) {
        return Err(DocError::Invalid(format!("invalid or reserved parameter path `{name}`")));
    }
    let parts: Vec<&str> = name.split('.').collect();
    let Some((_, prefix)) = parts.split_last() else {
        return Ok(Vec::new());
    };
    if prefix.len() > 8 {
        return Err(DocError::Invalid("a parameter path allows eight groups and 64 bytes including the parameter".into()));
    }
    for &seg in prefix {
        if let Some(why) = Document::param_name_problem(seg) {
            return Err(DocError::Invalid(why));
        }
    }
    let mut chains = Vec::with_capacity(prefix.len());
    for len in 1..=prefix.len() {
        let joined = prefix[..len].join(".");
        if joined.len() > 62 {
            return Err(DocError::Invalid("a parameter path allows eight groups and 64 bytes including the parameter".into()));
        }
        chains.push(prefix[..len].iter().map(|&s| s.to_string()).collect());
    }
    Ok(chains)
}

/// Validate group/parameter path collisions before any mutation occurs.
fn validate_path_collisions(doc: &Document, canonical: &CanonicalParameterImport, infer_dotted: bool) -> Result<()> {
    let mut namespace_paths: BTreeSet<String> = doc.user_parameter_groups.namespaces()?.into_keys().collect();
    for g in &canonical.explicit_groups {
        if g.namespace {
            let mut full = g.parent_path.clone();
            full.push(g.name.trim().to_string());
            if full.len() > 8 {
                return Err(DocError::Invalid("a parameter path allows eight groups and 64 bytes including the parameter".into()));
            }
            let joined = full.join(".");
            if joined.len() > 62 {
                return Err(DocError::Invalid("a parameter path allows eight groups and 64 bytes including the parameter".into()));
            }
            namespace_paths.insert(joined);
        }
    }
    if infer_dotted {
        for row in &canonical.parameters {
            if row.name.contains('.') {
                for chain in dotted_namespace_chains(&row.name)? {
                    namespace_paths.insert(chain.join("."));
                }
            }
        }
    }
    // Collect all parameter names (existing + incoming).
    let mut param_names: HashSet<&str> = doc
        .params
        .iter()
        .map(|p| p.name.as_str())
        .chain(doc.text_params.iter().map(|p| p.name.as_str()))
        .chain(doc.features.iter().flat_map(|f| f.param_names.iter().map(String::as_str)))
        .collect();
    let driven: Vec<String> = doc.driven_params().into_iter().map(|d| d.name).collect();
    for d in &driven {
        param_names.insert(d.as_str());
    }
    for row in &canonical.parameters {
        param_names.insert(row.name.as_str());
    }
    for ns in &namespace_paths {
        if param_names.contains(ns.as_str()) {
            return Err(DocError::Invalid(format!("path collision: `{ns}` cannot be both a parameter and a namespace group")));
        }
    }
    Ok(())
}

/// Inspect raw CSV or JSON parameter text against `doc` without mutating the document.
///
/// Used by the UI before `parameters.import` so flat files containing missing dot-notated
/// namespaces can prompt the user via `ui_kit::Confirm`, while invalid files or path collisions
/// report errors immediately.
pub fn inspect_import(doc: &Document, text: &str) -> Result<ImportPreview> {
    let canonical = parse_import(text)?;
    let infer = canonical.source_kind != InterchangeSourceKind::StructuredV3Json;
    validate_path_collisions(doc, &canonical, infer)?;
    let mut missing_namespace_paths = Vec::new();
    if infer {
        let existing_ns = doc.user_parameter_groups.namespaces()?;
        let mut seen = BTreeSet::new();
        for row in &canonical.parameters {
            if !row.name.contains('.') {
                continue;
            }
            for chain in dotted_namespace_chains(&row.name)? {
                let path = chain.join(".");
                if !existing_ns.contains_key(&path) && seen.insert(path.clone()) {
                    missing_namespace_paths.push(path);
                }
            }
        }
        // Check that none of the inferred root/nested segments conflicts with an existing
        // non-namespace organizational folder at the exact same parent/name slot.
        for path in &missing_namespace_paths {
            let segs: Vec<&str> = path.split('.').collect();
            if segs.len() == 1
                && let Some(conflict) = doc.user_parameter_groups.groups().iter().find(|g| g.parent.is_none() && g.name == segs[0] && !g.namespace)
            {
                return Err(DocError::Invalid(format!("group `{}` already exists as an organizational group", conflict.name)));
            }
        }
    }
    Ok(ImportPreview {
        source_kind: canonical.source_kind,
        parameter_count: canonical.parameters.len(),
        explicit_group_count: canonical.explicit_groups.len(),
        missing_namespace_paths,
    })
}

fn find_group_by_path(doc: &Document, path: &[String]) -> Option<u64> {
    let mut parent = None;
    for seg in path {
        let trimmed = seg.trim();
        let found = doc.user_parameter_groups.groups().iter().find(|g| g.parent == parent && g.name == trimmed)?;
        parent = Some(found.id);
    }
    parent
}

fn ensure_group(doc: &mut Document, parent_path: &[String], name: &str, namespace: bool, created: &mut Vec<String>) -> Result<u64> {
    let name = name.trim();
    let parent_id = if parent_path.is_empty() {
        None
    } else {
        Some(find_group_by_path(doc, parent_path).ok_or_else(|| {
            let sep = if namespace { "." } else { " / " };
            DocError::Unknown(format!("parameter group `{}`", parent_path.join(sep)))
        })?)
    };
    let sep = if namespace { "." } else { " / " };
    let display = if parent_path.is_empty() { name.to_string() } else { format!("{}{sep}{name}", parent_path.join(sep)) };
    if let Some(existing) = doc.user_parameter_groups.groups().iter().find(|g| g.parent == parent_id && g.name == name) {
        if existing.namespace != namespace {
            let kind = if existing.namespace { "a namespace" } else { "an organizational group" };
            return Err(DocError::Invalid(format!("group `{display}` already exists as {kind}")));
        }
        return Ok(existing.id);
    }
    let group = doc.create_parameter_group(name, parent_id, namespace)?;
    created.push(display);
    Ok(group.id)
}

fn group_segment_path(doc: &Document, id: u64) -> Option<Vec<String>> {
    let mut segs = Vec::new();
    let mut cur = Some(id);
    for _ in 0..8 {
        let Some(gid) = cur else { break };
        let g = doc.user_parameter_groups.group(gid).ok()?;
        segs.push(g.name.clone());
        cur = g.parent;
    }
    segs.reverse();
    (!segs.is_empty()).then_some(segs)
}

impl Document {
    /// Import user parameters (CSV, legacy flat JSON array, or Generation 3 structured JSON)
    /// atomically under `options`. Any validation, group, expression, or timeline error leaves
    /// the document completely unchanged.
    pub fn import_params_with_options(&mut self, text: &str, options: ImportOptions) -> Result<ImportOutcome> {
        let canonical = parse_import(text)?;
        if canonical.parameters.len() > MAX_PARAMS {
            return Err(DocError::Invalid("too many parameters".into()));
        }
        let infer_dotted = options.create_namespace_groups;
        validate_path_collisions(self, &canonical, infer_dotted)?;

        let mut next = self.clone();
        let mut preexisting_orphans = next.orphaned_qualified_parameters();
        let mut created_groups = Vec::new();

        // 1. Hydrate explicit groups declared by StructuredV3 or CSV `group` column.
        for g in &canonical.explicit_groups {
            ensure_group(&mut next, &g.parent_path, &g.name, g.namespace, &mut created_groups)?;
        }

        // 2. When explicitly opted in, hydrate missing namespace chains inferred from dotted names.
        if infer_dotted {
            for row in &canonical.parameters {
                if !row.name.contains('.') {
                    continue;
                }
                for chain in dotted_namespace_chains(&row.name)? {
                    if let Some((leaf, parent)) = chain.split_last() {
                        ensure_group(&mut next, parent, leaf, true, &mut created_groups)?;
                    }
                }
            }
        }

        // 3. Validate expression lengths and compute dependency-ordered evaluation plan.
        let rows = &canonical.parameters;
        let mut row_by_name: BTreeMap<&str, usize> = BTreeMap::new();
        let mut previous_row = vec![None; rows.len()];
        let mut text_rows = vec![false; rows.len()];
        for (index, row) in rows.iter().enumerate() {
            if row.expression.len() > 4096 {
                return Err(DocError::Expr("expression too long".into()));
            }
            previous_row[index] = row_by_name.insert(row.name.as_str(), index);
            let was_text = previous_row[index].map_or(next.text_param(&row.name).is_some(), |previous| text_rows[previous]);
            text_rows[index] = row.unit.as_deref().map_or(was_text, crate::text_params::is_text_unit);
        }
        let graph: Vec<_> = rows.iter().zip(&text_rows).map(|(row, is_text)| (row.name.as_str(), row.expression.as_str(), *is_text)).collect();
        let ordered_rows =
            import_order::order(&graph, expr::references).ok_or_else(|| DocError::Expr("circular parameter references in import".into()))?;

        // 4. Evaluate and insert/update parameters in dependency order.
        let (mut vals, _) = next.param_values();
        let roots: HashSet<String> = next.user_parameter_groups.roots_iter().map(str::to_owned).collect();
        let namespaces = next.user_parameter_groups.namespaces()?;
        for index in ordered_rows {
            let row = &rows[index];
            next.import_row(&row.name, &row.expression, row.unit.as_deref(), row.comment.as_deref(), &mut vals, &roots, &namespaces)?;
        }

        // 5. Preserve table order: existing parameters keep position; new ones follow input order.
        let numeric_order: BTreeMap<String, usize> =
            self.params.iter().map(|p| p.name.clone()).chain(rows.iter().map(|r| r.name.clone())).enumerate().fold(
                BTreeMap::new(),
                |mut order, (index, name)| {
                    order.entry(name).or_insert(index);
                    order
                },
            );
        next.params.sort_by_key(|p| numeric_order.get(&p.name).copied().unwrap_or(usize::MAX));
        let text_order: BTreeMap<String, usize> =
            self.text_params.iter().map(|p| p.name.clone()).chain(rows.iter().map(|r| r.name.clone())).enumerate().fold(
                BTreeMap::new(),
                |mut order, (index, name)| {
                    order.entry(name).or_insert(index);
                    order
                },
            );
        next.text_params.sort_by_key(|p| text_order.get(&p.name).copied().unwrap_or(usize::MAX));

        // 6. Apply favorite and organizational group metadata in input order (last duplicate wins).
        for row in rows {
            if let Some(fav) = row.favorite {
                next.set_favorite(&row.name, fav)?;
            }
            if let Some(path) = &row.group {
                if row.name.contains('.') {
                    let expected = qualified_group(&row.name, &namespaces)?;
                    let actual = find_group_by_path(&next, path).ok_or_else(|| DocError::Unknown(format!("parameter group `{}`", path.join("."))))?;
                    if actual != expected {
                        return Err(DocError::Invalid(format!("qualified parameter `{}` does not match group `{}`", row.name, path.join("."))));
                    }
                } else if next.is_groupable_parameter(&row.name) {
                    let target_id =
                        find_group_by_path(&next, path).ok_or_else(|| DocError::Unknown(format!("parameter group `{}`", path.join(" / "))))?;
                    next.assign_user_parameter_group(&row.name, Some(target_id))?;
                }
            } else if canonical.source_kind == InterchangeSourceKind::StructuredV3Json
                && !row.name.contains('.')
                && next.is_groupable_parameter(&row.name)
            {
                next.assign_user_parameter_group(&row.name, None)?;
            }
            if !row.tags.is_empty() {
                next.set_param_tags(&row.name, &row.tags)?;
            } else if canonical.source_kind == InterchangeSourceKind::StructuredV3Json {
                next.set_param_tags(&row.name, &[])?;
            }
        }

        // 7. Re-evaluate all parameters and enforce text/timeline/group invariants atomically.
        let names = rows.iter().map(|r| r.name.clone()).collect();
        let (vals, errors) = next.param_values();
        if let Some(e) = rows.iter().find_map(|r| errors.get(&r.name)) {
            return Err(DocError::Expr(e.clone()));
        }
        if let Some((n, e)) =
            rows.iter().find_map(|r| next.text_param(&r.name).and_then(|_| next.text_value(&r.name, &vals).err()).map(|e| (&r.name, e)))
        {
            return Err(DocError::Expr(format!("`{n}`: {}", e.to_string().trim_start_matches("expression: "))));
        }
        next.check_driven_timeline()?;
        preexisting_orphans.extend(self.dotted_model_names().map(str::to_owned));
        next.check_user_parameter_groups_allowing(&preexisting_orphans)?;
        *self = next;
        Ok(ImportOutcome { imported: names, created_groups })
    }

    /// Export user parameters as Generation 3 structured JSON (`solidcraft.parameters/v3`),
    /// preserving group hierarchy, namespace flags, empty groups, sibling order, favorites,
    /// comments, units, and tags.
    pub fn export_params_structured_json(&self) -> Result<String> {
        let tree = self.user_parameter_groups.tree()?;
        let mut groups = Vec::with_capacity(tree.len());
        let mut paths_by_id: BTreeMap<u64, Vec<String>> = BTreeMap::new();
        for (group, _, _) in tree {
            let parent_path = group.parent.and_then(|pid| paths_by_id.get(&pid).cloned()).unwrap_or_default();
            let mut full = parent_path.clone();
            full.push(group.name.clone());
            paths_by_id.insert(group.id, full);
            groups.push(InterchangeGroup { name: group.name.clone(), parent_path, namespace: group.namespace });
        }
        let mut parameters = Vec::new();
        for r in self.param_rows().into_iter().filter(|r| r.source == "user") {
            let expression = self.text_param(&r.name).map_or_else(|| r.expression.clone(), |p| crate::text_params::exported(&p.text, p.built));
            let value = r.display_value.or(r.value).and_then(serde_json::Number::from_f64).map(Value::Number);
            let group = if r.name.contains('.') {
                None
            } else {
                self.user_parameter_groups.membership(&r.name).and_then(|gid| group_segment_path(self, gid))
            };
            let tags = self.parameter_tags.get(&r.name).to_vec();
            parameters.push(InterchangeParam {
                name: r.name,
                expression: Some(expression),
                value,
                unit: Some(r.unit),
                comment: (!r.comment.is_empty()).then_some(r.comment),
                favorite: r.favorite.then_some(true),
                group,
                tags,
            });
        }
        let payload = StructuredV3Payload { schema: STRUCTURED_SCHEMA_V3.to_string(), groups, parameters };
        serde_json::to_string_pretty(&payload).map_err(|e| DocError::Invalid(format!("parameters JSON: {e}")))
    }

    /// Export user parameters as CSV including `group` and `tags` columns while preserving full
    /// formula-injection safety via [`crate::csv::field`].
    pub fn export_params_structured_csv(&self) -> String {
        let q = crate::csv::field;
        let mut out = String::from("name,unit,expression,value,comment,favorite,group,tags\n");
        for r in self.param_rows().into_iter().filter(|r| r.source == "user") {
            let expression = self.text_param(&r.name).map_or_else(|| r.expression.clone(), |p| crate::text_params::exported(&p.text, p.built));
            let group = if r.name.contains('.') {
                String::new()
            } else {
                self.user_parameter_groups
                    .membership(&r.name)
                    .and_then(|gid| group_segment_path(self, gid))
                    .map(|segs| segs.join(" / "))
                    .unwrap_or_default()
            };
            let tags = self.parameter_tags.get(&r.name).join(";");
            out += &format!(
                "{},{},{},{},{},{},{},{}\n",
                q(&r.name),
                q(&r.unit),
                q(&expression),
                r.display_value.or(r.value).map(|v| format!("{v}")).unwrap_or_default(),
                q(&r.comment),
                r.favorite,
                q(&group),
                q(&tags)
            );
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn versioned_enum_normalizes_legacy_flat_and_structured_v3_and_ignores_readonly_export_fields() {
        let legacy = json!([
            {
                "name": "width",
                "expression": "25 mm",
                "unit": "mm",
                "value": 25.0,
                "comment": "base",
                "favorite": true,
                "source": "user",
                "owner": null,
                "input": null
            },
            {
                "name": "count",
                "value": 4,
                "unit": ""
            }
        ])
        .to_string();
        let parsed: ParameterInterchange = serde_json::from_str(&legacy).unwrap();
        assert!(matches!(parsed, ParameterInterchange::LegacyFlatArray(_)));
        let canonical = parsed.into_canonical().unwrap();
        assert_eq!(canonical.source_kind, InterchangeSourceKind::LegacyFlatJson);
        assert_eq!(canonical.parameters.len(), 2);
        assert_eq!(canonical.parameters[0].expression, "25 mm");
        assert_eq!(canonical.parameters[0].favorite, Some(true));
        assert_eq!(canonical.parameters[1].expression, "4");

        let v3 = json!({
            "schema": STRUCTURED_SCHEMA_V3,
            "groups": [
                {"name": "servo", "namespace": true},
                {"name": "mounting", "parent_path": ["servo"], "namespace": true},
                {"name": "Thermal / Spare", "namespace": false}
            ],
            "parameters": [
                {
                    "name": "servo.mounting.hole",
                    "expression": "3.8 mm",
                    "value": 3.8,
                    "unit": "mm",
                    "extra_optional_hint": "ignored cleanly"
                }
            ]
        })
        .to_string();
        let parsed_v3: ParameterInterchange = serde_json::from_str(&v3).unwrap();
        assert!(matches!(parsed_v3, ParameterInterchange::StructuredV3(_)));
        let canonical_v3 = parsed_v3.into_canonical().unwrap();
        assert_eq!(canonical_v3.source_kind, InterchangeSourceKind::StructuredV3Json);
        assert_eq!(canonical_v3.explicit_groups.len(), 3);
        assert_eq!(canonical_v3.parameters[0].expression, "3.8 mm");

        let bad_schema = json!({"schema": "solidcraft.parameters/v99", "parameters": []}).to_string();
        let err = serde_json::from_str::<ParameterInterchange>(&bad_schema).unwrap_err().to_string();
        assert!(err.contains("unsupported parameters schema"), "{err}");
    }

    #[test]
    fn flat_dotted_import_requires_opt_in_and_hydrates_nested_namespaces_atomically() {
        let payload = json!([
            {"name": "servo.width", "expression": "25 mm", "unit": "mm", "favorite": true},
            {"name": "servo.clearance", "expression": "1 mm", "unit": "mm"},
            {"name": "servo.mounting.hole", "expression": "3.8 mm", "unit": "mm"},
            {"name": "servo.mounting.hole_fit", "expression": "servo.mounting.hole + 0.2 mm", "unit": "mm"},
            {"name": "span", "expression": "servo.width + 2 * servo.clearance", "unit": "mm"}
        ])
        .to_string();

        let mut doc = Document::new("opt-in");
        let preview = inspect_import(&doc, &payload).unwrap();
        assert_eq!(preview.source_kind, InterchangeSourceKind::LegacyFlatJson);
        assert_eq!(preview.parameter_count, 5);
        assert_eq!(preview.missing_namespace_paths, vec!["servo", "servo.mounting"]);

        // Without opt-in, legacy behavior refuses missing namespaces with zero mutations.
        let before = doc.clone();
        assert!(doc.import_params_with_options(&payload, ImportOptions::default()).is_err());
        assert_eq!(doc, before);

        // With opt-in, namespaces and parameters hydrate in one atomic transaction.
        let outcome = doc.import_params_with_options(&payload, ImportOptions { create_namespace_groups: true }).unwrap();
        assert_eq!(outcome.created_groups, vec!["servo", "servo.mounting"]);
        assert_eq!(outcome.imported.len(), 5);
        assert!(doc.favorites.contains("servo.width"));
        let (vals, errs) = doc.param_values();
        assert!(errs.is_empty(), "{errs:?}");
        assert!((vals["span"].v - 27.0).abs() < 1e-9);
        assert!((vals["servo.mounting.hole_fit"].v - 4.0).abs() < 1e-9);

        // Re-importing the same payload is 100% idempotent (zero duplicate groups).
        let group_count = doc.user_parameter_groups.groups().len();
        let second = doc.import_params_with_options(&payload, ImportOptions { create_namespace_groups: true }).unwrap();
        assert!(second.created_groups.is_empty());
        assert_eq!(doc.user_parameter_groups.groups().len(), group_count);
    }

    #[test]
    fn structured_v3_round_trip_preserves_empty_groups_folders_namespaces_order_and_idempotency() {
        let mut doc = Document::new("round-trip");
        let servo = doc.create_parameter_group("servo", None, true).unwrap().id;
        let _mount = doc.create_parameter_group("mounting", Some(servo), true).unwrap().id;
        let enc = doc.create_parameter_group("Enclosure / Case", None, false).unwrap().id;
        let _empty = doc.create_parameter_group("Thermal", None, false).unwrap().id;
        doc.add_user_param("servo.width", "25 mm", Some("mm"), Some("body")).unwrap();
        doc.add_user_param("servo.mounting.hole", "3.8 mm", Some("mm"), None).unwrap();
        doc.add_user_param("wall", "2.4 mm", Some("mm"), None).unwrap();
        doc.assign_user_parameter_group("wall", Some(enc)).unwrap();
        doc.set_favorite("servo.width", true).unwrap();
        doc.set_param_tags("servo.width", &["Mechanical".into(), "Critical".into()]).unwrap();
        doc.set_param_tags("wall", &["Printable".into()]).unwrap();

        let exported = doc.export_params_structured_json().unwrap();
        let mut fresh = Document::new("round-trip");
        let preview = inspect_import(&fresh, &exported).unwrap();
        assert_eq!(preview.source_kind, InterchangeSourceKind::StructuredV3Json);
        assert!(preview.missing_namespace_paths.is_empty());
        assert_eq!(preview.explicit_group_count, 4);

        let first = fresh.import_params_with_options(&exported, ImportOptions::default()).unwrap();
        assert_eq!(first.created_groups.len(), 4);
        assert_eq!(fresh.parameter_tags.get("servo.width"), &["Critical", "Mechanical"]);
        assert_eq!(fresh.parameter_tags.get("wall"), &["Printable"]);
        assert_eq!(fresh.export_params_structured_json().unwrap(), exported);

        // Idempotent second import leaves exact state untouched.
        let after_first = fresh.clone();
        let second = fresh.import_params_with_options(&exported, ImportOptions::default()).unwrap();
        assert!(second.created_groups.is_empty());
        assert_eq!(fresh, after_first);
    }

    #[test]
    fn path_collisions_depth_limits_and_coord_leaves_are_rejected_atomically() {
        let mut doc = Document::new("guards");
        doc.add_user_param("existing", "10 mm", Some("mm"), None).unwrap();
        let before = doc.clone();

        // Collision inside payload: `servo` param and `servo.width` namespace.
        let collision = json!([
            {"name": "servo", "expression": "10 mm"},
            {"name": "servo.width", "expression": "25 mm"}
        ])
        .to_string();
        assert!(inspect_import(&doc, &collision).is_err());
        assert!(doc.import_params_with_options(&collision, ImportOptions { create_namespace_groups: true }).is_err());
        assert_eq!(doc, before);

        // Collision against existing doc parameter `existing`.
        let doc_collision = json!([{"name": "existing.child", "expression": "5 mm"}]).to_string();
        assert!(inspect_import(&doc, &doc_collision).is_err());
        assert!(doc.import_params_with_options(&doc_collision, ImportOptions { create_namespace_groups: true }).is_err());
        assert_eq!(doc, before);

        // Reserved coordinate suffix `.x` / `.y` refused atomically.
        let coord = json!([{"name": "servo.x", "expression": "5 mm"}]).to_string();
        assert!(inspect_import(&doc, &coord).is_err());
        assert!(doc.import_params_with_options(&coord, ImportOptions { create_namespace_groups: true }).is_err());
        assert_eq!(doc, before);

        // Exceeding 8 nested group levels refused atomically.
        let too_deep = json!([{"name": "a.b.c.d.e.f.g.h.i.leaf", "expression": "1 mm"}]).to_string();
        assert!(inspect_import(&doc, &too_deep).is_err());
        assert!(doc.import_params_with_options(&too_deep, ImportOptions { create_namespace_groups: true }).is_err());
        assert_eq!(doc, before);
    }

    #[test]
    fn structured_csv_round_trip_preserves_organizational_groups_and_favorites() {
        let mut doc = Document::new("csv");
        let enc = doc.create_parameter_group("Enclosure", None, false).unwrap().id;
        let sub = doc.create_parameter_group("Fasteners", Some(enc), false).unwrap().id;
        doc.add_user_param("bolt", "3 mm", Some("mm"), Some("M3")).unwrap();
        doc.assign_user_parameter_group("bolt", Some(sub)).unwrap();
        doc.set_favorite("bolt", true).unwrap();
        doc.set_param_tags("bolt", &["Critical".into(), "Mechanical".into()]).unwrap();

        let csv = doc.export_params_structured_csv();
        assert!(csv.starts_with("name,unit,expression,value,comment,favorite,group,tags\n"));

        let mut fresh = Document::new("csv");
        let out = fresh.import_params_with_options(&csv, ImportOptions::default()).unwrap();
        assert_eq!(out.created_groups, vec!["Enclosure", "Enclosure / Fasteners"]);
        assert!(fresh.favorites.contains("bolt"));
        assert_eq!(fresh.parameter_tags.get("bolt"), &["Critical", "Mechanical"]);
        let gid = fresh.user_parameter_groups.membership("bolt").unwrap();
        assert_eq!(fresh.user_parameter_groups.group(gid).unwrap().name, "Fasteners");
        assert_eq!(fresh.export_params_structured_csv(), csv);
    }
}
