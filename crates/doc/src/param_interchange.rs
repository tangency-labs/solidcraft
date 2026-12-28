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
use crate::params::{MOST_ROWS_NAMED, import_order, qualified_group};
use crate::{DocError, Document, MAX_PARAMS, Result};

/// Schema identifier written on Generation 3 structured parameter JSON exports.
pub const STRUCTURED_SCHEMA_V3: &str = "solidcraft.parameters/v3";

/// Leading marker line written on Generation 3 structured parameter CSV exports. Plain legacy
/// CSVs without this marker keep merge-base column semantics and ignore `group`, `tags`, `kind`,
/// and `namespace` headers so existing document organization is never altered unintentionally.
pub const STRUCTURED_CSV_MARKER_V3: &str = "# solidcraft.parameters/v3";

/// Maximum nested parameter group depth allowed by SolidCraft (matches `MAX_GROUP_DEPTH` in `params.rs`).
const MAX_GROUP_DEPTH: usize = 8;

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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "deserialize_opt_string_or_number")]
    pub unit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "deserialize_opt_string_or_number")]
    pub comment: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "deserialize_opt_favorite")]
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
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "deserialize_opt_favorite")]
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
#[derive(Clone, Debug, PartialEq)]
pub struct CanonicalParamRow {
    pub name: String,
    pub expression: String,
    /// Optional numeric value reported in the source `value` column/field (used to exempt legacy
    /// product expressions from thousands-separator refusal when the reported value matches).
    pub reported_value: Option<f64>,
    pub unit: Option<String>,
    pub comment: Option<String>,
    pub favorite: Option<bool>,
    pub group: Option<Vec<String>>,
    /// Whether the source format explicitly carries organizational group assignment (so `group: None`
    /// clears an existing flat parameter's group instead of leaving it unchanged).
    pub group_present: bool,
    pub tags: Vec<String>,
    /// Whether the source format explicitly carries tags (so empty `tags` clears existing tags
    /// instead of leaving them unchanged).
    pub tags_present: bool,
}

/// Canonical in-memory representation produced from any supported import format.
#[derive(Clone, Debug, PartialEq)]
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

fn deserialize_opt_favorite<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<Option<bool>, D::Error> {
    match Option::<Value>::deserialize(d)? {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(b)),
        Some(other) => crate::params::favorite_mark(other.as_str().unwrap_or_default()).map(Some).map_err(serde::de::Error::custom),
    }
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
                    .map(|r| {
                        let reported_value = r.value.as_ref().and_then(Value::as_f64);
                        let expression = r.expression.or_else(|| r.value.as_ref().and_then(value_as_string_or_number)).unwrap_or_default();
                        CanonicalParamRow {
                            name: r.name,
                            expression,
                            reported_value,
                            unit: r.unit,
                            comment: r.comment,
                            favorite: r.favorite,
                            group: None,
                            group_present: false,
                            tags: Vec::new(),
                            tags_present: false,
                        }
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
                for g in &payload.groups {
                    if g.parent_path.len() >= MAX_GROUP_DEPTH {
                        return Err(DocError::Invalid("a parameter path allows eight groups and 64 bytes including the parameter".into()));
                    }
                }
                let mut parameters = Vec::with_capacity(payload.parameters.len());
                for p in payload.parameters {
                    let reported_value = p.value.as_ref().and_then(Value::as_f64);
                    let expression = p.expression.or_else(|| p.value.as_ref().and_then(value_as_string_or_number)).unwrap_or_default();
                    let group = p
                        .group
                        .map(|path| {
                            let cleaned: Vec<String> = path.into_iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
                            if cleaned.len() > MAX_GROUP_DEPTH {
                                return Err(DocError::Invalid("a parameter path allows eight groups and 64 bytes including the parameter".into()));
                            }
                            Ok((!cleaned.is_empty()).then_some(cleaned))
                        })
                        .transpose()?
                        .flatten();
                    parameters.push(CanonicalParamRow {
                        name: p.name,
                        expression,
                        reported_value,
                        unit: p.unit,
                        comment: p.comment,
                        favorite: p.favorite,
                        group,
                        group_present: true,
                        tags: p.tags,
                        tags_present: true,
                    });
                }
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

fn escape_csv_item(item: &str, sep: char) -> String {
    let mut out = String::with_capacity(item.len());
    for ch in item.chars() {
        if ch == '\\' || ch == sep {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

fn encode_csv_list(items: &[String], sep: char, spaced: bool) -> String {
    let joiner = if spaced { format!(" {sep} ") } else { sep.to_string() };
    items.iter().map(|item| escape_csv_item(item, sep)).collect::<Vec<_>>().join(&joiner)
}

fn decode_csv_list(raw: &str, sep: char) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.peek().copied() {
                Some(next) if next == '\\' || next == sep => {
                    cur.push(next);
                    chars.next();
                }
                _ => cur.push('\\'),
            }
        } else if ch == sep {
            let trimmed = cur.trim();
            if !trimmed.is_empty() {
                out.push(trimmed.to_string());
            }
            cur.clear();
        } else {
            cur.push(ch);
        }
    }
    let trimmed = cur.trim();
    if !trimmed.is_empty() {
        out.push(trimmed.to_string());
    }
    out
}

/// Decode a separator-delimited group path cell while rejecting excessive depth BEFORE allocating
/// prefixes or intermediate structures.
fn decode_csv_group_path(raw: &str, max_segments: usize) -> Result<Vec<String>> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut chars = raw.chars().peekable();
    let push_seg = |cur: &mut String, out: &mut Vec<String>| -> Result<()> {
        let trimmed = cur.trim();
        if !trimmed.is_empty() {
            if out.len() >= max_segments {
                return Err(DocError::Invalid("a parameter path allows eight groups and 64 bytes including the parameter".into()));
            }
            out.push(trimmed.to_string());
        }
        cur.clear();
        Ok(())
    };
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.peek().copied() {
                Some(next) if next == '\\' || next == '/' => {
                    cur.push(next);
                    chars.next();
                }
                _ => cur.push('\\'),
            }
        } else if ch == '/' {
            push_seg(&mut cur, &mut out)?;
        } else {
            cur.push(ch);
        }
    }
    push_seg(&mut cur, &mut out)?;
    Ok(out)
}

fn csv_schema_marker(line: &str) -> Result<bool> {
    let trimmed = line.trim();
    if !trimmed.starts_with('#') && !trimmed.starts_with("\"#") {
        return Ok(false);
    }
    let sep = crate::csv::separator(trimmed);
    let fields = crate::params::csv_fields(trimmed, sep)?;
    let first = fields.first().map(|s| s.trim()).unwrap_or_default();
    if fields.iter().skip(1).any(|s| !s.trim().is_empty()) {
        return Ok(false);
    }
    let Some(schema) = first.strip_prefix('#').map(str::trim) else {
        return Ok(false);
    };
    if schema == STRUCTURED_SCHEMA_V3 {
        return Ok(true);
    }
    if schema.starts_with("solidcraft.parameters/") {
        return Err(DocError::Invalid(format!("unsupported parameters schema `{schema}` (expected `{STRUCTURED_SCHEMA_V3}`)")));
    }
    Ok(false)
}

fn looks_like_unmarked_structured_v3_header(header: &[String]) -> bool {
    const EXPECTED: [&str; 10] = ["name", "unit", "expression", "value", "comment", "favorite", "group", "tags", "kind", "namespace"];
    header.len() == EXPECTED.len() && header.iter().zip(EXPECTED).all(|(h, e)| h.trim().eq_ignore_ascii_case(e))
}

fn parse_csv_import(text: &str) -> Result<CanonicalParameterImport> {
    let normalized = crate::csv::line_feeds(text);
    let mut records = crate::params::split_csv(&normalized, '\n');
    let first_line = records.next().unwrap_or_default();
    let (structured, header_line) = if csv_schema_marker(first_line)? { (true, records.next().unwrap_or_default()) } else { (false, first_line) };
    let separator = crate::csv::separator(header_line);
    let header = crate::params::csv_fields(header_line, separator)?;
    let col = |n: &str| header.iter().position(|h| h.trim().eq_ignore_ascii_case(n));
    let (Some(ni), Some(ei)) = (col("name"), col("expression").or_else(|| col("value"))) else {
        return Err(DocError::Invalid("the CSV needs `name` and `expression` columns".into()));
    };
    let (ui, ci, fi, vi) = (col("unit"), col("comment"), col("favorite"), col("value"));
    let unmarked_v3_layout = !structured && looks_like_unmarked_structured_v3_header(&header);
    let (gi, ti, ki, nsi) = if structured { (col("group"), col("tags"), col("kind"), col("namespace")) } else { (None, None, None, None) };
    let mut parameters = Vec::new();
    let mut explicit_groups = Vec::new();
    let mut seen_groups = BTreeSet::<Vec<String>>::new();
    let max_records = MAX_PARAMS * 2;
    let mut non_empty_records = 0usize;
    for record in records.filter(|r| !r.trim().is_empty()) {
        non_empty_records += 1;
        if non_empty_records > max_records {
            return Err(DocError::Invalid("too many CSV records".into()));
        }
        let c = crate::params::csv_fields(record, separator)?;
        let get = |i: Option<usize>| i.and_then(|idx| c.get(idx)).map(|s| s.trim().to_string());
        let kind = get(ki).map(|s| s.to_ascii_lowercase()).unwrap_or_default();
        if kind == "group" {
            let name = get(Some(ni)).unwrap_or_default();
            let parent_path = match gi.and_then(|idx| c.get(idx)) {
                Some(raw) if !raw.trim().is_empty() => decode_csv_group_path(raw, MAX_GROUP_DEPTH - 1)?,
                _ => Vec::new(),
            };
            let namespace = match nsi.and_then(|idx| c.get(idx)).map(|s| s.trim().to_ascii_lowercase()).as_deref() {
                Some("true") => true,
                Some("false") | Some("") | None => false,
                Some(other) => return Err(DocError::Invalid(format!("invalid CSV group `namespace` value `{other}`"))),
            };
            let mut full = parent_path.clone();
            full.push(name.clone());
            if seen_groups.insert(full) {
                explicit_groups.push(InterchangeGroup { name, parent_path, namespace });
                if explicit_groups.len() > MAX_PARAMS {
                    return Err(DocError::Invalid("too many parameter groups".into()));
                }
            }
            continue;
        }
        if !kind.is_empty() && kind != "param" {
            return Err(DocError::Invalid(format!("unknown CSV row kind `{kind}`")));
        }
        let name = get(Some(ni)).unwrap_or_default();
        let expression = get(Some(ei)).unwrap_or_default();
        if unmarked_v3_layout && expression.is_empty() && c.get(8).is_some_and(|k| k.trim().eq_ignore_ascii_case("group")) {
            return Err(DocError::Invalid(format!(
                "this CSV looks like a structured parameters export without the `{STRUCTURED_CSV_MARKER_V3}` header line; \
                 prepend `{STRUCTURED_CSV_MARKER_V3}` or re-export the file"
            )));
        }
        let reported_value = get(vi).and_then(|v| v.replace(',', ".").parse::<f64>().ok());
        let unit = get(ui);
        let comment = ci.and_then(|idx| c.get(idx)).cloned();
        let favorite = match get(fi).filter(|mark| !mark.is_empty()) {
            Some(mark) => Some(crate::params::favorite_mark(&mark)?),
            None => None,
        };
        let group = match gi.and_then(|idx| c.get(idx)) {
            Some(raw) if !raw.trim().is_empty() => {
                let segs = decode_csv_group_path(raw, MAX_GROUP_DEPTH)?;
                (!segs.is_empty()).then_some(segs)
            }
            _ => None,
        };
        if let Some(path) = &group
            && !name.contains('.')
        {
            for depth in 1..=path.len() {
                let prefix = path[..depth].to_vec();
                if seen_groups.insert(prefix.clone())
                    && let Some((last, parent)) = prefix.split_last()
                {
                    explicit_groups.push(InterchangeGroup { name: last.clone(), parent_path: parent.to_vec(), namespace: false });
                    if explicit_groups.len() > MAX_PARAMS {
                        return Err(DocError::Invalid("too many parameter groups".into()));
                    }
                }
            }
        }
        let tags = ti.and_then(|idx| c.get(idx)).map(|raw| decode_csv_list(raw, ';')).unwrap_or_default();
        parameters.push(CanonicalParamRow {
            name,
            expression,
            reported_value,
            unit,
            comment,
            favorite,
            group,
            group_present: gi.is_some(),
            tags,
            tags_present: ti.is_some(),
        });
        if parameters.len() > MAX_PARAMS {
            return Err(DocError::Invalid("too many parameters".into()));
        }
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
        let mut declared_ns: BTreeSet<String> = doc.user_parameter_groups.namespaces()?.into_keys().collect();
        for g in &canonical.explicit_groups {
            if g.namespace {
                let mut full = g.parent_path.clone();
                full.push(g.name.trim().to_string());
                declared_ns.insert(full.join("."));
            }
        }
        let mut seen = BTreeSet::new();
        for row in &canonical.parameters {
            if !row.name.contains('.') {
                continue;
            }
            for chain in dotted_namespace_chains(&row.name)? {
                let path = chain.join(".");
                if !declared_ns.contains(&path) && seen.insert(path.clone()) {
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

/// Restore sibling order declared in `explicit_groups` for any existing or newly hydrated groups
/// sharing the same parent.
fn apply_explicit_group_order(doc: &mut Document, groups: &[InterchangeGroup]) -> Result<()> {
    let mut by_parent: BTreeMap<Option<u64>, Vec<u64>> = BTreeMap::new();
    for g in groups {
        let mut full = g.parent_path.clone();
        full.push(g.name.trim().to_string());
        if let Some(id) = find_group_by_path(doc, &full) {
            let parent_id = if g.parent_path.is_empty() { None } else { find_group_by_path(doc, &g.parent_path) };
            let list = by_parent.entry(parent_id).or_default();
            if !list.contains(&id) {
                list.push(id);
            }
        }
    }
    for (parent_id, desired) in by_parent {
        if desired.len() < 2 {
            continue;
        }
        for pair in desired.windows(2) {
            let (prev, next) = (pair[0], pair[1]);
            let siblings: Vec<u64> = doc.user_parameter_groups.groups().iter().filter(|g| g.parent == parent_id).map(|g| g.id).collect();
            let pos_prev = siblings.iter().position(|&x| x == prev);
            let pos_next = siblings.iter().position(|&x| x == next);
            if let (Some(pp), Some(pn)) = (pos_prev, pos_next)
                && pn != pp + 1
            {
                doc.reorder_user_parameter_group(next, prev, true)?;
            }
        }
    }
    Ok(())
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

        // 1. Hydrate explicit groups declared by StructuredV3 or structured CSV, then restore
        // declared sibling order.
        for g in &canonical.explicit_groups {
            ensure_group(&mut next, &g.parent_path, &g.name, g.namespace, &mut created_groups)?;
        }
        apply_explicit_group_order(&mut next, &canonical.explicit_groups)?;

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
        let own_values: BTreeSet<&str> = self.features.iter().flat_map(|f| f.param_names.iter().map(String::as_str)).collect();
        let mut row_by_name: BTreeMap<&str, usize> = BTreeMap::new();
        let mut previous_row = vec![None; rows.len()];
        let mut text_rows = vec![false; rows.len()];
        for (index, row) in rows.iter().enumerate() {
            if row.expression.len() > 4096 {
                return Err(DocError::Expr("expression too long".into()));
            }
            previous_row[index] = row_by_name.insert(row.name.as_str(), index);
            let was_text = previous_row[index].map_or(self.text_param(&row.name).is_some(), |previous| text_rows[previous]);
            text_rows[index] = !own_values.contains(row.name.as_str()) && row.unit.as_deref().map_or(was_text, crate::text_params::is_text_unit);
        }

        // 4-7. Evaluate and apply parameter rows, metadata, and document invariants atomically.
        // Run inside a closure so thousands-separator diagnostics take priority even when an
        // invalid separated literal fails parsing inside `import_row` (matching upstream #37974).
        let imported = (|| -> Result<_> {
            let graph: Vec<_> =
                rows.iter().zip(&text_rows).map(|(row, is_text)| (row.name.as_str(), row.expression.as_str(), *is_text)).collect();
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

            // 6. Apply favorite and organizational group metadata in input order (last duplicate wins),
            // staging per-parameter tag replacements so the document-wide unique-tag limit is checked
            // once against the completed tag map rather than depending on row order.
            let mut staged_tags: BTreeMap<String, Vec<String>> = BTreeMap::new();
            for row in rows {
                let name = row.name.trim();
                if let Some(fav) = row.favorite {
                    next.set_favorite(name, fav)?;
                }
                if let Some(path) = &row.group {
                    if name.contains('.') {
                        let expected = qualified_group(name, &namespaces)?;
                        let actual =
                            find_group_by_path(&next, path).ok_or_else(|| DocError::Unknown(format!("parameter group `{}`", path.join("."))))?;
                        if actual != expected {
                            return Err(DocError::Invalid(format!("qualified parameter `{name}` does not match group `{}`", path.join("."))));
                        }
                    } else if next.is_groupable_parameter(name) {
                        let target_id =
                            find_group_by_path(&next, path).ok_or_else(|| DocError::Unknown(format!("parameter group `{}`", path.join(" / "))))?;
                        next.assign_user_parameter_group(name, Some(target_id))?;
                    }
                } else if row.group_present && !name.contains('.') && next.is_groupable_parameter(name) {
                    next.assign_user_parameter_group(name, None)?;
                }
                if !row.tags.is_empty() {
                    staged_tags.insert(name.to_string(), row.tags.clone());
                } else if row.tags_present {
                    staged_tags.insert(name.to_string(), Vec::new());
                }
            }
            next.apply_staged_param_tags(&staged_tags)?;

            // 7. Re-evaluate all parameters and enforce text/timeline/group invariants atomically.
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
            Ok((next, vals))
        })();

        // Refuse expressions containing thousands separators unless the row's exported `value`
        // matches the evaluated product (preserving legacy designs exported before #37974).
        let is_product = |name: &str, given: Option<f64>| {
            let read = imported.as_ref().ok().and_then(|(doc, vals)| doc.param_display_value(vals, name));
            given.zip(read).is_some_and(|(given, read)| (given - read).abs() <= 1e-9 * read.abs())
        };
        let mut separated = rows.iter().zip(&text_rows).filter(|(_, is_text)| !**is_text).filter_map(|(row, _)| {
            let why = expr::thousands_separator(&row.expression)?;
            (!is_product(&row.name, row.reported_value)).then(|| format!("`{}`: {why}", row.name))
        });
        let named: Vec<String> = separated.by_ref().take(MOST_ROWS_NAMED).collect();
        if !named.is_empty() {
            let more = match separated.count() {
                0 => String::new(),
                n => format!("; and {n} more"),
            };
            return Err(DocError::Expr(format!("{}{more}. Nothing was imported", named.join("; "))));
        }

        let (next, _) = imported?;
        let names = rows.iter().map(|r| r.name.clone()).collect();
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
                comment: Some(r.comment),
                favorite: Some(r.favorite),
                group,
                tags,
            });
        }
        let payload = StructuredV3Payload { schema: STRUCTURED_SCHEMA_V3.to_string(), groups, parameters };
        serde_json::to_string_pretty(&payload).map_err(|e| DocError::Invalid(format!("parameters JSON: {e}")))
    }

    /// Export user parameters as lossless structured CSV carrying a `# solidcraft.parameters/v3`
    /// marker line, explicit group records (preserving empty groups, `namespace` flags, and sibling
    /// order), reversible list encoding for `group` paths and `tags`, and full formula-injection
    /// safety via [`crate::csv::field`].
    pub fn export_params_structured_csv(&self) -> String {
        let q = crate::csv::field;
        let mut out = format!("{STRUCTURED_CSV_MARKER_V3}\nname,unit,expression,value,comment,favorite,group,tags,kind,namespace\n");
        let tree = self.user_parameter_groups.tree().unwrap_or_default();
        let mut paths_by_id: BTreeMap<u64, Vec<String>> = BTreeMap::new();
        for (group, _, _) in tree {
            let parent_path = group.parent.and_then(|pid| paths_by_id.get(&pid).cloned()).unwrap_or_default();
            let mut full = parent_path.clone();
            full.push(group.name.clone());
            paths_by_id.insert(group.id, full);
            let encoded_parent = encode_csv_list(&parent_path, '/', true);
            out += &format!("{},,,,,,{},,group,{}\n", q(&group.name), q(&encoded_parent), group.namespace);
        }
        for r in self.param_rows().into_iter().filter(|r| r.source == "user") {
            let expression = self.text_param(&r.name).map_or_else(|| r.expression.clone(), |p| crate::text_params::exported(&p.text, p.built));
            let group = if r.name.contains('.') {
                String::new()
            } else {
                self.user_parameter_groups
                    .membership(&r.name)
                    .and_then(|gid| group_segment_path(self, gid))
                    .map(|segs| encode_csv_list(&segs, '/', true))
                    .unwrap_or_default()
            };
            let tags = encode_csv_list(self.parameter_tags.get(&r.name), ';', false);
            out += &format!(
                "{},{},{},{},{},{},{},{},param,\n",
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
    fn structured_csv_round_trip_preserves_groups_namespaces_order_empty_groups_and_special_chars() {
        let mut doc = Document::new("csv");
        let enc = doc.create_parameter_group("Enclosure / Case", None, false).unwrap().id;
        let sub = doc.create_parameter_group("Fasteners\\M3", Some(enc), false).unwrap().id;
        let servo = doc.create_parameter_group("servo", None, true).unwrap().id;
        let _mount = doc.create_parameter_group("mounting", Some(servo), true).unwrap().id;
        let empty = doc.create_parameter_group("Thermal", None, false).unwrap().id;
        // Reorder root siblings to [Thermal, servo, Enclosure / Case] to verify sibling order survives CSV round-trip.
        doc.reorder_user_parameter_group(empty, enc, false).unwrap();
        doc.reorder_user_parameter_group(servo, empty, true).unwrap();
        doc.add_user_param("bolt", "3 mm", Some("mm"), Some("M3")).unwrap();
        doc.assign_user_parameter_group("bolt", Some(sub)).unwrap();
        doc.set_favorite("bolt", true).unwrap();
        doc.set_param_tags("bolt", &["Safety;Critical".into(), "Mechanical".into(), "A\\B".into()]).unwrap();
        doc.add_user_param("servo.width", "25 mm", Some("mm"), None).unwrap();
        doc.add_user_param("servo.mounting.hole", "3.8 mm", Some("mm"), None).unwrap();

        let csv = doc.export_params_structured_csv();
        assert!(csv.starts_with(&format!("{STRUCTURED_CSV_MARKER_V3}\nname,unit,expression,value,comment,favorite,group,tags,kind,namespace\n")));

        let mut fresh = Document::new("csv");
        let preview = inspect_import(&fresh, &csv).unwrap();
        assert!(preview.missing_namespace_paths.is_empty(), "structured CSV declares namespaces explicitly");
        let out = fresh.import_params_with_options(&csv, ImportOptions::default()).unwrap();
        assert_eq!(out.created_groups.len(), 5);
        assert!(fresh.favorites.contains("bolt"));
        assert_eq!(fresh.parameter_tags.get("bolt"), &["A\\B", "Mechanical", "Safety;Critical"]);
        let roots: Vec<&str> = fresh.user_parameter_groups.groups().iter().filter(|g| g.parent.is_none()).map(|g| g.name.as_str()).collect();
        assert_eq!(roots, vec!["Thermal", "servo", "Enclosure / Case"]);
        let gid = fresh.user_parameter_groups.membership("bolt").unwrap();
        assert_eq!(fresh.user_parameter_groups.group(gid).unwrap().name, "Fasteners\\M3");
        let parent_id = fresh.user_parameter_groups.group(gid).unwrap().parent.unwrap();
        assert_eq!(fresh.user_parameter_groups.group(parent_id).unwrap().name, "Enclosure / Case");
        assert_eq!(fresh.export_params_structured_csv(), csv);
    }

    #[test]
    fn csv_rejects_excessive_group_depth_and_honors_explicitly_empty_group_and_tags_cells() {
        let mut doc = Document::new("csv-guards");
        let deep = vec!["A"; 2000].join(" / ");
        let hostile = format!("{STRUCTURED_CSV_MARKER_V3}\nname,expression,group\nw,10 mm,\"{deep}\"\n");
        let err = inspect_import(&doc, &hostile).unwrap_err().to_string();
        assert!(err.contains("eight groups"), "{err}");

        let enc = doc.create_parameter_group("Enclosure", None, false).unwrap().id;
        doc.add_user_param("w", "10 mm", Some("mm"), Some("old comment")).unwrap();
        doc.assign_user_parameter_group("w", Some(enc)).unwrap();
        doc.set_favorite("w", true).unwrap();
        doc.set_param_tags("w", &["Critical".into()]).unwrap();

        // Legacy CSV omitting group & tags columns preserves existing assignments.
        let legacy_csv = "name,expression\nw,12 mm\n";
        doc.import_params_with_options(legacy_csv, ImportOptions::default()).unwrap();
        assert_eq!(doc.user_parameter_groups.membership("w"), Some(enc));
        assert_eq!(doc.parameter_tags.get("w"), &["Critical"]);

        // Structured CSV (with v3 marker) carrying explicitly empty group & tags cells clears both.
        let clear_csv = format!("{STRUCTURED_CSV_MARKER_V3}\nname,expression,group,tags\nw,14 mm,,\n");
        doc.import_params_with_options(&clear_csv, ImportOptions::default()).unwrap();
        assert_eq!(doc.user_parameter_groups.membership("w"), None);
        assert!(doc.parameter_tags.get("w").is_empty());
    }

    #[test]
    fn plain_csv_without_structured_marker_ignores_organization_columns() {
        let mut doc = Document::new("plain-csv-compat");
        let enc = doc.create_parameter_group("Enclosure", None, false).unwrap().id;
        doc.add_user_param("w", "10 mm", Some("mm"), None).unwrap();
        doc.assign_user_parameter_group("w", Some(enc)).unwrap();
        doc.set_param_tags("w", &["Critical".into()]).unwrap();

        // Plain legacy CSV containing incidental `group`, `tags`, `kind`, and `namespace` headers
        // must update values without clearing existing groups/tags or failing on unknown `kind`.
        let plain = "name,expression,group,tags,kind,namespace\nw,15 mm,,,hardware,not_a_bool\n";
        doc.import_params_with_options(plain, ImportOptions::default()).unwrap();
        assert_eq!(doc.param("w").unwrap().expr, "15 mm");
        assert_eq!(doc.user_parameter_groups.membership("w"), Some(enc));
        assert_eq!(doc.parameter_tags.get("w"), &["Critical"]);

        // Spreadsheet-resaved structured marker with trailing empty cells still activates structured mode.
        let resaved = "\"# solidcraft.parameters/v3\",,,,,\nname,expression,group,tags\nw,16 mm,,\n";
        doc.import_params_with_options(resaved, ImportOptions::default()).unwrap();
        assert_eq!(doc.param("w").unwrap().expr, "16 mm");
        assert_eq!(doc.user_parameter_groups.membership("w"), None);
        assert!(doc.parameter_tags.get("w").is_empty());

        // Unsupported structured CSV schema versions fail clearly.
        let bad_ver = "# solidcraft.parameters/v99\nname,expression\nw,17 mm\n";
        let err = doc.import_params_with_options(bad_ver, ImportOptions::default()).unwrap_err().to_string();
        assert!(err.contains("unsupported parameters schema"), "{err}");
    }

    #[test]
    fn csv_import_rejects_excess_records_atomically() {
        let mut doc = Document::new("csv-limit");
        let mut csv = String::with_capacity((MAX_PARAMS * 2 + 2) * 18);
        csv.push_str(STRUCTURED_CSV_MARKER_V3);
        csv.push_str("\nname,expression,kind,namespace\n");
        for _ in 0..(MAX_PARAMS * 2) {
            csv.push_str("G,,group,false\n");
        }
        csv.push_str("w,1 mm,param,\n");

        let before = doc.clone();
        let err = doc.import_params_with_options(&csv, ImportOptions::default()).unwrap_err().to_string();
        assert!(err.contains("too many CSV records"), "{err}");
        assert_eq!(doc, before, "oversized CSV must fail atomically without partial prefix import");
    }

    #[test]
    fn import_validates_document_tag_limit_once_regardless_of_row_order() {
        let mut base = Document::new("tag-order");
        for i in 0..16 {
            let pname = format!("p{i}");
            base.add_user_param(&pname, "1 mm", Some("mm"), None).unwrap();
            let tags: Vec<String> = (0..16).map(|j| format!("Orig_{i}_{j}")).collect();
            base.set_param_tags(&pname, &tags).unwrap();
        }
        base.add_user_param("a0", "1 mm", Some("mm"), None).unwrap();
        let new_tags: Vec<String> = (0..16).map(|j| format!("New_{j}")).collect();

        // Adding 16 new tags to `a0` BEFORE clearing `p15` ends at 256 unique tags and must succeed.
        let mut doc_add_first = base.clone();
        let add_first = json!({
            "schema": STRUCTURED_SCHEMA_V3,
            "parameters": [
                {"name": "a0", "expression": "1 mm", "tags": new_tags},
                {"name": "p15", "expression": "1 mm", "tags": []}
            ]
        })
        .to_string();
        doc_add_first.import_params_with_options(&add_first, ImportOptions::default()).unwrap();

        // Reversed row order (clear `p15` first, then tag `a0`) produces identical final tags.
        let mut doc_clear_first = base.clone();
        let clear_first = json!({
            "schema": STRUCTURED_SCHEMA_V3,
            "parameters": [
                {"name": "p15", "expression": "1 mm", "tags": []},
                {"name": "a0", "expression": "1 mm", "tags": new_tags}
            ]
        })
        .to_string();
        doc_clear_first.import_params_with_options(&clear_first, ImportOptions::default()).unwrap();
        assert_eq!(doc_add_first.parameter_tags, doc_clear_first.parameter_tags);
        assert_eq!(doc_add_first.parameter_tags.get("a0").len(), 16);
        assert!(doc_add_first.parameter_tags.get("p15").is_empty());

        // Exceeding 256 unique tags in the final map still fails atomically.
        let mut doc_overflow = base.clone();
        let overflow = json!({
            "schema": STRUCTURED_SCHEMA_V3,
            "parameters": [{"name": "a0", "expression": "1 mm", "tags": new_tags}]
        })
        .to_string();
        assert!(doc_overflow.import_params_with_options(&overflow, ImportOptions::default()).is_err());
        assert_eq!(doc_overflow, base);
    }

    #[test]
    fn structured_json_writes_empty_comment_and_false_favorite_to_clear_on_reimport() {
        let mut src = Document::new("src");
        src.add_user_param("w", "10 mm", Some("mm"), None).unwrap();
        let exported = src.export_params_structured_json().unwrap();

        let mut dst = Document::new("dst");
        dst.add_user_param("w", "20 mm", Some("mm"), Some("stale comment")).unwrap();
        dst.set_favorite("w", true).unwrap();
        dst.import_params_with_options(&exported, ImportOptions::default()).unwrap();
        assert_eq!(dst.param("w").unwrap().comment, "");
        assert!(!dst.favorites.contains("w"));

        // Externally authored partial JSON omitting comment/favorite still preserves existing metadata.
        dst.change_param("w", "20 mm", None, Some("keep me")).unwrap();
        dst.set_favorite("w", true).unwrap();
        let partial = json!({
            "schema": STRUCTURED_SCHEMA_V3,
            "parameters": [{"name": "w", "expression": "22 mm"}]
        })
        .to_string();
        dst.import_params_with_options(&partial, ImportOptions::default()).unwrap();
        assert_eq!(dst.param("w").unwrap().comment, "keep me");
        assert!(dst.favorites.contains("w"));
    }

    #[test]
    fn favorite_mark_validates_strictly_across_csv_and_json_imports() {
        let mut doc = Document::new("fav-strict");
        doc.add_user_param("w", "10 mm", Some("mm"), None).unwrap();

        // String "true"/"false" and null in JSON match upstream #34572 semantics.
        let str_json = json!([{"name": "w", "expression": "12 mm", "favorite": "true"}]).to_string();
        doc.import_params(&str_json).unwrap();
        assert!(doc.favorites.contains("w"));
        let null_json = json!([{"name": "w", "expression": "13 mm", "favorite": null}]).to_string();
        doc.import_params(&null_json).unwrap();
        assert!(doc.favorites.contains("w"));
        let clear_json =
            json!({"schema": STRUCTURED_SCHEMA_V3, "parameters": [{"name": "w", "expression": "14 mm", "favorite": "false"}]}).to_string();
        doc.import_params(&clear_json).unwrap();
        assert!(!doc.favorites.contains("w"));

        // Invalid favorite values fail atomically in CSV, legacy JSON, and structured v3 JSON.
        let before = doc.clone();
        let bad_csv = doc.import_params("name,expression,favorite\nw,15 mm,maybe\n").unwrap_err().to_string();
        assert!(bad_csv.contains("favorite"), "{bad_csv}");
        assert_eq!(doc, before);

        let bad_json = doc.import_params(&json!([{"name": "w", "expression": "15 mm", "favorite": "maybe"}]).to_string()).unwrap_err().to_string();
        assert!(bad_json.contains("favorite"), "{bad_json}");
        assert_eq!(doc, before);

        let bad_num_json = doc
            .import_params(&json!({"schema": STRUCTURED_SCHEMA_V3, "parameters": [{"name": "w", "expression": "15 mm", "favorite": 1}]}).to_string())
            .unwrap_err()
            .to_string();
        assert!(bad_num_json.contains("favorite"), "{bad_num_json}");
        assert_eq!(doc, before);
    }

    #[test]
    fn unmarked_ten_column_csv_with_group_row_reports_missing_v3_marker() {
        let mut doc = Document::new("od05");
        let csv = concat!(
            "name,unit,expression,value,comment,favorite,group,tags,kind,namespace\n",
            "Servo,,,,,, , ,group,true\n",
            "Servo.width,mm,40 mm,40,,false,,hardware,param,false\n",
        );
        let err = doc.import_params(csv).unwrap_err().to_string();
        assert!(err.contains(STRUCTURED_CSV_MARKER_V3), "expected v3 marker diagnostic, got: {err}");
    }

    #[test]
    fn csv_import_accepts_macintosh_cr_line_endings() {
        let mut doc = Document::new("cr");
        let imported = doc.import_params("name,unit,expression,comment\rwidth,mm,12 mm,\rheight,mm,width * 2,").unwrap();
        assert_eq!(imported, vec!["width", "height"]);
        assert!((doc.param_values().0["height"].v - 24.0).abs() < 1e-9);
    }
}
